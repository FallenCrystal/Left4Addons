use super::run_engine_blocking;
use crate::audit::{audited, game_status_summary, hotplug_summary};
use crate::TauriState;
use l4a_protocol::{DesktopError, GameInstanceStatus, HotplugSyncReport, LaunchGameRequest};
use tauri::State;

#[tauri::command]
pub async fn get_game_instance_status(
    state: State<'_, TauriState>,
) -> Result<GameInstanceStatus, DesktopError> {
    run_engine_blocking(&state, |engine| Ok(engine.get_game_instance_status()))
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn launch_game(
    request: LaunchGameRequest,
    state: State<'_, TauriState>,
) -> Result<GameInstanceStatus, DesktopError> {
    let redacted_args = request
        .extra_args
        .as_deref()
        .map(l4a_logging::redact::redact_command_line_str);
    audited(
        "launch_game",
        format!("map={:?} extra_args={:?}", request.map, redacted_args),
        game_status_summary,
        state.engine.launch_game(request),
    )
    .await
}

#[tauri::command]
pub async fn attach_game_hook(
    state: State<'_, TauriState>,
) -> Result<GameInstanceStatus, DesktopError> {
    audited(
        "attach_game_hook",
        String::new(),
        game_status_summary,
        state.engine.attach_game_hook(),
    )
    .await
}

#[tauri::command]
pub async fn detach_game_hook(
    state: State<'_, TauriState>,
) -> Result<GameInstanceStatus, DesktopError> {
    audited(
        "detach_game_hook",
        String::new(),
        game_status_summary,
        state.engine.detach_game_hook(),
    )
    .await
}

#[tauri::command]
pub async fn sync_game_hotplug(
    force_full_reload: Option<bool>,
    state: State<'_, TauriState>,
) -> Result<HotplugSyncReport, DesktopError> {
    let force_full = force_full_reload.unwrap_or(false);
    audited(
        "sync_game_hotplug",
        format!("force_full_reload={force_full}"),
        hotplug_summary,
        state.engine.sync_game_hotplug(force_full),
    )
    .await
}
