use super::audited_sync;
use crate::audit::{audited, filter_batch_summary, filter_status_summary, no_summary};
use crate::TauriState;
use l4a_protocol::{
    AddonId, DashboardSnapshot, DesktopError, FilterCacheClearResult,
    FilterEvaluationBatchResponse, FilterEvaluationTarget, LocalFilterStatus,
    UpsertFilterExclusionRequest,
};
use tauri::State;

#[tauri::command]
pub async fn get_local_filter_status(
    state: State<'_, TauriState>,
) -> Result<LocalFilterStatus, DesktopError> {
    state
        .engine
        .get_local_filter_status()
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn test_local_filter_command(
    command: String,
    working_dir: Option<String>,
    state: State<'_, TauriState>,
) -> Result<LocalFilterStatus, DesktopError> {
    audited(
        "test_local_filter_command",
        format!(
            "has_cwd={}",
            working_dir.as_deref().is_some_and(|s| !s.trim().is_empty())
        ),
        filter_status_summary,
        state.engine.test_local_filter_command(command, working_dir),
    )
    .await
}

#[tauri::command]
pub async fn start_local_filter_service(
    state: State<'_, TauriState>,
) -> Result<LocalFilterStatus, DesktopError> {
    audited(
        "start_local_filter_service",
        String::new(),
        filter_status_summary,
        state.engine.start_local_filter_service(),
    )
    .await
}

#[tauri::command]
pub async fn stop_local_filter_service(
    state: State<'_, TauriState>,
) -> Result<LocalFilterStatus, DesktopError> {
    audited(
        "stop_local_filter_service",
        String::new(),
        filter_status_summary,
        state.engine.stop_local_filter_service(),
    )
    .await
}

#[tauri::command]
pub async fn evaluate_filter_items(
    targets: Vec<FilterEvaluationTarget>,
    automatic: Option<bool>,
    state: State<'_, TauriState>,
) -> Result<FilterEvaluationBatchResponse, DesktopError> {
    let automatic = automatic.unwrap_or(false);
    audited(
        "evaluate_filter_items",
        format!("targets={} automatic={automatic}", targets.len()),
        filter_batch_summary,
        async {
            if automatic {
                state.engine.evaluate_automatic_filter_items(targets).await
            } else {
                state.engine.evaluate_filter_items(targets).await
            }
        },
    )
    .await
}

#[tauri::command]
pub async fn clear_filter_cache(
    state: State<'_, TauriState>,
) -> Result<FilterCacheClearResult, DesktopError> {
    audited_sync(
        "clear_filter_cache",
        String::new(),
        |result: &FilterCacheClearResult| {
            format!(
                "cleared={} cache_generation={}",
                result.count, result.cache_generation
            )
        },
        &state,
        |engine| engine.clear_filter_cache(),
    )
    .await
}

#[tauri::command]
pub async fn upsert_filter_exclusion(
    request: UpsertFilterExclusionRequest,
    state: State<'_, TauriState>,
) -> Result<DashboardSnapshot, DesktopError> {
    audited_sync(
        "upsert_filter_exclusion",
        format!(
            "addon_id={} display_level={:?} bind_fingerprint={:?}",
            request.addon_id, request.display_level, request.bind_fingerprint
        ),
        no_summary,
        &state,
        |engine| engine.upsert_filter_exclusion(request),
    )
    .await
}

#[tauri::command]
pub async fn delete_filter_exclusion(
    addon_id: AddonId,
    state: State<'_, TauriState>,
) -> Result<DashboardSnapshot, DesktopError> {
    audited_sync(
        "delete_filter_exclusion",
        format!("addon_id={addon_id}"),
        no_summary,
        &state,
        |engine| engine.delete_filter_exclusion(&addon_id),
    )
    .await
}
