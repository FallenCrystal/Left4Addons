use serde::{Deserialize, Serialize};

/// 跨进程组件管理 Hook 协议版本。宿主与进程内 DLL 版本不一致时，宿主应触发安全卸载并重注新版 DLL。
pub const HOOK_PROTOCOL_VERSION: u32 = 4;

/// 进程内 32 位 DLL 暴露给远程安全脱钩兜底的导出符号名（`extern "system" fn(*mut c_void) -> u32`）。
pub const HOOK_UNHOOK_EXPORT_NAME: &str = "L4AGameHookUnhook";

pub fn hook_pipe_name(pid: u32) -> String {
    format!(r"\\.\pipe\Left4AddonsHook_{pid}")
}

pub fn hook_instance_mutex_name(pid: u32) -> String {
    format!(r"Local\L4AGameHookInstance_{pid}")
}

pub fn hook_ready_event_name(pid: u32) -> String {
    format!(r"Local\L4AGameHookReady_{pid}")
}

pub fn hook_failed_event_name(pid: u32) -> String {
    format!(r"Local\L4AGameHookFailed_{pid}")
}

pub fn hook_unhook_event_name(pid: u32) -> String {
    format!(r"Local\L4AGameHookUnhook_{pid}")
}

/// 判断路径是否为游戏官方基础分卷包（如 `left4dead2\pak01_dir.vpk`、`update\pak01_dir.vpk`、`left4dead2_dlc1\pak01_dir.vpk`），
/// 排除 `addons\` 目录下的第三方模组包。
///
/// 在单机/本地建主（`sv.IsActive() != 0`）模式下，`engine.dll!ShouldLoadAddons`（`+0x17B917`）会将非当前地图的
/// 第三方战役/模式包以 `PATH_ADD_TO_TAIL (1)` 挂载在全部官方 `pak01_dir.vpk` **之后**；首个官方基础分卷之前的区间
/// 才是当前会话真正覆盖生效的 `PATH_ADD_TO_HEAD (0)` 模组区间。
pub fn is_official_base_pak01_vpk(path: &str) -> bool {
    let norm = path.trim().replace('/', "\\").to_ascii_lowercase();
    if norm.is_empty() || norm.contains("\\addons\\") || norm.starts_with("addons\\") {
        return false;
    }
    let file_name = norm.rsplit('\\').next().unwrap_or(norm.as_str());
    file_name == "pak01_dir.vpk" || file_name == "pak01.vpk"
}

/// 返回 `mounted_vpks` 中排在首个官方基础 `pak01_dir.vpk` 之前的头部生效挂载切片（`PATH_ADD_TO_HEAD = 0`）。
/// 若列表中不存在官方基础 `pak01_dir.vpk`，则返回完整切片。
pub fn head_mounted_vpks(mounted_vpks: &[String]) -> &[String] {
    match mounted_vpks
        .iter()
        .position(|p| is_official_base_pak01_vpk(p))
    {
        Some(first_pak01_idx) => &mounted_vpks[..first_pak01_idx],
        None => mounted_vpks,
    }
}

/// 严格按命令行参数边界检测是否显式携带 `-insecure` 启动参数。
///
/// 避免仅靠子串匹配把诸如 `"D:\games-insecure\left4dead2.exe"` 或 `"-insecure_test"` 误判为 `-insecure`，
/// 这是防止向受 VAC 保护的正常游戏实例注入代码的硬性安全门禁。
pub fn split_command_line_tokens(command_line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut token_started = false;
    let mut chars = command_line.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                token_started = true;
            }
            '\\' if in_quotes => {
                if let Some(&'"') = chars.peek() {
                    current.push('"');
                    chars.next();
                } else {
                    current.push('\\');
                }
                token_started = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if token_started {
                    tokens.push(std::mem::take(&mut current));
                    token_started = false;
                }
            }
            c => {
                current.push(c);
                token_started = true;
            }
        }
    }

    if token_started {
        tokens.push(current);
    }

    tokens
}

/// 判断命令行参数列表中是否包含独立的 `-insecure` 标志（第一项程序路径本身不计入启动标志）。
pub fn has_insecure_launch_flag(command_line: &str) -> bool {
    let tokens = split_command_line_tokens(command_line);
    if tokens.is_empty() {
        return false;
    }
    let start_idx = if tokens[0].eq_ignore_ascii_case("-insecure") {
        0
    } else {
        1
    };
    tokens[start_idx..]
        .iter()
        .any(|tok| tok.eq_ignore_ascii_case("-insecure"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GameInstanceState {
    #[default]
    Stopped,
    Launching,
    WaitingForEngine,
    RunningSecured,
    ElevationRequired,
    RunningInsecureUnattached,
    ConnectingHook,
    HookReady,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GameSessionPhase {
    #[default]
    Unknown,
    MainMenu,
    LoadingMap,
    InGame,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GameInstanceStatus {
    pub state: GameInstanceState,
    #[serde(default)]
    pub phase: GameSessionPhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exe_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_exe_path: Option<String>,
    #[serde(default)]
    pub hook_dll_staged: bool,
    #[serde(default)]
    pub insecure_mode: bool,
    #[serde(default)]
    pub can_attach_hook: bool,
    #[serde(default)]
    pub hook_attached: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook_protocol_version: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_map: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_game_mode: Option<String>,
    #[serde(default)]
    pub sv_pure_level: u8,
    #[serde(default)]
    pub server_vanilla_mode: bool,
    #[serde(default)]
    pub addons_restricted_by_server: bool,
    #[serde(default)]
    pub mounted_vpk_count: usize,
    #[serde(default)]
    pub mounted_addon_vpks: Vec<String>,
    #[serde(default)]
    pub pending_main_menu_sync: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LaunchGameRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_args: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HotplugReloadHints {
    #[serde(default)]
    pub has_materials: bool,
    #[serde(default)]
    pub has_sounds: bool,
    #[serde(default)]
    pub has_soundscripts: bool,
    #[serde(default)]
    pub has_missions_or_modes: bool,
    #[serde(default)]
    pub has_scripts_or_hud: bool,
    #[serde(default)]
    pub has_models: bool,
    #[serde(default)]
    pub has_maps: bool,
    #[serde(default)]
    pub force_full_reload: bool,
}

impl HotplugReloadHints {
    pub fn merge(&mut self, other: &Self) {
        self.has_materials |= other.has_materials;
        self.has_sounds |= other.has_sounds;
        self.has_soundscripts |= other.has_soundscripts;
        self.has_missions_or_modes |= other.has_missions_or_modes;
        self.has_scripts_or_hud |= other.has_scripts_or_hud;
        self.has_models |= other.has_models;
        self.has_maps |= other.has_maps;
        self.force_full_reload |= other.force_full_reload;
    }

    pub fn full() -> Self {
        Self {
            has_materials: true,
            has_sounds: true,
            has_soundscripts: true,
            has_missions_or_modes: true,
            has_scripts_or_hud: true,
            has_models: false,
            has_maps: false,
            force_full_reload: true,
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.has_materials
            && !self.has_sounds
            && !self.has_soundscripts
            && !self.has_missions_or_modes
            && !self.has_scripts_or_hud
            && !self.has_models
            && !self.has_maps
            && !self.force_full_reload
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HotplugSyncReport {
    pub applied: bool,
    #[serde(default)]
    pub phase: GameSessionPhase,
    #[serde(default)]
    pub unmounted_vpks: Vec<String>,
    #[serde(default)]
    pub mounted_vpks: Vec<String>,
    #[serde(default)]
    pub executed_commands: Vec<String>,
    #[serde(default)]
    pub deferred_to_main_menu: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HookRuntimeSnapshot {
    pub pid: u32,
    pub protocol_version: u32,
    pub insecure_verified: bool,
    pub is_connected: bool,
    pub is_in_game: bool,
    pub level_name: String,
    pub level_name_short: String,
    pub mod_dir: String,
    #[serde(default)]
    pub mounted_vpks: Vec<String>,
    #[serde(default)]
    pub dirty_in_game: bool,
    #[serde(default)]
    pub sv_pure_level: u8,
    #[serde(default)]
    pub server_vanilla_mode: bool,
    #[serde(default)]
    pub game_mode: String,
}

impl HookRuntimeSnapshot {
    pub fn session_phase(&self) -> GameSessionPhase {
        if self.is_in_game {
            GameSessionPhase::InGame
        } else if self.is_connected {
            GameSessionPhase::LoadingMap
        } else {
            GameSessionPhase::MainMenu
        }
    }

    /// 当前连接的服务器是否通过 `addonconfig.cfg` (`SVC_ServerInfo::m_bIsVanilla` / `RestrictAddons`，
    /// 如默认对抗/清道夫/写实对抗或 `l4d2_addons_eclipse`) 或 `sv_pure` (`1`/`2`) 禁止第三方替换模组。
    pub fn addons_restricted_by_server(&self) -> bool {
        self.is_connected && (self.server_vanilla_mode || self.sv_pure_level > 0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum HookRpcRequest {
    GetStatus,
    UnmountVpks {
        paths: Vec<String>,
    },
    ApplyHotplug {
        #[serde(default)]
        unmount_vpks: Vec<String>,
        #[serde(default)]
        mount_vpks: Vec<String>,
        #[serde(default)]
        desired_enabled_addon_vpks: Vec<String>,
        #[serde(default)]
        hints: HotplugReloadHints,
    },
    Shutdown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "status",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum HookRpcResponse {
    Status {
        snapshot: HookRuntimeSnapshot,
    },
    Unmounted {
        #[serde(default)]
        unmounted_vpks: Vec<String>,
        snapshot: HookRuntimeSnapshot,
    },
    HotplugApplied {
        report: HotplugSyncReport,
        snapshot: HookRuntimeSnapshot,
    },
    ShuttingDown,
    Error {
        code: String,
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insecure_launch_flag_checks_exact_token_boundaries() {
        assert!(has_insecure_launch_flag(
            r#""G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2.exe" -steam -insecure -novid"#
        ));
        assert!(has_insecure_launch_flag("left4dead2.exe -INSECURE"));
        assert!(has_insecure_launch_flag("-insecure"));
        assert!(!has_insecure_launch_flag(
            r#""D:\Games\Left 4 Dead 2 -insecure\left4dead2.exe" -steam -novid"#
        ));
        assert!(!has_insecure_launch_flag(
            "left4dead2.exe -insecure_custom -novid"
        ));
        assert!(!has_insecure_launch_flag("left4dead2.exe -steam -console"));
    }

    #[test]
    fn rpc_messages_round_trip_cleanly() {
        let req = HookRpcRequest::ApplyHotplug {
            unmount_vpks: vec![r"G:\L4D2\left4dead2\addons\old.vpk".into()],
            mount_vpks: vec![r"G:\L4D2\left4dead2\addons\new.vpk".into()],
            desired_enabled_addon_vpks: vec![r"G:\L4D2\left4dead2\addons\new.vpk".into()],
            hints: HotplugReloadHints {
                has_materials: true,
                has_sounds: false,
                ..Default::default()
            },
        };
        let encoded = serde_json::to_string(&req).unwrap();
        let decoded: HookRpcRequest = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, req);
    }

    #[test]
    fn head_mounted_vpks_splits_active_head_from_local_server_tail_mounts() {
        let head_skin = r"G:\L4D2\left4dead2\addons\ak_skin.vpk".to_string();
        let custom_pak = r"G:\L4D2\left4dead2\addons\pak01_dir.vpk".to_string();
        let official_update = r"G:\L4D2\update\pak01_dir.vpk".to_string();
        let official_base = r"G:\L4D2\left4dead2\pak01_dir.vpk".to_string();
        let tail_campaign = r"G:\L4D2\left4dead2\addons\yichang.vpk".to_string();

        assert!(!is_official_base_pak01_vpk(&head_skin));
        assert!(!is_official_base_pak01_vpk(&custom_pak));
        assert!(is_official_base_pak01_vpk(&official_update));
        assert!(is_official_base_pak01_vpk(&official_base));

        let m_vpk_files = vec![
            head_skin.clone(),
            custom_pak.clone(),
            official_update,
            official_base,
            tail_campaign,
        ];
        assert_eq!(head_mounted_vpks(&m_vpk_files), &[head_skin, custom_pak]);
    }
}
