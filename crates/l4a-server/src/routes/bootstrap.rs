use super::{
    auth, check_admin_csrf, guard_admin_api, router, trace_layer, AdminActor, ApiError,
    AuthRouteState,
};
use crate::auth::AdminAuthManager;
use crate::config::CatalogConfigStore;
use crate::db::MigrationProgress;
use crate::web_assets;
use crate::ServerState;
use axum::{
    extract::{FromRef, Request, State},
    http::{
        header::{ACCESS_CONTROL_ALLOW_ORIGIN, CACHE_CONTROL},
        HeaderValue, StatusCode,
    },
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::json;
use std::sync::{Arc, OnceLock};
use tower_http::cors::CorsLayer;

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

impl FromRef<BootstrapState> for AuthRouteState {
    fn from_ref(state: &BootstrapState) -> Self {
        Self {
            config_store: Arc::clone(&state.config_store),
            auth: Arc::clone(&state.auth),
        }
    }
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
        .route("/api/v1/admin/auth/login", post(auth::admin_login))
        .route("/api/v1/admin/auth/logout", post(auth::admin_logout))
        .route("/api/v1/admin/auth/me", get(auth::admin_session_me))
        .route("/api/v1/admin/overview", get(bootstrap_admin_overview))
        .layer(middleware::from_fn_with_state(
            bstate.clone(),
            guard_admin_api,
        ));

    let bootstrap = Router::new()
        .merge(public_bootstrap)
        .merge(admin_bootstrap)
        .fallback(bootstrap_api_unavailable)
        .with_state(bstate)
        .layer(trace_layer());

    // Select the active router before matching a path so its parameters are captured only once.
    let ready_for_dispatch = Arc::clone(&ready);
    let app = Router::new().fallback_service(tower::service_fn(move |request: Request| {
        let active = ready_for_dispatch.get().unwrap_or(&bootstrap);
        tower::ServiceExt::oneshot(active.clone(), request)
    }));

    (app, BootstrapRouterHandle { ready, progress })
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

async fn bootstrap_admin_overview(
    State(state): State<BootstrapState>,
    _actor: AdminActor,
) -> Response {
    let phase = state.progress.get();
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({
            "starting": true,
            "phase": phase,
            "error": format!("数据库正在执行启动迁移：{phase}"),
        })),
    )
        .into_response()
}

async fn bootstrap_api_unavailable(
    State(state): State<BootstrapState>,
    request: Request,
) -> Result<Response, ApiError> {
    let path = request.uri().path();
    let is_admin_api = path.starts_with("/api/v1/admin/");
    if is_admin_api {
        check_admin_csrf(&state.auth, &request)?;
        state.auth.verify_admin(request.headers())?;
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
    if is_admin_api {
        resp.headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    } else {
        resp.headers_mut()
            .insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    }
    Ok(resp)
}
