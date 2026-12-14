import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import * as ipc from '../api/ipc';
import type { SteamCapabilities, SyncReport } from '../api/ipc';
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
        lastError: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setCheckingSteamCaps(false);
    }
  }, [client]);

  const contentFilter = useContentFilter({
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
        : contentFilter.exclusionsByAddonId;
      const lookup: FilterLookupSource = {
        filterConfig: liveSnapshot?.config.filter ?? contentFilter.filterConfig,
        verdicts: contentFilter.filterVerdicts,
        evaluatedRevisions: contentFilter.evaluatedRevisions,
        exclusionsByAddonId: freshExclusions,
        revealedCardIds: contentFilter.revealedCardIds,
        failedTargetKeys: contentFilter.failedTargetKeys,
      };
      const addons = liveSnapshot?.addons ?? [];
      const found =
        (addonId ? addons.find((a) => a.id === addonId) : undefined) ??
        addons.find((a) => a.workshopId === workshopId);
      return isLinkedWorkshopTitleRedacted(workshopId, found, rawTitle, lookup, options);
    },
    [
      contentFilter.evaluatedRevisions,
      contentFilter.exclusionsByAddonId,
      contentFilter.failedTargetKeys,
      contentFilter.filterConfig,
      contentFilter.filterVerdicts,
      contentFilter.revealedCardIds,
      snapshotRef,
    ],
  );

  const gameInstance = useGameInstance({ client, tRef, notify });

  const refreshGameStatusOnSubscribe = gameInstance.refreshGameStatus;
  const handleCoreEventsSubscribed = useCallback(() => {
    void refreshGameStatusOnSubscribe({ silent: true });
  }, [refreshGameStatusOnSubscribe]);

  const liveDownloadController = useLiveDownloads({
    client,
    snapshot,
    snapshotRef,
    gameStatusRef: gameInstance.gameStatusRef,
    getHotplugNotifySeq: gameInstance.getHotplugNotifySeq,
    hasHotplugNotifiedForAddon: gameInstance.hasHotplugNotifiedForAddon,
    tRef,
    onOpenReconcileRef,
    notify,
    refresh,
    isWorkshopTitleRedacted,
    registerWorkshopItems: contentFilter.registerWorkshopItems,
    onFilterVerdictsUpdated: contentFilter.handleFilterVerdictsUpdated,
    onLocalFilterStatusChanged: contentFilter.handleLocalFilterStatusChanged,
    onGameInstanceStatusChanged: gameInstance.handleGameInstanceStatusChanged,
    onAddonHotplugApplied: gameInstance.handleAddonHotplugApplied,
    onCoreEventsSubscribed: handleCoreEventsSubscribed,
  });

  const handleAfterSaveConfig = useCallback(() => {
    void refreshGameStatusOnSubscribe({ silent: true });
  }, [refreshGameStatusOnSubscribe]);

  const addonActions = useAddonActions({
    client,
    isTauri,
    snapshotRef,
    gameStatusRef: gameInstance.gameStatusRef,
    getHotplugNotifySeq: gameInstance.getHotplugNotifySeq,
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
    onClearFailedFilterEvaluations: contentFilter.retryFailedEvaluations,
    onAfterSaveConfig: handleAfterSaveConfig,
  });

  const organizeActions = useOrganizeActions({
    client,
    gameStatusRef: gameInstance.gameStatusRef,
    getHotplugNotifySeq: gameInstance.getHotplugNotifySeq,
    getLastHotplugSnackId: gameInstance.getLastHotplugSnackId,
    getLatestSnack,
    tRef,
    notify,
    refresh,
    setBusy,
    setBatchReport,
    onLoadOrderSavedWhileUnhooked: gameInstance.markPendingHotplugOrderReload,
    onLoadOrderAppliedLive: gameInstance.clearPendingHotplugOrderReload,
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
    filterConfig: contentFilter.filterConfig,
    filterVerdicts: contentFilter.filterVerdicts,
    evaluatedRevisions: contentFilter.evaluatedRevisions,
    exclusionsByAddonId: contentFilter.exclusionsByAddonId,
    localFilterStatus: contentFilter.localFilterStatus,
    filterStatusBusy: contentFilter.filterStatusBusy,
    filterEvaluationLog: contentFilter.filterEvaluationLog,
    revealedCardIds: contentFilter.revealedCardIds,
    failedTargetKeys: contentFilter.failedTargetKeys,
    revealCard: contentFilter.revealCard,
    retryFailedEvaluations: contentFilter.retryFailedEvaluations,
    prioritizeFilterTargets: contentFilter.prioritizeFilterTargets,
    registerWorkshopItems: contentFilter.registerWorkshopItems,
    refreshLocalFilterStatus: contentFilter.refreshLocalFilterStatus,
    testLocalFilterCommand: contentFilter.testLocalFilterCommand,
    startLocalFilterService: contentFilter.startLocalFilterService,
    stopLocalFilterService: contentFilter.stopLocalFilterService,
    clearFilterCache: contentFilter.clearFilterCache,
    evaluateSandboxTarget: contentFilter.evaluateSandboxTarget,
    upsertFilterExclusion: contentFilter.upsertFilterExclusion,
    deleteFilterExclusion: contentFilter.deleteFilterExclusion,
    gameStatus: gameInstance.gameStatus,
    gameBusy: gameInstance.gameBusy,
    lastHotplugReport: gameInstance.lastHotplugReport,
    hotplugReloadToastOpen: gameInstance.hotplugReloadToastOpen,
    dismissHotplugReloadToast: gameInstance.dismissHotplugReloadToast,
    refreshGameStatus: gameInstance.refreshGameStatus,
    launchGame: gameInstance.launchGame,
    attachGameHook: gameInstance.attachGameHook,
    detachGameHook: gameInstance.detachGameHook,
    syncGameHotplug: gameInstance.syncGameHotplug,
  };
}

export type AppController = ReturnType<typeof useAppController>;
