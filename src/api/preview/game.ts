import type { GameInstanceStatus, HotplugSyncReport, LaunchGameRequest } from '../ipc';
import type { PreviewContext } from './context';

export function getGameInstanceStatus(ctx: PreviewContext): GameInstanceStatus {
  return structuredClone(ctx.gameStatus);
}

export function launchGame(
  ctx: PreviewContext,
  _request: LaunchGameRequest = {},
): GameInstanceStatus {
  ctx.gameStatus = { ...ctx.gameStatus, state: 'running_secured', phase: 'main_menu', pid: 24800 };
  ctx.emit({ type: 'game_instance_status_changed', status: structuredClone(ctx.gameStatus) });
  return structuredClone(ctx.gameStatus);
}

export function attachGameHook(ctx: PreviewContext): GameInstanceStatus {
  return getGameInstanceStatus(ctx);
}

export function detachGameHook(ctx: PreviewContext): GameInstanceStatus {
  return getGameInstanceStatus(ctx);
}

export function syncGameHotplug(
  ctx: PreviewContext,
  _forceFullReload = false,
): HotplugSyncReport {
  return {
    applied: false,
    phase: ctx.gameStatus.phase,
    deferredToMainMenu: false,
    mountedVpks: [],
    unmountedVpks: [],
    executedCommands: [],
    warnings: [],
  };
}
