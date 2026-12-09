mod config;
mod oauth;
mod page;
mod tools;

pub use config::McpConfig;

use crate::ServerState;
use axum::{
    extract::{DefaultBodyLimit, Request, State},
    http::{header, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use rmcp::transport::streamable_http_server::{
    session::never::NeverSessionManager, StreamableHttpServerConfig, StreamableHttpService,
};
use std::sync::Arc;

pub(crate) fn router(server: &ServerState) -> Router {
    let config = server.config_store.get().mcp;
    if !config.enabled {
        return Router::new();
    }
    let image_max_bytes = config.image_max_bytes;
    let oauth = match oauth::OAuth::new(config) {
        Ok(oauth) => Arc::new(oauth),
        Err(error) => {
            tracing::error!(%error, "Invalid MCP configuration");
            return Router::new();
        }
    };
    let handler = tools::CatalogTools::new(server.clone(), Arc::clone(&oauth), image_max_bytes);
    let mut transport = StreamableHttpServerConfig::default();
    let public_authority = oauth
        .origin
        .strip_prefix("https://")
        .expect("validated MCP origin");
    transport.allowed_hosts.push(public_authority.to_owned());
    let service = StreamableHttpService::new(
        move || Ok(handler.clone()),
        Arc::new(NeverSessionManager::default()),
        transport
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_max_request_body_bytes(16 * 1024),
    );
    let protected =
        Router::new()
            .route_service("/mcp", service)
            .layer(middleware::from_fn_with_state(
                Arc::clone(&oauth),
                authenticate,
            ));
    let authorization = Router::new()
        .route(oauth::RESOURCE_METADATA, get(oauth::resource_metadata))
        .route(
            "/.well-known/oauth-protected-resource",
            get(oauth::resource_metadata),
        )
        .route(oauth::AUTH_METADATA, get(oauth::auth_metadata))
        .route(oauth::AUTHORIZE, get(oauth::authorize).post(oauth::approve))
        .route(oauth::TOKEN, post(oauth::exchange))
        .layer(DefaultBodyLimit::max(8 * 1024))
        .with_state(Arc::clone(&oauth));
    Router::new()
        .merge(protected)
        .merge(authorization)
        .layer(middleware::from_fn_with_state(oauth, protect_response))
}

async fn authenticate(
    State(oauth): State<Arc<oauth::OAuth>>,
    mut request: Request,
    next: Next,
) -> Response {
    let Some(principal) = oauth.authenticate(request.headers()) else {
        return oauth.challenge(request.headers().contains_key(header::AUTHORIZATION));
    };
    request.headers_mut().remove(header::AUTHORIZATION);
    request.headers_mut().remove(header::COOKIE);
    request.extensions_mut().insert(principal);
    next.run(request).await
}

async fn protect_response(
    State(oauth): State<Arc<oauth::OAuth>>,
    request: Request,
    next: Next,
) -> Response {
    let mut origins = request.headers().get_all(header::ORIGIN).iter();
    let mut response = if origins
        .next()
        .is_some_and(|origin| origin.as_bytes() != oauth.origin.as_bytes())
        || origins.next().is_some()
    {
        StatusCode::FORBIDDEN.into_response()
    } else {
        next.run(request).await
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
