import {
  createDefaultGameInstanceStatus,
  IpcError,
  type AppConfig,
  type DashboardSnapshot,
  type GameInstanceStatus,
  type GameSessionPhase,
  type HotplugSyncReport,
  type LaunchGameRequest,
} from '../ipc';
import type { PreviewEmit } from './workshop';

function resolvePreviewExePath(config: AppConfig): string {
  const override = config.gameExePath?.trim();
  if (override) {
    return override;
  }
  const loading = config.loadingDir.trim().replace(/[\\/]+$/, '');
  if (!loading) {
    return '/SteamLibrary/steamapps/common/Left 4 Dead 2/left4dead2.exe';
  }
  const sep = loading.includes('\\') ? '\\' : '/';
  const parts = loading.split(/[\\/]+/);
  if (
    parts.length >= 3 &&
    parts[parts.length - 1]?.toLowerCase() === 'addons' &&
    parts[parts.length - 2]?.toLowerCase() === 'left4dead2'
  ) {
    return `${parts.slice(0, -2).join(sep)}${sep}left4dead2.exe`;
  }
  return `${loading}${sep}left4dead2.exe`;
}

const DEFAULT_RESTRICTED_MODES = new Set(['versus', 'scavenge', 'mutation12', 'mutation15']);

function parsePreviewServerFlags(argsText: string): { mode: string; svPure: number } {
  const modeMatch = argsText.match(/\+mp_gamemode\s+([A-Za-z0-9_-]+)/i);
  const pureMatch = argsText.match(/\+sv_pure\s+([012])/i);
  return {
    mode: modeMatch?.[1]?.toLowerCase() ?? 'coop',
    svPure: pureMatch?.[1] ? Number(pureMatch[1]) : 0,
  };
}

export function computeEnabledAddonVpks(state: DashboardSnapshot): string[] {
  const out: string[] = [];
  for (const addon of state.addons) {
    if (addon.installState !== 'installed' || !addon.enabled || !addon.currentFileName) {
      continue;
    }
    const cleanName = addon.currentFileName.replace(/\.disabled$/i, '');
    if (addon.primaryDir === 'workshop') {
      out.push(`workshop/${cleanName}`);
    } else {
      out.push(cleanName);
    }
  }
  return out;
}

export class PreviewGameRuntime {
  private status: GameInstanceStatus = {
    ...createDefaultGameInstanceStatus(),
    hookDllStaged: true,
  };

  reset(): void {
    this.status = {
      ...createDefaultGameInstanceStatus(),
      hookDllStaged: true,
    };
  }

  getStatus(state: DashboardSnapshot): GameInstanceStatus {
    const resolvedExePath = resolvePreviewExePath(state.config);
    return structuredClone({
      ...this.status,
      resolvedExePath,
      exePath: this.status.state === 'stopped' ? null : (this.status.exePath ?? resolvedExePath),
    });
  }

  launchInsecure(
    state: DashboardSnapshot,
    request: LaunchGameRequest,
    emit: PreviewEmit,
  ): GameInstanceStatus {
    const resolvedExe = resolvePreviewExePath(state.config);
    const autoAttach = request.autoAttachHook ?? state.config.enableLiveHotplug;
    const map = request.map?.trim() || null;
    const phase: GameSessionPhase = map ? 'in_game' : 'main_menu';
    const combinedArgs = `${state.config.gameLaunchArgs} ${request.extraArgs ?? ''}`;
    const { mode, svPure } = parsePreviewServerFlags(combinedArgs);
    const serverVanillaMode = phase === 'in_game' && DEFAULT_RESTRICTED_MODES.has(mode);
    const svPureLevel = phase === 'in_game' ? svPure : 0;
    const addonsRestrictedByServer = phase === 'in_game' && (serverVanillaMode || svPureLevel > 0);
    const mountedAddonVpks =
      autoAttach && !addonsRestrictedByServer ? computeEnabledAddonVpks(state) : [];

    this.status = {
      state: autoAttach ? 'hook_ready' : 'running_insecure_unattached',
      phase,
      pid: 14550,
      exePath: resolvedExe,
      resolvedExePath: resolvedExe,
      hookDllStaged: true,
      insecureMode: true,
      hookAttached: autoAttach,
      hookProtocolVersion: autoAttach ? 3 : null,
      currentMap: map,
      currentGameMode: map ? mode : null,
      svPureLevel,
      serverVanillaMode,
      addonsRestrictedByServer,
      mountedVpkCount: mountedAddonVpks.length,
      mountedAddonVpks,
      pendingMainMenuSync: false,
      lastError: null,
    };

    const next = this.getStatus(state);
    emit({ type: 'game_instance_status_changed', status: structuredClone(next) });
    return next;
  }

  attachHook(state: DashboardSnapshot, emit: PreviewEmit): GameInstanceStatus {
    if (this.status.state === 'stopped') {
      throw new IpcError('not_found', 'No running -insecure Left 4 Dead 2 instance detected');
    }
    if (this.status.state === 'running_secured') {
      throw new IpcError(
        'conflict',
        'Refused to attach hook to VAC-secured Left 4 Dead 2 instance',
      );
    }
    const mountedAddonVpks = computeEnabledAddonVpks(state);
    this.status = {
      ...this.status,
      state: 'hook_ready',
      phase: this.status.phase === 'unknown' ? 'main_menu' : this.status.phase,
      insecureMode: true,
      hookAttached: true,
      hookProtocolVersion: 3,
      mountedVpkCount: mountedAddonVpks.length,
      mountedAddonVpks,
      pendingMainMenuSync: false,
      lastError: null,
    };
    const next = this.getStatus(state);
    emit({ type: 'game_instance_status_changed', status: structuredClone(next) });
    return next;
  }

  detachHook(state: DashboardSnapshot, emit: PreviewEmit): GameInstanceStatus {
    if (this.status.state === 'stopped') {
      return this.getStatus(state);
    }
    this.status = {
      ...this.status,
      state: 'running_insecure_unattached',
      hookAttached: false,
      hookProtocolVersion: null,
      mountedVpkCount: 0,
      mountedAddonVpks: [],
      pendingMainMenuSync: false,
      lastError: null,
    };
    const next = this.getStatus(state);
    emit({ type: 'game_instance_status_changed', status: structuredClone(next) });
    return next;
  }

  syncHotplug(
    state: DashboardSnapshot,
    forceFullReload: boolean,
    emit: PreviewEmit,
  ): HotplugSyncReport {
    if (this.status.state !== 'hook_ready' || !this.status.hookAttached) {
      throw new IpcError('conflict', 'Game hot-plug hook is not attached');
    }

    const restricted = Boolean(this.status.addonsRestrictedByServer);
    const desired = restricted ? [] : computeEnabledAddonVpks(state);
    const prevSet = new Set(this.status.mountedAddonVpks);
    const desiredSet = new Set(desired);

    const unmountedVpks = this.status.mountedAddonVpks.filter((vpk) => !desiredSet.has(vpk));
    const mountedVpks = desired.filter((vpk) => !prevSet.has(vpk));
    const changed = unmountedVpks.length > 0 || mountedVpks.length > 0 || forceFullReload;
    const inActiveMap =
      this.status.phase === 'in_game' || this.status.phase === 'loading_map';
    const deferredToMainMenu = inActiveMap && (changed || restricted);
    const warnings = restricted
      ? [
          'Server restricts third-party addons (RestrictAddons / sv_pure): disk changes saved for Main Menu sync.',
        ]
      : [];
    const executedCommands =
      changed && (!restricted || unmountedVpks.length > 0)
        ? forceFullReload && !restricted
          ? ['update_addon_paths', 'mission_reload']
          : ['update_addon_paths']
        : [];

    this.status = {
      ...this.status,
      mountedVpkCount: desired.length,
      mountedAddonVpks: desired,
      pendingMainMenuSync: deferredToMainMenu
        ? true
        : !inActiveMap
          ? false
          : this.status.pendingMainMenuSync,
    };

    const report: HotplugSyncReport = {
      applied: changed,
      phase: this.status.phase,
      unmountedVpks,
      mountedVpks,
      executedCommands,
      deferredToMainMenu,
      warnings,
    };

    emit({ type: 'addon_hotplug_applied', report: structuredClone(report) });
    emit({
      type: 'game_instance_status_changed',
      status: this.getStatus(state),
    });
    return structuredClone(report);
  }

  syncAfterAddonMutation(state: DashboardSnapshot, emit: PreviewEmit): void {
    if (
      this.status.state !== 'hook_ready' ||
      !this.status.hookAttached ||
      !state.config.enableLiveHotplug
    ) {
      return;
    }
    const desired = computeEnabledAddonVpks(state);
    const prev = this.status.mountedAddonVpks;
    const same =
      !this.status.addonsRestrictedByServer &&
      desired.length === prev.length &&
      desired.every((item, idx) => item === prev[idx]);
    if (!same) {
      this.syncHotplug(state, false, emit);
    }
  }
}
