import type { Dispatch, RefObject, SetStateAction } from 'react';
import { useCallback, useMemo } from 'react';
import type { GameInstanceStatus, LoadoutProfile } from '../../api/ipc';
import { translateBackendMessage } from '../../utils/format';
import { formatErr, runBusyAction, runToggleAction, type ToggleSummaryContext } from './actionHelpers';
import type { BatchDialogPayload, DesktopClient, NotifyFn, TranslateFn } from './types';
import { useFolderActions } from './useFolderActions';

interface UseOrganizeActionsParams {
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
  client, gameStatusRef, getHotplugNotifySeq, getLastHotplugSnackId, getLatestSnack,
  tRef, notify, refresh, setBusy, setBatchReport, onLoadOrderSavedWhileUnhooked, onLoadOrderAppliedLive,
}: UseOrganizeActionsParams) {
  const ctx = useMemo<ToggleSummaryContext>(
    () => ({ gameStatusRef, getHotplugNotifySeq, getLastHotplugSnackId, getLatestSnack, tRef, notify, refresh, setBusy, setBatchReport }),
    [gameStatusRef, getHotplugNotifySeq, getLastHotplugSnackId, getLatestSnack, notify, refresh, setBatchReport, setBusy, tRef],
  );

  const folderActions = useFolderActions({ client, ctx });
  const doneMsg = useCallback(() => tRef.current('common.done'), [tRef]);

  const rebuildBundles = useCallback(
    () => runBusyAction(ctx, () => client.rebuildBundles(), undefined, (b) => tRef.current('toast.bundleRebuilt', { count: b.length })),
    [client, ctx, tRef],
  );
  const createManualBundle = useCallback(
    (name: string, memberAddonIds: string[]) => runBusyAction(ctx, async () => { await client.createManualBundle(name, memberAddonIds); return true; }, false, doneMsg),
    [client, ctx, doneMsg],
  );
  const deleteBundle = useCallback((bundleId: string) => runBusyAction(ctx, () => client.deleteBundle(bundleId), undefined, doneMsg), [client, ctx, doneMsg]);
  const setBundleLocked = useCallback((bundleId: string, locked: boolean) => runBusyAction(ctx, () => client.setBundleLocked(bundleId, locked), undefined), [client, ctx]);
  const trackCollection = useCallback(
    (collectionId: string, autoSync: boolean) =>
      runBusyAction(ctx, () => client.trackCollection(collectionId, autoSync), null, (r) => tRef.current('toast.collectionTracked', { title: r.title })),
    [client, ctx, tRef],
  );
  const untrackCollection = useCallback((collectionId: string) => runBusyAction(ctx, () => client.untrackCollection(collectionId), undefined, doneMsg), [client, ctx, doneMsg]);
  const saveProfile = useCallback(
    (profile: LoadoutProfile) => runBusyAction(ctx, async () => { await client.saveProfile(profile); return true; }, false, doneMsg),
    [client, ctx, doneMsg],
  );
  const deleteProfile = useCallback((profileId: string) => runBusyAction(ctx, () => client.deleteProfile(profileId), undefined, doneMsg), [client, ctx, doneMsg]);
  const applyProfile = useCallback((profileId: string) => runToggleAction(ctx, () => client.applyProfile(profileId)), [client, ctx]);

  const setAddonLoadOrder = useCallback(
    async (addonIds: string[]) => {
      setBusy(true);
      const seqBefore = getHotplugNotifySeq();
      try {
        const report = await client.setAddonLoadOrder(addonIds);
        if (!(await refresh())) return report;

        const hotplugNotified = getHotplugNotifySeq() !== seqBefore;
        const translatedWarnings = report.warnings.map((w) => translateBackendMessage(w, tRef.current)).filter(Boolean);
        const hasErrorWarning = report.warnings.some((w) => w.includes('errors.'));

        if (translatedWarnings.length > 0) {
          if (hasErrorWarning || !hotplugNotified) {
            const base = report.addonlistSynced ? tRef.current('priority.toastSavedSynced') : tRef.current('priority.toastSavedOnly');
            notify([base, ...translatedWarnings].join(' · '), { tone: hasErrorWarning ? 'error' : 'default' });
          }
          return report;
        }

        if (report.appliedLive) {
          onLoadOrderAppliedLive?.();
          if (!hotplugNotified) notify(tRef.current('priority.toastAppliedLive'));
        } else if (report.requiresRestart) {
          onLoadOrderSavedWhileUnhooked?.(gameStatusRef.current.pid ?? null);
          notify(tRef.current('priority.toastSavedRestartOrHook'));
        } else {
          notify(tRef.current(report.addonlistSynced ? 'priority.toastSavedSynced' : 'priority.toastSavedOnly'));
        }
        return report;
      } catch (err) {
        notify(formatErr(err, tRef.current), { tone: 'error' });
        return null;
      } finally {
        setBusy(false);
      }
    },
    [client, gameStatusRef, getHotplugNotifySeq, notify, onLoadOrderAppliedLive, onLoadOrderSavedWhileUnhooked, refresh, setBusy, tRef],
  );

  const resetAddonLoadOrder = useCallback(
    () => runBusyAction(ctx, () => client.resetAddonLoadOrder(), null, () => tRef.current('priority.toastReset')),
    [client, ctx, tRef],
  );

  return {
    rebuildBundles, createManualBundle, deleteBundle, setBundleLocked, trackCollection, untrackCollection,
    ...folderActions, saveProfile, deleteProfile, applyProfile, setAddonLoadOrder, resetAddonLoadOrder,
  };
}
