import { cmd, cmd0 } from './core';

export const DEFAULT_GAME_LAUNCH_ARGS = '';

export type GameInstanceState =
  | 'stopped'
  | 'launching'
  | 'waiting_for_engine'
  | 'running_secured'
  | 'elevation_required'
  | 'running_insecure_unattached'
  | 'connecting_hook'
  | 'hook_ready'
  | 'error';

export type GameSessionPhase = 'unknown' | 'main_menu' | 'loading_map' | 'in_game';

export interface GameInstanceStatus {
  state: GameInstanceState;
  phase: GameSessionPhase;
  pid?: number | null;
  exePath?: string | null;
  resolvedExePath?: string | null;
  hookDllStaged: boolean;
  insecureMode: boolean;
  canAttachHook: boolean;
  hookAttached: boolean;
  hookProtocolVersion?: number | null;
  currentMap?: string | null;
  currentGameMode?: string | null;
  svPureLevel?: number;
  serverVanillaMode?: boolean;
  addonsRestrictedByServer?: boolean;
  mountedVpkCount: number;
  mountedAddonVpks: string[];
  pendingMainMenuSync: boolean;
  lastError?: string | null;
}

export interface LaunchGameRequest {
  extraArgs?: string | null;
  map?: string | null;
}

export interface HotplugSyncReport {
  applied: boolean;
  phase: GameSessionPhase;
  unmountedVpks: string[];
  mountedVpks: string[];
  executedCommands: string[];
  deferredToMainMenu: boolean;
  warnings: string[];
}

export function createDefaultGameInstanceStatus(): GameInstanceStatus {
  return {
    state: 'stopped',
    phase: 'unknown',
    pid: null,
    exePath: null,
    resolvedExePath: null,
    hookDllStaged: false,
    insecureMode: false,
    canAttachHook: false,
    hookAttached: false,
    hookProtocolVersion: null,
    currentMap: null,
    currentGameMode: null,
    svPureLevel: 0,
    serverVanillaMode: false,
    addonsRestrictedByServer: false,
    mountedVpkCount: 0,
    mountedAddonVpks: [],
    pendingMainMenuSync: false,
    lastError: null,
  };
}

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
