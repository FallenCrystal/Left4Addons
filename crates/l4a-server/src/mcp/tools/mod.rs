mod format;
mod handlers;
mod schema;

use super::{config::EffectiveToolSpec, image::McpImageFetcher};
use crate::{config::CatalogConfigStore, search_service::CatalogSearchService};
use l4a_protocol::{SearchSource, WorkshopId};
use rmcp::{model::*, service::RequestContext, ErrorData, RoleServer, ServerHandler};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::{borrow::Cow, sync::Arc, time::Instant};
use tokio::sync::Semaphore;

pub(super) const SEARCH: &str = "catalog_search";
pub(super) const DETAIL: &str = "catalog_get_item";
pub(super) const IMAGE: &str = "catalog_get_image";
pub(super) const PREVIEW_LIMIT: usize = 16;
pub(super) const GALLERY_LIMIT: usize = 32;
pub(super) const MAX_IMAGE_URL_LEN: usize = 2048;

#[derive(Clone)]
pub(in crate::mcp) struct CatalogTools {
    config_store: Arc<CatalogConfigStore>,
    search: Arc<CatalogSearchService>,
    image_fetcher: Arc<McpImageFetcher>,
    image_slots: Arc<Semaphore>,
    allow_images: bool,
    max_results: u32,
    max_page: u32,
    image_max_bytes: usize,
    server_name: String,
    tool_spec: EffectiveToolSpec,
}

impl CatalogTools {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        config_store: Arc<CatalogConfigStore>,
        search: Arc<CatalogSearchService>,
        image_fetcher: Arc<McpImageFetcher>,
        image_slots: Arc<Semaphore>,
        allow_images: bool,
        max_results: u32,
        max_page: u32,
        image_max_bytes: usize,
        server_name: String,
        tool_spec: EffectiveToolSpec,
    ) -> Self {
        Self {
            config_store,
            search,
            image_fetcher,
            image_slots,
            allow_images,
            max_results,
            max_page,
            image_max_bytes,
            server_name,
            tool_spec,
        }
    }
}

fn arguments<T: DeserializeOwned>(args: Option<JsonObject>) -> Result<T, CallToolResult> {
    serde_json::from_value(Value::Object(args.unwrap_or_default()))
        .map_err(|_| tool_error("invalid_arguments", "Check the tool's input schema."))
}

pub(super) fn workshop_id(raw: &str) -> Option<WorkshopId> {
    (raw.len() <= 20 && raw.bytes().all(|b| b.is_ascii_digit()))
        .then(|| raw.parse().ok())
        .flatten()
}

pub(super) fn tool_error(code: &str, message: &str) -> CallToolResult {
    CallToolResult::structured_error(json!({"code":code,"message":message}))
}

pub(super) fn steam_ranking_unavailable(effective_source: SearchSource) -> CallToolResult {
    let message = if effective_source != SearchSource::Steam {
        "This sort requires Steam ranking. Pass source='steam' or use another sort such as 'subscriptions'."
    } else {
        "This sort requires Steam ranking. Try again later or use source='catalog' with 'subscriptions'."
    };
    tool_error("sort_unavailable", message)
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
        if name == IMAGE && !self.allow_images {
            return None;
        }
        schema::definition(name, &self.tool_spec)
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let tools = [SEARCH, DETAIL, IMAGE]
            .into_iter()
            .filter(|name| *name != IMAGE || self.allow_images)
            .filter_map(|name| schema::definition(name, &self.tool_spec))
            .collect();
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let tool = request.name.as_ref();
        let started = Instant::now();
        let result = match tool {
            SEARCH => match arguments(request.arguments) {
                Ok(args) => self.search(args).await,
                Err(error) => error,
            },
            DETAIL => match arguments(request.arguments) {
                Ok(args) => self.detail(args).await,
                Err(error) => error,
            },
            IMAGE if self.allow_images => match arguments(request.arguments) {
                Ok(args) => self.image(args).await,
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
