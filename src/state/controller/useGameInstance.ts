import type { RefObject } from 'react';
import { useCallback, useEffect, useRef, useState } from 'react';
import {
  createDefaultGameInstanceStatus,
  type GameInstanceState,
  type GameInstanceStatus,
  type GameSessionPhase,
  type HotplugSyncReport,
  type LaunchGameRequest,
} from '../../api/ipc';
import { translateBackendMessage } from '../../utils/format';
import type { DesktopClient, NotifyFn, TranslateFn } from './types';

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

export interface UseGameInstanceParams {
  client: DesktopClient;
  tRef: RefObject<TranslateFn>;
  notify: NotifyFn;
}

export function useGameInstance({ client, tRef, notify }: UseGameInstanceParams) {
  const [gameStatus, setGameStatus] = useState<GameInstanceStatus>(() =>
    createDefaultGameInstanceStatus(),
  );
  const [gameBusy, setGameBusy] = useState(false);
  const [lastHotplugReport, setLastHotplugReport] = useState<HotplugSyncReport | null>(null);
  const [hotplugReloadToastOpen, setHotplugReloadToastOpen] = useState(false);

  const gameStatusRef = useRef<GameInstanceStatus>(gameStatus);
  const gameBusyRef = useRef(false);
  const busyCountRef = useRef(0);
  const statusSeqRef = useRef(0);
  const lastCommittedSeqRef = useRef(0);
  const lastProbeAtRef = useRef(0);
  const manualSyncInFlightRef = useRef(false);
  const hotplugNotifySeqRef = useRef(0);
  const lastHotplugSnackIdRef = useRef<number | null>(null);
  const pendingOrderReloadRef = useRef<{ pid: number | null } | null>(null);
  const hotplugNotifyHistoryRef = useRef<
    Array<{ seq: number; vpkBaseNames: string[]; deferredOrWarned: boolean }>
  >([]);

  const markPendingHotplugOrderReload = useCallback((pid: number | null = null) => {
    pendingOrderReloadRef.current = { pid };
  }, []);

  const clearPendingHotplugOrderReload = useCallback(() => {
    pendingOrderReloadRef.current = null;
    setHotplugReloadToastOpen(false);
  }, []);

  const dismissHotplugReloadToast = useCallback(() => {
    setHotplugReloadToastOpen(false);
  }, []);

  const enterGameBusy = useCallback(() => {
    busyCountRef.current += 1;
    gameBusyRef.current = true;
    setGameBusy(true);
  }, []);

  const leaveGameBusy = useCallback(() => {
    busyCountRef.current = Math.max(0, busyCountRef.current - 1);
    const active = busyCountRef.current > 0;
    gameBusyRef.current = active;
    setGameBusy(active);
  }, []);

  const getHotplugNotifySeq = useCallback(() => hotplugNotifySeqRef.current, []);
  const getLastHotplugSnackId = useCallback(() => lastHotplugSnackIdRef.current, []);

  const hasHotplugNotifiedForAddon = useCallback(
    (sinceSeq: number, fileNameOrPath?: string | null): boolean => {
      if (hotplugNotifySeqRef.current === sinceSeq) {
        return false;
      }
      const rawTarget = fileNameOrPath?.trim() ?? '';
      const targetBase = rawTarget
        ? (rawTarget.replace(/\\/g, '/').split('/').pop() ?? rawTarget)
            .replace(/\.disabled$/i, '')
            .toLowerCase()
        : '';
      for (const entry of hotplugNotifyHistoryRef.current) {
        if (entry.seq <= sinceSeq) continue;
        if (!targetBase) {
          return true;
        }
        if (entry.vpkBaseNames.includes(targetBase)) {
          return true;
        }
        if (
          entry.vpkBaseNames.length === 0 &&
          entry.deferredOrWarned &&
          gameStatusRef.current.hookAttached
        ) {
          return true;
        }
      }
      return false;
    },
    [],
  );

  const commitGameStatus = useCallback((seq: number, next: GameInstanceStatus) => {
    if (seq < lastCommittedSeqRef.current) {
      return;
    }
    lastCommittedSeqRef.current = seq;
    lastProbeAtRef.current = Date.now();
    gameStatusRef.current = next;
    setGameStatus(next);

    if (next.state === 'stopped') {
      pendingOrderReloadRef.current = null;
      setHotplugReloadToastOpen(false);
    } else {
      if (next.state !== 'hook_ready') {
        setHotplugReloadToastOpen(false);
      }
      const pending = pendingOrderReloadRef.current;
      if (pending !== null) {
        if (pending.pid !== null && next.pid !== null && pending.pid !== next.pid) {
          pendingOrderReloadRef.current = null;
          setHotplugReloadToastOpen(false);
        } else if (next.state === 'hook_ready') {
          pendingOrderReloadRef.current = null;
          setHotplugReloadToastOpen(true);
        }
      }
    }
  }, []);

  const bumpStatusSeq = useCallback(() => {
    statusSeqRef.current += 1;
    return statusSeqRef.current;
  }, []);

  const formatErr = useCallback(
    (err: unknown): string =>
      translateBackendMessage(err instanceof Error ? err.message : String(err), tRef.current),
    [tRef],
  );

  const refreshGameStatus = useCallback(
    async (options?: { silent?: boolean }): Promise<GameInstanceStatus | null> => {
      lastProbeAtRef.current = Date.now();
      const seq = bumpStatusSeq();
      try {
        const raw = await client.getGameInstanceStatus();
        const normalized = normalizeGameInstanceStatus(raw);
        if (normalized) {
          commitGameStatus(seq, normalized);
          return normalized;
        }
        return null;
      } catch (err) {
        if (!options?.silent) {
          notify(formatErr(err), { tone: 'error' });
        }
        return null;
      }
    },
    [bumpStatusSeq, client, commitGameStatus, formatErr, notify],
  );

  useEffect(() => {
    let active = true;
    lastProbeAtRef.current = Date.now();
    const seq = bumpStatusSeq();
    void client
      .getGameInstanceStatus()
      .then((raw) => {
        if (!active) return;
        const normalized = normalizeGameInstanceStatus(raw);
        if (normalized) {
          commitGameStatus(seq, normalized);
        }
      })
      .catch(() => {
        // Ignore initial status probe errors on startup.
      });
    return () => {
      active = false;
    };
  }, [bumpStatusSeq, client, commitGameStatus]);

  useEffect(() => {
    if (typeof window === 'undefined' || typeof document === 'undefined') {
      return;
    }
    const handleWindowActive = () => {
      if (document.visibilityState === 'hidden') return;
      if (gameBusyRef.current || manualSyncInFlightRef.current) return;
      if (Date.now() - lastProbeAtRef.current < 500) return;
      void refreshGameStatus({ silent: true });
    };
    window.addEventListener('focus', handleWindowActive);
    document.addEventListener('visibilitychange', handleWindowActive);
    return () => {
      window.removeEventListener('focus', handleWindowActive);
      document.removeEventListener('visibilitychange', handleWindowActive);
    };
  }, [refreshGameStatus]);

  const handleGameInstanceStatusChanged = useCallback(
    (rawStatus: GameInstanceStatus) => {
      const normalized = normalizeGameInstanceStatus(rawStatus);
      if (!normalized) return;
      const seq = bumpStatusSeq();
      commitGameStatus(seq, normalized);
    },
    [bumpStatusSeq, commitGameStatus],
  );

  const notifyHotplugReport = useCallback(
    (report: HotplugSyncReport): number | null => {
      const translatedWarnings = report.warnings
        .map((w) => translateBackendMessage(w, tRef.current))
        .filter(Boolean);
      const hasErrorWarning = report.warnings.some((w) => w.includes('errors.'));
      const syncSummary = report.deferredToMainMenu
        ? tRef.current('game.toastHotplugDeferred')
        : report.applied
          ? tRef.current('game.toastHotplugSynced', {
              mounted: report.mountedVpks.length,
              unmounted: report.unmountedVpks.length,
            })
          : '';
      if (translatedWarnings.length > 0) {
        const hasCounts = report.mountedVpks.length > 0 || report.unmountedVpks.length > 0;
        const parts = [...(syncSummary && hasCounts ? [syncSummary] : []), ...translatedWarnings];
        const id = notify(parts.join(' · '), hasErrorWarning ? { tone: 'error' } : undefined);
        return typeof id === 'number' ? id : null;
      }
      if (syncSummary) {
        const id = notify(syncSummary);
        return typeof id === 'number' ? id : null;
      }
      return null;
    },
    [notify, tRef],
  );

  const handleAddonHotplugApplied = useCallback(
    (rawReport: HotplugSyncReport) => {
      const report = normalizeHotplugSyncReport(rawReport);
      if (!report) return;
      setLastHotplugReport(report);
      if (manualSyncInFlightRef.current) {
        return;
      }
      const recordNotifiedReport = (rep: HotplugSyncReport) => {
        hotplugNotifySeqRef.current += 1;
        const vpkBaseNames = [...rep.mountedVpks, ...rep.unmountedVpks]
          .map((p) => (p.replace(/\\/g, '/').split('/').pop() ?? p).replace(/\.disabled$/i, '').toLowerCase())
          .filter(Boolean);
        hotplugNotifyHistoryRef.current.push({
          seq: hotplugNotifySeqRef.current,
          vpkBaseNames,
          deferredOrWarned: rep.deferredToMainMenu || rep.warnings.length > 0,
        });
        if (hotplugNotifyHistoryRef.current.length > 32) {
          hotplugNotifyHistoryRef.current.splice(0, hotplugNotifyHistoryRef.current.length - 32);
        }
      };

      if (report.warnings.length > 0 || report.deferredToMainMenu || report.applied) {
        recordNotifiedReport(report);
        const snackId = notifyHotplugReport(report);
        if (snackId !== null) {
          lastHotplugSnackIdRef.current = snackId;
        }
      }
    },
    [notifyHotplugReport],
  );

  const launchGame = useCallback(
    async (request: LaunchGameRequest = {}): Promise<GameInstanceStatus | null> => {
      if (gameBusyRef.current) return null;
      enterGameBusy();
      const seq = bumpStatusSeq();
      try {
        const raw = await client.launchGame(request);
        const normalized = normalizeGameInstanceStatus(raw);
        if (normalized) {
          commitGameStatus(seq, normalized);
          if (normalized.state === 'error' && normalized.lastError) {
            notify(translateBackendMessage(normalized.lastError, tRef.current), {
              tone: 'error',
            });
          } else {
            notify(
              normalized.hookAttached
                ? tRef.current('game.toastLaunchedReady')
                : tRef.current('game.toastLaunched'),
            );
          }
          return normalized;
        }
        return null;
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
        return null;
      } finally {
        leaveGameBusy();
      }
    },
    [bumpStatusSeq, client, commitGameStatus, enterGameBusy, formatErr, leaveGameBusy, notify, tRef],
  );

  const attachGameHook = useCallback(async (): Promise<GameInstanceStatus | null> => {
    if (gameBusyRef.current) return null;
    enterGameBusy();
    const seq = bumpStatusSeq();
    try {
      const raw = await client.attachGameHook();
      const normalized = normalizeGameInstanceStatus(raw);
      if (normalized) {
        commitGameStatus(seq, normalized);
        if (normalized.state === 'error' && normalized.lastError) {
          notify(translateBackendMessage(normalized.lastError, tRef.current), { tone: 'error' });
        } else if (normalized.hookAttached) {
          notify(tRef.current('game.toastHookAttached', { count: normalized.mountedVpkCount }));
        }
        return normalized;
      }
      return null;
    } catch (err) {
      notify(formatErr(err), { tone: 'error' });
      return null;
    } finally {
      leaveGameBusy();
    }
  }, [bumpStatusSeq, client, commitGameStatus, enterGameBusy, formatErr, leaveGameBusy, notify, tRef]);

  const detachGameHook = useCallback(async (): Promise<GameInstanceStatus | null> => {
    if (gameBusyRef.current) return null;
    enterGameBusy();
    const seq = bumpStatusSeq();
    try {
      const raw = await client.detachGameHook();
      const normalized = normalizeGameInstanceStatus(raw);
      if (normalized) {
        commitGameStatus(seq, normalized);
        notify(tRef.current('game.toastHookDetached'));
        return normalized;
      }
      return null;
    } catch (err) {
      notify(formatErr(err), { tone: 'error' });
      return null;
    } finally {
      leaveGameBusy();
    }
  }, [bumpStatusSeq, client, commitGameStatus, enterGameBusy, formatErr, leaveGameBusy, notify, tRef]);

  const syncGameHotplug = useCallback(
    async (forceFullReload = false): Promise<HotplugSyncReport | null> => {
      if (gameBusyRef.current) return null;
      pendingOrderReloadRef.current = null;
      setHotplugReloadToastOpen(false);
      enterGameBusy();
      manualSyncInFlightRef.current = true;
      try {
        const raw = await client.syncGameHotplug(forceFullReload);
        const report = normalizeHotplugSyncReport(raw);
        if (report) {
          setLastHotplugReport(report);
          notifyHotplugReport(report);
          return report;
        }
        return null;
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
        return null;
      } finally {
        manualSyncInFlightRef.current = false;
        leaveGameBusy();
      }
    },
    [client, enterGameBusy, formatErr, leaveGameBusy, notify, notifyHotplugReport],
  );

  return {
    gameStatus,
    gameStatusRef,
    gameBusy,
    lastHotplugReport,
    hotplugReloadToastOpen,
    markPendingHotplugOrderReload,
    clearPendingHotplugOrderReload,
    dismissHotplugReloadToast,
    getHotplugNotifySeq,
    getLastHotplugSnackId,
    hasHotplugNotifiedForAddon,
    refreshGameStatus,
    launchGame,
    attachGameHook,
    detachGameHook,
    syncGameHotplug,
    handleGameInstanceStatusChanged,
    handleAddonHotplugApplied,
  };
}
