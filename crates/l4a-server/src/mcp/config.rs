use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    net::IpAddr,
};
use url::{Host, Url};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct McpConfig {
    pub enabled: bool,
    pub origin: Option<String>,
    pub trusted_proxy_ips: Vec<IpAddr>,
    pub public: PublicConfig,
    pub clients: BTreeMap<String, ClientConfig>,
    pub tokens: BTreeMap<String, TokenConfig>,
    pub image_max_bytes: usize,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            origin: None,
            trusted_proxy_ips: Vec::new(),
            public: PublicConfig::default(),
            clients: BTreeMap::new(),
            tokens: BTreeMap::new(),
            image_max_bytes: 2 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PublicConfig {
    pub enabled: bool,
    pub allow_hybrid: bool,
    pub max_results: Option<u32>,
    pub max_page: Option<u32>,
    pub quotas: Option<Vec<Quota>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientConfig {
    pub redirect_uris: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenConfig {
    pub token_sha256: String,
    #[serde(default)]
    pub allow_hybrid: bool,
    #[serde(default)]
    pub allow_images: bool,
    pub max_results: Option<u32>,
    pub max_page: Option<u32>,
    pub quotas: Option<Vec<Quota>>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quota {
    pub window_secs: u32,
    pub limit: u32,
}

#[derive(Clone)]
pub(super) struct Policy {
    pub allow_hybrid: bool,
    pub allow_images: bool,
    pub max_results: u32,
    pub max_page: u32,
    pub quotas: Vec<Quota>,
}

fn default_quotas(public: bool) -> Vec<Quota> {
    let (minute, five_minutes) = if public { (10, 30) } else { (30, 100) };
    vec![
        Quota {
            window_secs: 60,
            limit: minute,
        },
        Quota {
            window_secs: 300,
            limit: five_minutes,
        },
    ]
}

impl PublicConfig {
    pub(super) fn policy(&self) -> Policy {
        Policy {
            allow_hybrid: self.allow_hybrid,
            allow_images: false,
            max_results: self.max_results.unwrap_or(10),
            max_page: self.max_page.unwrap_or(20),
            quotas: self.quotas.clone().unwrap_or_else(|| default_quotas(true)),
        }
    }
}

impl TokenConfig {
    pub(super) fn policy(&self) -> Policy {
        Policy {
            allow_hybrid: self.allow_hybrid,
            allow_images: self.allow_images,
            max_results: self.max_results.unwrap_or(20),
            max_page: self.max_page.unwrap_or(20),
            quotas: self.quotas.clone().unwrap_or_else(|| default_quotas(false)),
        }
    }
}

impl Policy {
    fn validate(&self) -> Result<()> {
        ensure!(
            (1..=100).contains(&self.max_results),
            "MCP max_results must be in 1..=100"
        );
        ensure!(self.max_page > 0, "MCP max_page must be positive");
        let mut windows = HashSet::new();
        ensure!(
            !self.quotas.is_empty()
                && self
                    .quotas
                    .iter()
                    .all(|q| { q.window_secs > 0 && q.limit > 0 && windows.insert(q.window_secs) }),
            "MCP quotas require positive limits and distinct positive windows"
        );
        Ok(())
    }
}

impl McpConfig {
    pub(crate) fn validate(&self) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        let origin = self.origin()?;
        ensure!(origin.starts_with("https://"), "MCP origin must use HTTPS");
        ensure!(
            !self.clients.is_empty(),
            "MCP requires at least one configured client"
        );
        ensure!(
            self.public.enabled || !self.tokens.is_empty(),
            "MCP requires Public or a dedicated token"
        );
        ensure!(
            (1..=16 * 1024 * 1024).contains(&self.image_max_bytes),
            "MCP image_max_bytes must be in 1..=16777216"
        );
        self.public.policy().validate()?;
        for (id, client) in &self.clients {
            ensure!(
                !id.is_empty() && !client.redirect_uris.is_empty(),
                "MCP client requires an ID and redirect URIs"
            );
            for raw in &client.redirect_uris {
                ensure!(
                    !raw.contains('\\') && !raw.chars().any(char::is_whitespace),
                    "invalid MCP client redirect URI"
                );
                let url = Url::parse(raw)
                    .map_err(|_| anyhow::anyhow!("invalid MCP client redirect URI"))?;
                ensure!(
                    url.host().is_some()
                        && url.username().is_empty()
                        && url.password().is_none()
                        && url.fragment().is_none()
                        && (url.scheme() == "https" || loopback(&url))
                        && !url.query_pairs().any(|(key, _)| matches!(
                            key.as_ref(),
                            "code" | "state" | "iss" | "error" | "error_description"
                        )),
                    "invalid MCP client redirect URI"
                );
            }
        }
        let mut hashes = HashSet::new();
        for (id, token) in &self.tokens {
            ensure!(!id.is_empty(), "MCP token requires an ID");
            let digest = hex::decode(&token.token_sha256)
                .map_err(|_| anyhow::anyhow!("invalid MCP token_sha256"))?;
            ensure!(
                digest.len() == 32 && hashes.insert(digest),
                "MCP token_sha256 must be a unique SHA-256 digest"
            );
            token.policy().validate()?;
        }
        Ok(())
    }

    pub(super) fn origin(&self) -> Result<String> {
        let parsed = self
            .origin
            .as_deref()
            .and_then(|raw| Url::parse(raw).ok())
            .ok_or_else(|| anyhow::anyhow!("MCP requires a valid HTTPS origin"))?;
        ensure!(
            parsed.scheme() == "https"
                && parsed.host().is_some()
                && parsed.path() == "/"
                && parsed.username().is_empty()
                && parsed.password().is_none()
                && parsed.query().is_none()
                && parsed.fragment().is_none(),
            "MCP origin must be an HTTPS origin without a path"
        );
        Ok(parsed.origin().ascii_serialization())
    }
}

fn loopback(url: &Url) -> bool {
    url.scheme() == "http"
        && match url.host() {
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            _ => false,
        }
}

pub(super) fn matches_redirect(registered: &str, requested: &str) -> bool {
    if registered == requested {
        return true;
    }
    fn without_port(raw: &str) -> Option<(&str, &str)> {
        let authority_and_path = raw.strip_prefix("http://")?;
        let end = authority_and_path
            .find(['/', '?'])
            .unwrap_or(authority_and_path.len());
        let authority = &authority_and_path[..end];
        let host_end = if authority.starts_with('[') {
            authority.find(']')? + 1
        } else {
            authority.find(':').unwrap_or(authority.len())
        };
        let port = &authority[host_end..];
        if raw.contains('\\')
            || raw.chars().any(char::is_whitespace)
            || (!port.is_empty()
                && !port
                    .strip_prefix(':')
                    .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())))
        {
            return None;
        }
        let url = Url::parse(raw).ok()?;
        (loopback(&url)
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none())
        .then_some((&authority[..host_end], &authority_and_path[end..]))
    }
    matches!((without_port(registered), without_port(requested)), (Some(a), Some(b)) if a == b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_config() -> McpConfig {
        let mut clients = BTreeMap::new();
        clients.insert(
            "desktop".to_owned(),
            ClientConfig {
                redirect_uris: vec![
                    "http://127.0.0.1/callback".to_owned(),
                    "http://[::1]/callback?mode=mcp".to_owned(),
                    "https://client.example.com/oauth/cb".to_owned(),
                ],
            },
        );
        let mut tokens = BTreeMap::new();
        tokens.insert(
            "reader".to_owned(),
            TokenConfig {
                token_sha256: "a".repeat(64),
                allow_hybrid: false,
                allow_images: true,
                max_results: None,
                max_page: None,
                quotas: None,
            },
        );
        McpConfig {
            enabled: true,
            origin: Some("https://catalog.example.com:8443/".to_owned()),
            trusted_proxy_ips: Vec::new(),
            public: PublicConfig {
                enabled: true,
                ..Default::default()
            },
            clients,
            tokens,
            image_max_bytes: 2 * 1024 * 1024,
        }
    }

    #[test]
    fn validate_accepts_valid_config_and_normalizes_origin() {
        let cfg = valid_config();
        cfg.validate().unwrap();
        assert_eq!(cfg.origin().unwrap(), "https://catalog.example.com:8443");

        let mut default_port = valid_config();
        default_port.origin = Some("https://catalog.example.com:443".to_owned());
        default_port.validate().unwrap();
        assert_eq!(
            default_port.origin().unwrap(),
            "https://catalog.example.com"
        );
    }

    #[test]
    fn validate_rejects_invalid_origin_clients_tokens_and_quotas() {
        let mut bad_origin = valid_config();
        for origin in [
            None,
            Some("http://catalog.example.com".to_owned()),
            Some("https://catalog.example.com/subpath".to_owned()),
            Some("https://catalog.example.com?x=1".to_owned()),
            Some("https://catalog.example.com#frag".to_owned()),
            Some("https://user@catalog.example.com".to_owned()),
        ] {
            bad_origin.origin = origin;
            assert!(bad_origin.validate().is_err());
        }

        let mut no_auth = valid_config();
        no_auth.public.enabled = false;
        no_auth.tokens.clear();
        assert!(no_auth.validate().is_err());

        let mut no_clients = valid_config();
        no_clients.clients.clear();
        assert!(no_clients.validate().is_err());

        let mut empty_token_id = valid_config();
        let tok = empty_token_id.tokens.remove("reader").unwrap();
        empty_token_id.tokens.insert(String::new(), tok);
        assert!(empty_token_id.validate().is_err());

        let mut dup_hash = valid_config();
        let tok = dup_hash.tokens["reader"].clone();
        dup_hash.tokens.insert("reader2".to_owned(), tok);
        assert!(dup_hash.validate().is_err());

        let mut short_hash = valid_config();
        short_hash.tokens.get_mut("reader").unwrap().token_sha256 = "abcd".to_owned();
        assert!(short_hash.validate().is_err());

        for bad_uri in [
            "http://example.com/callback",
            "http://localhost/callback",
            "https://client.example.com/cb?code=1",
            "https://client.example.com/cb?state=1",
            "https://client.example.com/cb?iss=1",
            "https://client.example.com/cb?error=1",
            "https://client.example.com/cb#frag",
            "https://user:pass@client.example.com/cb",
            "https://client.example.com/cb\\evil",
            "https://client.example.com/cb with space",
        ] {
            let mut bad_redirect = valid_config();
            bad_redirect
                .clients
                .get_mut("desktop")
                .unwrap()
                .redirect_uris = vec![bad_uri.to_owned()];
            assert!(
                bad_redirect.validate().is_err(),
                "expected {bad_uri} to fail validation"
            );
        }

        let mut dup_quota_window = valid_config();
        dup_quota_window.public.quotas = Some(vec![
            Quota {
                window_secs: 60,
                limit: 5,
            },
            Quota {
                window_secs: 60,
                limit: 10,
            },
        ]);
        assert!(dup_quota_window.validate().is_err());

        let mut bad_image_limit = valid_config();
        bad_image_limit.image_max_bytes = 0;
        assert!(bad_image_limit.validate().is_err());
        bad_image_limit.image_max_bytes = 16 * 1024 * 1024 + 1;
        assert!(bad_image_limit.validate().is_err());
    }

    #[test]
    fn matches_redirect_handles_exact_https_and_dynamic_loopback_ports() {
        assert!(matches_redirect(
            "https://client.example.com/cb",
            "https://client.example.com/cb"
        ));
        assert!(!matches_redirect(
            "https://client.example.com/cb",
            "https://client.example.com:8443/cb"
        ));
        assert!(matches_redirect(
            "http://127.0.0.1/callback",
            "http://127.0.0.1:51687/callback"
        ));
        assert!(matches_redirect(
            "http://[::1]/callback?mode=mcp",
            "http://[::1]:43210/callback?mode=mcp"
        ));
        assert!(!matches_redirect(
            "http://127.0.0.1/callback",
            "http://127.0.0.1:51687/callback?extra=1"
        ));
        assert!(!matches_redirect(
            "http://127.0.0.1/callback",
            "http://127.0.0.1:51687/callback#frag"
        ));
        assert!(!matches_redirect(
            "http://127.0.0.1/callback",
            "http://127.0.0.1:abc/callback"
        ));
        assert!(!matches_redirect(
            "http://127.0.0.1/callback",
            "http://127.0.0.1:51687/callback\\x"
        ));
        assert!(!matches_redirect(
            "http://127.0.0.1/callback",
            "http://user@127.0.0.1:51687/callback"
        ));
        assert!(!matches_redirect(
            "http://127.0.0.1/callback",
            "http://127.0.0.2:51687/callback"
        ));
    }
}
