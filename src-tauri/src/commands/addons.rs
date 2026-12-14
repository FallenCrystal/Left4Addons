use super::{audited_blocking, ids_detail, run_engine_blocking};
use crate::audit::{batch_summary, no_summary, reconcile_summary};
use crate::TauriState;
use l4a_protocol::{
    AddonBatchReport, AddonDirType, AddonId, AddonSummary, DashboardSnapshot, DesktopError,
    IssueId, ReconcileAction, ReconcileBatchItem, ReconcileBatchReport, RenamePreviewItem,
    RenameRuleConfig, WorkshopId,
};
use tauri::State;

#[tauri::command]
pub async fn resolve_reconcile_issue(
    issue_id: IssueId,
    action: ReconcileAction,
    state: State<'_, TauriState>,
) -> Result<DashboardSnapshot, DesktopError> {
    audited_blocking(
        "resolve_reconcile_issue",
        format!("issue_id={issue_id:?} action={action:?}"),
        no_summary,
        &state,
        move |engine| engine.resolve_issue(&issue_id, action),
    )
    .await
}

#[tauri::command]
pub async fn resolve_reconcile_issues_batch(
    items: Vec<ReconcileBatchItem>,
    state: State<'_, TauriState>,
) -> Result<ReconcileBatchReport, DesktopError> {
    audited_blocking(
        "resolve_reconcile_issues_batch",
        format!("count={}", items.len()),
        reconcile_summary,
        &state,
        move |engine| engine.resolve_issues_batch(&items),
    )
    .await
}

#[tauri::command]
pub async fn move_addons(
    addon_ids: Vec<AddonId>,
    target_dir_type: AddonDirType,
    state: State<'_, TauriState>,
) -> Result<AddonBatchReport, DesktopError> {
    audited_blocking(
        "move_addons",
        format!("{} target={target_dir_type:?}", ids_detail(&addon_ids)),
        batch_summary,
        &state,
        move |engine| engine.move_addons(&addon_ids, target_dir_type),
    )
    .await
}

#[tauri::command]
pub async fn toggle_addons(
    addon_ids: Vec<AddonId>,
    enabled: bool,
    allow_workshop_dir: Option<bool>,
    state: State<'_, TauriState>,
) -> Result<AddonBatchReport, DesktopError> {
    let allow_workshop_dir = allow_workshop_dir.unwrap_or(false);
    let detail = format!(
        "{} enabled={enabled} allow_workshop_dir={allow_workshop_dir}",
        ids_detail(&addon_ids)
    );
    audited_blocking(
        "toggle_addons",
        detail,
        batch_summary,
        &state,
        move |engine| engine.toggle_addons(&addon_ids, enabled, allow_workshop_dir),
    )
    .await
}

#[tauri::command]
pub async fn preview_rename(
    rules: RenameRuleConfig,
    addon_ids: Vec<AddonId>,
    state: State<'_, TauriState>,
) -> Result<Vec<RenamePreviewItem>, DesktopError> {
    run_engine_blocking(&state, move |engine| {
        engine.preview_rename(&rules, &addon_ids)
    })
    .await
    .map_err(Into::into)
}

#[tauri::command]
pub async fn apply_renames(
    renames: Vec<(AddonId, String)>,
    state: State<'_, TauriState>,
) -> Result<AddonBatchReport, DesktopError> {
    let preview: Vec<String> = renames
        .iter()
        .take(20)
        .map(|(id, name)| format!("{id}->{name}"))
        .collect();
    let detail = format!("count={} renames=[{}]", renames.len(), preview.join(", "));
    audited_blocking(
        "apply_renames",
        detail,
        batch_summary,
        &state,
        move |engine| engine.apply_renames(&renames),
    )
    .await
}

#[tauri::command]
pub async fn delete_addons(
    addon_ids: Vec<AddonId>,
    delete_disk_file: bool,
    purge_known_record: bool,
    state: State<'_, TauriState>,
) -> Result<AddonBatchReport, DesktopError> {
    let detail = format!(
        "{} delete_disk_file={delete_disk_file} purge_known_record={purge_known_record}",
        ids_detail(&addon_ids)
    );
    audited_blocking(
        "delete_addons",
        detail,
        batch_summary,
        &state,
        move |engine| engine.delete_addons(&addon_ids, delete_disk_file, purge_known_record),
    )
    .await
}

#[tauri::command]
pub async fn safe_delete_obsolete_dependency(
    workshop_id: WorkshopId,
    delete_disk_file: bool,
    purge_known_record: bool,
    state: State<'_, TauriState>,
) -> Result<AddonBatchReport, DesktopError> {
    let detail = format!(
        "workshop_id={workshop_id} delete_disk_file={delete_disk_file} purge_known_record={purge_known_record}"
    );
    audited_blocking(
        "safe_delete_obsolete_dependency",
        detail,
        batch_summary,
        &state,
        move |engine| {
            engine.safe_delete_obsolete_dependency(
                workshop_id,
                delete_disk_file,
                purge_known_record,
            )
        },
    )
    .await
}

#[tauri::command]
pub async fn search_by_map_code(
    query: String,
    state: State<'_, TauriState>,
) -> Result<Vec<AddonSummary>, DesktopError> {
    state.engine.search_by_map_code(&query).map_err(Into::into)
}
