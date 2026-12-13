import type { Dispatch, RefObject, SetStateAction } from 'react';
import { useCallback } from 'react';
import type {
  FolderDeletePolicy,
  FolderToggleReport,
  GameInstanceStatus,
  LoadoutProfile,
  SaveFolderRequest,
} from '../../api/ipc';
import { summarizeBatchReport, translateBackendMessage } from '../../utils/format';
import type { BatchDialogPayload, DesktopClient, NotifyFn, TranslateFn } from './types';

export interface UseOrganizeActionsParams {
  client: DesktopClient;
  gameStatusRef: RefObject<GameInstanceStatus>;
  getHotplugNotifySeq: () => number;
  getLastHotplugSnackId?: () => number | null;
  getLatestSnack?: () => { id: number; message: string } | null;
  tRef: RefObject<TranslateFn>;
  notify: NotifyFn;
  refresh: () => Promise<boolean>;
  setBusy: Dispatch<SetStateAction<boolean>>;
  setBatchReport: Dispatch<SetStateAction<BatchDialogPayload | null>>;
  onLoadOrderSavedWhileUnhooked?: (pid: number | null) => void;
  onLoadOrderAppliedLive?: () => void;
}

export function useOrganizeActions({
  client,
  gameStatusRef,
  getHotplugNotifySeq,
  getLastHotplugSnackId,
  getLatestSnack,
  tRef,
  notify,
  refresh,
  setBusy,
  setBatchReport,
  onLoadOrderSavedWhileUnhooked,
  onLoadOrderAppliedLive,
}: UseOrganizeActionsParams) {
  const formatErr = useCallback(
    (err: unknown): string =>
      translateBackendMessage(err instanceof Error ? err.message : String(err), tRef.current),
    [tRef],
  );

  const notifyToggleSummary = useCallback(
    (
      report: {
        enabledCount: number;
        disabledCount: number;
        skippedWorkshopOnly: string[];
        missingAddons?: string[];
        batch: FolderToggleReport['batch'];
      },
      seqBefore: number,
      refreshed: boolean,
    ) => {
      const counts = summarizeBatchReport(report.batch);
      if (counts.hasIssue) {
        setBatchReport({
          batch: report.batch,
          profileSummary: {
            enabledCount: report.enabledCount,
            disabledCount: report.disabledCount,
            skippedWorkshopOnly: report.skippedWorkshopOnly,
            missingAddons: report.missingAddons ?? [],
          },
        });
        return;
      }
      if (!refreshed) return;

      const hotplugNotified = getHotplugNotifySeq() !== seqBefore;
      const extraNotes: string[] = [];
      if (report.skippedWorkshopOnly.length > 0) {
        extraNotes.push(
          tRef.current('organize.profileSkipped', {
            count: report.skippedWorkshopOnly.length,
          }),
        );
      }
      if ((report.missingAddons?.length ?? 0) > 0) {
        extraNotes.push(
          tRef.current('organize.profileMissing', { count: report.missingAddons!.length }),
        );
      }

      if (hotplugNotified) {
        if (extraNotes.length > 0) {
          const latestSnack = getLatestSnack?.();
          const hotplugSnackId = getLastHotplugSnackId?.();
          const hotplugMsg =
            latestSnack && hotplugSnackId != null && latestSnack.id === hotplugSnackId
              ? latestSnack.message
              : undefined;
          notify([hotplugMsg, ...extraNotes].filter(Boolean).join(' · '));
        }
        return;
      }

      const gs = gameStatusRef.current;
      if (gs.state !== 'stopped' && gs.state !== 'hook_ready' && report.enabledCount > 0) {
        const unhookedMsg = tRef.current(
          gs.canAttachHook
            ? 'game.toastEnabledWhileUnhookedCanHook'
            : 'game.toastEnabledWhileUnhooked',
          { count: report.enabledCount },
        );
        notify([unhookedMsg, ...extraNotes].join(' · '));
        return;
      }

      if (report.enabledCount === 0 && report.disabledCount === 0) {
        notify([tRef.current('toast.unchangedAll'), ...extraNotes].join(' · '));
        return;
      }

      const parts = [
        tRef.current('organize.profileApplied', {
          enabled: report.enabledCount,
          disabled: report.disabledCount,
        }),
        ...extraNotes,
      ];
      notify(parts.join(' · '));
    },
    [
      gameStatusRef,
      getHotplugNotifySeq,
      getLastHotplugSnackId,
      getLatestSnack,
      notify,
      setBatchReport,
      tRef,
    ],
  );

  const runBusyAction = useCallback(
    async <T, F>(
      fn: () => Promise<T>,
      fallback: F,
      toastMessage?: (result: T) => string | null,
    ): Promise<T | F> => {
      setBusy(true);
      try {
        const result = await fn();
        const refreshed = await refresh();
        if (refreshed && toastMessage) {
          const msg = toastMessage(result);
          if (msg) notify(msg);
        }
        return result;
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
        return fallback;
      } finally {
        setBusy(false);
      }
    },
    [formatErr, notify, refresh, setBusy],
  );

  const runToggleAction = useCallback(
    async <
      R extends {
        enabledCount: number;
        disabledCount: number;
        skippedWorkshopOnly: string[];
        missingAddons?: string[];
        batch: FolderToggleReport['batch'];
      },
    >(
      fn: () => Promise<R>,
    ): Promise<R | null> => {
      setBusy(true);
      const seqBefore = getHotplugNotifySeq();
      try {
        const report = await fn();
        const refreshed = await refresh();
        notifyToggleSummary(report, seqBefore, refreshed);
        return report;
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
        return null;
      } finally {
        setBusy(false);
      }
    },
    [formatErr, getHotplugNotifySeq, notify, notifyToggleSummary, refresh, setBusy],
  );

  const rebuildBundles = useCallback(
    async () => {
      await runBusyAction(
        () => client.rebuildBundles(),
        undefined,
        (bundles) => tRef.current('toast.bundleRebuilt', { count: bundles.length }),
      );
    },
    [client, runBusyAction, tRef],
  );

  const createManualBundle = useCallback(
    (name: string, memberAddonIds: string[]) =>
      runBusyAction(
        async () => {
          await client.createManualBundle(name, memberAddonIds);
          return true;
        },
        false,
        () => tRef.current('common.done'),
      ),
    [client, runBusyAction, tRef],
  );

  const deleteBundle = useCallback(
    async (bundleId: string) => {
      await runBusyAction(
        () => client.deleteBundle(bundleId),
        undefined,
        () => tRef.current('common.done'),
      );
    },
    [client, runBusyAction, tRef],
  );

  const setBundleLocked = useCallback(
    async (bundleId: string, locked: boolean) => {
      await runBusyAction(() => client.setBundleLocked(bundleId, locked), undefined);
    },
    [client, runBusyAction],
  );

  const trackCollection = useCallback(
    (collectionId: string, autoSync: boolean) =>
      runBusyAction(
        () => client.trackCollection(collectionId, autoSync),
        null,
        (record) => tRef.current('toast.collectionTracked', { title: record.title }),
      ),
    [client, runBusyAction, tRef],
  );

  const untrackCollection = useCallback(
    async (collectionId: string) => {
      await runBusyAction(
        () => client.untrackCollection(collectionId),
        undefined,
        () => tRef.current('common.done'),
      );
    },
    [client, runBusyAction, tRef],
  );

  const saveFolder = useCallback(
    (request: SaveFolderRequest, initialAddonIds?: string[]) =>
      runBusyAction(
        async () => {
          const folder = await client.saveFolder(request);
          if (initialAddonIds && initialAddonIds.length > 0) {
            try {
              await client.moveAddonsToFolder(initialAddonIds, folder.id);
            } catch (err) {
              await refresh();
              throw err;
            }
          }
          return folder;
        },
        null,
        () =>
          initialAddonIds && initialAddonIds.length > 0
            ? tRef.current('toast.movedToFolder', { count: initialAddonIds.length })
            : tRef.current('common.done'),
      ),
    [client, refresh, runBusyAction, tRef],
  );

  const moveFolder = useCallback(
    (folderId: string, parentId?: string | null, sortOrder?: number | null) =>
      runBusyAction(
        () => client.moveFolder(folderId, parentId ?? null, sortOrder ?? null),
        null,
        (folder) => tRef.current('toast.folderMoved', { name: folder.name }),
      ),
    [client, runBusyAction, tRef],
  );

  const deleteFolder = useCallback(
    (folderId: string, policy: FolderDeletePolicy = 'promote_children') =>
      runBusyAction(
        async () => {
          await client.deleteFolder(folderId, policy);
          return true;
        },
        false,
        () => tRef.current('common.done'),
      ),
    [client, runBusyAction, tRef],
  );

  const moveAddonsToFolder = useCallback(
    async (addonIds: string[], folderId?: string | null) => {
      if (addonIds.length === 0) return true;
      return runBusyAction(
        async () => {
          await client.moveAddonsToFolder(addonIds, folderId ?? null);
          return true;
        },
        false,
        () =>
          folderId
            ? tRef.current('toast.movedToFolder', { count: addonIds.length })
            : tRef.current('toast.movedToUnorganized', { count: addonIds.length }),
      );
    },
    [client, runBusyAction, tRef],
  );

  const setFolderAddons = useCallback(
    (folderId: string, addonIds: string[]) =>
      runBusyAction(
        () => client.setFolderAddons(folderId, addonIds),
        null,
        () => tRef.current('common.done'),
      ),
    [client, runBusyAction, tRef],
  );

  const toggleFolder = useCallback(
    (folderId: string, enabled: boolean) =>
      runToggleAction(() => client.toggleFolder(folderId, enabled)),
    [client, runToggleAction],
  );

  const toggleAddonsInFolder = useCallback(
    (folderId: string, addonIds: string[], enabled: boolean) =>
      runToggleAction(() => client.toggleAddonsInFolder(folderId, addonIds, enabled)),
    [client, runToggleAction],
  );

  const rollRandomFolder = useCallback(
    (folderId: string) => runToggleAction(() => client.rollRandomFolder(folderId)),
    [client, runToggleAction],
  );

  const rollAllRandomFolders = useCallback(
    async (folderIds: string[]) => {
      if (folderIds.length === 0) return null;
      return runToggleAction(async () => {
        let enabledCount = 0;
        let disabledCount = 0;
        let refreshError: FolderToggleReport['batch']['refreshError'];
        const skippedSet = new Set<string>();
        const selectedSet = new Set<string>();
        const items: FolderToggleReport['batch']['items'] = [];
        let mutated = false;
        try {
          for (const fid of folderIds) {
            const r = await client.rollRandomFolder(fid);
            mutated = true;
            enabledCount += r.enabledCount;
            disabledCount += r.disabledCount;
            if (!refreshError && r.batch.refreshError) refreshError = r.batch.refreshError;
            for (const s of r.skippedWorkshopOnly) skippedSet.add(s);
            for (const s of r.selectedAddonIds) selectedSet.add(s);
            items.push(...r.batch.items);
          }
        } catch (err) {
          if (mutated) await refresh();
          throw err;
        }
        return {
          folderId: folderIds[0],
          enabledCount,
          disabledCount,
          selectedAddonIds: Array.from(selectedSet),
          skippedWorkshopOnly: Array.from(skippedSet),
          batch: refreshError ? { items, refreshError } : { items },
        };
      });
    },
    [client, runToggleAction],
  );

  const batchToggleWithRules = useCallback(
    async (
      plan: { unruledIds: string[]; ruledByFolder: ReadonlyMap<string, string[]> },
      enabled: boolean,
    ) => {
      if (plan.unruledIds.length === 0 && plan.ruledByFolder.size === 0) return null;
      return runToggleAction(async () => {
        let enabledCount = 0;
        let disabledCount = 0;
        let refreshError: FolderToggleReport['batch']['refreshError'];
        const skippedSet = new Set<string>();
        const items: FolderToggleReport['batch']['items'] = [];

        if (plan.unruledIds.length > 0) {
          const batch = await client.toggleAddons(plan.unruledIds, enabled, false);
          if (!refreshError && batch.refreshError) refreshError = batch.refreshError;
          for (const item of batch.items) {
            items.push(item);
            if (item.status === 'applied') {
              if (enabled) enabledCount += 1;
              else disabledCount += 1;
            }
          }
        }
        for (const [fid, ids] of plan.ruledByFolder.entries()) {
          const r = await client.toggleAddonsInFolder(fid, ids, enabled);
          enabledCount += r.enabledCount;
          disabledCount += r.disabledCount;
          if (!refreshError && r.batch.refreshError) refreshError = r.batch.refreshError;
          for (const s of r.skippedWorkshopOnly) skippedSet.add(s);
          items.push(...r.batch.items);
        }

        return {
          enabledCount,
          disabledCount,
          skippedWorkshopOnly: Array.from(skippedSet),
          batch: refreshError ? { items, refreshError } : { items },
        };
      });
    },
    [client, refresh, runToggleAction],
  );

  const importCollectionToFolder = useCallback(
    (collectionId: string, parentId?: string | null) =>
      runBusyAction(
        () => client.importCollectionToFolder(collectionId, parentId ?? null),
        null,
        (folder) => tRef.current('toast.collectionImportedToFolder', { name: folder.name }),
      ),
    [client, runBusyAction, tRef],
  );

  const saveProfile = useCallback(
    (profile: LoadoutProfile) =>
      runBusyAction(
        async () => {
          await client.saveProfile(profile);
          return true;
        },
        false,
        () => tRef.current('common.done'),
      ),
    [client, runBusyAction, tRef],
  );

  const deleteProfile = useCallback(
    async (profileId: string) => {
      await runBusyAction(
        () => client.deleteProfile(profileId),
        undefined,
        () => tRef.current('common.done'),
      );
    },
    [client, runBusyAction, tRef],
  );

  const applyProfile = useCallback(
    (profileId: string) => runToggleAction(() => client.applyProfile(profileId)),
    [client, runToggleAction],
  );

  const setAddonLoadOrder = useCallback(
    async (addonIds: string[]) => {
      setBusy(true);
      const seqBefore = getHotplugNotifySeq();
      try {
        const report = await client.setAddonLoadOrder(addonIds);
        const refreshed = await refresh();
        if (!refreshed) return report;

        const hotplugNotified = getHotplugNotifySeq() !== seqBefore;
        const translatedWarnings = report.warnings
          .map((w) => translateBackendMessage(w, tRef.current))
          .filter(Boolean);
        const hasErrorWarning = report.warnings.some((w) => w.includes('errors.'));

        if (translatedWarnings.length > 0) {
          if (hasErrorWarning || !hotplugNotified) {
            const base = report.addonlistSynced
              ? tRef.current('priority.toastSavedSynced')
              : tRef.current('priority.toastSavedOnly');
            notify([base, ...translatedWarnings].join(' · '), {
              tone: hasErrorWarning ? 'error' : 'default',
            });
          }
          return report;
        }

        const gameStatus = gameStatusRef.current;
        const gameRunningUnhooked =
          gameStatus.state !== 'stopped' && gameStatus.state !== 'hook_ready';

        if (report.appliedLive) {
          onLoadOrderAppliedLive?.();
          if (!hotplugNotified) {
            notify(tRef.current('priority.toastAppliedLive'));
          }
        } else if (report.requiresRestart || gameRunningUnhooked) {
          onLoadOrderSavedWhileUnhooked?.(gameStatus.pid ?? null);
          notify(tRef.current('priority.toastSavedRestartOrHook'));
        } else if (report.addonlistSynced) {
          notify(tRef.current('priority.toastSavedSynced'));
        } else {
          notify(tRef.current('priority.toastSavedOnly'));
        }
        return report;
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
        return null;
      } finally {
        setBusy(false);
      }
    },
    [
      client,
      formatErr,
      gameStatusRef,
      getHotplugNotifySeq,
      notify,
      onLoadOrderAppliedLive,
      onLoadOrderSavedWhileUnhooked,
      refresh,
      setBusy,
      tRef,
    ],
  );

  const resetAddonLoadOrder = useCallback(
    () =>
      runBusyAction(
        () => client.resetAddonLoadOrder(),
        null,
        () => tRef.current('priority.toastReset'),
      ),
    [client, runBusyAction, tRef],
  );

  return {
    rebuildBundles,
    createManualBundle,
    deleteBundle,
    setBundleLocked,
    trackCollection,
    untrackCollection,
    saveFolder,
    moveFolder,
    deleteFolder,
    moveAddonsToFolder,
    setFolderAddons,
    toggleFolder,
    toggleAddonsInFolder,
    rollRandomFolder,
    rollAllRandomFolders,
    batchToggleWithRules,
    importCollectionToFolder,
    saveProfile,
    deleteProfile,
    applyProfile,
    setAddonLoadOrder,
    resetAddonLoadOrder,
  };
}
