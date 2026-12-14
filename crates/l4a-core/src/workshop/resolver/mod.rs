mod merge;
mod search;

use crate::workshop::error::WorkshopError;
use crate::workshop::provider::WorkshopProvider;
use l4a_protocol::{
    MetadataSource, WorkshopCollectionRecord, WorkshopFetchOutcome, WorkshopFileType, WorkshopId,
    WorkshopItemStatus,
};
use merge::{apply_fetch_outcome, normalize_item_urls};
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

#[derive(Debug, Clone, Copy)]
struct EnrichmentCapabilities {
    can_fill_url: bool,
    can_fill_deps: bool,
    has_sdk: bool,
}

impl EnrichmentCapabilities {
    fn for_provider(policy: &SourceRoutingPolicy, provider: &dyn WorkshopProvider) -> Self {
        let caps = provider.capabilities();
        Self {
            can_fill_url: policy.enrich_missing_file_url && caps.provides_file_url,
            can_fill_deps: policy.enrich_missing_dependencies && caps.provides_dependencies,
            has_sdk: provider.source_kind() == MetadataSource::SteamworksSdk,
        }
    }

    fn for_remaining(
        policy: &SourceRoutingPolicy,
        remaining_providers: &[Arc<dyn WorkshopProvider>],
    ) -> Self {
        Self {
            can_fill_url: policy.enrich_missing_file_url
                && remaining_providers
                    .iter()
                    .any(|p| p.capabilities().provides_file_url),
            can_fill_deps: policy.enrich_missing_dependencies
                && remaining_providers
                    .iter()
                    .any(|p| p.capabilities().provides_dependencies),
            has_sdk: remaining_providers
                .iter()
                .any(|p| p.source_kind() == MetadataSource::SteamworksSdk),
        }
    }
}

fn outcome_needs_enrichment(
    id: WorkshopId,
    outcome: &WorkshopFetchOutcome,
    deps_authoritative: &HashSet<WorkshopId>,
    caps: EnrichmentCapabilities,
) -> bool {
    match outcome {
        WorkshopFetchOutcome::Found { item } => {
            item.file_type != WorkshopFileType::Collection
                && ((caps.can_fill_url && item.file_url.is_none())
                    || (caps.can_fill_deps
                        && item.dependencies.is_empty()
                        && !deps_authoritative.contains(&id)))
        }
        WorkshopFetchOutcome::PrivateOrUnavailable { .. } => caps.has_sdk,
        WorkshopFetchOutcome::Removed { .. } => false,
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

            let enrichment = EnrichmentCapabilities::for_provider(&self.policy, provider.as_ref());
            let mut query_ids: HashSet<WorkshopId> = remaining.iter().copied().collect();
            for (id, outcome) in &results {
                if outcome_needs_enrichment(*id, outcome, &deps_authoritative, enrichment) {
                    query_ids.insert(*id);
                }
            }

            if query_ids.is_empty() {
                continue;
            }

            let batch: Vec<WorkshopId> = query_ids.into_iter().collect();
            match provider.fetch_items(&batch).await {
                Ok(outcomes) => {
                    for outcome in outcomes {
                        apply_fetch_outcome(
                            &mut results,
                            &mut deps_authoritative,
                            caps.provides_dependencies,
                            outcome,
                        );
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

    pub(super) async fn fetch_collection_children(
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

    fn needs_enrichment(
        &self,
        results: &HashMap<WorkshopId, WorkshopFetchOutcome>,
        deps_authoritative: &HashSet<WorkshopId>,
        remaining_providers: &[Arc<dyn WorkshopProvider>],
    ) -> bool {
        let enrichment = EnrichmentCapabilities::for_remaining(&self.policy, remaining_providers);
        results.iter().any(|(id, outcome)| {
            outcome_needs_enrichment(*id, outcome, deps_authoritative, enrichment)
        })
    }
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
