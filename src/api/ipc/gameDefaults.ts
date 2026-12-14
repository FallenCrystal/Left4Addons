import type { GameInstanceStatus } from '../../shared/protocol.generated';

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
