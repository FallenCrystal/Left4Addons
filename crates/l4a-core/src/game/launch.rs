use l4a_protocol::{
    normalize_win_vpk_path, split_command_line_tokens, AppConfig, LaunchGameRequest,
};
use std::path::{Path, PathBuf};

pub(crate) fn collect_managed_vpk_dir_prefixes(
    cfg: &AppConfig,
    mod_dir: Option<&str>,
) -> Vec<String> {
    let mut prefixes = Vec::new();
    let mut push_dir = |raw: &str| {
        let norm = normalize_win_vpk_path(raw);
        if !norm.is_empty()
            && !prefixes
                .iter()
                .any(|existing: &String| existing.to_lowercase() == norm.to_lowercase())
        {
            prefixes.push(norm);
        }
        if !raw.trim().is_empty() {
            if let Ok(canon) = std::fs::canonicalize(raw.trim()) {
                let canon_norm = normalize_win_vpk_path(&canon.to_string_lossy());
                if !canon_norm.is_empty()
                    && !prefixes
                        .iter()
                        .any(|existing| existing.to_lowercase() == canon_norm.to_lowercase())
                {
                    prefixes.push(canon_norm);
                }
            }
        }
    };

    push_dir(&cfg.loading_dir);
    push_dir(&cfg.workshop_dir);
    if let Some(md) = mod_dir.map(str::trim).filter(|s| !s.is_empty()) {
        let norm_mod = normalize_win_vpk_path(md);
        if !norm_mod.is_empty() {
            push_dir(&format!(r"{norm_mod}\addons"));
            push_dir(&format!(r"{norm_mod}\addons\workshop"));
        }
    }
    prefixes
}

pub(crate) fn default_hooks_search_dirs(
    exe_dir: Option<&Path>,
    runtime_hooks_dir: &Path,
) -> Vec<PathBuf> {
    let mut dirs = Vec::with_capacity(2);
    if let Some(dir) = exe_dir {
        dirs.push(dir.join("l4a").join("hooks"));
    }
    if !dirs.iter().any(|d| d == runtime_hooks_dir) {
        dirs.push(runtime_hooks_dir.to_path_buf());
    }
    dirs
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn is_l4a_workspace_root(dir: &Path) -> bool {
    dir.join("crates")
        .join("l4a-game-hook")
        .join("Cargo.toml")
        .is_file()
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn resolve_hook_dll_source_from_dirs(
    hooks_dirs: &[PathBuf],
    exe_dir: &Path,
    cwd: Option<&Path>,
    allow_dev_workspace_fallback: bool,
) -> Option<PathBuf> {
    const DEV_GAME_HOOK_REL_PATHS: &[&str] = &[
        "l4a/hooks/l4a-game-hook.dll",
        "src-tauri/target/game-hook/i686-pc-windows-msvc/release/l4a_game_hook.dll",
        "src-tauri/target/game-hook/i686-pc-windows-msvc/debug/l4a_game_hook.dll",
        "src-tauri/target/game-hook/i686-pc-windows-gnu/release/l4a_game_hook.dll",
        "src-tauri/target/game-hook/i686-pc-windows-gnu/debug/l4a_game_hook.dll",
        "target/i686-pc-windows-msvc/release/l4a_game_hook.dll",
        "target/i686-pc-windows-msvc/debug/l4a_game_hook.dll",
        "target/i686-pc-windows-gnu/release/l4a_game_hook.dll",
        "target/i686-pc-windows-gnu/debug/l4a_game_hook.dll",
    ];

    for hooks_dir in hooks_dirs {
        let staged = hooks_dir.join("l4a-game-hook.dll");
        if staged.is_file() {
            return Some(staged);
        }
    }

    if !allow_dev_workspace_fallback {
        return None;
    }

    // 开发态回退：仅在确认命中 Left4Addons Cargo 工作区根目录时读取编译出的 32 位 DLL，避免越界向上加载
    for ancestor in exe_dir.ancestors().take(5) {
        if !is_l4a_workspace_root(ancestor) {
            continue;
        }
        for rel in DEV_GAME_HOOK_REL_PATHS {
            let candidate = ancestor.join(rel);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if let Some(cwd) = cwd {
        for ancestor in cwd.ancestors().take(3) {
            if !is_l4a_workspace_root(ancestor) {
                continue;
            }
            for rel in DEV_GAME_HOOK_REL_PATHS {
                let candidate = ancestor.join(rel);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    None
}

fn push_launch_tokens_dedup_flags(args: &mut Vec<String>, raw: &str) {
    let mut iter = split_command_line_tokens(raw).into_iter().peekable();
    while let Some(tok) = iter.next() {
        if tok.is_empty() || tok.eq_ignore_ascii_case("-steam") {
            continue;
        }
        if tok.eq_ignore_ascii_case("-game")
            && iter
                .peek()
                .is_some_and(|next| next.eq_ignore_ascii_case("left4dead2"))
        {
            iter.next();
            continue;
        }
        if (tok.eq_ignore_ascii_case("-insecure")
            || tok.eq_ignore_ascii_case("-novid")
            || tok.eq_ignore_ascii_case("-console"))
            && args
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&tok))
        {
            continue;
        }
        args.push(tok);
    }
}

pub fn build_user_extra_tokens(cfg: &AppConfig, req: &LaunchGameRequest) -> Vec<String> {
    let mut args = Vec::new();
    let raw_extra = req
        .extra_args
        .as_deref()
        .unwrap_or(cfg.game_launch_args.as_str());
    push_launch_tokens_dedup_flags(&mut args, raw_extra);

    if let Some(map) = req.map.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
        let mut map_tokens = split_command_line_tokens(map);
        if map_tokens
            .first()
            .is_some_and(|t| t.eq_ignore_ascii_case("+map"))
        {
            map_tokens.remove(0);
        }
        if !map_tokens.is_empty() {
            args.push("+map".to_string());
            args.extend(map_tokens);
        }
    }

    args
}

pub fn build_direct_launch_args(cfg: &AppConfig, req: &LaunchGameRequest) -> Vec<String> {
    let mut args = vec![
        "-steam".to_string(),
        "-game".to_string(),
        "left4dead2".to_string(),
    ];
    args.extend(build_user_extra_tokens(cfg, req));
    args
}
