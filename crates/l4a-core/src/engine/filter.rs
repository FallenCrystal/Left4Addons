use super::L4aEngine;
use crate::error::CoreError;
use crate::filter::evaluate_targets;
use crate::filter::stdio::parse_command_line;
use l4a_protocol::{
    AddonId, ClientFilterConfig, CoreEvent, DashboardSnapshot, FilterCacheClearResult,
    FilterEvaluationBatchResponse, FilterEvaluationTarget, LocalFilterStatus,
    UpsertFilterExclusionRequest,
};

#[derive(Default)]
pub(crate) struct FilterCacheState {
    pub(crate) generation: u64,
}

fn sanitize_filter_basics(cfg: &mut ClientFilterConfig) {
    cfg.max_images = cfg.max_images.clamp(1, 8);
    cfg.flag_threshold = if cfg.flag_threshold.is_finite() {
        cfg.flag_threshold.clamp(0.0, 1.0)
    } else {
        0.72
    };
    cfg.modality_threshold = if cfg.modality_threshold.is_finite() {
        cfg.modality_threshold.clamp(0.0, 1.0)
    } else {
        0.30
    };

    cfg.local_command = cfg.local_command.trim().to_string();
    cfg.local_working_dir = cfg
        .local_working_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    cfg.custom_endpoint_url = cfg
        .custom_endpoint_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
}

pub(crate) fn sanitize_filter_config(cfg: &mut ClientFilterConfig) -> Result<(), CoreError> {
    sanitize_filter_basics(cfg);

    if !cfg.local_command.is_empty() {
        let _ = parse_command_line(&cfg.local_command)?;
    }
    if let Some(ref cwd) = cfg.local_working_dir {
        if cwd.chars().any(|c| c == '\0' || c == '\r' || c == '\n') {
            return Err(CoreError::InvalidInput(
                "工作目录路径不得包含换行或控制字符".into(),
            ));
        }
    }

    Ok(())
}

pub(crate) fn sanitize_filter_config_for_startup(cfg: &mut ClientFilterConfig) {
    sanitize_filter_basics(cfg);
    if !cfg.local_command.is_empty() && parse_command_line(&cfg.local_command).is_err() {
        cfg.local_command.clear();
        cfg.enabled = false;
    }
    if cfg
        .local_working_dir
        .as_deref()
        .is_some_and(|cwd| cwd.chars().any(|c| c == '\0' || c == '\r' || c == '\n'))
    {
        cfg.local_working_dir = None;
    }
}

impl L4aEngine {
    pub async fn get_local_filter_status(&self) -> Result<LocalFilterStatus, CoreError> {
        let mut status = self.local_filter.status().await;
        status.cache_generation = Some(self.filter_cache.lock().unwrap().generation);
        Ok(status)
    }

    pub async fn test_local_filter_command(
        &self,
        command: String,
        working_dir: Option<String>,
    ) -> Result<LocalFilterStatus, CoreError> {
        let mut status = self
            .local_filter
            .test_command(&command, working_dir.as_deref())
            .await?;
        status.cache_generation = Some(self.filter_cache.lock().unwrap().generation);
        Ok(status)
    }

    pub async fn start_local_filter_service(&self) -> Result<LocalFilterStatus, CoreError> {
        let mut status = self.local_filter.start_service().await?;
        status.cache_generation = Some(self.filter_cache.lock().unwrap().generation);
        Ok(status)
    }

    pub async fn stop_local_filter_service(&self) -> Result<LocalFilterStatus, CoreError> {
        let mut status = self.local_filter.stop_service().await?;
        status.cache_generation = Some(self.filter_cache.lock().unwrap().generation);
        Ok(status)
    }

    pub async fn evaluate_filter_items(
        &self,
        targets: Vec<FilterEvaluationTarget>,
    ) -> Result<FilterEvaluationBatchResponse, CoreError> {
        evaluate_targets(self, targets, false).await
    }

    pub async fn evaluate_automatic_filter_items(
        &self,
        targets: Vec<FilterEvaluationTarget>,
    ) -> Result<FilterEvaluationBatchResponse, CoreError> {
        evaluate_targets(self, targets, true).await
    }

    pub fn clear_filter_cache(&self) -> Result<FilterCacheClearResult, CoreError> {
        let mut cache = self.filter_cache.lock().unwrap();
        let count = self.db.clear_filter_verdicts()?;
        cache.generation += 1;
        Ok(FilterCacheClearResult {
            count,
            cache_generation: cache.generation,
        })
    }

    pub fn upsert_filter_exclusion(
        &self,
        request: UpsertFilterExclusionRequest,
    ) -> Result<DashboardSnapshot, CoreError> {
        let workspace = self.lock_workspace()?;
        self.db.upsert_filter_exclusion(&request)?;
        let snapshot = self.snapshot_locked()?;
        drop(workspace);
        self.emit_workspace_update();
        Ok(snapshot)
    }

    pub fn delete_filter_exclusion(
        &self,
        addon_id: &AddonId,
    ) -> Result<DashboardSnapshot, CoreError> {
        let workspace = self.lock_workspace()?;
        self.db.delete_filter_exclusion(addon_id)?;
        let snapshot = self.snapshot_locked()?;
        drop(workspace);
        self.emit_workspace_update();
        Ok(snapshot)
    }

    pub(crate) fn emit_event(&self, event: CoreEvent) {
        self.events.emit(event);
    }
}
