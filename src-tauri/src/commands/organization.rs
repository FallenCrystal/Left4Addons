use super::{audited_blocking, ids_detail};
use crate::audit::{
    audited, folder_toggle_summary, load_priority_apply_summary, load_priority_state_summary,
    no_summary, profile_summary,
};
use crate::TauriState;
use l4a_protocol::{
    AddonFolder, AddonId, BundleId, BundleRecord, DesktopError, FolderDeletePolicy, FolderId,
    FolderToggleReport, LoadPriorityApplyReport, LoadPriorityState, LoadoutProfile,
    ProfileApplyReport, ProfileId, SaveFolderRequest, TrackedCollectionRecord, WorkshopId,
};
use tauri::State;

#[tauri::command]
pub async fn rebuild_bundles(
    state: State<'_, TauriState>,
) -> Result<Vec<BundleRecord>, DesktopError> {
    audited_blocking(
        "rebuild_bundles",
        String::new(),
        |bundles: &Vec<BundleRecord>| format!("bundles={}", bundles.len()),
        &state,
        |engine| engine.rebuild_bundles(),
    )
    .await
}

#[tauri::command]
pub async fn create_manual_bundle(
    name: String,
    member_addon_ids: Vec<AddonId>,
    state: State<'_, TauriState>,
) -> Result<BundleRecord, DesktopError> {
    audited_blocking(
        "create_manual_bundle",
        format!("name={name:?} {}", ids_detail(&member_addon_ids)),
        |bundle: &BundleRecord| format!("bundle_id={:?}", bundle.id),
        &state,
        move |engine| engine.create_manual_bundle(name, member_addon_ids),
    )
    .await
}

#[tauri::command]
pub async fn set_bundle_locked(
    bundle_id: BundleId,
    locked: bool,
    state: State<'_, TauriState>,
) -> Result<(), DesktopError> {
    audited_blocking(
        "set_bundle_locked",
        format!("bundle_id={bundle_id:?} locked={locked}"),
        no_summary,
        &state,
        move |engine| engine.set_bundle_locked(&bundle_id, locked),
    )
    .await
}

#[tauri::command]
pub async fn delete_bundle(
    bundle_id: BundleId,
    state: State<'_, TauriState>,
) -> Result<(), DesktopError> {
    audited_blocking(
        "delete_bundle",
        format!("bundle_id={bundle_id:?}"),
        no_summary,
        &state,
        move |engine| engine.delete_bundle(&bundle_id),
    )
    .await
}

#[tauri::command]
pub async fn track_collection(
    collection_id: WorkshopId,
    auto_sync: bool,
    state: State<'_, TauriState>,
) -> Result<TrackedCollectionRecord, DesktopError> {
    let record = audited(
        "track_collection",
        format!("collection_id={collection_id} auto_sync={auto_sync}"),
        no_summary,
        state.engine.track_collection(collection_id, auto_sync),
    )
    .await?;
    crate::spawn_workshop_hydration(&state.engine);
    Ok(record)
}

#[tauri::command]
pub async fn untrack_collection(
    collection_id: WorkshopId,
    state: State<'_, TauriState>,
) -> Result<(), DesktopError> {
    audited_blocking(
        "untrack_collection",
        format!("collection_id={collection_id}"),
        no_summary,
        &state,
        move |engine| engine.untrack_collection(collection_id),
    )
    .await
}

#[tauri::command]
pub async fn save_folder(
    request: SaveFolderRequest,
    state: State<'_, TauriState>,
) -> Result<AddonFolder, DesktopError> {
    audited_blocking(
        "save_folder",
        format!(
            "folder_id={:?} parent_id={:?} name={:?} mode={:?}",
            request.id, request.parent_id, request.name, request.mode
        ),
        |folder: &AddonFolder| format!("folder_id={:?}", folder.id),
        &state,
        move |engine| engine.save_folder(request),
    )
    .await
}

#[tauri::command]
pub async fn move_folder(
    folder_id: FolderId,
    parent_id: Option<FolderId>,
    sort_order: Option<i32>,
    state: State<'_, TauriState>,
) -> Result<AddonFolder, DesktopError> {
    audited_blocking(
        "move_folder",
        format!("folder_id={folder_id:?} parent_id={parent_id:?} sort_order={sort_order:?}"),
        |folder: &AddonFolder| format!("folder_id={:?}", folder.id),
        &state,
        move |engine| engine.move_folder(&folder_id, parent_id.as_ref(), sort_order),
    )
    .await
}

#[tauri::command]
pub async fn delete_folder(
    folder_id: FolderId,
    policy: Option<FolderDeletePolicy>,
    state: State<'_, TauriState>,
) -> Result<(), DesktopError> {
    let policy = policy.unwrap_or_default();
    audited_blocking(
        "delete_folder",
        format!("folder_id={folder_id:?} policy={policy:?}"),
        no_summary,
        &state,
        move |engine| engine.delete_folder(&folder_id, policy),
    )
    .await
}

#[tauri::command]
pub async fn move_addons_to_folder(
    addon_ids: Vec<AddonId>,
    folder_id: Option<FolderId>,
    state: State<'_, TauriState>,
) -> Result<(), DesktopError> {
    audited_blocking(
        "move_addons_to_folder",
        format!("{} folder_id={folder_id:?}", ids_detail(&addon_ids)),
        no_summary,
        &state,
        move |engine| engine.move_addons_to_folder(&addon_ids, folder_id.as_ref()),
    )
    .await
}

#[tauri::command]
pub async fn set_folder_addons(
    folder_id: FolderId,
    addon_ids: Vec<AddonId>,
    state: State<'_, TauriState>,
) -> Result<AddonFolder, DesktopError> {
    audited_blocking(
        "set_folder_addons",
        format!("folder_id={folder_id:?} {}", ids_detail(&addon_ids)),
        |folder: &AddonFolder| format!("members={}", folder.addon_ids.len()),
        &state,
        move |engine| engine.set_folder_addons(&folder_id, &addon_ids),
    )
    .await
}

#[tauri::command]
pub async fn toggle_folder(
    folder_id: FolderId,
    enabled: bool,
    state: State<'_, TauriState>,
) -> Result<FolderToggleReport, DesktopError> {
    audited_blocking(
        "toggle_folder",
        format!("folder_id={folder_id:?} enabled={enabled}"),
        folder_toggle_summary,
        &state,
        move |engine| engine.toggle_folder(&folder_id, enabled),
    )
    .await
}

#[tauri::command]
pub async fn toggle_addons_in_folder(
    folder_id: FolderId,
    addon_ids: Vec<AddonId>,
    enabled: bool,
    state: State<'_, TauriState>,
) -> Result<FolderToggleReport, DesktopError> {
    let detail = format!(
        "folder_id={folder_id:?} {} enabled={enabled}",
        ids_detail(&addon_ids)
    );
    audited_blocking(
        "toggle_addons_in_folder",
        detail,
        folder_toggle_summary,
        &state,
        move |engine| engine.toggle_addons_in_folder(&folder_id, &addon_ids, enabled),
    )
    .await
}

#[tauri::command]
pub async fn roll_random_folder(
    folder_id: FolderId,
    state: State<'_, TauriState>,
) -> Result<FolderToggleReport, DesktopError> {
    audited_blocking(
        "roll_random_folder",
        format!("folder_id={folder_id:?}"),
        folder_toggle_summary,
        &state,
        move |engine| engine.roll_random_folder(&folder_id),
    )
    .await
}

#[tauri::command]
pub async fn import_collection_to_folder(
    collection_id: WorkshopId,
    parent_id: Option<FolderId>,
    state: State<'_, TauriState>,
) -> Result<AddonFolder, DesktopError> {
    audited_blocking(
        "import_collection_to_folder",
        format!("collection_id={collection_id} parent_id={parent_id:?}"),
        |folder: &AddonFolder| {
            format!(
                "folder_id={:?} members={}",
                folder.id,
                folder.addon_ids.len()
            )
        },
        &state,
        move |engine| engine.import_collection_to_folder(collection_id, parent_id.as_ref()),
    )
    .await
}

#[tauri::command]
pub async fn save_profile(
    profile: LoadoutProfile,
    state: State<'_, TauriState>,
) -> Result<LoadoutProfile, DesktopError> {
    let detail = format!(
        "profile_id={:?} name={:?} enabled_addons={}",
        profile.id,
        profile.name,
        profile.enabled_addon_ids.len()
    );
    audited_blocking("save_profile", detail, no_summary, &state, move |engine| {
        engine.save_profile(profile)
    })
    .await
}

#[tauri::command]
pub async fn delete_profile(
    profile_id: ProfileId,
    state: State<'_, TauriState>,
) -> Result<(), DesktopError> {
    audited_blocking(
        "delete_profile",
        format!("profile_id={profile_id:?}"),
        no_summary,
        &state,
        move |engine| engine.delete_profile(&profile_id),
    )
    .await
}

#[tauri::command]
pub async fn apply_profile(
    profile_id: ProfileId,
    state: State<'_, TauriState>,
) -> Result<ProfileApplyReport, DesktopError> {
    audited_blocking(
        "apply_profile",
        format!("profile_id={profile_id:?}"),
        profile_summary,
        &state,
        move |engine| engine.apply_profile(&profile_id),
    )
    .await
}

#[tauri::command]
pub async fn set_addon_load_order(
    addon_ids: Vec<AddonId>,
    state: State<'_, TauriState>,
) -> Result<LoadPriorityApplyReport, DesktopError> {
    audited_blocking(
        "set_addon_load_order",
        ids_detail(&addon_ids),
        load_priority_apply_summary,
        &state,
        move |engine| engine.set_addon_load_order(&addon_ids),
    )
    .await
}

#[tauri::command]
pub async fn reset_addon_load_order(
    state: State<'_, TauriState>,
) -> Result<LoadPriorityState, DesktopError> {
    audited_blocking(
        "reset_addon_load_order",
        String::new(),
        load_priority_state_summary,
        &state,
        |engine| engine.reset_addon_load_order(),
    )
    .await
}
