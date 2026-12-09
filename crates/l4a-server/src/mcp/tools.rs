use super::oauth::{OAuth, Principal};
use crate::{filter, hybrid_search::SearchExecutionMode, image_prep, ServerState};
use axum::http::request::Parts;
use base64::{engine::general_purpose::STANDARD, Engine};
use l4a_protocol::{
    SearchQuery, WorkshopFileType, WorkshopId, WorkshopItemRecord, WorkshopItemStatus,
};
use rmcp::{model::*, service::RequestContext, ErrorData, RoleServer, ServerHandler};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use std::{borrow::Cow, sync::Arc, time::Instant};
use tokio::sync::Semaphore;

const SEARCH: &str = "catalog_search";
const DETAIL: &str = "catalog_get_item";
const IMAGE: &str = "catalog_get_image";
const PREVIEW_LIMIT: usize = 16;

#[derive(Clone)]
pub(super) struct CatalogTools {
    server: ServerState,
    oauth: Arc<OAuth>,
    image_max_bytes: usize,
    image_slots: Arc<Semaphore>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SearchArgs {
    query: Option<String>,
    tag: Option<String>,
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
    workshop_id: String,
    #[serde(default)]
    image_index: usize,
}

fn definition(name: &str) -> Option<Tool> {
    let id = json!({"type":"string","pattern":"^[0-9]{1,20}$","description":"Steam Workshop ID"});
    let (name, description, schema) = match name {
        SEARCH => (SEARCH, "Search public Left 4 Dead 2 Workshop add-ons or collections. Results are paginated and calls count toward a shared quota.", json!({
            "type":"object","additionalProperties":false,"properties":{
                "query":{"type":"string","maxLength":512,"description":"Search text, exact #ID, or a Workshop link"},
                "tag":{"type":"string","maxLength":128},
                "fileType":{"enum":["item","collection"]},
                "language":{"type":"string","maxLength":32},
                "sort":{"enum":["relevance","trend","toprated","subscriptions","updated","newest","updated_asc","title"],"description":"Trend and toprated require Steam ranking. Hybrid search can append local matches ranked by subscriptions."},
                "page":{"type":"integer","minimum":1,"default":1},
                "pageSize":{"type":"integer","minimum":1,"default":10}
            }
        })),
        DETAIL => (DETAIL, "Read the public details of one Workshop add-on or collection.", json!({
            "type":"object","additionalProperties":false,"required":["workshopId"],"properties":{"workshopId":id}
        })),
        IMAGE => (IMAGE, "Return one preview from an indexed public Workshop item. Index zero selects the first available preview.", json!({
            "type":"object","additionalProperties":false,"required":["workshopId"],"properties":{
                "workshopId":id,"imageIndex":{"type":"integer","minimum":0,"maximum":PREVIEW_LIMIT-1,"default":0}
            }
        })),
        _ => return None,
    };
    Some(
        Tool::new(name, description, schema.as_object().unwrap().clone())
            .with_annotations(ToolAnnotations::new().read_only(true)),
    )
}

fn principal(context: &RequestContext<RoleServer>) -> Result<&Principal, ErrorData> {
    context
        .extensions
        .get::<Parts>()
        .and_then(|parts| parts.extensions.get::<Principal>())
        .ok_or_else(|| ErrorData::internal_error("Missing OAuth request context", None))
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

fn summary(item: &WorkshopItemRecord) -> Value {
    json!({
        "workshopId": item.workshop_id,
        "title": shorten(&item.title, 256),
        "fileType": item.file_type,
        "workshopUrl": format!("https://steamcommunity.com/sharedfiles/filedetails/?id={}", item.workshop_id),
        "tags": item.tags.iter().take(20).map(|tag| shorten(tag, 128)).collect::<Vec<_>>(),
        "timeUpdated": item.time_updated,
        "subscriptions": item.subscriptions
    })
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
    pub fn new(server: ServerState, oauth: Arc<OAuth>, image_max_bytes: usize) -> Self {
        Self {
            server,
            oauth,
            image_max_bytes,
            image_slots: Arc::new(Semaphore::new(4)),
        }
    }

    fn charge(&self, principal: &Principal, tool: &str) -> Result<(), CallToolResult> {
        self.oauth.charge(principal).map_err(|seconds| {
            tracing::info!(tool, retry_after_seconds = seconds, "MCP quota exhausted");
            CallToolResult::structured_error(json!({
                "code":"rate_limit_exceeded","message":"Wait for the shared Catalog tool quota to reset.",
                "retryAfterSeconds":seconds
            }))
        })
    }

    async fn search(&self, args: SearchArgs, principal: &Principal) -> CallToolResult {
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
        if page == 0
            || page > principal.policy.max_page
            || size == 0
            || !valid_sort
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
        let direct_exact = args
            .query
            .as_deref()
            .and_then(crate::search::parse_query)
            .is_some_and(|parsed| {
                parsed.exact_workshop_id.is_some()
                    && (parsed.numeric_prefix.is_none() || parsed.raw_trimmed.starts_with('#'))
            });
        let requires_steam_ranking =
            !direct_exact && matches!(args.sort.as_deref(), Some("trend" | "toprated"));
        if requires_steam_ranking
            && (!principal.policy.allow_hybrid
                || !self.server.config_store.get().search.enable_hybrid_search)
        {
            return steam_ranking_unavailable();
        }
        if let Err(error) = self.charge(principal, SEARCH) {
            return error;
        }
        let query = SearchQuery {
            query: args.query,
            tag: args.tag,
            file_type: args.file_type,
            language: args.language,
            sort: args.sort,
            page,
            page_size: size.min(principal.policy.max_results),
            status: Some(WorkshopItemStatus::Active),
            ..Default::default()
        };
        let Ok(result) = self
            .server
            .search
            .search_with_policy(&query, None, principal.policy.allow_hybrid)
            .await
        else {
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
            "items":response.items.iter().map(summary).collect::<Vec<_>>(),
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
        let output = self
            .server
            .search
            .search_with_policy(&query, None, hybrid)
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

    async fn detail(&self, args: DetailArgs, principal: &Principal) -> CallToolResult {
        let Some(id) = workshop_id(&args.workshop_id) else {
            return tool_error(
                "invalid_arguments",
                "Specify a positive Workshop ID as a decimal string.",
            );
        };
        if let Err(error) = self.charge(principal, DETAIL) {
            return error;
        }
        let mut item = match self.exact(id, false).await {
            Ok(item) => item,
            Err(error) => return error,
        };
        // catalog_get_image only serves locally indexed items, so unindexed hybrid hits report 0.
        let preview_count = if principal.policy.allow_images {
            item.as_ref().map_or(0, |item| {
                filter::collect_item_preview_urls(item, PREVIEW_LIMIT, false).len()
            })
        } else {
            0
        };
        if item.is_none() && principal.policy.allow_hybrid {
            item = match self.exact(id, true).await {
                Ok(item) => item,
                Err(error) => return error,
            };
        }
        let Some(item) = item else {
            return tool_error("not_found", "No public Workshop entry found for this ID.");
        };
        let mut result = summary(&item);
        result["description"] = json!(item
            .description
            .as_deref()
            .map(|value| shorten(value, 4000)));
        result["creatorName"] = json!(item
            .creator_name
            .as_deref()
            .map(|value| shorten(value, 256)));
        if principal.policy.allow_images {
            result["previewCount"] = json!(preview_count);
        }
        CallToolResult::structured(result)
    }

    async fn image(&self, args: ImageArgs, principal: &Principal) -> CallToolResult {
        let Some(id) = workshop_id(&args.workshop_id).filter(|_| args.image_index < PREVIEW_LIMIT)
        else {
            return tool_error(
                "invalid_arguments",
                "Specify a positive Workshop ID and an imageIndex from 0 to 15.",
            );
        };
        let Ok(_slot) = self.image_slots.try_acquire() else {
            return tool_error("image_busy", "Image downloads are busy. Try again later.");
        };
        if let Err(error) = self.charge(principal, IMAGE) {
            return error;
        }
        let item = match self.exact(id, false).await {
            Ok(Some(item)) => item,
            Ok(None) => {
                return tool_error("not_found", "No public Workshop entry found for this ID.")
            }
            Err(error) => return error,
        };
        let Some(url) = filter::collect_item_preview_urls(&item, PREVIEW_LIMIT, false)
            .into_iter()
            .nth(args.image_index)
        else {
            return tool_error(
                "image_not_found",
                "There is no approved image at this index.",
            );
        };
        let bytes = match self
            .server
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
        Cow::Borrowed(&[ProtocolVersion::V_2026_07_28, ProtocolVersion::V_2025_11_25])
    }

    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(
            Implementation::new("left4addons-catalog", env!("CARGO_PKG_VERSION")),
        )
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        definition(name)
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let principal = principal(&context)?;
        let tools = [SEARCH, DETAIL, IMAGE]
            .into_iter()
            .filter(|name| *name != IMAGE || principal.policy.allow_images)
            .filter_map(definition)
            .collect();
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let principal = principal(&context)?;
        let tool = request.name.as_ref();
        let started = Instant::now();
        let result = match tool {
            SEARCH => match arguments(request.arguments) {
                Ok(args) => self.search(args, principal).await,
                Err(error) => error,
            },
            DETAIL => match arguments(request.arguments) {
                Ok(args) => self.detail(args, principal).await,
                Err(error) => error,
            },
            IMAGE if principal.policy.allow_images => match arguments(request.arguments) {
                Ok(args) => self.image(args, principal).await,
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
}
