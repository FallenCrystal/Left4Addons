use super::{addon_summary, audited_sync};
use crate::audit::{audited, search_summary, sync_summary, OP_TARGET};
use crate::TauriState;
use l4a_protocol::{
    AddonSummary, DependencyCheckResult, DesktopError, SearchQuery, SearchResponse, SyncReport,
    TaskId, WorkshopId, WorkshopItemRecord,
};
use tauri::State;

#[tauri::command]
pub async fn get_subscribed_workshop_ids(
    state: State<'_, TauriState>,
) -> Result<Vec<WorkshopId>, DesktopError> {
    audited(
        "get_subscribed_workshop_ids",
        String::new(),
        |ids: &Vec<WorkshopId>| format!("count={}", ids.len()),
        state.engine.subscribed_workshop_ids(),
    )
    .await
}

#[tauri::command]
pub async fn sync_workshop(state: State<'_, TauriState>) -> Result<SyncReport, DesktopError> {
    audited(
        "sync_workshop",
        String::new(),
        sync_summary,
        state.engine.sync_workshop(),
    )
    .await
}

#[tauri::command]
pub async fn search_workshop(
    query: SearchQuery,
    state: State<'_, TauriState>,
) -> Result<SearchResponse, DesktopError> {
    audited(
        "search_workshop",
        format!(
            "query={:?} tag={:?} sort={:?} source={:?} page={} page_size={}",
            query.query, query.tag, query.sort, query.search_source, query.page, query.page_size
        ),
        search_summary,
        state.engine.search_workshop(&query),
    )
    .await
}

#[tauri::command]
pub async fn fetch_workshop_item(
    workshop_id: WorkshopId,
    state: State<'_, TauriState>,
) -> Result<WorkshopItemRecord, DesktopError> {
    audited(
        "fetch_workshop_item",
        format!("workshop_id={workshop_id}"),
        |item: &WorkshopItemRecord| format!("title={:?}", item.title),
        state.engine.fetch_workshop_item(workshop_id),
    )
    .await
}

#[tauri::command]
pub async fn check_workshop_dependencies(
    workshop_id: WorkshopId,
    state: State<'_, TauriState>,
) -> Result<DependencyCheckResult, DesktopError> {
    audited(
        "check_workshop_dependencies",
        format!("workshop_id={workshop_id}"),
        |res: &DependencyCheckResult| {
            format!(
                "deps={} authoritative={}",
                res.dependencies.len(),
                res.authoritative
            )
        },
        state.engine.check_workshop_dependencies(workshop_id),
    )
    .await
}

#[tauri::command]
pub async fn download_workshop_item(
    workshop_id: WorkshopId,
    title_hint: Option<String>,
    state: State<'_, TauriState>,
) -> Result<AddonSummary, DesktopError> {
    audited(
        "download_workshop_item",
        format!("workshop_id={workshop_id} title={title_hint:?}"),
        addon_summary,
        state
            .engine
            .download_workshop_item_with_title(workshop_id, title_hint.as_deref()),
    )
    .await
}

#[tauri::command]
pub async fn update_workshop_item(
    workshop_id: WorkshopId,
    title_hint: Option<String>,
    state: State<'_, TauriState>,
) -> Result<AddonSummary, DesktopError> {
    audited(
        "update_workshop_item",
        format!("workshop_id={workshop_id} title={title_hint:?}"),
        addon_summary,
        state
            .engine
            .update_workshop_item_with_title(workshop_id, title_hint.as_deref()),
    )
    .await
}

#[tauri::command]
pub async fn cancel_download(
    workshop_id: WorkshopId,
    state: State<'_, TauriState>,
) -> Result<bool, DesktopError> {
    let cancelled = state.engine.cancel_download(workshop_id);
    tracing::info!(
        target: OP_TARGET,
        op = "cancel_download",
        %workshop_id,
        cancelled,
        "Download cancel requested"
    );
    Ok(cancelled)
}

#[tauri::command]
pub async fn clear_task(
    task_id: TaskId,
    state: State<'_, TauriState>,
) -> Result<bool, DesktopError> {
    audited_sync(
        "clear_task",
        format!("task_id={task_id:?}"),
        |removed: &bool| format!("removed={removed}"),
        &state,
        |engine| engine.clear_task(&task_id),
    )
    .await
}

#[tauri::command]
pub async fn clear_finished_tasks(state: State<'_, TauriState>) -> Result<usize, DesktopError> {
    audited_sync(
        "clear_finished_tasks",
        String::new(),
        |cleared: &usize| format!("cleared={cleared}"),
        &state,
        |engine| engine.clear_finished_tasks(),
    )
    .await
}
