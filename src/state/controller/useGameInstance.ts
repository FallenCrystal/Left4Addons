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

  const statusSeqRef = useRef(0);
  const lastCommittedSeqRef = useRef(0);
  const manualSyncInFlightRef = useRef(false);

  const commitGameStatus = useCallback((seq: number, next: GameInstanceStatus) => {
    if (seq < lastCommittedSeqRef.current) {
      return;
    }
    lastCommittedSeqRef.current = seq;
    setGameStatus(next);
  }, []);

  const bumpStatusSeq = useCallback(() => {
    statusSeqRef.current += 1;
    return statusSeqRef.current;
  }, []);

  const refreshGameStatus = useCallback(
    async (options?: { silent?: boolean }): Promise<GameInstanceStatus | null> => {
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
          notify(err instanceof Error ? err.message : String(err), { tone: 'error' });
        }
        return null;
      }
    },
    [bumpStatusSeq, client, commitGameStatus, notify],
  );

  useEffect(() => {
    let active = true;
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

  const handleGameInstanceStatusChanged = useCallback(
    (rawStatus: GameInstanceStatus) => {
      const normalized = normalizeGameInstanceStatus(rawStatus);
      if (!normalized) return;
      const seq = bumpStatusSeq();
      commitGameStatus(seq, normalized);
    },
    [bumpStatusSeq, commitGameStatus],
  );

  const handleAddonHotplugApplied = useCallback(
    (rawReport: HotplugSyncReport) => {
      const report = normalizeHotplugSyncReport(rawReport);
      if (!report) return;
      setLastHotplugReport(report);
      if (manualSyncInFlightRef.current) {
        return;
      }
      if (report.warnings.length > 0) {
        notify(report.warnings[0]);
      } else if (report.deferredToMainMenu) {
        notify(tRef.current('game.toastHotplugDeferred'));
      }
    },
    [notify, tRef],
  );

  const launchGameInsecure = useCallback(
    async (request: LaunchGameRequest = {}): Promise<GameInstanceStatus | null> => {
      setGameBusy(true);
      const seq = bumpStatusSeq();
      try {
        const raw = await client.launchGameInsecure(request);
        const normalized = normalizeGameInstanceStatus(raw);
        if (normalized) {
          commitGameStatus(seq, normalized);
          if (normalized.state === 'error' && normalized.lastError) {
            notify(normalized.lastError, { tone: 'error' });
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
        notify(err instanceof Error ? err.message : String(err), { tone: 'error' });
        return null;
      } finally {
        setGameBusy(false);
      }
    },
    [bumpStatusSeq, client, commitGameStatus, notify, tRef],
  );

  const attachGameHook = useCallback(async (): Promise<GameInstanceStatus | null> => {
    setGameBusy(true);
    const seq = bumpStatusSeq();
    try {
      const raw = await client.attachGameHook();
      const normalized = normalizeGameInstanceStatus(raw);
      if (normalized) {
        commitGameStatus(seq, normalized);
        if (normalized.state === 'error' && normalized.lastError) {
          notify(normalized.lastError, { tone: 'error' });
        } else if (normalized.hookAttached) {
          notify(tRef.current('game.toastHookAttached', { count: normalized.mountedVpkCount }));
        }
        return normalized;
      }
      return null;
    } catch (err) {
      notify(err instanceof Error ? err.message : String(err), { tone: 'error' });
      return null;
    } finally {
      setGameBusy(false);
    }
  }, [bumpStatusSeq, client, commitGameStatus, notify, tRef]);

  const detachGameHook = useCallback(async (): Promise<GameInstanceStatus | null> => {
    setGameBusy(true);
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
      notify(err instanceof Error ? err.message : String(err), { tone: 'error' });
      return null;
    } finally {
      setGameBusy(false);
    }
  }, [bumpStatusSeq, client, commitGameStatus, notify, tRef]);

  const syncGameHotplug = useCallback(
    async (forceFullReload = false): Promise<HotplugSyncReport | null> => {
      setGameBusy(true);
      manualSyncInFlightRef.current = true;
      try {
        const raw = await client.syncGameHotplug(forceFullReload);
        const report = normalizeHotplugSyncReport(raw);
        if (report) {
          setLastHotplugReport(report);
          if (report.warnings.length > 0) {
            notify(report.warnings[0]);
          } else if (report.deferredToMainMenu) {
            notify(tRef.current('game.toastHotplugDeferred'));
          } else {
            notify(
              tRef.current('game.toastHotplugSynced', {
                mounted: report.mountedVpks.length,
                unmounted: report.unmountedVpks.length,
              }),
            );
          }
          return report;
        }
        return null;
      } catch (err) {
        notify(err instanceof Error ? err.message : String(err), { tone: 'error' });
        return null;
      } finally {
        manualSyncInFlightRef.current = false;
        setGameBusy(false);
      }
    },
    [client, notify, tRef],
  );

  return {
    gameStatus,
    gameBusy,
    lastHotplugReport,
    refreshGameStatus,
    launchGameInsecure,
    attachGameHook,
    detachGameHook,
    syncGameHotplug,
    handleGameInstanceStatusChanged,
    handleAddonHotplugApplied,
  };
}
