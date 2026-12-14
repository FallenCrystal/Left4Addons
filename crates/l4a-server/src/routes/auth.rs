use super::{
    internal_err, spawn_detached, AdminActor, ApiError, ApiResult, AuthRouteState, RouteState,
};
use crate::auth::{build_clear_session_cookie, build_session_cookie};
use axum::{
    extract::State,
    http::{header::SET_COOKIE, HeaderMap, HeaderValue, StatusCode},
    response::IntoResponse,
    Json,
};
use l4a_protocol::{AdminChangePasswordRequest, AdminLoginRequest, AdminSessionInfo};
use serde_json::{json, Value};

pub(super) async fn admin_login(
    State(state): State<AuthRouteState>,
    Json(req): Json<AdminLoginRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let session = state.auth.login(&req.username, &req.password)?;
    let secure = !state.config_store.get().admin.allow_insecure_http;
    let cookie = build_session_cookie(&session.token, state.auth.session_ttl_secs(), secure);
    let mut headers = HeaderMap::new();
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        headers.insert(SET_COOKIE, val);
    }
    Ok((headers, Json(session)))
}

pub(super) async fn admin_logout(
    State(state): State<AuthRouteState>,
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

pub(super) async fn admin_session_me(
    State(state): State<AuthRouteState>,
    headers: HeaderMap,
) -> Json<AdminSessionInfo> {
    Json(state.auth.session_info(&headers))
}

pub(super) async fn admin_change_password(
    State(state): State<RouteState>,
    AdminActor(actor): AdminActor,
    headers: HeaderMap,
    Json(req): Json<AdminChangePasswordRequest>,
) -> ApiResult<Value> {
    spawn_detached(async move {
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
        .map_err(|err| internal_err(err.into()))??;

        state
            .audit(
                actor,
                "password_change",
                "管理员更新控制台密码并持久化至配置文件".into(),
            )
            .await;

        Ok(())
    })
    .await?;

    Ok(Json(json!({ "ok": true })))
}
