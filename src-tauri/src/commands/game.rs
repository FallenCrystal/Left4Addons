use crate::audit::{game_status_summary, hotplug_summary};
use l4a_protocol::{GameInstanceStatus, HotplugSyncReport, LaunchGameRequest};

tauri_cmds! {
    plain blocking get_game_instance_status() -> GameInstanceStatus
        => |engine| Ok(engine.get_game_instance_status());

    async launch_game(request: LaunchGameRequest) -> GameInstanceStatus,
        detail: format!(
            "map={:?} extra_args={:?}",
            request.map,
            request
                .extra_args
                .as_deref()
                .map(l4a_logging::redact::redact_command_line_str)
        ),
        summary: game_status_summary
        => |engine| engine.launch_game(request);

    async attach_game_hook() -> GameInstanceStatus,
        summary: game_status_summary
        => |engine| engine.attach_game_hook();

    async detach_game_hook() -> GameInstanceStatus,
        summary: game_status_summary
        => |engine| engine.detach_game_hook();

    async sync_game_hotplug(force_full_reload: Option<bool>) -> HotplugSyncReport,
        detail: format!("force_full_reload={}", force_full_reload.unwrap_or(false)),
        summary: hotplug_summary
        => |engine| engine.sync_game_hotplug(force_full_reload.unwrap_or(false));
}
