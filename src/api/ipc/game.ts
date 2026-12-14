import { cmd, cmd0 } from './core';
import type {
  GameInstanceStatus,
  HotplugSyncReport,
  LaunchGameRequest,
} from '../../shared/protocol.generated';

export type {
  GameInstanceState,
  GameInstanceStatus,
  GameSessionPhase,
  HotplugSyncReport,
  LaunchGameRequest,
} from '../../shared/protocol.generated';

export const DEFAULT_GAME_LAUNCH_ARGS = '';

export { createDefaultGameInstanceStatus } from './gameDefaults';

export function formatServerRestrictionReason(
  status: Pick<GameInstanceStatus, 'currentGameMode' | 'serverVanillaMode' | 'svPureLevel'>,
): string {
  const parts: string[] = [];
  if (status.serverVanillaMode) {
    parts.push(
      status.currentGameMode ? `${status.currentGameMode} RestrictAddons` : 'RestrictAddons',
    );
  }
  const pureLevel = status.svPureLevel ?? 0;
  if (pureLevel > 0) {
    parts.push(`sv_pure ${pureLevel}`);
  }
  return parts.length > 0 ? parts.join(' + ') : 'RestrictAddons';
}

export const getGameInstanceStatus = cmd0<GameInstanceStatus>('get_game_instance_status');

export const launchGame = cmd<[request?: LaunchGameRequest], GameInstanceStatus>(
  'launch_game',
  (request = {}) => ({ request }),
);

export const attachGameHook = cmd0<GameInstanceStatus>('attach_game_hook');
export const detachGameHook = cmd0<GameInstanceStatus>('detach_game_hook');

export const syncGameHotplug = cmd<[forceFullReload?: boolean], HotplugSyncReport>(
  'sync_game_hotplug',
  (forceFullReload = false) => ({ forceFullReload }),
);
