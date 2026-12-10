use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=L4A_STAGE_STEAM_BRIDGE");
    println!("cargo:rerun-if-env-changed=L4A_STAGE_GAME_HOOK");
    println!("cargo:rerun-if-env-changed=L4A_GAME_HOOK_TARGET");
    println!("cargo:rerun-if-changed=../.cargo/config.toml");
    println!("cargo:rerun-if-changed=../Cargo.lock");
    tauri_build::build();

    if env::var("L4A_STAGE_STEAM_BRIDGE").as_deref() == Ok("1") {
        if let Err(err) = stage_steam_bridge() {
            panic!("failed to stage Steam bridge runtime files (L4A_STAGE_STEAM_BRIDGE=1): {err}");
        }
    }

    let stage_hook_env = env::var("L4A_STAGE_GAME_HOOK").ok();
    let explicit_hook_required = stage_hook_env.as_deref() == Some("1");
    let is_release_profile = env::var("PROFILE").as_deref() == Ok("release");
    let target_is_windows = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let should_stage_hook = match stage_hook_env.as_deref() {
        Some("1") => true,
        Some("0") => false,
        _ => target_is_windows,
    };
    if should_stage_hook {
        if let Err(err) = stage_game_hook() {
            if explicit_hook_required || is_release_profile {
                panic!(
                    "failed to stage 32-bit L4D2 game hook DLL (required for release / L4A_STAGE_GAME_HOOK=1): {err}"
                );
            }
            println!("cargo:warning=failed to stage 32-bit L4D2 game hook DLL: {err}");
        }
    }
}

fn stage_game_hook() -> Result<(), String> {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return Ok(());
    }
    let target = env::var("TARGET").map_err(|e| e.to_string())?;
    let hook_target = env::var("L4A_GAME_HOOK_TARGET")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| {
            if target.contains("gnu") {
                "i686-pc-windows-gnu".to_string()
            } else {
                "i686-pc-windows-msvc".to_string()
            }
        });

    println!("cargo:rerun-if-changed=../crates/l4a-game-hook/Cargo.toml");
    println!("cargo:rerun-if-changed=../crates/l4a-game-hook/src");
    println!("cargo:rerun-if-changed=../crates/l4a-protocol/src");

    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?);
    let workspace_dir = manifest_dir
        .parent()
        .ok_or_else(|| "failed to resolve workspace root".to_string())?;
    let hook_manifest = workspace_dir
        .join("crates")
        .join("l4a-game-hook")
        .join("Cargo.toml");
    let hook_target_dir = manifest_dir.join("target").join("game-hook");
    let profile = env::var("PROFILE").map_err(|e| e.to_string())?;

    let profile_args: Vec<&str> = match profile.as_str() {
        "debug" => Vec::new(),
        "release" => vec!["--release"],
        other => vec!["--profile", other],
    };

    let hooks_dir = resolve_hooks_stage_dir(&profile)?;
    let staged_hook_dll = hooks_dir.join("l4a-game-hook.dll");
    // Remove any previously staged DLL before building so incremental/cached failures never ship stale binaries.
    let _ = fs::remove_file(&staged_hook_dll);

    let status = Command::new(cargo)
        .arg("build")
        .arg("--manifest-path")
        .arg(&hook_manifest)
        .arg("--target")
        .arg(&hook_target)
        .args(profile_args)
        .arg("--target-dir")
        .arg(&hook_target_dir)
        .status()
        .map_err(|e| format!("failed to invoke cargo for l4a-game-hook: {e}"))?;

    if !status.success() {
        return Err(format!("l4a-game-hook build failed with status {status}"));
    }

    fs::create_dir_all(&hooks_dir).map_err(|e| e.to_string())?;

    let hook_output_dir = hook_target_dir.join(hook_target).join(&profile);
    copy_if_newer(&hook_output_dir.join("l4a_game_hook.dll"), &staged_hook_dll)?;

    Ok(())
}

fn stage_steam_bridge() -> Result<(), String> {
    let target = env::var("TARGET").map_err(|e| e.to_string())?;
    let (bridge_source_name, bridge_staged_name, steam_api_name) = if target.contains("windows") {
        (
            "l4a_steam_bridge.dll",
            "l4a-steam-bridge.dll",
            "steam_api64.dll",
        )
    } else if target.contains("linux") {
        (
            "libl4a_steam_bridge.so",
            "libl4a-steam-bridge.so",
            "libsteam_api.so",
        )
    } else if target.contains("darwin") {
        (
            "libl4a_steam_bridge.dylib",
            "libl4a-steam-bridge.dylib",
            "libsteam_api.dylib",
        )
    } else {
        return Ok(());
    };

    println!("cargo:rerun-if-env-changed=STEAM_SDK_LOCATION");
    println!("cargo:rerun-if-env-changed=L4A_STAGE_STEAM_BRIDGE");
    println!("cargo:rerun-if-changed=../crates/l4a-steam-bridge/Cargo.toml");
    println!("cargo:rerun-if-changed=../crates/l4a-steam-bridge/src/lib.rs");

    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?);
    let workspace_dir = manifest_dir
        .parent()
        .ok_or_else(|| "failed to resolve workspace root".to_string())?;
    let bridge_manifest = workspace_dir
        .join("crates")
        .join("l4a-steam-bridge")
        .join("Cargo.toml");
    let bridge_target_dir = manifest_dir.join("target").join("steam-bridge");
    let profile = env::var("PROFILE").map_err(|e| e.to_string())?;

    let profile_args: Vec<&str> = match profile.as_str() {
        "debug" => Vec::new(),
        "release" => vec!["--release"],
        other => vec!["--profile", other],
    };

    let hooks_dir = resolve_hooks_stage_dir(&profile)?;
    let staged_bridge = hooks_dir.join(bridge_staged_name);
    let staged_steam_api = hooks_dir.join(steam_api_name);
    let _ = fs::remove_file(&staged_bridge);
    let _ = fs::remove_file(&staged_steam_api);

    let status = Command::new(cargo)
        .arg("build")
        .arg("--manifest-path")
        .arg(&bridge_manifest)
        .arg("--target")
        .arg(&target)
        .args(profile_args)
        .arg("--target-dir")
        .arg(&bridge_target_dir)
        .status()
        .map_err(|e| format!("failed to invoke cargo for steam bridge: {e}"))?;

    if !status.success() {
        return Err(format!("steam bridge build failed with status {status}"));
    }

    fs::create_dir_all(&hooks_dir).map_err(|e| e.to_string())?;

    let bridge_output_dir = bridge_target_dir.join(&target).join(&profile);
    copy_if_newer(&bridge_output_dir.join(bridge_source_name), &staged_bridge)?;

    let steam_api =
        find_file_named(&bridge_output_dir.join("build"), steam_api_name).ok_or_else(|| {
            format!(
                "missing {steam_api_name} under {}",
                bridge_output_dir.join("build").display()
            )
        })?;
    copy_if_newer(&steam_api, &staged_steam_api)?;

    if target.contains("windows") && target.contains("gnu") {
        let gxx = format!("{target}-g++");
        for dll in [
            "libgcc_s_seh-1.dll",
            "libstdc++-6.dll",
            "libwinpthread-1.dll",
        ] {
            if let Ok(output) = Command::new(&gxx)
                .arg(format!("-print-file-name={dll}"))
                .output()
            {
                if output.status.success() {
                    let resolved = String::from_utf8_lossy(&output.stdout).trim().to_string();
                    let src_path = Path::new(&resolved);
                    if src_path.is_file() {
                        let _ = copy_if_newer(src_path, &hooks_dir.join(dll));
                    }
                }
            }
        }
    }

    Ok(())
}

fn resolve_hooks_stage_dir(profile: &str) -> Result<PathBuf, String> {
    let out_dir = PathBuf::from(env::var("OUT_DIR").map_err(|e| e.to_string())?);
    let app_profile_dir = out_dir
        .ancestors()
        .find(|p| p.file_name().and_then(OsStr::to_str) == Some(profile))
        .ok_or_else(|| "failed to resolve Cargo profile directory".to_string())?;
    Ok(app_profile_dir.join("l4a").join("hooks"))
}

fn copy_if_newer(src: &Path, dst: &Path) -> Result<(), String> {
    if !src.exists() {
        return Err(format!("missing artifact: {}", src.display()));
    }
    fs::copy(src, dst).map_err(|e| e.to_string())?;
    Ok(())
}

fn find_file_named(root: &Path, name: &str) -> Option<PathBuf> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(path) = stack.pop() {
        let Ok(entries) = fs::read_dir(&path) else {
            continue;
        };
        for entry in entries.flatten() {
            let entry_path = entry.path();
            if entry.file_name() == name {
                return Some(entry_path);
            }
            if entry.file_type().is_ok_and(|ft| ft.is_dir()) {
                stack.push(entry_path);
            }
        }
    }
    None
}
