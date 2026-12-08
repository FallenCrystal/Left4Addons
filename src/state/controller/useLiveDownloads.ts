import type { RefObject } from 'react';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  DashboardSnapshot,
  FilterItemVerdict,
  GameInstanceStatus,
  HotplugSyncReport,
  LocalFilterDeploymentStatus,
  WorkshopDependency,
} from '../../api/ipc';
import { IpcError } from '../../api/ipc';
import { formatRedactedAddonLabel } from '../../utils/contentFilter';
import { translateBackendMessage } from '../../utils/format';
import type {
  DesktopClient,
  DownloadSpeedTracker,
  LiveDownloadState,
  MissingDependencyPrompt,
  NotifyFn,
  TranslateFn,
} from './types';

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
  onFilterVerdictsUpdated?: (
    verdicts: FilterItemVerdict[],
    policySignature?: string,
    cacheGeneration?: number,
  ) => void;
  onLocalFilterStatusChanged?: (status: LocalFilterDeploymentStatus) => void;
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
  onFilterVerdictsUpdated,
  onLocalFilterStatusChanged,
  onGameInstanceStatusChanged,
  onAddonHotplugApplied,
  onCoreEventsSubscribed,
}: UseLiveDownloadsParams) {
  const [liveDownloads, setLiveDownloads] = useState<Record<string, LiveDownloadState>>({});
  const [rawMissingDepPrompts, setRawMissingDepPrompts] = useState<MissingDependencyPrompt[]>([]);
  const [missingDepsToastOpen, setMissingDepsToastOpen] = useState(false);

  const downloadSeqRef = useRef(0);
  const liveDownloadsRef = useRef<Record<string, LiveDownloadState>>({});
  const speedTrackersRef = useRef<Map<string, DownloadSpeedTracker>>(new Map());
  const isWorkshopTitleRedactedRef = useRef(isWorkshopTitleRedacted);

  useEffect(() => {
    isWorkshopTitleRedactedRef.current = isWorkshopTitleRedacted;
  }, [isWorkshopTitleRedacted]);

  useEffect(() => {
    liveDownloadsRef.current = liveDownloads;
  }, [liveDownloads]);

  const installedWorkshopIds = useMemo(() => {
    const ids = new Set<string>();
    for (const addon of snapshot?.addons ?? []) {
      if (addon.workshopId && addon.installState === 'installed') {
        ids.add(addon.workshopId);
      }
    }
    return ids;
  }, [snapshot]);

  const hasPrunableMissingDeps =
    rawMissingDepPrompts.length > 0 &&
    rawMissingDepPrompts.some((prompt) =>
      prompt.dependencies.some(
        (dep) => installedWorkshopIds.has(dep.workshopId) || dep.workshopId in liveDownloads,
      ),
    );
  if (hasPrunableMissingDeps) {
    setRawMissingDepPrompts((prev) => {
      const next: MissingDependencyPrompt[] = [];
      for (const prompt of prev) {
        const filtered = prompt.dependencies.filter(
          (dep) => !installedWorkshopIds.has(dep.workshopId) && !(dep.workshopId in liveDownloads),
        );
        if (filtered.length > 0) {
          next.push(
            filtered.length === prompt.dependencies.length
              ? prompt
              : { ...prompt, dependencies: filtered },
          );
        }
      }
      return next;
    });
  }

  const missingDependencyPrompts = useMemo(() => {
    if (rawMissingDepPrompts.length === 0) return rawMissingDepPrompts;
    const out: MissingDependencyPrompt[] = [];
    for (const prompt of rawMissingDepPrompts) {
      const filtered = prompt.dependencies.filter(
        (dep) => !installedWorkshopIds.has(dep.workshopId) && !(dep.workshopId in liveDownloads),
      );
      if (filtered.length > 0) {
        out.push(
          filtered.length === prompt.dependencies.length
            ? prompt
            : { ...prompt, dependencies: filtered },
        );
      }
    }
    return out;
  }, [installedWorkshopIds, liveDownloads, rawMissingDepPrompts]);

  if (missingDepsToastOpen && missingDependencyPrompts.length === 0) {
    setMissingDepsToastOpen(false);
  }

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;

    void client
      .subscribeCoreEvents((ev) => {
        if (!active) return;
        if (ev.type === 'snapshot_updated') {
          void refresh();
        } else if (ev.type === 'download_progress') {
          const now = Date.now();
          if (ev.percent >= 100) {
            speedTrackersRef.current.delete(ev.workshopId);
            setLiveDownloads((prev) => {
              if (!(ev.workshopId in prev)) return prev;
              const copy = { ...prev };
              delete copy[ev.workshopId];
              return copy;
            });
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
        } else if (ev.type === 'missing_dependencies_detected') {
          const currentAddons = snapshotRef.current?.addons ?? [];
          const currentLive = liveDownloadsRef.current;
          const seen = new Set<string>();
          const actionable: WorkshopDependency[] = [];
          for (const dep of ev.dependencies) {
            if (
              !dep.workshopId ||
              dep.workshopId === ev.parentWorkshopId ||
              seen.has(dep.workshopId)
            ) {
              continue;
            }
            seen.add(dep.workshopId);
            if (currentLive[dep.workshopId]) continue;
            const localDep = currentAddons.find((a) => a.workshopId === dep.workshopId);
            if (localDep?.installState === 'installed') continue;
            actionable.push({
              workshopId: dep.workshopId,
              title: dep.title?.trim() || undefined,
              required: dep.required ?? true,
            });
          }
          if (actionable.length === 0) return;

          const now = Date.now();
          setRawMissingDepPrompts((prev) => {
            const existingIdx = prev.findIndex(
              (p) => p.parentWorkshopId === ev.parentWorkshopId,
            );
            if (existingIdx < 0) {
              return [
                {
                  parentWorkshopId: ev.parentWorkshopId,
                  parentTitle: ev.parentTitle?.trim() || undefined,
                  dependencies: actionable,
                  detectedAt: now,
                },
                ...prev,
              ];
            }
            const existing = prev[existingIdx];
            const mergedDeps = [...existing.dependencies];
            const existingIds = new Set(mergedDeps.map((d) => d.workshopId));
            for (const dep of actionable) {
              if (!existingIds.has(dep.workshopId)) {
                existingIds.add(dep.workshopId);
                mergedDeps.push(dep);
              } else {
                const idx = mergedDeps.findIndex((d) => d.workshopId === dep.workshopId);
                if (idx >= 0 && !mergedDeps[idx].title && dep.title) {
                  mergedDeps[idx] = { ...mergedDeps[idx], title: dep.title };
                }
              }
            }
            const copy = [...prev];
            copy[existingIdx] = {
              ...existing,
              parentTitle: ev.parentTitle?.trim() || existing.parentTitle,
              dependencies: mergedDeps,
              detectedAt: now,
            };
            return copy;
          });
          setMissingDepsToastOpen(true);
        } else if (ev.type === 'reconcile_issues_detected') {
          notify(tRef.current('toast.reconcileDetected', { count: ev.count }), {
            actionLabel: tRef.current('common.view'),
            onAction: () => onOpenReconcileRef.current?.(),
          });
        } else if (ev.type === 'watch_error') {
          notify(translateBackendMessage(ev.message, tRef.current), { tone: 'error' });
        } else if (ev.type === 'filter_verdicts_updated') {
          onFilterVerdictsUpdated?.(ev.verdicts, ev.policySignature ?? undefined, ev.cacheGeneration);
        } else if (ev.type === 'local_filter_status_changed') {
          onLocalFilterStatusChanged?.(ev.status);
        } else if (ev.type === 'game_instance_status_changed') {
          onGameInstanceStatusChanged?.(ev.status);
        } else if (ev.type === 'addon_hotplug_applied') {
          onAddonHotplugApplied?.(ev.report);
        }
      })
      .then((fn) => {
        if (!active) {
          fn();
          return;
        }
        unlisten = fn;
        onCoreEventsSubscribed?.();
      })
      .catch((err) => {
        if (!active) return;
        notify(
          translateBackendMessage(
            err instanceof Error ? err.message : String(err),
            tRef.current,
          ),
          { tone: 'error' },
        );
      });

    return () => {
      active = false;
      unlisten?.();
    };
  }, [
    client,
    notify,
    onAddonHotplugApplied,
    onCoreEventsSubscribed,
    onFilterVerdictsUpdated,
    onGameInstanceStatusChanged,
    onLocalFilterStatusChanged,
    onOpenReconcileRef,
    refresh,
    snapshotRef,
    tRef,
  ]);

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
        speedTrackersRef.current.delete(workshopId);
        if (liveDownloadsRef.current[workshopId]?.requestId === requestId) {
          const copy = { ...liveDownloadsRef.current };
          delete copy[workshopId];
          liveDownloadsRef.current = copy;
        }
        setLiveDownloads((prev) => {
          if (prev[workshopId]?.requestId !== requestId) return prev;
          const copy = { ...prev };
          delete copy[workshopId];
          return copy;
        });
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
        const gs = gameStatusRef.current;
        if (
          kind === 'download' && summary.enabled && gs.state !== 'stopped' && gs.state !== 'hook_ready'
        ) {
          const unhookedMsg = tRef.current(
            gs.canAttachHook
              ? 'game.toastEnabledWhileUnhookedCanHook'
              : 'game.toastEnabledWhileUnhooked',
            { count: 1 },
          );
          notify(`${doneMsg} · ${unhookedMsg}`);
        } else {
          notify(doneMsg);
        }
        return summary;
      } catch (err) {
        speedTrackersRef.current.delete(workshopId);
        if (liveDownloadsRef.current[workshopId]?.requestId === requestId) {
          const copy = { ...liveDownloadsRef.current };
          delete copy[workshopId];
          liveDownloadsRef.current = copy;
        }
        setLiveDownloads((prev) => {
          if (prev[workshopId]?.requestId !== requestId) return prev;
          const copy = { ...prev };
          delete copy[workshopId];
          return copy;
        });
        await refresh();
        if (kind === 'download') {
          const parentInstalled = snapshotRef.current?.addons.some(
            (a) => a.workshopId === workshopId && a.installState === 'installed',
          );
          if (!parentInstalled) {
            setRawMissingDepPrompts((prev) =>
              prev.some((p) => p.parentWorkshopId === workshopId)
                ? prev.filter((p) => p.parentWorkshopId !== workshopId)
                : prev,
            );
          }
        }
        if (err instanceof IpcError && err.code === 'cancelled') {
          notify(tRef.current('toast.downloadCancelled', { id: workshopId }));
        } else {
          notify(
            translateBackendMessage(err instanceof Error ? err.message : String(err), tRef.current),
            { tone: 'error' },
          );
        }
        return null;
      }
    },
    [
      client,
      gameStatusRef,
      getHotplugNotifySeq,
      hasHotplugNotifiedForAddon,
      notify,
      refresh,
      snapshotRef,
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

  const dismissMissingDepsToast = useCallback(() => {
    setMissingDepsToastOpen(false);
  }, []);

  const ignoreMissingDependencies = useCallback(
    (parentWorkshopId?: string, depWorkshopId?: string) => {
      if (!parentWorkshopId) {
        setRawMissingDepPrompts([]);
        setMissingDepsToastOpen(false);
        return;
      }
      setRawMissingDepPrompts((prev) => {
        const next: MissingDependencyPrompt[] = [];
        for (const prompt of prev) {
          if (prompt.parentWorkshopId !== parentWorkshopId) {
            next.push(prompt);
            continue;
          }
          if (depWorkshopId) {
            const remaining = prompt.dependencies.filter(
              (dep) => dep.workshopId !== depWorkshopId,
            );
            if (remaining.length > 0) {
              next.push({ ...prompt, dependencies: remaining });
            }
          }
        }
        return next;
      });
    },
    [],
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

      setRawMissingDepPrompts((prev) => {
        const next: MissingDependencyPrompt[] = [];
        for (const prompt of prev) {
          const remaining = prompt.dependencies.filter((dep) => !seen.has(dep.workshopId));
          if (remaining.length > 0) {
            next.push(
              remaining.length === prompt.dependencies.length
                ? prompt
                : { ...prompt, dependencies: remaining },
            );
          }
        }
        return next;
      });

      for (const item of unique) {
        void runTransfer(item.workshopId, 'download', item.title);
      }
    },
    [runTransfer],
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
          speedTrackersRef.current.delete(workshopId);
          setLiveDownloads((prev) => {
            if (!(workshopId in prev)) return prev;
            const copy = { ...prev };
            delete copy[workshopId];
            return copy;
          });
          notify(tRef.current('toast.cancelUnavailable', { id: workshopId }));
          await refresh();
          const parentInstalled = snapshotRef.current?.addons.some(
            (a) => a.workshopId === workshopId && a.installState === 'installed',
          );
          if (!parentInstalled) {
            setRawMissingDepPrompts((prev) =>
              prev.some((p) => p.parentWorkshopId === workshopId)
                ? prev.filter((p) => p.parentWorkshopId !== workshopId)
                : prev,
            );
          }
        }
      } catch (err) {
        setLiveDownloads((prev) => {
          const current = prev[workshopId];
          if (!current) return prev;
          return { ...prev, [workshopId]: { ...current, cancelling: false } };
        });
        notify(
          translateBackendMessage(
            err instanceof Error ? err.message : String(err),
            tRef.current,
          ),
          { tone: 'error' },
        );
      }
    },
    [client, notify, refresh, snapshotRef, tRef],
  );

  const clearingAllRef = useRef(false);
  const clearingIdsRef = useRef<Set<string>>(new Set());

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
        notify(
          translateBackendMessage(
            err instanceof Error ? err.message : String(err),
            tRef.current,
          ),
          { tone: 'error' },
        );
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
      notify(
        translateBackendMessage(
          err instanceof Error ? err.message : String(err),
          tRef.current,
        ),
        { tone: 'error' },
      );
      return 0;
    } finally {
      clearingAllRef.current = false;
    }
  }, [client, notify, refresh, tRef]);

  return {
    liveDownloads,
    missingDependencyPrompts,
    missingDepsToastOpen: missingDepsToastOpen && missingDependencyPrompts.length > 0,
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
