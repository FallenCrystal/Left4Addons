use serde::{Deserialize, Serialize};

/// 跨进程组件管理 Hook 协议版本。宿主与进程内 DLL 版本不一致时，宿主应触发安全卸载并重注新版 DLL。
pub const HOOK_PROTOCOL_VERSION: u32 = 9;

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

/// 严格按 Source 引擎 `tier0.dll!CCommandLine::ParseCommandLine` 引号与空白边界切分命令行参数。
///
/// 实测验证（`tier0\commandline.cpp`）：`tier0` 仅在参数起始位置遇到 `"` 时进入引号模式，
/// 且不会将 `\` 视作引号转义符（例如 `-game "G:\L4D2\left4dead2\" -insecure` 中的 `\"`
/// 依然闭合引号），从而与 32 位引擎内部命令行解析完全一致。
fn split_command_line_tokens_with_quote_meta(command_line: &str) -> Vec<(String, bool)> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut was_quoted = false;
    let mut token_started = false;

    for ch in command_line.chars() {
        if in_quotes {
            if ch == '"' {
                tokens.push((std::mem::take(&mut current), true));
                in_quotes = false;
                was_quoted = false;
                token_started = false;
            } else {
                current.push(ch);
            }
            continue;
        }

        if !token_started {
            if ch == '"' {
                in_quotes = true;
                was_quoted = true;
                token_started = true;
                continue;
            }
            if ch.is_whitespace() {
                continue;
            }
            current.push(ch);
            token_started = true;
            continue;
        }

        if ch.is_whitespace() {
            tokens.push((std::mem::take(&mut current), was_quoted));
            was_quoted = false;
            token_started = false;
        } else {
            current.push(ch);
        }
    }

    if token_started {
        tokens.push((current, was_quoted));
    }

    tokens
}

pub fn split_command_line_tokens(command_line: &str) -> Vec<String> {
    split_command_line_tokens_with_quote_meta(command_line)
        .into_iter()
        .map(|(tok, _)| tok)
        .collect()
}

/// 判断命令行参数列表中是否包含独立的、非引号包裹的 `-insecure` 启动标志
/// （第一项程序路径本身不计入启动标志，且拒绝 `+hostname "-insecure"` 等引号参数值误判）。
pub fn has_insecure_launch_flag(command_line: &str) -> bool {
    let tokens = split_command_line_tokens_with_quote_meta(command_line);
    if tokens.is_empty() {
        return false;
    }
    let start_idx = if !tokens[0].1 && tokens[0].0.eq_ignore_ascii_case("-insecure") {
        0
    } else {
        1
    };
    tokens[start_idx..]
        .iter()
        .any(|(tok, was_quoted)| !was_quoted && tok.eq_ignore_ascii_case("-insecure"))
}

/// 规范化 Windows 文件/目录路径（剥离 `\\?\UNC\` / `\\?\`，统一 `\`，折叠重复斜杠，去除非盘符末尾 `\`）。
pub fn normalize_win_vpk_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let mut replaced: String = trimmed
        .chars()
        .map(|c| if c == '/' { '\\' } else { c })
        .collect();

    let upper_prefix: String = replaced
        .chars()
        .take(8)
        .collect::<String>()
        .to_ascii_uppercase();
    if upper_prefix.starts_with(r"\\?\UNC\") {
        replaced = format!(r"\\{}", &replaced[8..]);
    } else if replaced.starts_with(r"\\?\") {
        replaced = replaced[4..].to_string();
    }

    let is_unc = replaced.starts_with(r"\\");
    let mut out = String::with_capacity(replaced.len());
    let mut prev_backslash = false;

    for (idx, ch) in replaced.chars().enumerate() {
        if ch == '\\' {
            if is_unc && idx < 2 {
                out.push('\\');
                prev_backslash = idx == 1;
                continue;
            }
            if !prev_backslash {
                out.push('\\');
                prev_backslash = true;
            }
        } else {
            out.push(ch);
            prev_backslash = false;
        }
    }

    while out.len() > 3 && out.ends_with('\\') {
        let bytes = out.as_bytes();
        if out.len() == 3 && bytes[1] == b':' {
            break;
        }
        out.pop();
    }

    out
}

/// 生成完整 Unicode 大小写折叠且将 `_dir.vpk` 归一为 `.vpk` 的路径比较键。
pub fn win_vpk_match_key(path: &str) -> String {
    let norm = normalize_win_vpk_path(path).to_lowercase();
    if let Some(stem) = norm.strip_suffix("_dir.vpk") {
        format!("{stem}.vpk")
    } else {
        norm
    }
}

pub fn win_vpk_paths_eq(a: &str, b: &str) -> bool {
    let ka = win_vpk_match_key(a);
    !ka.is_empty() && ka == win_vpk_match_key(b)
}

/// 按字符边界与目录分隔符边界（`\`）剥离忽略 Unicode 大小写的父目录前缀。
///
/// 绝不按原始字节长度对 UTF-8 字符串直接切片（避免 `求生之路.vpk` 等多字节路径触发 char boundary panic），
/// 同时严格要求前缀后紧跟 `\` 目录分隔符（避免 `...\addons` 误匹配同级 `...\addons_extra`）。
pub fn strip_win_dir_prefix<'a>(norm_path: &'a str, norm_prefix: &str) -> Option<&'a str> {
    let clean_prefix = norm_prefix.trim_end_matches('\\');
    if clean_prefix.is_empty() {
        return None;
    }
    let mut path_chars = norm_path.char_indices();
    for p_ch in clean_prefix.chars() {
        let (_, ch) = path_chars.next()?;
        if ch != p_ch && !ch.to_lowercase().eq(p_ch.to_lowercase()) {
            return None;
        }
    }
    let (sep_idx, sep_ch) = path_chars.next()?;
    if sep_ch != '\\' {
        return None;
    }
    let rest = &norm_path[sep_idx + 1..];
    (!rest.is_empty()).then_some(rest)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(test, derive(ts_rs::TS))]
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
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum GameSessionPhase {
    #[default]
    Unknown,
    MainMenu,
    LoadingMap,
    InGame,
}

impl GameSessionPhase {
    pub fn from_connection(is_connected: bool, is_in_game: bool) -> Self {
        if is_in_game {
            Self::InGame
        } else if is_connected {
            Self::LoadingMap
        } else {
            Self::MainMenu
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields = nullable))]
#[serde(rename_all = "camelCase")]
pub struct GameInstanceStatus {
    #[serde(default)]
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
    #[cfg_attr(test, ts(as = "Option<u8>", optional))]
    pub sv_pure_level: u8,
    #[serde(default)]
    #[cfg_attr(test, ts(as = "Option<bool>", optional))]
    pub server_vanilla_mode: bool,
    #[serde(default)]
    #[cfg_attr(test, ts(as = "Option<bool>", optional))]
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
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields = nullable))]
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
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct HotplugSyncReport {
    #[serde(default)]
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
    #[serde(default)]
    pub pid: u32,
    #[serde(default)]
    pub protocol_version: u32,
    #[serde(default)]
    pub insecure_verified: bool,
    #[serde(default)]
    pub is_connected: bool,
    #[serde(default)]
    pub is_in_game: bool,
    #[serde(default)]
    pub level_name: String,
    #[serde(default)]
    pub level_name_short: String,
    #[serde(default)]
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
        GameSessionPhase::from_connection(self.is_connected, self.is_in_game)
    }

    /// 当前连接的服务器是否通过 `addonconfig.cfg` (`SVC_ServerInfo::m_bIsVanilla` / `RestrictAddons`，
    /// 如默认对抗/清道夫/写实对抗或 `l4d2_addons_eclipse`) 或 `sv_pure` (`1`/`2`) 禁止第三方替换模组。
    pub fn addons_restricted_by_server(&self) -> bool {
        self.is_connected && (self.server_vanilla_mode || self.sv_pure_level > 0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotplugMapState {
    pub phase: GameSessionPhase,
    pub level_name_short: String,
    #[serde(default)]
    pub game_mode: Option<String>,
}

impl HotplugMapState {
    pub fn matches(
        &self,
        phase: GameSessionPhase,
        level_name_short: &str,
        game_mode: &str,
    ) -> bool {
        self.phase == phase
            && self
                .level_name_short
                .trim()
                .eq_ignore_ascii_case(level_name_short.trim())
            && self
                .game_mode
                .as_deref()
                .is_none_or(|mode| mode.trim().eq_ignore_ascii_case(game_mode.trim()))
    }
}

impl From<&HookRuntimeSnapshot> for HotplugMapState {
    fn from(snapshot: &HookRuntimeSnapshot) -> Self {
        Self {
            phase: snapshot.session_phase(),
            level_name_short: snapshot.level_name_short.clone(),
            game_mode: snapshot.is_connected.then(|| snapshot.game_mode.clone()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum HotplugVpkScope {
    Global,
    Mode,
    Selective { maps: Vec<String> },
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotplugVpkScopeEntry {
    pub path: String,
    pub scope: HotplugVpkScope,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HotplugApplyOptions {
    pub expected_map: Option<HotplugMapState>,
    pub temporary_restore: bool,
    /// Reload hints include an earlier removal that already changed the active mounts.
    pub pre_unmount_applied: bool,
    pub vpk_scopes: Vec<HotplugVpkScopeEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum HookRpcRequest {
    GetStatus,
    UnmountVpks {
        paths: Vec<String>,
        #[serde(default = "crate::default_true")]
        record_session_unmount: bool,
        #[serde(default)]
        expected_map: Option<HotplugMapState>,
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
        #[serde(default)]
        options: HotplugApplyOptions,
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
    MapChanged,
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
        // Trailing backslash inside quoted directory argument MUST NOT invert quote parity:
        assert!(has_insecure_launch_flag(
            r#""G:\SteamLibrary\Left 4 Dead 2\left4dead2.exe" -game "G:\SteamLibrary\Left 4 Dead 2\left4dead2\" -insecure -novid"#
        ));
        assert!(!has_insecure_launch_flag(
            r#""G:\SteamLibrary\Left 4 Dead 2\left4dead2.exe" -steam -game "G:\SteamLibrary\Left 4 Dead 2\left4dead2\" +hostname "my -insecure server""#
        ));
        assert!(!has_insecure_launch_flag(
            r#"left4dead2.exe -steam +sv_search_key "-insecure""#
        ));
        // Mid-token quotes do not enter quote mode in `tier0!CCommandLine::ParseCommandLine`:
        assert!(has_insecure_launch_flag(
            r#"left4dead2.exe +foo"bar -insecure"#
        ));
    }

    #[test]
    fn strip_win_dir_prefix_is_utf8_safe_and_enforces_dir_boundary() {
        let addons = normalize_win_vpk_path(r"D:\Steam\left4dead2\addons");
        let workshop = normalize_win_vpk_path(r"D:\Steam\left4dead2\addons\workshop");
        let cjk_vpk = normalize_win_vpk_path(r"D:\Steam\left4dead2\addons\求生之路.vpk");
        let sibling_vpk = normalize_win_vpk_path(r"D:\Steam\left4dead2\addons_extra\mod.vpk");
        let cyrillic_dir = normalize_win_vpk_path(r"Д:\Игры\left4dead2\addons");
        let cyrillic_vpk = normalize_win_vpk_path(r"д:\игры\left4dead2\addons\skin.vpk");

        // Must never panic when workshop prefix byte length lands mid-UTF8 character in `求生之路.vpk`!
        assert_eq!(strip_win_dir_prefix(&cjk_vpk, &workshop), None);
        assert_eq!(
            strip_win_dir_prefix(&cjk_vpk, &addons),
            Some("求生之路.vpk")
        );
        assert_eq!(strip_win_dir_prefix(&sibling_vpk, &addons), None);
        assert_eq!(
            strip_win_dir_prefix(&cyrillic_vpk, &cyrillic_dir),
            Some("skin.vpk")
        );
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
            options: HotplugApplyOptions {
                expected_map: Some(HotplugMapState {
                    phase: GameSessionPhase::InGame,
                    level_name_short: "c1m1_hotel".into(),
                    game_mode: Some("coop".into()),
                }),
                temporary_restore: true,
                pre_unmount_applied: true,
                vpk_scopes: vec![HotplugVpkScopeEntry {
                    path: r"G:\L4D2\left4dead2\addons\new.vpk".into(),
                    scope: HotplugVpkScope::Global,
                }],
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
