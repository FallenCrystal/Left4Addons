use super::ids_detail;
use crate::audit::{
    folder_toggle_summary, load_priority_apply_summary, load_priority_state_summary,
    profile_summary,
};
use l4a_protocol::{
    AddonFolder, AddonId, BundleId, BundleRecord, FolderDeletePolicy, FolderId, FolderToggleReport,
    LoadPriorityApplyReport, LoadPriorityState, LoadoutProfile, ProfileApplyReport, ProfileId,
    SaveFolderRequest, TrackedCollectionRecord, WorkshopId,
};

tauri_cmds! {
    blocking rebuild_bundles() -> Vec<BundleRecord>,
        summary: |bundles| format!("bundles={}", bundles.len())
        => |engine| engine.rebuild_bundles();

    blocking create_manual_bundle(name: String, member_addon_ids: Vec<AddonId>) -> BundleRecord,
        detail: format!("name={name:?} {}", ids_detail(&member_addon_ids)),
        summary: |bundle| format!("bundle_id={:?}", bundle.id)
        => |engine| engine.create_manual_bundle(name, member_addon_ids);

    blocking set_bundle_locked(bundle_id: BundleId, locked: bool) -> (),
        detail: format!("bundle_id={bundle_id:?} locked={locked}")
        => |engine| engine.set_bundle_locked(&bundle_id, locked);

    blocking delete_bundle(bundle_id: BundleId) -> (),
        detail: format!("bundle_id={bundle_id:?}")
        => |engine| engine.delete_bundle(&bundle_id);

    async track_collection(collection_id: WorkshopId, auto_sync: bool) -> TrackedCollectionRecord,
        detail: format!("collection_id={collection_id} auto_sync={auto_sync}"),
        hydrate
        => |engine| engine.track_collection(collection_id, auto_sync);

    blocking untrack_collection(collection_id: WorkshopId) -> (),
        detail: format!("collection_id={collection_id}")
        => |engine| engine.untrack_collection(collection_id);

    blocking save_folder(request: SaveFolderRequest) -> AddonFolder,
        detail: format!(
            "folder_id={:?} parent_id={:?} name={:?} mode={:?}",
            request.id, request.parent_id, request.name, request.mode
        ),
        summary: |folder| format!("folder_id={:?}", folder.id)
        => |engine| engine.save_folder(request);

    blocking move_folder(folder_id: FolderId, parent_id: Option<FolderId>, sort_order: Option<i32>) -> AddonFolder,
        detail: format!("folder_id={folder_id:?} parent_id={parent_id:?} sort_order={sort_order:?}"),
        summary: |folder| format!("folder_id={:?}", folder.id)
        => |engine| engine.move_folder(&folder_id, parent_id.as_ref(), sort_order);

    blocking delete_folder(folder_id: FolderId, policy: Option<FolderDeletePolicy>) -> (),
        detail: format!("folder_id={folder_id:?} policy={:?}", policy.unwrap_or_default())
        => |engine| engine.delete_folder(&folder_id, policy.unwrap_or_default());

    blocking move_addons_to_folder(addon_ids: Vec<AddonId>, folder_id: Option<FolderId>) -> (),
        detail: format!("{} folder_id={folder_id:?}", ids_detail(&addon_ids))
        => |engine| engine.move_addons_to_folder(&addon_ids, folder_id.as_ref());

    blocking set_folder_addons(folder_id: FolderId, addon_ids: Vec<AddonId>) -> AddonFolder,
        detail: format!("folder_id={folder_id:?} {}", ids_detail(&addon_ids)),
        summary: |folder| format!("members={}", folder.addon_ids.len())
        => |engine| engine.set_folder_addons(&folder_id, &addon_ids);

    blocking toggle_folder(folder_id: FolderId, enabled: bool) -> FolderToggleReport,
        detail: format!("folder_id={folder_id:?} enabled={enabled}"),
        summary: folder_toggle_summary
        => |engine| engine.toggle_folder(&folder_id, enabled);

    blocking toggle_addons_in_folder(folder_id: FolderId, addon_ids: Vec<AddonId>, enabled: bool) -> FolderToggleReport,
        detail: format!("folder_id={folder_id:?} {} enabled={enabled}", ids_detail(&addon_ids)),
        summary: folder_toggle_summary
        => |engine| engine.toggle_addons_in_folder(&folder_id, &addon_ids, enabled);

    blocking roll_random_folder(folder_id: FolderId) -> FolderToggleReport,
        detail: format!("folder_id={folder_id:?}"),
        summary: folder_toggle_summary
        => |engine| engine.roll_random_folder(&folder_id);

    blocking import_collection_to_folder(collection_id: WorkshopId, parent_id: Option<FolderId>) -> AddonFolder,
        detail: format!("collection_id={collection_id} parent_id={parent_id:?}"),
        summary: |folder| format!("folder_id={:?} members={}", folder.id, folder.addon_ids.len())
        => |engine| engine.import_collection_to_folder(collection_id, parent_id.as_ref());

    blocking save_profile(profile: LoadoutProfile) -> LoadoutProfile,
        detail: format!(
            "profile_id={:?} name={:?} enabled_addons={}",
            profile.id,
            profile.name,
            profile.enabled_addon_ids.len()
        )
        => |engine| engine.save_profile(profile);

    blocking delete_profile(profile_id: ProfileId) -> (),
        detail: format!("profile_id={profile_id:?}")
        => |engine| engine.delete_profile(&profile_id);

    blocking apply_profile(profile_id: ProfileId) -> ProfileApplyReport,
        detail: format!("profile_id={profile_id:?}"),
        summary: profile_summary
        => |engine| engine.apply_profile(&profile_id);

    blocking set_addon_load_order(addon_ids: Vec<AddonId>) -> LoadPriorityApplyReport,
        detail: ids_detail(&addon_ids),
        summary: load_priority_apply_summary
        => |engine| engine.set_addon_load_order(&addon_ids);

    blocking reset_addon_load_order() -> LoadPriorityState,
        summary: load_priority_state_summary
        => |engine| engine.reset_addon_load_order();
}
