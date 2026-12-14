use crate::audit::{filter_batch_summary, filter_status_summary};
use l4a_protocol::{
    AddonId, DashboardSnapshot, FilterCacheClearResult, FilterEvaluationBatchResponse,
    FilterEvaluationTarget, LocalFilterStatus, UpsertFilterExclusionRequest,
};

tauri_cmds! {
    plain async get_local_filter_status() -> LocalFilterStatus
        => |engine| engine.get_local_filter_status();

    async test_local_filter_command(command: String, working_dir: Option<String>) -> LocalFilterStatus,
        detail: format!("has_cwd={}", working_dir.as_deref().is_some_and(|s| !s.trim().is_empty())),
        summary: filter_status_summary
        => |engine| engine.test_local_filter_command(command, working_dir);

    async start_local_filter_service() -> LocalFilterStatus,
        summary: filter_status_summary
        => |engine| engine.start_local_filter_service();

    async stop_local_filter_service() -> LocalFilterStatus,
        summary: filter_status_summary
        => |engine| engine.stop_local_filter_service();

    async evaluate_filter_items(targets: Vec<FilterEvaluationTarget>, automatic: Option<bool>) -> FilterEvaluationBatchResponse,
        detail: format!("targets={} automatic={}", targets.len(), automatic.unwrap_or(false)),
        summary: filter_batch_summary
        => |engine| async {
            if automatic.unwrap_or(false) {
                engine.evaluate_automatic_filter_items(targets).await
            } else {
                engine.evaluate_filter_items(targets).await
            }
        };

    sync clear_filter_cache() -> FilterCacheClearResult,
        summary: |result| format!("cleared={} cache_generation={}", result.count, result.cache_generation)
        => |engine| engine.clear_filter_cache();

    sync upsert_filter_exclusion(request: UpsertFilterExclusionRequest) -> DashboardSnapshot,
        detail: format!(
            "addon_id={} display_level={:?} bind_fingerprint={:?}",
            request.addon_id, request.display_level, request.bind_fingerprint
        )
        => |engine| engine.upsert_filter_exclusion(request);

    sync delete_filter_exclusion(addon_id: AddonId) -> DashboardSnapshot,
        detail: format!("addon_id={addon_id}")
        => |engine| engine.delete_filter_exclusion(&addon_id);
}
