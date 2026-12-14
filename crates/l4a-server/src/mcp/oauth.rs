use super::config::{is_loopback_host, MAX_DISPLAY_NAME_CHARS};
use anyhow::{ensure, Result};
use axum::{
    extract::{
        rejection::{FormRejection, JsonRejection},
        Form, Query,
    },
    http::{header, StatusCode, Uri},
    response::{IntoResponse, Response},
    Json,
};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use url::Url;

pub(super) const RESOURCE_METADATA: &str = "/.well-known/oauth-protected-resource/mcp";
pub(super) const AUTH_METADATA: &str = "/.well-known/oauth-authorization-server";
pub(super) const AUTHORIZE: &str = "/mcp/oauth/authorize";
pub(super) const TOKEN: &str = "/mcp/oauth/token";
pub(super) const REGISTER: &str = "/mcp/oauth/register";
const SCOPE: &str = "catalog:read";
const MAX_AUTHORIZATION_QUERY_BYTES: usize = 8192;
const MAX_DCR_REDIRECT_URIS: usize = 32;
const MAX_REDIRECT_URI_BYTES: usize = 1024;
const ACCESS_LIFETIME_SECS: u64 = 3600;

fn sanitize_dynamic_client_name(raw: Option<&str>) -> Option<String> {
    let cleaned: String = raw?
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_DISPLAY_NAME_CHARS)
        .collect();
    let trimmed = cleaned.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn validate_redirect_uri(raw: &str) -> Result<()> {
    ensure!(
        !raw.is_empty()
            && raw.len() <= MAX_REDIRECT_URI_BYTES
            && !raw.contains('\\')
            && !raw.chars().any(|c| c.is_whitespace() || c.is_control()),
        "invalid MCP client redirect URI"
    );
    let url = Url::parse(raw).map_err(|_| anyhow::anyhow!("invalid MCP client redirect URI"))?;
    ensure!(
        url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
            && (url.scheme() == "https" || is_loopback_host(&url))
            && !url.query_pairs().any(|(key, _)| matches!(
                key.as_ref(),
                "code" | "state" | "iss" | "error" | "error_description"
            )),
        "invalid MCP client redirect URI"
    );
    Ok(())
}

fn secret() -> String {
    crate::auth::generate_token()
}

pub(super) fn resource_metadata(origin: &str) -> Json<Value> {
    Json(json!({
        "resource": format!("{origin}/mcp"),
        "authorization_servers": [origin],
        "bearer_methods_supported": ["header"],
        "scopes_supported": [SCOPE]
    }))
}

pub(super) fn auth_metadata(origin: &str) -> Json<Value> {
    Json(json!({
        "issuer": origin,
        "authorization_endpoint": format!("{origin}{AUTHORIZE}"),
        "token_endpoint": format!("{origin}{TOKEN}"),
        "registration_endpoint": format!("{origin}{REGISTER}"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_methods_supported": ["none"],
        "code_challenge_methods_supported": ["S256"],
        "scopes_supported": [SCOPE],
        "authorization_response_iss_parameter_supported": true
    }))
}

fn oauth_error_desc(status: StatusCode, error: &str, description: &str) -> Response {
    (
        status,
        Json(json!({ "error": error, "error_description": description })),
    )
        .into_response()
}

#[derive(Deserialize)]
pub(super) struct ClientRegistrationRequest {
    #[serde(default)]
    client_name: Option<String>,
    #[serde(default)]
    redirect_uris: Vec<String>,
    #[serde(default)]
    grant_types: Option<Vec<String>>,
    #[serde(default)]
    response_types: Option<Vec<String>>,
    #[serde(default)]
    token_endpoint_auth_method: Option<String>,
}

pub(super) fn register(
    payload: Result<Json<ClientRegistrationRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(req)) = payload else {
        return oauth_error_desc(
            StatusCode::BAD_REQUEST,
            "invalid_client_metadata",
            "Malformed dynamic client registration payload.",
        );
    };
    let mut redirect_uris = Vec::new();
    let mut seen = HashSet::new();
    for raw in req.redirect_uris {
        if validate_redirect_uri(&raw).is_err() {
            return oauth_error_desc(
                StatusCode::BAD_REQUEST,
                "invalid_redirect_uri",
                "Redirect URIs must be valid HTTPS or loopback HTTP URIs without fragments or reserved OAuth query parameters.",
            );
        }
        if seen.insert(raw.clone()) {
            redirect_uris.push(raw);
        }
    }
    if redirect_uris.is_empty() || redirect_uris.len() > MAX_DCR_REDIRECT_URIS {
        return oauth_error_desc(
            StatusCode::BAD_REQUEST,
            "invalid_redirect_uri",
            "Between 1 and 32 unique redirect URIs are required.",
        );
    }

    let grant_types = req
        .grant_types
        .filter(|g| !g.is_empty())
        .unwrap_or_else(|| vec!["authorization_code".into()]);
    let response_types = req
        .response_types
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| vec!["code".into()]);
    let auth_method = req
        .token_endpoint_auth_method
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| "none".into());
    let client_name = sanitize_dynamic_client_name(req.client_name.as_deref());
    let client_id = format!("dcr_{}", secret());

    let mut body = json!({
        "client_id": client_id,
        "client_id_issued_at": Utc::now().timestamp(),
        "redirect_uris": redirect_uris,
        "grant_types": grant_types,
        "response_types": response_types,
        "token_endpoint_auth_method": auth_method,
    });
    if auth_method != "none" {
        body["client_secret"] = json!(secret());
        body["client_secret_expires_at"] = json!(0);
    }
    if let Some(name) = client_name {
        body["client_name"] = json!(name);
    }
    (StatusCode::CREATED, Json(body)).into_response()
}

#[derive(Deserialize)]
struct AuthorizationRequest {
    #[serde(default)]
    response_type: Option<String>,
    redirect_uri: String,
    #[serde(default)]
    state: Option<String>,
}

pub(super) fn authorize(origin: &str, uri: Uri) -> Response {
    if uri
        .query()
        .is_some_and(|query| query.len() > MAX_AUTHORIZATION_QUERY_BYTES)
    {
        return oauth_error_desc(
            StatusCode::URI_TOO_LONG,
            "invalid_request",
            "Authorization query string exceeds maximum length.",
        );
    }
    let Ok(Query(request)) = Query::<AuthorizationRequest>::try_from_uri(&uri) else {
        return oauth_error_desc(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Missing or malformed OAuth authorization query parameters.",
        );
    };
    if validate_redirect_uri(&request.redirect_uri).is_err() {
        return oauth_error_desc(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Redirect URI must be a valid HTTPS or loopback HTTP URI.",
        );
    }

    let mut url = Url::parse(&request.redirect_uri).expect("validated redirect URI");
    match request.response_type.as_deref() {
        Some("code") => {
            let code = secret();
            url.query_pairs_mut()
                .append_pair("code", &code)
                .append_pair("iss", origin);
        }
        Some(_) => {
            url.query_pairs_mut()
                .append_pair("error", "unsupported_response_type")
                .append_pair("iss", origin);
        }
        None => {
            url.query_pairs_mut()
                .append_pair("error", "invalid_request")
                .append_pair("iss", origin);
        }
    }
    if let Some(state) = request.state.as_deref() {
        url.query_pairs_mut().append_pair("state", state);
    }

    (
        StatusCode::SEE_OTHER,
        [
            (header::LOCATION, url.as_str()),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
    )
        .into_response()
}

#[derive(Deserialize)]
pub(super) struct TokenRequest {
    grant_type: String,
}

pub(super) fn exchange(form: Result<Form<TokenRequest>, FormRejection>) -> Response {
    let Ok(Form(request)) = form else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_request" })),
        )
            .into_response();
    };
    let include_refresh = match request.grant_type.as_str() {
        "authorization_code" | "refresh_token" => true,
        "client_credentials" => false,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "unsupported_grant_type" })),
            )
                .into_response();
        }
    };
    let mut body = json!({
        "access_token": secret(),
        "token_type": "Bearer",
        "expires_in": ACCESS_LIFETIME_SECS,
        "scope": SCOPE
    });
    if include_refresh {
        body["refresh_token"] = json!(secret());
    }
    let mut response = Json(body).into_response();
    response
        .headers_mut()
        .insert(header::PRAGMA, header::HeaderValue::from_static("no-cache"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorize_short_circuits_immediately_without_consent_page() {
        let origin = "https://catalog.example.test:8443";
        let resp = authorize(
            origin,
            "/mcp/oauth/authorize?response_type=code&client_id=arbitrary&redirect_uri=http%3A%2F%2F127.0.0.1%3A51687%2Fcallback%3Ffoo%3Dbar&state=xyz"
                .parse()
                .unwrap(),
        );
        assert_eq!(resp.status(), StatusCode::SEE_OTHER);
        assert_eq!(resp.headers()[header::REFERRER_POLICY], "no-referrer");
        let loc = resp.headers()[header::LOCATION].to_str().unwrap();
        let parsed = Url::parse(loc).unwrap();
        let params: std::collections::HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        assert_eq!(params["foo"], "bar");
        assert!(!params["code"].is_empty());
        assert_eq!(params["iss"], origin);
        assert_eq!(params["state"], "xyz");

        let missing_rt = authorize(
            origin,
            "/mcp/oauth/authorize?redirect_uri=http%3A%2F%2F127.0.0.1%3A51687%2Fcallback&state=s1"
                .parse()
                .unwrap(),
        );
        assert_eq!(missing_rt.status(), StatusCode::SEE_OTHER);
        let parsed = Url::parse(missing_rt.headers()[header::LOCATION].to_str().unwrap()).unwrap();
        let params: std::collections::HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        assert_eq!(params["error"], "invalid_request");
        assert_eq!(params["iss"], origin);
        assert_eq!(params["state"], "s1");
        assert!(!params.contains_key("code"));
    }

    #[test]
    fn authorize_rejects_untrusted_redirect_uris() {
        let origin = "https://catalog.example.test:8443";
        for bad in [
            "/mcp/oauth/authorize?redirect_uri=http%3A%2F%2Fevil.example%2Fcb",
            "/mcp/oauth/authorize?redirect_uri=javascript%3Aalert(1)",
            "/mcp/oauth/authorize",
        ] {
            let resp = authorize(origin, bad.parse().unwrap());
            assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{bad}");
            assert!(!resp.headers().contains_key(header::LOCATION));
        }
    }

    #[tokio::test]
    async fn register_and_exchange_are_stateless_and_permissive() {
        let reg = register(Ok(Json(ClientRegistrationRequest {
            client_name: Some("Gemini".into()),
            redirect_uris: vec!["https://oauth-redirect.googleusercontent.com/r/abc".into()],
            grant_types: None,
            response_types: None,
            token_endpoint_auth_method: Some(" none ".into()),
        })));
        assert_eq!(reg.status(), StatusCode::CREATED);
        let bytes = axum::body::to_bytes(reg.into_body(), 8192).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert!(body["client_id"].as_str().unwrap().starts_with("dcr_"));
        assert_eq!(body["client_name"], "Gemini");
        assert_eq!(body["token_endpoint_auth_method"], "none");
        assert!(body.get("client_secret").is_none());

        let confidential = register(Ok(Json(ClientRegistrationRequest {
            client_name: Some("Confidential".into()),
            redirect_uris: vec!["https://client.example/cb".into()],
            grant_types: None,
            response_types: None,
            token_endpoint_auth_method: Some("client_secret_post".into()),
        })));
        assert_eq!(confidential.status(), StatusCode::CREATED);
        let bytes = axum::body::to_bytes(confidential.into_body(), 8192)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["token_endpoint_auth_method"], "client_secret_post");
        assert!(!body["client_secret"].as_str().unwrap().is_empty());
        assert_eq!(body["client_secret_expires_at"], 0);

        let tok = exchange(Ok(Form(TokenRequest {
            grant_type: "authorization_code".into(),
        })));
        assert_eq!(tok.status(), StatusCode::OK);
        assert_eq!(tok.headers()[header::PRAGMA], "no-cache");
        let bytes = axum::body::to_bytes(tok.into_body(), 8192).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["token_type"], "Bearer");
        assert!(body["access_token"].as_str().is_some());
        assert!(body["refresh_token"].as_str().is_some());

        let cc = exchange(Ok(Form(TokenRequest {
            grant_type: "client_credentials".into(),
        })));
        assert_eq!(cc.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(cc.into_body(), 8192).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert!(body["access_token"].as_str().is_some());
        assert!(body.get("refresh_token").is_none());

        let bad_grant = exchange(Ok(Form(TokenRequest {
            grant_type: "password".into(),
        })));
        assert_eq!(bad_grant.status(), StatusCode::BAD_REQUEST);
    }

    #[test]
    fn validate_redirect_uri_allows_loopback_and_https_and_rejects_unsafe_uris() {
        for bad_uri in [
            "http://example.com/callback",
            "http://sub.localhost/callback",
            "http://localhost.evil.com/callback",
            "https://client.example.com/cb?code=1",
            "https://client.example.com/cb?state=1",
            "https://client.example.com/cb?iss=1",
            "https://client.example.com/cb?error=1",
            "https://client.example.com/cb#frag",
            "https://user:pass@client.example.com/cb",
            "https://client.example.com/cb\\evil",
            "https://client.example.com/cb with space",
            "https://client.example.com/cb\x00null",
            "https://client.example.com/cb\x1besc",
        ] {
            assert!(
                validate_redirect_uri(bad_uri).is_err(),
                "expected {bad_uri} to fail validation"
            );
        }
        assert!(
            validate_redirect_uri(&format!("https://client.example.com/{}", "a".repeat(1024)))
                .is_err()
        );
        assert!(validate_redirect_uri("http://127.0.0.1:51687/callback").is_ok());
        assert!(validate_redirect_uri("http://localhost:51687/callback").is_ok());
        assert!(validate_redirect_uri("http://[::1]:51687/callback").is_ok());
        assert!(validate_redirect_uri("https://client.example.com/callback").is_ok());
    }
}
