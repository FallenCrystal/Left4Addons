mod config;
mod image;
mod oauth;
mod tools;

pub use config::McpConfig;

use crate::{
    config::{CatalogConfigStore, ConfigUpdateError},
    hybrid_search::HybridSearchService,
};
use anyhow::Result;
use axum::{
    extract::{
        rejection::{FormRejection, JsonRejection},
        DefaultBodyLimit, Form, Request, State,
    },
    http::{header, HeaderValue, StatusCode, Uri},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{any, get, post},
    Json, Router,
};
use l4a_protocol::CatalogMcpStatus;
use rmcp::transport::streamable_http_server::{
    session::never::NeverSessionManager, StreamableHttpServerConfig, StreamableHttpService,
};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tokio::sync::{RwLock, Semaphore};

struct ActiveMcp {
    origin: String,
    resource: String,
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
    image_slots: Arc<Semaphore>,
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
            image_slots: Arc::new(Semaphore::new(4)),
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
            let mut slot = mcp.slot.blocking_write();
            let cfg = mcp.config_store.try_update(|cfg| update(&mut cfg.mcp))?;
            Ok(mcp.reconfigure_slot(&mut slot, cfg.mcp))
        })
        .await
        .map_err(|err| ConfigUpdateError::Persist(err.into()))?
    }

    fn reconfigure_slot(&self, slot: &mut McpRuntimeSlot, cfg: McpConfig) -> CatalogMcpStatus {
        if !cfg.enabled {
            slot.active = None;
            slot.last_error = None;
            return self.status_from_slot(slot);
        }
        if let Err(error) = cfg.validate() {
            tracing::error!(%error, "Invalid MCP configuration");
            slot.active = None;
            slot.last_error = Some(error.to_string());
            return self.status_from_slot(slot);
        }

        let origin = cfg.origin().expect("validated MCP origin");
        let resource = format!("{origin}/mcp");
        let server_name = cfg.effective_server_name();
        let tool_spec = cfg.effective_tool_spec();
        let tools = tools::CatalogTools::new(
            Arc::clone(&self.config_store),
            Arc::clone(&self.search),
            Arc::clone(&self.image_fetcher),
            Arc::clone(&self.image_slots),
            cfg.allow_hybrid,
            cfg.allow_images,
            cfg.max_results,
            cfg.max_page,
            cfg.image_max_bytes,
            server_name,
            tool_spec,
        );
        let public_authority = origin
            .strip_prefix("https://")
            .expect("validated MCP origin");
        let transport =
            StreamableHttpServerConfig::default().with_allowed_hosts([public_authority]);
        let service = StreamableHttpService::new(
            move || Ok(tools.clone()),
            Arc::new(NeverSessionManager::default()),
            transport
                .with_legacy_session_mode(false)
                .with_json_response(true)
                .with_max_request_body_bytes(16 * 1024),
        );
        slot.active = Some(Arc::new(ActiveMcp {
            origin,
            resource,
            service,
        }));
        slot.last_error = None;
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
            .map(|a| a.resource.clone())
            .or_else(|| cfg.origin().ok().map(|origin| format!("{origin}/mcp")));

        let config = cfg.to_admin_dto();
        CatalogMcpStatus {
            config_revision: config_revision(&config),
            config,
            default_instructions: config::DEFAULT_MCP_INSTRUCTIONS.to_owned(),
            default_tool_descriptions: config::ToolDescriptionsConfig::defaults_dto(),
            active,
            endpoint_url,
            last_error,
        }
    }

    async fn active_origin(&self) -> Option<String> {
        self.slot
            .read()
            .await
            .active
            .as_ref()
            .map(|a| a.origin.clone())
    }
}

pub(crate) fn config_revision(config: &impl serde::Serialize) -> String {
    let bytes = serde_json::to_vec(config).expect("MCP configuration is serializable");
    format!("\"{}\"", hex::encode(Sha256::digest(bytes)))
}

pub(crate) fn router(mcp: Arc<McpService>) -> Router {
    let endpoint = Router::new()
        .route("/mcp", any(mcp_endpoint))
        .with_state(Arc::clone(&mcp));
    let oauth_compat = Router::new()
        .route(oauth::RESOURCE_METADATA, get(resource_metadata))
        .route(
            "/.well-known/oauth-protected-resource",
            get(resource_metadata),
        )
        .route(oauth::AUTH_METADATA, get(auth_metadata))
        .route(oauth::AUTHORIZE, get(authorize))
        .route(oauth::TOKEN, post(exchange))
        .route(oauth::REGISTER, post(register))
        .layer(DefaultBodyLimit::max(8 * 1024))
        .with_state(Arc::clone(&mcp));
    Router::new()
        .merge(endpoint)
        .merge(oauth_compat)
        .layer(middleware::from_fn_with_state(mcp, protect_response))
}

async fn mcp_endpoint(State(mcp): State<Arc<McpService>>, mut request: Request) -> Response {
    let active = {
        let slot = mcp.slot.read().await;
        let Some(active) = slot.active.as_ref() else {
            return StatusCode::NOT_FOUND.into_response();
        };
        Arc::clone(active)
    };
    request.headers_mut().remove(header::AUTHORIZATION);
    request.headers_mut().remove(header::COOKIE);
    active.service.handle(request).await.into_response()
}

async fn resource_metadata(State(mcp): State<Arc<McpService>>) -> Response {
    mcp.active_origin()
        .await
        .map(|origin| oauth::resource_metadata(&origin).into_response())
        .unwrap_or_else(|| StatusCode::NOT_FOUND.into_response())
}

async fn auth_metadata(State(mcp): State<Arc<McpService>>) -> Response {
    mcp.active_origin()
        .await
        .map(|origin| oauth::auth_metadata(&origin).into_response())
        .unwrap_or_else(|| StatusCode::NOT_FOUND.into_response())
}

async fn authorize(State(mcp): State<Arc<McpService>>, uri: Uri) -> Response {
    mcp.active_origin()
        .await
        .map(|origin| oauth::authorize(&origin, uri))
        .unwrap_or_else(|| StatusCode::NOT_FOUND.into_response())
}

async fn exchange(
    State(mcp): State<Arc<McpService>>,
    form: Result<Form<oauth::TokenRequest>, FormRejection>,
) -> Response {
    if mcp.active_origin().await.is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    oauth::exchange(form)
}

async fn register(
    State(mcp): State<Arc<McpService>>,
    payload: Result<Json<oauth::ClientRegistrationRequest>, JsonRejection>,
) -> Response {
    if mcp.active_origin().await.is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    oauth::register(payload)
}

async fn protect_response(
    State(mcp): State<Arc<McpService>>,
    request: Request,
    next: Next,
) -> Response {
    let mut response = match mcp.active_origin().await {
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
    use tower::ServiceExt;

    fn build_test_mcp_service() -> Arc<McpService> {
        let cfg: CatalogConfig = toml::from_str(
            r#"
            [mcp]
            enabled = true
            origin = "https://catalog.example.test:8443"
            allow_images = true
            "#,
        )
        .unwrap();
        let store = Arc::new(CatalogConfigStore::new(None, cfg));
        let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
        let upstream = Arc::new(MockWorkshopUpstream::new());
        ServerState::with_components(store, repo, upstream).mcp
    }

    #[tokio::test]
    async fn image_calls_share_download_permits_across_hot_reload() {
        let mcp = build_test_mcp_service();

        let call_image = || async {
            let response = router(Arc::clone(&mcp))
                .oneshot(
                    HttpRequest::builder()
                        .method("POST")
                        .uri("/mcp")
                        .header(header::HOST, "catalog.example.test:8443")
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
}
