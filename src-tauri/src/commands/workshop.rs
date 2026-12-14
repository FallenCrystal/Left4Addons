use super::addon_summary;
use crate::audit::{search_summary, sync_summary, OP_TARGET};
use crate::TauriState;
use l4a_protocol::{
    AddonSummary, DependencyCheckResult, DesktopError, SearchQuery, SearchResponse, SyncReport,
    TaskId, WorkshopId, WorkshopItemRecord,
};
use tauri::State;

tauri_cmds! {
    async get_subscribed_workshop_ids() -> Vec<WorkshopId>,
        summary: |ids| format!("count={}", ids.len())
        => |engine| engine.subscribed_workshop_ids();

    async sync_workshop() -> SyncReport,
        summary: sync_summary
        => |engine| engine.sync_workshop();

    async search_workshop(query: SearchQuery) -> SearchResponse,
        detail: format!(
            "query={:?} tag={:?} sort={:?} source={:?} page={} page_size={}",
            query.query, query.tag, query.sort, query.search_source, query.page, query.page_size
        ),
        summary: search_summary
        => |engine| engine.search_workshop(&query);

    async fetch_workshop_item(workshop_id: WorkshopId) -> WorkshopItemRecord,
        detail: format!("workshop_id={workshop_id}"),
        summary: |item| format!("title={:?}", item.title)
        => |engine| engine.fetch_workshop_item(workshop_id);

    async check_workshop_dependencies(workshop_id: WorkshopId) -> DependencyCheckResult,
        detail: format!("workshop_id={workshop_id}"),
        summary: |res| format!("deps={} authoritative={}", res.dependencies.len(), res.authoritative)
        => |engine| engine.check_workshop_dependencies(workshop_id);

    async download_workshop_item(workshop_id: WorkshopId, title_hint: Option<String>) -> AddonSummary,
        detail: format!("workshop_id={workshop_id} title={title_hint:?}"),
        summary: addon_summary
        => |engine| engine.download_workshop_item_with_title(workshop_id, title_hint.as_deref());

    async update_workshop_item(workshop_id: WorkshopId, title_hint: Option<String>) -> AddonSummary,
        detail: format!("workshop_id={workshop_id} title={title_hint:?}"),
        summary: addon_summary
        => |engine| engine.update_workshop_item_with_title(workshop_id, title_hint.as_deref());

    sync clear_task(task_id: TaskId) -> bool,
        detail: format!("task_id={task_id:?}"),
        summary: |removed| format!("removed={removed}")
        => |engine| engine.clear_task(&task_id);

    sync clear_finished_tasks() -> usize,
        summary: |cleared| format!("cleared={cleared}")
        => |engine| engine.clear_finished_tasks();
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
