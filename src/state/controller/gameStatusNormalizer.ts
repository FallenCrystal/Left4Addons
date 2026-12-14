import type {
  GameInstanceState,
  GameInstanceStatus,
  GameSessionPhase,
  HotplugSyncReport,
} from '../../api/ipc';

const VALID_GAME_STATES = new Set<GameInstanceState>([
  'stopped',
  'launching',
  'waiting_for_engine',
  'running_secured',
  'elevation_required',
  'running_insecure_unattached',
  'connecting_hook',
  'hook_ready',
  'error',
]);

const VALID_GAME_PHASES = new Set<GameSessionPhase>([
  'unknown',
  'main_menu',
  'loading_map',
  'in_game',
]);

export function normalizeGameInstanceStatus(raw: unknown): GameInstanceStatus | null {
  if (!raw || typeof raw !== 'object') {
    return null;
  }
  const obj = raw as Record<string, unknown>;
  if (typeof obj.state !== 'string' || !VALID_GAME_STATES.has(obj.state as GameInstanceState)) {
    return null;
  }
  const phase: GameSessionPhase =
    typeof obj.phase === 'string' && VALID_GAME_PHASES.has(obj.phase as GameSessionPhase)
      ? (obj.phase as GameSessionPhase)
      : 'unknown';
  const mountedAddonVpks = Array.isArray(obj.mountedAddonVpks)
    ? obj.mountedAddonVpks.filter((item): item is string => typeof item === 'string')
    : [];
  const mountedVpkCount =
    typeof obj.mountedVpkCount === 'number' && Number.isFinite(obj.mountedVpkCount)
      ? Math.max(0, Math.trunc(obj.mountedVpkCount))
      : mountedAddonVpks.length;
  const currentGameMode =
    typeof obj.currentGameMode === 'string' && obj.currentGameMode.trim().length > 0
      ? obj.currentGameMode.trim()
      : null;
  const svPureLevel =
    typeof obj.svPureLevel === 'number' && Number.isFinite(obj.svPureLevel)
      ? Math.max(0, Math.min(2, Math.trunc(obj.svPureLevel)))
      : 0;
  const serverVanillaMode = Boolean(obj.serverVanillaMode);
  const addonsRestrictedByServer =
    typeof obj.addonsRestrictedByServer === 'boolean'
      ? obj.addonsRestrictedByServer
      : phase === 'in_game' && (serverVanillaMode || svPureLevel > 0);

  return {
    state: obj.state as GameInstanceState,
    phase,
    pid: typeof obj.pid === 'number' && Number.isFinite(obj.pid) ? obj.pid : null,
    exePath: typeof obj.exePath === 'string' ? obj.exePath : null,
    resolvedExePath: typeof obj.resolvedExePath === 'string' ? obj.resolvedExePath : null,
    hookDllStaged: Boolean(obj.hookDllStaged),
    insecureMode: Boolean(obj.insecureMode),
    canAttachHook: Boolean(obj.canAttachHook),
    hookAttached: Boolean(obj.hookAttached),
    hookProtocolVersion:
      typeof obj.hookProtocolVersion === 'number' && Number.isFinite(obj.hookProtocolVersion)
        ? obj.hookProtocolVersion
        : null,
    currentMap: typeof obj.currentMap === 'string' ? obj.currentMap : null,
    currentGameMode,
    svPureLevel,
    serverVanillaMode,
    addonsRestrictedByServer,
    mountedVpkCount,
    mountedAddonVpks,
    pendingMainMenuSync: Boolean(obj.pendingMainMenuSync),
    lastError: typeof obj.lastError === 'string' ? obj.lastError : null,
  };
}

export function normalizeHotplugSyncReport(raw: unknown): HotplugSyncReport | null {
  if (!raw || typeof raw !== 'object') {
    return null;
  }
  const obj = raw as Record<string, unknown>;
  if (typeof obj.applied !== 'boolean') {
    return null;
  }
  const phase: GameSessionPhase =
    typeof obj.phase === 'string' && VALID_GAME_PHASES.has(obj.phase as GameSessionPhase)
      ? (obj.phase as GameSessionPhase)
      : 'unknown';
  const toStrings = (val: unknown): string[] =>
    Array.isArray(val) ? val.filter((item): item is string => typeof item === 'string') : [];

  return {
    applied: obj.applied,
    phase,
    unmountedVpks: toStrings(obj.unmountedVpks),
    mountedVpks: toStrings(obj.mountedVpks),
    executedCommands: toStrings(obj.executedCommands),
    deferredToMainMenu: Boolean(obj.deferredToMainMenu),
    warnings: toStrings(obj.warnings),
  };
}
