use crate::audit::OP_TARGET;
use l4a_core::{validate_external_url, CoreError};
use l4a_logging::redact::redact_url_str;
use l4a_protocol::{DesktopError, DesktopErrorCode};
use std::path::{Path, PathBuf};
use tokio::process::Command;

pub(crate) fn open_external_url(url: &str) -> Result<(), DesktopError> {
    let validated = validate_external_url(url).inspect_err(|err| {
        tracing::warn!(
            target: OP_TARGET,
            op = "open_external_url",
            url = %redact_url_str(url),
            error = %err,
            "Refused to open external URL"
        );
    })?;
    tracing::info!(
        target: OP_TARGET,
        op = "open_external_url",
        url = %redact_url_str(&validated),
        "Opening external URL"
    );
    let program = match std::env::consts::OS {
        "linux" => "xdg-open",
        "macos" => "open",
        "windows" => "rundll32.exe",
        _ => {
            return Err(DesktopError {
                code: DesktopErrorCode::Unsupported,
                message: "当前平台不支持打开外部链接".into(),
            });
        }
    };
    let mut command = Command::new(program);
    if cfg!(windows) {
        command.arg("url.dll,FileProtocolHandler");
    }
    command.arg(&validated).spawn().map_err(CoreError::from)?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn clean_canonical_path(path: &Path) -> PathBuf {
    PathBuf::from(l4a_protocol::normalize_win_vpk_path(
        &path.to_string_lossy(),
    ))
}

#[cfg(not(target_os = "windows"))]
fn clean_canonical_path(path: &Path) -> PathBuf {
    path.to_path_buf()
}

pub(crate) fn show_in_folder(path: &Path) -> Result<(), CoreError> {
    let is_file = path.is_file();
    let canonical = clean_canonical_path(path);

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;

        let path = canonical.to_string_lossy().replace('"', "");
        let argument = if is_file {
            format!("/select,\"{path}\"")
        } else {
            format!("\"{path}\"")
        };
        std::process::Command::new("explorer")
            .raw_arg(argument)
            .spawn()?;
    }

    #[cfg(target_os = "macos")]
    {
        let mut open = Command::new("open");
        if is_file {
            open.arg("-R");
        }
        open.arg(&canonical).spawn()?;
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let mut directory = canonical.as_path();
        if is_file {
            if reveal_with_dbus(&canonical) {
                return Ok(());
            }
            for manager in [
                "nautilus",
                "dolphin",
                "thunar",
                "nemo",
                "pcmanfm-qt",
                "dde-file-manager",
            ] {
                if Command::new(manager)
                    .arg("--select")
                    .arg(&canonical)
                    .spawn()
                    .is_ok()
                {
                    return Ok(());
                }
            }
            if let Some(parent) = canonical.parent() {
                directory = parent;
            }
        }
        Command::new("xdg-open").arg(directory).spawn()?;
    }

    Ok(())
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn path_to_file_url(path: &Path) -> Option<String> {
    tauri::Url::from_file_path(path).ok().map(String::from)
}

#[cfg(all(test, not(any(target_os = "windows", target_os = "macos"))))]
#[test]
fn encodes_file_manager_url() {
    assert_eq!(
        path_to_file_url(Path::new("/addons/Café 100% #1_~.vpk")).as_deref(),
        Some("file:///addons/Caf%C3%A9%20100%25%20%231_~.vpk")
    );
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn reveal_with_dbus(path: &Path) -> bool {
    use std::process::{Command, Stdio};

    let Some(url) = path_to_file_url(path) else {
        return false;
    };
    let success = |command: &mut Command| {
        command
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    };
    success(Command::new("dbus-send").args([
        "--session",
        "--dest=org.freedesktop.FileManager1",
        "--type=method_call",
        "--print-reply",
        "--reply-timeout=3000",
        "/org/freedesktop/FileManager1",
        "org.freedesktop.FileManager1.ShowItems",
        &format!("array:string:{url}"),
        "string:",
    ])) || success(Command::new("busctl").args([
        "--user",
        "--timeout=3s",
        "call",
        "org.freedesktop.FileManager1",
        "/org/freedesktop/FileManager1",
        "org.freedesktop.FileManager1",
        "ShowItems",
        "ass",
        "1",
        &url,
        "",
    ]))
}
