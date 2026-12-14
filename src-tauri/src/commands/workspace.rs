use super::{audited_blocking, run_engine_blocking};
use crate::audit::{audited, no_summary, OP_TARGET};
use crate::TauriState;
use l4a_core::steam::SteamCapabilities;
use l4a_core::CoreError;
use l4a_logging::redact::redact_url_str;
use l4a_protocol::{AppConfig, DashboardSnapshot, DesktopError};
use std::io;
use tauri::State;

#[tauri::command]
pub async fn get_dashboard_snapshot(
    state: State<'_, TauriState>,
) -> Result<DashboardSnapshot, DesktopError> {
    run_engine_blocking(&state, |engine| engine.snapshot())
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn scan_workspace(
    state: State<'_, TauriState>,
) -> Result<DashboardSnapshot, DesktopError> {
    let snapshot = audited_blocking(
        "scan_workspace",
        String::new(),
        |snapshot: &DashboardSnapshot| format!("addons={}", snapshot.addons.len()),
        &state,
        |engine| engine.scan(),
    )
    .await?;
    crate::spawn_workshop_hydration(&state.engine);
    Ok(snapshot)
}

#[tauri::command]
pub async fn read_cached_image(
    cache_key: String,
    state: State<'_, TauriState>,
) -> Result<Vec<u8>, DesktopError> {
    state
        .engine
        .read_cached_image(&cache_key)
        .map_err(Into::into)
}

#[tauri::command]
pub async fn open_external_url(url: String) -> Result<(), DesktopError> {
    crate::platform::open_external_url(&url)
}

#[tauri::command]
pub async fn open_in_file_manager(
    path: String,
    state: State<'_, TauriState>,
) -> Result<(), DesktopError> {
    let target = state.engine.resolve_managed_path(&path)?;
    tracing::info!(
        target: OP_TARGET,
        op = "open_in_file_manager",
        path = %target.display(),
        "Revealing in file manager"
    );
    tokio::task::spawn_blocking(move || crate::platform::show_in_folder(&target))
        .await
        .map_err(|err| CoreError::Io(io::Error::other(err)))??;
    Ok(())
}

#[tauri::command]
pub async fn save_config(
    config: AppConfig,
    state: State<'_, TauriState>,
) -> Result<AppConfig, DesktopError> {
    let engine = state.engine.clone();
    let saved = audited(
        "save_config",
        format!(
            "loading_dir={:?} workshop_dir={:?} catalog_server={:?} https_only={} steamworks_disabled={}",
            config.loading_dir,
            config.workshop_dir,
            config.catalog_server_url.as_deref().map(redact_url_str),
            config.https_only,
            config.disable_steamworks_sdk
        ),
        no_summary,
        async move { engine.save_config_nonblocking(config).await },
    )
    .await?;
    crate::spawn_workshop_hydration(&state.engine);
    Ok(saved)
}

#[tauri::command]
pub async fn detect_game_addons_path() -> Result<Option<String>, DesktopError> {
    let detected = l4a_core::steam::detect_l4d2_addons_path();
    tracing::info!(
        target: OP_TARGET,
        op = "detect_game_addons_path",
        result = ?detected,
        "Detected game addons directory"
    );
    Ok(detected)
}

#[tauri::command]
pub async fn get_steam_capabilities(
    state: State<'_, TauriState>,
) -> Result<SteamCapabilities, DesktopError> {
    Ok(state.engine.steam_capabilities().await)
}
