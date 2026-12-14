import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import * as ipc from '../api/ipc';
import type { SteamCapabilities, SyncReport } from '../api/ipc';
import { formatErrorMessage } from '../shared/format';
import { isLinkedWorkshopTitleRedacted, type FilterLookupSource } from '../utils/contentFilter';
import type { BatchDialogPayload } from './controller/types';
import { getClient } from './controller/types';
import { useAddonActions } from './controller/useAddonActions';
import { useContentFilter } from './controller/useContentFilter';
import { useGameInstance } from './controller/useGameInstance';
import { useLiveDownloads } from './controller/useLiveDownloads';
import { useOrganizeActions } from './controller/useOrganizeActions';
import { useSnackbar } from './controller/useSnackbar';
import { useSnapshotStore } from './controller/useSnapshotStore';

export type {
  BatchDialogPayload,
  DesktopClient,
  LiveDownloadState,
  MissingDependencyPrompt,
  SnackbarItem,
} from './controller/types';

export function useAppController(onOpenReconcile?: () => void) {
  const { t } = useTranslation();
  const isTauri = ipc.isTauriRuntime();
  const client = useMemo(() => getClient(isTauri), [isTauri]);

  const [syncing, setSyncing] = useState(false);
  const [syncReport, setSyncReport] = useState<SyncReport | null>(null);
  const [steamCaps, setSteamCaps] = useState<SteamCapabilities | null>(null);
  const [checkingSteamCaps, setCheckingSteamCaps] = useState(false);
  const [batchReport, setBatchReport] = useState<BatchDialogPayload | null>(null);

  const tRef = useRef(t);
  const onOpenReconcileRef = useRef(onOpenReconcile);

  useEffect(() => {
    tRef.current = t;
  }, [t]);

  useEffect(() => {
    onOpenReconcileRef.current = onOpenReconcile;
  }, [onOpenReconcile]);

  const { snackbar, notify, dismissSnackbar, getLatestSnack } = useSnackbar();

  const {
    snapshot,
    snapshotRef,
    initError,
    loading,
    scanning,
    setScanning,
    busy,
    setBusy,
    bootstrap,
    refresh,
    commitSnapshot,
    commitSavedConfig,
    nextSnapshotSeq,
  } = useSnapshotStore({ client, isTauri, tRef, notify });

  const refreshSteamCapabilities = useCallback(async () => {
    setCheckingSteamCaps(true);
    try {
      const caps = await client.getSteamCapabilities();
      setSteamCaps(caps);
    } catch (err) {
      setSteamCaps({
        bridgeAvailable: false,
        bridgeInitialized: false,
        lastError: formatErrorMessage(err),
      });
    } finally {
      setCheckingSteamCaps(false);
    }
  }, [client]);

  const {
    handleFilterVerdictsUpdated,
    handleLocalFilterStatusChanged,
    ...publicContentFilter
  } = useContentFilter({
    client,
    snapshot,
    snapshotRef,
    tRef,
    commitSnapshot,
    nextSnapshotSeq,
    notify,
    setBusy,
  });

  const isWorkshopTitleRedacted = useCallback(
    (
      workshopId: string,
      rawTitle?: string,
      addonId?: string,
      options?: { transferKind?: 'download' | 'update' },
    ): boolean => {
      const liveSnapshot = snapshotRef.current;
      const freshExclusions = liveSnapshot
        ? new Map(liveSnapshot.filterExclusions.map((e) => [e.addonId, e]))
        : publicContentFilter.exclusionsByAddonId;
      const lookup: FilterLookupSource = {
        filterConfig: liveSnapshot?.config.filter ?? publicContentFilter.filterConfig,
        verdicts: publicContentFilter.filterVerdicts,
        evaluatedRevisions: publicContentFilter.evaluatedRevisions,
        exclusionsByAddonId: freshExclusions,
        revealedCardIds: publicContentFilter.revealedCardIds,
        failedTargetKeys: publicContentFilter.failedTargetKeys,
      };
      const addons = liveSnapshot?.addons ?? [];
      const found =
        (addonId ? addons.find((a) => a.id === addonId) : undefined) ??
        addons.find((a) => a.workshopId === workshopId);
      return isLinkedWorkshopTitleRedacted(workshopId, found, rawTitle, lookup, options);
    },
    [
      publicContentFilter.evaluatedRevisions,
      publicContentFilter.exclusionsByAddonId,
      publicContentFilter.failedTargetKeys,
      publicContentFilter.filterConfig,
      publicContentFilter.filterVerdicts,
      publicContentFilter.revealedCardIds,
      snapshotRef,
    ],
  );

  const {
    gameStatusRef,
    markPendingHotplugOrderReload,
    clearPendingHotplugOrderReload,
    getHotplugNotifySeq,
    getLastHotplugSnackId,
    hasHotplugNotifiedForAddon,
    handleGameInstanceStatusChanged,
    handleAddonHotplugApplied,
    ...publicGameInstance
  } = useGameInstance({ client, tRef, notify });

  const { refreshGameStatus } = publicGameInstance;
  const refreshGameStatusSilent = useCallback(() => {
    void refreshGameStatus({ silent: true });
  }, [refreshGameStatus]);

  const liveDownloadController = useLiveDownloads({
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
    registerWorkshopItems: publicContentFilter.registerWorkshopItems,
    onFilterVerdictsUpdated: handleFilterVerdictsUpdated,
    onLocalFilterStatusChanged: handleLocalFilterStatusChanged,
    onGameInstanceStatusChanged: handleGameInstanceStatusChanged,
    onAddonHotplugApplied: handleAddonHotplugApplied,
    onCoreEventsSubscribed: refreshGameStatusSilent,
  });

  const addonActions = useAddonActions({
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
    onClearFailedFilterEvaluations: publicContentFilter.retryFailedEvaluations,
    onAfterSaveConfig: refreshGameStatusSilent,
  });

  const organizeActions = useOrganizeActions({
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
    onLoadOrderSavedWhileUnhooked: markPendingHotplugOrderReload,
    onLoadOrderAppliedLive: clearPendingHotplugOrderReload,
  });

  return {
    isTauri,
    snapshot,
    initError,
    loading,
    scanning,
    syncing,
    busy,
    syncReport,
    steamCaps,
    checkingSteamCaps,
    ...liveDownloadController,
    batchReport,
    setBatchReport,
    snackbar,
    notify,
    dismissSnackbar,
    bootstrap,
    refresh,
    refreshSteamCapabilities,
    ...addonActions,
    ...organizeActions,
    ...publicContentFilter,
    ...publicGameInstance,
  };
}

export type AppController = ReturnType<typeof useAppController>;
