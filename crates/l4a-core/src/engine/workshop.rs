use super::L4aEngine;
use crate::db::LocalDb;
use crate::error::CoreError;
use crate::lifecycle::{source_provides_dependencies, sync_lifecycle};
use crate::tasks::{create_task, update_task};
use l4a_mirror::MirrorRouter;
use l4a_protocol::{
    AppConfig, CoreEvent, DependencyCheckResult, SearchQuery, SearchResponse, SyncReport, TaskKind,
    TaskStatus, WorkshopDependency, WorkshopFetchOutcome, WorkshopFileType, WorkshopId,
    WorkshopItemRecord, WorkshopItemStatus,
};
use l4a_steam::{BridgeError, SteamBridge};
use l4a_workshop::{
    CatalogBackendProvider, SourceRoutingPolicy, SteamBridgeProvider, SteamWebApiProvider,
    WebScraperPlaceholderProvider, WorkshopError, WorkshopProvider, WorkshopResolver,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

impl L4aEngine {
    pub async fn sync_workshop(&self) -> Result<SyncReport, CoreError> {
        self.hydration_backoff.lock().unwrap().clear();
        let resolver = self.resolver.read().unwrap().clone();

        let mut task = create_task(&self.db, TaskKind::Sync, "workshop-sync", None)?;
        update_task(&self.db, &mut task, TaskStatus::Running, 10, None, None)?;

        match sync_lifecycle(&self.db, &resolver).await {
            Ok(report) => {
                if let Ok(_workspace) = self.lock_workspace() {
                    self.refresh_bundles_logged();
                }
                update_task(
                    &self.db,
                    &mut task,
                    TaskStatus::Completed,
                    100,
                    Some(format!("同步完成，检查 {} 个条目", report.checked_items)),
                    None,
                )?;
                self.events.emit(CoreEvent::SnapshotUpdated {
                    external_change: false,
                });
                Ok(report)
            }
            Err(err) => {
                update_task(
                    &self.db,
                    &mut task,
                    TaskStatus::Failed,
                    0,
                    None,
                    Some(err.to_string()),
                )?;
                Err(err)
            }
        }
    }

    pub async fn search_workshop(&self, query: &SearchQuery) -> Result<SearchResponse, CoreError> {
        let resolver = self.resolver.read().unwrap().clone();
        let (mut resp, _) = resolver.search(query).await?;
        for item in &mut resp.items {
            dedup_dependencies(item.workshop_id, &mut item.dependencies);
            for dep in &mut item.dependencies {
                let has_title = dep
                    .title
                    .as_deref()
                    .is_some_and(|title| !title.trim().is_empty());
                if !has_title {
                    if let Ok(Some(cached)) = self.db.cached_workshop_title(dep.workshop_id) {
                        dep.title = Some(cached);
                    }
                }
            }
        }
        Ok(resp)
    }

    pub async fn fetch_workshop_item(
        &self,
        workshop_id: WorkshopId,
    ) -> Result<WorkshopItemRecord, CoreError> {
        let resolver = self.resolver.read().unwrap().clone();
        let (mut item, _) = fetch_workshop_item(&resolver, workshop_id).await?;
        dedup_dependencies(workshop_id, &mut item.dependencies);
        if !item.dependencies.is_empty() {
            let cancel = CancellationToken::new();
            let titles =
                resolve_missing_dependency_titles(&self.db, &resolver, &item.dependencies, &cancel)
                    .await;
            apply_dependency_titles(&mut item.dependencies, &titles);
        }
        Ok(item)
    }

    pub async fn check_workshop_dependencies(
        &self,
        workshop_id: WorkshopId,
    ) -> Result<DependencyCheckResult, CoreError> {
        let resolver = self.resolver.read().unwrap().clone();
        let fetched = resolver
            .fetch_items_with_dep_authority(&[workshop_id])
            .await;
        let (outcomes, deps_authoritative) = match fetched {
            Ok((outcomes, deps_auth, _)) => (outcomes, deps_auth),
            Err(err) => {
                let cached = self.db.list_active_dependencies(workshop_id)?;
                if !cached.is_empty() {
                    return Ok(DependencyCheckResult {
                        workshop_id,
                        dependencies: cached,
                        authoritative: true,
                    });
                }
                return Err(err.into());
            }
        };

        let found_item = outcomes.into_iter().find_map(|outcome| match outcome {
            WorkshopFetchOutcome::Found { item }
                if item.workshop_id == workshop_id
                    && !matches!(
                        item.status,
                        WorkshopItemStatus::Removed | WorkshopItemStatus::PrivateOrUnavailable
                    ) =>
            {
                Some(item)
            }
            _ => None,
        });

        let Some(mut item) = found_item else {
            let cached = self.db.list_active_dependencies(workshop_id)?;
            if !cached.is_empty() {
                return Ok(DependencyCheckResult {
                    workshop_id,
                    dependencies: cached,
                    authoritative: true,
                });
            }
            return Err(CoreError::NotFound(format!(
                "工坊条目不可用或已下架: {workshop_id}"
            )));
        };

        if item.file_type == WorkshopFileType::Collection {
            return Ok(DependencyCheckResult {
                workshop_id,
                dependencies: Vec::new(),
                authoritative: true,
            });
        }

        dedup_dependencies(workshop_id, &mut item.dependencies);
        let authoritative_remote = deps_authoritative.contains(&workshop_id)
            || source_provides_dependencies(item.source)
            || !item.dependencies.is_empty();

        if !item.dependencies.is_empty() {
            let cancel = CancellationToken::new();
            let titles =
                resolve_missing_dependency_titles(&self.db, &resolver, &item.dependencies, &cancel)
                    .await;
            apply_dependency_titles(&mut item.dependencies, &titles);
        }

        let has_local_addon = self.db.get_addon_by_workshop_id(workshop_id)?.is_some();
        let has_existing_snapshot = self.db.has_workshop_snapshot(workshop_id)?;
        if has_local_addon || has_existing_snapshot {
            {
                let _workspace = self.lock_workspace()?;
                self.db
                    .upsert_workshop_snapshot(&item, authoritative_remote)?;
                if has_local_addon {
                    self.refresh_bundles_logged();
                }
            }
            if has_local_addon {
                self.emit_workspace_update();
            }

            let dependencies = self.db.list_active_dependencies(workshop_id)?;
            let authoritative = authoritative_remote || !dependencies.is_empty();
            Ok(DependencyCheckResult {
                workshop_id,
                dependencies,
                authoritative,
            })
        } else {
            let mut dependencies = item.dependencies;
            dependencies.sort_by_key(|dep| dep.workshop_id);
            Ok(DependencyCheckResult {
                workshop_id,
                dependencies,
                authoritative: authoritative_remote,
            })
        }
    }

    pub async fn subscribed_workshop_ids(&self) -> Result<Vec<WorkshopId>, CoreError> {
        let items = self.steam_bridge.subscribed_items().await.map_err(|err| {
            let message = err.to_string();
            match err {
                BridgeError::Unavailable(_) => WorkshopError::Unsupported(message),
                _ => WorkshopError::Provider(message),
            }
        })?;
        Ok(items.into_iter().map(|item| item.workshop_id).collect())
    }
}

pub(super) fn dedup_dependencies(parent_id: WorkshopId, deps: &mut Vec<WorkshopDependency>) {
    let mut seen = HashSet::with_capacity(deps.len());
    deps.retain(|dep| dep.workshop_id != parent_id && seen.insert(dep.workshop_id));
}

pub(super) fn apply_dependency_titles(
    deps: &mut [WorkshopDependency],
    titles: &HashMap<WorkshopId, String>,
) {
    for dep in deps {
        let has_title = dep
            .title
            .as_deref()
            .is_some_and(|title| !title.trim().is_empty());
        if !has_title {
            if let Some(resolved) = titles.get(&dep.workshop_id) {
                dep.title = Some(resolved.clone());
            }
        }
    }
}

pub(super) async fn resolve_missing_dependency_titles(
    db: &LocalDb,
    resolver: &WorkshopResolver,
    deps: &[WorkshopDependency],
    cancel: &CancellationToken,
) -> HashMap<WorkshopId, String> {
    let mut resolved = HashMap::new();
    let mut missing_ids = Vec::new();
    let mut seen = HashSet::new();

    for dep in deps {
        if let Some(title) = dep
            .title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            resolved.insert(dep.workshop_id, title.to_owned());
            continue;
        }
        if let Ok(Some(cached)) = db.cached_workshop_title(dep.workshop_id) {
            resolved.insert(dep.workshop_id, cached);
            continue;
        }
        if seen.insert(dep.workshop_id) {
            missing_ids.push(dep.workshop_id);
        }
    }

    if missing_ids.is_empty() || cancel.is_cancelled() {
        return resolved;
    }

    let fetch_fut =
        tokio::time::timeout(Duration::from_secs(5), resolver.fetch_items(&missing_ids));
    let fetched = tokio::select! {
        biased;
        _ = cancel.cancelled() => return resolved,
        res = fetch_fut => res,
    };

    if let Ok(Ok((outcomes, _))) = fetched {
        for outcome in outcomes {
            if let WorkshopFetchOutcome::Found { item } = outcome {
                if matches!(
                    item.status,
                    WorkshopItemStatus::Removed | WorkshopItemStatus::PrivateOrUnavailable
                ) {
                    continue;
                }
                let trimmed = item.title.trim();
                if !trimmed.is_empty() {
                    resolved.insert(item.workshop_id, trimmed.to_owned());
                }
            }
        }
    }

    resolved
}

pub(super) async fn fetch_workshop_item(
    resolver: &WorkshopResolver,
    workshop_id: WorkshopId,
) -> Result<(WorkshopItemRecord, bool), CoreError> {
    let (outcomes, deps_auth, _) = resolver
        .fetch_items_with_dep_authority(&[workshop_id])
        .await?;
    let item = outcomes
        .into_iter()
        .find_map(|outcome| match outcome {
            WorkshopFetchOutcome::Found { item }
                if item.workshop_id == workshop_id
                    && !matches!(
                        item.status,
                        WorkshopItemStatus::Removed | WorkshopItemStatus::PrivateOrUnavailable
                    ) =>
            {
                Some(item)
            }
            _ => None,
        })
        .ok_or_else(|| CoreError::NotFound(format!("工坊条目不可用或已下架: {workshop_id}")))?;
    let authoritative_deps = deps_auth.contains(&workshop_id)
        || source_provides_dependencies(item.source)
        || !item.dependencies.is_empty();
    Ok((item, authoritative_deps))
}

pub(super) fn build_resolver_from_config(
    config: &AppConfig,
    mirror: Arc<MirrorRouter>,
    steam_bridge: Arc<dyn SteamBridge>,
) -> Arc<WorkshopResolver> {
    let mut providers: Vec<Arc<dyn WorkshopProvider>> = Vec::new();

    let catalog = config
        .catalog_server_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|url| Arc::new(CatalogBackendProvider::new(url, mirror.clone())));

    for source in &config.source_order {
        match source.as_str() {
            "catalog-server" => {
                if let Some(ref c) = catalog {
                    providers.push(c.clone());
                }
            }
            "steamworks-sdk" => {
                if !config.disable_steamworks_sdk {
                    providers.push(Arc::new(SteamBridgeProvider::new(steam_bridge.clone())));
                }
            }
            "steam-web-api" => {
                providers.push(Arc::new(SteamWebApiProvider::new(mirror.clone())));
            }
            "web-scraper" => {
                providers.push(Arc::new(WebScraperPlaceholderProvider::placeholder()));
            }
            _ => {}
        }
    }

    Arc::new(WorkshopResolver::new(
        providers,
        SourceRoutingPolicy::default(),
    ))
}
