import {
  createDefaultGameInstanceStatus,
  type GameInstanceState,
  type GameInstanceStatus,
  type GameSessionPhase,
  type HotplugSyncReport,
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

const parsePhase = (val: unknown): GameSessionPhase =>
  typeof val === 'string' && VALID_GAME_PHASES.has(val as GameSessionPhase)
    ? (val as GameSessionPhase)
    : 'unknown';

const toStrings = (val: unknown): string[] =>
  Array.isArray(val) ? val.filter((item): item is string => typeof item === 'string') : [];

const finiteNum = (val: unknown): number | null =>
  typeof val === 'number' && Number.isFinite(val) ? val : null;

const optStr = (val: unknown): string | null => (typeof val === 'string' ? val : null);

export function normalizeGameInstanceStatus(raw: unknown): GameInstanceStatus | null {
  if (!raw || typeof raw !== 'object') return null;
  const obj = raw as Record<string, unknown>;
  if (typeof obj.state !== 'string' || !VALID_GAME_STATES.has(obj.state as GameInstanceState)) {
    return null;
  }
  const phase = parsePhase(obj.phase);
  const mountedAddonVpks = toStrings(obj.mountedAddonVpks);
  const rawCount = finiteNum(obj.mountedVpkCount);
  const rawPure = finiteNum(obj.svPureLevel);
  const svPureLevel = rawPure !== null ? Math.max(0, Math.min(2, Math.trunc(rawPure))) : 0;
  const serverVanillaMode = Boolean(obj.serverVanillaMode);
  const rawMode = optStr(obj.currentGameMode)?.trim();

  return {
    ...createDefaultGameInstanceStatus(),
    state: obj.state as GameInstanceState,
    phase,
    pid: finiteNum(obj.pid),
    exePath: optStr(obj.exePath),
    resolvedExePath: optStr(obj.resolvedExePath),
    hookDllStaged: Boolean(obj.hookDllStaged),
    insecureMode: Boolean(obj.insecureMode),
    canAttachHook: Boolean(obj.canAttachHook),
    hookAttached: Boolean(obj.hookAttached),
    hookProtocolVersion: finiteNum(obj.hookProtocolVersion),
    currentMap: optStr(obj.currentMap),
    currentGameMode: rawMode ? rawMode : null,
    svPureLevel,
    serverVanillaMode,
    addonsRestrictedByServer:
      typeof obj.addonsRestrictedByServer === 'boolean'
        ? obj.addonsRestrictedByServer
        : phase === 'in_game' && (serverVanillaMode || svPureLevel > 0),
    mountedVpkCount: rawCount !== null ? Math.max(0, Math.trunc(rawCount)) : mountedAddonVpks.length,
    mountedAddonVpks,
    pendingMainMenuSync: Boolean(obj.pendingMainMenuSync),
    lastError: optStr(obj.lastError),
  };
}

export function normalizeHotplugSyncReport(raw: unknown): HotplugSyncReport | null {
  if (!raw || typeof raw !== 'object') return null;
  const obj = raw as Record<string, unknown>;
  if (typeof obj.applied !== 'boolean') return null;
  return {
    applied: obj.applied,
    phase: parsePhase(obj.phase),
    unmountedVpks: toStrings(obj.unmountedVpks),
    mountedVpks: toStrings(obj.mountedVpks),
    executedCommands: toStrings(obj.executedCommands),
    deferredToMainMenu: Boolean(obj.deferredToMainMenu),
    warnings: toStrings(obj.warnings),
  };
}
