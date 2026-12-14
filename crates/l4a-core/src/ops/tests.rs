use super::naming::sanitize_vpk_filename_with_options;
use super::*;
use crate::db::LocalDb;
use crate::scanner::scan_workspace;
use l4a_protocol::{
    AddonDirType, AddonOperationOutcome, AppConfig, InvalidCharReplace, RenameRuleConfig,
    WorkshopId,
};
use std::fs;
use std::path::Path;

#[test]
fn cleanup_converts_fullwidth_replaces_dots_and_cleans_non_ascii() {
    let mut rules = RenameRuleConfig {
        clean_non_ascii: true,
        ..Default::default()
    };
    for (replacement, expected) in [
        (InvalidCharReplace::Space, "[Pack]_Map (v2_4)_ Part!.vpk"),
        (
            InvalidCharReplace::Underscore,
            "[Pack]_Map (v2_4)___Part!.vpk",
        ),
        (InvalidCharReplace::Empty, "[Pack]_Map (v2_4)_Part!.vpk"),
    ] {
        rules.invalid_char_replace = replacement;
        assert_eq!(
            sanitize_vpk_filename("  [Pack]_Map　（v2.4）：中文Part!.VPK  ", &rules),
            expected
        );
    }

    // Keeping dots and fullwidth disabled
    let raw_rules = RenameRuleConfig {
        convert_fullwidth_to_halfwidth: false,
        replace_dots: false,
        clean_non_ascii: false,
        ..Default::default()
    };
    assert_eq!(
        sanitize_vpk_filename("  Map（v2.4）：Part  One  ", &raw_rules),
        "Map（v2.4）：Part One.vpk"
    );

    // Rejects too-small non-zero max_filename_length, allows 0 and >= MIN_MAX_FILENAME_LENGTH
    assert!(validate_rename_rules(&RenameRuleConfig {
        max_filename_length: 0,
        ..Default::default()
    })
    .is_ok());
    assert!(validate_rename_rules(&RenameRuleConfig {
        max_filename_length: 5,
        ..Default::default()
    })
    .is_err());
    assert!(validate_rename_rules(&RenameRuleConfig {
        max_filename_length: l4a_protocol::MIN_MAX_FILENAME_LENGTH,
        ..Default::default()
    })
    .is_ok());
}

#[test]
fn rename_move_and_delete_preserve_and_cleanup_companion_dir_chunks() {
    let dir = tempfile::tempdir().unwrap();
    let loading = dir.path().join("loading");
    let workshop = dir.path().join("workshop");
    let cache = dir.path().join("cache");
    fs::create_dir_all(&loading).unwrap();
    fs::create_dir_all(&workshop).unwrap();
    fs::create_dir_all(&cache).unwrap();

    let dir_vpk = loading.join("multi_dir.vpk");
    l4a_vpk::write_vpk(
        &dir_vpk,
        &[l4a_vpk::VpkFileToWrite {
            ext: "txt".into(),
            path: "".into(),
            filename: "addoninfo".into(),
            content: br#""AddonInfo" { "addontitle" "Multi Volume" }"#.to_vec(),
        }],
    )
    .unwrap();
    fs::write(loading.join("multi_000.vpk"), b"CHUNK0").unwrap();
    fs::write(loading.join("multi_001.vpk"), b"CHUNK1").unwrap();

    let db = LocalDb::open(&dir.path().join("ops.db")).unwrap();
    let cfg = AppConfig {
        loading_dir: loading.to_string_lossy().into_owned(),
        workshop_dir: workshop.to_string_lossy().into_owned(),
        enable_dummy_bypass: false,
        ..Default::default()
    };

    scan_workspace(&db, &cfg, &cache).unwrap();
    let addon_id = db
        .list_addons()
        .unwrap()
        .into_iter()
        .find(|a| a.title == "Multi Volume")
        .unwrap()
        .id;

    let rename_report = apply_renames(
        &db,
        &cfg,
        &cache,
        &[(addon_id.clone(), "renamed_dir.vpk".into())],
    )
    .unwrap();
    assert_eq!(rename_report.items.len(), 1);
    assert_eq!(
        rename_report.items[0].outcome,
        AddonOperationOutcome::Applied
    );
    assert!(loading.join("renamed_dir.vpk").is_file());
    assert!(loading.join("renamed_000.vpk").is_file());
    assert!(loading.join("renamed_001.vpk").is_file());
    assert!(!loading.join("multi_dir.vpk").exists());
    assert!(!loading.join("multi_000.vpk").exists());
    assert!(!loading.join("multi_001.vpk").exists());

    let move_report = move_addons(
        &db,
        &cfg,
        &cache,
        std::slice::from_ref(&addon_id),
        AddonDirType::Workshop,
    )
    .unwrap();
    assert_eq!(move_report.items[0].outcome, AddonOperationOutcome::Applied);
    assert!(workshop.join("renamed_dir.vpk").is_file());
    assert!(workshop.join("renamed_000.vpk").is_file());
    assert!(workshop.join("renamed_001.vpk").is_file());
    assert!(!loading.join("renamed_dir.vpk").exists());
    assert!(!loading.join("renamed_000.vpk").exists());
    assert!(!loading.join("renamed_001.vpk").exists());

    let del_report = delete_addons(
        &db,
        &cfg,
        &cache,
        std::slice::from_ref(&addon_id),
        true,
        true,
    )
    .unwrap();
    assert_eq!(del_report.items[0].outcome, AddonOperationOutcome::Applied);
    assert!(!workshop.join("renamed_dir.vpk").exists());
    assert!(!workshop.join("renamed_000.vpk").exists());
    assert!(!workshop.join("renamed_001.vpk").exists());
}

#[test]
fn path_limit_clamps_utf8_bytes_without_splitting_chars_or_leaving_reserved_stems() {
    let rules = RenameRuleConfig {
        measure_utf8_path_limit: true,
        ..Default::default()
    };
    let long_dir = Path::new(
        "/home/player/.local/share/Steam/steamapps/common/Left 4 Dead 2/left4dead2/addons",
    );
    // Prefix "/home/.../addons/" is 81 bytes -> 46 bytes left for "<stem>.vpk" -> 42 bytes for stem.
    let name = build_target_vpk_name_in_dir(
        Some(WorkshopId::new(2814104912).unwrap()),
        Some("Campaigns"),
        "中文战役测试标题超级长一二三四五六七八九十",
        &rules,
        Some(long_dir),
    );
    let full = long_dir.join(&name);
    assert!(
        full.to_string_lossy().len() <= L4D2_MAX_ADDON_PATH_BYTES,
        "full path {} exceeded {} bytes",
        full.display(),
        L4D2_MAX_ADDON_PATH_BYTES
    );
    assert!(name.ends_with(".vpk"));

    // Truncating right onto a Windows reserved stem ("CON") must add '_' and still fit.
    let reserved_dir_str = "a".repeat(L4D2_MAX_ADDON_PATH_BYTES - 8); // 119 bytes + '/' = 120, leaving 7 bytes for "<stem>.vpk" -> 3 bytes stem
    let reserved_dir = Path::new(&reserved_dir_str);
    let reserved_name =
        sanitize_vpk_filename_in_dir("CON_long_addon_name.vpk", &rules, Some(reserved_dir));
    assert_eq!(reserved_name, "_CO.vpk");
    assert!(reserved_dir.join(&reserved_name).to_string_lossy().len() <= L4D2_MAX_ADDON_PATH_BYTES);

    // Trailing dots/spaces exposed after truncation must be stripped.
    let dot_dir_str = "b".repeat(L4D2_MAX_ADDON_PATH_BYTES - 10); // 117 + 1 = 118, leaving 5 bytes for stem
    let dot_dir = Path::new(&dot_dir_str);
    let no_dot_replace_rules = RenameRuleConfig {
        replace_dots: false,
        ..rules.clone()
    };
    let dot_name =
        sanitize_vpk_filename_in_dir("ab.. cdef.vpk", &no_dot_replace_rules, Some(dot_dir));
    assert_eq!(dot_name, "ab.vpk");
    let space_name = sanitize_vpk_filename_in_dir("ab cdef.vpk", &rules, Some(reserved_dir));
    assert_eq!(space_name, "ab.vpk");
}

#[test]
fn normalize_rename_rules_locks_utf8_on_non_windows() {
    let mut rules = RenameRuleConfig {
        measure_utf8_path_limit: false,
        ..Default::default()
    };
    normalize_rename_rules(&mut rules);
    if cfg!(target_os = "windows") {
        assert!(!rules.measure_utf8_path_limit);
    } else {
        assert!(rules.measure_utf8_path_limit);
    }
}

#[test]
fn apply_renames_preserves_dir_suffix_when_clamping_multi_volume_vpk() {
    let dir = tempfile::tempdir().unwrap();
    let base_len = dir.path().to_string_lossy().len();
    // Keep `nested` around ~98 bytes regardless of host temp dir length so `<stem>_dir.vpk`
    // triggers clamping while still leaving room within L4D2_MAX_ADDON_PATH_BYTES (127).
    let pad_len = 90usize.saturating_sub(base_len);
    let nested = if pad_len > 0 {
        dir.path().join("a".repeat(pad_len)).join("addons")
    } else {
        dir.path().join("addons")
    };
    let workshop = dir.path().join("workshop");
    let cache = dir.path().join("cache");
    fs::create_dir_all(&nested).unwrap();
    fs::create_dir_all(&workshop).unwrap();
    fs::create_dir_all(&cache).unwrap();

    let dir_vpk = nested.join("m_dir.vpk");
    l4a_vpk::write_vpk(
        &dir_vpk,
        &[l4a_vpk::VpkFileToWrite {
            ext: "txt".into(),
            path: "".into(),
            filename: "addoninfo".into(),
            content: br#""AddonInfo" { "addontitle" "Multi" }"#.to_vec(),
        }],
    )
    .unwrap();
    fs::write(nested.join("m_000.vpk"), b"CHUNK0").unwrap();

    let db = LocalDb::open(&dir.path().join("ops.db")).unwrap();
    let cfg = AppConfig {
        loading_dir: nested.to_string_lossy().into_owned(),
        workshop_dir: workshop.to_string_lossy().into_owned(),
        enable_dummy_bypass: false,
        ..Default::default()
    };
    scan_workspace(&db, &cfg, &cache).unwrap();
    let addon_id = db.list_addons().unwrap()[0].id.clone();

    let long_target = format!("{}_dir.vpk", "campaign".repeat(10));
    let report = apply_renames(&db, &cfg, &cache, &[(addon_id.clone(), long_target)]).unwrap();
    assert_eq!(report.items[0].outcome, AddonOperationOutcome::Applied);

    let updated = &db.list_addons().unwrap()[0];
    let fname = updated.current_file_name.as_deref().unwrap();
    assert!(fname.ends_with("_dir.vpk"));
    let full_path = nested.join(fname);
    assert!(full_path.is_file());
    assert!(
        measure_path_bytes(&full_path, cfg.rename_rules.measure_utf8_path_limit)
            <= L4D2_MAX_ADDON_PATH_BYTES
    );
    assert!(full_path.to_string_lossy().len() <= L4D2_MAX_ADDON_PATH_BYTES);

    // Also ensure max_filename_length preserves _dir when renaming a multi-volume VPK.
    let mut max_len_cfg = cfg.clone();
    max_len_cfg.rename_rules.max_filename_length = 16;
    let clamped_report = apply_renames(
        &db,
        &max_len_cfg,
        &cache,
        &[(addon_id, "very_long_campaign_dir.vpk".into())],
    )
    .unwrap();
    assert_eq!(
        clamped_report.items[0].outcome,
        AddonOperationOutcome::Applied
    );
    let updated2 = &db.list_addons().unwrap()[0];
    let fname2 = updated2.current_file_name.as_deref().unwrap();
    assert!(fname2.ends_with("_dir.vpk"));
    assert!(fname2.chars().count() <= 16);

    // Reserved stem with dots + _dir (when replace_dots = false) must still get '_' prefix.
    let dir_reserved = Path::new("/tmp/addons");
    let no_dots = RenameRuleConfig {
        replace_dots: false,
        ..Default::default()
    };
    assert_eq!(
        sanitize_vpk_filename_with_options("CON.1_dir.vpk", &no_dots, Some(dir_reserved), true),
        "_CON.1_dir.vpk"
    );

    // Leading dots with replace_dots = false + max_filename_length must not collapse _dir stem to "_dir.vpk".
    let no_dots_10 = RenameRuleConfig {
        replace_dots: false,
        max_filename_length: 10,
        ..Default::default()
    };
    assert_eq!(
        sanitize_vpk_filename_with_options("...abcdefgh_dir.vpk", &no_dots_10, None, true),
        "ab_dir.vpk"
    );

    // Reserved stem prefixing stays within max_filename_length and remains idempotent.
    let reserved_clamped = sanitize_vpk_filename("CON.12345.vpk", &no_dots_10);
    assert_eq!(reserved_clamped, "_CON.1.vpk");
    assert!(reserved_clamped.chars().count() <= 10);
    assert_eq!(
        sanitize_vpk_filename(&reserved_clamped, &no_dots_10),
        reserved_clamped
    );

    let no_dots_14 = RenameRuleConfig {
        replace_dots: false,
        max_filename_length: 14,
        ..Default::default()
    };
    let reserved_dir_clamped =
        sanitize_vpk_filename_with_options("CON.12345_dir.vpk", &no_dots_14, None, true);
    assert_eq!(reserved_dir_clamped, "_CON.1_dir.vpk");
    assert!(reserved_dir_clamped.chars().count() <= 14);
    assert_eq!(
        sanitize_vpk_filename_with_options(&reserved_dir_clamped, &no_dots_14, None, true),
        reserved_dir_clamped
    );
}
