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
const DEFAULT_PREVIEW_STEAM_LAUNCH_ARGS = '-novid -console';
const PREVIEW_HOOK_PROTOCOL_VERSION = 9;

function splitCommandLineTokens(raw: string): string[] {
  const tokens: string[] = [];
  let current = '';
  let inQuotes = false;
  let tokenStarted = false;
  for (const ch of raw) {
    if (inQuotes) {
      if (ch === '"') {
        inQuotes = false;
      } else {
        current += ch;
      }
    } else if (!tokenStarted && ch === '"') {
      inQuotes = true;
      tokenStarted = true;
    } else if (/\s/.test(ch)) {
      if (tokenStarted) {
        tokens.push(current);
        current = '';
        tokenStarted = false;
      }
    } else {
      current += ch;
      tokenStarted = true;
    }
  }
  if (tokenStarted) {
    tokens.push(current);
  }
  return tokens;
}

function hasInsecureLaunchFlag(argsText: string): boolean {
  return splitCommandLineTokens(argsText).some((tok) => tok.toLowerCase() === '-insecure');
}

function parsePreviewServerFlags(argsText: string): { mode: string; svPure: number } {
  const tokens = splitCommandLineTokens(argsText);
  let mode = 'coop';
  let svPure = 0;
  for (let i = 0; i < tokens.length; i += 1) {
    const lower = tokens[i].toLowerCase();
    const next = tokens[i + 1];
    if (lower === '+mp_gamemode' && next) {
      mode = next.toLowerCase();
    } else if (lower === '+sv_pure' && next && /^[012]$/.test(next)) {
      svPure = Number(next);
    }
  }
  return { mode, svPure };
}

function buildRestrictedWarningKey(
  serverVanillaMode: boolean,
  svPureLevel: number,
  currentGameMode: string | null | undefined,
): string {
  if (serverVanillaMode && svPureLevel > 0) {
    return `i18n:game.warnings.serverRestrictedBoth:${JSON.stringify({ level: svPureLevel })}`;
  }
  if (serverVanillaMode) {
    if (currentGameMode) {
      return `i18n:game.warnings.serverRestrictedModeNamed:${JSON.stringify({ mode: currentGameMode })}`;
    }
    return 'game.warnings.serverRestrictedMode';
  }
  return `i18n:game.warnings.serverRestrictedPure:${JSON.stringify({ level: svPureLevel })}`;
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

export interface PreviewSimulatedGameOptions {
  insecureMode: boolean;
  map?: string | null;
  mode?: string | null;
  svPureLevel?: number;
  engineReady?: boolean;
  elevationRequired?: boolean;
}

export class PreviewGameRuntime {
  private simulatedSteamLaunchArgs: string | null = DEFAULT_PREVIEW_STEAM_LAUNCH_ARGS;
  private startupLockedPrimaryIds = new Set<string>();
  private startupLockedDummyIds = new Set<string>();
  private manuallyDetached = false;
  private engineReady = true;
  private status: GameInstanceStatus = {
    ...createDefaultGameInstanceStatus(),
    hookDllStaged: true,
  };

  reset(): void {
    this.simulatedSteamLaunchArgs = DEFAULT_PREVIEW_STEAM_LAUNCH_ARGS;
    this.startupLockedPrimaryIds.clear();
    this.startupLockedDummyIds.clear();
    this.manuallyDetached = false;
    this.engineReady = true;
    this.status = {
      ...createDefaultGameInstanceStatus(),
      hookDllStaged: true,
    };
  }

  setSteamLaunchOptions(args: string | null): void {
    this.simulatedSteamLaunchArgs = args?.trim() || null;
  }

  private captureStartupLockedAddons(state: DashboardSnapshot): void {
    this.startupLockedPrimaryIds = new Set(
      state.addons
        .filter((addon) => addon.installState === 'installed' && addon.enabled)
        .map((addon) => addon.id),
    );
    this.startupLockedDummyIds = new Set(
      state.addons
        .filter((addon) => addon.installState === 'installed' && addon.hasDummyBypass)
        .map((addon) => addon.id),
    );
  }

  assertUnhookedMutationAllowed(
    addonIds: readonly string[],
    options?: { includeDummyBypass?: boolean },
  ): void {
    if (this.status.state === 'stopped' || this.status.hookAttached) {
      return;
    }
    const checkDummy = options?.includeDummyBypass ?? true;
    for (const id of addonIds) {
      if (this.startupLockedPrimaryIds.has(id) || (checkDummy && this.startupLockedDummyIds.has(id))) {
        throw new IpcError('conflict', 'game.errors.unhookedStartupVpkLocked');
      }
    }
  }

  getStatus(state: DashboardSnapshot): GameInstanceStatus {
    const resolvedExePath = resolvePreviewExePath(state.config);
    const canAttachHook = Boolean(
      state.config.enableHotplug &&
        this.status.state !== 'stopped' &&
        this.status.state !== 'elevation_required' &&
        this.status.insecureMode &&
        this.engineReady &&
        this.status.hookDllStaged &&
        !this.status.hookAttached,
    );
    return structuredClone({
      ...this.status,
      resolvedExePath,
      canAttachHook,
      exePath: this.status.state === 'stopped' ? null : (this.status.exePath ?? resolvedExePath),
    });
  }

  simulateProcess(
    state: DashboardSnapshot,
    options: PreviewSimulatedGameOptions | null,
    emit: PreviewEmit,
  ): GameInstanceStatus {
    if (!options) {
      this.startupLockedPrimaryIds.clear();
      this.startupLockedDummyIds.clear();
      this.manuallyDetached = false;
      this.engineReady = true;
      this.status = {
        ...createDefaultGameInstanceStatus(),
        hookDllStaged: true,
      };
      const next = this.getStatus(state);
      emit({ type: 'game_instance_status_changed', status: structuredClone(next) });
      return next;
    }

    const resolvedExe = resolvePreviewExePath(state.config);
    this.captureStartupLockedAddons(state);
    this.manuallyDetached = false;
    this.engineReady = options.engineReady ?? true;
    const map = options.map?.trim() || null;
    const phase: GameSessionPhase = map ? 'in_game' : 'main_menu';
    const mode = options.mode?.toLowerCase() ?? (map ? 'coop' : null);
    const svPureLevel = phase === 'in_game' ? (options.svPureLevel ?? 0) : 0;
    const serverVanillaMode = Boolean(
      phase === 'in_game' && mode && DEFAULT_RESTRICTED_MODES.has(mode),
    );
    const addonsRestrictedByServer = phase === 'in_game' && (serverVanillaMode || svPureLevel > 0);
    const autoAttach = Boolean(
      state.config.enableHotplug &&
        state.config.enableLiveHotplug &&
        options.insecureMode &&
        !options.elevationRequired &&
        this.engineReady,
    );
    const mountedAddonVpks =
      autoAttach && !addonsRestrictedByServer ? computeEnabledAddonVpks(state) : [];

    let instanceState: GameInstanceStatus['state'] = 'running_secured';
    if (options.elevationRequired && state.config.enableHotplug && options.insecureMode) {
      instanceState = 'elevation_required';
    } else if (autoAttach) {
      instanceState = 'hook_ready';
    } else if (options.insecureMode && state.config.enableHotplug && !this.engineReady) {
      instanceState = 'waiting_for_engine';
    } else if (options.insecureMode) {
      instanceState = 'running_insecure_unattached';
    }

    this.status = {
      state: instanceState,
      phase: autoAttach ? phase : 'unknown',
      pid: 14550,
      exePath: resolvedExe,
      resolvedExePath: resolvedExe,
      hookDllStaged: true,
      insecureMode: options.insecureMode,
      canAttachHook: false,
      hookAttached: autoAttach,
      hookProtocolVersion: autoAttach ? PREVIEW_HOOK_PROTOCOL_VERSION : null,
      currentMap: autoAttach ? map : null,
      currentGameMode: autoAttach ? mode : null,
      svPureLevel: autoAttach ? svPureLevel : 0,
      serverVanillaMode: autoAttach ? serverVanillaMode : false,
      addonsRestrictedByServer: autoAttach ? addonsRestrictedByServer : false,
      mountedVpkCount: mountedAddonVpks.length,
      mountedAddonVpks,
      pendingMainMenuSync: false,
      lastError:
        instanceState === 'elevation_required' ? 'game.errors.elevationRequired' : null,
    };

    const next = this.getStatus(state);
    emit({ type: 'game_instance_status_changed', status: structuredClone(next) });
    return next;
  }

  launch(
    state: DashboardSnapshot,
    request: LaunchGameRequest,
    emit: PreviewEmit,
  ): GameInstanceStatus {
    if (this.status.state !== 'stopped') {
      throw new IpcError(
        'conflict',
        `i18n:game.errors.alreadyRunning:${JSON.stringify({ pid: this.status.pid ?? 14550 })}`,
      );
    }

    const resolvedExe = resolvePreviewExePath(state.config);
    const hasCustomExe = Boolean(state.config.gameExePath?.trim());
    const inheritedArgs =
      state.config.inheritSteamLaunchArgs && !hasCustomExe
        ? (this.simulatedSteamLaunchArgs ?? '')
        : '';
    const combinedArgs = [inheritedArgs, state.config.gameLaunchArgs, request.extraArgs ?? '']
      .filter(Boolean)
      .join(' ');
    const insecureMode = hasInsecureLaunchFlag(combinedArgs);
    const autoAttach = Boolean(
      state.config.enableHotplug && state.config.enableLiveHotplug && insecureMode,
    );
    const map = request.map?.trim() || null;
    const phase: GameSessionPhase = map ? 'in_game' : 'main_menu';
    const { mode, svPure } = parsePreviewServerFlags(combinedArgs);
    const serverVanillaMode = phase === 'in_game' && DEFAULT_RESTRICTED_MODES.has(mode);
    const svPureLevel = phase === 'in_game' ? svPure : 0;
    const addonsRestrictedByServer = phase === 'in_game' && (serverVanillaMode || svPureLevel > 0);
    const mountedAddonVpks =
      autoAttach && !addonsRestrictedByServer ? computeEnabledAddonVpks(state) : [];

    this.captureStartupLockedAddons(state);
    this.manuallyDetached = false;
    this.engineReady = true;

    this.status = {
      state: autoAttach
        ? 'hook_ready'
        : insecureMode
          ? 'running_insecure_unattached'
          : 'running_secured',
      phase: autoAttach ? phase : 'unknown',
      pid: 14550,
      exePath: resolvedExe,
      resolvedExePath: resolvedExe,
      hookDllStaged: true,
      insecureMode,
      canAttachHook: false,
      hookAttached: autoAttach,
      hookProtocolVersion: autoAttach ? PREVIEW_HOOK_PROTOCOL_VERSION : null,
      currentMap: autoAttach ? map : null,
      currentGameMode: autoAttach && map ? mode : null,
      svPureLevel: autoAttach ? svPureLevel : 0,
      serverVanillaMode: autoAttach ? serverVanillaMode : false,
      addonsRestrictedByServer: autoAttach ? addonsRestrictedByServer : false,
      mountedVpkCount: mountedAddonVpks.length,
      mountedAddonVpks,
      pendingMainMenuSync: false,
      lastError: null,
    };

    const next = this.getStatus(state);
    emit({ type: 'game_instance_status_changed', status: structuredClone(next) });
    return next;
  }

  onConfigUpdated(state: DashboardSnapshot, emit: PreviewEmit): void {
    if (this.status.state === 'stopped') {
      return;
    }
    if (!state.config.enableHotplug && this.status.hookAttached) {
      this.manuallyDetached = false;
      this.captureStartupLockedAddons(state);
      this.status = {
        ...this.status,
        state: this.status.insecureMode ? 'running_insecure_unattached' : 'running_secured',
        hookAttached: false,
        hookProtocolVersion: null,
        mountedVpkCount: 0,
        mountedAddonVpks: [],
        pendingMainMenuSync: false,
        lastError: null,
      };
      emit({ type: 'game_instance_status_changed', status: this.getStatus(state) });
      return;
    }
    if (!state.config.enableLiveHotplug && this.status.hookAttached) {
      this.detachHook(state, emit);
      return;
    }
    if (
      state.config.enableHotplug &&
      state.config.enableLiveHotplug &&
      this.status.insecureMode &&
      this.engineReady &&
      !this.status.hookAttached &&
      !this.manuallyDetached &&
      this.status.state !== 'elevation_required'
    ) {
      this.attachHook(state, emit);
      return;
    }
    emit({ type: 'game_instance_status_changed', status: this.getStatus(state) });
  }

  attachHook(state: DashboardSnapshot, emit: PreviewEmit): GameInstanceStatus {
    if (!state.config.enableHotplug) {
      throw new IpcError('unsupported', 'game.errors.hotplugDisabled');
    }
    if (this.status.state === 'stopped') {
      throw new IpcError('not_found', 'game.errors.notRunning');
    }
    if (this.status.state === 'elevation_required') {
      throw new IpcError('unsupported', 'game.errors.elevationRequired');
    }
    if (!this.status.insecureMode || this.status.state === 'running_secured') {
      throw new IpcError('unsupported', 'game.errors.insecureRequired');
    }
    if (!this.engineReady) {
      throw new IpcError('conflict', 'game.errors.engineNotReady');
    }
    this.manuallyDetached = false;
    const mountedAddonVpks = this.status.addonsRestrictedByServer
      ? []
      : computeEnabledAddonVpks(state);
    this.status = {
      ...this.status,
      state: 'hook_ready',
      phase: this.status.phase === 'unknown' ? 'main_menu' : this.status.phase,
      insecureMode: true,
      hookAttached: true,
      hookProtocolVersion: PREVIEW_HOOK_PROTOCOL_VERSION,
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
    this.manuallyDetached = true;
    this.captureStartupLockedAddons(state);
    this.status = {
      ...this.status,
      state: this.status.insecureMode ? 'running_insecure_unattached' : 'running_secured',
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
    if (!state.config.enableHotplug) {
      throw new IpcError('unsupported', 'game.errors.hotplugDisabled');
    }
    if (this.status.state !== 'hook_ready' || !this.status.hookAttached) {
      throw new IpcError('conflict', 'game.errors.hookNotReady');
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
          buildRestrictedWarningKey(
            Boolean(this.status.serverVanillaMode),
            this.status.svPureLevel ?? 0,
            this.status.currentGameMode,
          ),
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
      !state.config.enableHotplug ||
      this.status.state !== 'hook_ready' ||
      !this.status.hookAttached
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
