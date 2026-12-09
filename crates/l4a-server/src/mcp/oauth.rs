use super::{
    config::{
        matches_redirect, sanitize_dynamic_client_name, validate_redirect_uri, McpConfig, Policy,
    },
    page::{self, CallbackOutcome, CallbackView, ConsentView, ErrorView},
};
use axum::{
    extract::{
        rejection::{FormRejection, JsonRejection},
        ConnectInfo, Extension, Form, Query,
    },
    http::{header, HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::Utc;
use l4a_protocol::{CatalogMcpDynamicClientDto, CatalogMcpDynamicClientPage};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    hint::black_box,
    net::{IpAddr, Ipv6Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use url::Url;

pub(super) const RESOURCE_METADATA: &str = "/.well-known/oauth-protected-resource/mcp";
pub(super) const AUTH_METADATA: &str = "/.well-known/oauth-authorization-server";
pub(super) const AUTHORIZE: &str = "/mcp/oauth/authorize";
pub(super) const TOKEN: &str = "/mcp/oauth/token";
pub(super) const REGISTER: &str = "/mcp/oauth/register";
const SCOPE: &str = "catalog:read";
const COOKIE_PREFIX: &str = "__Host-l4a_mcp_browser_";
const SECRET_LEN: usize = 68;
const MAX_AUTHORIZATION_QUERY_BYTES: usize = 4096;
const MAX_PENDING_AUTHORIZATIONS: usize = 1024;
const MAX_AUTHORIZATIONS_PER_SOURCE: usize = 16;
const MAX_TOKEN_ATTEMPTS: u8 = 5;
const MAX_FAILED_TOKEN_ATTEMPTS_PER_SOURCE: usize = 20;
const FAILED_TOKEN_WINDOW: Duration = Duration::from_secs(300);
const MAX_TRACKED_FAILED_SOURCES: usize = 4096;
const MAX_PUBLIC_GRANTS: usize = 2048;
const MAX_PUBLIC_GRANTS_PER_SOURCE: usize = 32;
const MAX_DEDICATED_GRANTS: usize = 2048;
const MAX_DEDICATED_GRANTS_PER_TOKEN: usize = 64;
const MAX_DYNAMIC_CLIENTS: usize = 1024;
const MAX_DYNAMIC_CLIENTS_PER_SOURCE: usize = 16;
const MAX_DCR_REDIRECT_URIS: usize = 8;
const MAX_DCR_REGISTRATIONS_PER_SOURCE: usize = 10;
const DCR_WINDOW: Duration = Duration::from_secs(300);
const DYNAMIC_CLIENT_LIFETIME: Duration = Duration::from_secs(7 * 86400);
const MAX_TRACKED_DCR_SOURCES: usize = 4096;
const MAX_DIRECT_BEARER_LEN: usize = 512;
const REFRESH_INTERVAL: Duration = Duration::from_secs(60);
const MAX_REFRESH_ROTATIONS: u16 = 256;
const FORM_LIFETIME: Duration = Duration::from_secs(300);
const CODE_LIFETIME: Duration = Duration::from_secs(120);
const ACCESS_LIFETIME: Duration = Duration::from_secs(3600);
const GRANT_LIFETIME: Duration = Duration::from_secs(7 * 86400);

fn grant_lifetime(allow_refresh_token: bool) -> Duration {
    if allow_refresh_token {
        GRANT_LIFETIME
    } else {
        ACCESS_LIFETIME
    }
}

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
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&a, &b) in left.iter().zip(right) {
        diff |= black_box(a ^ b);
    }
    black_box(diff) == 0
}

#[derive(Clone, Hash, PartialEq, Eq)]
enum Bucket {
    Public(Hash),
    Dedicated(String),
}

#[derive(Clone)]
pub(super) struct BearerCredential {
    hash: Hash,
    may_be_oauth: bool,
}

impl BearerCredential {
    pub(super) fn from_headers(headers: &HeaderMap) -> Option<Self> {
        let mut values = headers.get_all(header::AUTHORIZATION).iter();
        let (scheme, token) = values.next()?.to_str().ok()?.split_once(' ')?;
        if values.next().is_some()
            || !scheme.eq_ignore_ascii_case("bearer")
            || token.is_empty()
            || token.len() > MAX_DIRECT_BEARER_LEN
            || token.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return None;
        }
        Some(Self {
            hash: digest(token),
            may_be_oauth: token.len() == SECRET_LEN,
        })
    }
}

#[derive(Clone)]
pub(super) struct Principal {
    bucket: Bucket,
    pub policy: Arc<Policy>,
}

pub(super) enum ChargeError {
    Unauthorized,
    QuotaExceeded(u64),
}

struct TokenEntry {
    hash: Hash,
    policy: Arc<Policy>,
    allow_direct_bearer: bool,
}

#[derive(Clone, Deserialize)]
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

#[derive(Clone)]
struct Pending {
    source: Option<IpAddr>,
    request: AuthorizationRequest,
    client_display_name: Option<String>,
    is_dynamic_client: bool,
    browser: Hash,
    expires: Instant,
    failed_attempts: u8,
}

#[derive(Clone)]
struct Code {
    source: Option<IpAddr>,
    request: AuthorizationRequest,
    dedicated: Option<String>,
    expires: Instant,
}

#[derive(Clone)]
struct DynamicClient {
    source: Option<IpAddr>,
    client_name: Option<String>,
    redirect_uris: Vec<String>,
    allow_refresh_token: bool,
    expires: Instant,
    last_used: Instant,
    touch_seq: u64,
}

impl DynamicClient {
    fn touch(&mut self, now: Instant, seq: u64) {
        self.last_used = now;
        self.touch_seq = seq;
        self.expires = now + DYNAMIC_CLIENT_LIFETIME;
    }
}

struct ResolvedClient {
    display_name: Option<String>,
    redirect_uris: Vec<String>,
    is_dynamic: bool,
}

#[derive(Clone)]
struct Grant {
    principal: Principal,
    source: Option<IpAddr>,
    client_id: String,
    redirect_uri: String,
    allow_refresh_token: bool,
    expires: Instant,
    last_used: Instant,
    touch_seq: u64,
    access_tokens: [Option<Hash>; 2],
    refresh_tokens: Vec<Hash>,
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

    fn dedicated_token_id(&self) -> Option<&str> {
        match &self.principal.bucket {
            Bucket::Dedicated(id) => Some(id.as_str()),
            Bucket::Public(_) => None,
        }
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

#[derive(Clone, Copy)]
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
    dynamic_clients: HashMap<String, DynamicClient>,
    calls: HashMap<Bucket, VecDeque<Instant>>,
    failed_token_attempts: HashMap<IpAddr, VecDeque<Instant>>,
    dcr_attempts: HashMap<IpAddr, VecDeque<Instant>>,
    next_cleanup: Option<Instant>,
    next_auth_expiry: Option<Instant>,
    next_grant_expiry: Option<Instant>,
    touch_seq: u64,
}

impl Runtime {
    fn next_touch(&mut self) -> u64 {
        self.touch_seq = self.touch_seq.wrapping_add(1);
        self.touch_seq
    }

    fn note_auth_expiry(&mut self, expires: Instant) {
        self.next_auth_expiry = Some(self.next_auth_expiry.map_or(expires, |t| t.min(expires)));
    }

    fn note_grant_expiry(&mut self, expires: Instant) {
        self.next_grant_expiry = Some(self.next_grant_expiry.map_or(expires, |t| t.min(expires)));
    }

    fn prune_expired_authorizations(&mut self, now: Instant) {
        if !self
            .next_auth_expiry
            .is_some_and(|earliest| earliest <= now)
        {
            return;
        }
        self.pending.retain(|_, record| record.expires > now);
        self.codes.retain(|_, record| record.expires > now);
        self.next_auth_expiry = self
            .pending
            .values()
            .map(|record| record.expires)
            .chain(self.codes.values().map(|record| record.expires))
            .min();
    }

    fn prune_expired_grants(&mut self, now: Instant) {
        if !self
            .next_grant_expiry
            .is_some_and(|earliest| earliest <= now)
        {
            return;
        }
        let expired: Vec<Hash> = self
            .grants
            .iter()
            .filter(|(_, record)| record.expires <= now)
            .map(|(id, _)| *id)
            .collect();
        for id in expired {
            self.revoke_grant(id);
        }
        self.next_grant_expiry = self.grants.values().map(|record| record.expires).min();
    }

    fn prune_expired_dynamic_clients(&mut self, now: Instant) {
        let expired: Vec<String> = self
            .dynamic_clients
            .iter()
            .filter(|(_, client)| client.expires <= now)
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            self.remove_dynamic_client(&id);
        }
    }

    fn remove_dynamic_client(&mut self, client_id: &str) {
        self.dynamic_clients.remove(client_id);
        self.pending
            .retain(|_, pending| pending.request.client_id != client_id);
        self.codes
            .retain(|_, code| code.request.client_id != client_id);
        let doomed: Vec<Hash> = self
            .grants
            .iter()
            .filter(|(_, grant)| grant.client_id == client_id)
            .map(|(id, _)| *id)
            .collect();
        for id in doomed {
            self.revoke_grant(id);
        }
    }

    fn clean(&mut self, now: Instant, tokens: &HashMap<String, TokenEntry>) {
        if self.next_cleanup.is_some_and(|next| next > now) {
            return;
        }
        self.clean_now(now, tokens);
    }

    fn clean_now(&mut self, now: Instant, tokens: &HashMap<String, TokenEntry>) {
        self.next_cleanup = Some(now + Duration::from_secs(30));
        self.pending.retain(|_, record| record.expires > now);
        self.codes.retain(|_, record| record.expires > now);
        self.next_auth_expiry = self
            .pending
            .values()
            .map(|record| record.expires)
            .chain(self.codes.values().map(|record| record.expires))
            .min();
        self.prune_expired_dynamic_clients(now);
        let expired_grants: Vec<Hash> = self
            .grants
            .iter()
            .filter(|(_, record)| record.expires <= now)
            .map(|(id, _)| *id)
            .collect();
        for id in expired_grants {
            self.revoke_grant(id);
        }
        self.next_grant_expiry = self.grants.values().map(|record| record.expires).min();
        self.access
            .retain(|_, record| record.expires > now && self.grants.contains_key(&record.grant));
        self.calls.retain(|bucket, calls| match bucket {
            Bucket::Public(id) => self.grants.contains_key(id),
            Bucket::Dedicated(id) => tokens.get(id).is_some_and(|entry| {
                prune(calls, &entry.policy.quotas, now);
                !calls.is_empty()
            }),
        });
        self.failed_token_attempts.retain(|_, attempts| {
            prune_window(attempts, FAILED_TOKEN_WINDOW, now);
            !attempts.is_empty()
        });
        self.dcr_attempts.retain(|_, attempts| {
            prune_window(attempts, DCR_WINDOW, now);
            !attempts.is_empty()
        });
    }

    fn revoke_grant(&mut self, id: Hash) {
        if let Some(grant) = self.grants.remove(&id) {
            for token in grant.access_tokens.into_iter().flatten() {
                self.access.remove(&token);
            }
            for token in grant.refresh_tokens {
                self.refresh.remove(&token);
            }
            if matches!(grant.principal.bucket, Bucket::Public(_)) {
                self.calls.remove(&grant.principal.bucket);
            }
        }
    }

    fn token_attempt_retry_after(&mut self, source: Option<IpAddr>, now: Instant) -> Option<u64> {
        window_retry_after(
            &mut self.failed_token_attempts,
            source,
            FAILED_TOKEN_WINDOW,
            MAX_FAILED_TOKEN_ATTEMPTS_PER_SOURCE,
            now,
        )
    }

    fn record_failed_token_attempt(&mut self, source: Option<IpAddr>, now: Instant) {
        record_source_attempt(
            &mut self.failed_token_attempts,
            source,
            FAILED_TOKEN_WINDOW,
            MAX_TRACKED_FAILED_SOURCES,
            now,
        );
    }

    fn dcr_attempt_retry_after(&mut self, source: Option<IpAddr>, now: Instant) -> Option<u64> {
        window_retry_after(
            &mut self.dcr_attempts,
            source,
            DCR_WINDOW,
            MAX_DCR_REGISTRATIONS_PER_SOURCE,
            now,
        )
    }

    fn record_dcr_attempt(&mut self, source: Option<IpAddr>, now: Instant) {
        record_source_attempt(
            &mut self.dcr_attempts,
            source,
            DCR_WINDOW,
            MAX_TRACKED_DCR_SOURCES,
            now,
        );
    }

    fn dynamic_source_client_count(&self, source: Option<IpAddr>) -> usize {
        self.dynamic_clients
            .values()
            .filter(|c| c.source == source)
            .count()
    }

    fn evict_lru_dynamic_client(
        &mut self,
        only_source: Option<Option<IpAddr>>,
        now: Instant,
    ) -> bool {
        let mut protected: HashSet<&str> = self
            .pending
            .values()
            .filter(|form| form.expires > now)
            .map(|form| form.request.client_id.as_str())
            .chain(
                self.codes
                    .values()
                    .filter(|code| code.expires > now)
                    .map(|code| code.request.client_id.as_str()),
            )
            .collect();
        let mut public_clients = HashSet::new();
        for grant in self.grants.values().filter(|grant| grant.expires > now) {
            if grant.is_public() {
                public_clients.insert(grant.client_id.as_str());
            } else {
                protected.insert(grant.client_id.as_str());
            }
        }

        // Prefer idle clients, then clients with only Public grants. Protect active OAuth
        // flows and Dedicated grants from unauthenticated registrations.
        let victim = self
            .dynamic_clients
            .iter()
            .filter(|(id, client)| {
                only_source.is_none_or(|source| client.source == source)
                    && !protected.contains(id.as_str())
            })
            .min_by_key(|(id, client)| {
                (
                    public_clients.contains(id.as_str()),
                    client.last_used,
                    client.touch_seq,
                )
            })
            .map(|(id, _)| id.clone());
        if let Some(id) = victim {
            self.remove_dynamic_client(&id);
            true
        } else {
            false
        }
    }

    fn admit_dynamic_client(
        &mut self,
        client_id: String,
        mut client: DynamicClient,
        now: Instant,
    ) -> bool {
        self.admit_dynamic_client_with_limits(
            client_id,
            &mut client,
            now,
            MAX_DYNAMIC_CLIENTS,
            MAX_DYNAMIC_CLIENTS_PER_SOURCE,
        )
    }

    fn admit_dynamic_client_with_limits(
        &mut self,
        client_id: String,
        client: &mut DynamicClient,
        now: Instant,
        max_total: usize,
        max_per_source: usize,
    ) -> bool {
        let source = client.source;
        if self.dynamic_source_client_count(source) >= max_per_source
            || self.dynamic_clients.len() >= max_total
        {
            self.prune_expired_dynamic_clients(now);
            self.prune_expired_grants(now);
        }
        while self.dynamic_source_client_count(source) >= max_per_source {
            if !self.evict_lru_dynamic_client(Some(source), now) {
                return false;
            }
        }
        while self.dynamic_clients.len() >= max_total {
            if !self.evict_lru_dynamic_client(None, now) {
                return false;
            }
        }
        let seq = self.next_touch();
        client.last_used = now;
        client.touch_seq = seq;
        self.dynamic_clients.insert(client_id, client.clone());
        true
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

    fn dedicated_token_grant_count(&self, token_id: &str) -> usize {
        self.grants
            .values()
            .filter(|g| g.dedicated_token_id() == Some(token_id))
            .count()
    }

    fn evict_lru_public_grant(&mut self, only_source: Option<Option<IpAddr>>) -> bool {
        let victim = self
            .grants
            .iter()
            .filter(|(_, grant)| {
                grant.is_public() && only_source.is_none_or(|source| grant.source == source)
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

    fn evict_lru_dedicated_grant(&mut self, only_token: Option<&str>) -> bool {
        let victim = self
            .grants
            .iter()
            .filter(|(_, grant)| {
                !grant.is_public()
                    && only_token
                        .is_none_or(|token_id| grant.dedicated_token_id() == Some(token_id))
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

    fn admit_grant(&mut self, id: Hash, grant: Grant, now: Instant) {
        self.admit_grant_with_limits(
            id,
            grant,
            now,
            MAX_PUBLIC_GRANTS,
            MAX_PUBLIC_GRANTS_PER_SOURCE,
            MAX_DEDICATED_GRANTS,
            MAX_DEDICATED_GRANTS_PER_TOKEN,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn admit_grant_with_limits(
        &mut self,
        id: Hash,
        mut grant: Grant,
        now: Instant,
        max_public: usize,
        max_public_per_source: usize,
        max_dedicated: usize,
        max_dedicated_per_token: usize,
    ) {
        if grant.is_public() {
            let source = grant.source;
            if self.public_source_grant_count(source) >= max_public_per_source
                || self.public_grant_count() >= max_public
            {
                self.prune_expired_grants(now);
            }
            while self.public_source_grant_count(source) >= max_public_per_source {
                if !self.evict_lru_public_grant(Some(source)) {
                    break;
                }
            }
            while self.public_grant_count() >= max_public {
                if !self.evict_lru_public_grant(None) {
                    break;
                }
            }
        } else {
            let token_id = grant.dedicated_token_id().map(str::to_owned);
            if token_id
                .as_deref()
                .is_some_and(|id| self.dedicated_token_grant_count(id) >= max_dedicated_per_token)
                || self.dedicated_grant_count() >= max_dedicated
            {
                self.prune_expired_grants(now);
            }
            if let Some(token_id) = token_id.as_deref() {
                while self.dedicated_token_grant_count(token_id) >= max_dedicated_per_token {
                    if !self.evict_lru_dedicated_grant(Some(token_id)) {
                        break;
                    }
                }
            }
            while self.dedicated_grant_count() >= max_dedicated {
                if !self.evict_lru_dedicated_grant(None) {
                    break;
                }
            }
        }
        let seq = self.next_touch();
        grant.touch(now, seq);
        self.note_grant_expiry(grant.expires);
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
        let seq = self.next_touch();
        let grant = self
            .grants
            .get_mut(&id)
            .expect("grant exists when issuing tokens");
        grant.touch(now, seq);
        if let Some(client) = self.dynamic_clients.get_mut(&grant.client_id) {
            client.touch(now, seq);
        }
        let allow_refresh = grant.allow_refresh_token;
        let expires = grant.expires.min(now + ACCESS_LIFETIME);
        let access_hash = digest(&access);
        let [current, previous] = grant.access_tokens;
        if let Some(previous) = previous {
            self.access.remove(&previous);
        }
        grant.access_tokens = [Some(access_hash), current];
        let refresh = if allow_refresh {
            let refresh = secret();
            let refresh_hash = digest(&refresh);
            grant.refresh_tokens.push(refresh_hash);
            self.refresh.insert(
                refresh_hash,
                Refresh {
                    grant: id,
                    used: false,
                },
            );
            Some(refresh)
        } else {
            None
        };
        self.access
            .insert(access_hash, Access { grant: id, expires });
        let mut body = json!({
            "access_token": access,
            "token_type": "Bearer",
            "expires_in": (expires - now).as_secs(),
            "scope": SCOPE
        });
        if let Some(refresh) = refresh {
            body["refresh_token"] = json!(refresh);
        }
        Json(body)
    }
}

fn window_retry_after(
    map: &mut HashMap<IpAddr, VecDeque<Instant>>,
    source: Option<IpAddr>,
    window: Duration,
    limit: usize,
    now: Instant,
) -> Option<u64> {
    let ip = source?;
    let attempts = map.get_mut(&ip)?;
    prune_window(attempts, window, now);
    if attempts.is_empty() {
        map.remove(&ip);
        return None;
    }
    let oldest_in_limit = attempts.iter().rev().nth(limit - 1)?;
    let wait = window.saturating_sub(now.duration_since(*oldest_in_limit));
    (!wait.is_zero()).then_some(wait.as_secs() + u64::from(wait.subsec_nanos() != 0))
}

fn record_source_attempt(
    map: &mut HashMap<IpAddr, VecDeque<Instant>>,
    source: Option<IpAddr>,
    window: Duration,
    max_sources: usize,
    now: Instant,
) {
    let Some(ip) = source else {
        return;
    };
    if !map.contains_key(&ip) && map.len() >= max_sources {
        map.retain(|_, attempts| {
            prune_window(attempts, window, now);
            !attempts.is_empty()
        });
        if map.len() >= max_sources {
            if let Some(victim) = map
                .iter()
                .min_by_key(|(_, attempts)| attempts.back().copied())
                .map(|(addr, _)| *addr)
            {
                map.remove(&victim);
            }
        }
    }
    let attempts = map.entry(ip).or_default();
    prune_window(attempts, window, now);
    attempts.push_back(now);
}

#[derive(Default)]
pub(super) struct OAuthRuntimeSnapshot {
    pub active_public_grants: usize,
    pub active_dedicated_grants: usize,
    pub pending_authorizations: usize,
    pub per_token_grants: HashMap<String, usize>,
    pub dynamic_client_count: usize,
}

pub(super) struct OAuth {
    pub origin: String,
    pub server_name: String,
    pub resource: String,
    config: McpConfig,
    public_policy: Arc<Policy>,
    tokens: HashMap<String, TokenEntry>,
    runtime: Mutex<Runtime>,
}

impl OAuth {
    pub fn new(config: McpConfig) -> anyhow::Result<Self> {
        config.validate()?;
        let origin = config.origin()?;
        let server_name = config.effective_server_name();
        let tokens = config
            .tokens
            .iter()
            .map(|(id, token)| {
                let mut hash = [0; 32];
                hex::decode_to_slice(&token.token_sha256, &mut hash)?;
                Ok((
                    id.clone(),
                    TokenEntry {
                        hash,
                        policy: Arc::new(token.policy()),
                        allow_direct_bearer: token.allow_direct_bearer,
                    },
                ))
            })
            .collect::<Result<_, hex::FromHexError>>()?;
        Ok(Self {
            resource: format!("{origin}/mcp"),
            origin,
            server_name,
            public_policy: Arc::new(config.public.policy()),
            config,
            tokens,
            runtime: Mutex::new(Runtime::default()),
        })
    }

    pub fn new_migrating_from(&self, config: McpConfig) -> anyhow::Result<Self> {
        let next = Self::new(config)?;
        if self.origin != next.origin {
            return Ok(next);
        }
        let now = Instant::now();
        let mut old_rt = self.runtime.lock().unwrap();
        old_rt.clean_now(now, &self.tokens);

        let mut new_rt = next.runtime.lock().unwrap();
        new_rt.touch_seq = old_rt.touch_seq;
        new_rt.failed_token_attempts = old_rt.failed_token_attempts.clone();
        new_rt.dcr_attempts = old_rt.dcr_attempts.clone();

        if next.config.allow_dynamic_client_registration {
            for (client_id, client) in &old_rt.dynamic_clients {
                if client.expires > now && !next.config.clients.contains_key(client_id) {
                    new_rt
                        .dynamic_clients
                        .insert(client_id.clone(), client.clone());
                }
            }
        }

        let resolve_valid_client = |client_id: &str,
                                    redirect_uri: &str,
                                    dyn_clients: &HashMap<String, DynamicClient>|
         -> Option<(Option<String>, bool)> {
            if let Some(client) = next.config.clients.get(client_id) {
                return client
                    .redirect_uris
                    .iter()
                    .any(|registered| matches_redirect(registered, redirect_uri))
                    .then(|| (client.name.clone(), false));
            }
            let dyn_client = dyn_clients.get(client_id)?;
            dyn_client
                .redirect_uris
                .iter()
                .any(|registered| matches_redirect(registered, redirect_uri))
                .then(|| (dyn_client.client_name.clone(), true))
        };

        let pending_auth_policy_valid = (self.config.public.enabled && next.config.public.enabled)
            || (!self.tokens.is_empty() && !next.tokens.is_empty());
        if pending_auth_policy_valid {
            for (form_hash, old_pending) in &old_rt.pending {
                if old_pending.expires <= now
                    || old_pending.request.resource != next.resource
                    || !scope_valid(old_pending.request.scope.as_deref())
                {
                    continue;
                }
                let Some((display_name, is_dynamic)) = resolve_valid_client(
                    &old_pending.request.client_id,
                    &old_pending.request.redirect_uri,
                    &new_rt.dynamic_clients,
                ) else {
                    continue;
                };
                let mut migrated = old_pending.clone();
                migrated.client_display_name = display_name;
                migrated.is_dynamic_client = is_dynamic;
                new_rt.note_auth_expiry(migrated.expires);
                new_rt.pending.insert(*form_hash, migrated);
            }
        }

        for (code_hash, old_code) in &old_rt.codes {
            if old_code.expires <= now
                || old_code.request.resource != next.resource
                || !scope_valid(old_code.request.scope.as_deref())
            {
                continue;
            }
            if resolve_valid_client(
                &old_code.request.client_id,
                &old_code.request.redirect_uri,
                &new_rt.dynamic_clients,
            )
            .is_none()
            {
                continue;
            }
            let policy_still_valid = match &old_code.dedicated {
                None => next.config.public.enabled,
                Some(token_id) => match (self.tokens.get(token_id), next.tokens.get(token_id)) {
                    (Some(old_entry), Some(new_entry)) => equal(&old_entry.hash, &new_entry.hash),
                    _ => false,
                },
            };
            if !policy_still_valid {
                continue;
            }
            let migrated = old_code.clone();
            new_rt.note_auth_expiry(migrated.expires);
            new_rt.codes.insert(*code_hash, migrated);
        }

        for (grant_id, old_grant) in &old_rt.grants {
            if old_grant.expires <= now
                || resolve_valid_client(
                    &old_grant.client_id,
                    &old_grant.redirect_uri,
                    &new_rt.dynamic_clients,
                )
                .is_none()
            {
                continue;
            }
            let updated_principal = match &old_grant.principal.bucket {
                Bucket::Public(id) => {
                    if !next.config.public.enabled {
                        continue;
                    }
                    Principal {
                        bucket: Bucket::Public(*id),
                        policy: Arc::clone(&next.public_policy),
                    }
                }
                Bucket::Dedicated(token_id) => {
                    let Some(old_entry) = self.tokens.get(token_id) else {
                        continue;
                    };
                    let Some(new_entry) = next.tokens.get(token_id) else {
                        continue;
                    };
                    if !equal(&old_entry.hash, &new_entry.hash) {
                        continue;
                    }
                    Principal {
                        bucket: Bucket::Dedicated(token_id.clone()),
                        policy: Arc::clone(&new_entry.policy),
                    }
                }
            };
            let mut migrated = old_grant.clone();
            migrated.principal = updated_principal;
            new_rt.note_grant_expiry(migrated.expires);
            for access_hash in migrated.access_tokens.into_iter().flatten() {
                if let Some(access) = old_rt.access.get(&access_hash) {
                    if access.expires > now {
                        new_rt.access.insert(access_hash, *access);
                    }
                }
            }
            for refresh_hash in &migrated.refresh_tokens {
                if let Some(refresh) = old_rt.refresh.get(refresh_hash) {
                    new_rt.refresh.insert(*refresh_hash, *refresh);
                }
            }
            if matches!(migrated.principal.bucket, Bucket::Public(_)) {
                if let Some(calls) = old_rt.calls.get(&migrated.principal.bucket) {
                    let mut copied = calls.clone();
                    prune(&mut copied, &migrated.principal.policy.quotas, now);
                    if !copied.is_empty() {
                        new_rt
                            .calls
                            .insert(migrated.principal.bucket.clone(), copied);
                    }
                }
            }
            new_rt.grants.insert(*grant_id, migrated);
        }

        for (token_id, new_entry) in &next.tokens {
            let Some(old_entry) = self.tokens.get(token_id) else {
                continue;
            };
            if !equal(&old_entry.hash, &new_entry.hash) {
                continue;
            }
            let bucket = Bucket::Dedicated(token_id.clone());
            if let Some(calls) = old_rt.calls.get(&bucket) {
                let mut copied = calls.clone();
                prune(&mut copied, &new_entry.policy.quotas, now);
                if !copied.is_empty() {
                    new_rt.calls.insert(bucket, copied);
                }
            }
        }

        drop(new_rt);
        drop(old_rt);
        Ok(next)
    }

    pub fn snapshot(&self) -> OAuthRuntimeSnapshot {
        let now = Instant::now();
        let mut runtime = self.runtime.lock().unwrap();
        runtime.clean_now(now, &self.tokens);
        let mut per_token_grants: HashMap<String, usize> = HashMap::new();
        let mut active_public_grants = 0;
        let mut active_dedicated_grants = 0;
        for grant in runtime.grants.values() {
            if grant.expires <= now {
                continue;
            }
            match &grant.principal.bucket {
                Bucket::Public(_) => active_public_grants += 1,
                Bucket::Dedicated(token_id) => {
                    active_dedicated_grants += 1;
                    *per_token_grants.entry(token_id.clone()).or_default() += 1;
                }
            }
        }
        OAuthRuntimeSnapshot {
            active_public_grants,
            active_dedicated_grants,
            pending_authorizations: runtime.pending.len() + runtime.codes.len(),
            per_token_grants,
            dynamic_client_count: runtime.dynamic_clients.len(),
        }
    }

    pub fn dynamic_clients(&self, page: usize, page_size: usize) -> CatalogMcpDynamicClientPage {
        let mut runtime = self.runtime.lock().unwrap();
        runtime.clean_now(Instant::now(), &self.tokens);

        let total = runtime.dynamic_clients.len();
        let page = page.clamp(1, total.div_ceil(page_size).max(1));
        let mut registered: Vec<_> = runtime.dynamic_clients.iter().collect();
        registered.sort_unstable_by_key(|(id, _)| *id);

        let mut per_client_grants = HashMap::new();
        for grant in runtime.grants.values() {
            *per_client_grants.entry(&grant.client_id).or_insert(0) += 1;
        }
        let clients = registered
            .into_iter()
            .skip((page - 1) * page_size)
            .take(page_size)
            .map(|(client_id, client)| CatalogMcpDynamicClientDto {
                client_id: client_id.clone(),
                client_name: client.client_name.clone(),
                redirect_uris: client.redirect_uris.clone(),
                active_grants: per_client_grants.get(client_id).copied().unwrap_or(0),
            })
            .collect();

        CatalogMcpDynamicClientPage {
            clients,
            total,
            page,
            page_size,
        }
    }

    pub fn revoke_all(&self, revoke_dynamic_clients: bool) {
        let mut runtime = self.runtime.lock().unwrap();
        runtime.pending.clear();
        runtime.codes.clear();
        runtime.grants.clear();
        runtime.access.clear();
        runtime.refresh.clear();
        runtime.next_auth_expiry = None;
        runtime.next_grant_expiry = None;
        runtime
            .calls
            .retain(|bucket, _| matches!(bucket, Bucket::Dedicated(_)));
        if revoke_dynamic_clients {
            runtime.dynamic_clients.clear();
        }
    }

    #[cfg(test)]
    pub(super) fn runtime_lock_for_test(&self) -> impl Drop + '_ {
        self.runtime.lock().unwrap()
    }

    pub fn authenticate(&self, credential: &BearerCredential) -> Option<Principal> {
        if credential.may_be_oauth {
            let mut runtime = self.runtime.lock().unwrap();
            if let Some(principal) =
                self.authenticate_access(&mut runtime, &credential.hash, Instant::now())
            {
                return Some(principal);
            }
        }
        self.authenticate_direct_bearer(&credential.hash)
    }

    fn authenticate_access(
        &self,
        runtime: &mut Runtime,
        hash: &Hash,
        now: Instant,
    ) -> Option<Principal> {
        runtime.clean(now, &self.tokens);
        let access = runtime
            .access
            .get(hash)
            .filter(|access| access.expires > now)?;
        let grant_id = access.grant;
        let seq = runtime.next_touch();
        let grant = runtime
            .grants
            .get_mut(&grant_id)
            .filter(|grant| grant.expires > now)?;
        grant.touch(now, seq);
        if let Some(client) = runtime.dynamic_clients.get_mut(&grant.client_id) {
            client.touch(now, seq);
        }
        Some(grant.principal.clone())
    }

    fn authenticate_direct_bearer(&self, candidate: &Hash) -> Option<Principal> {
        let mut matched = None;
        for (id, entry) in &self.tokens {
            if entry.allow_direct_bearer && equal(candidate, &entry.hash) {
                matched = Some(Principal {
                    bucket: Bucket::Dedicated(id.clone()),
                    policy: Arc::clone(&entry.policy),
                });
            }
        }
        matched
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

    pub fn charge(
        &self,
        credential: &BearerCredential,
        expected: &Principal,
    ) -> Result<(), ChargeError> {
        let mut runtime = self.runtime.lock().unwrap();
        let now = Instant::now();
        let mut principal = None;
        if credential.may_be_oauth {
            principal = self.authenticate_access(&mut runtime, &credential.hash, now);
        }
        let principal = principal
            .or_else(|| self.authenticate_direct_bearer(&credential.hash))
            .filter(|principal| principal.bucket == expected.bucket)
            .ok_or(ChargeError::Unauthorized)?;
        charge(
            runtime.calls.entry(principal.bucket).or_default(),
            &principal.policy,
            now,
        )
        .map_err(ChargeError::QuotaExceeded)
    }

    fn dedicated(&self, submitted: &str) -> Option<String> {
        let candidate = digest(submitted);
        let mut found = None;
        for (id, entry) in &self.tokens {
            if equal(&candidate, &entry.hash) {
                found = Some(id.clone());
            }
        }
        found
    }

    fn resolve_client(
        &self,
        runtime: &Runtime,
        client_id: &str,
        now: Instant,
    ) -> Option<ResolvedClient> {
        if let Some(client) = self.config.clients.get(client_id) {
            return Some(ResolvedClient {
                display_name: client.name.clone(),
                redirect_uris: client.redirect_uris.clone(),
                is_dynamic: false,
            });
        }
        if !self.config.allow_dynamic_client_registration {
            return None;
        }
        let client = runtime
            .dynamic_clients
            .get(client_id)
            .filter(|c| c.expires > now)?;
        Some(ResolvedClient {
            display_name: client.client_name.clone(),
            redirect_uris: client.redirect_uris.clone(),
            is_dynamic: true,
        })
    }

    fn client_refresh_policy(
        &self,
        runtime: &Runtime,
        client_id: &str,
        now: Instant,
    ) -> Option<bool> {
        if self.config.clients.contains_key(client_id) {
            return Some(true);
        }
        if !self.config.allow_dynamic_client_registration {
            return None;
        }
        let client = runtime
            .dynamic_clients
            .get(client_id)
            .filter(|c| c.expires > now)?;
        Some(client.allow_refresh_token)
    }
}

fn prune_window(entries: &mut VecDeque<Instant>, window: Duration, now: Instant) {
    while entries
        .front()
        .is_some_and(|time| now.duration_since(*time) >= window)
    {
        entries.pop_front();
    }
}

fn prune(calls: &mut VecDeque<Instant>, quotas: &[super::config::Quota], now: Instant) {
    let longest = quotas
        .iter()
        .map(|q| q.window_secs)
        .max()
        .unwrap_or_default();
    prune_window(calls, Duration::from_secs(longest.into()), now);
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

pub(super) fn resource_metadata(oauth: &OAuth) -> Json<Value> {
    Json(json!({
        "resource": oauth.resource, "authorization_servers": [oauth.origin],
        "bearer_methods_supported": ["header"], "scopes_supported": [SCOPE]
    }))
}

pub(super) fn auth_metadata(oauth: &OAuth) -> Json<Value> {
    let mut meta = json!({
        "issuer": oauth.origin,
        "authorization_endpoint": format!("{}{AUTHORIZE}", oauth.origin),
        "token_endpoint": format!("{}{TOKEN}", oauth.origin),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_methods_supported": ["none"],
        "code_challenge_methods_supported": ["S256"],
        "scopes_supported": [SCOPE],
        "authorization_response_iss_parameter_supported": true
    });
    if oauth.config.allow_dynamic_client_registration {
        meta["registration_endpoint"] = json!(format!("{}{REGISTER}", oauth.origin));
    }
    Json(meta)
}

fn oauth_error(status: StatusCode, error: &str) -> Response {
    (status, Json(json!({ "error": error }))).into_response()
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
    oauth: &OAuth,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    payload: Result<Json<ClientRegistrationRequest>, JsonRejection>,
) -> Response {
    if !oauth.config.allow_dynamic_client_registration {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Ok(Json(req)) = payload else {
        return oauth_error_desc(
            StatusCode::BAD_REQUEST,
            "invalid_client_metadata",
            "Malformed dynamic client registration payload.",
        );
    };
    if let Some(method) = req.token_endpoint_auth_method.as_deref() {
        if method != "none" {
            return oauth_error_desc(
                StatusCode::BAD_REQUEST,
                "invalid_client_metadata",
                "Only public PKCE clients (token_endpoint_auth_method=none) are supported.",
            );
        }
    }
    let grant_types = req
        .grant_types
        .unwrap_or_else(|| vec!["authorization_code".into()]);
    if grant_types.is_empty()
        || !grant_types.iter().any(|g| g == "authorization_code")
        || !grant_types
            .iter()
            .all(|g| matches!(g.as_str(), "authorization_code" | "refresh_token"))
    {
        return oauth_error_desc(
            StatusCode::BAD_REQUEST,
            "invalid_client_metadata",
            "Only authorization_code and refresh_token grant types are supported.",
        );
    }
    let response_types = req.response_types.unwrap_or_else(|| vec!["code".into()]);
    if response_types != ["code"] {
        return oauth_error_desc(
            StatusCode::BAD_REQUEST,
            "invalid_client_metadata",
            "Only response_type=code is supported.",
        );
    }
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
            "Between 1 and 8 unique redirect URIs are required.",
        );
    }
    let client_name = sanitize_dynamic_client_name(req.client_name.as_deref());
    let source = client_source(
        peer.map(|Extension(ConnectInfo(peer))| peer),
        &headers,
        &oauth.config.trusted_proxy_ips,
    );
    let now = Instant::now();
    let mut runtime = oauth.runtime.lock().unwrap();
    runtime.clean(now, &oauth.tokens);
    if let Some(retry_after) = runtime.dcr_attempt_retry_after(source, now) {
        return (
            [(header::RETRY_AFTER, retry_after.to_string())],
            oauth_error(StatusCode::TOO_MANY_REQUESTS, "temporarily_unavailable"),
        )
            .into_response();
    }
    let allow_refresh_token = grant_types.iter().any(|g| g == "refresh_token");
    runtime.record_dcr_attempt(source, now);
    let mut client_id = format!("dcr_{}", secret());
    while oauth.config.clients.contains_key(&client_id)
        || runtime.dynamic_clients.contains_key(&client_id)
    {
        client_id = format!("dcr_{}", secret());
    }
    let admitted = runtime.admit_dynamic_client(
        client_id.clone(),
        DynamicClient {
            source,
            client_name: client_name.clone(),
            redirect_uris: redirect_uris.clone(),
            allow_refresh_token,
            expires: now + DYNAMIC_CLIENT_LIFETIME,
            last_used: now,
            touch_seq: 0,
        },
        now,
    );
    drop(runtime);
    if !admitted {
        return (
            [(header::RETRY_AFTER, "30")],
            oauth_error(StatusCode::SERVICE_UNAVAILABLE, "temporarily_unavailable"),
        )
            .into_response();
    }

    let mut body = json!({
        "client_id": client_id,
        "client_id_issued_at": Utc::now().timestamp(),
        "redirect_uris": redirect_uris,
        "grant_types": grant_types,
        "response_types": response_types,
        "token_endpoint_auth_method": "none",
    });
    if let Some(name) = client_name {
        body["client_name"] = json!(name);
    }
    (StatusCode::CREATED, Json(body)).into_response()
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

fn consent_cookie_name(key: &Hash) -> String {
    format!("{COOKIE_PREFIX}{}", URL_SAFE_NO_PAD.encode(key))
}

fn consent_cookie(name: &str, value: &str, max_age: u64) -> String {
    format!("{name}={value}; Secure; HttpOnly; SameSite=Lax; Path=/; Max-Age={max_age}")
}

fn clear_consent_cookie(mut response: Response, name: &str) -> Response {
    response.headers_mut().insert(
        header::SET_COOKIE,
        header::HeaderValue::from_str(&consent_cookie(name, "", 0))
            .expect("valid consent cookie header"),
    );
    response
}

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(key, value)| {
            (key == name
                && value.len() == SECRET_LEN
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_'))
            .then_some(value)
        })
}

fn normalize_source_bucket(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) if v6.is_loopback() => IpAddr::V6(v6),
        IpAddr::V6(v6) => {
            // Collapse global IPv6 sources to their /64 prefix to prevent trivial per-IP limit bypass.
            let masked = u128::from(v6) & !u128::from(u64::MAX);
            IpAddr::V6(Ipv6Addr::from(masked))
        }
    }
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
                    return Some(normalize_source_bucket(peer));
                };
                let ip = ip.to_canonical();
                if !trusted(ip) {
                    return Some(normalize_source_bucket(ip));
                }
            }
        }
    }
    Some(normalize_source_bucket(peer))
}

pub(super) fn authorize(
    oauth: &OAuth,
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
                server_name: &oauth.server_name,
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
                server_name: &oauth.server_name,
                code: "invalid_request",
                title: "无效的授权请求",
                message: "授权链接缺少必需的 OAuth 参数或格式有误，请从 MCP 客户端重新发起连接。",
                retry_after_secs: None,
            },
        );
    };

    let source = client_source(
        peer.map(|Extension(ConnectInfo(peer))| peer),
        &headers,
        &oauth.config.trusted_proxy_ips,
    );
    let mut runtime = oauth.runtime.lock().unwrap();
    let now = Instant::now();
    runtime.clean(now, &oauth.tokens);

    let Some(resolved) = oauth.resolve_client(&runtime, &request.client_id, now) else {
        drop(runtime);
        return page::error_response(
            StatusCode::BAD_REQUEST,
            &ErrorView {
                origin: &oauth.origin,
                server_name: &oauth.server_name,
                code: "invalid_request",
                title: "未登记的客户端或回调地址",
                message:
                    "请求的 client_id 或 redirect_uri 未在服务端注册，请启用动态客户端注册（DCR）或在控制台登记该客户端。",
                retry_after_secs: None,
            },
        );
    };
    if !resolved
        .redirect_uris
        .iter()
        .any(|registered| matches_redirect(registered, &request.redirect_uri))
    {
        drop(runtime);
        return page::error_response(
            StatusCode::BAD_REQUEST,
            &ErrorView {
                origin: &oauth.origin,
                server_name: &oauth.server_name,
                code: "invalid_request",
                title: "未登记的客户端或回调地址",
                message:
                    "请求的 redirect_uri 与服务端登记的回调地址不匹配，请在控制台核对客户端回调白名单。",
                retry_after_secs: None,
            },
        );
    }

    let validation_error = if request.response_type != "code" {
        Some("unsupported_response_type")
    } else if !scope_valid(request.scope.as_deref()) {
        Some("invalid_scope")
    } else if request.resource != oauth.resource
        || request.code_challenge_method != "S256"
        || URL_SAFE_NO_PAD
            .decode(&request.code_challenge)
            .map_or(true, |value| value.len() != 32)
    {
        Some("invalid_request")
    } else {
        None
    };
    if let Some(code) = validation_error {
        drop(runtime);
        if resolved.is_dynamic {
            return page::error_response(
                StatusCode::BAD_REQUEST,
                &ErrorView {
                    origin: &oauth.origin,
                    server_name: &oauth.server_name,
                    code,
                    title: "无效的授权请求",
                    message: "请检查 MCP 客户端的 OAuth 配置后重新发起连接。",
                    retry_after_secs: None,
                },
            );
        }
        return redirect(&request, &oauth.origin, ("error", code));
    }

    if runtime.source_slots_full(source, now) {
        drop(runtime);
        return page::error_response(
            StatusCode::TOO_MANY_REQUESTS,
            &ErrorView {
                origin: &oauth.origin,
                server_name: &oauth.server_name,
                code: "temporarily_unavailable",
                title: "授权请求过于频繁",
                message: "当前来源已有过多待确认的授权会话，请稍候片刻后再试。",
                retry_after_secs: Some(30),
            },
        );
    }
    if runtime.authorization_slots_full() {
        runtime.prune_expired_authorizations(now);
    }
    if runtime.authorization_slots_full() {
        drop(runtime);
        return page::error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &ErrorView {
                origin: &oauth.origin,
                server_name: &oauth.server_name,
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
    let form_id = secret();
    let key = digest(&form_id);
    let browser = secret();
    let expires = now + FORM_LIFETIME;
    let display_name = resolved.display_name;
    let is_dynamic_client = resolved.is_dynamic;
    if is_dynamic_client {
        let seq = runtime.next_touch();
        runtime
            .dynamic_clients
            .get_mut(&client_id)
            .expect("resolved dynamic client")
            .touch(now, seq);
    }
    runtime.note_auth_expiry(expires);
    runtime.pending.insert(
        key,
        Pending {
            source,
            request,
            client_display_name: display_name.clone(),
            is_dynamic_client,
            browser: digest(&browser),
            expires,
            failed_attempts: 0,
        },
    );
    drop(runtime);
    let set_cookie = consent_cookie(
        &consent_cookie_name(&key),
        &browser,
        FORM_LIFETIME.as_secs(),
    );
    page::consent_response(
        StatusCode::OK,
        Some(set_cookie),
        &ConsentView {
            origin: &oauth.origin,
            server_name: &oauth.server_name,
            client_id: &client_id,
            client_display_name: display_name.as_deref(),
            is_dynamic_client,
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

pub(super) fn approve(
    oauth: &OAuth,
    headers: HeaderMap,
    form: Result<Form<Consent>, FormRejection>,
) -> Response {
    let Ok(Form(form)) = form else {
        return page::error_response(
            StatusCode::BAD_REQUEST,
            &ErrorView {
                origin: &oauth.origin,
                server_name: &oauth.server_name,
                code: "invalid_request",
                title: "无效的授权提交",
                message: "授权表单内容不完整或格式有误，请返回 MCP 客户端重新发起授权。",
                retry_after_secs: None,
            },
        );
    };
    let key = digest(&form.form_id);
    let cookie_name = consent_cookie_name(&key);
    let now = Instant::now();
    let mut runtime = oauth.runtime.lock().unwrap();
    runtime.clean(now, &oauth.tokens);
    let Some((source, client_id, client_display_name, is_dynamic_client, redirect_uri, scope)) =
        runtime
            .pending
            .get(&key)
            .filter(|pending| {
                pending.expires > now
                    && cookie(&headers, &cookie_name)
                        .is_some_and(|browser| equal(&digest(browser), &pending.browser))
            })
            .map(|pending| {
                (
                    pending.source,
                    pending.request.client_id.clone(),
                    pending.client_display_name.clone(),
                    pending.is_dynamic_client,
                    pending.request.redirect_uri.clone(),
                    pending
                        .request
                        .scope
                        .clone()
                        .unwrap_or_else(|| SCOPE.to_owned()),
                )
            })
    else {
        drop(runtime);
        return page::error_response(
            StatusCode::BAD_REQUEST,
            &ErrorView {
                origin: &oauth.origin,
                server_name: &oauth.server_name,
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
            if let Some(retry_after) = runtime.token_attempt_retry_after(source, now) {
                drop(runtime);
                return page::error_response(
                    StatusCode::TOO_MANY_REQUESTS,
                    &ErrorView {
                        origin: &oauth.origin,
                        server_name: &oauth.server_name,
                        code: "temporarily_unavailable",
                        title: "专用 Token 校验过于频繁",
                        message: "当前来源短时间内连续校验失败次数过多，请稍候再试。",
                        retry_after_secs: Some(retry_after),
                    },
                );
            }
            if form.token.as_deref().is_none_or(|t| t.trim().is_empty()) {
                drop(runtime);
                return page::consent_response(
                    StatusCode::FORBIDDEN,
                    None,
                    &ConsentView {
                        origin: &oauth.origin,
                        server_name: &oauth.server_name,
                        client_id: &client_id,
                        client_display_name: client_display_name.as_deref(),
                        is_dynamic_client,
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
                        error_message: Some("请输入专用 Token 后再继续授权。"),
                    },
                );
            }
            let Some(id) = form
                .token
                .as_deref()
                .and_then(|token| oauth.dedicated(token))
            else {
                runtime.record_failed_token_attempt(source, now);
                let exhausted = {
                    let pending = runtime.pending.get_mut(&key).unwrap();
                    pending.failed_attempts = pending.failed_attempts.saturating_add(1);
                    pending.failed_attempts >= MAX_TOKEN_ATTEMPTS
                };
                if exhausted {
                    runtime.pending.remove(&key);
                    drop(runtime);
                    return clear_consent_cookie(
                        page::error_response(
                            StatusCode::FORBIDDEN,
                            &ErrorView {
                                origin: &oauth.origin,
                                server_name: &oauth.server_name,
                                code: "access_denied",
                                title: "专用 Token 尝试次数过多",
                                message: "当前授权会话的专用 Token 校验连续失败次数已达上限，请返回 MCP 客户端重新发起授权。",
                                retry_after_secs: None,
                            },
                        ),
                        &cookie_name,
                    );
                }
                drop(runtime);
                return page::consent_response(
                    StatusCode::FORBIDDEN,
                    None,
                    &ConsentView {
                        origin: &oauth.origin,
                        server_name: &oauth.server_name,
                        client_id: &client_id,
                        client_display_name: client_display_name.as_deref(),
                        is_dynamic_client,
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
                        error_message: Some("专用 Token 无效，请核对后重新输入。"),
                    },
                );
            };
            Some(id)
        }
        "deny" => {
            let pending = runtime.pending.remove(&key).unwrap();
            let url = callback_url(&pending.request, &oauth.origin, ("error", "access_denied"));
            drop(runtime);
            let response = page::callback_response(&CallbackView {
                origin: &oauth.origin,
                server_name: &oauth.server_name,
                client_id: &client_id,
                client_display_name: client_display_name.as_deref(),
                callback_url: &url,
                outcome: CallbackOutcome::Denied,
            });
            return clear_consent_cookie(response, &cookie_name);
        }
        _ => {
            drop(runtime);
            return page::error_response(
                StatusCode::FORBIDDEN,
                &ErrorView {
                    origin: &oauth.origin,
                    server_name: &oauth.server_name,
                    code: "access_denied",
                    title: "不支持的授权方式",
                    message: "当前服务端未启用所选的授权方式，请联系管理员或改用其他可用方式。",
                    retry_after_secs: None,
                },
            );
        }
    };
    let pending = runtime.pending.remove(&key).unwrap();
    let outcome = if dedicated.is_some() {
        CallbackOutcome::ApprovedDedicated
    } else {
        CallbackOutcome::ApprovedPublic
    };
    let code = secret();
    let url = callback_url(&pending.request, &oauth.origin, ("code", &code));
    let code_expires = now + CODE_LIFETIME;
    runtime.note_auth_expiry(code_expires);
    runtime.codes.insert(
        digest(&code),
        Code {
            source: pending.source,
            request: pending.request,
            dedicated,
            expires: code_expires,
        },
    );
    drop(runtime);
    let response = page::callback_response(&CallbackView {
        origin: &oauth.origin,
        server_name: &oauth.server_name,
        client_id: &client_id,
        client_display_name: client_display_name.as_deref(),
        callback_url: &url,
        outcome,
    });
    clear_consent_cookie(response, &cookie_name)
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

pub(super) fn exchange(oauth: &OAuth, form: Result<Form<TokenRequest>, FormRejection>) -> Response {
    let Ok(Form(request)) = form else {
        return oauth_error(StatusCode::BAD_REQUEST, "invalid_request");
    };
    let invalid_grant = || oauth_error(StatusCode::BAD_REQUEST, "invalid_grant");
    if request.resource != oauth.resource {
        return oauth_error(StatusCode::BAD_REQUEST, "invalid_target");
    }
    if !scope_valid(request.scope.as_deref()) {
        return oauth_error(StatusCode::BAD_REQUEST, "invalid_scope");
    }
    let mut runtime = oauth.runtime.lock().unwrap();
    let now = Instant::now();
    runtime.clean(now, &oauth.tokens);
    let Some(allow_refresh_token) = oauth.client_refresh_policy(&runtime, &request.client_id, now)
    else {
        return oauth_error(StatusCode::BAD_REQUEST, "invalid_client");
    };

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
                Some(id) => {
                    let Some(entry) = oauth.tokens.get(&id) else {
                        return invalid_grant();
                    };
                    Principal {
                        policy: Arc::clone(&entry.policy),
                        bucket: Bucket::Dedicated(id),
                    }
                }
                None => {
                    if !oauth.config.public.enabled {
                        return invalid_grant();
                    }
                    Principal {
                        policy: Arc::clone(&oauth.public_policy),
                        bucket: Bucket::Public(id),
                    }
                }
            };
            runtime.admit_grant(
                id,
                Grant {
                    principal,
                    source: code.source,
                    client_id: request.client_id,
                    redirect_uri: code.request.redirect_uri,
                    allow_refresh_token,
                    expires: now + grant_lifetime(allow_refresh_token),
                    last_used: now,
                    touch_seq: 0,
                    access_tokens: [None; 2],
                    refresh_tokens: Vec::new(),
                    refresh_after: now,
                    rotations: 0,
                },
                now,
            );
            id
        }
        "refresh_token" => {
            if !allow_refresh_token {
                return oauth_error(StatusCode::BAD_REQUEST, "unauthorized_client");
            }
            let Some(token) = request.refresh_token.as_deref() else {
                return oauth_error(StatusCode::BAD_REQUEST, "invalid_request");
            };
            let hash = digest(token);
            let Some(refresh) = runtime.refresh.get(&hash).copied() else {
                return invalid_grant();
            };
            let id = refresh.grant;
            if !runtime.grants.get(&id).is_some_and(|grant| {
                grant.expires > now
                    && grant.client_id == request.client_id
                    && grant.allow_refresh_token
            }) {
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
            redirect_uri: "http://127.0.0.1/callback".into(),
            allow_refresh_token: true,
            expires: start + GRANT_LIFETIME,
            last_used: start,
            touch_seq: 0,
            access_tokens: [None; 2],
            refresh_tokens: Vec::new(),
            refresh_after: start,
            rotations: 0,
        }
    }

    const DYNAMIC_CLIENT_ID: &str = "dcr_test";
    const DYNAMIC_REDIRECT: &str = "https://client.example/callback";
    const VERIFIER: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

    fn oauth_with_idle_dynamic_client() -> OAuth {
        let oauth = OAuth::new(
            toml::from_str(
                r#"
                enabled = true
                origin = "https://catalog.example"
                allow_dynamic_client_registration = true
                [public]
                enabled = true
                "#,
            )
            .unwrap(),
        )
        .unwrap();
        let now = Instant::now();
        oauth.runtime.lock().unwrap().dynamic_clients.insert(
            DYNAMIC_CLIENT_ID.into(),
            DynamicClient {
                source: None,
                client_name: None,
                redirect_uris: vec![DYNAMIC_REDIRECT.into()],
                allow_refresh_token: true,
                expires: now + Duration::from_secs(60),
                last_used: now - Duration::from_secs(60),
                touch_seq: 0,
            },
        );
        oauth
    }

    fn dynamic_activity(oauth: &OAuth) -> (Instant, Instant, u64) {
        let runtime = oauth.runtime.lock().unwrap();
        let client = &runtime.dynamic_clients[DYNAMIC_CLIENT_ID];
        (client.last_used, client.expires, client.touch_seq)
    }

    #[test]
    fn dynamic_authorization_touches_client_only_when_consent_is_admitted() {
        let oauth = oauth_with_idle_dynamic_client();
        let initial = dynamic_activity(&oauth);
        let authorize_dynamic = |redirect: &str, method: &str| {
            let query = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("response_type", "code")
                .append_pair("client_id", DYNAMIC_CLIENT_ID)
                .append_pair("redirect_uri", redirect)
                .append_pair("resource", &oauth.resource)
                .append_pair("code_challenge", &URL_SAFE_NO_PAD.encode(digest(VERIFIER)))
                .append_pair("code_challenge_method", method)
                .finish();
            authorize(
                &oauth,
                None,
                HeaderMap::new(),
                format!("{AUTHORIZE}?{query}").parse().unwrap(),
            )
            .status()
        };

        for (redirect, method) in [
            ("https://wrong.example/callback", "S256"),
            (DYNAMIC_REDIRECT, "plain"),
        ] {
            assert_eq!(authorize_dynamic(redirect, method), StatusCode::BAD_REQUEST);
            assert_eq!(dynamic_activity(&oauth), initial);
        }
        assert_eq!(authorize_dynamic(DYNAMIC_REDIRECT, "S256"), StatusCode::OK);
        let accepted = dynamic_activity(&oauth);
        assert!(accepted.0 > initial.0);
        assert!(accepted.1 > initial.1);
        assert!(accepted.2 > initial.2);

        for _ in 1..MAX_AUTHORIZATIONS_PER_SOURCE {
            assert_eq!(authorize_dynamic(DYNAMIC_REDIRECT, "S256"), StatusCode::OK);
        }
        let full = dynamic_activity(&oauth);
        assert_eq!(
            authorize_dynamic(DYNAMIC_REDIRECT, "S256"),
            StatusCode::TOO_MANY_REQUESTS
        );
        assert_eq!(dynamic_activity(&oauth), full);
    }

    #[tokio::test]
    async fn dynamic_exchange_touches_client_only_when_tokens_are_issued() {
        let oauth = oauth_with_idle_dynamic_client();
        let initial = dynamic_activity(&oauth);
        let code = secret();
        oauth.runtime.lock().unwrap().codes.insert(
            digest(&code),
            Code {
                source: None,
                request: AuthorizationRequest {
                    response_type: "code".into(),
                    client_id: DYNAMIC_CLIENT_ID.into(),
                    redirect_uri: DYNAMIC_REDIRECT.into(),
                    resource: oauth.resource.clone(),
                    code_challenge: URL_SAFE_NO_PAD.encode(digest(VERIFIER)),
                    code_challenge_method: "S256".into(),
                    scope: None,
                    state: None,
                },
                dedicated: None,
                expires: Instant::now() + CODE_LIFETIME,
            },
        );
        let exchange_code = |code: &str, verifier: &str| {
            exchange(
                &oauth,
                Ok(Form(TokenRequest {
                    grant_type: "authorization_code".into(),
                    client_id: DYNAMIC_CLIENT_ID.into(),
                    resource: oauth.resource.clone(),
                    code: Some(code.into()),
                    redirect_uri: Some(DYNAMIC_REDIRECT.into()),
                    code_verifier: Some(verifier.into()),
                    refresh_token: None,
                    scope: None,
                })),
            )
        };
        let exchange_refresh = |token: &str| {
            exchange(
                &oauth,
                Ok(Form(TokenRequest {
                    grant_type: "refresh_token".into(),
                    client_id: DYNAMIC_CLIENT_ID.into(),
                    resource: oauth.resource.clone(),
                    code: None,
                    redirect_uri: None,
                    code_verifier: None,
                    refresh_token: Some(token.into()),
                    scope: None,
                })),
            )
        };
        for (submitted, verifier) in [
            ("invalid-code", VERIFIER),
            (
                code.as_str(),
                "ZYXWVUTSRQPONMLKJIHGFEDCBAzyxwvutsrqponmlkjihgfedcba",
            ),
        ] {
            assert_eq!(
                exchange_code(submitted, verifier).status(),
                StatusCode::BAD_REQUEST
            );
            assert_eq!(dynamic_activity(&oauth), initial);
        }
        let response = exchange_code(&code, VERIFIER);
        assert_eq!(response.status(), StatusCode::OK);
        let issued = dynamic_activity(&oauth);
        assert!(issued.0 > initial.0);
        assert!(issued.1 > initial.1);
        assert!(issued.2 > initial.2);

        let content = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let payload: Value = serde_json::from_slice(&content).unwrap();
        assert_eq!(
            exchange_refresh("invalid-refresh").status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(dynamic_activity(&oauth), issued);

        let refreshed = exchange_refresh(payload["refresh_token"].as_str().unwrap());
        assert_eq!(refreshed.status(), StatusCode::OK);
        assert!(dynamic_activity(&oauth).2 > issued.2);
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
        let src_a = Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 1)));
        let src_b = Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 2)));

        let ded_id = digest("dedicated-1");
        runtime.admit_grant_with_limits(
            ded_id,
            sample_grant(Bucket::Dedicated("reader".into()), src_a, start),
            start,
            3,
            2,
            3,
            2,
        );
        let _ = runtime.issue(ded_id, start);
        runtime
            .calls
            .entry(Bucket::Dedicated("reader".into()))
            .or_default()
            .push_back(start);

        let other_ded_id = digest("dedicated-other");
        runtime.admit_grant_with_limits(
            other_ded_id,
            sample_grant(Bucket::Dedicated("other".into()), src_b, start),
            start,
            3,
            2,
            3,
            2,
        );
        let _ = runtime.issue(other_ded_id, start);

        let pub_a1 = digest("pub-a1");
        let pub_a2 = digest("pub-a2");
        let pub_a3 = digest("pub-a3");
        for (id, offset) in [(pub_a1, 1), (pub_a2, 2)] {
            let now = start + Duration::from_secs(offset);
            runtime.admit_grant_with_limits(
                id,
                sample_grant(Bucket::Public(id), src_a, now),
                now,
                3,
                2,
                3,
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
            3,
            2,
            3,
            2,
        );
        let _ = runtime.issue(pub_a3, t4);
        assert!(runtime.grants.contains_key(&pub_a1));
        assert!(!runtime.grants.contains_key(&pub_a2));
        assert!(runtime.grants.contains_key(&pub_a3));
        assert!(!runtime.calls.contains_key(&Bucket::Public(pub_a2)));
        assert!(runtime.access.values().all(|a| a.grant != pub_a2));
        assert!(runtime.refresh.values().all(|r| r.grant != pub_a2));

        // Exceeding global Public limit (3) evicts oldest Public grant, never Dedicated grants.
        for (label, offset) in [("pub-b1", 5), ("pub-b2", 6)] {
            let id = digest(label);
            let now = start + Duration::from_secs(offset);
            runtime.admit_grant_with_limits(
                id,
                sample_grant(Bucket::Public(id), src_b, now),
                now,
                3,
                2,
                3,
                2,
            );
            let _ = runtime.issue(id, now);
        }
        assert_eq!(runtime.public_grant_count(), 3);
        assert!(runtime.grants.contains_key(&ded_id));
        assert!(runtime.grants.contains_key(&other_ded_id));
        assert!(!runtime.grants.contains_key(&pub_a1));

        // Exceeding per-token Dedicated limit (2) for "reader" evicts "reader"'s LRU grant
        // without evicting "other"'s grant, and preserves "reader"'s shared quota bucket.
        for (label, offset) in [("dedicated-2", 7), ("dedicated-3", 8)] {
            let id = digest(label);
            let now = start + Duration::from_secs(offset);
            runtime.admit_grant_with_limits(
                id,
                sample_grant(Bucket::Dedicated("reader".into()), src_b, now),
                now,
                3,
                2,
                3,
                2,
            );
            let _ = runtime.issue(id, now);
        }
        assert_eq!(runtime.dedicated_token_grant_count("reader"), 2);
        assert_eq!(runtime.dedicated_token_grant_count("other"), 1);
        assert_eq!(runtime.dedicated_grant_count(), 3);
        assert!(!runtime.grants.contains_key(&ded_id));
        assert!(runtime.grants.contains_key(&other_ded_id));
        assert!(runtime.refresh.values().all(|r| r.grant != ded_id));
        assert!(runtime
            .calls
            .contains_key(&Bucket::Dedicated("reader".into())));
    }

    #[test]
    fn dynamic_client_pool_tiers_eviction_and_never_evicts_dedicated_grant_clients() {
        let start = Instant::now();
        let mut runtime = Runtime::default();
        let src_a = Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 10)));
        let src_b = Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 11)));

        let make_client = |source, name: Option<&str>, uri: &str, t| DynamicClient {
            source,
            client_name: name.map(str::to_owned),
            redirect_uris: vec![uri.into()],
            allow_refresh_token: true,
            expires: t + DYNAMIC_CLIENT_LIFETIME,
            last_used: t,
            touch_seq: 0,
        };

        // dcr_1 has an active Public grant; dcr_2 is idle (0 grants).
        let mut c1 = make_client(src_a, Some("C1"), "https://client.example/cb1", start);
        assert!(runtime.admit_dynamic_client_with_limits("dcr_1".into(), &mut c1, start, 3, 2));
        let g1 = digest("grant-dcr-1");
        let mut pub_grant = sample_grant(Bucket::Public(g1), src_a, start);
        pub_grant.client_id = "dcr_1".into();
        runtime.admit_grant(g1, pub_grant, start);
        let _ = runtime.issue(g1, start);

        let t1 = start + Duration::from_secs(1);
        let mut c2 = make_client(src_a, Some("C2"), "https://client.example/cb2", t1);
        assert!(runtime.admit_dynamic_client_with_limits("dcr_2".into(), &mut c2, t1, 3, 2));

        let insert_incomplete_authorizations =
            |rt: &mut Runtime, client_id: &str, has_live_pending: bool| {
                let request = AuthorizationRequest {
                    client_id: client_id.into(),
                    response_type: "code".into(),
                    redirect_uri: "https://client.example/callback".into(),
                    resource: "https://catalog.example/mcp".into(),
                    code_challenge: "challenge".into(),
                    code_challenge_method: "S256".into(),
                    scope: None,
                    state: None,
                };
                let expires = t1 + Duration::from_secs(30);
                let key = digest(client_id);
                rt.pending.insert(
                    key,
                    Pending {
                        source: src_a,
                        request: request.clone(),
                        client_display_name: None,
                        is_dynamic_client: true,
                        browser: digest("browser"),
                        expires: if has_live_pending { expires } else { t1 },
                        failed_attempts: 0,
                    },
                );
                rt.codes.insert(
                    key,
                    Code {
                        source: src_a,
                        request,
                        dedicated: None,
                        expires: if has_live_pending { t1 } else { expires },
                    },
                );
                rt.note_auth_expiry(expires);
            };
        insert_incomplete_authorizations(&mut runtime, "dcr_1", false);
        insert_incomplete_authorizations(&mut runtime, "dcr_2", true);

        // A code and a pending consent each protect a client, leaving no slot for dcr_3.
        let pressure = t1 + Duration::from_secs(1);
        let mut c3 = make_client(src_a, Some("C3"), "https://client.example/cb3", pressure);
        assert!(!runtime.admit_dynamic_client_with_limits("dcr_3".into(), &mut c3, pressure, 3, 2));
        assert!(runtime.pending.contains_key(&digest("dcr_2")));
        assert!(runtime.codes.contains_key(&digest("dcr_1")));

        // After the flows expire, evict idle dcr_2 before dcr_1 with an active Public grant.
        let t2 = t1 + Duration::from_secs(31);
        let mut c3 = make_client(src_a, Some("C3"), "https://client.example/cb3", t2);
        assert!(runtime.admit_dynamic_client_with_limits("dcr_3".into(), &mut c3, t2, 3, 2));
        assert!(runtime.dynamic_clients.contains_key("dcr_1"));
        assert!(!runtime.dynamic_clients.contains_key("dcr_2"));
        assert!(runtime.dynamic_clients.contains_key("dcr_3"));
        assert!(runtime.grants.contains_key(&g1));

        assert!(!runtime.pending.contains_key(&digest("dcr_2")));
        assert!(!runtime.codes.contains_key(&digest("dcr_2")));
        assert!(runtime.pending.contains_key(&digest("dcr_1")));
        assert!(runtime.codes.contains_key(&digest("dcr_1")));

        // Attach a Dedicated grant to dcr_3 and a Dedicated grant to a new client dcr_4 from src_b.
        let gd3 = digest("grant-dcr-3-ded");
        let mut ded_grant3 = sample_grant(Bucket::Dedicated("reader".into()), src_a, t2);
        ded_grant3.client_id = "dcr_3".into();
        runtime.admit_grant(gd3, ded_grant3, t2);
        let _ = runtime.issue(gd3, t2);

        // A client with both kinds of grants must remain protected from eviction.
        let public_d3 = digest("grant-dcr-3-public");
        let mut pub_grant3 = sample_grant(Bucket::Public(public_d3), src_a, t2);
        pub_grant3.client_id = "dcr_3".into();
        runtime.admit_grant(public_d3, pub_grant3, t2);

        let t3 = t2 + Duration::from_secs(1);
        let mut c4 = make_client(src_b, Some("C4"), "https://client.example/cb4", t3);
        assert!(runtime.admit_dynamic_client_with_limits("dcr_4".into(), &mut c4, t3, 3, 2));
        let gd4 = digest("grant-dcr-4-ded");
        let mut ded_grant4 = sample_grant(Bucket::Dedicated("reader".into()), src_b, t3);
        ded_grant4.client_id = "dcr_4".into();
        runtime.admit_grant(gd4, ded_grant4, t3);

        // Now global cap (3) has: dcr_1 (Public), dcr_3 (Dedicated), dcr_4 (Dedicated).
        // Admitting dcr_5 from src_b evicts Public dcr_1 (and its Public grant), protecting Dedicated dcr_3 & dcr_4.
        let t4 = t3 + Duration::from_secs(1);
        let mut c5 = make_client(src_b, Some("C5"), "https://client.example/cb5", t4);
        assert!(runtime.admit_dynamic_client_with_limits("dcr_5".into(), &mut c5, t4, 3, 2));
        assert!(!runtime.dynamic_clients.contains_key("dcr_1"));
        assert!(!runtime.grants.contains_key(&g1));
        assert!(runtime.dynamic_clients.contains_key("dcr_3"));
        assert!(runtime.dynamic_clients.contains_key("dcr_4"));
        assert!(runtime.dynamic_clients.contains_key("dcr_5"));

        // Attach a Dedicated grant to dcr_5 too: all 3 global slots are now Dedicated-backed.
        let gd5 = digest("grant-dcr-5-ded");
        let mut ded_grant5 = sample_grant(Bucket::Dedicated("other".into()), src_b, t4);
        ded_grant5.client_id = "dcr_5".into();
        runtime.admit_grant(gd5, ded_grant5, t4);

        // A new unauthenticated DCR admission MUST fail (false) rather than evicting any Dedicated client!
        let t5 = t4 + Duration::from_secs(1);
        let mut c6 = make_client(src_a, Some("C6"), "https://client.example/cb6", t5);
        assert!(!runtime.admit_dynamic_client_with_limits("dcr_6".into(), &mut c6, t5, 3, 2));
        assert!(runtime.dynamic_clients.contains_key("dcr_3"));
        assert!(runtime.dynamic_clients.contains_key("dcr_4"));
        assert!(runtime.dynamic_clients.contains_key("dcr_5"));
        assert!(runtime.grants.contains_key(&public_d3));
        assert!(runtime.grants.contains_key(&gd3));
        assert!(runtime.grants.contains_key(&gd4));
        assert!(runtime.grants.contains_key(&gd5));
    }

    #[test]
    fn non_refreshable_grants_expire_with_access_token_and_release_dcr_slots() {
        assert_eq!(grant_lifetime(false), ACCESS_LIFETIME);
        assert_eq!(grant_lifetime(true), GRANT_LIFETIME);

        let start = Instant::now();
        let mut runtime = Runtime::default();
        let src = Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 42)));

        let mut c1 = DynamicClient {
            source: src,
            client_name: Some("NoRefreshDcr".into()),
            redirect_uris: vec!["https://client.example/no-refresh".into()],
            allow_refresh_token: false,
            expires: start + DYNAMIC_CLIENT_LIFETIME,
            last_used: start,
            touch_seq: 0,
        };
        assert!(runtime.admit_dynamic_client_with_limits("dcr_nr_1".into(), &mut c1, start, 1, 1));

        let gid = digest("non-refresh-ded-grant");
        let mut grant = sample_grant(Bucket::Dedicated("reader".into()), src, start);
        grant.client_id = "dcr_nr_1".into();
        grant.allow_refresh_token = false;
        grant.expires = start + grant_lifetime(false);
        runtime.admit_grant(gid, grant, start);
        let _ = runtime.issue(gid, start);

        // Before the 1-hour access token expires, the Dedicated grant protects dcr_nr_1.
        let before_access_exp = start + ACCESS_LIFETIME - Duration::from_secs(1);
        let mut blocked = DynamicClient {
            source: src,
            client_name: Some("Replacement".into()),
            redirect_uris: vec!["https://client.example/replacement".into()],
            allow_refresh_token: false,
            expires: before_access_exp + DYNAMIC_CLIENT_LIFETIME,
            last_used: before_access_exp,
            touch_seq: 0,
        };
        assert!(!runtime.admit_dynamic_client_with_limits(
            "dcr_nr_2".into(),
            &mut blocked,
            before_access_exp,
            1,
            1,
        ));

        // Immediately after the 1-hour access token expires, the non-refreshable Dedicated grant
        // expires too, allowing the source to register a replacement DCR client without waiting 7 days.
        let after_access_exp = start + ACCESS_LIFETIME + Duration::from_secs(1);
        let mut replacement = DynamicClient {
            source: src,
            client_name: Some("Replacement".into()),
            redirect_uris: vec!["https://client.example/replacement".into()],
            allow_refresh_token: false,
            expires: after_access_exp + DYNAMIC_CLIENT_LIFETIME,
            last_used: after_access_exp,
            touch_seq: 0,
        };
        assert!(runtime.admit_dynamic_client_with_limits(
            "dcr_nr_2".into(),
            &mut replacement,
            after_access_exp,
            1,
            1,
        ));
        assert!(runtime.dynamic_clients.contains_key("dcr_nr_2"));
        assert!(!runtime.grants.contains_key(&gid));
    }

    #[test]
    fn ipv6_sources_collapse_to_64_bit_prefix() {
        let a: IpAddr = "2001:db8:abcd:1234::1".parse().unwrap();
        let b: IpAddr = "2001:db8:abcd:1234:ffff:ffff:ffff:ffff".parse().unwrap();
        let c: IpAddr = "2001:db8:abcd:1235::1".parse().unwrap();
        assert_eq!(normalize_source_bucket(a), normalize_source_bucket(b));
        assert_ne!(normalize_source_bucket(a), normalize_source_bucket(c));
        assert_eq!(
            normalize_source_bucket("::1".parse().unwrap()),
            "::1".parse::<IpAddr>().unwrap()
        );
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
