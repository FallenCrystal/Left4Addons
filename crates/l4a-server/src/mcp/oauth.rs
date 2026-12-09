use super::{
    config::{matches_redirect, McpConfig, Policy},
    page::{self, CallbackOutcome, CallbackView, ConsentView, ErrorView},
};
use axum::{
    extract::{rejection::FormRejection, ConnectInfo, Extension, Form, Query, State},
    http::{header, HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use url::Url;

pub(super) const RESOURCE_METADATA: &str = "/.well-known/oauth-protected-resource/mcp";
pub(super) const AUTH_METADATA: &str = "/.well-known/oauth-authorization-server";
pub(super) const AUTHORIZE: &str = "/mcp/oauth/authorize";
pub(super) const TOKEN: &str = "/mcp/oauth/token";
const SCOPE: &str = "catalog:read";
const COOKIE: &str = "__Host-l4a_mcp_browser";
const SECRET_LEN: usize = 68;
const MAX_AUTHORIZATION_QUERY_BYTES: usize = 4096;
const MAX_PENDING_AUTHORIZATIONS: usize = 1024;
const MAX_AUTHORIZATIONS_PER_SOURCE: usize = 16;
const MAX_TOKEN_ATTEMPTS: u8 = 5;
const MAX_PUBLIC_GRANTS: usize = 2048;
const MAX_PUBLIC_GRANTS_PER_SOURCE: usize = 32;
const MAX_DEDICATED_GRANTS: usize = 2048;
const REFRESH_INTERVAL: Duration = Duration::from_secs(60);
const MAX_REFRESH_ROTATIONS: u16 = 256;
const FORM_LIFETIME: Duration = Duration::from_secs(300);
const CODE_LIFETIME: Duration = Duration::from_secs(120);
const ACCESS_LIFETIME: Duration = Duration::from_secs(3600);
const GRANT_LIFETIME: Duration = Duration::from_secs(7 * 86400);

type Hash = [u8; 32];

fn digest(value: &str) -> Hash {
    Sha256::digest(value.as_bytes()).into()
}

fn secret() -> String {
    let value = crate::auth::generate_token();
    debug_assert_eq!(value.len(), SECRET_LEN);
    value
}

fn equal(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0, |difference, (a, b)| difference | (a ^ b))
            == 0
}

#[derive(Clone, Hash, PartialEq, Eq)]
enum Bucket {
    Public(Hash),
    Dedicated(String),
}

#[derive(Clone)]
pub(super) struct Principal {
    bucket: Bucket,
    pub policy: Arc<Policy>,
}

#[derive(Deserialize)]
pub(super) struct AuthorizationRequest {
    response_type: String,
    client_id: String,
    redirect_uri: String,
    resource: String,
    code_challenge: String,
    code_challenge_method: String,
    scope: Option<String>,
    state: Option<String>,
}

struct Pending {
    source: Option<IpAddr>,
    request: AuthorizationRequest,
    browser: Hash,
    expires: Instant,
    failed_attempts: u8,
}

struct Code {
    source: Option<IpAddr>,
    request: AuthorizationRequest,
    dedicated: Option<String>,
    expires: Instant,
}

struct Grant {
    principal: Principal,
    source: Option<IpAddr>,
    client_id: String,
    expires: Instant,
    last_used: Instant,
    touch_seq: u64,
    access_tokens: [Option<Hash>; 2],
    refresh_after: Instant,
    rotations: u16,
}

enum RefreshLimit {
    Exhausted,
    RetryAfter(Duration),
}

impl Grant {
    fn is_public(&self) -> bool {
        matches!(self.principal.bucket, Bucket::Public(_))
    }

    fn touch(&mut self, now: Instant, seq: u64) {
        self.last_used = now;
        self.touch_seq = seq;
    }

    fn rotate(&mut self, now: Instant) -> Result<(), RefreshLimit> {
        if self.rotations >= MAX_REFRESH_ROTATIONS {
            return Err(RefreshLimit::Exhausted);
        }
        if self.refresh_after > now {
            return Err(RefreshLimit::RetryAfter(self.refresh_after - now));
        }
        self.rotations += 1;
        self.refresh_after = now + REFRESH_INTERVAL;
        Ok(())
    }
}

struct Access {
    grant: Hash,
    expires: Instant,
}

#[derive(Clone, Copy)]
struct Refresh {
    grant: Hash,
    used: bool,
}

#[derive(Default)]
struct Runtime {
    pending: HashMap<Hash, Pending>,
    codes: HashMap<Hash, Code>,
    grants: HashMap<Hash, Grant>,
    access: HashMap<Hash, Access>,
    refresh: HashMap<Hash, Refresh>,
    calls: HashMap<Bucket, VecDeque<Instant>>,
    next_cleanup: Option<Instant>,
    touch_seq: u64,
}

impl Runtime {
    fn next_touch(&mut self) -> u64 {
        self.touch_seq = self.touch_seq.wrapping_add(1);
        self.touch_seq
    }

    fn clean(&mut self, now: Instant, tokens: &HashMap<String, (Hash, Arc<Policy>)>) {
        if self.next_cleanup.is_some_and(|next| next > now) {
            return;
        }
        self.clean_now(now, tokens);
    }

    fn clean_now(&mut self, now: Instant, tokens: &HashMap<String, (Hash, Arc<Policy>)>) {
        self.next_cleanup = Some(now + Duration::from_secs(30));
        self.pending.retain(|_, record| record.expires > now);
        self.codes.retain(|_, record| record.expires > now);
        self.grants.retain(|_, record| record.expires > now);
        self.access
            .retain(|_, record| record.expires > now && self.grants.contains_key(&record.grant));
        self.refresh
            .retain(|_, record| self.grants.contains_key(&record.grant));
        self.calls.retain(|bucket, calls| match bucket {
            Bucket::Public(id) => self.grants.contains_key(id),
            Bucket::Dedicated(id) => tokens.get(id).is_some_and(|(_, policy)| {
                prune(calls, &policy.quotas, now);
                !calls.is_empty()
            }),
        });
    }

    fn revoke_grant(&mut self, id: Hash) {
        if let Some(grant) = self.grants.remove(&id) {
            for token in grant.access_tokens.into_iter().flatten() {
                self.access.remove(&token);
            }
            self.refresh.retain(|_, record| record.grant != id);
            if matches!(grant.principal.bucket, Bucket::Public(_)) {
                self.calls.remove(&grant.principal.bucket);
            }
        }
    }

    fn public_grant_count(&self) -> usize {
        self.grants.values().filter(|g| g.is_public()).count()
    }

    fn public_source_grant_count(&self, source: Option<IpAddr>) -> usize {
        self.grants
            .values()
            .filter(|g| g.is_public() && g.source == source)
            .count()
    }

    fn dedicated_grant_count(&self) -> usize {
        self.grants.values().filter(|g| !g.is_public()).count()
    }

    fn evict_lru_grant(&mut self, public: bool, only_source: Option<Option<IpAddr>>) -> bool {
        let victim = self
            .grants
            .iter()
            .filter(|(_, grant)| {
                grant.is_public() == public
                    && only_source.is_none_or(|source| grant.source == source)
            })
            .min_by_key(|(_, grant)| (grant.last_used, grant.touch_seq))
            .map(|(id, _)| *id);
        if let Some(id) = victim {
            self.revoke_grant(id);
            true
        } else {
            false
        }
    }

    fn admit_grant(
        &mut self,
        id: Hash,
        grant: Grant,
        now: Instant,
        tokens: &HashMap<String, (Hash, Arc<Policy>)>,
    ) {
        self.admit_grant_with_limits(
            id,
            grant,
            now,
            tokens,
            MAX_PUBLIC_GRANTS,
            MAX_PUBLIC_GRANTS_PER_SOURCE,
            MAX_DEDICATED_GRANTS,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn admit_grant_with_limits(
        &mut self,
        id: Hash,
        mut grant: Grant,
        now: Instant,
        tokens: &HashMap<String, (Hash, Arc<Policy>)>,
        max_public: usize,
        max_public_per_source: usize,
        max_dedicated: usize,
    ) {
        if grant.is_public() {
            let source = grant.source;
            if self.public_source_grant_count(source) >= max_public_per_source
                || self.public_grant_count() >= max_public
            {
                self.clean_now(now, tokens);
            }
            while self.public_source_grant_count(source) >= max_public_per_source {
                if !self.evict_lru_grant(true, Some(source)) {
                    break;
                }
            }
            while self.public_grant_count() >= max_public {
                if !self.evict_lru_grant(true, None) {
                    break;
                }
            }
        } else {
            if self.dedicated_grant_count() >= max_dedicated {
                self.clean_now(now, tokens);
            }
            while self.dedicated_grant_count() >= max_dedicated {
                if !self.evict_lru_grant(false, None) {
                    break;
                }
            }
        }
        let seq = self.next_touch();
        grant.touch(now, seq);
        self.grants.insert(id, grant);
    }

    fn authorization_slots_full(&self) -> bool {
        self.pending.len() + self.codes.len() >= MAX_PENDING_AUTHORIZATIONS
    }

    fn source_slots_full(&self, source: Option<IpAddr>, now: Instant) -> bool {
        self.pending
            .values()
            .filter(|entry| entry.source == source && entry.expires > now)
            .count()
            + self
                .codes
                .values()
                .filter(|entry| entry.source == source && entry.expires > now)
                .count()
            >= MAX_AUTHORIZATIONS_PER_SOURCE
    }

    fn issue(&mut self, id: Hash, now: Instant) -> Json<Value> {
        let access = secret();
        let refresh = secret();
        let seq = self.next_touch();
        let grant = self
            .grants
            .get_mut(&id)
            .expect("grant exists when issuing tokens");
        grant.touch(now, seq);
        let expires = grant.expires.min(now + ACCESS_LIFETIME);
        let access_hash = digest(&access);
        let [current, previous] = grant.access_tokens;
        if let Some(previous) = previous {
            self.access.remove(&previous);
        }
        grant.access_tokens = [Some(access_hash), current];
        self.access
            .insert(access_hash, Access { grant: id, expires });
        self.refresh.insert(
            digest(&refresh),
            Refresh {
                grant: id,
                used: false,
            },
        );
        Json(json!({
            "access_token": access, "refresh_token": refresh, "token_type": "Bearer",
            "expires_in": (expires - now).as_secs(), "scope": SCOPE
        }))
    }
}

pub(super) struct OAuth {
    pub origin: String,
    pub resource: String,
    config: McpConfig,
    public_policy: Arc<Policy>,
    tokens: HashMap<String, (Hash, Arc<Policy>)>,
    runtime: Mutex<Runtime>,
}

impl OAuth {
    pub fn new(config: McpConfig) -> anyhow::Result<Self> {
        config.validate()?;
        let origin = config.origin()?;
        let tokens = config
            .tokens
            .iter()
            .map(|(id, token)| {
                let mut hash = [0; 32];
                hex::decode_to_slice(&token.token_sha256, &mut hash)?;
                Ok((id.clone(), (hash, Arc::new(token.policy()))))
            })
            .collect::<Result<_, hex::FromHexError>>()?;
        Ok(Self {
            resource: format!("{origin}/mcp"),
            origin,
            public_policy: Arc::new(config.public.policy()),
            config,
            tokens,
            runtime: Mutex::new(Runtime::default()),
        })
    }

    pub fn authenticate(&self, headers: &HeaderMap) -> Option<Principal> {
        let mut values = headers.get_all(header::AUTHORIZATION).iter();
        let (scheme, token) = values.next()?.to_str().ok()?.split_once(' ')?;
        if values.next().is_some()
            || !scheme.eq_ignore_ascii_case("bearer")
            || token.len() != SECRET_LEN
        {
            return None;
        }
        let now = Instant::now();
        let mut runtime = self.runtime.lock().unwrap();
        runtime.clean(now, &self.tokens);
        let grant_id = runtime
            .access
            .get(&digest(token))
            .filter(|access| access.expires > now)?
            .grant;
        let seq = runtime.next_touch();
        let grant = runtime
            .grants
            .get_mut(&grant_id)
            .filter(|grant| grant.expires > now)?;
        grant.touch(now, seq);
        Some(grant.principal.clone())
    }

    pub fn challenge(&self, invalid: bool) -> Response {
        let error = if invalid {
            ", error=\"invalid_token\""
        } else {
            ""
        };
        (
            StatusCode::UNAUTHORIZED,
            [(
                header::WWW_AUTHENTICATE,
                format!(
                    "Bearer resource_metadata=\"{}{RESOURCE_METADATA}\", scope=\"{SCOPE}\"{error}",
                    self.origin
                ),
            )],
        )
            .into_response()
    }

    pub fn charge(&self, principal: &Principal) -> Result<(), u64> {
        let mut runtime = self.runtime.lock().unwrap();
        charge(
            runtime.calls.entry(principal.bucket.clone()).or_default(),
            &principal.policy,
            Instant::now(),
        )
    }

    fn dedicated(&self, submitted: &str) -> Option<String> {
        let candidate = digest(submitted);
        let mut found = None;
        for (id, (expected, _)) in &self.tokens {
            if equal(&candidate, expected) {
                found = Some(id.clone());
            }
        }
        found
    }
}

fn prune(calls: &mut VecDeque<Instant>, quotas: &[super::config::Quota], now: Instant) {
    let longest = quotas
        .iter()
        .map(|q| q.window_secs)
        .max()
        .unwrap_or_default();
    while calls
        .front()
        .is_some_and(|time| now.duration_since(*time) >= Duration::from_secs(longest.into()))
    {
        calls.pop_front();
    }
}

fn charge(calls: &mut VecDeque<Instant>, policy: &Policy, now: Instant) -> Result<(), u64> {
    prune(calls, &policy.quotas, now);
    let mut wait = Duration::ZERO;
    for quota in &policy.quotas {
        let window = Duration::from_secs(quota.window_secs.into());
        if let Some(time) = calls.iter().rev().nth(quota.limit as usize - 1) {
            wait = wait.max(window.saturating_sub(now.duration_since(*time)));
        }
    }
    if !wait.is_zero() {
        return Err(wait.as_secs() + u64::from(wait.subsec_nanos() != 0));
    }
    calls.push_back(now);
    Ok(())
}

pub(super) async fn resource_metadata(State(oauth): State<Arc<OAuth>>) -> Json<Value> {
    Json(json!({
        "resource": oauth.resource, "authorization_servers": [oauth.origin],
        "bearer_methods_supported": ["header"], "scopes_supported": [SCOPE]
    }))
}

pub(super) async fn auth_metadata(State(oauth): State<Arc<OAuth>>) -> Json<Value> {
    Json(json!({
        "issuer": oauth.origin, "authorization_endpoint": format!("{}{AUTHORIZE}", oauth.origin),
        "token_endpoint": format!("{}{TOKEN}", oauth.origin),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_methods_supported": ["none"],
        "code_challenge_methods_supported": ["S256"],
        "scopes_supported": [SCOPE], "authorization_response_iss_parameter_supported": true
    }))
}

fn oauth_error(status: StatusCode, error: &str) -> Response {
    (status, Json(json!({ "error": error }))).into_response()
}

fn callback_url(request: &AuthorizationRequest, issuer: &str, result: (&str, &str)) -> Url {
    let mut url = Url::parse(&request.redirect_uri).expect("validated redirect URI");
    url.query_pairs_mut()
        .append_pair(result.0, result.1)
        .append_pair("iss", issuer);
    if let Some(state) = &request.state {
        url.query_pairs_mut().append_pair("state", state);
    }
    url
}

fn redirect(request: &AuthorizationRequest, issuer: &str, result: (&str, &str)) -> Response {
    let url = callback_url(request, issuer, result);
    (
        StatusCode::SEE_OTHER,
        [
            (header::LOCATION, url.as_str()),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
    )
        .into_response()
}

fn cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(key, value)| {
            (key == COOKIE
                && value.len() == SECRET_LEN
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_'))
            .then_some(value)
        })
}

fn client_source(
    peer: Option<SocketAddr>,
    headers: &HeaderMap,
    trusted_proxies: &[IpAddr],
) -> Option<IpAddr> {
    let peer = peer?.ip().to_canonical();
    let trusted = |ip| {
        trusted_proxies
            .iter()
            .any(|proxy| proxy.to_canonical() == ip)
    };
    if trusted(peer) {
        // Only hops to the right of the first untrusted address can vouch for it.
        for entry in headers.get_all("x-forwarded-for").iter().rev() {
            let Ok(entry) = entry.to_str() else { break };
            for raw in entry.rsplit(',') {
                let Ok(ip) = raw.trim().parse::<IpAddr>() else {
                    return Some(peer);
                };
                let ip = ip.to_canonical();
                if !trusted(ip) {
                    return Some(ip);
                }
            }
        }
    }
    Some(peer)
}

pub(super) async fn authorize(
    State(oauth): State<Arc<OAuth>>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if uri
        .query()
        .is_some_and(|query| query.len() > MAX_AUTHORIZATION_QUERY_BYTES)
    {
        return page::error_response(
            StatusCode::URI_TOO_LONG,
            &ErrorView {
                origin: &oauth.origin,
                code: "invalid_request",
                title: "授权请求过长",
                message: "当前授权链接超出了服务端允许的长度上限，请检查客户端配置后重试。",
                retry_after_secs: None,
            },
        );
    }
    let Ok(Query(request)) = Query::<AuthorizationRequest>::try_from_uri(&uri) else {
        return page::error_response(
            StatusCode::BAD_REQUEST,
            &ErrorView {
                origin: &oauth.origin,
                code: "invalid_request",
                title: "无效的授权请求",
                message: "授权链接缺少必需的 OAuth 参数或格式有误，请从 MCP 客户端重新发起连接。",
                retry_after_secs: None,
            },
        );
    };
    if !oauth
        .config
        .clients
        .get(&request.client_id)
        .is_some_and(|client| {
            client
                .redirect_uris
                .iter()
                .any(|uri| matches_redirect(uri, &request.redirect_uri))
        })
    {
        return page::error_response(
            StatusCode::BAD_REQUEST,
            &ErrorView {
                origin: &oauth.origin,
                code: "invalid_request",
                title: "未登记的客户端或回调地址",
                message:
                    "请求的 client_id 或 redirect_uri 未在服务端配置的 [mcp.clients] 白名单中。",
                retry_after_secs: None,
            },
        );
    }
    if request.response_type != "code" {
        return redirect(
            &request,
            &oauth.origin,
            ("error", "unsupported_response_type"),
        );
    }
    if !scope_valid(request.scope.as_deref()) {
        return redirect(&request, &oauth.origin, ("error", "invalid_scope"));
    }
    if request.resource != oauth.resource
        || request.code_challenge_method != "S256"
        || URL_SAFE_NO_PAD
            .decode(&request.code_challenge)
            .map_or(true, |value| value.len() != 32)
    {
        return redirect(&request, &oauth.origin, ("error", "invalid_request"));
    }

    let source = client_source(
        peer.map(|Extension(ConnectInfo(peer))| peer),
        &headers,
        &oauth.config.trusted_proxy_ips,
    );
    let mut runtime = oauth.runtime.lock().unwrap();
    let now = Instant::now();
    runtime.clean(now, &oauth.tokens);
    if runtime.source_slots_full(source, now) {
        return page::error_response(
            StatusCode::TOO_MANY_REQUESTS,
            &ErrorView {
                origin: &oauth.origin,
                code: "temporarily_unavailable",
                title: "授权请求过于频繁",
                message: "当前来源已有过多待确认的授权会话，请稍候片刻后再试。",
                retry_after_secs: Some(30),
            },
        );
    }
    if runtime.authorization_slots_full() {
        runtime.clean_now(now, &oauth.tokens);
    }
    if runtime.authorization_slots_full() {
        return page::error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &ErrorView {
                origin: &oauth.origin,
                code: "temporarily_unavailable",
                title: "授权服务暂时繁忙",
                message: "服务端待处理的授权会话已达上限，请稍后再试。",
                retry_after_secs: Some(30),
            },
        );
    }
    let client_id = request.client_id.clone();
    let redirect_uri = request.redirect_uri.clone();
    let scope = request.scope.clone().unwrap_or_else(|| SCOPE.to_owned());
    let browser = cookie(&headers).map(str::to_owned).unwrap_or_else(secret);
    let form_id = secret();
    runtime.pending.insert(
        digest(&form_id),
        Pending {
            source,
            request,
            browser: digest(&browser),
            expires: now + FORM_LIFETIME,
            failed_attempts: 0,
        },
    );
    drop(runtime);
    let set_cookie =
        format!("{COOKIE}={browser}; Secure; HttpOnly; SameSite=Lax; Path=/; Max-Age=300");
    page::consent_response(
        StatusCode::OK,
        Some(set_cookie),
        &ConsentView {
            origin: &oauth.origin,
            client_id: &client_id,
            redirect_uri: &redirect_uri,
            scope: &scope,
            form_id: &form_id,
            authorize_action: AUTHORIZE,
            public_policy: oauth
                .config
                .public
                .enabled
                .then_some(oauth.public_policy.as_ref()),
            allow_dedicated_token: !oauth.tokens.is_empty(),
            error_message: None,
        },
    )
}

#[derive(Deserialize)]
pub(super) struct Consent {
    form_id: String,
    action: String,
    token: Option<String>,
}

pub(super) async fn approve(
    State(oauth): State<Arc<OAuth>>,
    headers: HeaderMap,
    Form(form): Form<Consent>,
) -> Response {
    let key = digest(&form.form_id);
    let now = Instant::now();
    let mut runtime = oauth.runtime.lock().unwrap();
    runtime.clean(now, &oauth.tokens);
    let Some(pending) = runtime.pending.get_mut(&key).filter(|pending| {
        pending.expires > now
            && cookie(&headers).is_some_and(|browser| equal(&digest(browser), &pending.browser))
    }) else {
        return page::error_response(
            StatusCode::BAD_REQUEST,
            &ErrorView {
                origin: &oauth.origin,
                code: "invalid_request",
                title: "授权会话已失效",
                message:
                    "当前授权表单已过期、已提交，或浏览器会话校验未通过。请返回 MCP 客户端重新发起授权。",
                retry_after_secs: None,
            },
        );
    };

    let dedicated = match form.action.as_str() {
        "public" if oauth.config.public.enabled => None,
        "token" if !oauth.tokens.is_empty() => {
            let Some(id) = form
                .token
                .as_deref()
                .and_then(|token| oauth.dedicated(token))
            else {
                pending.failed_attempts = pending.failed_attempts.saturating_add(1);
                if pending.failed_attempts >= MAX_TOKEN_ATTEMPTS {
                    runtime.pending.remove(&key);
                    drop(runtime);
                    return page::error_response(
                        StatusCode::FORBIDDEN,
                        &ErrorView {
                            origin: &oauth.origin,
                            code: "access_denied",
                            title: "专用 Token 尝试次数过多",
                            message: "当前授权会话的专用 Token 校验连续失败次数已达上限，请返回 MCP 客户端重新发起授权。",
                            retry_after_secs: None,
                        },
                    );
                }
                let client_id = pending.request.client_id.clone();
                let redirect_uri = pending.request.redirect_uri.clone();
                let scope = pending
                    .request
                    .scope
                    .clone()
                    .unwrap_or_else(|| SCOPE.to_owned());
                drop(runtime);
                let error_message = if form.token.as_deref().is_none_or(|t| t.trim().is_empty()) {
                    "请输入专用 Token 后再继续授权。"
                } else {
                    "专用 Token 无效，请核对后重新输入。"
                };
                return page::consent_response(
                    StatusCode::FORBIDDEN,
                    None,
                    &ConsentView {
                        origin: &oauth.origin,
                        client_id: &client_id,
                        redirect_uri: &redirect_uri,
                        scope: &scope,
                        form_id: &form.form_id,
                        authorize_action: AUTHORIZE,
                        public_policy: oauth
                            .config
                            .public
                            .enabled
                            .then_some(oauth.public_policy.as_ref()),
                        allow_dedicated_token: true,
                        error_message: Some(error_message),
                    },
                );
            };
            Some(id)
        }
        "deny" => {
            let url = callback_url(&pending.request, &oauth.origin, ("error", "access_denied"));
            let client_id = pending.request.client_id.clone();
            runtime.pending.remove(&key);
            drop(runtime);
            return page::callback_response(&CallbackView {
                origin: &oauth.origin,
                client_id: &client_id,
                callback_url: &url,
                outcome: CallbackOutcome::Denied,
            });
        }
        _ => {
            return page::error_response(
                StatusCode::FORBIDDEN,
                &ErrorView {
                    origin: &oauth.origin,
                    code: "access_denied",
                    title: "不支持的授权方式",
                    message: "当前服务端未启用所选的授权方式，请联系管理员或改用其他可用方式。",
                    retry_after_secs: None,
                },
            );
        }
    };
    let pending = runtime.pending.remove(&key).unwrap();
    let client_id = pending.request.client_id.clone();
    let outcome = if dedicated.is_some() {
        CallbackOutcome::ApprovedDedicated
    } else {
        CallbackOutcome::ApprovedPublic
    };
    let code = secret();
    let url = callback_url(&pending.request, &oauth.origin, ("code", &code));
    runtime.codes.insert(
        digest(&code),
        Code {
            source: pending.source,
            request: pending.request,
            dedicated,
            expires: now + CODE_LIFETIME,
        },
    );
    drop(runtime);
    page::callback_response(&CallbackView {
        origin: &oauth.origin,
        client_id: &client_id,
        callback_url: &url,
        outcome,
    })
}

#[derive(Deserialize)]
pub(super) struct TokenRequest {
    grant_type: String,
    client_id: String,
    resource: String,
    code: Option<String>,
    redirect_uri: Option<String>,
    code_verifier: Option<String>,
    refresh_token: Option<String>,
    scope: Option<String>,
}

fn scope_valid(scope: Option<&str>) -> bool {
    scope.is_none_or(|value| value == SCOPE)
}

pub(super) async fn exchange(
    State(oauth): State<Arc<OAuth>>,
    form: Result<Form<TokenRequest>, FormRejection>,
) -> Response {
    let Ok(Form(request)) = form else {
        return oauth_error(StatusCode::BAD_REQUEST, "invalid_request");
    };
    let invalid_grant = || oauth_error(StatusCode::BAD_REQUEST, "invalid_grant");
    if !oauth.config.clients.contains_key(&request.client_id) {
        return oauth_error(StatusCode::BAD_REQUEST, "invalid_client");
    }
    if request.resource != oauth.resource {
        return oauth_error(StatusCode::BAD_REQUEST, "invalid_target");
    }
    if !scope_valid(request.scope.as_deref()) {
        return oauth_error(StatusCode::BAD_REQUEST, "invalid_scope");
    }
    let now = Instant::now();
    let mut runtime = oauth.runtime.lock().unwrap();
    runtime.clean(now, &oauth.tokens);

    let id = match request.grant_type.as_str() {
        "authorization_code" => {
            let (Some(code), Some(verifier)) =
                (request.code.as_deref(), request.code_verifier.as_deref())
            else {
                return oauth_error(StatusCode::BAD_REQUEST, "invalid_request");
            };
            if !(43..=128).contains(&verifier.len())
                || !verifier
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
            {
                return invalid_grant();
            }
            let hash = digest(code);
            if !runtime.codes.get(&hash).is_some_and(|code| {
                code.expires > now
                    && code.request.client_id == request.client_id
                    && request.redirect_uri.as_deref() == Some(code.request.redirect_uri.as_str())
                    && equal(
                        URL_SAFE_NO_PAD.encode(digest(verifier)).as_bytes(),
                        code.request.code_challenge.as_bytes(),
                    )
            }) {
                return invalid_grant();
            }
            let code = runtime.codes.remove(&hash).unwrap();
            let id = digest(&secret());
            let principal = match code.dedicated {
                Some(id) => Principal {
                    policy: oauth.tokens[&id].1.clone(),
                    bucket: Bucket::Dedicated(id),
                },
                None => Principal {
                    policy: oauth.public_policy.clone(),
                    bucket: Bucket::Public(id),
                },
            };
            runtime.admit_grant(
                id,
                Grant {
                    principal,
                    source: code.source,
                    client_id: request.client_id,
                    expires: now + GRANT_LIFETIME,
                    last_used: now,
                    touch_seq: 0,
                    access_tokens: [None; 2],
                    refresh_after: now,
                    rotations: 0,
                },
                now,
                &oauth.tokens,
            );
            id
        }
        "refresh_token" => {
            let Some(token) = request.refresh_token.as_deref() else {
                return oauth_error(StatusCode::BAD_REQUEST, "invalid_request");
            };
            let hash = digest(token);
            let Some(refresh) = runtime.refresh.get(&hash).copied() else {
                return invalid_grant();
            };
            let id = refresh.grant;
            if !runtime
                .grants
                .get(&id)
                .is_some_and(|grant| grant.expires > now && grant.client_id == request.client_id)
            {
                return invalid_grant();
            }
            if refresh.used {
                runtime.revoke_grant(id);
                return invalid_grant();
            }
            let grant = runtime.grants.get_mut(&id).unwrap();
            match grant.rotate(now) {
                Ok(()) => {}
                Err(RefreshLimit::Exhausted) => return invalid_grant(),
                Err(RefreshLimit::RetryAfter(wait)) => {
                    let seconds = wait.as_secs() + u64::from(wait.subsec_nanos() != 0);
                    return (
                        [(header::RETRY_AFTER, seconds.to_string())],
                        oauth_error(StatusCode::TOO_MANY_REQUESTS, "temporarily_unavailable"),
                    )
                        .into_response();
                }
            }
            runtime.refresh.get_mut(&hash).unwrap().used = true;
            id
        }
        _ => return oauth_error(StatusCode::BAD_REQUEST, "unsupported_grant_type"),
    };

    let mut response = runtime.issue(id, now).into_response();
    response
        .headers_mut()
        .insert(header::PRAGMA, header::HeaderValue::from_static("no-cache"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::config::Quota;
    use std::net::Ipv4Addr;

    fn sample_grant(bucket: Bucket, source: Option<IpAddr>, start: Instant) -> Grant {
        Grant {
            principal: Principal {
                bucket,
                policy: Arc::new(super::super::config::PublicConfig::default().policy()),
            },
            source,
            client_id: "test".into(),
            expires: start + GRANT_LIFETIME,
            last_used: start,
            touch_seq: 0,
            access_tokens: [None; 2],
            refresh_after: start,
            rotations: 0,
        }
    }

    #[test]
    fn secret_matches_expected_length_and_charset() {
        let token = secret();
        assert_eq!(token.len(), SECRET_LEN);
        assert!(token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_'));
    }

    #[test]
    fn rotated_credentials_have_bounded_access_and_replay_state() {
        let id = digest("test grant");
        let start = Instant::now();
        let mut runtime = Runtime::default();
        runtime
            .grants
            .insert(id, sample_grant(Bucket::Public(id), None, start));

        let mut token = runtime.issue(id, start);
        let original_refresh = digest(token["refresh_token"].as_str().unwrap());
        let mut now = start;
        for _ in 0..MAX_REFRESH_ROTATIONS {
            let spent = digest(token["refresh_token"].as_str().unwrap());
            assert!(runtime.grants.get_mut(&id).unwrap().rotate(now).is_ok());
            runtime.refresh.get_mut(&spent).unwrap().used = true;
            token = runtime.issue(id, now);
            assert!(runtime.access.len() <= 2);
            assert!(matches!(
                runtime.grants.get_mut(&id).unwrap().rotate(now),
                Err(RefreshLimit::RetryAfter(_) | RefreshLimit::Exhausted)
            ));
            now += REFRESH_INTERVAL;
        }
        assert!(matches!(
            runtime.grants.get_mut(&id).unwrap().rotate(now),
            Err(RefreshLimit::Exhausted)
        ));
        assert_eq!(
            runtime.refresh.len(),
            usize::from(MAX_REFRESH_ROTATIONS) + 1
        );
        assert!(runtime.refresh[&original_refresh].used);
        runtime.clean(start + GRANT_LIFETIME, &HashMap::new());
        assert!(runtime.access.is_empty());
        assert!(runtime.refresh.is_empty());
    }

    #[test]
    fn grant_pool_evicts_lru_public_grants_without_affecting_dedicated_grants() {
        let start = Instant::now();
        let mut runtime = Runtime::default();
        let mut tokens = HashMap::new();
        tokens.insert(
            "reader".to_owned(),
            (
                digest("reader-secret"),
                Arc::new(super::super::config::PublicConfig::default().policy()),
            ),
        );
        let src_a = Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 1)));
        let src_b = Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 2)));

        let ded_id = digest("dedicated-1");
        runtime.admit_grant_with_limits(
            ded_id,
            sample_grant(Bucket::Dedicated("reader".into()), src_a, start),
            start,
            &tokens,
            3,
            2,
            2,
        );
        let _ = runtime.issue(ded_id, start);
        runtime
            .calls
            .entry(Bucket::Dedicated("reader".into()))
            .or_default()
            .push_back(start);

        let pub_a1 = digest("pub-a1");
        let pub_a2 = digest("pub-a2");
        let pub_a3 = digest("pub-a3");
        for (id, offset) in [(pub_a1, 1), (pub_a2, 2)] {
            let now = start + Duration::from_secs(offset);
            runtime.admit_grant_with_limits(
                id,
                sample_grant(Bucket::Public(id), src_a, now),
                now,
                &tokens,
                3,
                2,
                2,
            );
            let _ = runtime.issue(id, now);
            runtime
                .calls
                .entry(Bucket::Public(id))
                .or_default()
                .push_back(now);
        }
        // Touch pub_a1 so pub_a2 becomes the LRU grant for src_a.
        let seq = runtime.next_touch();
        runtime
            .grants
            .get_mut(&pub_a1)
            .unwrap()
            .touch(start + Duration::from_secs(3), seq);

        // Third grant for src_a evicts pub_a2 (its LRU) and cleans up its tokens and quota bucket.
        let t4 = start + Duration::from_secs(4);
        runtime.admit_grant_with_limits(
            pub_a3,
            sample_grant(Bucket::Public(pub_a3), src_a, t4),
            t4,
            &tokens,
            3,
            2,
            2,
        );
        let _ = runtime.issue(pub_a3, t4);
        assert!(runtime.grants.contains_key(&pub_a1));
        assert!(!runtime.grants.contains_key(&pub_a2));
        assert!(runtime.grants.contains_key(&pub_a3));
        assert!(!runtime.calls.contains_key(&Bucket::Public(pub_a2)));
        assert!(runtime.access.values().all(|a| a.grant != pub_a2));
        assert!(runtime.refresh.values().all(|r| r.grant != pub_a2));

        // Exceeding global Public limit (3) evicts oldest Public grant, never the Dedicated grant.
        for (label, offset) in [("pub-b1", 5), ("pub-b2", 6)] {
            let id = digest(label);
            let now = start + Duration::from_secs(offset);
            runtime.admit_grant_with_limits(
                id,
                sample_grant(Bucket::Public(id), src_b, now),
                now,
                &tokens,
                3,
                2,
                2,
            );
            let _ = runtime.issue(id, now);
        }
        assert_eq!(runtime.public_grant_count(), 3);
        assert!(runtime.grants.contains_key(&ded_id));
        assert!(!runtime.grants.contains_key(&pub_a1));

        // Evicting a Dedicated grant preserves its shared quota bucket.
        for (label, offset) in [("dedicated-2", 7), ("dedicated-3", 8)] {
            let id = digest(label);
            let now = start + Duration::from_secs(offset);
            runtime.admit_grant_with_limits(
                id,
                sample_grant(Bucket::Dedicated("reader".into()), src_b, now),
                now,
                &tokens,
                3,
                2,
                2,
            );
            let _ = runtime.issue(id, now);
        }
        assert_eq!(runtime.dedicated_grant_count(), 2);
        assert!(!runtime.grants.contains_key(&ded_id));
        assert!(runtime
            .calls
            .contains_key(&Bucket::Dedicated("reader".into())));
    }

    #[test]
    fn all_rolling_windows_must_allow_the_call() {
        let mut policy = super::super::config::PublicConfig::default().policy();
        policy.quotas = vec![
            Quota {
                window_secs: 60,
                limit: 2,
            },
            Quota {
                window_secs: 300,
                limit: 3,
            },
        ];
        let start = Instant::now();
        let mut calls = VecDeque::new();
        assert_eq!(charge(&mut calls, &policy, start), Ok(()));
        assert_eq!(charge(&mut calls, &policy, start), Ok(()));
        assert_eq!(
            charge(&mut calls, &policy, start + Duration::from_millis(59_900)),
            Err(1)
        );
        assert_eq!(
            charge(&mut calls, &policy, start + Duration::from_secs(60)),
            Ok(())
        );
        assert_eq!(
            charge(&mut calls, &policy, start + Duration::from_secs(60)),
            Err(240)
        );
        assert_eq!(
            charge(&mut calls, &policy, start + Duration::from_secs(300)),
            Ok(())
        );
    }
}
