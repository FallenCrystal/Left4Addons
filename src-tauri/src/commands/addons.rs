use super::ids_detail;
use crate::audit::{batch_summary, reconcile_summary};
use l4a_protocol::{
    AddonBatchReport, AddonDirType, AddonId, AddonSummary, DashboardSnapshot, IssueId,
    ReconcileAction, ReconcileBatchItem, ReconcileBatchReport, RenamePreviewItem, RenameRuleConfig,
    WorkshopId,
};

tauri_cmds! {
    blocking resolve_reconcile_issue(issue_id: IssueId, action: ReconcileAction) -> DashboardSnapshot,
        detail: format!("issue_id={issue_id:?} action={action:?}")
        => |engine| engine.resolve_issue(&issue_id, action);

    blocking resolve_reconcile_issues_batch(items: Vec<ReconcileBatchItem>) -> ReconcileBatchReport,
        detail: format!("count={}", items.len()),
        summary: reconcile_summary
        => |engine| engine.resolve_issues_batch(&items);

    blocking move_addons(addon_ids: Vec<AddonId>, target_dir_type: AddonDirType) -> AddonBatchReport,
        detail: format!("{} target={target_dir_type:?}", ids_detail(&addon_ids)),
        summary: batch_summary
        => |engine| engine.move_addons(&addon_ids, target_dir_type);

    blocking toggle_addons(addon_ids: Vec<AddonId>, enabled: bool, allow_workshop_dir: Option<bool>) -> AddonBatchReport,
        detail: format!(
            "{} enabled={enabled} allow_workshop_dir={}",
            ids_detail(&addon_ids),
            allow_workshop_dir.unwrap_or(false)
        ),
        summary: batch_summary
        => |engine| engine.toggle_addons(&addon_ids, enabled, allow_workshop_dir.unwrap_or(false));

    plain blocking preview_rename(rules: RenameRuleConfig, addon_ids: Vec<AddonId>) -> Vec<RenamePreviewItem>
        => |engine| engine.preview_rename(&rules, &addon_ids);

    blocking apply_renames(renames: Vec<(AddonId, String)>) -> AddonBatchReport,
        detail: {
            let preview: Vec<String> = renames
                .iter()
                .take(20)
                .map(|(id, name)| format!("{id}->{name}"))
                .collect();
            format!("count={} renames=[{}]", renames.len(), preview.join(", "))
        },
        summary: batch_summary
        => |engine| engine.apply_renames(&renames);

    blocking delete_addons(addon_ids: Vec<AddonId>, delete_disk_file: bool, purge_known_record: bool) -> AddonBatchReport,
        detail: format!(
            "{} delete_disk_file={delete_disk_file} purge_known_record={purge_known_record}",
            ids_detail(&addon_ids)
        ),
        summary: batch_summary
        => |engine| engine.delete_addons(&addon_ids, delete_disk_file, purge_known_record);

    blocking safe_delete_obsolete_dependency(workshop_id: WorkshopId, delete_disk_file: bool, purge_known_record: bool) -> AddonBatchReport,
        detail: format!(
            "workshop_id={workshop_id} delete_disk_file={delete_disk_file} purge_known_record={purge_known_record}"
        ),
        summary: batch_summary
        => |engine| engine.safe_delete_obsolete_dependency(workshop_id, delete_disk_file, purge_known_record);

    plain sync search_by_map_code(query: String) -> Vec<AddonSummary>
        => |engine| engine.search_by_map_code(&query);
}
