use crate::workshop::error::WorkshopError;
use crate::workshop::provider::WorkshopProvider;
use l4a_protocol::{
    extract_steam_workshop_url_id, MetadataSource, SearchQuery, SearchResponse, SearchSource,
    WorkshopCollectionRecord, WorkshopFetchOutcome, WorkshopFileType, WorkshopId,
    WorkshopItemRecord, WorkshopItemStatus,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct SourceRoutingPolicy {
    pub enrich_missing_file_url: bool,
    pub enrich_missing_dependencies: bool,
}

impl Default for SourceRoutingPolicy {
    fn default() -> Self {
        Self {
            enrich_missing_file_url: true,
            enrich_missing_dependencies: true,
        }
    }
}

/// 统一创意工坊元数据路由器：按有序 Provider 回落，并智能合并缺失字段（例如 SDK 依赖 + WebAPI 直链）。
pub struct WorkshopResolver {
    providers: Vec<Arc<dyn WorkshopProvider>>,
    policy: SourceRoutingPolicy,
}

impl WorkshopResolver {
    pub fn new(providers: Vec<Arc<dyn WorkshopProvider>>, policy: SourceRoutingPolicy) -> Self {
        Self { providers, policy }
    }

    pub fn providers(&self) -> &[Arc<dyn WorkshopProvider>] {
        &self.providers
    }

    pub fn without_steamworks_sdk(&self) -> Self {
        let providers = self
            .providers
            .iter()
            .filter(|provider| provider.source_kind() != MetadataSource::SteamworksSdk)
            .cloned()
            .collect();
        Self::new(providers, self.policy.clone())
    }

    pub async fn fetch_items(
        &self,
        ids: &[WorkshopId],
    ) -> Result<(Vec<WorkshopFetchOutcome>, Vec<String>), WorkshopError> {
        let (outcomes, _, warnings) = self.fetch_items_with_dep_authority(ids).await?;
        Ok((outcomes, warnings))
    }

    pub async fn fetch_items_with_dep_authority(
        &self,
        ids: &[WorkshopId],
    ) -> Result<(Vec<WorkshopFetchOutcome>, HashSet<WorkshopId>, Vec<String>), WorkshopError> {
        if ids.is_empty() {
            return Ok((Vec::new(), HashSet::new(), Vec::new()));
        }

        let mut remaining: Vec<WorkshopId> = ids.to_vec();
        let mut results: HashMap<WorkshopId, WorkshopFetchOutcome> = HashMap::new();
        let mut deps_authoritative: HashSet<WorkshopId> = HashSet::new();
        let mut warnings = Vec::new();

        for (idx, provider) in self.providers.iter().enumerate() {
            let caps = provider.capabilities();
            if remaining.is_empty()
                && !self.needs_enrichment(&results, &deps_authoritative, &self.providers[idx..])
            {
                break;
            }

            let mut query_ids: HashSet<WorkshopId> = remaining.iter().copied().collect();
            if self.policy.enrich_missing_file_url && caps.provides_file_url {
                for (id, outcome) in &results {
                    if let WorkshopFetchOutcome::Found { item } = outcome {
                        if item.file_type != WorkshopFileType::Collection && item.file_url.is_none()
                        {
                            query_ids.insert(*id);
                        }
                    }
                }
            }
            if self.policy.enrich_missing_dependencies && caps.provides_dependencies {
                for (id, outcome) in &results {
                    if let WorkshopFetchOutcome::Found { item } = outcome {
                        if item.file_type != WorkshopFileType::Collection
                            && item.dependencies.is_empty()
                            && !deps_authoritative.contains(id)
                        {
                            query_ids.insert(*id);
                        }
                    }
                }
            }
            if provider.source_kind() == MetadataSource::SteamworksSdk {
                for (id, outcome) in &results {
                    if matches!(outcome, WorkshopFetchOutcome::PrivateOrUnavailable { .. }) {
                        query_ids.insert(*id);
                    }
                }
            }

            if query_ids.is_empty() {
                continue;
            }

            let batch: Vec<WorkshopId> = query_ids.into_iter().collect();
            match provider.fetch_items(&batch).await {
                Ok(outcomes) => {
                    for outcome in outcomes {
                        let id = outcome.workshop_id();
                        if caps.provides_dependencies
                            && matches!(outcome, WorkshopFetchOutcome::Found { .. })
                        {
                            deps_authoritative.insert(id);
                        }
                        match (results.get_mut(&id), outcome) {
                            (
                                Some(WorkshopFetchOutcome::Found { item: existing }),
                                WorkshopFetchOutcome::Found { item: incoming },
                            ) => {
                                merge_item_fields(existing, incoming);
                            }
                            (
                                Some(slot @ WorkshopFetchOutcome::PrivateOrUnavailable { .. }),
                                found @ WorkshopFetchOutcome::Found { .. },
                            ) => {
                                // 登录态 Steamworks SDK 对仅好友可见或私密条目可返回真实元数据，覆盖未登录来源的不可用结果。
                                *slot = found;
                            }
                            (Some(_), WorkshopFetchOutcome::Found { .. }) => {
                                // 已有明确 Removed 时不随意用其它来源的 Found 覆盖
                            }
                            (None, other) => {
                                results.insert(id, other);
                            }
                            (
                                Some(slot @ WorkshopFetchOutcome::Found { .. }),
                                tombstone @ WorkshopFetchOutcome::Removed { .. },
                            ) => {
                                let from_catalog_cache = matches!(
                                    slot,
                                    WorkshopFetchOutcome::Found { item }
                                        if item.source == MetadataSource::CatalogServer
                                );
                                if from_catalog_cache {
                                    *slot = tombstone;
                                }
                            }
                            (
                                Some(WorkshopFetchOutcome::Found { .. }),
                                WorkshopFetchOutcome::PrivateOrUnavailable { .. },
                            ) => {}
                            (Some(slot), other) => {
                                *slot = other;
                            }
                        }
                    }
                    remaining.retain(|id| !results.contains_key(id));
                }
                Err(err) => {
                    warnings.push(format!("{}: {err}", provider.name()));
                }
            }
        }

        let ordered = ids
            .iter()
            .filter_map(|id| {
                let mut outcome = results.remove(id)?;
                if let WorkshopFetchOutcome::Found { item } = &mut outcome {
                    normalize_item_urls(item);
                }
                Some(outcome)
            })
            .collect();
        Ok((ordered, deps_authoritative, warnings))
    }

    pub async fn fetch_collection(
        &self,
        collection_id: WorkshopId,
    ) -> Result<(WorkshopCollectionRecord, Vec<String>), WorkshopError> {
        let mut warnings = Vec::new();
        for provider in &self.providers {
            if !provider.capabilities().fetch_collection {
                continue;
            }
            match provider.fetch_collection(collection_id).await {
                Ok(mut record) => {
                    record.preview_url = record
                        .preview_url
                        .as_deref()
                        .and_then(normalize_workshop_url);
                    for item in &mut record.items {
                        normalize_item_urls(item);
                    }
                    return Ok((record, warnings));
                }
                Err(err) => warnings.push(format!("{}: {err}", provider.name())),
            }
        }
        Err(WorkshopError::Provider(format!(
            "所有数据源均无法查询合集 {collection_id}: {}",
            warnings.join("; ")
        )))
    }

    async fn fetch_collection_children(
        &self,
        collection_id: WorkshopId,
    ) -> Result<(WorkshopItemStatus, Vec<WorkshopId>, Vec<String>), WorkshopError> {
        let mut warnings = Vec::new();
        for provider in &self.providers {
            if !provider.capabilities().fetch_collection {
                continue;
            }
            match provider.fetch_collection_children(collection_id).await {
                Ok((status, child_ids)) => return Ok((status, child_ids, warnings)),
                Err(err) => warnings.push(format!("{}: {err}", provider.name())),
            }
        }
        Err(WorkshopError::Provider(format!(
            "所有数据源均无法查询合集条目 {collection_id}: {}",
            warnings.join("; ")
        )))
    }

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
                    if query.search_source != Some(SearchSource::Catalog) {
                        if let Some(direct) = direct_query {
                            let wid = direct.workshop_id();
                            let should_supplement = query.page.max(1) == 1
                                && !resp.items.iter().any(|item| item.workshop_id == wid)
                                && (resp.items.is_empty() || direct.is_explicit_or_long());
                            if should_supplement {
                                let supplement_providers: Vec<Arc<dyn WorkshopProvider>> = self
                                    .providers
                                    .iter()
                                    .filter(|p| {
                                        let caps = p.capabilities();
                                        !caps.search && (caps.fetch_items || caps.fetch_collection)
                                    })
                                    .cloned()
                                    .collect();
                                if !supplement_providers.is_empty() {
                                    let supplement =
                                        Self::new(supplement_providers, self.policy.clone());
                                    if let Ok((mut direct_resp, mut direct_warnings)) =
                                        supplement.resolve_direct_workshop_id(wid, query).await
                                    {
                                        warnings.append(&mut direct_warnings);
                                        if !direct_resp.items.is_empty() {
                                            if resp.items.is_empty() {
                                                return Ok((direct_resp, warnings));
                                            }
                                            let exact_item = direct_resp.items.remove(0);
                                            resp.items.insert(0, exact_item);
                                            resp.total = resp.total.saturating_add(1);
                                            let max_len = resp.page_size.max(1) as usize;
                                            if resp.items.len() > max_len {
                                                resp.items.truncate(max_len);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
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
                let wid = direct.workshop_id();
                let fallback_providers: Vec<Arc<dyn WorkshopProvider>> = self
                    .providers
                    .iter()
                    .filter(|p| {
                        let caps = p.capabilities();
                        (!attempted || !caps.search) && (caps.fetch_items || caps.fetch_collection)
                    })
                    .cloned()
                    .collect();
                if !fallback_providers.is_empty() {
                    let fallback = Self::new(fallback_providers, self.policy.clone());
                    match fallback.resolve_direct_workshop_id(wid, query).await {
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
                        found_item = Some(WorkshopItemRecord {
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
                        });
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
                SearchResponse {
                    items: Vec::new(),
                    total: 0,
                    page,
                    page_size,
                    source: fallback_source,
                },
                warnings,
            ));
        };

        normalize_item_urls(&mut item);
        let source = item.source;
        let matches_filters = query
            .file_type
            .is_none_or(|expected| item.file_type == expected)
            && query
                .tag
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .is_none_or(|tag| item.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)))
            && query.status.is_none_or(|expected| item.status == expected);

        if !matches_filters {
            return Ok((
                SearchResponse {
                    items: Vec::new(),
                    total: 0,
                    page,
                    page_size,
                    source,
                },
                warnings,
            ));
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

    fn needs_enrichment(
        &self,
        results: &HashMap<WorkshopId, WorkshopFetchOutcome>,
        deps_authoritative: &HashSet<WorkshopId>,
        remaining_providers: &[Arc<dyn WorkshopProvider>],
    ) -> bool {
        let can_fill_url = self.policy.enrich_missing_file_url
            && remaining_providers
                .iter()
                .any(|p| p.capabilities().provides_file_url);
        let can_fill_deps = self.policy.enrich_missing_dependencies
            && remaining_providers
                .iter()
                .any(|p| p.capabilities().provides_dependencies);
        let has_sdk = remaining_providers
            .iter()
            .any(|p| p.source_kind() == MetadataSource::SteamworksSdk);

        results.iter().any(|(id, outcome)| match outcome {
            WorkshopFetchOutcome::Found { item } => {
                item.file_type != WorkshopFileType::Collection
                    && ((can_fill_url && item.file_url.is_none())
                        || (can_fill_deps
                            && item.dependencies.is_empty()
                            && !deps_authoritative.contains(id)))
            }
            WorkshopFetchOutcome::PrivateOrUnavailable { .. } => has_sdk,
            WorkshopFetchOutcome::Removed { .. } => false,
        })
    }
}

fn merge_item_fields(existing: &mut WorkshopItemRecord, incoming: WorkshopItemRecord) {
    if incoming.file_type == WorkshopFileType::Collection {
        existing.file_type = WorkshopFileType::Collection;
    }
    let incoming_newer = match (existing.time_updated, incoming.time_updated) {
        (Some(e), Some(i)) => i > e,
        (None, Some(_)) => true,
        _ => false,
    };
    if incoming_newer {
        if !incoming.title.trim().is_empty() {
            existing.title = incoming.title.clone();
        }
        if incoming.time_updated.is_some() {
            existing.time_updated = incoming.time_updated;
        }
        if incoming.file_size.is_some() {
            existing.file_size = incoming.file_size;
        }
        if incoming.file_url.is_some() {
            existing.file_url = incoming.file_url.clone();
        }
        if matches!(
            incoming.source,
            MetadataSource::SteamworksSdk
                | MetadataSource::SteamKit
                | MetadataSource::CatalogServer
        ) && !incoming.dependencies.is_empty()
        {
            existing.dependencies = incoming.dependencies.clone();
        }
    }

    if existing.title.trim().is_empty() && !incoming.title.trim().is_empty() {
        existing.title = incoming.title;
    }
    if existing.description.is_none() {
        existing.description = incoming.description;
    }
    if existing.creator_steam_id.is_none() {
        existing.creator_steam_id = incoming.creator_steam_id;
    }
    if existing.creator_name.is_none() {
        existing.creator_name = incoming.creator_name;
    }
    if existing.preview_url.is_none() {
        existing.preview_url = incoming.preview_url;
    }
    if existing.previews.is_empty() && !incoming.previews.is_empty() {
        existing.previews = incoming.previews;
    }
    if existing.file_url.is_none() {
        existing.file_url = incoming.file_url;
    }
    if existing.file_size.is_none() {
        existing.file_size = incoming.file_size;
    }
    if existing.time_created.is_none() {
        existing.time_created = incoming.time_created;
    }
    if existing.time_updated.is_none() {
        existing.time_updated = incoming.time_updated;
    }
    if existing.tags.is_empty() && !incoming.tags.is_empty() {
        existing.tags = incoming.tags;
    }
    if existing.dependencies.is_empty() && !incoming.dependencies.is_empty() {
        existing.dependencies = incoming.dependencies;
    }
    if existing.collection_children.is_empty() && !incoming.collection_children.is_empty() {
        existing.collection_children = incoming.collection_children;
    }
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

/// 清理工坊链接，保留显式协议供请求端按镜像和 HTTPS 设置处理。
pub fn normalize_workshop_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.starts_with("//") {
        Some(format!("https:{trimmed}"))
    } else {
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    }
}

fn normalize_item_urls(item: &mut WorkshopItemRecord) {
    item.preview_url = item.preview_url.as_deref().and_then(normalize_workshop_url);
    for preview in &mut item.previews {
        preview.url = preview.url.as_deref().and_then(normalize_workshop_url);
    }
    item.file_url = item.file_url.as_deref().and_then(normalize_workshop_url);
}
