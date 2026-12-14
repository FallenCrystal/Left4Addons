pub mod bridge;
pub mod discovery;
#[cfg(any(test, feature = "test-support"))]
pub mod mock;

pub use bridge::{
    BridgeDownloadStatus, BridgeError, DynamicSteamBridge, SteamBridge, SteamCapabilities,
    SubscribedItemInfo,
};
pub use discovery::{
    detect_l4d2_addons_path, detect_steam_exe_path, find_l4d2_addons_in_library,
    parse_library_folders_vdf, resolve_l4d2_game_paths, L4d2GamePaths,
};
#[cfg(any(test, feature = "test-support"))]
pub use mock::MockSteamBridge;
