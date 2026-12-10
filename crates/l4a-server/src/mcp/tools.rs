use super::{
    config::EffectiveToolSpec,
    oauth::{ChargeError, Principal},
    ActiveMcp, McpRequestAuth,
};
use crate::{
    config::CatalogConfigStore,
    filter::{self, CatalogFilterService},
    hybrid_search::{HybridSearchService, SearchExecutionMode, SearchPolicy},
    image_prep,
};
use axum::http::request::Parts;
use base64::{engine::general_purpose::STANDARD, Engine};
use l4a_protocol::{
    SearchQuery, WorkshopFileType, WorkshopId, WorkshopItemRecord, WorkshopItemStatus,
};
use rmcp::{model::*, service::RequestContext, ErrorData, RoleServer, ServerHandler};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use std::{borrow::Cow, sync::Arc, time::Instant};

const SEARCH: &str = "catalog_search";
const DETAIL: &str = "catalog_get_item";
const IMAGE: &str = "catalog_get_image";
const PREVIEW_LIMIT: usize = 16;
const GALLERY_LIMIT: usize = 32;
const MAX_IMAGE_URL_LEN: usize = 2048;

#[derive(Clone)]
pub(super) struct CatalogTools {
    config_store: Arc<CatalogConfigStore>,
    search: Arc<HybridSearchService>,
    filter: Arc<CatalogFilterService>,
    origin: String,
    image_max_bytes: usize,
    server_name: String,
    tool_spec: EffectiveToolSpec,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SearchArgs {
    query: Option<String>,
    tag: Option<String>,
    search_target: Option<String>,
    file_type: Option<WorkshopFileType>,
    language: Option<String>,
    sort: Option<String>,
    page: Option<u32>,
    page_size: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DetailArgs {
    workshop_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ImageArgs {
    workshop_id: Option<String>,
    image_index: Option<usize>,
    url: Option<String>,
}

fn definition(name: &str, spec: &EffectiveToolSpec) -> Option<Tool> {
    let id = json!({"type":"string","pattern":"^[0-9]{1,20}$","description":"Steam Workshop ID"});
    let (name, description, schema) = match name {
        SEARCH => (
            SEARCH,
            spec.search_description.as_str(),
            json!({
                "type":"object","additionalProperties":false,"properties":{
                    "query":{"type":"string","maxLength":512,"description":"Specific search keywords (English or Chinese), exact #ID, or a Workshop link. Strongly preferred over empty browsing or tag-only filtering."},
                    "tag":{"type":"string","maxLength":128,"description":"Optional exact English Steam Workshop tag (e.g. Campaigns, Weapons, Survivors, Infected, Items, Sounds, Scripts, UI, Models, Textures, Miscellaneous, Co-op, Versus, Survival, Realism, Mutations, or a specific survivor/weapon/infected name). Warning: authors frequently spam or omit tags; prefer query keywords."},
                    "searchTarget":{"enum":["all","title","description"],"description":"Fields to match query against (default: all). Use 'title' to look up a specific mod name without description noise."},
                    "fileType":{"enum":["item","collection"],"description":"Filter by single add-on ('item') or player-curated collection ('collection'). Collections are great for discovering themed mod lists beyond noisy tags."},
                    "language":{"type":"string","maxLength":32,"description":"Optional Steam search language when hybrid search is enabled (e.g. english, schinese, tchinese)."},
                    "sort":{"enum":["relevance","trend","toprated","subscriptions","updated","newest","updated_asc","title"],"description":"Sorting order. Note: empty query with relevance falls back to subscriptions (dominated by 2013-2017 classics and multi-part uploads). Trend and toprated require Steam ranking."},
                    "page":{"type":"integer","minimum":1,"default":1,"description":"Page number starting at 1. Use deeper pages (page > 2) when browsing beyond all-time classics."},
                    "pageSize":{"type":"integer","minimum":1,"default":10}
                }
            }),
        ),
        DETAIL => (
            DETAIL,
            spec.detail_description.as_str(),
            json!({
                "type":"object","additionalProperties":false,"required":["workshopId"],"properties":{"workshopId":id}
            }),
        ),
        IMAGE => (
            IMAGE,
            spec.image_description.as_str(),
            json!({
                "type":"object","additionalProperties":false,"properties":{
                    "workshopId":{"type":"string","pattern":"^[0-9]{1,20}$","description":"Steam Workshop ID (provide either url or workshopId)."},
                    "imageIndex":{"type":"integer","minimum":0,"maximum":PREVIEW_LIMIT-1,"default":0,"description":"0-based image index when fetching by workshopId (0 is previewUrl when present, followed by galleryUrls)."},
                    "url":{"type":"string","maxLength":MAX_IMAGE_URL_LEN,"description":"Trusted Steam CDN image URL (for example previewUrl or an entry from galleryUrls returned by catalog_get_item)."}
                }
            }),
        ),
        _ => return None,
    };
    Some(
        Tool::new(
            name,
            description.to_owned(),
            schema.as_object().unwrap().clone(),
        )
        .with_annotations(ToolAnnotations::new().read_only(true)),
    )
}

struct ToolAuthorization<'a> {
    request_auth: &'a McpRequestAuth,
    active: Arc<ActiveMcp>,
    principal: Principal,
}

fn arguments<T: DeserializeOwned>(args: Option<JsonObject>) -> Result<T, CallToolResult> {
    serde_json::from_value(Value::Object(args.unwrap_or_default()))
        .map_err(|_| tool_error("invalid_arguments", "Check the tool's input schema."))
}

fn workshop_id(raw: &str) -> Option<WorkshopId> {
    if raw.len() > 20 || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse().ok()
}

fn tool_error(code: &str, message: &str) -> CallToolResult {
    CallToolResult::structured_error(json!({"code":code,"message":message}))
}

fn steam_ranking_unavailable() -> CallToolResult {
    tool_error(
        "sort_unavailable",
        "This sort requires Steam ranking. Try again later or use subscriptions.",
    )
}

fn shorten(value: &str, limit: usize) -> &str {
    &value[..value
        .char_indices()
        .nth(limit)
        .map_or(value.len(), |(end, _)| end)]
}

fn is_steam_bbcode_tag(tag_body: &str) -> bool {
    let trimmed = tag_body.trim();
    let name = trimmed.strip_prefix('/').unwrap_or(trimmed);
    let name = name.split('=').next().unwrap_or(name);
    matches!(
        name.to_ascii_lowercase().as_str(),
        "b" | "i"
            | "u"
            | "s"
            | "strike"
            | "h1"
            | "h2"
            | "h3"
            | "url"
            | "img"
            | "list"
            | "olist"
            | "*"
            | "quote"
            | "code"
            | "spoiler"
            | "noparse"
            | "table"
            | "tr"
            | "th"
            | "td"
            | "hr"
            | "previewyoutube"
    )
}

fn description_snippet(raw: Option<&str>, limit: usize) -> Option<String> {
    if limit == 0 {
        return None;
    }
    let raw = raw?;
    let mut collapsed = String::with_capacity(limit.saturating_mul(2).min(raw.len()));
    let mut count = 0usize;
    let mut truncated = false;
    let mut pending_space = false;

    let push_slice = |slice: &str,
                      collapsed: &mut String,
                      count: &mut usize,
                      pending_space: &mut bool,
                      truncated: &mut bool|
     -> bool {
        for ch in slice.chars() {
            if ch.is_whitespace() || ch.is_control() {
                if *count > 0 {
                    *pending_space = true;
                }
            } else {
                let needed = usize::from(*pending_space) + 1;
                if *count + needed > limit {
                    *truncated = true;
                    return true;
                }
                if *pending_space {
                    collapsed.push(' ');
                    *count += 1;
                    *pending_space = false;
                }
                collapsed.push(ch);
                *count += 1;
            }
        }
        false
    };

    let mut rest = raw;
    while !rest.is_empty() {
        let Some(open) = rest.find('[') else {
            push_slice(
                rest,
                &mut collapsed,
                &mut count,
                &mut pending_space,
                &mut truncated,
            );
            break;
        };
        if push_slice(
            &rest[..open],
            &mut collapsed,
            &mut count,
            &mut pending_space,
            &mut truncated,
        ) {
            break;
        }
        let after_open = &rest[open + 1..];
        if let Some(close) = after_open
            .as_bytes()
            .iter()
            .take(161)
            .position(|&b| b == b']')
        {
            let inside = &after_open[..close];
            if is_steam_bbcode_tag(inside) {
                if count > 0 {
                    pending_space = true;
                }
                rest = &after_open[close + 1..];
                continue;
            }
        }
        if push_slice(
            "[",
            &mut collapsed,
            &mut count,
            &mut pending_space,
            &mut truncated,
        ) {
            break;
        }
        rest = after_open;
    }

    if collapsed.is_empty() {
        return None;
    }
    if truncated {
        collapsed.push('…');
    }
    Some(collapsed)
}

fn summary(item: &WorkshopItemRecord, include_snippet: bool) -> Value {
    let mut obj = json!({
        "workshopId": item.workshop_id,
        "title": shorten(&item.title, 256),
        "fileType": item.file_type,
        "workshopUrl": format!("https://steamcommunity.com/sharedfiles/filedetails/?id={}", item.workshop_id),
        "tags": item.tags.iter().take(20).map(|tag| shorten(tag, 128)).collect::<Vec<_>>(),
        "timeUpdated": item.time_updated,
        "subscriptions": item.subscriptions
    });
    if let Some(created) = item.time_created {
        obj["timeCreated"] = json!(created);
    }
    if let Some(size) = item.file_size {
        obj["fileSize"] = json!(size);
    }
    if let Some(favorites) = item.favorites {
        obj["favorites"] = json!(favorites);
    }
    if include_snippet {
        if let Some(snippet) = description_snippet(item.description.as_deref(), 220) {
            obj["descriptionSnippet"] = json!(snippet);
        }
    }
    if !item.dependencies.is_empty() {
        obj["dependencyCount"] = json!(item.dependencies.len());
    }
    if !item.collection_children.is_empty() {
        obj["collectionChildCount"] = json!(item.collection_children.len());
    }
    obj
}

fn item_image_urls(
    item: &WorkshopItemRecord,
    gallery_limit: usize,
    allow_loopback: bool,
) -> (Option<String>, Vec<String>) {
    let mut seen = std::collections::HashSet::new();
    let preview_url = item
        .preview_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|raw| filter::validate_allowed_image_url(raw, allow_loopback).ok())
        .map(|valid| {
            let url = valid.to_string();
            seen.insert(url.clone());
            url
        });

    let mut gallery_urls = Vec::new();
    if gallery_limit > 0 {
        for raw in item
            .previews
            .iter()
            .filter(|p| p.preview_type == 0)
            .filter_map(|p| p.url.as_deref())
        {
            if gallery_urls.len() >= gallery_limit {
                break;
            }
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(valid) = filter::validate_allowed_image_url(trimmed, allow_loopback) {
                let url = valid.to_string();
                if seen.insert(url.clone()) {
                    gallery_urls.push(url);
                }
            }
        }
    }
    (preview_url, gallery_urls)
}

#[derive(Debug, PartialEq, Eq)]
enum ImageTarget {
    DirectUrl(url::Url),
    ByWorkshopId { id: WorkshopId, index: usize },
}

fn parse_image_target(
    args: &ImageArgs,
    allow_loopback: bool,
) -> Result<ImageTarget, CallToolResult> {
    let invalid = || {
        tool_error(
            "invalid_arguments",
            "Specify a trusted Steam CDN image URL, or a positive Workshop ID and an imageIndex from 0 to 15.",
        )
    };
    match args.url.as_deref() {
        Some(raw_url) => {
            let trimmed = raw_url.trim();
            if trimmed.is_empty()
                || trimmed.len() > MAX_IMAGE_URL_LEN
                || args.image_index.is_some_and(|idx| idx != 0)
                || args
                    .workshop_id
                    .as_deref()
                    .is_some_and(|raw_id| workshop_id(raw_id).is_none())
            {
                return Err(invalid());
            }
            let parsed = filter::validate_allowed_image_url(trimmed, allow_loopback)
                .map_err(|_| invalid())?;
            Ok(ImageTarget::DirectUrl(parsed))
        }
        None => {
            let id = args
                .workshop_id
                .as_deref()
                .and_then(workshop_id)
                .ok_or_else(invalid)?;
            let index = args.image_index.unwrap_or(0);
            if index >= PREVIEW_LIMIT {
                return Err(invalid());
            }
            Ok(ImageTarget::ByWorkshopId { id, index })
        }
    }
}

fn preview_mime(bytes: &[u8]) -> Option<&'static str> {
    let (width, height, format) = image_prep::sniff_image_dimensions(bytes).ok()?;
    if width == 0 || height == 0 || image_prep::fit_within_filter_limits(width, height).is_some() {
        return None;
    }
    match format {
        image::ImageFormat::Png => Some("image/png"),
        image::ImageFormat::Jpeg => Some("image/jpeg"),
        image::ImageFormat::Gif => Some("image/gif"),
        image::ImageFormat::WebP => Some("image/webp"),
        _ => None,
    }
}

impl CatalogTools {
    pub fn new(
        config_store: Arc<CatalogConfigStore>,
        search: Arc<HybridSearchService>,
        filter: Arc<CatalogFilterService>,
        origin: String,
        image_max_bytes: usize,
        server_name: String,
        tool_spec: EffectiveToolSpec,
    ) -> Self {
        Self {
            config_store,
            search,
            filter,
            origin,
            image_max_bytes,
            server_name,
            tool_spec,
        }
    }

    async fn authorize<'a>(
        &self,
        context: &'a RequestContext<RoleServer>,
    ) -> Result<ToolAuthorization<'a>, ErrorData> {
        let request_auth = context
            .extensions
            .get::<Parts>()
            .and_then(|parts| parts.extensions.get::<McpRequestAuth>())
            .ok_or_else(|| ErrorData::internal_error("Missing OAuth request context", None))?;

        // The transport may have waited for the request body while authorization changed.
        let slot = request_auth.mcp.slot.read().await;
        slot.active
            .as_ref()
            .filter(|active| active.oauth.origin == self.origin)
            .and_then(|active| {
                let principal = active.oauth.authenticate(&request_auth.credential)?;
                Some(ToolAuthorization {
                    request_auth,
                    active: Arc::clone(active),
                    principal,
                })
            })
            .ok_or_else(|| {
                ErrorData::new(
                    ErrorCode(-32001),
                    "MCP credential is no longer authorized",
                    None,
                )
            })
    }

    async fn charge(auth: &ToolAuthorization<'_>, tool: &str) -> Result<(), CallToolResult> {
        let slot = auth.request_auth.mcp.slot.read().await;
        if !slot
            .active
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, &auth.active))
        {
            return Err(tool_error(
                "configuration_changed",
                "MCP configuration changed. Retry the call.",
            ));
        }
        match auth
            .active
            .oauth
            .charge(&auth.request_auth.credential, &auth.principal)
        {
            Ok(()) => Ok(()),
            Err(ChargeError::Unauthorized) => Err(tool_error(
                "invalid_token",
                "MCP credential is no longer authorized.",
            )),
            Err(ChargeError::QuotaExceeded(seconds)) => {
                tracing::info!(tool, retry_after_seconds = seconds, "MCP quota exhausted");
                Err(CallToolResult::structured_error(json!({
                    "code":"rate_limit_exceeded","message":"Wait for the shared Catalog tool quota to reset.",
                    "retryAfterSeconds":seconds
                })))
            }
        }
    }

    async fn search(&self, args: SearchArgs, auth: &ToolAuthorization<'_>) -> CallToolResult {
        let principal = &auth.principal;
        let page = args.page.unwrap_or(1);
        let size = args.page_size.unwrap_or(10);
        let valid_sort = args.sort.as_deref().is_none_or(|sort| {
            matches!(
                sort,
                "relevance"
                    | "trend"
                    | "toprated"
                    | "subscriptions"
                    | "updated"
                    | "newest"
                    | "updated_asc"
                    | "title"
            )
        });
        let valid_search_target = args
            .search_target
            .as_deref()
            .is_none_or(|target| matches!(target, "all" | "title" | "description"));
        if page == 0
            || page > principal.policy.max_page
            || size == 0
            || !valid_sort
            || !valid_search_target
            || args.query.as_ref().is_some_and(|q| q.chars().count() > 512)
            || args
                .tag
                .as_ref()
                .is_some_and(|tag| tag.chars().count() > 128)
            || args
                .language
                .as_ref()
                .is_some_and(|lang| lang.chars().count() > 32)
        {
            return tool_error(
                "invalid_arguments",
                "Check search filters, input lengths and the configured page limit.",
            );
        }
        let allows_hash_exact = matches!(args.search_target.as_deref(), None | Some("all"));
        let direct_exact = args
            .query
            .as_deref()
            .and_then(crate::search::parse_query)
            .is_some_and(|parsed| {
                parsed.exact_workshop_id.is_some()
                    && (parsed.numeric_prefix.is_none()
                        || (allows_hash_exact && parsed.raw_trimmed.starts_with('#')))
            });
        let requires_steam_ranking =
            !direct_exact && matches!(args.sort.as_deref(), Some("trend" | "toprated"));
        if requires_steam_ranking
            && (!principal.policy.allow_hybrid
                || !self.config_store.get().search.enable_hybrid_search)
        {
            return steam_ranking_unavailable();
        }
        if let Err(error) = Self::charge(auth, SEARCH).await {
            return error;
        }
        let query = SearchQuery {
            query: args.query,
            tag: args.tag,
            search_target: args.search_target,
            file_type: args.file_type,
            language: args.language,
            sort: args.sort,
            page,
            page_size: size.min(principal.policy.max_results),
            status: Some(WorkshopItemStatus::Active),
        };
        let policy = if requires_steam_ranking {
            SearchPolicy::SteamRanked
        } else if principal.policy.allow_hybrid {
            SearchPolicy::Hybrid
        } else {
            SearchPolicy::LocalOnly
        };
        let Ok(result) = self.search.search_with_policy(&query, None, policy).await else {
            return tool_error(
                "search_unavailable",
                "Catalog search is unavailable. Try again later.",
            );
        };
        let empty_steam_result =
            result.mode == SearchExecutionMode::Hybrid && result.response.total == 0;
        if requires_steam_ranking && !result.steam_ranked && !empty_steam_result {
            return steam_ranking_unavailable();
        }
        let mode = result.mode.as_header_value();
        tracing::debug!(tool = SEARCH, mode, "MCP search completed");
        let response = result.response;
        let has_more = page < principal.policy.max_page
            && u64::from(page) * u64::from(response.page_size) < response.total;
        CallToolResult::structured(json!({
            "items":response.items.iter().map(|item| summary(item, true)).collect::<Vec<_>>(),
            "page":response.page,"pageSize":response.page_size,"total":response.total,
            "hasMore":has_more,"mode":mode
        }))
    }

    async fn exact(
        &self,
        id: WorkshopId,
        hybrid: bool,
    ) -> Result<Option<WorkshopItemRecord>, CallToolResult> {
        let query = SearchQuery {
            query: Some(format!("#{id}")),
            page_size: 1,
            status: Some(WorkshopItemStatus::Active),
            ..Default::default()
        };
        let policy = if hybrid {
            SearchPolicy::Hybrid
        } else {
            SearchPolicy::LocalOnly
        };
        let output = self
            .search
            .search_with_policy(&query, None, policy)
            .await
            .map_err(|_| tool_error("lookup_unavailable", "Catalog lookup is unavailable."))?;
        tracing::debug!(
            mode = output.mode.as_header_value(),
            "MCP Workshop ID lookup completed"
        );
        Ok(output
            .response
            .items
            .into_iter()
            .find(|item| item.workshop_id == id))
    }

    async fn detail(&self, args: DetailArgs, auth: &ToolAuthorization<'_>) -> CallToolResult {
        let principal = &auth.principal;
        let Some(id) = workshop_id(&args.workshop_id) else {
            return tool_error(
                "invalid_arguments",
                "Specify a positive Workshop ID as a decimal string.",
            );
        };
        if let Err(error) = Self::charge(auth, DETAIL).await {
            return error;
        }
        let item = match self.exact(id, principal.policy.allow_hybrid).await {
            Ok(Some(item)) => item,
            Ok(None) => {
                return tool_error("not_found", "No public Workshop entry found for this ID.");
            }
            Err(error) => return error,
        };
        let allow_loopback = self.filter.allow_loopback_image_urls();
        let (preview_url, gallery_urls) = item_image_urls(&item, GALLERY_LIMIT, allow_loopback);
        let preview_count =
            (usize::from(preview_url.is_some()) + gallery_urls.len()).min(PREVIEW_LIMIT);

        let mut result = summary(&item, false);
        result["description"] = json!(item
            .description
            .as_deref()
            .map(|value| shorten(value, 4000)));
        result["creatorName"] = json!(item
            .creator_name
            .as_deref()
            .map(|value| shorten(value, 256)));
        result["previewUrl"] = json!(preview_url);
        result["galleryUrls"] = json!(gallery_urls);
        if !item.dependencies.is_empty() {
            result["dependencies"] = json!(item
                .dependencies
                .iter()
                .take(64)
                .map(|dep| {
                    let mut d = json!({
                        "workshopId": dep.workshop_id,
                        "required": dep.required,
                    });
                    if let Some(title) = dep.title.as_deref() {
                        d["title"] = json!(shorten(title, 160));
                    }
                    d
                })
                .collect::<Vec<_>>());
        }
        if !item.collection_children.is_empty() {
            result["collectionChildren"] = json!(item
                .collection_children
                .iter()
                .take(100)
                .copied()
                .collect::<Vec<_>>());
        }
        if principal.policy.allow_images {
            result["previewCount"] = json!(preview_count);
        }
        CallToolResult::structured(result)
    }

    async fn image(&self, args: ImageArgs, auth: &ToolAuthorization<'_>) -> CallToolResult {
        let allow_loopback = self.filter.allow_loopback_image_urls();
        let target = match parse_image_target(&args, allow_loopback) {
            Ok(target) => target,
            Err(error) => return error,
        };
        let Ok(_slot) = auth.request_auth.mcp.image_slots.try_acquire() else {
            return tool_error("image_busy", "Image downloads are busy. Try again later.");
        };
        if let Err(error) = Self::charge(auth, IMAGE).await {
            return error;
        }
        let url = match target {
            ImageTarget::DirectUrl(url) => url,
            ImageTarget::ByWorkshopId { id, index } => {
                let item = match self.exact(id, auth.principal.policy.allow_hybrid).await {
                    Ok(Some(item)) => item,
                    Ok(None) => {
                        return tool_error(
                            "not_found",
                            "No public Workshop entry found for this ID.",
                        )
                    }
                    Err(error) => return error,
                };
                let Some(url) =
                    filter::collect_item_preview_urls(&item, PREVIEW_LIMIT, allow_loopback)
                        .into_iter()
                        .nth(index)
                else {
                    return tool_error(
                        "image_not_found",
                        "There is no approved image at this index.",
                    );
                };
                url
            }
        };
        let bytes = match self
            .filter
            .download_mcp_preview(&url, self.image_max_bytes)
            .await
        {
            Ok(bytes) => bytes,
            Err(_) => {
                return tool_error(
                    "image_unavailable",
                    "Unable to download the preview within the configured limits.",
                )
            }
        };
        let Some(mime) = preview_mime(&bytes) else {
            return tool_error(
                "invalid_image",
                "The preview has an unsupported format or dimensions.",
            );
        };
        CallToolResult::success(vec![ContentBlock::image(STANDARD.encode(bytes), mime)])
    }
}

impl ServerHandler for CatalogTools {
    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Borrowed(&[
            ProtocolVersion::V_2026_07_28,
            ProtocolVersion::V_2025_11_25,
            ProtocolVersion::V_2025_06_18,
        ])
    }

    fn get_info(&self) -> ServerConfig {
        let mut info = Implementation::new("left4addons-catalog", env!("CARGO_PKG_VERSION"));
        info.title = Some(self.server_name.clone());
        info.description =
            Some("Left 4 Dead 2 Steam Workshop Catalog read-only MCP server.".into());
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(info)
            .with_instructions(self.tool_spec.instructions.clone())
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        definition(name, &self.tool_spec)
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let auth = self.authorize(&context).await?;
        let tools = [SEARCH, DETAIL, IMAGE]
            .into_iter()
            .filter(|name| *name != IMAGE || auth.principal.policy.allow_images)
            .filter_map(|name| definition(name, &auth.active.tools.tool_spec))
            .collect();
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let auth = self.authorize(&context).await?;
        let tool = request.name.as_ref();
        let started = Instant::now();
        let result = match tool {
            SEARCH => match arguments(request.arguments) {
                Ok(args) => auth.active.tools.search(args, &auth).await,
                Err(error) => error,
            },
            DETAIL => match arguments(request.arguments) {
                Ok(args) => auth.active.tools.detail(args, &auth).await,
                Err(error) => error,
            },
            IMAGE if auth.principal.policy.allow_images => match arguments(request.arguments) {
                Ok(args) => auth.active.tools.image(args, &auth).await,
                Err(error) => error,
            },
            _ => return Err(ErrorData::invalid_params("Unknown Catalog tool", None)),
        };
        tracing::info!(
            tool,
            elapsed_ms = started.elapsed().as_millis(),
            failed = result.is_error.unwrap_or(false),
            "MCP tool completed"
        );
        Ok(result.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_mime_comes_from_a_bounded_image_header() {
        let mut gif = b"GIF89a\x01\x00\x01\x00".to_vec();
        assert_eq!(preview_mime(&gif), Some("image/gif"));
        gif[6..8].copy_from_slice(&5000u16.to_le_bytes());
        assert_eq!(preview_mime(&gif), None);
        assert_eq!(preview_mime(b"<html>Not an image</html>"), None);
    }

    #[test]
    fn description_snippet_strips_steam_bbcode_and_preserves_plain_brackets() {
        let raw = "[h1][2025] Urban Remake[/h1]\n[b]5-map campaign[/b] with [url=https://example.com]custom finale[/url] and [CN] subtitle.";
        let snippet = description_snippet(Some(raw), 200).unwrap();
        assert_eq!(
            snippet,
            "[2025] Urban Remake 5-map campaign with custom finale and [CN] subtitle."
        );
        let short = description_snippet(Some(raw), 19).unwrap();
        assert_eq!(short, "[2025] Urban Remake…");
        assert_eq!(description_snippet(Some("   [b][/b]\n\t"), 200), None);
        // Exact limit followed by closing BBCode tag must not emit a false ellipsis.
        assert_eq!(
            description_snippet(Some("[b]hello[/b]  "), 5).as_deref(),
            Some("hello")
        );
        // Multi-byte UTF-8 and pathological brackets stay bounded and exact.
        assert_eq!(
            description_snippet(Some("[h1]求生之路二[/h1] 战役"), 5).as_deref(),
            Some("求生之路二…")
        );
        let pathological = "[".repeat(10_000);
        assert_eq!(
            description_snippet(Some(&pathological), 10).as_deref(),
            Some("[[[[[[[[[[…")
        );
    }

    #[test]
    fn item_image_urls_filters_untrusted_hosts_upgrades_https_and_deduplicates_gallery() {
        let item: WorkshopItemRecord = serde_json::from_value(json!({
            "workshopId": "5123457",
            "title": "Gallery fixture",
            "status": "active",
            "source": "steam_kit",
            "previewUrl": "http://images.steamusercontent.com/ugc/100/COVER/",
            "previews": [
                {"url": "https://images.steamusercontent.com/ugc/100/COVER/", "previewType": 0},
                {"url": "http://images.steamusercontent.com/ugc/101/SHOT1/", "previewType": 0},
                {"url": "https://images.steamusercontent.com/ugc/101/SHOT1/", "previewType": 0},
                {"url": "https://images.steamusercontent.com/ugc/102/VIDEO_THUMB/", "youtubeVideoId": "abc", "previewType": 1},
                {"url": "https://evil.example/ssrf.png", "previewType": 0},
                {"url": "https://steamuserimages-a.akamaihd.net/ugc/103/SHOT2.jpg", "previewType": 0}
            ],
            "fetchedAt": "2026-01-01T00:00:00Z"
        }))
        .unwrap();

        let (preview, gallery) = item_image_urls(&item, GALLERY_LIMIT, false);
        assert_eq!(
            preview.as_deref(),
            Some("https://images.steamusercontent.com/ugc/100/COVER/")
        );
        assert_eq!(
            gallery,
            vec![
                "https://images.steamusercontent.com/ugc/101/SHOT1/",
                "https://steamuserimages-a.akamaihd.net/ugc/103/SHOT2.jpg",
            ]
        );

        let untrusted_cover: WorkshopItemRecord = serde_json::from_value(json!({
            "workshopId": "5123458",
            "title": "Untrusted cover",
            "status": "active",
            "source": "steam_kit",
            "previewUrl": "https://invalid.example/private.png",
            "fetchedAt": "2026-01-01T00:00:00Z"
        }))
        .unwrap();
        let (preview, gallery) = item_image_urls(&untrusted_cover, GALLERY_LIMIT, false);
        assert_eq!(preview, None);
        assert!(gallery.is_empty());
    }

    #[test]
    fn parse_image_target_accepts_workshop_id_or_trusted_steam_url() {
        assert_eq!(
            parse_image_target(
                &ImageArgs {
                    workshop_id: Some("42".into()),
                    image_index: None,
                    url: None,
                },
                false,
            )
            .unwrap(),
            ImageTarget::ByWorkshopId {
                id: WorkshopId(42),
                index: 0,
            }
        );
        assert_eq!(
            parse_image_target(
                &ImageArgs {
                    workshop_id: Some("42".into()),
                    image_index: Some(0),
                    url: Some("http://images.steamusercontent.com/ugc/42/ABC/".into()),
                },
                false,
            )
            .unwrap(),
            ImageTarget::DirectUrl(
                url::Url::parse("https://images.steamusercontent.com/ugc/42/ABC/").unwrap()
            )
        );
        for bad in [
            ImageArgs {
                workshop_id: None,
                image_index: None,
                url: None,
            },
            ImageArgs {
                workshop_id: None,
                image_index: None,
                url: Some("https://invalid.example/private.png".into()),
            },
            ImageArgs {
                workshop_id: Some("42".into()),
                image_index: Some(2),
                url: Some("https://images.steamusercontent.com/ugc/42/ABC/".into()),
            },
            ImageArgs {
                workshop_id: Some("not-a-number".into()),
                image_index: None,
                url: Some("https://images.steamusercontent.com/ugc/42/ABC/".into()),
            },
            ImageArgs {
                workshop_id: Some("42".into()),
                image_index: Some(PREVIEW_LIMIT),
                url: None,
            },
        ] {
            assert!(parse_image_target(&bad, false).is_err());
        }
    }
}
