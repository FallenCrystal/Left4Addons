mod config;
mod image;
mod oauth;
mod page;
mod tools;

pub use config::{McpConfig, TokenConfig};

use crate::{
    config::{CatalogConfigStore, ConfigUpdateError},
    hybrid_search::HybridSearchService,
};
use anyhow::{ensure, Result};
use axum::{
    extract::{
        rejection::{FormRejection, JsonRejection},
        ConnectInfo, DefaultBodyLimit, Extension, Form, Request, State,
    },
    http::{header, HeaderMap, HeaderValue, StatusCode, Uri},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{any, get, post},
    Json, Router,
};
use l4a_protocol::{
    AdminCreateMcpTokenRequest, AdminUpdateMcpTokenRequest, CatalogMcpDynamicClientPage,
    CatalogMcpStatus, CatalogMcpTokenDto,
};
use rmcp::transport::streamable_http_server::{
    session::never::NeverSessionManager, StreamableHttpServerConfig, StreamableHttpService,
};
use sha2::{Digest, Sha256};
use std::{net::SocketAddr, sync::Arc};
use tokio::sync::{RwLock, Semaphore};

#[derive(Clone)]
struct McpRequestAuth {
    mcp: Arc<McpService>,
    credential: oauth::BearerCredential,
}

struct ActiveMcp {
    oauth: oauth::OAuth,
    tools: tools::CatalogTools,
    service: StreamableHttpService<tools::CatalogTools, NeverSessionManager>,
}

#[derive(Default)]
struct McpRuntimeSlot {
    active: Option<Arc<ActiveMcp>>,
    last_error: Option<String>,
}

pub struct McpService {
    config_store: Arc<CatalogConfigStore>,
    search: Arc<HybridSearchService>,
    image_fetcher: Arc<image::McpImageFetcher>,
    image_slots: Semaphore,
    slot: RwLock<McpRuntimeSlot>,
}

impl McpService {
    pub fn new(
        config_store: Arc<CatalogConfigStore>,
        search: Arc<HybridSearchService>,
    ) -> Arc<Self> {
        let svc = Arc::new(Self {
            config_store,
            search,
            image_fetcher: Arc::new(image::McpImageFetcher::new()),
            image_slots: Semaphore::new(4),
            slot: RwLock::new(McpRuntimeSlot::default()),
        });
        {
            let mut slot = svc.slot.try_write().expect("new MCP slot is unlocked");
            svc.reconfigure_slot(&mut slot, svc.config_store.get().mcp);
        }
        svc
    }

    pub fn set_allow_loopback_image_urls_for_testing(&self, allow: bool) {
        self.image_fetcher.set_allow_loopback_for_testing(allow);
    }

    pub async fn update_config(
        self: &Arc<Self>,
        update: impl FnOnce(&mut McpConfig) -> Result<()> + Send + 'static,
    ) -> Result<CatalogMcpStatus, ConfigUpdateError> {
        let mcp = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            // Hold the runtime write lock through persistence and migration so each
            // committed revocation is applied before the next MCP write can commit.
            let mut slot = mcp.slot.blocking_write();
            let cfg = mcp.config_store.try_update(|cfg| update(&mut cfg.mcp))?;
            Ok(mcp.reconfigure_slot(&mut slot, cfg.mcp))
        })
        .await
        .map_err(|err| ConfigUpdateError::Persist(err.into()))?
    }

    #[cfg(test)]
    fn reconfigure(&self) -> CatalogMcpStatus {
        let mut slot = self.slot.blocking_write();
        self.reconfigure_slot(&mut slot, self.config_store.get().mcp)
    }

    fn reconfigure_slot(&self, slot: &mut McpRuntimeSlot, cfg: McpConfig) -> CatalogMcpStatus {
        if !cfg.enabled {
            slot.active = None;
            slot.last_error = None;
            return self.status_from_slot(slot);
        }
        let image_max_bytes = cfg.image_max_bytes;
        let server_name = cfg.effective_server_name();
        let tool_spec = cfg.effective_tool_spec();
        let oauth_res = match slot.active.as_ref() {
            Some(prev) => prev.oauth.new_migrating_from(cfg),
            None => oauth::OAuth::new(cfg),
        };
        match oauth_res {
            Ok(oauth) => {
                let tools = tools::CatalogTools::new(
                    Arc::clone(&self.config_store),
                    Arc::clone(&self.search),
                    Arc::clone(&self.image_fetcher),
                    oauth.origin.clone(),
                    image_max_bytes,
                    server_name,
                    tool_spec,
                );
                let public_authority = oauth
                    .origin
                    .strip_prefix("https://")
                    .expect("validated MCP origin");
                let transport =
                    StreamableHttpServerConfig::default().with_allowed_hosts([public_authority]);
                let service = StreamableHttpService::new(
                    {
                        let tools = tools.clone();
                        move || Ok(tools.clone())
                    },
                    Arc::new(NeverSessionManager::default()),
                    transport
                        .with_legacy_session_mode(false)
                        .with_json_response(true)
                        .with_max_request_body_bytes(16 * 1024),
                );
                slot.active = Some(Arc::new(ActiveMcp {
                    oauth,
                    tools,
                    service,
                }));
                slot.last_error = None;
            }
            Err(error) => {
                tracing::error!(%error, "Invalid MCP configuration");
                slot.active = None;
                slot.last_error = Some(error.to_string());
            }
        }
        self.status_from_slot(slot)
    }

    pub async fn status(&self) -> CatalogMcpStatus {
        let slot = self.slot.read().await;
        self.status_from_slot(&slot)
    }

    fn status_from_slot(&self, slot: &McpRuntimeSlot) -> CatalogMcpStatus {
        let cfg = self.config_store.get().mcp;
        let active = slot.active.is_some();
        let last_error = slot.last_error.clone();
        let endpoint_url = slot
            .active
            .as_ref()
            .map(|a| a.oauth.resource.clone())
            .or_else(|| cfg.origin().ok().map(|origin| format!("{origin}/mcp")));
        let snapshot = slot
            .active
            .as_ref()
            .map(|a| a.oauth.snapshot())
            .unwrap_or_default();

        let tokens: Vec<CatalogMcpTokenDto> = cfg
            .tokens
            .iter()
            .map(|(id, tok)| {
                let grants = snapshot.per_token_grants.get(id).copied().unwrap_or(0);
                tok.to_dto(id, grants)
            })
            .collect();

        let config = cfg.to_admin_dto();
        CatalogMcpStatus {
            config_revision: config_revision(&config),
            config,
            default_instructions: config::DEFAULT_MCP_INSTRUCTIONS.to_owned(),
            default_tool_descriptions: config::ToolDescriptionsConfig::defaults_dto(),
            tokens,
            dynamic_client_count: snapshot.dynamic_client_count,
            active,
            endpoint_url,
            last_error,
            active_public_grants: snapshot.active_public_grants,
            active_dedicated_grants: snapshot.active_dedicated_grants,
            pending_authorizations: snapshot.pending_authorizations,
        }
    }

    pub async fn dynamic_clients(
        &self,
        page: usize,
        page_size: usize,
    ) -> CatalogMcpDynamicClientPage {
        self.with_active_oauth(|oauth| oauth.dynamic_clients(page, page_size))
            .await
            .unwrap_or(CatalogMcpDynamicClientPage {
                clients: Vec::new(),
                total: 0,
                page: 1,
                page_size,
            })
    }

    pub async fn revoke_sessions(&self, revoke_dynamic_clients: bool) -> CatalogMcpStatus {
        let mut slot = self.slot.write().await;
        if let Some(active) = slot.active.as_mut() {
            active.oauth.revoke_all(revoke_dynamic_clients);
        }
        self.status_from_slot(&slot)
    }

    async fn with_active_oauth<T>(&self, f: impl FnOnce(&oauth::OAuth) -> T) -> Option<T> {
        let slot = self.slot.read().await;
        let active = slot.active.as_ref()?;
        Some(f(&active.oauth))
    }

    #[cfg(test)]
    async fn active(&self) -> Option<Arc<ActiveMcp>> {
        self.slot.read().await.active.clone()
    }

    pub fn generate_dedicated_token() -> (String, String) {
        let plaintext = format!("l4amcp_{}", crate::auth::generate_token());
        let sha256_hex = hex::encode(Sha256::digest(plaintext.as_bytes()));
        (plaintext, sha256_hex)
    }

    pub fn build_new_token_config(
        req: &AdminCreateMcpTokenRequest,
        token_sha256: String,
    ) -> Result<(String, TokenConfig)> {
        let id = req.id.trim().to_owned();
        config::validate_token_id(&id)?;
        let quotas = req
            .quotas
            .as_ref()
            .map(|list| list.iter().copied().map(Into::into).collect());
        let token_cfg = TokenConfig {
            token_sha256,
            allow_hybrid: req.allow_hybrid,
            allow_images: req.allow_images,
            allow_direct_bearer: req.allow_direct_bearer,
            max_results: req.max_results,
            max_page: req.max_page,
            quotas,
        };
        token_cfg
            .policy()
            .validate()
            .map_err(|_| anyhow::anyhow!("Token 配额或分页参数无效（窗口时间需唯一且大于 0）"))?;
        Ok((id, token_cfg))
    }

    pub fn apply_token_update(
        existing: &mut TokenConfig,
        req: &AdminUpdateMcpTokenRequest,
    ) -> Result<()> {
        let mut next = existing.clone();
        next.allow_hybrid = req.allow_hybrid;
        next.allow_images = req.allow_images;
        next.allow_direct_bearer = req.allow_direct_bearer;
        next.max_results = Some(req.max_results);
        next.max_page = Some(req.max_page);
        next.quotas = Some(req.quotas.iter().copied().map(Into::into).collect());
        next.policy()
            .validate()
            .map_err(|_| anyhow::anyhow!("Token 配额或分页参数无效（窗口时间需唯一且大于 0）"))?;
        *existing = next;
        Ok(())
    }

    pub fn ensure_can_delete_token(cfg: &McpConfig, token_id: &str) -> Result<()> {
        ensure!(
            cfg.tokens.contains_key(token_id),
            "专用 Token 不存在: {token_id}"
        );
        if cfg.enabled && !cfg.public.enabled && cfg.tokens.len() <= 1 {
            anyhow::bail!(
                "当前已启用 MCP 且关闭了 Public 授权，无法删除最后一个专用 Token；请先开启 Public 或关闭 MCP"
            );
        }
        Ok(())
    }
}

pub(crate) fn config_revision(config: &impl serde::Serialize) -> String {
    let bytes = serde_json::to_vec(config).expect("MCP configuration is serializable");
    format!("\"{}\"", hex::encode(Sha256::digest(bytes)))
}

pub(crate) fn router(mcp: Arc<McpService>) -> Router {
    let protected = Router::new()
        .route("/mcp", any(mcp_endpoint))
        .with_state(Arc::clone(&mcp));
    let authorization = Router::new()
        .route(oauth::RESOURCE_METADATA, get(resource_metadata))
        .route(
            "/.well-known/oauth-protected-resource",
            get(resource_metadata),
        )
        .route(oauth::AUTH_METADATA, get(auth_metadata))
        .route(oauth::AUTHORIZE, get(authorize).post(approve))
        .route(oauth::TOKEN, post(exchange))
        .route(oauth::REGISTER, post(register))
        .layer(DefaultBodyLimit::max(8 * 1024))
        .with_state(Arc::clone(&mcp));
    Router::new()
        .merge(protected)
        .merge(authorization)
        .layer(middleware::from_fn_with_state(mcp, protect_response))
}

async fn mcp_endpoint(State(mcp): State<Arc<McpService>>, mut request: Request) -> Response {
    let (credential, active) = {
        let slot = mcp.slot.read().await;
        let Some(active) = slot.active.as_ref() else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let credential = oauth::BearerCredential::from_headers(request.headers());
        let Some(credential) =
            credential.filter(|credential| active.oauth.authenticate(credential).is_some())
        else {
            return active
                .oauth
                .challenge(request.headers().contains_key(header::AUTHORIZATION));
        };
        (credential, Arc::clone(active))
    };
    request.headers_mut().remove(header::AUTHORIZATION);
    request.headers_mut().remove(header::COOKIE);
    request
        .extensions_mut()
        .insert(McpRequestAuth { mcp, credential });
    active.service.handle(request).await.into_response()
}

async fn resource_metadata(State(mcp): State<Arc<McpService>>) -> Response {
    mcp.with_active_oauth(|oauth| oauth::resource_metadata(oauth).into_response())
        .await
        .unwrap_or_else(|| StatusCode::NOT_FOUND.into_response())
}

async fn auth_metadata(State(mcp): State<Arc<McpService>>) -> Response {
    mcp.with_active_oauth(|oauth| oauth::auth_metadata(oauth).into_response())
        .await
        .unwrap_or_else(|| StatusCode::NOT_FOUND.into_response())
}

async fn authorize(
    State(mcp): State<Arc<McpService>>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    mcp.with_active_oauth(|oauth| oauth::authorize(oauth, peer, headers, uri))
        .await
        .unwrap_or_else(|| StatusCode::NOT_FOUND.into_response())
}

async fn approve(
    State(mcp): State<Arc<McpService>>,
    headers: HeaderMap,
    form: Result<Form<oauth::Consent>, FormRejection>,
) -> Response {
    mcp.with_active_oauth(|oauth| oauth::approve(oauth, headers, form))
        .await
        .unwrap_or_else(|| StatusCode::NOT_FOUND.into_response())
}

async fn exchange(
    State(mcp): State<Arc<McpService>>,
    form: Result<Form<oauth::TokenRequest>, FormRejection>,
) -> Response {
    mcp.with_active_oauth(|oauth| oauth::exchange(oauth, form))
        .await
        .unwrap_or_else(|| StatusCode::NOT_FOUND.into_response())
}

async fn register(
    State(mcp): State<Arc<McpService>>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    payload: Result<Json<oauth::ClientRegistrationRequest>, JsonRejection>,
) -> Response {
    mcp.with_active_oauth(|oauth| oauth::register(oauth, peer, headers, payload))
        .await
        .unwrap_or_else(|| StatusCode::NOT_FOUND.into_response())
}

async fn protect_response(
    State(mcp): State<Arc<McpService>>,
    request: Request,
    next: Next,
) -> Response {
    let mut response = match mcp.with_active_oauth(|oauth| oauth.origin.clone()).await {
        None => StatusCode::NOT_FOUND.into_response(),
        Some(expected_origin) => {
            let mut origins = request.headers().get_all(header::ORIGIN).iter();
            if origins
                .next()
                .is_some_and(|origin| origin.as_bytes() != expected_origin.as_bytes())
                || origins.next().is_some()
            {
                StatusCode::FORBIDDEN.into_response()
            } else {
                next.run(request).await
            }
        }
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::CatalogConfig, db::ServerRepo, upstream::MockWorkshopUpstream, ServerState,
    };
    use axum::http::Request as HttpRequest;
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use std::sync::Barrier;
    use tower::ServiceExt;

    fn build_test_mcp_service() -> Arc<McpService> {
        let cfg: CatalogConfig = toml::from_str(
            r#"
            [mcp]
            enabled = true
            origin = "https://catalog.example.test:8443"
            [mcp.public]
            enabled = true
            [mcp.clients.test]
            redirect_uris = ["http://127.0.0.1/callback"]
            "#,
        )
        .unwrap();
        let store = Arc::new(CatalogConfigStore::new(None, cfg));
        let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
        let upstream = Arc::new(MockWorkshopUpstream::new());
        ServerState::with_components(store, repo, upstream).mcp
    }

    async fn issue_public_auth_code(mcp: &Arc<McpService>, verifier: &str) -> String {
        let app = router(Arc::clone(mcp));
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier));
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("response_type", "code")
            .append_pair("client_id", "test")
            .append_pair("redirect_uri", "http://127.0.0.1:51687/callback")
            .append_pair("resource", "https://catalog.example.test:8443/mcp")
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .finish();
        let auth_uri = format!("/mcp/oauth/authorize?{query}");
        let consent = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method("GET")
                    .uri(auth_uri)
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(consent.status(), StatusCode::OK);
        let cookie = consent.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let html = String::from_utf8(
            axum::body::to_bytes(consent.into_body(), 256 * 1024)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        let form_id = html
            .split(r#"name="form_id" value=""#)
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .to_owned();

        let body = format!("form_id={form_id}&action=public");
        let approve_resp = app
            .oneshot(
                HttpRequest::builder()
                    .method("POST")
                    .uri("/mcp/oauth/authorize")
                    .header(header::COOKIE, cookie)
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(axum::body::Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(approve_resp.status(), StatusCode::OK);
        let cb_html = String::from_utf8(
            axum::body::to_bytes(approve_resp.into_body(), 256 * 1024)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        let href = cb_html
            .split(r#"id="callback" href=""#)
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .replace("&amp;", "&");
        url::Url::parse(&href)
            .unwrap()
            .query_pairs()
            .find(|(k, _)| k == "code")
            .unwrap()
            .1
            .into_owned()
    }

    async fn exchange_form(
        mcp: &Arc<McpService>,
        token_body: String,
    ) -> (StatusCode, serde_json::Value) {
        let resp = router(Arc::clone(mcp))
            .oneshot(
                HttpRequest::builder()
                    .method("POST")
                    .uri("/mcp/oauth/token")
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(axum::body::Body::from(token_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = resp.status();
        let payload: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(resp.into_body(), 64 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        (status, payload)
    }

    async fn issue_public_access_token(mcp: &Arc<McpService>) -> String {
        let verifier = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
        let code = issue_public_auth_code(mcp, verifier).await;
        let token_body = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("grant_type", "authorization_code")
            .append_pair("client_id", "test")
            .append_pair("redirect_uri", "http://127.0.0.1:51687/callback")
            .append_pair("resource", "https://catalog.example.test:8443/mcp")
            .append_pair("code", &code)
            .append_pair("code_verifier", verifier)
            .finish();
        let (status, payload) = exchange_form(mcp, token_body).await;
        assert_eq!(status, StatusCode::OK);
        payload["access_token"].as_str().unwrap().to_owned()
    }

    #[tokio::test]
    async fn image_calls_share_download_permits_across_hot_reload() {
        let mcp = build_test_mcp_service();
        let (token, token_sha256) = McpService::generate_dedicated_token();
        mcp.update_config(move |cfg| {
            cfg.tokens.insert(
                "image-reader".into(),
                TokenConfig {
                    token_sha256,
                    allow_hybrid: false,
                    allow_images: true,
                    allow_direct_bearer: true,
                    max_results: None,
                    max_page: None,
                    quotas: None,
                },
            );
            Ok(())
        })
        .await
        .unwrap();

        let call_image = || async {
            let response = router(Arc::clone(&mcp))
                .oneshot(
                    HttpRequest::builder()
                        .method("POST")
                        .uri("/mcp")
                        .header(header::HOST, "catalog.example.test:8443")
                        .header(header::AUTHORIZATION, format!("Bearer {token}"))
                        .header(header::CONTENT_TYPE, "application/json")
                        .header(header::ACCEPT, "application/json, text/event-stream")
                        .header("MCP-Protocol-Version", "2025-11-25")
                        .body(axum::body::Body::from(
                            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"catalog_get_image","arguments":{"workshopId":"42","imageIndex":0}}}"#,
                        ))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let content = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            serde_json::from_slice::<serde_json::Value>(&content).unwrap()["result"]
                ["structuredContent"]["code"]
                .clone()
        };
        let in_flight = mcp.image_slots.try_acquire_many(4).unwrap();
        assert_eq!(call_image().await, "image_busy");
        mcp.update_config(|cfg| {
            cfg.server_name = Some("Reloaded catalog".into());
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(call_image().await, "image_busy");
        drop(in_flight);
        assert_eq!(call_image().await, "not_found");
    }

    #[tokio::test]
    async fn overlapping_config_writes_apply_public_revocation_before_reenable() {
        let mcp = build_test_mcp_service();
        mcp.update_config(|cfg| {
            let (_, token_sha256) = McpService::generate_dedicated_token();
            cfg.tokens.insert(
                "dedicated".into(),
                TokenConfig {
                    token_sha256,
                    allow_hybrid: false,
                    allow_images: false,
                    allow_direct_bearer: false,
                    max_results: None,
                    max_page: None,
                    quotas: None,
                },
            );
            Ok(())
        })
        .await
        .unwrap();
        let token = issue_public_access_token(&mcp).await;
        let (disabling_tx, disabling_rx) = tokio::sync::oneshot::channel();
        let (commit_tx, commit_rx) = tokio::sync::oneshot::channel();
        let disable = tokio::spawn({
            let mcp = Arc::clone(&mcp);
            async move {
                mcp.update_config(|cfg| {
                    cfg.public.enabled = false;
                    disabling_tx.send(()).unwrap();
                    commit_rx.blocking_recv().unwrap();
                    Ok(())
                })
                .await
                .unwrap()
            }
        });
        disabling_rx.await.unwrap();

        let enable = mcp.update_config(|cfg| {
            cfg.public.enabled = true;
            Ok(())
        });
        tokio::pin!(enable);
        assert!(futures_util::poll!(&mut enable).is_pending());
        commit_tx.send(()).unwrap();
        let (disabled, enabled) = tokio::join!(disable, enable);
        let disabled = disabled.unwrap();
        let enabled = enabled.unwrap();
        assert!(!disabled.config.public.enabled);
        assert_eq!(disabled.active_public_grants, 0);
        assert!(enabled.config.public.enabled);
        assert_eq!(enabled.active_public_grants, 0);
        let headers = [(
            header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        )]
        .into_iter()
        .collect();
        let credential = oauth::BearerCredential::from_headers(&headers).unwrap();
        assert!(mcp
            .active()
            .await
            .unwrap()
            .oauth
            .authenticate(&credential)
            .is_none());
    }

    #[tokio::test]
    async fn tool_dispatch_rechecks_oauth_after_reading_the_request_body() {
        let mcp = build_test_mcp_service();
        let app = router(Arc::clone(&mcp));
        let token = issue_public_access_token(&mcp).await;
        let payload = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"catalog_get_item","arguments":{"workshopId":"42"}}}"#;
        let request = || {
            HttpRequest::builder()
                .method("POST")
                .uri("/mcp")
                .header(header::HOST, "catalog.example.test:8443")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ACCEPT, "application/json, text/event-stream")
                .header("MCP-Protocol-Version", "2025-11-25")
        };
        let baseline = app
            .clone()
            .oneshot(request().body(axum::body::Body::from(payload)).unwrap())
            .await
            .unwrap();
        assert_eq!(baseline.status(), StatusCode::OK);
        let content = axum::body::to_bytes(baseline.into_body(), 4096)
            .await
            .unwrap();
        assert!(
            serde_json::from_slice::<serde_json::Value>(&content).unwrap()["result"].is_object()
        );

        let (reading_tx, reading_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        let body = axum::body::Body::from_stream(futures_util::stream::once(async move {
            reading_tx.send(()).unwrap();
            release_rx.await.unwrap();
            Ok::<_, std::convert::Infallible>(payload)
        }));
        let response = tokio::spawn(app.oneshot(request().body(body).unwrap()));
        reading_rx.await.unwrap();
        assert_eq!(mcp.revoke_sessions(false).await.active_public_grants, 0);
        release_tx.send(()).unwrap();

        let response = response.await.unwrap().unwrap();
        let content = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&content).unwrap();
        assert!(payload.get("result").is_none());
        assert_eq!(payload["error"]["code"], -32001);
    }

    #[tokio::test]
    async fn oauth_charge_rejects_a_grant_revoked_after_dispatch_authorization() {
        let mcp = build_test_mcp_service();
        let token = issue_public_access_token(&mcp).await;
        let headers = [(
            header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        )]
        .into_iter()
        .collect();
        let credential = oauth::BearerCredential::from_headers(&headers).unwrap();
        let active = mcp.active().await.unwrap();
        let principal = active.oauth.authenticate(&credential).unwrap();

        mcp.revoke_sessions(false).await;
        assert!(matches!(
            active.oauth.charge(&credential, &principal),
            Err(oauth::ChargeError::Unauthorized)
        ));
    }

    #[tokio::test]
    async fn revoke_sessions_serializes_with_concurrent_reconfigure() {
        for reconfigure_first in [true, false] {
            let mcp = build_test_mcp_service();
            let access = issue_public_access_token(&mcp).await;
            let mut headers = HeaderMap::new();
            headers.insert(
                header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {access}")).unwrap(),
            );
            assert!(mcp
                .active()
                .await
                .unwrap()
                .oauth
                .authenticate(&oauth::BearerCredential::from_headers(&headers).unwrap())
                .is_some());

            // Hold old runtime mutex briefly so the first operation pauses inside slot.write()
            // while the concurrent operation queues on slot.write().
            let old_active = mcp.active().await.unwrap();
            let rt_guard = old_active.oauth.runtime_lock_for_test();

            let barrier = Arc::new(Barrier::new(3));
            let mcp_reconf = Arc::clone(&mcp);
            let b_reconf = Arc::clone(&barrier);
            let t_reconf = std::thread::spawn(move || {
                b_reconf.wait();
                if !reconfigure_first {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                mcp_reconf.reconfigure()
            });

            let mcp_revoke = Arc::clone(&mcp);
            let b_revoke = Arc::clone(&barrier);
            let t_revoke = std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .build()
                    .unwrap();
                b_revoke.wait();
                if reconfigure_first {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                rt.block_on(mcp_revoke.revoke_sessions(false))
            });

            barrier.wait();
            std::thread::sleep(std::time::Duration::from_millis(60));
            drop(rt_guard);

            let _reconf_status = t_reconf.join().unwrap();
            let revoke_status = t_revoke.join().unwrap();
            assert_eq!(revoke_status.active_public_grants, 0);
            assert_eq!(mcp.status().await.active_public_grants, 0);
            assert!(
                mcp.active().await
                    .unwrap()
                    .oauth
                    .authenticate(&oauth::BearerCredential::from_headers(&headers).unwrap())
                    .is_none(),
                "revoked access token must never survive concurrent reconfigure (reconfigure_first={reconfigure_first})"
            );
        }
    }

    #[tokio::test]
    async fn oauth_exchange_serializes_with_concurrent_reconfigure() {
        let verifier = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
        for reconfigure_first in [true, false] {
            let mcp = build_test_mcp_service();
            let code = issue_public_auth_code(&mcp, verifier).await;

            // 1. Overlap authorization_code exchange with same-origin reconfigure.
            let old_active = mcp.active().await.unwrap();
            let rt_guard = old_active.oauth.runtime_lock_for_test();
            let barrier = Arc::new(Barrier::new(3));

            let mcp_reconf = Arc::clone(&mcp);
            let b_reconf = Arc::clone(&barrier);
            let t_reconf = std::thread::spawn(move || {
                b_reconf.wait();
                if !reconfigure_first {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                mcp_reconf.reconfigure()
            });

            let mcp_exch = Arc::clone(&mcp);
            let b_exch = Arc::clone(&barrier);
            let code_body = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("grant_type", "authorization_code")
                .append_pair("client_id", "test")
                .append_pair("redirect_uri", "http://127.0.0.1:51687/callback")
                .append_pair("resource", "https://catalog.example.test:8443/mcp")
                .append_pair("code", &code)
                .append_pair("code_verifier", verifier)
                .finish();
            let t_exch = std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                b_exch.wait();
                if reconfigure_first {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                rt.block_on(exchange_form(&mcp_exch, code_body))
            });

            barrier.wait();
            std::thread::sleep(std::time::Duration::from_millis(60));
            drop(rt_guard);

            let _ = t_reconf.join().unwrap();
            let (status1, body1) = t_exch.join().unwrap();
            assert_eq!(status1, StatusCode::OK);
            let access1 = body1["access_token"].as_str().unwrap().to_owned();
            let refresh1 = body1["refresh_token"].as_str().unwrap().to_owned();

            let mut headers1 = HeaderMap::new();
            headers1.insert(
                header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {access1}")).unwrap(),
            );
            assert!(
                mcp.active().await
                    .unwrap()
                    .oauth
                    .authenticate(&oauth::BearerCredential::from_headers(&headers1).unwrap())
                    .is_some(),
                "newly exchanged access token must be recognized after concurrent reconfigure (reconfigure_first={reconfigure_first})"
            );

            // 2. Overlap refresh_token rotation with another same-origin reconfigure.
            let old_active2 = mcp.active().await.unwrap();
            let rt_guard2 = old_active2.oauth.runtime_lock_for_test();
            let barrier2 = Arc::new(Barrier::new(3));

            let mcp_reconf2 = Arc::clone(&mcp);
            let b_reconf2 = Arc::clone(&barrier2);
            let t_reconf2 = std::thread::spawn(move || {
                b_reconf2.wait();
                if !reconfigure_first {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                mcp_reconf2.reconfigure()
            });

            let mcp_rot = Arc::clone(&mcp);
            let b_rot = Arc::clone(&barrier2);
            let refresh1_for_rot = refresh1.clone();
            let refresh_body = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("grant_type", "refresh_token")
                .append_pair("client_id", "test")
                .append_pair("resource", "https://catalog.example.test:8443/mcp")
                .append_pair("refresh_token", &refresh1_for_rot)
                .finish();
            let t_rot = std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                b_rot.wait();
                if reconfigure_first {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                rt.block_on(exchange_form(&mcp_rot, refresh_body))
            });

            barrier2.wait();
            std::thread::sleep(std::time::Duration::from_millis(60));
            drop(rt_guard2);

            let _ = t_reconf2.join().unwrap();
            let (status2, body2) = t_rot.join().unwrap();
            assert_eq!(status2, StatusCode::OK);
            let access2 = body2["access_token"].as_str().unwrap().to_owned();
            let mut headers2 = HeaderMap::new();
            headers2.insert(
                header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {access2}")).unwrap(),
            );
            assert!(
                mcp.active()
                    .await
                    .unwrap()
                    .oauth
                    .authenticate(&oauth::BearerCredential::from_headers(&headers2).unwrap())
                    .is_some(),
                "rotated access token must be recognized after concurrent reconfigure"
            );

            // Replaying refresh1 must be treated as already used (revoking the grant).
            let replay_body = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("grant_type", "refresh_token")
                .append_pair("client_id", "test")
                .append_pair("resource", "https://catalog.example.test:8443/mcp")
                .append_pair("refresh_token", &refresh1)
                .finish();
            let (replay_status, _) = exchange_form(&mcp, replay_body).await;
            assert_eq!(replay_status, StatusCode::BAD_REQUEST);
            assert!(mcp
                .active()
                .await
                .unwrap()
                .oauth
                .authenticate(&oauth::BearerCredential::from_headers(&headers2).unwrap())
                .is_none());
        }
    }
}
