use super::ffi::{bridge_library_name, default_hooks_dir, resolve_bridge_library_path};
use super::parse_sdk_item_value;
use serde_json::json;
use tempfile::tempdir;

#[test]
fn parse_sdk_item_value_accepts_l4d2_or_unset_and_rejects_other_apps() {
    let l4d2 = parse_sdk_item_value(&json!({
        "publishedfileid": "2814104912",
        "consumer_app_id": 550,
        "title": "L4D2 Campaign"
    }));
    assert!(l4d2.is_some());

    let unset = parse_sdk_item_value(&json!({
        "publishedfileid": "2814104912",
        "consumer_app_id": null,
        "title": "Unset App ID"
    }));
    assert!(unset.is_some());

    let foreign = parse_sdk_item_value(&json!({
        "publishedfileid": "400099999",
        "consumer_app_id": 4000,
        "title": "Garry's Mod Addon"
    }));
    assert!(foreign.is_none());
}

#[test]
fn resolves_bridge_library_from_l4a_hooks_dir_and_fallback() {
    let dir = tempdir().unwrap();
    let exe_dir = dir.path().join("app");
    let primary_hooks = default_hooks_dir(&exe_dir);
    assert_eq!(primary_hooks, exe_dir.join("l4a").join("hooks"));

    // Old `./steam/<bridge>` layout must not be matched.
    let legacy_steam_dir = exe_dir.join("steam");
    std::fs::create_dir_all(&legacy_steam_dir).unwrap();
    std::fs::write(legacy_steam_dir.join(bridge_library_name()), b"legacy").unwrap();

    let fallback_hooks = dir.path().join("runtime-l4a").join("hooks");
    let search_dirs = vec![primary_hooks.clone(), fallback_hooks.clone()];
    assert_eq!(
        resolve_bridge_library_path(&search_dirs),
        Err(primary_hooks.join(bridge_library_name()))
    );

    std::fs::create_dir_all(&fallback_hooks).unwrap();
    let fallback_file = fallback_hooks.join(bridge_library_name());
    std::fs::write(&fallback_file, b"fallback").unwrap();
    assert_eq!(
        resolve_bridge_library_path(&search_dirs),
        Ok(std::path::absolute(&fallback_file).unwrap())
    );

    std::fs::create_dir_all(&primary_hooks).unwrap();
    let primary_file = primary_hooks.join(bridge_library_name());
    std::fs::write(&primary_file, b"primary").unwrap();
    assert_eq!(
        resolve_bridge_library_path(&search_dirs),
        Ok(std::path::absolute(&primary_file).unwrap())
    );
}
