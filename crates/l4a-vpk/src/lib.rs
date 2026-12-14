pub mod addonlist;
pub mod content;
pub mod dummy;
pub mod kv;
pub mod metadata;
pub mod reader;
pub mod writer;

pub use addonlist::{
    classify_vpk_entry_paths, inspect_hotplug_vpk_scopes, inspect_vpk_mount_scope,
    inspect_vpk_reload_hints, is_official_valve_map, normalize_addonlist_key,
    plan_in_game_vpk_mounts, plan_in_game_vpk_mounts_with_policy, vpk_backs_active_custom_map,
    AddonListFile, AddonListSource, InGameVpkMountPlan, ServerAddonPolicy, VpkMountScope,
};
pub use content::{detect_vpk_content_tags, inspect_vpk_content_tags};
pub use dummy::{generate_dummy_vpk, inspect_dummy_vpk, DummyInspection, DummyMetadata, DummySpec};
pub use kv::{parse_key_values, KvValue};
pub use metadata::{
    extract_addon_metadata, extract_mission_info_from_kv, find_vpk_image_key, AddonMetadata,
};
pub use reader::{
    parse_vpk, read_vpk_entry, read_vpk_entry_from_path, VpkArchive, VpkEntry, VpkReadError,
};
pub use writer::{write_vpk, VpkFileToWrite};
