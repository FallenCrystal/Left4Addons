pub mod addonlist;
pub mod content;
pub mod dummy;
pub mod kv;
pub mod metadata;
pub mod mount_plan;
pub mod reader;
pub mod reload_hints;
pub mod writer;

pub use addonlist::{normalize_addonlist_key, AddonListFile, AddonListSource};
pub use content::{detect_vpk_content_tags, inspect_vpk_content_tags};
pub use dummy::{generate_dummy_vpk, inspect_dummy_vpk, DummyInspection, DummyMetadata, DummySpec};
pub use kv::{parse_key_values, KvValue};
pub use metadata::{
    extract_addon_metadata, extract_mission_info_from_kv, find_vpk_image_key, AddonMetadata,
};
pub use mount_plan::{
    inspect_hotplug_vpk_scopes, inspect_vpk_mount_scope, is_official_valve_map,
    plan_in_game_vpk_mounts, plan_in_game_vpk_mounts_with_policy, vpk_backs_active_custom_map,
    InGameVpkMountPlan, ServerAddonPolicy, VpkMountScope,
};
pub use reader::{
    parse_vpk, read_vpk_entry, read_vpk_entry_from_path, VpkArchive, VpkEntry, VpkReadError,
};
pub use reload_hints::{classify_vpk_entry_paths, inspect_vpk_reload_hints};
pub use writer::{write_vpk, VpkFileToWrite};
