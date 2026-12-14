use anyhow::{ensure, Result};
use l4a_protocol::{CatalogMcpConfigDto, CatalogMcpToolDescriptionsDto};
use serde::{Deserialize, Serialize};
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
Search or verify public Left 4 Dead 2 Steam Workshop add-ons and collections. Best used with specific English/Chinese keywords, exact #ID, or a Workshop link—avoid empty-query page-1 browsing for recommendations because all-time top subscriptions are dominated by old classics and multi-part campaign splits (Part 1..N). Workshop tags are noisy exact English strings; prefer query keywords (or searchTarget=\"title\" / fileType=\"collection\") and inspect descriptionSnippet and fileSize to filter mistagged items. Paginated.";

pub const DEFAULT_DETAIL_TOOL_DESCRIPTION: &str = "\
Read full public details of one Workshop add-on or collection by workshopId, including description, creator, fileSize, favorites, previewUrl, galleryUrls, dependencies (useful for multi-part campaigns), and collectionChildren (for curated collections).";

pub const DEFAULT_IMAGE_TOOL_DESCRIPTION: &str = "\
Fetch one Workshop preview or gallery image from Steam and return its image content via MCP (pass a trusted Steam CDN url from catalog_get_item's previewUrl/galleryUrls, or workshopId with 0-based imageIndex; check previewCount from catalog_get_item). Helpful for visually verifying skins, maps, or UI mods when titles/tags are unclear.";

const MAX_DISPLAY_NAME_CHARS: usize = 80;
const MAX_INSTRUCTIONS_CHARS: usize = 4000;
const MAX_TOOL_DESCRIPTION_CHARS: usize = 2000;
const MAX_REDIRECT_URI_BYTES: usize = 1024;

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
#[serde(default)]
pub struct McpConfig {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    pub allow_hybrid: bool,
    pub allow_images: bool,
    pub max_results: u32,
    pub max_page: u32,
    pub image_max_bytes: usize,
    #[serde(default, skip_serializing_if = "ToolDescriptionsConfig::is_empty")]
    pub tool_descriptions: ToolDescriptionsConfig,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            origin: None,
            server_name: None,
            instructions: None,
            allow_hybrid: true,
            allow_images: false,
            max_results: 20,
            max_page: 20,
            image_max_bytes: 2 * 1024 * 1024,
            tool_descriptions: ToolDescriptionsConfig::default(),
        }
    }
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

pub(super) fn validate_redirect_uri(raw: &str) -> Result<()> {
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
            && (url.scheme() == "https" || loopback(&url))
            && !url.query_pairs().any(|(key, _)| matches!(
                key.as_ref(),
                "code" | "state" | "iss" | "error" | "error_description"
            )),
        "invalid MCP client redirect URI"
    );
    Ok(())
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
            allow_hybrid: self.allow_hybrid,
            allow_images: self.allow_images,
            max_results: self.max_results,
            max_page: self.max_page,
            image_max_bytes: self.image_max_bytes,
        }
    }

    pub(crate) fn apply_admin_dto(&mut self, dto: &CatalogMcpConfigDto) -> Result<()> {
        let origin = dto
            .origin
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if dto.enabled && origin.is_none() {
            anyhow::bail!(
                "启用 MCP 前请填写有效的 HTTPS 源地址（例如 https://catalog.example.com）"
            );
        }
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
            (1..=100).contains(&dto.max_results),
            "单页最多条数必须在 1 至 100 之间"
        );
        ensure!(dto.max_page > 0, "最大翻页页码必须大于 0");
        ensure!(
            (1..=16 * 1024 * 1024).contains(&dto.image_max_bytes),
            "单张预览图大小上限必须在 1 B 至 16 MiB 之间"
        );

        let mut next = self.clone();
        next.enabled = dto.enabled;
        next.origin = origin;
        next.server_name = server_name;
        next.instructions = instructions;
        next.tool_descriptions = tool_descriptions;
        next.allow_hybrid = dto.allow_hybrid;
        next.allow_images = dto.allow_images;
        next.max_results = dto.max_results;
        next.max_page = dto.max_page;
        next.image_max_bytes = dto.image_max_bytes;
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
            (1..=100).contains(&self.max_results),
            "MCP max_results must be in 1..=100"
        );
        ensure!(self.max_page > 0, "MCP max_page must be positive");
        ensure!(
            (1..=16 * 1024 * 1024).contains(&self.image_max_bytes),
            "MCP image_max_bytes must be in 1..=16777216"
        );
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

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_config() -> McpConfig {
        McpConfig {
            enabled: true,
            origin: Some("https://catalog.example.com:8443/".to_owned()),
            server_name: Some("My Catalog".to_owned()),
            instructions: None,
            allow_hybrid: true,
            allow_images: true,
            max_results: 20,
            max_page: 20,
            image_max_bytes: 2 * 1024 * 1024,
            tool_descriptions: ToolDescriptionsConfig::default(),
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
    fn validate_rejects_invalid_origin_limits_and_redirect_uris() {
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

        let mut bad_limits = valid_config();
        bad_limits.max_results = 0;
        assert!(bad_limits.validate().is_err());
        bad_limits.max_results = 101;
        assert!(bad_limits.validate().is_err());
        bad_limits.max_results = 20;
        bad_limits.max_page = 0;
        assert!(bad_limits.validate().is_err());
        bad_limits.max_page = 20;
        bad_limits.image_max_bytes = 0;
        assert!(bad_limits.validate().is_err());
        bad_limits.image_max_bytes = 16 * 1024 * 1024 + 1;
        assert!(bad_limits.validate().is_err());
    }
}
