use serde::{Deserialize, Serialize};

/// 跨进程组件管理 Hook 协议版本。宿主与进程内 DLL 版本不一致时，宿主应触发安全卸载并重注新版 DLL。
pub const HOOK_PROTOCOL_VERSION: u32 = 3;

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_attach_hook: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HotplugReloadHints {
    #[serde(default)]
    pub has_materials: bool,
    #[serde(default)]
    pub has_sounds: bool,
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
}
