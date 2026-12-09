use crate::auth::{build_clear_session_cookie, build_session_cookie, AdminAuthManager};
use crate::config::{CatalogConfigStore, ConfigUpdateError};
use crate::db::{MigrationProgress, ServerRepo};
use crate::filter::FilterServiceError;
use crate::mcp::{self, McpService};
use crate::sync::with_catalog_source;
use crate::web_assets;
use crate::ServerState;
use axum::{
    extract::{
        rejection::JsonRejection, DefaultBodyLimit, FromRequest, Path, Query, Request, State,
    },
    http::{
        header::{ACCEPT_LANGUAGE, CACHE_CONTROL, IF_MATCH, SET_COOKIE, VARY},
        HeaderMap, HeaderName, HeaderValue, Method, StatusCode,
    },
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, patch, post},
    Json, Router,
};
use l4a_protocol::{
    AdminChangePasswordRequest, AdminCreateMcpTokenRequest, AdminFetchUpstreamRequest,
    AdminFetchUpstreamResponse, AdminItemDetailResponse, AdminItemOverrideRequest,
    AdminLoginRequest, AdminMcpTokenIssuedResponse, AdminRevokeMcpSessionsRequest,
    AdminSessionInfo, AdminUpdateMcpTokenRequest, AuditLogEntry, BatchItemsRequest,
    BatchItemsResponse, CatalogFilterConfigDto, CatalogFilterPublicInfo, CatalogFilterStatus,
    CatalogMcpConfigDto, CatalogMcpDynamicClientPage, CatalogMcpStatus, CatalogOverviewResponse,
    CatalogStats, CatalogSteamStatus, CatalogSyncConfigPatch, CatalogSyncStatus,
    FilterPredictRequest, FilterProbabilities, SearchQuery, SearchResponse, SetRefreshTokenRequest,
    StartCredentialsAuthRequest, SteamAuthFlowStatus, SubmitSteamGuardRequest,
    WorkshopCollectionRecord, WorkshopFileType, WorkshopId, WorkshopItemRecord, WorkshopItemStatus,
    CATALOG_FILTER_MAX_BODY_BYTES,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::str::FromStr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tower_http::{
    cors::CorsLayer,
    trace::{DefaultOnFailure, DefaultOnResponse, TraceLayer},
};
use tracing::Level;

const MAX_BATCH_SIZE: usize = 200;

#[derive(Clone)]
pub struct BootstrapRouterHandle {
    ready: Arc<OnceLock<Router>>,
    progress: Arc<MigrationProgress>,
}

impl BootstrapRouterHandle {
    pub fn progress(&self) -> &Arc<MigrationProgress> {
        &self.progress
    }

    pub fn mark_ready(&self, state: ServerState) {
        let _ = self.ready.set(router(state));
    }
}

#[derive(Clone)]
struct BootstrapState {
    config_store: Arc<CatalogConfigStore>,
    auth: Arc<AdminAuthManager>,
    progress: Arc<MigrationProgress>,
}

/// Builds a startup router that immediately serves `/admin/` static assets and admin session
/// login/status while SQLite is opening or migrating, then dispatches lock-free to the full
/// catalog router as soon as [`BootstrapRouterHandle::mark_ready`] is called.
pub fn build_bootstrap_router(
    config_store: Arc<CatalogConfigStore>,
    auth: Arc<AdminAuthManager>,
    initial_phase: impl Into<String>,
) -> (Router, BootstrapRouterHandle) {
    let progress = MigrationProgress::new(initial_phase);
    let ready = Arc::new(OnceLock::<Router>::new());
    let bstate = BootstrapState {
        config_store,
        auth,
        progress: Arc::clone(&progress),
    };

    let public_bootstrap = Router::new()
        .route("/api/v1/health", get(bootstrap_health))
        .layer(CorsLayer::permissive());

    let admin_bootstrap = Router::new()
        .route("/", get(web_assets::redirect_root_to_admin))
        .route("/admin", get(web_assets::serve_admin_index))
        .route("/admin/", get(web_assets::serve_admin_index))
        .route("/admin/{*path}", get(web_assets::serve_admin_asset))
        .route("/api/v1/admin/auth/login", post(bootstrap_admin_login))
        .route("/api/v1/admin/auth/logout", post(bootstrap_admin_logout))
        .route("/api/v1/admin/auth/me", get(bootstrap_admin_session_me))
        .route("/api/v1/admin/overview", get(bootstrap_admin_overview))
        .layer(middleware::from_fn_with_state(
            bstate.clone(),
            guard_bootstrap_admin_api,
        ));

    let bootstrap = Router::new()
        .merge(public_bootstrap)
        .merge(admin_bootstrap)
        .fallback(bootstrap_api_unavailable)
        .with_state(bstate)
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(access_log_span)
                .on_request(())
                .on_response(DefaultOnResponse::new().level(Level::INFO))
                .on_failure(DefaultOnFailure::new().level(Level::WARN)),
        );

    // Select the active router before matching a path so its parameters are captured only once.
    let ready_for_dispatch = Arc::clone(&ready);
    let app = Router::new().fallback_service(tower::service_fn(move |request: Request| {
        let active = ready_for_dispatch.get().unwrap_or(&bootstrap);
        tower::ServiceExt::oneshot(active.clone(), request)
    }));

    (app, BootstrapRouterHandle { ready, progress })
}

async fn guard_bootstrap_admin_api(
    State(state): State<BootstrapState>,
    request: Request,
    next: Next,
) -> Result<Response, (StatusCode, Json<Value>)> {
    let is_admin_api = request.uri().path().starts_with("/api/v1/admin/");
    if is_admin_api
        && !request.method().is_safe()
        && !state.auth.allows_admin_write(request.headers())
    {
        return Err(err_resp(
            StatusCode::FORBIDDEN,
            "管理员会话缺少有效的 CSRF 凭证",
        ));
    }
    let mut response = next.run(request).await;
    if is_admin_api {
        response
            .headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    Ok(response)
}

async fn bootstrap_health(State(state): State<BootstrapState>) -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({
            "status": "starting",
            "service": "l4a-server",
            "version": env!("CARGO_PKG_VERSION"),
            "phase": state.progress.get(),
        })),
    )
        .into_response()
}

async fn bootstrap_admin_login(
    State(state): State<BootstrapState>,
    Json(req): Json<AdminLoginRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    let session = state
        .auth
        .login(&req.username, &req.password)
        .map_err(|(c, m)| err_resp(c, m))?;
    let secure = !state.config_store.get().admin.allow_insecure_http;
    let cookie = build_session_cookie(&session.token, state.auth.session_ttl_secs(), secure);
    let mut headers = HeaderMap::new();
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        headers.insert(SET_COOKIE, val);
    }
    Ok((headers, Json(session)))
}

async fn bootstrap_admin_logout(
    State(state): State<BootstrapState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    state.auth.logout(&headers);
    let mut resp_headers = HeaderMap::new();
    let secure = !state.config_store.get().admin.allow_insecure_http;
    if let Ok(val) = HeaderValue::from_str(&build_clear_session_cookie(secure)) {
        resp_headers.insert(SET_COOKIE, val);
    }
    (resp_headers, Json(json!({ "ok": true })))
}

async fn bootstrap_admin_session_me(
    State(state): State<BootstrapState>,
    headers: HeaderMap,
) -> Json<AdminSessionInfo> {
    Json(state.auth.session_info(&headers))
}

async fn bootstrap_admin_overview(
    State(state): State<BootstrapState>,
    headers: HeaderMap,
) -> Result<Response, (StatusCode, Json<Value>)> {
    state
        .auth
        .verify_admin(&headers)
        .map_err(|(code, msg)| err_resp(code, msg))?;
    let phase = state.progress.get();
    Ok((
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({
            "starting": true,
            "phase": phase,
            "error": format!("数据库正在执行启动迁移：{phase}"),
        })),
    )
        .into_response())
}

async fn bootstrap_api_unavailable(
    State(state): State<BootstrapState>,
    request: Request,
) -> Result<Response, (StatusCode, Json<Value>)> {
    let path = request.uri().path();
    if path.starts_with("/api/v1/admin/") {
        if !request.method().is_safe() && !state.auth.allows_admin_write(request.headers()) {
            return Err(err_resp(
                StatusCode::FORBIDDEN,
                "管理员会话缺少有效的 CSRF 凭证",
            ));
        }
        state
            .auth
            .verify_admin(request.headers())
            .map_err(|(code, msg)| err_resp(code, msg))?;
    }
    let phase = state.progress.get();
    let mut resp = (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({
            "starting": true,
            "error": format!("缓存数据库正在启动迁移 ({phase})，请稍后重试"),
        })),
    )
        .into_response();
    if path.starts_with("/api/v1/admin/") {
        resp.headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    } else {
        resp.headers_mut().insert(
            axum::http::header::ACCESS_CONTROL_ALLOW_ORIGIN,
            HeaderValue::from_static("*"),
        );
    }
    Ok(resp)
}

#[derive(Clone)]
struct RouteState {
    server: ServerState,
}

impl RouteState {
    async fn db_read<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&ServerRepo) -> anyhow::Result<T> + Send + 'static,
    ) -> Result<T, (StatusCode, Json<Value>)> {
        self.server
            .repo
            .read_async(operation)
            .await
            .map_err(internal_err)
    }

    async fn db_admin_read<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&ServerRepo) -> anyhow::Result<T> + Send + 'static,
    ) -> Result<T, (StatusCode, Json<Value>)> {
        self.server
            .repo
            .read_admin_async(operation)
            .await
            .map_err(internal_err)
    }

    async fn db_write<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&ServerRepo) -> anyhow::Result<T> + Send + 'static,
    ) -> Result<T, (StatusCode, Json<Value>)> {
        self.server
            .repo
            .write_async(operation)
            .await
            .map_err(internal_err)
    }

    fn require_admin(&self, headers: &HeaderMap) -> Result<String, (StatusCode, Json<Value>)> {
        self.server
            .auth
            .verify_admin(headers)
            .map_err(|(code, msg)| err_resp(code, msg))
    }
}

pub fn router(state: ServerState) -> Router {
    let state = RouteState { server: state };
    let search_route = Router::new()
        .route("/api/v1/items/search", get(search_items))
        .layer(CorsLayer::permissive())
        .layer(middleware::from_fn(append_search_vary));

    let filter_predict_route = post(filter_predict)
        .layer(DefaultBodyLimit::max(CATALOG_FILTER_MAX_BODY_BYTES))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            guard_filter_enabled,
        ));
    let admin_filter_test_route = post(admin_test_filter)
        .layer(DefaultBodyLimit::max(CATALOG_FILTER_MAX_BODY_BYTES))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            guard_admin_filter_test,
        ));

    let public_routes = Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/items/batch", post(batch_items))
        .route("/api/v1/items/{workshop_id}", get(get_item))
        .route("/api/v1/collections/{collection_id}", get(get_collection))
        .route("/api/v1/filter/info", get(filter_info))
        .route("/api/v1/filter/predict", filter_predict_route)
        .layer(CorsLayer::permissive());

    let admin_routes = Router::new()
        .route("/", get(web_assets::redirect_root_to_admin))
        .route("/admin", get(web_assets::serve_admin_index))
        .route("/admin/", get(web_assets::serve_admin_index))
        .route("/admin/{*path}", get(web_assets::serve_admin_asset))
        .route("/api/v1/admin/auth/login", post(admin_login))
        .route("/api/v1/admin/auth/logout", post(admin_logout))
        .route("/api/v1/admin/auth/me", get(admin_session_me))
        .route("/api/v1/admin/auth/password", post(admin_change_password))
        .route("/api/v1/admin/overview", get(admin_overview))
        .route("/api/v1/admin/stats", get(admin_stats))
        .route("/api/v1/admin/audit", get(admin_list_audit))
        .route("/api/v1/admin/sync/status", get(admin_sync_status))
        .route("/api/v1/admin/config/sync", patch(admin_update_sync_config))
        .route("/api/v1/admin/sync/trigger", post(admin_trigger_sync))
        .route(
            "/api/v1/admin/sync/reset-cursor",
            post(admin_reset_backfill_cursor),
        )
        .route("/api/v1/admin/sync/fetch", post(admin_fetch_upstream))
        .route("/api/v1/admin/filter/status", get(admin_filter_status))
        .route(
            "/api/v1/admin/config/filter",
            patch(admin_update_filter_config),
        )
        .route("/api/v1/admin/filter/restart", post(admin_restart_filter))
        .route("/api/v1/admin/filter/test", admin_filter_test_route)
        .route("/api/v1/admin/mcp/status", get(admin_mcp_status))
        .route(
            "/api/v1/admin/mcp/dynamic-clients",
            get(admin_mcp_dynamic_clients),
        )
        .route("/api/v1/admin/config/mcp", patch(admin_update_mcp_config))
        .route("/api/v1/admin/mcp/tokens", post(admin_create_mcp_token))
        .route(
            "/api/v1/admin/mcp/token",
            patch(admin_update_mcp_token_by_query).delete(admin_delete_mcp_token_by_query),
        )
        .route(
            "/api/v1/admin/mcp/token/rotate",
            post(admin_rotate_mcp_token_by_query),
        )
        .route(
            "/api/v1/admin/mcp/tokens/{token_id}",
            patch(admin_update_mcp_token).delete(admin_delete_mcp_token),
        )
        .route(
            "/api/v1/admin/mcp/tokens/{token_id}/rotate",
            post(admin_rotate_mcp_token),
        )
        .route("/api/v1/admin/mcp/revoke", post(admin_revoke_mcp_sessions))
        .route("/api/v1/admin/steam/status", get(admin_steam_status))
        .route("/api/v1/admin/steam/reconnect", post(admin_steam_reconnect))
        .route(
            "/api/v1/admin/steam/auth/qr/start",
            post(admin_steam_start_qr),
        )
        .route(
            "/api/v1/admin/steam/auth/credentials",
            post(admin_steam_start_credentials),
        )
        .route(
            "/api/v1/admin/steam/auth/guard",
            post(admin_steam_submit_guard),
        )
        .route(
            "/api/v1/admin/steam/auth/token",
            post(admin_steam_set_token),
        )
        .route(
            "/api/v1/admin/steam/auth/anonymous",
            post(admin_steam_switch_anonymous),
        )
        .route("/api/v1/admin/items/search", get(admin_search_items))
        .route(
            "/api/v1/admin/items/{workshop_id}",
            get(admin_get_item_detail),
        )
        .route(
            "/api/v1/admin/items/{workshop_id}/refresh",
            post(admin_refresh_item),
        )
        .route(
            "/api/v1/admin/items/{workshop_id}/override",
            post(admin_override_item).delete(admin_clear_item_override),
        )
        .layer(middleware::from_fn_with_state(
            state.clone(),
            guard_admin_api,
        ));

    let mcp = crate::mcp::router(state.server.mcp.clone());
    Router::new()
        .merge(search_route)
        .merge(public_routes)
        .merge(admin_routes)
        .with_state(state)
        .merge(mcp)
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(access_log_span)
                .on_request(())
                .on_response(DefaultOnResponse::new().level(Level::INFO))
                .on_failure(DefaultOnFailure::new().level(Level::WARN)),
        )
}

/// Access-log span: method and path only. The query string is deliberately omitted because it
/// may carry search terms or credentials; `on_response` adds status and latency.
fn access_log_span(request: &Request) -> tracing::Span {
    let client = request
        .headers()
        .get("x-forwarded-for")
        .and_then(|value| value.to_str().ok())
        .map(|value| {
            value
                .split(',')
                .next()
                .unwrap_or_default()
                .trim()
                .to_string()
        })
        .or_else(|| {
            request
                .extensions()
                .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
                .map(|info| info.0.ip().to_string())
        })
        .unwrap_or_default();
    tracing::info_span!(
        target: "l4a::access",
        "http",
        method = %request.method(),
        path = %request.uri().path(),
        client = %client,
    )
}

async fn append_search_vary(request: Request, next: Next) -> Response {
    let should_vary = matches!(request.method(), &Method::GET | &Method::HEAD);
    let mut response = next.run(request).await;
    if !should_vary {
        return response;
    }
    let has_accept_lang = response
        .headers()
        .get_all(VARY)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(','))
        .any(|part| part.trim().eq_ignore_ascii_case("accept-language"));
    if !has_accept_lang {
        response
            .headers_mut()
            .append(VARY, HeaderValue::from_static("Accept-Language"));
    }
    response
}

type ApiResult<T> = Result<Json<T>, (StatusCode, Json<Value>)>;

async fn guard_admin_api(
    State(state): State<RouteState>,
    request: Request,
    next: Next,
) -> Result<Response, (StatusCode, Json<Value>)> {
    let is_admin_api = request.uri().path().starts_with("/api/v1/admin/");
    if is_admin_api
        && !request.method().is_safe()
        && !state.server.auth.allows_admin_write(request.headers())
    {
        return Err(err_resp(
            StatusCode::FORBIDDEN,
            "管理员会话缺少有效的 CSRF 凭证",
        ));
    }
    let mut response = next.run(request).await;
    if is_admin_api {
        response
            .headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    Ok(response)
}

fn err_resp(status: StatusCode, message: impl Into<String>) -> (StatusCode, Json<Value>) {
    (status, Json(json!({ "error": message.into() })))
}

fn internal_err(err: anyhow::Error) -> (StatusCode, Json<Value>) {
    tracing::error!(error = %err, "l4a-server internal error");
    err_resp(StatusCode::INTERNAL_SERVER_ERROR, "服务端内部错误")
}

fn search_err(err: anyhow::Error) -> (StatusCode, Json<Value>) {
    if let Some(aborted) = err
        .chain()
        .find_map(|cause| cause.downcast_ref::<crate::db::QueryAbortedError>())
    {
        tracing::warn!(error = %aborted, "Search request aborted due to concurrency limit or timeout");
        return match aborted {
            crate::db::QueryAbortedError::Timeout => err_resp(
                StatusCode::SERVICE_UNAVAILABLE,
                "搜索耗时过长，请缩小关键词范围后重试",
            ),
            crate::db::QueryAbortedError::Busy => {
                err_resp(StatusCode::SERVICE_UNAVAILABLE, "搜索服务繁忙，请稍后重试")
            }
            crate::db::QueryAbortedError::Cancelled => {
                err_resp(StatusCode::SERVICE_UNAVAILABLE, "搜索请求已取消")
            }
        };
    }
    internal_err(err)
}

async fn health(State(state): State<RouteState>) -> ApiResult<Value> {
    let total_items = match state.server.repo.try_cached_total_items() {
        Some(total) => total,
        None => state.db_read(ServerRepo::total_items_count).await?,
    };
    let steam = state.server.upstream.status().await;
    Ok(Json(json!({
        "status": "ok",
        "service": "l4a-server",
        "version": env!("CARGO_PKG_VERSION"),
        "items": total_items,
        "steamState": steam.connection_state,
    })))
}

#[derive(Debug, Default, Deserialize)]
struct RefreshQuery {
    #[serde(default)]
    refresh: bool,
}

async fn get_item(
    State(state): State<RouteState>,
    Path(workshop_id): Path<String>,
    Query(query): Query<RefreshQuery>,
) -> ApiResult<WorkshopItemRecord> {
    let wid = WorkshopId::from_str(&workshop_id)
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;
    let item = state
        .server
        .sync
        .resolve_single_item(wid, query.refresh)
        .await
        .map_err(internal_err)?
        .ok_or_else(|| err_resp(StatusCode::NOT_FOUND, format!("未找到工坊条目 {wid}")))?;
    Ok(Json(item))
}

async fn batch_items(
    State(state): State<RouteState>,
    Json(req): Json<BatchItemsRequest>,
) -> ApiResult<BatchItemsResponse> {
    if req.ids.len() > MAX_BATCH_SIZE {
        return Err(err_resp(
            StatusCode::BAD_REQUEST,
            format!("单次批量查询最多支持 {MAX_BATCH_SIZE} 个条目"),
        ));
    }
    let mut seen = HashSet::with_capacity(req.ids.len());
    let deduped: Vec<WorkshopId> = req.ids.into_iter().filter(|id| seen.insert(*id)).collect();
    let resp = state
        .server
        .sync
        .resolve_batch(&deduped, req.force_refresh)
        .await
        .map_err(internal_err)?;
    Ok(Json(resp))
}

const MAX_SEARCH_QUERY_CHARS: usize = 512;
const MAX_SEARCH_TAG_CHARS: usize = 128;

fn empty_string_as_none<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let opt = Option::<String>::deserialize(deserializer)?;
    let Some(raw) = opt else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    serde_json::from_value(Value::String(trimmed.to_string()))
        .or_else(|_| serde_json::from_str(trimmed))
        .map(Some)
        .map_err(serde::de::Error::custom)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchParams {
    q: Option<String>,
    tag: Option<String>,
    #[serde(default, deserialize_with = "empty_string_as_none")]
    status: Option<WorkshopItemStatus>,
    sort: Option<String>,
    #[serde(default, deserialize_with = "empty_string_as_none")]
    page: Option<u32>,
    #[serde(default, deserialize_with = "empty_string_as_none")]
    page_size: Option<u32>,
    #[serde(alias = "language")]
    lang: Option<String>,
    #[serde(alias = "search_target", alias = "search_text_target")]
    search_target: Option<String>,
    #[serde(
        default,
        alias = "filetype",
        alias = "file_type",
        deserialize_with = "empty_string_as_none"
    )]
    file_type: Option<WorkshopFileType>,
}

impl From<SearchParams> for SearchQuery {
    fn from(params: SearchParams) -> Self {
        Self {
            query: params.q,
            tag: params.tag,
            status: params.status,
            sort: params.sort,
            page: params.page.unwrap_or(1),
            page_size: params.page_size.unwrap_or(30),
            language: params.lang,
            search_target: params.search_target,
            file_type: params.file_type,
        }
    }
}

fn validate_search_query(q: &SearchQuery) -> Result<(), (StatusCode, Json<Value>)> {
    if q.query
        .as_deref()
        .is_some_and(|s| s.trim().chars().count() > MAX_SEARCH_QUERY_CHARS)
    {
        return Err(err_resp(
            StatusCode::BAD_REQUEST,
            format!("搜索关键词长度不能超过 {MAX_SEARCH_QUERY_CHARS} 个字符"),
        ));
    }
    if q.tag
        .as_deref()
        .is_some_and(|s| s.trim().chars().count() > MAX_SEARCH_TAG_CHARS)
    {
        return Err(err_resp(
            StatusCode::BAD_REQUEST,
            format!("标签参数长度不能超过 {MAX_SEARCH_TAG_CHARS} 个字符"),
        ));
    }
    Ok(())
}

async fn search_items(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Query(params): Query<SearchParams>,
) -> Result<(HeaderMap, Json<SearchResponse>), (StatusCode, Json<Value>)> {
    let q = SearchQuery::from(params);
    validate_search_query(&q)?;
    let accept_language = headers
        .get_all(ACCEPT_LANGUAGE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect::<Vec<_>>()
        .join(",");
    let output = state
        .server
        .search
        .search(&q, Some(&accept_language))
        .await
        .map_err(search_err)?;
    let mut resp_headers = HeaderMap::new();
    resp_headers.insert(
        HeaderName::from_static("x-l4a-search-mode"),
        HeaderValue::from_static(output.mode.as_header_value()),
    );
    Ok((resp_headers, Json(output.response)))
}

async fn admin_search_items(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Query(params): Query<SearchParams>,
) -> ApiResult<SearchResponse> {
    state.require_admin(&headers)?;
    let q = SearchQuery::from(params);
    validate_search_query(&q)?;
    let resp = state
        .server
        .search
        .search_admin(&q)
        .await
        .map_err(search_err)?;
    Ok(Json(resp))
}

async fn get_collection(
    State(state): State<RouteState>,
    Path(collection_id): Path<String>,
    Query(query): Query<RefreshQuery>,
) -> ApiResult<WorkshopCollectionRecord> {
    let cid = WorkshopId::from_str(&collection_id)
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;
    let mut col = state
        .server
        .sync
        .resolve_collection(cid, query.refresh)
        .await
        .map_err(internal_err)?
        .ok_or_else(|| err_resp(StatusCode::NOT_FOUND, format!("未找到合集 {cid}")))?;
    col.items = col.items.into_iter().map(with_catalog_source).collect();
    Ok(Json(col))
}

async fn admin_login(
    State(state): State<RouteState>,
    Json(req): Json<AdminLoginRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    let session = state
        .server
        .auth
        .login(&req.username, &req.password)
        .map_err(|(c, m)| err_resp(c, m))?;
    let secure = !state.server.config_store.get().admin.allow_insecure_http;
    let cookie = build_session_cookie(&session.token, state.server.auth.session_ttl_secs(), secure);
    let mut headers = HeaderMap::new();
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        headers.insert(SET_COOKIE, val);
    }
    Ok((headers, Json(session)))
}

async fn admin_logout(State(state): State<RouteState>, headers: HeaderMap) -> impl IntoResponse {
    state.server.auth.logout(&headers);
    let mut resp_headers = HeaderMap::new();
    let secure = !state.server.config_store.get().admin.allow_insecure_http;
    if let Ok(val) = HeaderValue::from_str(&build_clear_session_cookie(secure)) {
        resp_headers.insert(SET_COOKIE, val);
    }
    (resp_headers, Json(json!({ "ok": true })))
}

async fn admin_session_me(
    State(state): State<RouteState>,
    headers: HeaderMap,
) -> Json<AdminSessionInfo> {
    Json(state.server.auth.session_info(&headers))
}

async fn admin_change_password(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Json(req): Json<AdminChangePasswordRequest>,
) -> ApiResult<Value> {
    let actor = state.require_admin(&headers)?;
    tokio::spawn(async move {
        let auth = state.server.auth.clone();
        let config_store = state.server.config_store.clone();
        tokio::task::spawn_blocking(move || {
            auth.change_password(
                &req.current_password,
                &req.new_password,
                &headers,
                |password| {
                    config_store
                        .update(|cfg| cfg.admin.password = password.to_owned())
                        .map(|_| ())
                        .map_err(|err| {
                            tracing::error!(error = %err, "Failed to save admin password");
                            (
                                StatusCode::INTERNAL_SERVER_ERROR,
                                "无法保存管理员密码".into(),
                            )
                        })
                },
            )
        })
        .await
        .map_err(|err| internal_err(err.into()))?
        .map_err(|(c, m)| err_resp(c, m))?;

        let _ = state
            .db_write(move |repo| {
                repo.append_audit_log(
                    None,
                    &actor,
                    "password_change",
                    "管理员更新控制台密码并持久化至配置文件",
                    None,
                    None,
                )
            })
            .await;

        Ok::<_, (StatusCode, Json<Value>)>(())
    })
    .await
    .map_err(|err| internal_err(err.into()))??;

    Ok(Json(json!({ "ok": true })))
}

async fn admin_overview(
    State(state): State<RouteState>,
    headers: HeaderMap,
) -> ApiResult<CatalogOverviewResponse> {
    state.require_admin(&headers)?;
    let stats_fut = async {
        match state.server.repo.try_cached_stats() {
            Some(cached) => Ok(cached),
            None => state.db_admin_read(ServerRepo::stats).await,
        }
    };
    let (stats_res, steam, sync_res) = tokio::join!(
        stats_fut,
        state.server.upstream.status(),
        state.server.sync.status(),
    );
    let stats = stats_res?;
    let sync = sync_res.map_err(internal_err)?;
    let filter = state.server.filter.overview_status();
    let mcp = state.server.mcp.status().await;
    let cfg = state.server.config_store.get();

    Ok(Json(CatalogOverviewResponse {
        stats,
        steam,
        sync,
        filter,
        mcp,
        config_path: state
            .server
            .config_store
            .path()
            .map(|p| p.display().to_string()),
        bind_addr: cfg.server.bind,
        db_path: cfg.server.db_path.display().to_string(),
    }))
}

async fn admin_stats(
    State(state): State<RouteState>,
    headers: HeaderMap,
) -> ApiResult<CatalogStats> {
    state.require_admin(&headers)?;
    let stats = match state.server.repo.try_cached_stats() {
        Some(cached) => cached,
        None => state.db_admin_read(ServerRepo::stats).await?,
    };
    Ok(Json(stats))
}

#[derive(Debug, Default, Deserialize)]
struct AuditQuery {
    limit: Option<usize>,
}

async fn admin_list_audit(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Query(query): Query<AuditQuery>,
) -> ApiResult<Vec<AuditLogEntry>> {
    state.require_admin(&headers)?;
    let limit = query.limit.unwrap_or(200).clamp(1, 500);
    let list = state
        .db_admin_read(move |repo| repo.list_audit_logs(limit))
        .await?;
    Ok(Json(list))
}

async fn admin_sync_status(
    State(state): State<RouteState>,
    headers: HeaderMap,
) -> ApiResult<CatalogSyncStatus> {
    state.require_admin(&headers)?;
    let status = state.server.sync.status().await.map_err(internal_err)?;
    Ok(Json(status))
}

async fn admin_update_sync_config(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Json(patch): Json<CatalogSyncConfigPatch>,
) -> ApiResult<CatalogSyncStatus> {
    let actor = state.require_admin(&headers)?;
    let state_for_status = state.clone();
    tokio::spawn(async move {
        let applied = state
            .server
            .config_store
            .update_async(move |cfg| cfg.sync.apply_patch(&patch))
            .await?
            .sync;
        state.server.sync.notify_config_changed();

        let _ = state
            .db_write(move |repo| {
                repo.append_audit_log(
                    None,
                    &actor,
                    "sync_config_updated",
                    &format!(
                        "更新同步策略: read_through={}, ttl={}s, recheck={}s, incremental={}, backfill={}",
                        applied.enable_read_through,
                        applied.item_ttl_secs,
                        applied.listing_recheck_ttl_secs,
                        applied.enable_incremental_sync,
                        applied.enable_backfill
                    ),
                    None,
                    None,
                )
            })
            .await;
        Ok::<_, anyhow::Error>(())
    })
    .await
    .map_err(|err| internal_err(err.into()))?
    .map_err(internal_err)?;

    let status = state_for_status
        .server
        .sync
        .status()
        .await
        .map_err(internal_err)?;
    Ok(Json(status))
}

async fn admin_trigger_sync(
    State(state): State<RouteState>,
    headers: HeaderMap,
) -> ApiResult<CatalogSyncStatus> {
    state.require_admin(&headers)?;
    state
        .server
        .sync
        .run_incremental_once()
        .await
        .map_err(|e| err_resp(StatusCode::BAD_GATEWAY, e.to_string()))?;
    let status = state.server.sync.status().await.map_err(internal_err)?;
    Ok(Json(status))
}

async fn admin_reset_backfill_cursor(
    State(state): State<RouteState>,
    headers: HeaderMap,
) -> ApiResult<CatalogSyncStatus> {
    let actor = state.require_admin(&headers)?;
    let state_for_status = state.clone();
    tokio::spawn(async move {
        state.server.sync.reset_backfill_cursor().await?;
        let _ = state
            .db_write(move |repo| {
                repo.append_audit_log(
                    None,
                    &actor,
                    "backfill_reset",
                    "重置全量创意工坊游标为 *",
                    None,
                    None,
                )
            })
            .await;
        Ok::<_, anyhow::Error>(())
    })
    .await
    .map_err(|err| internal_err(err.into()))?
    .map_err(internal_err)?;
    let status = state_for_status
        .server
        .sync
        .status()
        .await
        .map_err(internal_err)?;
    Ok(Json(status))
}

async fn admin_fetch_upstream(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Json(req): Json<AdminFetchUpstreamRequest>,
) -> ApiResult<AdminFetchUpstreamResponse> {
    state.require_admin(&headers)?;
    if req.ids.len() > MAX_BATCH_SIZE {
        return Err(err_resp(
            StatusCode::BAD_REQUEST,
            format!("单次抓取最多支持 {MAX_BATCH_SIZE} 个 Workshop ID"),
        ));
    }
    let resp = state
        .server
        .sync
        .admin_force_fetch(&req.ids)
        .await
        .map_err(|e| err_resp(StatusCode::BAD_GATEWAY, e.to_string()))?;
    Ok(Json(resp))
}

async fn admin_steam_status(
    State(state): State<RouteState>,
    headers: HeaderMap,
) -> ApiResult<CatalogSteamStatus> {
    state.require_admin(&headers)?;
    Ok(Json(state.server.upstream.status().await))
}

async fn admin_steam_reconnect(
    State(state): State<RouteState>,
    headers: HeaderMap,
) -> ApiResult<CatalogSteamStatus> {
    state.require_admin(&headers)?;
    let status = state
        .server
        .upstream
        .reconnect()
        .await
        .map_err(|e| err_resp(StatusCode::BAD_GATEWAY, e.to_string()))?;
    Ok(Json(status))
}

async fn admin_steam_start_qr(
    State(state): State<RouteState>,
    headers: HeaderMap,
) -> ApiResult<SteamAuthFlowStatus> {
    state.require_admin(&headers)?;
    let flow = state
        .server
        .upstream
        .start_qr_auth()
        .await
        .map_err(|e| err_resp(StatusCode::BAD_GATEWAY, e.to_string()))?;
    Ok(Json(flow))
}

async fn admin_steam_start_credentials(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Json(req): Json<StartCredentialsAuthRequest>,
) -> ApiResult<SteamAuthFlowStatus> {
    state.require_admin(&headers)?;
    let flow = state
        .server
        .upstream
        .start_credentials_auth(req.account_name, req.password)
        .await
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(flow))
}

async fn admin_steam_submit_guard(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Json(req): Json<SubmitSteamGuardRequest>,
) -> ApiResult<SteamAuthFlowStatus> {
    state.require_admin(&headers)?;
    let flow = state
        .server
        .upstream
        .submit_guard_code(&req.flow_id, &req.code)
        .await
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(flow))
}

async fn admin_steam_set_token(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Json(req): Json<SetRefreshTokenRequest>,
) -> ApiResult<CatalogSteamStatus> {
    let actor = state.require_admin(&headers)?;
    let account = req.account_name.trim().to_string();
    let status = tokio::spawn(async move {
        let status = state
            .server
            .upstream
            .set_refresh_token(req.account_name, req.refresh_token)
            .await
            .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;

        let _ = state
            .db_write(move |repo| {
                repo.append_audit_log(
                    None,
                    &actor,
                    "steam_auth_token",
                    &format!("绑定 Steam 账号 {account} Refresh Token"),
                    None,
                    None,
                )
            })
            .await;
        Ok::<_, (StatusCode, Json<Value>)>(status)
    })
    .await
    .map_err(|err| internal_err(err.into()))??;
    Ok(Json(status))
}

async fn admin_steam_switch_anonymous(
    State(state): State<RouteState>,
    headers: HeaderMap,
) -> ApiResult<CatalogSteamStatus> {
    let actor = state.require_admin(&headers)?;
    let status = tokio::spawn(async move {
        let status = state
            .server
            .upstream
            .switch_anonymous()
            .await
            .map_err(|e| err_resp(StatusCode::BAD_GATEWAY, e.to_string()))?;

        let _ = state
            .db_write(move |repo| {
                repo.append_audit_log(
                    None,
                    &actor,
                    "steam_auth_anonymous",
                    "切换回匿名 SteamKit CM 会话",
                    None,
                    None,
                )
            })
            .await;
        Ok::<_, (StatusCode, Json<Value>)>(status)
    })
    .await
    .map_err(|err| internal_err(err.into()))??;
    Ok(Json(status))
}

async fn admin_get_item_detail(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Path(workshop_id): Path<String>,
) -> ApiResult<AdminItemDetailResponse> {
    state.require_admin(&headers)?;
    let wid = WorkshopId::from_str(&workshop_id)
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;
    let detail = state
        .db_admin_read(move |repo| repo.get_admin_item_detail(wid))
        .await?
        .ok_or_else(|| err_resp(StatusCode::NOT_FOUND, format!("缓存中不存在条目 {wid}")))?;
    Ok(Json(detail))
}

async fn admin_refresh_item(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Path(workshop_id): Path<String>,
) -> ApiResult<AdminItemDetailResponse> {
    state.require_admin(&headers)?;
    let wid = WorkshopId::from_str(&workshop_id)
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;

    let existing = state.db_admin_read(move |repo| repo.get_item(wid)).await?;
    if existing.as_ref().is_some_and(|e| e.is_admin_override) {
        return Err(err_resp(
            StatusCode::CONFLICT,
            "该条目处于管理员覆写锁定状态，请先解除覆写后再执行上游重刷",
        ));
    }

    state
        .server
        .sync
        .admin_refresh_cached(&[wid])
        .await
        .map_err(|e| err_resp(StatusCode::BAD_GATEWAY, e.to_string()))?;

    let detail = state
        .db_admin_read(move |repo| repo.get_admin_item_detail(wid))
        .await?
        .ok_or_else(|| {
            err_resp(
                StatusCode::NOT_FOUND,
                format!("上游与本地均不存在条目 {wid}"),
            )
        })?;
    Ok(Json(detail))
}

async fn admin_override_item(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Path(workshop_id): Path<String>,
    Json(req): Json<AdminItemOverrideRequest>,
) -> ApiResult<WorkshopItemRecord> {
    let actor = state.require_admin(&headers)?;
    let wid = WorkshopId::from_str(&workshop_id)
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;
    let updated = state
        .db_write(move |repo| repo.apply_admin_override(wid, &actor, req))
        .await?;
    Ok(Json(updated))
}

async fn admin_clear_item_override(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Path(workshop_id): Path<String>,
) -> ApiResult<AdminItemDetailResponse> {
    let actor = state.require_admin(&headers)?;
    let wid = WorkshopId::from_str(&workshop_id)
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;

    let existed = state
        .db_write(move |repo| repo.clear_admin_override(wid, &actor))
        .await?;
    if !existed {
        return Err(err_resp(StatusCode::NOT_FOUND, format!("未找到条目 {wid}")));
    }

    if state.server.config_store.get().sync.enable_read_through {
        let _ = state.server.sync.admin_refresh_cached(&[wid]).await;
    }

    let detail = state
        .db_admin_read(move |repo| repo.get_admin_item_detail(wid))
        .await?
        .ok_or_else(|| err_resp(StatusCode::NOT_FOUND, format!("未找到条目 {wid}")))?;
    Ok(Json(detail))
}

async fn guard_filter_enabled(
    State(state): State<RouteState>,
    request: Request,
    next: Next,
) -> Result<Response, (StatusCode, Json<Value>)> {
    if !state.server.filter.is_enabled() {
        return Err(err_resp(
            StatusCode::SERVICE_UNAVAILABLE,
            "内容过滤服务未启用",
        ));
    }
    admit_filter_request(&state, request, next).await
}

async fn guard_admin_filter_test(
    State(state): State<RouteState>,
    request: Request,
    next: Next,
) -> Result<Response, (StatusCode, Json<Value>)> {
    state.require_admin(request.headers())?;
    admit_filter_request(&state, request, next).await
}

async fn admit_filter_request(
    state: &RouteState,
    request: Request,
    next: Next,
) -> Result<Response, (StatusCode, Json<Value>)> {
    let _admission_permit = state
        .server
        .filter
        .acquire_request_admission()
        .await
        .ok_or_else(|| {
            err_resp(
                StatusCode::TOO_MANY_REQUESTS,
                "内容过滤请求繁忙，请稍后重试",
            )
        })?;
    Ok(next.run(request).await)
}

struct FilterPredictJson(FilterPredictRequest);

enum FilterJsonRejection {
    Json(JsonRejection),
    Timeout,
}

impl IntoResponse for FilterJsonRejection {
    fn into_response(self) -> Response {
        match self {
            Self::Json(rejection) => rejection.into_response(),
            Self::Timeout => {
                err_resp(StatusCode::REQUEST_TIMEOUT, "读取内容过滤请求超时").into_response()
            }
        }
    }
}

impl<S: Send + Sync> FromRequest<S> for FilterPredictJson {
    type Rejection = FilterJsonRejection;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        read_filter_json(request, state, Duration::from_secs(10)).await
    }
}

async fn read_filter_json<S: Send + Sync>(
    request: Request,
    state: &S,
    deadline: Duration,
) -> Result<FilterPredictJson, FilterJsonRejection> {
    match tokio::time::timeout(deadline, Json::from_request(request, state)).await {
        Ok(Ok(Json(body))) => Ok(FilterPredictJson(body)),
        Ok(Err(rejection)) => Err(FilterJsonRejection::Json(rejection)),
        Err(_) => Err(FilterJsonRejection::Timeout),
    }
}

fn public_filter_err(err: FilterServiceError) -> (StatusCode, Json<Value>) {
    match err {
        FilterServiceError::Disabled(_) => {
            err_resp(StatusCode::SERVICE_UNAVAILABLE, "内容过滤服务未启用")
        }
        FilterServiceError::Unavailable(detail) => {
            tracing::warn!(error = %detail, "Public content filter backend temporarily unavailable");
            err_resp(StatusCode::SERVICE_UNAVAILABLE, "内容过滤服务暂不可用")
        }
        FilterServiceError::NotFound(msg) => err_resp(StatusCode::NOT_FOUND, msg),
        FilterServiceError::BadRequest(msg) => err_resp(StatusCode::BAD_REQUEST, msg),
        FilterServiceError::BackendRejected(detail) => {
            tracing::debug!(error = %detail, "Filter inference backend rejected request");
            err_resp(StatusCode::BAD_REQUEST, "内容过滤模型无法处理该请求")
        }
        FilterServiceError::ImageFetch(msg) => filter_image_fetch_err(msg),
        FilterServiceError::ScoringChanged => {
            err_resp(StatusCode::SERVICE_UNAVAILABLE, err.to_string())
        }
        FilterServiceError::Internal(err) => internal_err(err),
    }
}

fn admin_filter_err(err: FilterServiceError) -> (StatusCode, Json<Value>) {
    match err {
        FilterServiceError::Disabled(msg) => err_resp(StatusCode::SERVICE_UNAVAILABLE, msg),
        FilterServiceError::Unavailable(msg) => err_resp(StatusCode::SERVICE_UNAVAILABLE, msg),
        FilterServiceError::NotFound(msg) => err_resp(StatusCode::NOT_FOUND, msg),
        FilterServiceError::BadRequest(msg) | FilterServiceError::BackendRejected(msg) => {
            err_resp(StatusCode::BAD_REQUEST, msg)
        }
        FilterServiceError::ImageFetch(msg) => filter_image_fetch_err(msg),
        FilterServiceError::ScoringChanged => {
            err_resp(StatusCode::SERVICE_UNAVAILABLE, err.to_string())
        }
        FilterServiceError::Internal(err) => internal_err(err),
    }
}

fn filter_image_fetch_err(msg: String) -> (StatusCode, Json<Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": msg, "code": l4a_protocol::CATALOG_FILTER_IMAGE_FETCH_FAILED })),
    )
}

async fn filter_info(State(state): State<RouteState>) -> ApiResult<CatalogFilterPublicInfo> {
    Ok(Json(state.server.filter.public_info().await))
}

async fn filter_predict(
    State(state): State<RouteState>,
    FilterPredictJson(req): FilterPredictJson,
) -> ApiResult<FilterProbabilities> {
    let probs = state
        .server
        .filter
        .predict(req)
        .await
        .map_err(public_filter_err)?;
    Ok(Json(probs))
}

async fn admin_filter_status(
    State(state): State<RouteState>,
    headers: HeaderMap,
) -> ApiResult<CatalogFilterStatus> {
    state.require_admin(&headers)?;
    Ok(Json(state.server.filter.status().await))
}

async fn admin_update_filter_config(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Json(dto): Json<CatalogFilterConfigDto>,
) -> ApiResult<CatalogFilterStatus> {
    let actor = state.require_admin(&headers)?;
    if !state
        .server
        .config_store
        .get()
        .filter
        .host_paths_match(&dto)
    {
        return Err(err_resp(
            StatusCode::BAD_REQUEST,
            "请在主机的 catalog.toml 中配置过滤模型部署路径和 Python 解释器",
        ));
    }
    if let Some(raw_url) = dto
        .upstream_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        crate::filter::validate_upstream_base_url(raw_url)
            .map_err(|msg| err_resp(StatusCode::BAD_REQUEST, msg))?;
    }
    // Keep the persisted configuration and managed process in sync after a disconnect.
    let status = tokio::spawn(async move {
        let applied = state
            .server
            .config_store
            .update_async(move |cfg| cfg.filter.apply_admin_dto(&dto))
            .await?
            .filter
            .to_dto();
        let status = state.server.filter.reconfigure().await;

        let reason = format!(
            "更新内容过滤模型配置: enabled={}, backend={:?}, ttl={}s, threads={}, max_images={}, gore_w={:.2}, nsfw_w={:.2}, temp={:.2}, bias={:.2}",
            applied.enabled,
            applied.backend,
            applied.cache_ttl_secs,
            applied.params.threads,
            applied.params.max_images,
            applied.params.gore_weight,
            applied.params.nsfw_weight,
            applied.params.temperature,
            applied.params.bias,
        );
        let _ = state
            .db_write(move |repo| {
                repo.append_audit_log(None, &actor, "filter_config_update", &reason, None, None)
            })
            .await;
        Ok::<_, anyhow::Error>(status)
    })
    .await
    .map_err(|err| internal_err(err.into()))?
    .map_err(internal_err)?;
    Ok(Json(status))
}

async fn admin_restart_filter(
    State(state): State<RouteState>,
    headers: HeaderMap,
) -> ApiResult<CatalogFilterStatus> {
    let actor = state.require_admin(&headers)?;
    let status = tokio::spawn(async move {
        let status = state.server.filter.restart().await;
        let reason = format!(
            "重启/探测内容过滤模型后端: backend={:?}, ready={}",
            status.config.backend, status.ready
        );
        let _ = state
            .db_write(move |repo| {
                repo.append_audit_log(None, &actor, "filter_restart", &reason, None, None)
            })
            .await;
        status
    })
    .await
    .map_err(|err| internal_err(err.into()))?;

    Ok(Json(status))
}

async fn admin_test_filter(
    State(state): State<RouteState>,
    FilterPredictJson(req): FilterPredictJson,
) -> ApiResult<FilterProbabilities> {
    let probs = state
        .server
        .filter
        .predict(req)
        .await
        .map_err(admin_filter_err)?;
    Ok(Json(probs))
}

fn config_update_err(err: ConfigUpdateError) -> (StatusCode, Json<Value>) {
    match err {
        ConfigUpdateError::Invalid(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
        ConfigUpdateError::Persist(e) => internal_err(e),
    }
}

async fn admin_mcp_status(
    State(state): State<RouteState>,
    headers: HeaderMap,
) -> ApiResult<CatalogMcpStatus> {
    state.require_admin(&headers)?;
    Ok(Json(state.server.mcp.status().await))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct McpDynamicClientQuery {
    page: Option<usize>,
    page_size: Option<usize>,
}

async fn admin_mcp_dynamic_clients(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Query(query): Query<McpDynamicClientQuery>,
) -> ApiResult<CatalogMcpDynamicClientPage> {
    state.require_admin(&headers)?;
    let page = query.page.unwrap_or(1);
    let page_size = query.page_size.unwrap_or(25).clamp(1, 50);
    Ok(Json(
        state.server.mcp.dynamic_clients(page, page_size).await,
    ))
}

#[derive(Debug, thiserror::Error)]
#[error("{0}已变更，请获取最新配置后重新编辑")]
struct StaleMcpConfig(&'static str);

fn mcp_update_err(err: ConfigUpdateError) -> (StatusCode, Json<Value>) {
    if let ConfigUpdateError::Invalid(cause) = &err {
        if cause.is::<StaleMcpConfig>() {
            return err_resp(StatusCode::PRECONDITION_FAILED, cause.to_string());
        }
    }
    config_update_err(err)
}

async fn admin_update_mcp_config(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Json(dto): Json<CatalogMcpConfigDto>,
) -> ApiResult<CatalogMcpStatus> {
    let actor = state.require_admin(&headers)?;
    let revision = headers.get(IF_MATCH).cloned().ok_or_else(|| {
        err_resp(
            StatusCode::PRECONDITION_REQUIRED,
            "保存 MCP 配置需要 If-Match 版本",
        )
    })?;
    let status = tokio::spawn(async move {
        let status = state
            .server
            .mcp
            .update_config(move |cfg| {
                if revision.as_bytes() != mcp::config_revision(&cfg.to_admin_dto()).as_bytes() {
                    return Err(StaleMcpConfig("MCP 配置").into());
                }
                cfg.apply_admin_dto(&dto)
            })
            .await
            .map_err(mcp_update_err)?;
        let applied = &status.config;
        let reason = format!(
            "更新 MCP 配置: enabled={}, dcr={}, public={}, clients={}, tokens={}",
            applied.enabled,
            applied.allow_dynamic_client_registration,
            applied.public.enabled,
            applied.clients.len(),
            status.tokens.len(),
        );
        let _ = state
            .db_write(move |repo| {
                repo.append_audit_log(None, &actor, "mcp_config_update", &reason, None, None)
            })
            .await;
        Ok::<_, (StatusCode, Json<Value>)>(status)
    })
    .await
    .map_err(|err| internal_err(err.into()))??;
    Ok(Json(status))
}

async fn admin_create_mcp_token(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Json(req): Json<AdminCreateMcpTokenRequest>,
) -> ApiResult<AdminMcpTokenIssuedResponse> {
    let actor = state.require_admin(&headers)?;
    let (plaintext_token, sha256_hex) = McpService::generate_dedicated_token();
    let (token_id, token_cfg) = McpService::build_new_token_config(&req, sha256_hex)
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;
    let id_for_log = token_id.clone();
    let allow_hybrid = token_cfg.allow_hybrid;
    let allow_images = token_cfg.allow_images;
    let allow_direct_bearer = token_cfg.allow_direct_bearer;
    let id_for_update = token_id.clone();

    let status = tokio::spawn(async move {
        let status = state
            .server
            .mcp
            .update_config(move |cfg| {
                if cfg.tokens.contains_key(&id_for_update) {
                    anyhow::bail!("专用 Token 标识已存在: {id_for_update}");
                }
                cfg.tokens.insert(id_for_update, token_cfg);
                Ok(())
            })
            .await
            .map_err(config_update_err)?;
        let reason = format!(
            "创建 MCP 专用 Token: id={id_for_log}, hybrid={allow_hybrid}, images={allow_images}, direct_bearer={allow_direct_bearer}"
        );
        let _ = state
            .db_write(move |repo| {
                repo.append_audit_log(None, &actor, "mcp_token_create", &reason, None, None)
            })
            .await;
        Ok::<_, (StatusCode, Json<Value>)>(status)
    })
    .await
    .map_err(|err| internal_err(err.into()))??;

    Ok(Json(AdminMcpTokenIssuedResponse {
        token_id,
        plaintext_token,
        status,
    }))
}

#[derive(Deserialize)]
struct McpTokenQuery {
    id: String,
}

async fn admin_update_mcp_token_by_query(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Query(query): Query<McpTokenQuery>,
    Json(req): Json<AdminUpdateMcpTokenRequest>,
) -> ApiResult<CatalogMcpStatus> {
    update_mcp_token_inner(state, headers, query.id, req).await
}

async fn admin_update_mcp_token(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Path(token_id): Path<String>,
    Json(req): Json<AdminUpdateMcpTokenRequest>,
) -> ApiResult<CatalogMcpStatus> {
    update_mcp_token_inner(state, headers, token_id, req).await
}

fn require_mcp_token_revision(
    headers: &HeaderMap,
) -> Result<HeaderValue, (StatusCode, Json<Value>)> {
    headers.get(IF_MATCH).cloned().ok_or_else(|| {
        err_resp(
            StatusCode::PRECONDITION_REQUIRED,
            "修改专用 Token 需要 If-Match 版本",
        )
    })
}

fn checked_mcp_token<'a>(
    config: &'a mut mcp::McpConfig,
    token_id: &str,
    revision: &HeaderValue,
) -> Result<&'a mut mcp::TokenConfig, StaleMcpConfig> {
    let token = config
        .tokens
        .get_mut(token_id)
        .ok_or(StaleMcpConfig("专用 Token"))?;
    if revision.as_bytes() != token.policy_revision(token_id).as_bytes() {
        return Err(StaleMcpConfig("专用 Token"));
    }
    Ok(token)
}

async fn update_mcp_token_inner(
    state: RouteState,
    headers: HeaderMap,
    token_id: String,
    req: AdminUpdateMcpTokenRequest,
) -> ApiResult<CatalogMcpStatus> {
    let actor = state.require_admin(&headers)?;
    let revision = require_mcp_token_revision(&headers)?;
    let id_for_log = token_id.clone();
    let allow_hybrid = req.allow_hybrid;
    let allow_images = req.allow_images;
    let allow_direct_bearer = req.allow_direct_bearer;

    let status = tokio::spawn(async move {
        let status = state
            .server
            .mcp
            .update_config(move |cfg| {
                let existing = checked_mcp_token(cfg, &token_id, &revision)?;
                McpService::apply_token_update(existing, &req)
            })
            .await
            .map_err(mcp_update_err)?;
        let reason = format!(
            "更新 MCP 专用 Token 策略: id={id_for_log}, hybrid={allow_hybrid}, images={allow_images}, direct_bearer={allow_direct_bearer}"
        );
        let _ = state
            .db_write(move |repo| {
                repo.append_audit_log(None, &actor, "mcp_token_update", &reason, None, None)
            })
            .await;
        Ok::<_, (StatusCode, Json<Value>)>(status)
    })
    .await
    .map_err(|err| internal_err(err.into()))??;

    Ok(Json(status))
}

async fn admin_rotate_mcp_token_by_query(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Query(query): Query<McpTokenQuery>,
) -> ApiResult<AdminMcpTokenIssuedResponse> {
    rotate_mcp_token_inner(state, headers, query.id).await
}

async fn admin_rotate_mcp_token(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Path(token_id): Path<String>,
) -> ApiResult<AdminMcpTokenIssuedResponse> {
    rotate_mcp_token_inner(state, headers, token_id).await
}

async fn rotate_mcp_token_inner(
    state: RouteState,
    headers: HeaderMap,
    token_id: String,
) -> ApiResult<AdminMcpTokenIssuedResponse> {
    let actor = state.require_admin(&headers)?;
    let revision = require_mcp_token_revision(&headers)?;
    let (plaintext_token, sha256_hex) = McpService::generate_dedicated_token();
    let id_for_log = token_id.clone();
    let id_for_resp = token_id.clone();

    let status = tokio::spawn(async move {
        let status = state
            .server
            .mcp
            .update_config(move |cfg| {
                let existing = checked_mcp_token(cfg, &token_id, &revision)?;
                existing.token_sha256 = sha256_hex;
                Ok(())
            })
            .await
            .map_err(mcp_update_err)?;
        let reason = format!("轮换 MCP 专用 Token 密钥并吊销旧会话: id={id_for_log}");
        let _ = state
            .db_write(move |repo| {
                repo.append_audit_log(None, &actor, "mcp_token_rotate", &reason, None, None)
            })
            .await;
        Ok::<_, (StatusCode, Json<Value>)>(status)
    })
    .await
    .map_err(|err| internal_err(err.into()))??;

    Ok(Json(AdminMcpTokenIssuedResponse {
        token_id: id_for_resp,
        plaintext_token,
        status,
    }))
}

async fn admin_delete_mcp_token_by_query(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Query(query): Query<McpTokenQuery>,
) -> ApiResult<CatalogMcpStatus> {
    delete_mcp_token_inner(state, headers, query.id).await
}

async fn admin_delete_mcp_token(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Path(token_id): Path<String>,
) -> ApiResult<CatalogMcpStatus> {
    delete_mcp_token_inner(state, headers, token_id).await
}

async fn delete_mcp_token_inner(
    state: RouteState,
    headers: HeaderMap,
    token_id: String,
) -> ApiResult<CatalogMcpStatus> {
    let actor = state.require_admin(&headers)?;
    let revision = require_mcp_token_revision(&headers)?;
    let id_for_log = token_id.clone();

    let status = tokio::spawn(async move {
        let status = state
            .server
            .mcp
            .update_config(move |cfg| {
                checked_mcp_token(cfg, &token_id, &revision)?;
                McpService::ensure_can_delete_token(cfg, &token_id)?;
                cfg.tokens.remove(&token_id);
                Ok(())
            })
            .await
            .map_err(mcp_update_err)?;
        let reason = format!("删除 MCP 专用 Token 并吊销对应会话: id={id_for_log}");
        let _ = state
            .db_write(move |repo| {
                repo.append_audit_log(None, &actor, "mcp_token_delete", &reason, None, None)
            })
            .await;
        Ok::<_, (StatusCode, Json<Value>)>(status)
    })
    .await
    .map_err(|err| internal_err(err.into()))??;

    Ok(Json(status))
}

async fn admin_revoke_mcp_sessions(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Json(req): Json<AdminRevokeMcpSessionsRequest>,
) -> ApiResult<CatalogMcpStatus> {
    let actor = state.require_admin(&headers)?;
    let revoke_dynamic = req.revoke_dynamic_clients;
    let status = tokio::spawn(async move {
        let status = state.server.mcp.revoke_sessions(revoke_dynamic).await;
        let reason = if revoke_dynamic {
            "管理员吊销全部 MCP 活跃会话并清空动态注册客户端"
        } else {
            "管理员吊销全部 MCP 活跃会话"
        };
        let _ = state
            .db_write(move |repo| {
                repo.append_audit_log(None, &actor, "mcp_sessions_revoke", reason, None, None)
            })
            .await;
        status
    })
    .await
    .map_err(|err| internal_err(err.into()))?;

    Ok(Json(status))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use std::future::{poll_fn, Future};
    use std::sync::Arc;
    use std::task::Poll;

    #[tokio::test]
    async fn filter_json_read_has_a_deadline() {
        let body = Body::from_stream(futures_util::stream::pending::<
            Result<bytes::Bytes, std::io::Error>,
        >());
        let request = Request::builder()
            .header("content-type", "application/json")
            .body(body)
            .unwrap();
        let result = read_filter_json(request, &(), Duration::from_millis(1)).await;
        assert_eq!(
            result.err().unwrap().into_response().status(),
            StatusCode::REQUEST_TIMEOUT
        );
    }

    #[tokio::test]
    async fn cancelled_filter_config_request_finishes_the_update_and_audit() {
        use crate::config::{CatalogConfig, CatalogConfigStore};
        use crate::upstream::MockWorkshopUpstream;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("catalog.toml");
        let mut config = CatalogConfig::default();
        config.admin.password = "fixture-admin-password".into();
        let store = Arc::new(CatalogConfigStore::new(Some(path.clone()), config));
        let state = RouteState {
            server: ServerState::with_components(
                store.clone(),
                Arc::new(ServerRepo::open_in_memory().unwrap()),
                Arc::new(MockWorkshopUpstream::new()),
            ),
        };
        let (editing, wait_for_edit) = tokio::sync::oneshot::channel();
        let (release, wait_for_release) = tokio::sync::oneshot::channel();
        let writer = tokio::task::spawn_blocking(move || {
            store.update(|_| {
                editing.send(()).unwrap();
                let _ = wait_for_release.blocking_recv();
            })
        });
        wait_for_edit.await.unwrap();

        let mut headers = HeaderMap::new();
        headers.insert(
            "x-admin-token",
            HeaderValue::from_static("fixture-admin-password"),
        );
        let mut dto = state.server.config_store.get().filter.to_dto();
        dto.cache_ttl_secs = 420;
        let mut request = Box::pin(admin_update_filter_config(
            State(state.clone()),
            headers,
            Json(dto),
        ));
        assert!(poll_fn(|cx| Poll::Ready(request.as_mut().poll(cx).is_pending())).await);
        drop(request);
        release.send(()).unwrap();
        writer.await.unwrap().unwrap();

        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let entries = state.db_read(|repo| repo.list_audit_logs(1)).await.unwrap();
                if entries
                    .first()
                    .is_some_and(|entry| entry.action == "filter_config_update")
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            state.server.filter.status().await.config.cache_ttl_secs,
            420
        );
        let (persisted, _) = CatalogConfig::load_or_init(&path).unwrap();
        assert_eq!(persisted.filter.cache_ttl_secs, 420);
    }

    #[tokio::test]
    async fn cancelled_sync_config_and_password_requests_finish_notify_and_audit() {
        use crate::config::{CatalogConfig, CatalogConfigStore};
        use crate::upstream::MockWorkshopUpstream;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("catalog.toml");
        let mut config = CatalogConfig::default();
        config.admin.password = "fixture-admin-password".into();
        let store = Arc::new(CatalogConfigStore::new(Some(path.clone()), config));
        let state = RouteState {
            server: ServerState::with_components(
                store.clone(),
                Arc::new(ServerRepo::open_in_memory().unwrap()),
                Arc::new(MockWorkshopUpstream::new()),
            ),
        };

        // 1. Cancelled sync config update still wakes background workers and appends audit log.
        let (editing, wait_for_edit) = tokio::sync::oneshot::channel();
        let (release, wait_for_release) = tokio::sync::oneshot::channel();
        let hold_store = store.clone();
        let writer = tokio::task::spawn_blocking(move || {
            hold_store.update(|_| {
                editing.send(()).unwrap();
                let _ = wait_for_release.blocking_recv();
            })
        });
        wait_for_edit.await.unwrap();

        let mut headers = HeaderMap::new();
        headers.insert(
            "x-admin-token",
            HeaderValue::from_static("fixture-admin-password"),
        );
        let patch = CatalogSyncConfigPatch {
            enable_read_through: false,
            item_ttl_secs: 600,
            listing_recheck_ttl_secs: Some(3600),
            enable_incremental_sync: true,
            incremental_interval_secs: 90,
            incremental_pages_per_tick: 3,
            enable_backfill: false,
            backfill_interval_secs: 15,
            backfill_batch_size: 50,
        };
        let mut sync_req = Box::pin(admin_update_sync_config(
            State(state.clone()),
            headers.clone(),
            Json(patch),
        ));
        assert!(poll_fn(|cx| Poll::Ready(sync_req.as_mut().poll(cx).is_pending())).await);
        drop(sync_req);
        release.send(()).unwrap();
        writer.await.unwrap().unwrap();

        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let entries = state.db_read(|repo| repo.list_audit_logs(5)).await.unwrap();
                if entries
                    .iter()
                    .any(|entry| entry.action == "sync_config_updated")
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(state.server.config_store.get().sync.item_ttl_secs, 600);

        // 2. Cancelled password change still records the security audit log entry.
        let (editing, wait_for_edit) = tokio::sync::oneshot::channel();
        let (release, wait_for_release) = tokio::sync::oneshot::channel();
        let hold_store = store.clone();
        let writer = tokio::task::spawn_blocking(move || {
            hold_store.update(|_| {
                editing.send(()).unwrap();
                let _ = wait_for_release.blocking_recv();
            })
        });
        wait_for_edit.await.unwrap();

        let mut pw_req = Box::pin(admin_change_password(
            State(state.clone()),
            headers,
            Json(AdminChangePasswordRequest {
                current_password: "fixture-admin-password".into(),
                new_password: "updated-secure-password-123".into(),
            }),
        ));
        assert!(poll_fn(|cx| Poll::Ready(pw_req.as_mut().poll(cx).is_pending())).await);
        drop(pw_req);
        release.send(()).unwrap();
        writer.await.unwrap().unwrap();

        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let entries = state.db_read(|repo| repo.list_audit_logs(5)).await.unwrap();
                if entries
                    .iter()
                    .any(|entry| entry.action == "password_change")
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        let (persisted, _) = CatalogConfig::load_or_init(&path).unwrap();
        assert_eq!(persisted.admin.password, "updated-secure-password-123");
    }

    #[tokio::test]
    async fn cancelled_filter_restart_finishes_and_writes_audit_log() {
        use crate::config::{CatalogConfig, CatalogConfigStore};
        use crate::upstream::MockWorkshopUpstream;

        let dir = tempfile::tempdir().unwrap();
        let mut config = CatalogConfig::default();
        config.admin.password = "fixture-admin-password".into();
        let store = Arc::new(CatalogConfigStore::new(None, config));
        let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
        let state = RouteState {
            server: ServerState::with_components(
                store,
                Arc::clone(&repo),
                Arc::new(MockWorkshopUpstream::new()),
            ),
        };

        let (locked, wait_for_lock) = tokio::sync::oneshot::channel();
        let (release, wait_for_release) = tokio::sync::oneshot::channel();
        let hold_writer = tokio::task::spawn_blocking(move || {
            repo.with_transaction(|_| {
                locked.send(()).unwrap();
                let _ = wait_for_release.blocking_recv();
                Ok(())
            })
        });
        wait_for_lock.await.unwrap();

        let mut headers = HeaderMap::new();
        headers.insert(
            "x-admin-token",
            HeaderValue::from_static("fixture-admin-password"),
        );
        let mut restart_req = Box::pin(admin_restart_filter(State(state.clone()), headers));
        assert!(poll_fn(|cx| Poll::Ready(restart_req.as_mut().poll(cx).is_pending())).await);
        drop(restart_req);

        release.send(()).unwrap();
        hold_writer.await.unwrap().unwrap();

        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let entries = state.db_read(|repo| repo.list_audit_logs(5)).await.unwrap();
                if entries.iter().any(|entry| entry.action == "filter_restart") {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
    }
}
