mod admin;
mod auth;
mod bootstrap;
mod items;
mod mcp_admin;
mod public;
mod steam_admin;
#[cfg(test)]
mod tests;

pub use bootstrap::{build_bootstrap_router, BootstrapRouterHandle};

use crate::auth::AdminAuthManager;
use crate::config::CatalogConfigStore;
use crate::db::ServerRepo;
use crate::web_assets;
use crate::ServerState;
use axum::{
    extract::{FromRef, FromRequestParts, Path, Request, State},
    http::{header::CACHE_CONTROL, request::Parts, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, patch, post},
    Json, Router,
};
use l4a_protocol::WorkshopId;
use serde_json::json;
use std::future::Future;
use std::str::FromStr;
use std::sync::Arc;
use tower_http::{
    classify::{ServerErrorsAsFailures, SharedClassifier},
    cors::CorsLayer,
    trace::{DefaultOnBodyChunk, DefaultOnEos, DefaultOnFailure, DefaultOnResponse, TraceLayer},
};
use tracing::Level;

pub(super) const MAX_BATCH_SIZE: usize = 200;

#[derive(Clone)]
pub(super) struct RouteState {
    pub(super) server: ServerState,
}

#[derive(Clone)]
pub(super) struct AuthRouteState {
    pub(super) config_store: Arc<CatalogConfigStore>,
    pub(super) auth: Arc<AdminAuthManager>,
}

impl FromRef<RouteState> for AuthRouteState {
    fn from_ref(state: &RouteState) -> Self {
        Self {
            config_store: Arc::clone(&state.server.config_store),
            auth: Arc::clone(&state.server.auth),
        }
    }
}

impl RouteState {
    pub(super) async fn db_read<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&ServerRepo) -> anyhow::Result<T> + Send + 'static,
    ) -> Result<T, ApiError> {
        self.server
            .repo
            .read_async(operation)
            .await
            .map_err(internal_err)
    }

    pub(super) async fn db_admin_read<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&ServerRepo) -> anyhow::Result<T> + Send + 'static,
    ) -> Result<T, ApiError> {
        self.server
            .repo
            .read_admin_async(operation)
            .await
            .map_err(internal_err)
    }

    pub(super) async fn db_write<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&ServerRepo) -> anyhow::Result<T> + Send + 'static,
    ) -> Result<T, ApiError> {
        self.server
            .repo
            .write_async(operation)
            .await
            .map_err(internal_err)
    }

    pub(super) async fn audit(&self, actor: String, action: &'static str, reason: String) {
        let _ = self
            .db_write(move |repo| repo.append_audit_log(None, &actor, action, &reason, None, None))
            .await;
    }

    pub(super) async fn load_stats(&self) -> Result<l4a_protocol::CatalogStats, ApiError> {
        match self.server.repo.try_cached_stats() {
            Some(cached) => Ok(cached),
            None => self.db_admin_read(ServerRepo::stats).await,
        }
    }

    pub(super) async fn sync_status(&self) -> ApiResult<l4a_protocol::CatalogSyncStatus> {
        self.server
            .sync
            .status()
            .await
            .map(Json)
            .map_err(internal_err)
    }

    pub(super) async fn run_audited<T, F>(
        &self,
        actor: String,
        action: &'static str,
        fut: F,
    ) -> Result<T, ApiError>
    where
        T: Send + 'static,
        F: Future<Output = Result<(T, String), ApiError>> + Send + 'static,
    {
        let state = self.clone();
        spawn_detached(async move {
            let (result, reason) = fut.await?;
            state.audit(actor, action, reason).await;
            Ok(result)
        })
        .await
    }
}

#[derive(Debug)]
pub(super) struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    pub(super) fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

impl From<(StatusCode, String)> for ApiError {
    fn from((status, message): (StatusCode, String)) -> Self {
        Self::new(status, message)
    }
}

pub(super) type ApiResult<T> = Result<Json<T>, ApiError>;

pub(super) fn err_resp(status: StatusCode, message: impl Into<String>) -> ApiError {
    ApiError::new(status, message)
}

pub(super) fn not_found(message: impl Into<String>) -> ApiError {
    err_resp(StatusCode::NOT_FOUND, message)
}

pub(super) fn bad_request(err: impl std::fmt::Display) -> ApiError {
    err_resp(StatusCode::BAD_REQUEST, err.to_string())
}

pub(super) fn bad_gateway(err: impl std::fmt::Display) -> ApiError {
    err_resp(StatusCode::BAD_GATEWAY, err.to_string())
}

pub(super) fn internal_err(err: anyhow::Error) -> ApiError {
    tracing::error!(error = %err, "l4a-server internal error");
    err_resp(StatusCode::INTERNAL_SERVER_ERROR, "服务端内部错误")
}

pub(super) struct AdminActor(pub(super) String);

impl<S> FromRequestParts<S> for AdminActor
where
    S: Send + Sync,
    AuthRouteState: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let auth_state = AuthRouteState::from_ref(state);
        let actor = auth_state
            .auth
            .verify_admin(&parts.headers)
            .map_err(ApiError::from)?;
        Ok(Self(actor))
    }
}

pub(super) struct WorkshopIdPath(pub(super) WorkshopId);

impl<S: Send + Sync> FromRequestParts<S> for WorkshopIdPath {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Path(raw) = Path::<String>::from_request_parts(parts, state)
            .await
            .map_err(|err| err_resp(StatusCode::BAD_REQUEST, err.body_text()))?;
        let wid = WorkshopId::from_str(&raw).map_err(bad_request)?;
        Ok(Self(wid))
    }
}

pub(super) async fn spawn_detached<T, F>(fut: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: Future<Output = Result<T, ApiError>> + Send + 'static,
{
    tokio::spawn(fut)
        .await
        .map_err(|err| internal_err(err.into()))?
}

pub(super) fn check_admin_csrf(auth: &AdminAuthManager, request: &Request) -> Result<(), ApiError> {
    if !request.method().is_safe() && !auth.allows_admin_write(request.headers()) {
        return Err(err_resp(
            StatusCode::FORBIDDEN,
            "管理员会话缺少有效的 CSRF 凭证",
        ));
    }
    Ok(())
}

pub(super) async fn guard_admin_api(
    State(auth_state): State<AuthRouteState>,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let is_admin_api = request.uri().path().starts_with("/api/v1/admin/");
    if is_admin_api {
        check_admin_csrf(&auth_state.auth, &request)?;
    }
    let mut response = next.run(request).await;
    if is_admin_api {
        response
            .headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    Ok(response)
}

pub(super) fn admin_ui_and_auth_routes<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    AuthRouteState: FromRef<S>,
{
    Router::new()
        .route("/", get(web_assets::redirect_root_to_admin))
        .route("/admin", get(web_assets::serve_admin_index))
        .route("/admin/", get(web_assets::serve_admin_index))
        .route("/admin/{*path}", get(web_assets::serve_admin_asset))
        .route("/api/v1/admin/auth/login", post(auth::admin_login))
        .route("/api/v1/admin/auth/logout", post(auth::admin_logout))
        .route("/api/v1/admin/auth/me", get(auth::admin_session_me))
}

pub fn router(state: ServerState) -> Router {
    let state = RouteState { server: state };
    let search_route = Router::new()
        .route("/api/v1/items/search", get(items::search_items))
        .layer(CorsLayer::permissive())
        .layer(middleware::from_fn(items::append_search_vary));

    let public_routes = Router::new()
        .route("/api/v1/health", get(public::health))
        .route("/api/v1/items/batch", post(public::batch_items))
        .route("/api/v1/items/{workshop_id}", get(public::get_item))
        .route(
            "/api/v1/collections/{collection_id}",
            get(public::get_collection),
        )
        .layer(CorsLayer::permissive());

    let admin_routes = admin_ui_and_auth_routes()
        .route(
            "/api/v1/admin/auth/password",
            post(auth::admin_change_password),
        )
        .route("/api/v1/admin/overview", get(admin::admin_overview))
        .route("/api/v1/admin/stats", get(admin::admin_stats))
        .route("/api/v1/admin/audit", get(admin::admin_list_audit))
        .route("/api/v1/admin/sync/status", get(admin::admin_sync_status))
        .route(
            "/api/v1/admin/config/sync",
            patch(admin::admin_update_sync_config),
        )
        .route(
            "/api/v1/admin/sync/trigger",
            post(admin::admin_trigger_sync),
        )
        .route(
            "/api/v1/admin/sync/reset-cursor",
            post(admin::admin_reset_backfill_cursor),
        )
        .route(
            "/api/v1/admin/sync/fetch",
            post(admin::admin_fetch_upstream),
        )
        .route("/api/v1/admin/mcp/status", get(mcp_admin::admin_mcp_status))
        .route(
            "/api/v1/admin/config/mcp",
            patch(mcp_admin::admin_update_mcp_config),
        )
        .route(
            "/api/v1/admin/steam/status",
            get(steam_admin::admin_steam_status),
        )
        .route(
            "/api/v1/admin/steam/reconnect",
            post(steam_admin::admin_steam_reconnect),
        )
        .route(
            "/api/v1/admin/steam/auth/qr/start",
            post(steam_admin::admin_steam_start_qr),
        )
        .route(
            "/api/v1/admin/steam/auth/credentials",
            post(steam_admin::admin_steam_start_credentials),
        )
        .route(
            "/api/v1/admin/steam/auth/guard",
            post(steam_admin::admin_steam_submit_guard),
        )
        .route(
            "/api/v1/admin/steam/auth/token",
            post(steam_admin::admin_steam_set_token),
        )
        .route(
            "/api/v1/admin/steam/auth/anonymous",
            post(steam_admin::admin_steam_switch_anonymous),
        )
        .route("/api/v1/admin/items/search", get(items::admin_search_items))
        .route(
            "/api/v1/admin/items/{workshop_id}",
            get(items::admin_get_item_detail),
        )
        .route(
            "/api/v1/admin/items/{workshop_id}/refresh",
            post(items::admin_refresh_item),
        )
        .route(
            "/api/v1/admin/items/{workshop_id}/override",
            post(items::admin_override_item).delete(items::admin_clear_item_override),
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
        .layer(trace_layer())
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

type AccessTraceLayer = TraceLayer<
    SharedClassifier<ServerErrorsAsFailures>,
    fn(&Request) -> tracing::Span,
    (),
    DefaultOnResponse,
    DefaultOnBodyChunk,
    DefaultOnEos,
    DefaultOnFailure,
>;

pub(super) fn trace_layer() -> AccessTraceLayer {
    TraceLayer::new_for_http()
        .make_span_with(access_log_span as fn(&Request) -> tracing::Span)
        .on_request(())
        .on_response(DefaultOnResponse::new().level(Level::INFO))
        .on_failure(DefaultOnFailure::new().level(Level::WARN))
}
