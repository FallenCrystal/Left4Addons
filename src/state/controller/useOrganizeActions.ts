import type { Dispatch, RefObject, SetStateAction } from 'react';
import { useCallback } from 'react';
import type { GameInstanceStatus, LoadoutProfile, UserGroup } from '../../api/ipc';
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
}: UseOrganizeActionsParams) {
  const formatErr = useCallback(
    (err: unknown): string =>
      translateBackendMessage(err instanceof Error ? err.message : String(err), tRef.current),
    [tRef],
  );

  const rebuildBundles = useCallback(async () => {
    setBusy(true);
    try {
      const bundles = await client.rebuildBundles();
      const refreshed = await refresh();
      if (refreshed) {
        notify(tRef.current('toast.bundleRebuilt', { count: bundles.length }));
      }
    } catch (err) {
      notify(formatErr(err), { tone: 'error' });
    } finally {
      setBusy(false);
    }
  }, [client, formatErr, notify, refresh, setBusy, tRef]);

  const createManualBundle = useCallback(
    async (name: string, memberAddonIds: string[]) => {
      setBusy(true);
      try {
        await client.createManualBundle(name, memberAddonIds);
        const refreshed = await refresh();
        if (refreshed) notify(tRef.current('common.done'));
        return true;
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
        return false;
      } finally {
        setBusy(false);
      }
    },
    [client, formatErr, notify, refresh, setBusy, tRef],
  );

  const deleteBundle = useCallback(
    async (bundleId: string) => {
      setBusy(true);
      try {
        await client.deleteBundle(bundleId);
        const refreshed = await refresh();
        if (refreshed) notify(tRef.current('common.done'));
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
      } finally {
        setBusy(false);
      }
    },
    [client, formatErr, notify, refresh, setBusy, tRef],
  );

  const setBundleLocked = useCallback(
    async (bundleId: string, locked: boolean) => {
      setBusy(true);
      try {
        await client.setBundleLocked(bundleId, locked);
        await refresh();
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
      } finally {
        setBusy(false);
      }
    },
    [client, formatErr, notify, refresh, setBusy],
  );

  const trackCollection = useCallback(
    async (collectionId: string, autoSync: boolean) => {
      setBusy(true);
      try {
        const record = await client.trackCollection(collectionId, autoSync);
        const refreshed = await refresh();
        if (refreshed) {
          notify(tRef.current('toast.collectionTracked', { title: record.title }));
        }
        return record;
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
        return null;
      } finally {
        setBusy(false);
      }
    },
    [client, formatErr, notify, refresh, setBusy, tRef],
  );

  const untrackCollection = useCallback(
    async (collectionId: string) => {
      setBusy(true);
      try {
        await client.untrackCollection(collectionId);
        const refreshed = await refresh();
        if (refreshed) notify(tRef.current('common.done'));
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
      } finally {
        setBusy(false);
      }
    },
    [client, formatErr, notify, refresh, setBusy, tRef],
  );

  const saveUserGroup = useCallback(
    async (group: UserGroup) => {
      setBusy(true);
      try {
        await client.saveUserGroup(group);
        const refreshed = await refresh();
        if (refreshed) notify(tRef.current('common.done'));
        return true;
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
        return false;
      } finally {
        setBusy(false);
      }
    },
    [client, formatErr, notify, refresh, setBusy, tRef],
  );

  const deleteUserGroup = useCallback(
    async (groupId: string) => {
      setBusy(true);
      try {
        await client.deleteUserGroup(groupId);
        const refreshed = await refresh();
        if (refreshed) notify(tRef.current('common.done'));
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
      } finally {
        setBusy(false);
      }
    },
    [client, formatErr, notify, refresh, setBusy, tRef],
  );

  const saveProfile = useCallback(
    async (profile: LoadoutProfile) => {
      setBusy(true);
      try {
        await client.saveProfile(profile);
        const refreshed = await refresh();
        if (refreshed) notify(tRef.current('common.done'));
        return true;
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
        return false;
      } finally {
        setBusy(false);
      }
    },
    [client, formatErr, notify, refresh, setBusy, tRef],
  );

  const deleteProfile = useCallback(
    async (profileId: string) => {
      setBusy(true);
      try {
        await client.deleteProfile(profileId);
        const refreshed = await refresh();
        if (refreshed) notify(tRef.current('common.done'));
      } catch (err) {
        notify(formatErr(err), { tone: 'error' });
      } finally {
        setBusy(false);
      }
    },
    [client, formatErr, notify, refresh, setBusy, tRef],
  );

  const applyProfile = useCallback(
    async (profileId: string) => {
      setBusy(true);
      const seqBefore = getHotplugNotifySeq();
      try {
        const report = await client.applyProfile(profileId);
        const refreshed = await refresh();
        const counts = summarizeBatchReport(report.batch);
        if (counts.hasIssue) {
          setBatchReport({
            batch: report.batch,
            profileSummary: {
              enabledCount: report.enabledCount,
              disabledCount: report.disabledCount,
              skippedWorkshopOnly: report.skippedWorkshopOnly,
              missingAddons: report.missingAddons,
            },
          });
        } else if (refreshed) {
          const hotplugNotified = getHotplugNotifySeq() !== seqBefore;
          const extraNotes: string[] = [];
          if (report.skippedWorkshopOnly.length > 0) {
            extraNotes.push(
              tRef.current('organize.profileSkipped', {
                count: report.skippedWorkshopOnly.length,
              }),
            );
          }
          if (report.missingAddons.length > 0) {
            extraNotes.push(
              tRef.current('organize.profileMissing', { count: report.missingAddons.length }),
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
            return report;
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
            return report;
          }

          const parts = [
            tRef.current('organize.profileApplied', {
              enabled: report.enabledCount,
              disabled: report.disabledCount,
            }),
            ...extraNotes,
          ];
          notify(parts.join(' · '));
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
      getLastHotplugSnackId,
      getLatestSnack,
      notify,
      refresh,
      setBatchReport,
      setBusy,
      tRef,
    ],
  );

  return {
    rebuildBundles,
    createManualBundle,
    deleteBundle,
    setBundleLocked,
    trackCollection,
    untrackCollection,
    saveUserGroup,
    deleteUserGroup,
    saveProfile,
    deleteProfile,
    applyProfile,
  };
}
