import type { RefObject } from 'react';
import { useCallback, useEffect, useRef, useState } from 'react';
import type {
  DashboardSnapshot,
  FilterItemVerdict,
  GameInstanceStatus,
  HotplugSyncReport,
  LocalFilterStatus,
  WorkshopItemRecord,
} from '../../api/ipc';
import { IpcError } from '../../api/ipc';
import { formatRedactedAddonLabel } from '../../utils/contentFilter';
import { formatErr, formatUnhookedEnableToast } from './actionHelpers';
import type { FilterEvalPriority } from './contentFilterQueue';
import type {
  DesktopClient,
  DownloadSpeedTracker,
  LiveDownloadState,
  NotifyFn,
  TranslateFn,
} from './types';
import {
  useCoreEventSubscription,
  type DownloadProgressEvent,
} from './useCoreEventSubscription';
import { useMissingDependencies } from './useMissingDependencies';

export interface UseLiveDownloadsParams {
  client: DesktopClient;
  snapshot: DashboardSnapshot | null;
  snapshotRef: RefObject<DashboardSnapshot | null>;
  gameStatusRef: RefObject<GameInstanceStatus>;
  getHotplugNotifySeq: () => number;
  hasHotplugNotifiedForAddon?: (sinceSeq: number, fileNameOrPath?: string | null) => boolean;
  tRef: RefObject<TranslateFn>;
  onOpenReconcileRef: RefObject<(() => void) | undefined>;
  notify: NotifyFn;
  refresh: () => Promise<boolean>;
  isWorkshopTitleRedacted?: (
    workshopId: string,
    rawTitle?: string,
    addonId?: string,
    options?: { transferKind?: 'download' | 'update' },
  ) => boolean;
  registerWorkshopItems?: (
    items: WorkshopItemRecord[],
    options?: { onlyIfMissing?: boolean; priority?: FilterEvalPriority },
  ) => void;
  onFilterVerdictsUpdated?: (
    verdicts: FilterItemVerdict[],
    policySignature?: string,
    cacheGeneration?: number,
  ) => void;
  onLocalFilterStatusChanged?: (status: LocalFilterStatus) => void;
  onGameInstanceStatusChanged?: (status: GameInstanceStatus) => void;
  onAddonHotplugApplied?: (report: HotplugSyncReport) => void;
  onCoreEventsSubscribed?: () => void;
}

export function useLiveDownloads({
  client,
  snapshot,
  snapshotRef,
  gameStatusRef,
  getHotplugNotifySeq,
  hasHotplugNotifiedForAddon,
  tRef,
  onOpenReconcileRef,
  notify,
  refresh,
  isWorkshopTitleRedacted,
  registerWorkshopItems,
  onFilterVerdictsUpdated,
  onLocalFilterStatusChanged,
  onGameInstanceStatusChanged,
  onAddonHotplugApplied,
  onCoreEventsSubscribed,
}: UseLiveDownloadsParams) {
  const [liveDownloads, setLiveDownloads] = useState<Record<string, LiveDownloadState>>({});

  const downloadSeqRef = useRef(0);
  const liveDownloadsRef = useRef<Record<string, LiveDownloadState>>({});
  const speedTrackersRef = useRef<Map<string, DownloadSpeedTracker>>(new Map());
  const isWorkshopTitleRedactedRef = useRef(isWorkshopTitleRedacted);
  const clearingAllRef = useRef(false);
  const clearingIdsRef = useRef<Set<string>>(new Set());

  useEffect(() => {
    isWorkshopTitleRedactedRef.current = isWorkshopTitleRedacted;
  }, [isWorkshopTitleRedacted]);

  useEffect(() => {
    liveDownloadsRef.current = liveDownloads;
  }, [liveDownloads]);

  const clearLiveDownload = useCallback((workshopId: string, requestId?: number) => {
    speedTrackersRef.current.delete(workshopId);
    const currentRefEntry = liveDownloadsRef.current[workshopId];
    if (currentRefEntry && (requestId === undefined || currentRefEntry.requestId === requestId)) {
      const copy = { ...liveDownloadsRef.current };
      delete copy[workshopId];
      liveDownloadsRef.current = copy;
    }
    setLiveDownloads((prev) => {
      const existing = prev[workshopId];
      if (!existing || (requestId !== undefined && existing.requestId !== requestId)) {
        return prev;
      }
      const copy = { ...prev };
      delete copy[workshopId];
      return copy;
    });
  }, []);

  const {
    missingDependencyPrompts,
    missingDepsToastOpen,
    handleMissingDependenciesDetected,
    pruneUninstalledParentPrompt,
    removeDepsFromPrompts,
    dismissMissingDepsToast,
    ignoreMissingDependencies,
  } = useMissingDependencies({
    snapshot,
    snapshotRef,
    liveDownloads,
    liveDownloadsRef,
    registerWorkshopItems,
  });

  const handleDownloadProgress = useCallback(
    (ev: DownloadProgressEvent) => {
      const now = Date.now();
      if (ev.percent >= 100) {
        clearLiveDownload(ev.workshopId);
        return;
      }
      const hasBackendSpeed =
        typeof ev.speedBps === 'number' && Number.isFinite(ev.speedBps) && ev.speedBps >= 0;
      const prevTracker = speedTrackersRef.current.get(ev.workshopId);
      if (!prevTracker || ev.downloaded < prevTracker.lastSampleBytes) {
        speedTrackersRef.current.set(ev.workshopId, {
          latestDownloaded: ev.downloaded,
          lastSampleBytes: ev.downloaded,
          lastSampleAt: now,
          lastEventAt: now,
          backendSpeed: hasBackendSpeed,
        });
      } else {
        prevTracker.latestDownloaded = ev.downloaded;
        prevTracker.lastEventAt = now;
        prevTracker.backendSpeed = hasBackendSpeed;
      }
      setLiveDownloads((prev) => {
        const existing = prev[ev.workshopId];
        const fallbackTitle = snapshotRef.current?.addons.find(
          (a) => a.workshopId === ev.workshopId,
        )?.title;
        const rawTitle = ev.title?.trim() || existing?.title || fallbackTitle;
        const title =
          rawTitle && !isWorkshopTitleRedactedRef.current?.(ev.workshopId, rawTitle)
            ? rawTitle
            : undefined;
        return {
          ...prev,
          [ev.workshopId]: {
            requestId: existing?.requestId ?? 0,
            taskId: ev.taskId,
            workshopId: ev.workshopId,
            title,
            downloaded: ev.downloaded,
            total: ev.total ?? undefined,
            percent: ev.percent,
            speedBps: hasBackendSpeed ? Math.round(ev.speedBps!) : (existing?.speedBps ?? 0),
            hasProgress: true,
            cancelling: existing?.cancelling ?? false,
            updatedAt: now,
          },
        };
      });
    },
    [clearLiveDownload, snapshotRef],
  );

  useCoreEventSubscription({
    client,
    tRef,
    onOpenReconcileRef,
    notify,
    refresh,
    onDownloadProgress: handleDownloadProgress,
    onMissingDependenciesDetected: handleMissingDependenciesDetected,
    onFilterVerdictsUpdated,
    onLocalFilterStatusChanged,
    onGameInstanceStatusChanged,
    onAddonHotplugApplied,
    onCoreEventsSubscribed,
  });

  const hasLiveDownloads = Object.keys(liveDownloads).length > 0;

  useEffect(() => {
    if (!hasLiveDownloads) return;
    const timer = window.setInterval(() => {
      const now = Date.now();
      const current = liveDownloadsRef.current;
      const updates = new Map<string, number>();

      for (const [wid, dl] of Object.entries(current)) {
        const tracker = speedTrackersRef.current.get(wid);
        if (!dl.hasProgress || !tracker) continue;

        if (tracker.backendSpeed) {
          if (now - tracker.lastEventAt >= 1500 && dl.speedBps !== 0) {
            updates.set(wid, 0);
          }
        } else {
          const elapsedSec = (now - tracker.lastSampleAt) / 1000;
          if (elapsedSec > 0) {
            const delta = Math.max(0, tracker.latestDownloaded - tracker.lastSampleBytes);
            const nextSpeed = Math.round(delta / elapsedSec);
            tracker.lastSampleBytes = tracker.latestDownloaded;
            tracker.lastSampleAt = now;
            if (nextSpeed !== dl.speedBps) {
              updates.set(wid, nextSpeed);
            }
          }
        }
      }

      if (updates.size === 0) return;

      setLiveDownloads((prev) => {
        let changed = false;
        const next: Record<string, LiveDownloadState> = {};
        for (const [wid, dl] of Object.entries(prev)) {
          const updatedSpeed = updates.get(wid);
          if (updatedSpeed !== undefined && updatedSpeed !== dl.speedBps) {
            changed = true;
            next[wid] = { ...dl, speedBps: updatedSpeed };
          } else {
            next[wid] = dl;
          }
        }
        return changed ? next : prev;
      });
    }, 1000);

    return () => {
      window.clearInterval(timer);
    };
  }, [hasLiveDownloads]);

  const runTransfer = useCallback(
    async (workshopId: string, kind: 'download' | 'update', titleHint?: string) => {
      if (liveDownloadsRef.current[workshopId]) {
        return null;
      }
      downloadSeqRef.current += 1;
      const requestId = downloadSeqRef.current;
      const shouldRedactTitle = (
        rawTitle?: string,
        addonId?: string,
        options?: { transferKind?: 'download' | 'update' },
      ): boolean =>
        isWorkshopTitleRedactedRef.current?.(workshopId, rawTitle, addonId, options) ?? false;
      const trimmedHint = titleHint?.trim() || undefined;
      const initialTitle =
        trimmedHint && !shouldRedactTitle(trimmedHint) ? trimmedHint : undefined;

      notify(
        tRef.current(kind === 'update' ? 'toast.updateStarted' : 'toast.downloadStarted', {
          id: workshopId,
        }),
      );

      const pendingEntry: LiveDownloadState = {
        requestId,
        taskId: `pending-${requestId}-${workshopId}`,
        workshopId,
        title: initialTitle,
        downloaded: 0,
        percent: 0,
        speedBps: 0,
        hasProgress: false,
        cancelling: false,
        updatedAt: Date.now(),
      };
      liveDownloadsRef.current = {
        ...liveDownloadsRef.current,
        [workshopId]: pendingEntry,
      };
      setLiveDownloads((prev) => ({
        ...prev,
        [workshopId]: pendingEntry,
      }));

      const seqBefore = getHotplugNotifySeq();

      try {
        const summary =
          kind === 'update'
            ? await client.updateWorkshopItem(workshopId, initialTitle)
            : await client.downloadWorkshopItem(workshopId, initialTitle);
        clearLiveDownload(workshopId, requestId);
        await refresh();
        const suppressedByHotplug = hasHotplugNotifiedForAddon
          ? hasHotplugNotifiedForAddon(seqBefore, summary.currentFileName ?? summary.currentPath)
          : getHotplugNotifySeq() !== seqBefore;
        if (suppressedByHotplug) {
          return summary;
        }
        const toastTitle = shouldRedactTitle(summary.title, summary.id, { transferKind: kind })
          ? formatRedactedAddonLabel(workshopId, tRef.current)
          : summary.title;
        const doneMsg = tRef.current(
          kind === 'update' ? 'toast.updateDone' : 'toast.downloadDone',
          { title: toastTitle },
        );
        const unhookedMsg =
          kind === 'download' && summary.enabled
            ? formatUnhookedEnableToast(gameStatusRef.current, 1, tRef.current)
            : null;
        notify(unhookedMsg ? `${doneMsg} · ${unhookedMsg}` : doneMsg);
        return summary;
      } catch (err) {
        clearLiveDownload(workshopId, requestId);
        await refresh();
        if (kind === 'download') {
          pruneUninstalledParentPrompt(workshopId);
        }
        if (err instanceof IpcError && err.code === 'cancelled') {
          notify(tRef.current('toast.downloadCancelled', { id: workshopId }));
        } else {
          notify(formatErr(err, tRef.current), { tone: 'error' });
        }
        return null;
      }
    },
    [
      clearLiveDownload,
      client,
      gameStatusRef,
      getHotplugNotifySeq,
      hasHotplugNotifiedForAddon,
      notify,
      pruneUninstalledParentPrompt,
      refresh,
      tRef,
    ],
  );

  const downloadWorkshopItem = useCallback(
    (workshopId: string, title?: string) => runTransfer(workshopId, 'download', title),
    [runTransfer],
  );

  const updateWorkshopItem = useCallback(
    (workshopId: string, title?: string) => runTransfer(workshopId, 'update', title),
    [runTransfer],
  );

  const downloadMissingDependencies = useCallback(
    (items: { workshopId: string; title?: string }[]) => {
      const unique: { workshopId: string; title?: string }[] = [];
      const seen = new Set<string>();
      for (const item of items) {
        if (!item.workshopId || seen.has(item.workshopId)) continue;
        seen.add(item.workshopId);
        unique.push(item);
      }
      if (unique.length === 0) return;

      removeDepsFromPrompts(seen);
      for (const item of unique) {
        void runTransfer(item.workshopId, 'download', item.title);
      }
    },
    [removeDepsFromPrompts, runTransfer],
  );

  const cancelDownload = useCallback(
    async (workshopId: string) => {
      setLiveDownloads((prev) => {
        const current = prev[workshopId];
        if (!current) return prev;
        return { ...prev, [workshopId]: { ...current, cancelling: true } };
      });
      try {
        const accepted = await client.cancelDownload(workshopId);
        if (!accepted) {
          clearLiveDownload(workshopId);
          notify(tRef.current('toast.cancelUnavailable', { id: workshopId }));
          await refresh();
          pruneUninstalledParentPrompt(workshopId);
        }
      } catch (err) {
        setLiveDownloads((prev) => {
          const current = prev[workshopId];
          if (!current) return prev;
          return { ...prev, [workshopId]: { ...current, cancelling: false } };
        });
        notify(formatErr(err, tRef.current), { tone: 'error' });
      }
    },
    [clearLiveDownload, client, notify, pruneUninstalledParentPrompt, refresh, tRef],
  );

  const clearTask = useCallback(
    async (taskId: string): Promise<boolean> => {
      if (clearingAllRef.current || clearingIdsRef.current.has(taskId)) {
        return false;
      }
      clearingIdsRef.current.add(taskId);
      try {
        const removed = await client.clearTask(taskId);
        await refresh();
        return removed;
      } catch (err) {
        notify(formatErr(err, tRef.current), { tone: 'error' });
        return false;
      } finally {
        clearingIdsRef.current.delete(taskId);
      }
    },
    [client, notify, refresh, tRef],
  );

  const clearFinishedTasks = useCallback(async (): Promise<number> => {
    if (clearingAllRef.current || clearingIdsRef.current.size > 0) {
      return 0;
    }
    clearingAllRef.current = true;
    try {
      const count = await client.clearFinishedTasks();
      const refreshed = await refresh();
      if (refreshed && count > 0) {
        notify(tRef.current('toast.tasksCleared', { count }));
      }
      return count;
    } catch (err) {
      notify(formatErr(err, tRef.current), { tone: 'error' });
      return 0;
    } finally {
      clearingAllRef.current = false;
    }
  }, [client, notify, refresh, tRef]);

  return {
    liveDownloads,
    missingDependencyPrompts,
    missingDepsToastOpen,
    dismissMissingDepsToast,
    ignoreMissingDependencies,
    downloadMissingDependencies,
    downloadWorkshopItem,
    updateWorkshopItem,
    cancelDownload,
    clearTask,
    clearFinishedTasks,
  };
}
