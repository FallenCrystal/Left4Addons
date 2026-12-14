use super::merge::normalize_item_urls;
use super::WorkshopResolver;
use crate::workshop::error::WorkshopError;
use crate::workshop::provider::WorkshopProvider;
use l4a_protocol::{
    extract_steam_workshop_url_id, MetadataSource, SearchQuery, SearchResponse, SearchSource,
    WorkshopCollectionRecord, WorkshopFetchOutcome, WorkshopFileType, WorkshopId,
    WorkshopItemRecord, WorkshopItemStatus,
};
use std::sync::Arc;

impl WorkshopResolver {
    pub async fn search(
        &self,
        query: &SearchQuery,
    ) -> Result<(SearchResponse, Vec<String>), WorkshopError> {
        let direct_query = parse_direct_workshop_query(query);
        let mut warnings = Vec::new();
        let mut attempted = false;
        let mut last_error: Option<WorkshopError> = None;
        for provider in &self.providers {
            if !provider.capabilities().search {
                continue;
            }
            match provider.search(query).await {
                Ok(mut resp) => {
                    for item in &mut resp.items {
                        normalize_item_urls(item);
                    }
                    let resp = self
                        .try_supplement_direct_search(query, direct_query, resp, &mut warnings)
                        .await;
                    return Ok((resp, warnings));
                }
                Err(err) => {
                    attempted = true;
                    warnings.push(format!("{}: {err}", provider.name()));
                    last_error = Some(err);
                }
            }
        }

        let allow_direct_fallback = query.search_source != Some(SearchSource::Catalog)
            && (!attempted
                || (query.search_source != Some(SearchSource::Steam)
                    && !matches!(
                        last_error,
                        Some(WorkshopError::HttpStatus { status, .. })
                            if (400..500).contains(&status)
                    )));
        if allow_direct_fallback {
            if let Some(direct) = direct_query {
                if let Some(fallback) = self.direct_lookup_resolver(attempted) {
                    match fallback
                        .resolve_direct_workshop_id(direct.workshop_id(), query)
                        .await
                    {
                        Ok((resp, mut direct_warnings)) => {
                            warnings.append(&mut direct_warnings);
                            return Ok((resp, warnings));
                        }
                        Err(err) if !attempted => return Err(err),
                        Err(err) => {
                            warnings.push(err.to_string());
                        }
                    }
                }
            }
        }

        if !attempted {
            return Err(WorkshopError::Unsupported(
                "当前启用数据源不支持搜索".to_string(),
            ));
        }
        if warnings.len() == 1 {
            if let Some(err) = last_error {
                return Err(err);
            }
        }
        Err(WorkshopError::Provider(format!(
            "所有搜索数据源均失败: {}",
            warnings.join("; ")
        )))
    }

    fn direct_lookup_resolver(&self, exclude_search_providers: bool) -> Option<Self> {
        let providers: Vec<Arc<dyn WorkshopProvider>> = self
            .providers
            .iter()
            .filter(|p| {
                let caps = p.capabilities();
                (!exclude_search_providers || !caps.search)
                    && (caps.fetch_items || caps.fetch_collection)
            })
            .cloned()
            .collect();
        (!providers.is_empty()).then(|| Self::new(providers, self.policy.clone()))
    }

    async fn try_supplement_direct_search(
        &self,
        query: &SearchQuery,
        direct_query: Option<DirectWorkshopQuery>,
        mut resp: SearchResponse,
        warnings: &mut Vec<String>,
    ) -> SearchResponse {
        if query.search_source == Some(SearchSource::Catalog) {
            return resp;
        }
        let Some(direct) = direct_query else {
            return resp;
        };
        let wid = direct.workshop_id();
        let should_supplement = query.page.max(1) == 1
            && !resp.items.iter().any(|item| item.workshop_id == wid)
            && (resp.items.is_empty() || direct.is_explicit_or_long());
        if !should_supplement {
            return resp;
        }
        let Some(supplement) = self.direct_lookup_resolver(true) else {
            return resp;
        };
        let Ok((mut direct_resp, mut direct_warnings)) =
            supplement.resolve_direct_workshop_id(wid, query).await
        else {
            return resp;
        };
        warnings.append(&mut direct_warnings);
        if direct_resp.items.is_empty() {
            return resp;
        }
        if resp.items.is_empty() {
            return direct_resp;
        }
        let exact_item = direct_resp.items.remove(0);
        resp.items.insert(0, exact_item);
        resp.total = resp.total.saturating_add(1);
        let max_len = resp.page_size.max(1) as usize;
        if resp.items.len() > max_len {
            resp.items.truncate(max_len);
        }
        resp
    }

    async fn resolve_direct_workshop_id(
        &self,
        wid: WorkshopId,
        query: &SearchQuery,
    ) -> Result<(SearchResponse, Vec<String>), WorkshopError> {
        let page = query.page.max(1);
        let page_size = if query.page_size == 0 {
            30
        } else {
            query.page_size.clamp(1, 100)
        };
        let fallback_source = self
            .providers
            .first()
            .map(|p| p.source_kind())
            .unwrap_or(MetadataSource::SteamWebApi);
        let fetch_item_provider_count = self
            .providers
            .iter()
            .filter(|p| p.capabilities().fetch_items)
            .count();
        let has_collection_provider = self
            .providers
            .iter()
            .any(|p| p.capabilities().fetch_collection);
        let has_collection_only_provider = self.providers.iter().any(|p| {
            let caps = p.capabilities();
            caps.fetch_collection && !caps.fetch_items
        });

        let (outcomes, mut warnings) = if fetch_item_provider_count > 0 {
            self.fetch_items(&[wid]).await?
        } else {
            (Vec::new(), Vec::new())
        };
        let all_item_providers_failed =
            fetch_item_provider_count > 0 && warnings.len() >= fetch_item_provider_count;

        let mut had_tombstone = false;
        let mut found_item: Option<WorkshopItemRecord> = None;
        for outcome in outcomes {
            match outcome {
                WorkshopFetchOutcome::Found { item } if item.workshop_id == wid => {
                    if matches!(
                        item.status,
                        WorkshopItemStatus::Removed | WorkshopItemStatus::PrivateOrUnavailable
                    ) {
                        had_tombstone = true;
                    } else {
                        found_item = Some(item);
                    }
                }
                WorkshopFetchOutcome::Removed { workshop_id, .. }
                | WorkshopFetchOutcome::PrivateOrUnavailable { workshop_id, .. }
                    if workshop_id == wid =>
                {
                    had_tombstone = true;
                }
                _ => {}
            }
        }

        let mut col_lookup_failed = false;
        if let Some(ref mut item) = found_item {
            let may_be_collection = item.file_type == WorkshopFileType::Collection
                || (item.file_url.is_none()
                    && item.file_size.unwrap_or(0) == 0
                    && item.dependencies.is_empty()
                    && item.collection_children.is_empty());
            if has_collection_provider && may_be_collection && item.collection_children.is_empty() {
                match self.fetch_collection_children(wid).await {
                    Ok((col_status, child_ids, col_warnings)) => {
                        warnings.extend(col_warnings);
                        if col_status == WorkshopItemStatus::Active
                            && (item.file_type == WorkshopFileType::Collection
                                || !child_ids.is_empty())
                        {
                            item.file_type = WorkshopFileType::Collection;
                            item.collection_children = child_ids;
                        }
                    }
                    Err(err) => {
                        warnings.push(err.to_string());
                    }
                }
            }
        } else if !had_tombstone
            && has_collection_provider
            && (!all_item_providers_failed || has_collection_only_provider)
        {
            match self.fetch_collection(wid).await {
                Ok((col, col_warnings)) => {
                    warnings.extend(col_warnings);
                    if col.status == WorkshopItemStatus::Active {
                        found_item = Some(collection_record_to_item(wid, col));
                    } else {
                        had_tombstone = true;
                    }
                }
                Err(err) => {
                    col_lookup_failed = true;
                    if fetch_item_provider_count == 0 || all_item_providers_failed {
                        warnings.push(err.to_string());
                    }
                }
            }
        }

        if found_item.is_none()
            && !had_tombstone
            && (all_item_providers_failed || (fetch_item_provider_count == 0 && col_lookup_failed))
        {
            return Err(WorkshopError::Provider(format!(
                "所有数据源均无法查询条目 {wid}: {}",
                warnings.join("; ")
            )));
        }

        let Some(mut item) = found_item else {
            return Ok((
                empty_search_response(page, page_size, fallback_source),
                warnings,
            ));
        };

        normalize_item_urls(&mut item);
        let source = item.source;
        if !matches_direct_query_filters(&item, query) {
            return Ok((empty_search_response(page, page_size, source), warnings));
        }

        let items = if page == 1 { vec![item] } else { Vec::new() };
        Ok((
            SearchResponse {
                items,
                total: 1,
                page,
                page_size,
                source,
            },
            warnings,
        ))
    }
}

fn collection_record_to_item(wid: WorkshopId, col: WorkshopCollectionRecord) -> WorkshopItemRecord {
    WorkshopItemRecord {
        workshop_id: wid,
        file_type: WorkshopFileType::Collection,
        status: WorkshopItemStatus::Active,
        title: col.title.unwrap_or_else(|| format!("Collection #{wid}")),
        description: col.description,
        creator_steam_id: None,
        creator_name: None,
        preview_url: col.preview_url,
        previews: Vec::new(),
        file_url: None,
        file_size: None,
        time_created: None,
        time_updated: None,
        tags: Vec::new(),
        dependencies: Vec::new(),
        collection_children: col.child_ids,
        subscriptions: None,
        favorites: None,
        source: col.source,
        fetched_at: col.fetched_at,
    }
}

fn empty_search_response(page: u32, page_size: u32, source: MetadataSource) -> SearchResponse {
    SearchResponse {
        items: Vec::new(),
        total: 0,
        page,
        page_size,
        source,
    }
}

fn matches_direct_query_filters(item: &WorkshopItemRecord, query: &SearchQuery) -> bool {
    query
        .file_type
        .is_none_or(|expected| item.file_type == expected)
        && query
            .tag
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .is_none_or(|tag| item.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)))
        && query.status.is_none_or(|expected| item.status == expected)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DirectWorkshopQuery {
    Explicit(WorkshopId),
    BareId { id: WorkshopId, digit_len: usize },
}

impl DirectWorkshopQuery {
    fn workshop_id(self) -> WorkshopId {
        match self {
            Self::Explicit(id) | Self::BareId { id, .. } => id,
        }
    }

    fn is_explicit_or_long(self) -> bool {
        match self {
            Self::Explicit(_) => true,
            Self::BareId { digit_len, .. } => digit_len >= 6,
        }
    }
}

fn parse_positive_workshop_id(raw: &str) -> Option<WorkshopId> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u64>()
        .ok()
        .and_then(|id| WorkshopId::new(id).ok())
}

fn parse_direct_workshop_query(query: &SearchQuery) -> Option<DirectWorkshopQuery> {
    let raw = query.query.as_deref()?.trim();
    if raw.is_empty() {
        return None;
    }
    if let Some(wid) = extract_steam_workshop_url_id(raw) {
        return Some(DirectWorkshopQuery::Explicit(wid));
    }
    let non_all_target = query
        .search_target
        .as_deref()
        .map(str::trim)
        .is_some_and(|t| !t.is_empty() && !t.eq_ignore_ascii_case("all") && t != "0");
    if non_all_target {
        return None;
    }
    if let Some(digits) = raw.strip_prefix('#') {
        return parse_positive_workshop_id(digits).map(DirectWorkshopQuery::Explicit);
    }
    parse_positive_workshop_id(raw).map(|id| DirectWorkshopQuery::BareId {
        id,
        digit_len: raw.len(),
    })
}
