import type { RefObject } from 'react';
import { useCallback, useEffect, useRef, useState } from 'react';
import {
  createDefaultGameInstanceStatus,
  type GameInstanceStatus,
  type HotplugSyncReport,
  type LaunchGameRequest,
} from '../../api/ipc';
import { translateBackendMessage } from '../../utils/format';
import { formatErr } from './actionHelpers';
import {
  normalizeGameInstanceStatus,
  normalizeHotplugSyncReport,
} from './gameStatusNormalizer';
import type { DesktopClient, NotifyFn, TranslateFn } from './types';

export { normalizeGameInstanceStatus, normalizeHotplugSyncReport } from './gameStatusNormalizer';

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
          notify(formatErr(err, tRef.current), { tone: 'error' });
        }
        return null;
      }
    },
    [bumpStatusSeq, client, commitGameStatus, notify, tRef],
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
      if (report.warnings.length > 0 || report.deferredToMainMenu || report.applied) {
        hotplugNotifySeqRef.current += 1;
        const vpkBaseNames = [...report.mountedVpks, ...report.unmountedVpks]
          .map((p) =>
            (p.replace(/\\/g, '/').split('/').pop() ?? p).replace(/\.disabled$/i, '').toLowerCase(),
          )
          .filter(Boolean);
        hotplugNotifyHistoryRef.current.push({
          seq: hotplugNotifySeqRef.current,
          vpkBaseNames,
          deferredOrWarned: report.deferredToMainMenu || report.warnings.length > 0,
        });
        if (hotplugNotifyHistoryRef.current.length > 32) {
          hotplugNotifyHistoryRef.current.splice(0, hotplugNotifyHistoryRef.current.length - 32);
        }
        const snackId = notifyHotplugReport(report);
        if (snackId !== null) {
          lastHotplugSnackIdRef.current = snackId;
        }
      }
    },
    [notifyHotplugReport],
  );

  const runGameCommand = useCallback(
    async (
      invoke: () => Promise<unknown>,
      onSuccess: (normalized: GameInstanceStatus) => void,
    ): Promise<GameInstanceStatus | null> => {
      if (gameBusyRef.current) return null;
      enterGameBusy();
      const seq = bumpStatusSeq();
      try {
        const raw = await invoke();
        const normalized = normalizeGameInstanceStatus(raw);
        if (normalized) {
          commitGameStatus(seq, normalized);
          onSuccess(normalized);
          return normalized;
        }
        return null;
      } catch (err) {
        notify(formatErr(err, tRef.current), { tone: 'error' });
        return null;
      } finally {
        leaveGameBusy();
      }
    },
    [bumpStatusSeq, commitGameStatus, enterGameBusy, leaveGameBusy, notify, tRef],
  );

  const launchGame = useCallback(
    (request: LaunchGameRequest = {}) =>
      runGameCommand(
        () => client.launchGame(request),
        (normalized) => {
          if (normalized.state === 'error' && normalized.lastError) {
            notify(translateBackendMessage(normalized.lastError, tRef.current), { tone: 'error' });
          } else {
            notify(
              normalized.hookAttached
                ? tRef.current('game.toastLaunchedReady')
                : tRef.current('game.toastLaunched'),
            );
          }
        },
      ),
    [client, notify, runGameCommand, tRef],
  );

  const attachGameHook = useCallback(
    () =>
      runGameCommand(
        () => client.attachGameHook(),
        (normalized) => {
          if (normalized.state === 'error' && normalized.lastError) {
            notify(translateBackendMessage(normalized.lastError, tRef.current), { tone: 'error' });
          } else if (normalized.hookAttached) {
            notify(tRef.current('game.toastHookAttached', { count: normalized.mountedVpkCount }));
          }
        },
      ),
    [client, notify, runGameCommand, tRef],
  );

  const detachGameHook = useCallback(
    () =>
      runGameCommand(
        () => client.detachGameHook(),
        () => {
          notify(tRef.current('game.toastHookDetached'));
        },
      ),
    [client, notify, runGameCommand, tRef],
  );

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
        notify(formatErr(err, tRef.current), { tone: 'error' });
        return null;
      } finally {
        manualSyncInFlightRef.current = false;
        leaveGameBusy();
      }
    },
    [client, enterGameBusy, leaveGameBusy, notify, notifyHotplugReport, tRef],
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
