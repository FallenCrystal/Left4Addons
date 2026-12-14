use super::{
    format::{item_image_urls, shorten, summary},
    schema::{DetailArgs, ImageArgs, SearchArgs},
    steam_ranking_unavailable, tool_error, workshop_id, CatalogTools, GALLERY_LIMIT,
    MAX_IMAGE_URL_LEN, PREVIEW_LIMIT, SEARCH,
};
use crate::{
    mcp::image,
    search_service::{SearchExecutionMode, SearchServiceError},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use l4a_protocol::{SearchQuery, SearchSource, WorkshopId, WorkshopItemRecord, WorkshopItemStatus};
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::json;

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
            let parsed = image::validate_allowed_image_url(trimmed, allow_loopback)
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

impl CatalogTools {
    pub(super) async fn search(&self, args: SearchArgs) -> CallToolResult {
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
            || page > self.max_page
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
        let effective_source = args
            .source
            .unwrap_or_else(|| self.config_store.get().search.default_source);
        let requires_steam_ranking =
            !direct_exact && matches!(args.sort.as_deref(), Some("trend" | "toprated"));
        if requires_steam_ranking && effective_source != SearchSource::Steam {
            return steam_ranking_unavailable(effective_source);
        }
        let requires_catalog_sort =
            !direct_exact && matches!(args.sort.as_deref(), Some("updated_asc" | "title"));
        if requires_catalog_sort && args.source == Some(SearchSource::Steam) {
            return tool_error(
                "sort_unavailable",
                "This sort is only supported by the catalog search source.",
            );
        }
        let query = SearchQuery {
            query: args.query,
            tag: args.tag,
            search_target: args.search_target,
            file_type: args.file_type,
            language: args.language,
            sort: args.sort,
            page,
            page_size: size.min(self.max_results),
            status: Some(WorkshopItemStatus::Active),
            search_source: args.source,
        };
        let result = match self.search.search(&query, None).await {
            Ok(result) => result,
            Err(err) => {
                if let Some(service_err) = err
                    .chain()
                    .find_map(|cause| cause.downcast_ref::<SearchServiceError>())
                {
                    return match service_err {
                        SearchServiceError::UnsupportedForSource(_) => {
                            if requires_steam_ranking {
                                steam_ranking_unavailable(effective_source)
                            } else {
                                tool_error(
                                    "sort_unavailable",
                                    "This sort is not supported by the selected search source.",
                                )
                            }
                        }
                        SearchServiceError::SteamUnavailable(_) if requires_steam_ranking => {
                            steam_ranking_unavailable(effective_source)
                        }
                        SearchServiceError::SteamUnavailable(_) => tool_error(
                            "search_unavailable",
                            "Steam search is unavailable. Try again later or pass source='catalog'.",
                        ),
                    };
                }
                return tool_error(
                    "search_unavailable",
                    "Catalog search is unavailable. Try again later.",
                );
            }
        };
        let empty_steam_result =
            result.mode == SearchExecutionMode::Steam && result.response.total == 0;
        if requires_steam_ranking && !result.steam_ranked && !empty_steam_result {
            return steam_ranking_unavailable(effective_source);
        }
        let mode = result.mode.as_header_value();
        let source = result.mode.effective_source().as_str();
        tracing::debug!(tool = SEARCH, mode, source, "MCP search completed");
        let response = result.response;
        let has_more = page < self.max_page
            && u64::from(page) * u64::from(response.page_size) < response.total;
        CallToolResult::structured(json!({
            "items":response.items.iter().map(|item| summary(item, true)).collect::<Vec<_>>(),
            "page":response.page,"pageSize":response.page_size,"total":response.total,
            "hasMore":has_more,"source":source,"mode":mode
        }))
    }

    async fn exact(
        &self,
        id: WorkshopId,
        source: Option<SearchSource>,
    ) -> Result<Option<WorkshopItemRecord>, CallToolResult> {
        let query = SearchQuery {
            query: Some(format!("#{id}")),
            page_size: 1,
            status: Some(WorkshopItemStatus::Active),
            search_source: source,
            ..Default::default()
        };
        let output = self.search.search(&query, None).await.map_err(|err| {
            if err.chain().any(|cause| {
                matches!(
                    cause.downcast_ref::<SearchServiceError>(),
                    Some(SearchServiceError::SteamUnavailable(_))
                )
            }) {
                tool_error(
                    "lookup_unavailable",
                    "Steam lookup is unavailable. Try again later or pass source='catalog'.",
                )
            } else {
                tool_error("lookup_unavailable", "Catalog lookup is unavailable.")
            }
        })?;
        tracing::debug!(
            mode = output.mode.as_header_value(),
            source = output.mode.effective_source().as_str(),
            "MCP Workshop ID lookup completed"
        );
        Ok(output
            .response
            .items
            .into_iter()
            .find(|item| item.workshop_id == id))
    }

    pub(super) async fn detail(&self, args: DetailArgs) -> CallToolResult {
        let Some(id) = workshop_id(&args.workshop_id) else {
            return tool_error(
                "invalid_arguments",
                "Specify a positive Workshop ID as a decimal string.",
            );
        };
        let item = match self.exact(id, args.source).await {
            Ok(Some(item)) => item,
            Ok(None) => {
                return tool_error("not_found", "No public Workshop entry found for this ID.");
            }
            Err(error) => return error,
        };
        let allow_loopback = self.image_fetcher.allow_loopback();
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
        if self.allow_images {
            result["previewCount"] = json!(preview_count);
        }
        CallToolResult::structured(result)
    }

    pub(super) async fn image(&self, args: ImageArgs) -> CallToolResult {
        let allow_loopback = self.image_fetcher.allow_loopback();
        let target = match parse_image_target(&args, allow_loopback) {
            Ok(target) => target,
            Err(error) => return error,
        };
        let Ok(_slot) = self.image_slots.try_acquire() else {
            return tool_error("image_busy", "Image downloads are busy. Try again later.");
        };
        let url = match target {
            ImageTarget::DirectUrl(url) => url,
            ImageTarget::ByWorkshopId { id, index } => {
                let item = match self.exact(id, args.source).await {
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
                    image::collect_item_preview_urls(&item, PREVIEW_LIMIT, allow_loopback)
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
            .image_fetcher
            .download_preview(&url, self.image_max_bytes)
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
        let Some(mime) = image::preview_mime(&bytes) else {
            return tool_error(
                "invalid_image",
                "The preview has an unsupported format or dimensions.",
            );
        };
        CallToolResult::success(vec![ContentBlock::image(STANDARD.encode(bytes), mime)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_image_target_accepts_workshop_id_or_trusted_steam_url() {
        assert_eq!(
            parse_image_target(
                &ImageArgs {
                    workshop_id: Some("42".into()),
                    image_index: None,
                    url: None,
                    source: None,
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
                    source: None,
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
                source: None,
            },
            ImageArgs {
                workshop_id: None,
                image_index: None,
                url: Some("https://invalid.example/private.png".into()),
                source: None,
            },
            ImageArgs {
                workshop_id: Some("42".into()),
                image_index: Some(2),
                url: Some("https://images.steamusercontent.com/ugc/42/ABC/".into()),
                source: None,
            },
            ImageArgs {
                workshop_id: Some("not-a-number".into()),
                image_index: None,
                url: Some("https://images.steamusercontent.com/ugc/42/ABC/".into()),
                source: None,
            },
            ImageArgs {
                workshop_id: Some("42".into()),
                image_index: Some(PREVIEW_LIMIT),
                url: None,
                source: None,
            },
        ] {
            assert!(parse_image_target(&bad, false).is_err());
        }
    }
}
