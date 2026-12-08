import type { Dispatch, RefObject, SetStateAction } from 'react';
import { useCallback } from 'react';
import type {
  AddonBatchReport,
  AddonDirType,
  AppConfig,
  DashboardSnapshot,
  DependencyCheckResult,
  GameInstanceStatus,
  ReconcileAction,
  ReconcileBatchItem,
  RenameRuleConfig,
  SearchQuery,
  SteamCapabilities,
  SyncReport,
} from '../../api/ipc';
import { summarizeBatchReport, translateBackendMessage } from '../../utils/format';
import type { BatchDialogPayload, DesktopClient, NotifyFn, TranslateFn } from './types';

export interface UseAddonActionsParams {
  client: DesktopClient;
  isTauri: boolean;
  snapshotRef: RefObject<DashboardSnapshot | null>;
  gameStatusRef: RefObject<GameInstanceStatus>;
  getHotplugNotifySeq: () => number;
  tRef: RefObject<TranslateFn>;
  commitSnapshot: (seq: number, next: DashboardSnapshot) => boolean;
  commitSavedConfig: (config: AppConfig) => void;
  nextSnapshotSeq: () => number;
  notify: NotifyFn;
  refresh: () => Promise<boolean>;
  setScanning: Dispatch<SetStateAction<boolean>>;
  setSyncing: Dispatch<SetStateAction<boolean>>;
  setBusy: Dispatch<SetStateAction<boolean>>;
  setSyncReport: Dispatch<SetStateAction<SyncReport | null>>;
  setSteamCaps: Dispatch<SetStateAction<SteamCapabilities | null>>;
  setBatchReport: Dispatch<SetStateAction<BatchDialogPayload | null>>;
  onClearFailedFilterEvaluations?: () => void;
  onAfterSaveConfig?: () => void;
}

export function useAddonActions({
  client,
  isTauri,
  snapshotRef,
  gameStatusRef,
  getHotplugNotifySeq,
  tRef,
  commitSnapshot,
  commitSavedConfig,
  nextSnapshotSeq,
  notify,
  refresh,
  setScanning,
  setSyncing,
  setBusy,
  setSyncReport,
  setSteamCaps,
  setBatchReport,
  onClearFailedFilterEvaluations,
  onAfterSaveConfig,
}: UseAddonActionsParams) {
  const formatErr = useCallback(
    (err: unknown): string =>
      translateBackendMessage(err instanceof Error ? err.message : String(err), tRef.current),
    [tRef],
  );

  const handleBatchReport = useCallback(
    (
      report: AddonBatchReport,
      refreshOk: boolean,
      options?: { skipSuccessToast?: boolean; enabledAction?: boolean },
    ) => {
      const counts = summarizeBatchReport(report);
      if (counts.hasIssue) {
        setBatchReport({ batch: report });
        return false;
      }
      if (!refreshOk || options?.skipSuccessToast) {
        return true;
      }
      if (counts.applied > 0) {
        const gs = gameStatusRef.current;
        if (options?.enabledAction && gs.state !== 'stopped' && gs.state !== 'hook_ready') {
          notify(
            tRef.current(
              gs.canAttachHook
                ? 'game.toastEnabledWhileUnhookedCanHook'
                : 'game.toastEnabledWhileUnhooked',
              { count: counts.applied },
            ),
          );
        } else {
          notify(tRef.current('toast.appliedCount', { count: counts.applied }));
        }
      } else {
        notify(tRef.current('toast.unchangedAll'));
      }
      return true;
    },
    [gameStatusRef, notify, setBatchReport, tRef],
  );

  const scan = useCallback(async (): Promise<boolean> => {
    setScanning(true);
    onClearFailedFilterEvaluations?.();
    const seq = nextSnapshotSeq();
    try {
      const next = await client.scanWorkspace();
      commitSnapshot(seq, next);
      notify(tRef.current('toast.scanDone', { count: next.addons.length }));
      return true;
    } catch (err) {
      notify(formatErr(err), { tone: 'error' });
      return false;
    } finally {
      setScanning(false);
    }
  }, [
    client,
    commitSnapshot,
    formatErr,
    nextSnapshotSeq,
    notify,
    onClearFailedFilterEvaluations,
    setScanning,
    tRef,
  ]);

  const sync = useCallback(async () => {
    setSyncing(true);
    try {
      const report = await client.syncWorkshop();
      setSyncReport(report);
      await refresh();
      return report;
    } catch (err) {
      await refresh();
      notify(formatErr(err), { tone: 'error' });
      return null;
    } finally {
      setSyncing(false);
    }
  }, [client, formatErr, notify, refresh, setSyncReport, setSyncing]);

  const saveConfig = useCallback(
    async (config: AppConfig, forceRescan = false, silent = false): Promise<AppConfig | null> => {
      setBusy(true);
      const prevConfig = snapshotRef.current?.config;
      const dirsChanged =
        forceRescan ||
        !prevConfig ||
        prevConfig.loadingDir !== config.loadingDir ||
        prevConfig.workshopDir !== config.workshopDir;
      const sdkFlagChanged =
        !prevConfig || prevConfig.disableSteamworksSdk !== config.disableSteamworksSdk;

      try {
        const saved = await client.saveConfig(config);
        commitSavedConfig(saved);
        onAfterSaveConfig?.();
        if (sdkFlagChanged) {
          setSteamCaps(null);
        }

        if (dirsChanged) {
          setScanning(true);
          const scanSeq = nextSnapshotSeq();
          try {
            const next = await client.scanWorkspace();
            commitSnapshot(scanSeq, next);
            notify(tRef.current('toast.scanDone', { count: next.addons.length }));
          } catch (scanErr) {
            notify(`${tRef.current('settings.savedScanFailed')}: ${formatErr(scanErr)}`, {
              tone: 'error',
              actionLabel: tRef.current('common.retry'),
              onAction: () => void scan(),
            });
          } finally {
            setScanning(false);
          }
        } else if (!silent) {
          notify(tRef.current('settings.saved'));
        }
        return saved;
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
        return null;
      } finally {
        setBusy(false);
      }
    },
    [
      client,
      commitSavedConfig,
      commitSnapshot,
      formatErr,
      nextSnapshotSeq,
      notify,
      onAfterSaveConfig,
      scan,
      setBusy,
      setScanning,
      setSteamCaps,
      snapshotRef,
      tRef,
    ],
  );

  const detectGamePath = useCallback(async () => {
    try {
      return await client.detectGameAddonsPath();
    } catch (err) {
      notify(formatErr(err), { tone: 'error' });
      return null;
    }
  }, [client, formatErr, notify]);

  const toggleAddons = useCallback(
    async (addonIds: string[], enabled: boolean, allowWorkshopDir = false) => {
      setBusy(true);
      const seqBefore = getHotplugNotifySeq();
      try {
        const report = await client.toggleAddons(addonIds, enabled, allowWorkshopDir);
        const refreshed = await refresh();
        handleBatchReport(report, refreshed, {
          skipSuccessToast: getHotplugNotifySeq() !== seqBefore,
          enabledAction: enabled,
        });
        return report;
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
        return null;
      } finally {
        setBusy(false);
      }
    },
    [client, formatErr, getHotplugNotifySeq, handleBatchReport, notify, refresh, setBusy],
  );

  const moveAddons = useCallback(
    async (addonIds: string[], targetDirType: AddonDirType) => {
      setBusy(true);
      const seqBefore = getHotplugNotifySeq();
      try {
        const report = await client.moveAddons(addonIds, targetDirType);
        const refreshed = await refresh();
        handleBatchReport(report, refreshed, {
          skipSuccessToast: getHotplugNotifySeq() !== seqBefore,
        });
        return report;
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
        return null;
      } finally {
        setBusy(false);
      }
    },
    [client, formatErr, getHotplugNotifySeq, handleBatchReport, notify, refresh, setBusy],
  );

  const previewRename = useCallback(
    async (rules: RenameRuleConfig, addonIds: string[] = []) => {
      return client.previewRename(rules, addonIds);
    },
    [client],
  );

  const applyRenames = useCallback(
    async (renames: [string, string][]) => {
      setBusy(true);
      const seqBefore = getHotplugNotifySeq();
      try {
        const report = await client.applyRenames(renames);
        const refreshed = await refresh();
        handleBatchReport(report, refreshed, {
          skipSuccessToast: getHotplugNotifySeq() !== seqBefore,
        });
        return report;
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
        return null;
      } finally {
        setBusy(false);
      }
    },
    [client, formatErr, getHotplugNotifySeq, handleBatchReport, notify, refresh, setBusy],
  );

  const deleteAddons = useCallback(
    async (addonIds: string[], deleteDiskFile: boolean, purgeKnownRecord: boolean) => {
      setBusy(true);
      const seqBefore = getHotplugNotifySeq();
      try {
        const report = await client.deleteAddons(addonIds, deleteDiskFile, purgeKnownRecord);
        const refreshed = await refresh();
        handleBatchReport(report, refreshed, {
          skipSuccessToast: getHotplugNotifySeq() !== seqBefore,
        });
        return report;
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
        return null;
      } finally {
        setBusy(false);
      }
    },
    [client, formatErr, getHotplugNotifySeq, handleBatchReport, notify, refresh, setBusy],
  );

  const safeDeleteObsoleteDependency = useCallback(
    async (workshopId: string, deleteDiskFile: boolean, purgeKnownRecord: boolean) => {
      setBusy(true);
      const seqBefore = getHotplugNotifySeq();
      try {
        const report = await client.safeDeleteObsoleteDependency(
          workshopId,
          deleteDiskFile,
          purgeKnownRecord,
        );
        const refreshed = await refresh();
        handleBatchReport(report, refreshed, {
          skipSuccessToast: getHotplugNotifySeq() !== seqBefore,
        });
        return report;
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
        return null;
      } finally {
        setBusy(false);
      }
    },
    [client, formatErr, getHotplugNotifySeq, handleBatchReport, notify, refresh, setBusy],
  );

  const resolveIssue = useCallback(
    async (issueId: string, action: ReconcileAction) => {
      setBusy(true);
      const seq = nextSnapshotSeq();
      const seqBefore = getHotplugNotifySeq();
      try {
        const next = await client.resolveReconcileIssue(issueId, action);
        commitSnapshot(seq, next);
        await new Promise<void>((resolve) => {
          window.setTimeout(resolve, 0);
        });
        if (getHotplugNotifySeq() === seqBefore) {
          notify(tRef.current('common.done'));
        }
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
      } finally {
        setBusy(false);
      }
    },
    [client, commitSnapshot, formatErr, getHotplugNotifySeq, nextSnapshotSeq, notify, setBusy, tRef],
  );

  const resolveIssuesBatch = useCallback(
    async (items: ReconcileBatchItem[]) => {
      if (items.length === 0) return null;
      setBusy(true);
      const seq = nextSnapshotSeq();
      const seqBefore = getHotplugNotifySeq();
      try {
        const report = await client.resolveReconcileIssuesBatch(items);
        commitSnapshot(seq, report.snapshot);
        await new Promise<void>((resolve) => {
          window.setTimeout(resolve, 0);
        });
        const okCount = report.items.filter((item) => item.ok).length;
        const failedCount = report.items.length - okCount;
        if (failedCount > 0) {
          const firstErr = report.items.find((item) => !item.ok)?.error?.message;
          const summary = tRef.current('reconcile.batchPartial', {
            ok: okCount,
            failed: failedCount,
          });
          const translatedFirstErr = firstErr
            ? translateBackendMessage(firstErr, tRef.current)
            : null;
          notify(translatedFirstErr ? `${summary} · ${translatedFirstErr}` : summary, {
            tone: 'error',
          });
        } else if (getHotplugNotifySeq() === seqBefore) {
          notify(tRef.current('reconcile.batchDone', { ok: okCount }));
        }
        return report;
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
        return null;
      } finally {
        setBusy(false);
      }
    },
    [client, commitSnapshot, formatErr, getHotplugNotifySeq, nextSnapshotSeq, notify, setBusy, tRef],
  );

  const searchWorkshop = useCallback(
    async (query: SearchQuery) => {
      onClearFailedFilterEvaluations?.();
      return client.searchWorkshop(query);
    },
    [client, onClearFailedFilterEvaluations],
  );

  const checkWorkshopDependencies = useCallback(
    async (
      workshopId: string,
      options?: { silent?: boolean },
    ): Promise<DependencyCheckResult | null> => {
      try {
        const res = await client.checkWorkshopDependencies(workshopId);
        if (
          !res ||
          typeof res !== 'object' ||
          typeof res.workshopId !== 'string' ||
          !Array.isArray(res.dependencies)
        ) {
          return null;
        }
        return {
          workshopId: res.workshopId,
          dependencies: res.dependencies.map((dep) => ({
            workshopId: dep.workshopId,
            title: dep.title?.trim() || undefined,
            required: dep.required ?? true,
          })),
          authoritative: Boolean(res.authoritative),
        };
      } catch (err) {
        if (!options?.silent) {
          notify(formatErr(err), { tone: 'error' });
        }
        return null;
      }
    },
    [client, formatErr, notify],
  );

  const getSubscribedWorkshopIds = useCallback(async () => {
    try {
      return await client.getSubscribedWorkshopIds();
    } catch (err) {
      notify(formatErr(err), { tone: 'error' });
      return null;
    }
  }, [client, formatErr, notify]);

  const openExternalUrl = useCallback(
    async (url: string): Promise<boolean> => {
      try {
        await client.openExternalUrl(url);
        return true;
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
        return false;
      }
    },
    [client, formatErr, notify],
  );

  const openInFileManager = useCallback(
    async (path: string): Promise<boolean> => {
      try {
        await client.openInFileManager(path);
        if (!isTauri) {
          notify(tRef.current('toast.previewFileManager'));
        }
        return true;
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
        return false;
      }
    },
    [client, formatErr, isTauri, notify, tRef],
  );

  return {
    scan,
    sync,
    saveConfig,
    detectGamePath,
    toggleAddons,
    moveAddons,
    previewRename,
    applyRenames,
    deleteAddons,
    safeDeleteObsoleteDependency,
    resolveIssue,
    resolveIssuesBatch,
    searchWorkshop,
    checkWorkshopDependencies,
    getSubscribedWorkshopIds,
    openExternalUrl,
    openInFileManager,
  };
}
