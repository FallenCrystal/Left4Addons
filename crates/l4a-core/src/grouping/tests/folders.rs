use super::make_addon;
use crate::db::LocalDb;
use crate::error::CoreError;
use crate::grouping::{
    create_manual_bundle, execute_folder_toggle_plan, plan_roll_random_folder,
    plan_toggle_addons_in_folder, plan_toggle_folder, rebuild_auto_bundles,
};
use crate::scanner::scan_workspace;
use l4a_protocol::AddonDirType::{Loading, Workshop};
use l4a_protocol::FolderMode::{Lockstep, Normal, Single, SingleRandom};
use l4a_protocol::{
    AddonDirType, AddonFolder, AddonId, AddonOperationOutcome, AddonSummary, AppConfig, BundleId,
    BundleKind, BundleRecord, FolderDeletePolicy, FolderId, FolderMode, InstallState,
    SaveFolderRequest, TrackedCollectionRecord, WorkshopId,
};
use std::fs;
use std::slice::from_ref;
use tempfile::tempdir;

fn make_ws_addon(wid_num: u64, dir: AddonDirType, enabled: bool) -> AddonSummary {
    let mut addon = make_addon(
        &format!("ws:{wid_num}"),
        Some(wid_num),
        &format!("{wid_num}.vpk"),
        Some(&format!("ws:{wid_num}")),
        None,
        &[],
        &[],
    );
    addon.primary_dir = Some(dir);
    addon.enabled = enabled;
    addon
}

fn seed_addons<const N: usize>(
    db: &LocalDb,
    specs: [(u64, AddonDirType, bool); N],
) -> [AddonId; N] {
    specs.map(|(wid, dir, en)| {
        let a = make_ws_addon(wid, dir, en);
        db.upsert_addon(&a).unwrap();
        a.id
    })
}

fn mk_folder(db: &LocalDb, parent: Option<&FolderId>, name: &str, mode: FolderMode) -> AddonFolder {
    db.save_folder(&SaveFolderRequest {
        id: None,
        parent_id: parent.cloned(),
        name: name.into(),
        mode,
        color: None,
        note: String::new(),
        sort_order: None,
    })
    .unwrap()
}

fn folder_addons(db: &LocalDb, id: &FolderId) -> Vec<AddonId> {
    db.get_folder(id).unwrap().unwrap().addon_ids
}

fn mk_bundle(id: &str, members: Vec<AddonId>) -> BundleRecord {
    BundleRecord {
        id: BundleId::new(id).unwrap(),
        name: id.into(),
        kind: BundleKind::CampaignParts,
        locked: false,
        member_addon_ids: members,
        maps: vec![],
        cover_image: None,
    }
}

#[test]
fn folder_tree_crud_cycle_rejection_sort_rebasing_and_delete_cleanup() {
    let db = LocalDb::open_in_memory().unwrap();
    let [a1, a2] = seed_addons(&db, [(1, Loading, true), (2, Loading, true)]);

    let root = mk_folder(&db, None, "Campaigns", Normal);
    let sib = mk_folder(&db, Some(&root.id), "Existing", Normal);
    let child = mk_folder(&db, Some(&root.id), "Coop", Normal);
    let grand1 = mk_folder(&db, Some(&child.id), "Alpha", Normal);
    let grand2 = mk_folder(&db, Some(&child.id), "Beta", Normal);

    assert!(db.move_folder(&root.id, Some(&grand1.id), None).is_err());
    db.move_addons_to_folder(from_ref(&a1), Some(&child.id))
        .unwrap();
    db.move_addons_to_folder(from_ref(&a2), Some(&grand1.id))
        .unwrap();

    db.delete_folder(&child.id, FolderDeletePolicy::PromoteChildren)
        .unwrap();
    let folders = db.list_folders().unwrap();
    let sib_after = folders.iter().find(|f| f.id == sib.id).unwrap();
    let g1_after = folders.iter().find(|f| f.id == grand1.id).unwrap();
    let g2_after = folders.iter().find(|f| f.id == grand2.id).unwrap();
    assert_eq!(g1_after.parent_id.as_ref(), Some(&root.id));
    assert!(g1_after.sort_order > sib_after.sort_order);
    assert_eq!(g2_after.sort_order, g1_after.sort_order + 1);

    db.set_folder_last_enabled(&root.id, from_ref(&a1)).unwrap();
    db.save_bundle(&BundleRecord {
        id: BundleId::new("manual_solo").unwrap(),
        name: "Solo Manual".into(),
        kind: BundleKind::Manual,
        locked: true,
        member_addon_ids: vec![a1.clone()],
        maps: vec![],
        cover_image: None,
    })
    .unwrap();
    db.delete_addon_record(&a1).unwrap();
    assert!(!folder_addons(&db, &root.id).contains(&a1));
    assert!(db.list_bundles().unwrap().is_empty());

    db.delete_folder(&root.id, FolderDeletePolicy::UngroupSubtree)
        .unwrap();
    assert!(db.list_folders().unwrap().is_empty());
    assert_eq!(db.list_addons().unwrap().len(), 1);
}

#[test]
fn single_and_random_modes_treat_bundles_atomically_and_guard_workshop_targets() {
    let db = LocalDb::open_in_memory().unwrap();
    let [b1, b2, solo, ws_only] = seed_addons(
        &db,
        [
            (101, Loading, true),
            (102, Loading, true),
            (201, Loading, false),
            (301, Workshop, false),
        ],
    );

    let folder = mk_folder(&db, None, "Campaign Slot", SingleRandom);
    db.set_folder_addons(&folder.id, &[b1.clone(), solo.clone(), ws_only.clone()])
        .unwrap();
    db.save_bundle(&mk_bundle("bundle:camp", vec![b1.clone(), b2.clone()]))
        .unwrap();
    assert!(folder_addons(&db, &folder.id).contains(&b2));

    db.move_addons_to_folder(from_ref(&b1), None).unwrap();
    assert!(!folder_addons(&db, &folder.id).contains(&b2));
    let added = db
        .set_folder_addons(&folder.id, &[b1.clone(), solo.clone(), ws_only.clone()])
        .unwrap();
    assert!(added.addon_ids.contains(&b2));
    let removed = db
        .set_folder_addons(&folder.id, &[b2.clone(), solo.clone(), ws_only.clone()])
        .unwrap();
    assert!(!removed.addon_ids.contains(&b2));
    db.move_addons_to_folder(from_ref(&b1), Some(&folder.id))
        .unwrap();
    assert!(folder_addons(&db, &folder.id).contains(&b2));

    let ws_plan = plan_toggle_addons_in_folder(&db, &folder.id, from_ref(&ws_only), true).unwrap();
    assert!(ws_plan.to_enable.is_empty() && ws_plan.to_disable.is_empty());
    assert_eq!(ws_plan.skipped_workshop_only, vec![ws_only]);

    let roll1 = plan_roll_random_folder(&db, &folder.id, Some(0)).unwrap();
    assert_eq!(roll1.to_enable, vec![solo.clone()]);
    assert_eq!(roll1.to_disable, vec![b1.clone(), b2.clone()]);
    assert!(roll1.skipped_workshop_only.is_empty());

    seed_addons(
        &db,
        [
            (101, Loading, false),
            (102, Loading, false),
            (201, Loading, true),
        ],
    );
    db.set_folder_last_enabled(&folder.id, from_ref(&solo))
        .unwrap();

    // Passing multiple items or outsider IDs to a Single folder must never violate mutual exclusion
    let [outsider] = seed_addons(&db, [(909, Loading, false)]);
    let multi_plan = plan_toggle_addons_in_folder(
        &db,
        &folder.id,
        &[outsider.clone(), b1.clone(), solo.clone()],
        true,
    )
    .unwrap();
    assert_eq!(multi_plan.to_enable, vec![b1.clone(), b2.clone()]);
    assert_eq!(multi_plan.to_disable, vec![solo.clone()]);
    assert!(!multi_plan.selected_addon_ids.contains(&outsider));

    let outsider_only =
        plan_toggle_addons_in_folder(&db, &folder.id, from_ref(&outsider), true).unwrap();
    assert!(outsider_only.to_enable.is_empty() && outsider_only.to_disable.is_empty());

    let normal = mk_folder(&db, None, "Plain", Normal);
    assert!(plan_roll_random_folder(&db, &normal.id, Some(0)).is_err());

    let outer_rand = mk_folder(&db, None, "Outer Rand", SingleRandom);
    db.move_folder(&folder.id, Some(&outer_rand.id), None)
        .unwrap();
    let nested_roll = plan_roll_random_folder(&db, &outer_rand.id, Some(0)).unwrap();
    assert_eq!(nested_roll.to_enable, vec![b1, b2]);
    assert_eq!(nested_roll.to_disable, vec![solo.clone()]);

    db.upsert_addon(&make_ws_addon(201, Loading, false))
        .unwrap();
    assert_eq!(
        plan_toggle_folder(&db, &folder.id, true, None)
            .unwrap()
            .selected_addon_ids,
        vec![solo]
    );
}

#[test]
fn lockstep_parent_with_single_and_normal_descendants_preserves_rules_and_remembers() {
    let db = LocalDb::open_in_memory().unwrap();
    let [a1, theme, skin_a, skin_b, n1, n2, ws_enabled] = seed_addons(
        &db,
        [
            (1, Loading, true),
            (2, Loading, false),
            (3, Loading, false),
            (4, Loading, false),
            (5, Loading, false),
            (6, Loading, false),
            (7, Workshop, true),
        ],
    );

    let parent = mk_folder(&db, None, "Survivor Pack", Single);
    let pack_a = mk_folder(&db, Some(&parent.id), "Pack A", Normal);
    let pack_b = mk_folder(&db, Some(&parent.id), "Pack B", Lockstep);
    let slot = mk_folder(&db, Some(&pack_b.id), "Slot", SingleRandom);
    let slot_norm = mk_folder(&db, Some(&slot.id), "Nested Normal", Normal);
    db.set_folder_addons(&pack_a.id, from_ref(&a1)).unwrap();
    db.set_folder_addons(&pack_b.id, from_ref(&theme)).unwrap();
    db.set_folder_addons(
        &slot.id,
        &[skin_a.clone(), skin_b.clone(), ws_enabled.clone()],
    )
    .unwrap();
    db.set_folder_addons(&slot_norm.id, &[n1.clone(), n2.clone()])
        .unwrap();

    let off_a = plan_toggle_addons_in_folder(&db, &pack_a.id, from_ref(&a1), false).unwrap();
    assert_eq!(
        off_a.remember_updates,
        vec![(parent.id.clone(), vec![a1.clone()])]
    );

    // Toggling via Lockstep root ID or child Normal ID switches Single branch to n1 without force-enabling n2
    let pick_n1 = plan_toggle_addons_in_folder(&db, &pack_b.id, from_ref(&n1), true).unwrap();
    assert_eq!(pick_n1.to_enable, vec![theme.clone(), n1.clone()]);
    assert!(!pick_n1.selected_addon_ids.contains(&n2));
    assert_eq!(pick_n1.to_disable, vec![a1.clone()]);
    assert_eq!(pick_n1.skipped_workshop_only, vec![ws_enabled]);

    // Rolling a SingleRandom child inside a disabled Lockstep parent enables the entire Lockstep parent
    let roll_slot = plan_roll_random_folder(&db, &slot.id, Some(1)).unwrap();
    assert!(roll_slot.selected_addon_ids.contains(&theme));
    assert_eq!(roll_slot.folder_id, pack_b.id);

    // Toggling skin_b on and then switching parent back to pack_a records slot's active skin_b
    seed_addons(
        &db,
        [(1, Loading, false), (2, Loading, true), (4, Loading, true)],
    );
    let switch_to_a = plan_toggle_addons_in_folder(&db, &pack_a.id, from_ref(&a1), true).unwrap();
    assert!(switch_to_a
        .remember_updates
        .contains(&(slot.id.clone(), vec![skin_b.clone()])));

    let off_pack = plan_toggle_folder(&db, &slot.id, false, None).unwrap();
    assert_eq!(off_pack.folder_id, pack_b.id);
    assert_eq!(off_pack.to_disable, vec![theme, skin_b]);
}

#[test]
fn execute_plan_disables_before_enabling_and_skips_remember_on_failure() {
    let dir = tempdir().unwrap();
    let (loading, workshop, cache) = (
        dir.path().join("loading"),
        dir.path().join("workshop"),
        dir.path().join("cache"),
    );
    for p in [&loading, &workshop, &cache] {
        fs::create_dir_all(p).unwrap();
    }
    for (name, title) in [("old.vpk", "Old Skin"), ("new.vpk.disabled", "New Skin")] {
        l4a_vpk::write_vpk(
            loading.join(name),
            &[l4a_vpk::VpkFileToWrite {
                ext: "txt".into(),
                path: String::new(),
                filename: "addoninfo".into(),
                content: format!(r#""AddonInfo" {{ "addontitle" "{title}" }}"#).into_bytes(),
            }],
        )
        .unwrap();
    }

    let db = LocalDb::open(&dir.path().join("exec.db")).unwrap();
    let cfg = AppConfig {
        loading_dir: loading.to_string_lossy().into_owned(),
        workshop_dir: workshop.to_string_lossy().into_owned(),
        ..Default::default()
    };
    scan_workspace(&db, &cfg, &cache).unwrap();

    let addons = db.list_addons().unwrap();
    let old_id = addons.iter().find(|a| a.enabled).unwrap().id.clone();
    let new_id = addons.iter().find(|a| !a.enabled).unwrap().id.clone();
    let slot = mk_folder(&db, None, "M16", Single);
    db.set_folder_addons(&slot.id, &[old_id.clone(), new_id.clone()])
        .unwrap();
    db.set_folder_last_enabled(&slot.id, from_ref(&old_id))
        .unwrap();

    let plan = plan_toggle_addons_in_folder(&db, &slot.id, from_ref(&new_id), true).unwrap();
    let report = execute_folder_toggle_plan(&db, &cfg, &cache, plan, |id| {
        (id != &old_id)
            .then_some(())
            .ok_or_else(|| CoreError::Conflict("locked".into()))
    })
    .unwrap();

    assert_eq!(report.batch.items[0].addon_id, old_id);
    assert!(matches!(
        report.batch.items[0].outcome,
        AddonOperationOutcome::Failed { .. }
    ));
    assert_eq!(
        report.batch.items[1].outcome,
        AddonOperationOutcome::NotAttempted
    );
    assert!(loading.join("old.vpk").is_file() && loading.join("new.vpk.disabled").is_file());

    fs::rename(loading.join("old.vpk"), loading.join("old.vpk.disabled")).unwrap();
    scan_workspace(&db, &cfg, &cache).unwrap();
    assert_eq!(
        plan_toggle_folder(&db, &slot.id, true, None)
            .unwrap()
            .selected_addon_ids,
        vec![old_id]
    );
}

#[test]
fn import_collection_ignores_uninstalled_and_manual_bundle_prunes_overlapping_auto_bundle() {
    let db = LocalDb::open_in_memory().unwrap();
    let [p1, p2] = seed_addons(&db, [(501, Loading, true), (502, Loading, true)]);
    let mut uninstalled = make_ws_addon(503, Loading, false);
    uninstalled.install_state = InstallState::UninstalledKnown;
    uninstalled.primary_dir = None;
    db.upsert_addon(&uninstalled).unwrap();

    db.save_bundle(&mk_bundle("bundle:501", vec![p1.clone(), p2.clone()]))
        .unwrap();

    let col_id = WorkshopId::new(9999).unwrap();
    db.save_tracked_collection(&TrackedCollectionRecord {
        collection_id: col_id,
        title: "Coop Favorites".into(),
        description: None,
        member_workshop_ids: vec![WorkshopId::new(501).unwrap(), WorkshopId::new(503).unwrap()],
        auto_sync: true,
        last_synced_at: None,
        removed_upstream_ids: vec![],
    })
    .unwrap();

    let imported = db.import_collection_to_folder(col_id, None).unwrap();
    assert!(imported.addon_ids.contains(&p1) && imported.addon_ids.contains(&p2));
    assert!(!imported.addon_ids.contains(&uninstalled.id));
    assert_eq!(
        db.import_collection_to_folder(col_id, None).unwrap().id,
        imported.id
    );

    // Manual bundle over auto-bundle members replaces unlocked auto-bundle
    assert!(create_manual_bundle(&db, "   ".into(), vec![p1.clone(), p2.clone()]).is_err());
    let manual =
        create_manual_bundle(&db, "Custom Pack".into(), vec![p1.clone(), p2.clone()]).unwrap();
    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 1);
    assert_eq!(bundles[0].id, manual.id);
}
