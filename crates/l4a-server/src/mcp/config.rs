use anyhow::{ensure, Result};
use l4a_protocol::{
    CatalogMcpClientDto, CatalogMcpConfigDto, CatalogMcpPublicConfigDto, CatalogMcpQuotaDto,
    CatalogMcpTokenDto, CatalogMcpToolDescriptionsDto,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    net::IpAddr,
};
use url::{Host, Url};

pub const DEFAULT_MCP_SERVER_NAME: &str = "Left4Addons Catalog";
pub const DEFAULT_MCP_INSTRUCTIONS: &str = "\
Left 4 Dead 2 Steam Workshop Catalog (read-only lookup & verification).\n\
\n\
When to call this MCP:\n\
- Use these tools when you need to search, verify, or fetch real Workshop IDs, URLs, descriptions, file sizes, dependencies, collection items, or previews.\n\
- For casual chat or general L4D2 questions that do not need live Workshop verification, answer directly without forcing tool calls.\n\
\n\
How to recommend add-ons well (avoid Workshop ranking traps):\n\
- NEVER dump page 1 of an unfiltered catalog_search (empty query + default/subscriptions sort) as recommendations. The all-time L4D2 subscription chart is heavily dominated by 2013-2017 classics and multi-part uploads (e.g. Back To School Chapters 1-6 and Deathcraft II Parts 1-7 fill most of page 1).\n\
- Instead, first draw on your own L4D2 knowledge and the user's preferences (theme, style, era, veteran vs. new player) to brainstorm concrete candidate titles or focused English/Chinese keywords, then call catalog_search with specific query terms to verify they exist and get accurate IDs/links.\n\
- Treat multi-part uploads (Part 1..N / Chapter 1..N) of the same campaign as ONE recommendation, and check dependencies or collections when needed.\n\
- To discover lesser-known or newer mods, search player-curated collections (fileType=\"collection\"), use sort=\"newest\" or \"updated\" with focused keywords, or explore deeper pages (page > 2).\n\
- Steam Workshop tags are noisy and frequently spammed by authors (e.g. small skins or scripts tagged as Campaigns). Prefer specific query keywords (and searchTarget=\"title\" for exact titles) over tag filters, and cross-check descriptionSnippet and fileSize (full campaigns are typically tens to hundreds of MB, whereas scripts/sounds/skins are much smaller).";

pub const DEFAULT_SEARCH_TOOL_DESCRIPTION: &str = "\
Search or verify public Left 4 Dead 2 Steam Workshop add-ons and collections. Best used with specific English/Chinese keywords, exact #ID, or a Workshop link—avoid empty-query page-1 browsing for recommendations because all-time top subscriptions are dominated by old classics and multi-part campaign splits (Part 1..N). Workshop tags are noisy exact English strings; prefer query keywords (or searchTarget=\"title\" / fileType=\"collection\") and inspect descriptionSnippet and fileSize to filter mistagged items. Paginated; calls count toward a shared quota.";

pub const DEFAULT_DETAIL_TOOL_DESCRIPTION: &str = "\
Read full public details of one Workshop add-on or collection by workshopId, including description, creator, fileSize, favorites, previewUrl, galleryUrls, dependencies (useful for multi-part campaigns), and collectionChildren (for curated collections). Calls count toward a shared quota.";

pub const DEFAULT_IMAGE_TOOL_DESCRIPTION: &str = "\
Fetch one Workshop preview or gallery image from Steam and return its image content via MCP (pass a trusted Steam CDN url from catalog_get_item's previewUrl/galleryUrls, or workshopId with 0-based imageIndex; check previewCount from catalog_get_item). Helpful for visually verifying skins, maps, or UI mods when titles/tags are unclear. Calls count toward a shared quota.";

const MAX_DISPLAY_NAME_CHARS: usize = 80;
const MAX_IDENTIFIER_CHARS: usize = 128;
const MAX_REDIRECT_URIS_PER_CLIENT: usize = 32;
const MAX_INSTRUCTIONS_CHARS: usize = 4000;
const MAX_TOOL_DESCRIPTION_CHARS: usize = 2000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ToolDescriptionsConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog_search: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog_get_item: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog_get_image: Option<String>,
}

impl ToolDescriptionsConfig {
    pub fn is_empty(&self) -> bool {
        self.catalog_search.is_none()
            && self.catalog_get_item.is_none()
            && self.catalog_get_image.is_none()
    }

    pub fn normalize(&mut self) {
        self.catalog_search = normalize_multiline_opt(self.catalog_search.as_deref());
        self.catalog_get_item = normalize_multiline_opt(self.catalog_get_item.as_deref());
        self.catalog_get_image = normalize_multiline_opt(self.catalog_get_image.as_deref());
    }

    pub fn validate(&self) -> Result<()> {
        validate_multiline_text(
            self.catalog_search.as_deref(),
            MAX_TOOL_DESCRIPTION_CHARS,
            "catalog_search description",
        )?;
        validate_multiline_text(
            self.catalog_get_item.as_deref(),
            MAX_TOOL_DESCRIPTION_CHARS,
            "catalog_get_item description",
        )?;
        validate_multiline_text(
            self.catalog_get_image.as_deref(),
            MAX_TOOL_DESCRIPTION_CHARS,
            "catalog_get_image description",
        )?;
        Ok(())
    }

    pub fn to_dto(&self) -> CatalogMcpToolDescriptionsDto {
        CatalogMcpToolDescriptionsDto {
            catalog_search: self.catalog_search.clone(),
            catalog_get_item: self.catalog_get_item.clone(),
            catalog_get_image: self.catalog_get_image.clone(),
        }
    }

    pub fn defaults_dto() -> CatalogMcpToolDescriptionsDto {
        CatalogMcpToolDescriptionsDto {
            catalog_search: Some(DEFAULT_SEARCH_TOOL_DESCRIPTION.to_owned()),
            catalog_get_item: Some(DEFAULT_DETAIL_TOOL_DESCRIPTION.to_owned()),
            catalog_get_image: Some(DEFAULT_IMAGE_TOOL_DESCRIPTION.to_owned()),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct EffectiveToolSpec {
    pub instructions: String,
    pub search_description: String,
    pub detail_description: String,
    pub image_description: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct McpConfig {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    pub allow_dynamic_client_registration: bool,
    pub trusted_proxy_ips: Vec<IpAddr>,
    pub image_max_bytes: usize,
    #[serde(default, skip_serializing_if = "ToolDescriptionsConfig::is_empty")]
    pub tool_descriptions: ToolDescriptionsConfig,
    pub public: PublicConfig,
    pub clients: BTreeMap<String, ClientConfig>,
    pub tokens: BTreeMap<String, TokenConfig>,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            origin: None,
            server_name: None,
            instructions: None,
            allow_dynamic_client_registration: true,
            trusted_proxy_ips: Vec::new(),
            image_max_bytes: 2 * 1024 * 1024,
            tool_descriptions: ToolDescriptionsConfig::default(),
            public: PublicConfig::default(),
            clients: BTreeMap::new(),
            tokens: BTreeMap::new(),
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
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
    #[serde(default)]
    pub allow_direct_bearer: bool,
    pub max_results: Option<u32>,
    pub max_page: Option<u32>,
    pub quotas: Option<Vec<Quota>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quota {
    pub window_secs: u32,
    pub limit: u32,
}

impl From<Quota> for CatalogMcpQuotaDto {
    fn from(value: Quota) -> Self {
        Self {
            window_secs: value.window_secs,
            limit: value.limit,
        }
    }
}

impl From<CatalogMcpQuotaDto> for Quota {
    fn from(value: CatalogMcpQuotaDto) -> Self {
        Self {
            window_secs: value.window_secs,
            limit: value.limit,
        }
    }
}

#[derive(Clone)]
pub(super) struct Policy {
    pub allow_hybrid: bool,
    pub allow_images: bool,
    pub max_results: u32,
    pub max_page: u32,
    pub quotas: Vec<Quota>,
}

pub(super) fn default_quotas(public: bool) -> Vec<Quota> {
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

    pub(crate) fn to_dto(&self) -> CatalogMcpPublicConfigDto {
        let policy = self.policy();
        CatalogMcpPublicConfigDto {
            enabled: self.enabled,
            allow_hybrid: policy.allow_hybrid,
            max_results: policy.max_results,
            max_page: policy.max_page,
            quotas: policy.quotas.into_iter().map(Into::into).collect(),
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

    pub(crate) fn policy_revision(&self, id: &str) -> String {
        super::config_revision(&(id, self))
    }

    pub(crate) fn to_dto(&self, id: &str, active_grants: usize) -> CatalogMcpTokenDto {
        let policy = self.policy();
        let prefix = self.token_sha256.chars().take(12).collect();
        CatalogMcpTokenDto {
            id: id.to_owned(),
            token_sha256_prefix: prefix,
            policy_revision: self.policy_revision(id),
            allow_hybrid: policy.allow_hybrid,
            allow_images: policy.allow_images,
            allow_direct_bearer: self.allow_direct_bearer,
            max_results: policy.max_results,
            max_page: policy.max_page,
            quotas: policy.quotas.into_iter().map(Into::into).collect(),
            active_grants,
        }
    }
}

impl Policy {
    pub(super) fn validate(&self) -> Result<()> {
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

pub(super) fn validate_identifier(raw: &str, kind: &str) -> Result<()> {
    let trimmed = raw.trim();
    ensure!(
        !trimmed.is_empty()
            && trimmed == raw
            && trimmed.chars().count() <= MAX_IDENTIFIER_CHARS
            && !trimmed.chars().any(char::is_control),
        "invalid MCP {kind} ID"
    );
    Ok(())
}

pub(super) fn validate_token_id(raw: &str) -> Result<()> {
    ensure!(
        !raw.is_empty()
            && raw.len() <= MAX_IDENTIFIER_CHARS
            && raw != "."
            && raw != ".."
            && raw
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')),
        "专用 Token 标识仅允许字母、数字、点、下划线和连字符，且不能为 . 或 .."
    );
    Ok(())
}

pub(super) fn validate_display_name(raw: Option<&str>, kind: &str) -> Result<()> {
    if let Some(value) = raw {
        let trimmed = value.trim();
        ensure!(
            !trimmed.is_empty()
                && trimmed.chars().count() <= MAX_DISPLAY_NAME_CHARS
                && !trimmed.chars().any(char::is_control),
            "invalid MCP {kind}"
        );
    }
    Ok(())
}

fn normalize_multiline_opt(raw: Option<&str>) -> Option<String> {
    let normalized = raw?.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn validate_multiline_text(raw: Option<&str>, max_chars: usize, kind: &str) -> Result<()> {
    if let Some(value) = raw {
        let trimmed = value.trim();
        ensure!(
            !trimmed.is_empty()
                && trimmed.chars().count() <= max_chars
                && !trimmed
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')),
            "invalid MCP {kind} (max {max_chars} chars, no control characters)"
        );
    }
    Ok(())
}

pub(super) fn sanitize_dynamic_client_name(raw: Option<&str>) -> Option<String> {
    let cleaned: String = raw?
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_DISPLAY_NAME_CHARS)
        .collect();
    let trimmed = cleaned.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

const MAX_REDIRECT_URI_BYTES: usize = 1024;

fn validate_stored_redirect_uri(raw: &str) -> Result<()> {
    ensure!(
        !raw.is_empty()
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
            && (url.scheme() == "https" || loopback(&url))
            && !url.query_pairs().any(|(key, _)| matches!(
                key.as_ref(),
                "code" | "state" | "iss" | "error" | "error_description"
            )),
        "invalid MCP client redirect URI"
    );
    Ok(())
}

pub(super) fn validate_redirect_uri(raw: &str) -> Result<()> {
    ensure!(
        raw.len() <= MAX_REDIRECT_URI_BYTES,
        "invalid MCP client redirect URI"
    );
    validate_stored_redirect_uri(raw)
}

impl McpConfig {
    pub(crate) fn normalize(&mut self) {
        self.origin = self
            .origin
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        self.server_name = self
            .server_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        self.instructions = normalize_multiline_opt(self.instructions.as_deref());
        self.tool_descriptions.normalize();
        for client in self.clients.values_mut() {
            client.name = client
                .name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            client.redirect_uris = client
                .redirect_uris
                .iter()
                .map(|uri| uri.trim().to_owned())
                .filter(|uri| !uri.is_empty())
                .collect();
        }
    }

    pub(crate) fn effective_server_name(&self) -> String {
        self.server_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_MCP_SERVER_NAME)
            .to_owned()
    }

    pub(super) fn effective_tool_spec(&self) -> EffectiveToolSpec {
        EffectiveToolSpec {
            instructions: normalize_multiline_opt(self.instructions.as_deref())
                .unwrap_or_else(|| DEFAULT_MCP_INSTRUCTIONS.to_owned()),
            search_description: normalize_multiline_opt(
                self.tool_descriptions.catalog_search.as_deref(),
            )
            .unwrap_or_else(|| DEFAULT_SEARCH_TOOL_DESCRIPTION.to_owned()),
            detail_description: normalize_multiline_opt(
                self.tool_descriptions.catalog_get_item.as_deref(),
            )
            .unwrap_or_else(|| DEFAULT_DETAIL_TOOL_DESCRIPTION.to_owned()),
            image_description: normalize_multiline_opt(
                self.tool_descriptions.catalog_get_image.as_deref(),
            )
            .unwrap_or_else(|| DEFAULT_IMAGE_TOOL_DESCRIPTION.to_owned()),
        }
    }

    pub(crate) fn to_admin_dto(&self) -> CatalogMcpConfigDto {
        CatalogMcpConfigDto {
            enabled: self.enabled,
            origin: self.origin.clone(),
            server_name: self.server_name.clone(),
            instructions: self.instructions.clone(),
            tool_descriptions: self.tool_descriptions.to_dto(),
            allow_dynamic_client_registration: self.allow_dynamic_client_registration,
            trusted_proxy_ips: self
                .trusted_proxy_ips
                .iter()
                .map(ToString::to_string)
                .collect(),
            image_max_bytes: self.image_max_bytes,
            public: self.public.to_dto(),
            clients: self
                .clients
                .iter()
                .map(|(id, client)| CatalogMcpClientDto {
                    id: id.clone(),
                    name: client.name.clone(),
                    redirect_uris: client.redirect_uris.clone(),
                })
                .collect(),
        }
    }

    pub(crate) fn apply_admin_dto(&mut self, dto: &CatalogMcpConfigDto) -> Result<()> {
        let mut trusted_proxy_ips = Vec::with_capacity(dto.trusted_proxy_ips.len());
        let mut seen_proxies = HashSet::new();
        for raw in &dto.trusted_proxy_ips {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let ip: IpAddr = trimmed
                .parse()
                .map_err(|_| anyhow::anyhow!("受信任反代 IP 格式无效: {trimmed}"))?;
            if seen_proxies.insert(ip) {
                trusted_proxy_ips.push(ip);
            }
        }

        let mut clients = BTreeMap::new();
        for client in &dto.clients {
            let trimmed_id = client.id.trim();
            let (id, existing) = if self.clients.contains_key(&client.id) {
                (client.id.clone(), self.clients.get(&client.id))
            } else {
                (trimmed_id.to_owned(), self.clients.get(trimmed_id))
            };
            if existing.is_none() {
                validate_identifier(&id, "client")
                    .map_err(|_| anyhow::anyhow!("静态客户端 ID 不能为空，且不能包含控制字符"))?;
            } else {
                ensure!(!id.is_empty(), "静态客户端 ID 不能为空");
            }
            ensure!(!clients.contains_key(&id), "存在重复的静态客户端 ID: {id}");
            let name = client
                .name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            validate_display_name(name.as_deref(), "client name")
                .map_err(|_| anyhow::anyhow!("客户端显示名称无效（最多 80 字符且不含控制字符）"))?;
            let raw_uris: Vec<&str> = client
                .redirect_uris
                .iter()
                .map(|raw| raw.trim())
                .filter(|s| !s.is_empty())
                .collect();
            let unchanged_legacy_uris = existing.is_some_and(|prev| {
                prev.redirect_uris.len() == raw_uris.len()
                    && prev
                        .redirect_uris
                        .iter()
                        .zip(&raw_uris)
                        .all(|(a, b)| a == b)
            });
            let mut uris = Vec::new();
            let mut seen_uris = HashSet::new();
            for trimmed in raw_uris {
                if unchanged_legacy_uris {
                    validate_stored_redirect_uri(trimmed)
                        .map_err(|_| anyhow::anyhow!("客户端 {id} 的回调地址无效: {trimmed}"))?;
                } else {
                    validate_redirect_uri(trimmed)
                        .map_err(|_| anyhow::anyhow!("客户端 {id} 的回调地址无效: {trimmed}"))?;
                }
                if seen_uris.insert(trimmed.to_owned()) {
                    uris.push(trimmed.to_owned());
                }
            }
            if unchanged_legacy_uris {
                ensure!(!uris.is_empty(), "客户端 {id} 至少需要 1 个有效回调地址");
            } else {
                ensure!(
                    !uris.is_empty() && uris.len() <= MAX_REDIRECT_URIS_PER_CLIENT,
                    "客户端 {id} 需要 1..={MAX_REDIRECT_URIS_PER_CLIENT} 个有效回调地址"
                );
            }
            clients.insert(
                id,
                ClientConfig {
                    name,
                    redirect_uris: uris,
                },
            );
        }

        let origin = dto
            .origin
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if let Some(raw_origin) = origin.as_deref() {
            parse_origin(raw_origin).map_err(|_| {
                anyhow::anyhow!(
                    "公开 HTTPS 源地址无效，例如 https://catalog.example.com（不能包含路径）"
                )
            })?;
        }
        let server_name = dto
            .server_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        validate_display_name(server_name.as_deref(), "server name")
            .map_err(|_| anyhow::anyhow!("MCP 服务名称无效（最多 80 字符且不含控制字符）"))?;

        let instructions = normalize_multiline_opt(dto.instructions.as_deref());
        validate_multiline_text(
            instructions.as_deref(),
            MAX_INSTRUCTIONS_CHARS,
            "instructions",
        )
        .map_err(|_| {
            anyhow::anyhow!("MCP 全局引导 instructions 无效（最多 4000 字符且不含非法控制字符）")
        })?;

        let mut tool_descriptions = ToolDescriptionsConfig {
            catalog_search: normalize_multiline_opt(
                dto.tool_descriptions.catalog_search.as_deref(),
            ),
            catalog_get_item: normalize_multiline_opt(
                dto.tool_descriptions.catalog_get_item.as_deref(),
            ),
            catalog_get_image: normalize_multiline_opt(
                dto.tool_descriptions.catalog_get_image.as_deref(),
            ),
        };
        tool_descriptions.normalize();
        tool_descriptions.validate().map_err(|_| {
            anyhow::anyhow!("MCP 工具描述无效（单项最多 2000 字符且不含非法控制字符）")
        })?;

        ensure!(
            (1..=16 * 1024 * 1024).contains(&dto.image_max_bytes),
            "单张预览图大小上限必须在 1 B 至 16 MiB 之间"
        );

        let public = PublicConfig {
            enabled: dto.public.enabled,
            allow_hybrid: dto.public.allow_hybrid,
            max_results: Some(dto.public.max_results),
            max_page: Some(dto.public.max_page),
            quotas: Some(dto.public.quotas.iter().copied().map(Into::into).collect()),
        };
        public
            .policy()
            .validate()
            .map_err(|_| anyhow::anyhow!("Public 配额或分页限制无效（窗口时间需唯一且大于 0）"))?;

        let mut next = self.clone();
        next.enabled = dto.enabled;
        next.origin = origin;
        next.server_name = server_name;
        next.instructions = instructions;
        next.tool_descriptions = tool_descriptions;
        next.allow_dynamic_client_registration = dto.allow_dynamic_client_registration;
        next.trusted_proxy_ips = trusted_proxy_ips;
        next.image_max_bytes = dto.image_max_bytes;
        next.public = public;
        next.clients = clients;
        next.normalize();
        next.validate()?;
        *self = next;
        Ok(())
    }

    pub(crate) fn validate(&self) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        let origin = self.origin()?;
        ensure!(origin.starts_with("https://"), "MCP origin must use HTTPS");
        validate_display_name(self.server_name.as_deref(), "server name")?;
        validate_multiline_text(
            self.instructions.as_deref(),
            MAX_INSTRUCTIONS_CHARS,
            "instructions",
        )?;
        self.tool_descriptions.validate()?;
        ensure!(
            self.public.enabled || !self.tokens.is_empty(),
            "MCP requires Public or a dedicated token"
        );
        let has_oauth_clients = self.allow_dynamic_client_registration || !self.clients.is_empty();
        let has_direct_bearer = self.tokens.values().any(|t| t.allow_direct_bearer);
        ensure!(
            has_oauth_clients || has_direct_bearer,
            "MCP requires dynamic client registration, a configured client, or a direct Bearer token"
        );
        if self.public.enabled {
            ensure!(
                has_oauth_clients,
                "Public MCP requires dynamic client registration or at least one configured client"
            );
        }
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
            validate_display_name(client.name.as_deref(), "client name")?;
            for raw in &client.redirect_uris {
                validate_stored_redirect_uri(raw)?;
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

    pub(crate) fn origin(&self) -> Result<String> {
        let raw = self
            .origin
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("MCP requires a valid HTTPS origin"))?;
        parse_origin(raw)
    }
}

fn parse_origin(raw: &str) -> Result<String> {
    let parsed =
        Url::parse(raw).map_err(|_| anyhow::anyhow!("MCP requires a valid HTTPS origin"))?;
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

fn loopback(url: &Url) -> bool {
    url.scheme() == "http"
        && match url.host() {
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            Some(Host::Domain("localhost")) => true,
            _ => false,
        }
}

pub(super) fn matches_redirect(registered: &str, requested: &str) -> bool {
    if registered == requested {
        return true;
    }
    fn without_port(raw: &str) -> Option<(String, &str)> {
        let authority_and_path = raw
            .get(..7)
            .filter(|prefix| prefix.eq_ignore_ascii_case("http://"))
            .and_then(|_| raw.get(7..))?;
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
            || raw.chars().any(|c| c.is_whitespace() || c.is_control())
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
        .then(|| {
            (
                authority[..host_end].to_ascii_lowercase(),
                &authority_and_path[end..],
            )
        })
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
                name: Some("Desktop Client".to_owned()),
                redirect_uris: vec![
                    "http://127.0.0.1/callback".to_owned(),
                    "http://[::1]/callback?mode=mcp".to_owned(),
                    "http://localhost/callback".to_owned(),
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
                allow_direct_bearer: false,
                max_results: None,
                max_page: None,
                quotas: None,
            },
        );
        McpConfig {
            enabled: true,
            origin: Some("https://catalog.example.com:8443/".to_owned()),
            server_name: Some("My Catalog".to_owned()),
            instructions: None,
            tool_descriptions: ToolDescriptionsConfig::default(),
            allow_dynamic_client_registration: false,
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

        let mut dcr_only = valid_config();
        dcr_only.allow_dynamic_client_registration = true;
        dcr_only.clients.clear();
        dcr_only.validate().unwrap();

        let mut direct_bearer_only = valid_config();
        direct_bearer_only.allow_dynamic_client_registration = false;
        direct_bearer_only.public.enabled = false;
        direct_bearer_only.clients.clear();
        direct_bearer_only
            .tokens
            .get_mut("reader")
            .unwrap()
            .allow_direct_bearer = true;
        direct_bearer_only.validate().unwrap();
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
        no_clients.allow_dynamic_client_registration = false;
        no_clients.clients.clear();
        assert!(no_clients.validate().is_err());

        let mut public_without_oauth_clients = valid_config();
        public_without_oauth_clients.allow_dynamic_client_registration = false;
        public_without_oauth_clients.clients.clear();
        public_without_oauth_clients
            .tokens
            .get_mut("reader")
            .unwrap()
            .allow_direct_bearer = true;
        assert!(public_without_oauth_clients.validate().is_err());

        let mut legacy_token_id = valid_config();
        let tok = legacy_token_id.tokens.remove("reader").unwrap();
        legacy_token_id.tokens.insert("team east".to_owned(), tok);
        legacy_token_id.validate().unwrap();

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

        for bad_id in [".", "..", "a/b", "a b", "a%2Fb", "a?x=1", "a#frag"] {
            assert!(
                validate_token_id(bad_id).is_err(),
                "expected token id {bad_id:?} to fail validation"
            );
        }
        assert!(validate_token_id("self-1.0_ok").is_ok());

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
        assert!(
            validate_redirect_uri(&format!("https://client.example.com/{}", "a".repeat(1024)))
                .is_err()
        );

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
            "http://localhost/callback",
            "http://localhost:51687/callback"
        ));
        assert!(matches_redirect(
            "HTTP://LOCALHOST/callback",
            "http://localhost:51687/callback"
        ));
        assert!(matches_redirect(
            "http://localhost:3000/callback",
            "http://localhost:51687/callback"
        ));
        assert!(!matches_redirect(
            "http://localhost/callback",
            "http://127.0.0.1:51687/callback"
        ));
        assert!(!matches_redirect(
            "http://localhost/callback",
            "http://sub.localhost:51687/callback"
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
        for non_boundary in [
            "http:中文",
            "http:/中/callback",
            "htt🦀://127.0.0.1/callback",
            "http://中文:51687/callback",
        ] {
            assert!(!matches_redirect("http://127.0.0.1/callback", non_boundary));
            assert!(!matches_redirect(non_boundary, "http://127.0.0.1/callback"));
        }
    }
}
