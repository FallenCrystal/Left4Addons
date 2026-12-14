import { useCallback, useMemo, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import { AlertCircle, RefreshCw } from 'lucide-react';
import type { AddonDirType, AddonSummary } from './api/ipc';
import { AppToastStack } from './components/layout/AppToastStack';
import { NavigationRail } from './components/layout/NavigationRail';
import { TitleBar } from './components/layout/TitleBar';
import { Button, EmptyState, LoadingIndicator, TooltipHost } from './components/m3/primitives';
import { AppOverlayHost } from './components/overlays/AppOverlayHost';
import { LibraryView } from './components/views/LibraryView';
import { OrganizeView } from './components/views/OrganizeView';
import {
  buildCohesiveFolderLookup,
  findRuleEnforcingFolderId,
  partitionBatchToggleTargets,
} from './components/views/organize/treeHelpers';
import { ReconcileView } from './components/views/ReconcileView';
import { SettingsView } from './components/views/SettingsView';
import { WorkshopView } from './components/views/WorkshopView';
import { useThemePreference } from './hooks/useThemePreference';
import { setAppLanguage } from './i18n';
import { useCopyToClipboard } from './shared/useCopyToClipboard';
import { ContentFilterContext } from './state/ContentFilterContext';
import { useAppController } from './state/useAppController';
import { useAppOverlays } from './state/useAppOverlays';
import { useWorkspaceNavigation } from './state/useWorkspaceNavigation';

export function App() {
  const { t, i18n } = useTranslation();
  const { themePref, resolvedTheme, handleChangeTheme, toggleTheme } = useThemePreference();
  const nav = useWorkspaceNavigation();
  const overlays = useAppOverlays();
  const ctrl = useAppController(nav.openReconcile);

  const flushGameDraftRef = useRef<(() => Promise<boolean>) | null>(null);
  const registerFlushGameDraft = useCallback((fn: (() => Promise<boolean>) | null) => {
    flushGameDraftRef.current = fn;
  }, []);

  const runAfterFlushGameDraft = useCallback(async (action: () => Promise<unknown>) => {
    if (flushGameDraftRef.current && !(await flushGameDraftRef.current())) return;
    await action();
  }, []);

  const addons = useMemo(() => ctrl.snapshot?.addons ?? [], [ctrl.snapshot]);
  const folders = useMemo(() => ctrl.snapshot?.folders ?? [], [ctrl.snapshot]);
  const bundles = useMemo(() => ctrl.snapshot?.bundles ?? [], [ctrl.snapshot]);
  const { addonsById, addonsByWid } = useMemo(() => {
    const byId = new Map<string, AddonSummary>();
    const byWid = new Map<string, AddonSummary>();
    for (const a of addons) {
      byId.set(a.id, a);
      if (a.workshopId) byWid.set(a.workshopId, a);
    }
    return { addonsById: byId, addonsByWid: byWid };
  }, [addons]);

  const { cohesiveAddonFolder } = useMemo(
    () => buildCohesiveFolderLookup(folders, bundles, addonsById),
    [folders, bundles, addonsById],
  );
  const language: 'zh' | 'en' = i18n.language?.startsWith('en') ? 'en' : 'zh';

  const notifyWithTone = useCallback(
    (msg: string, tone?: 'default' | 'error') => ctrl.notify(msg, { tone }),
    [ctrl],
  );
  const { copyText } = useCopyToClipboard(notifyWithTone, {
    successMessage: t('common.copied'),
    errorMessage: t('common.copyFailed'),
  });
  const handleCopy = useCallback((text: string) => void copyText(text), [copyText]);

  const handleToggleSingle = useCallback(
    (addon: AddonSummary, enabled: boolean) => {
      if (addon.primaryDir === 'workshop') {
        overlays.setWorkshopToggleTarget({ addon, enabled });
        return;
      }
      const ruleFolderId = findRuleEnforcingFolderId(addon.id, folders, cohesiveAddonFolder);
      if (ruleFolderId) {
        void ctrl.toggleAddonsInFolder(ruleFolderId, [addon.id], enabled);
        return;
      }
      void ctrl.toggleAddons([addon.id], enabled, false);
    },
    [cohesiveAddonFolder, ctrl, folders, overlays],
  );

  const handleMoveSingle = useCallback(
    (addon: AddonSummary) => {
      const target: AddonDirType = addon.primaryDir === 'loading' ? 'workshop' : 'loading';
      void ctrl.moveAddons([addon.id], target);
    },
    [ctrl],
  );

  const handleBatchToggle = useCallback(
    (addonIds: string[], enabled: boolean) => {
      if (addonIds.length === 0) return;
      const plan = partitionBatchToggleTargets(
        addonIds,
        folders,
        bundles,
        cohesiveAddonFolder,
        enabled,
      );
      if (plan.ruledByFolder.size === 0) {
        void ctrl.toggleAddons(plan.unruledIds, enabled, false);
        return;
      }
      if (plan.unruledIds.length === 0 && plan.ruledByFolder.size === 1) {
        const [[fid, ids]] = Array.from(plan.ruledByFolder.entries());
        void ctrl.toggleAddonsInFolder(fid, ids, enabled);
        return;
      }
      void ctrl.batchToggleWithRules(plan, enabled);
    },
    [bundles, cohesiveAddonFolder, ctrl, folders],
  );

  const handleOpenInFileManager = useCallback(
    (path: string) => void ctrl.openInFileManager(path),
    [ctrl],
  );

  const handleToggleCollapseBundles = useCallback(
    (next: boolean) => {
      if (!ctrl.snapshot) return;
      void ctrl.saveConfig({ ...ctrl.snapshot.config, collapseCampaignBundles: next }, false, true);
    },
    [ctrl],
  );

  const handleSyncAndNotify = useCallback(async () => {
    const report = await ctrl.sync();
    if (!report) return;
    const hasFindings =
      report.updatesAvailable.length > 0 ||
      report.removedUpstream.length > 0 ||
      report.dependencyDiffs.length > 0 ||
      report.obsoleteDependencies.length > 0 ||
      report.collectionDiffs.length > 0 ||
      report.warnings.length > 0;

    ctrl.notify(t('toast.syncDone', { count: report.checkedItems }), {
      actionLabel: hasFindings ? t('common.view') : undefined,
      onAction: hasFindings ? () => overlays.openTasks('sync') : undefined,
    });
  }, [ctrl, overlays, t]);

  const uniqueMissingDeps = useMemo(() => {
    const seen = new Set<string>();
    const list: { workshopId: string; title?: string }[] = [];
    for (const prompt of ctrl.missingDependencyPrompts) {
      for (const dep of prompt.dependencies) {
        if (!seen.has(dep.workshopId)) {
          seen.add(dep.workshopId);
          list.push({ workshopId: dep.workshopId, title: dep.title });
        }
      }
    }
    return list;
  }, [ctrl.missingDependencyPrompts]);

  const runningTasksCount = useMemo(() => {
    const liveEntries = Object.values(ctrl.liveDownloads);
    const liveTaskIds = new Set(liveEntries.map((d) => d.taskId));
    const liveWids = new Set(liveEntries.map((d) => d.workshopId));
    const persistedActive = (ctrl.snapshot?.tasks ?? []).filter(
      (task) =>
        (task.status === 'running' || task.status === 'queued') &&
        !liveTaskIds.has(task.id) &&
        !(task.kind === 'download' && liveWids.has(task.targetId)),
    ).length;
    return liveEntries.length + persistedActive + uniqueMissingDeps.length;
  }, [ctrl.liveDownloads, ctrl.snapshot, uniqueMissingDeps.length]);

  const handleSaveLoadOrder = useCallback(
    async (addonIds: string[]) => Boolean(await ctrl.setAddonLoadOrder(addonIds)),
    [ctrl],
  );

  const handleResetLoadOrder = useCallback(
    async () => Boolean(await ctrl.resetAddonLoadOrder()),
    [ctrl],
  );

  const filterContextValue = useMemo(
    () => ({
      filterConfig: ctrl.filterConfig,
      verdicts: ctrl.filterVerdicts,
      evaluatedRevisions: ctrl.evaluatedRevisions,
      exclusionsByAddonId: ctrl.exclusionsByAddonId,
      revealedCardIds: ctrl.revealedCardIds,
      failedTargetKeys: ctrl.failedTargetKeys,
      revealCard: ctrl.revealCard,
      prioritizeFilterTargets: ctrl.prioritizeFilterTargets,
      registerWorkshopItems: ctrl.registerWorkshopItems,
      upsertFilterExclusion: ctrl.upsertFilterExclusion,
      deleteFilterExclusion: ctrl.deleteFilterExclusion,
      onOpenFilterSettings: nav.openFilterSettings,
    }),
    [
      ctrl.deleteFilterExclusion,
      ctrl.evaluatedRevisions,
      ctrl.exclusionsByAddonId,
      ctrl.failedTargetKeys,
      ctrl.filterConfig,
      ctrl.filterVerdicts,
      ctrl.prioritizeFilterTargets,
      ctrl.registerWorkshopItems,
      ctrl.revealCard,
      ctrl.revealedCardIds,
      ctrl.upsertFilterExclusion,
      nav.openFilterSettings,
    ],
  );

  const activityLabel = ctrl.syncing
    ? t('window.syncing')
    : ctrl.scanning
      ? t('window.scanning')
      : ctrl.loading && ctrl.snapshot
        ? t('window.loading')
        : null;

  const snap = ctrl.snapshot;
  const sharedCollectionProps = snap
    ? {
        addons: snap.addons,
        bundles: snap.bundles,
        folders: snap.folders,
        loadPriority: snap.loadPriority,
        namePreference: snap.config.addonNamePreference ?? 'workshop_title',
        useIdiomaticWeaponNames: snap.config.useIdiomaticWeaponNames ?? true,
        collapseBundles: snap.config.collapseCampaignBundles ?? true,
        onToggleCollapseBundles: handleToggleCollapseBundles,
        liveDownloads: ctrl.liveDownloads,
        busy: ctrl.busy,
        onToggleSingle: handleToggleSingle,
        onSelectAddon: (addon: AddonSummary) => overlays.setDetailAddonId(addon.id),
        onOpenInFileManager: handleOpenInFileManager,
        onCopy: handleCopy,
      }
    : null;

  return (
    <ContentFilterContext.Provider value={filterContextValue}>
      <div className="l4a-shell">
        <TitleBar
          activityLabel={activityLabel}
          isPreview={!ctrl.isTauri}
          gameStatus={ctrl.gameStatus}
          gameBusy={ctrl.gameBusy}
          onLaunchGame={() => void runAfterFlushGameDraft(ctrl.launchGame)}
          onAttachGameHook={() => void runAfterFlushGameDraft(ctrl.attachGameHook)}
          onOpenGameSettings={nav.openGameSettings}
        />

        <NavigationRail
          active={nav.destination}
          onSelect={nav.selectDestination}
          onScan={() => void ctrl.scan()}
          scanning={ctrl.scanning}
          openIssuesCount={snap?.openIssues.length ?? 0}
          activeTasksCount={runningTasksCount}
          onOpenTasks={() => overlays.openTasks('queue')}
          resolvedTheme={resolvedTheme}
          onToggleTheme={toggleTheme}
          language={language}
          onToggleLanguage={() => setAppLanguage(language === 'zh' ? 'en' : 'zh')}
          isPreview={!ctrl.isTauri}
        />

        <main className="l4a-workspace">
          {!snap && ctrl.loading && !ctrl.initError && (
            <div className="l4a-loading-center">
              <LoadingIndicator size="lg" contained label={t('window.loading')} />
            </div>
          )}

          {!snap && ctrl.initError && (
            <EmptyState
              icon={<AlertCircle size={28} style={{ color: 'var(--md-sys-color-error)' }} />}
              title={t('common.loadFailed')}
              action={
                <Button
                  variant="filled"
                  icon={<RefreshCw size={15} />}
                  onClick={() => void ctrl.bootstrap()}
                >
                  {t('common.retry')}
                </Button>
              }
            />
          )}

          {sharedCollectionProps && nav.destination === 'library' && (
            <LibraryView
              {...sharedCollectionProps}
              requestedContentTag={nav.libraryContentTagReq}
              externalFilter={nav.externalFilter}
              onClearExternalFilter={nav.clearExternalFilter}
              syncing={ctrl.syncing}
              onSync={() => void handleSyncAndNotify()}
              onScan={() => void ctrl.scan()}
              onBatchToggle={handleBatchToggle}
              onBatchMove={(ids, dir) => void ctrl.moveAddons(ids, dir)}
              onBatchRename={overlays.setBatchRenameIds}
              onBatchMoveToFolder={overlays.setMoveToFolderIds}
              onBatchRemoveFromFolder={(ids) => void ctrl.moveAddonsToFolder(ids, null)}
              onBatchCreateBundle={overlays.setBundleDialogIds}
              onBatchDelete={overlays.setDeleteTargets}
              onDownloadItem={(wid, title) => void ctrl.downloadWorkshopItem(wid, title)}
              onUpdateItem={(wid, title) => void ctrl.updateWorkshopItem(wid, title)}
              onOpenFolderInOrganize={nav.openFolderInOrganize}
            />
          )}

          {sharedCollectionProps && snap && nav.destination === 'organize' && (
            <OrganizeView
              {...sharedCollectionProps}
              collections={snap.collections}
              profiles={snap.profiles}
              gameStatus={ctrl.gameStatus}
              initialSelection={nav.organizeSelectionReq.selection}
              selectionNonce={nav.organizeSelectionReq.nonce}
              onRebuildBundles={() => void ctrl.rebuildBundles()}
              onCreateBundle={(ids) => overlays.setBundleDialogIds(ids ?? [])}
              onDeleteBundle={(id) => void ctrl.deleteBundle(id)}
              onToggleBundleLock={(id, locked) => void ctrl.setBundleLocked(id, locked)}
              onTrackCollection={() => overlays.setTrackDialogOpen(true)}
              onUntrackCollection={(id) => void ctrl.untrackCollection(id)}
              onImportCollectionToFolder={ctrl.importCollectionToFolder}
              onDownloadWorkshopItem={(wid, title) => void ctrl.downloadWorkshopItem(wid, title)}
              onCreateFolder={(parentId) =>
                overlays.setFolderDialogState({ open: true, initial: null, defaultParentId: parentId })
              }
              onEditFolder={(folder) =>
                overlays.setFolderDialogState({
                  open: true,
                  initial: folder,
                  defaultParentId: folder.parentId,
                })
              }
              onDeleteFolder={overlays.setDeleteFolderTarget}
              onManageFolderMembers={overlays.setManageMembersFolder}
              onMoveFolder={(folderId, newParentId) => void ctrl.moveFolder(folderId, newParentId)}
              onMoveAddonsToFolder={(ids, targetFolderId) =>
                void ctrl.moveAddonsToFolder(ids, targetFolderId)
              }
              onOpenMoveToFolderDialog={overlays.setMoveToFolderIds}
              onToggleFolder={(folderId, enabled) => void ctrl.toggleFolder(folderId, enabled)}
              onRollRandomFolder={ctrl.rollRandomFolder}
              onRollAllRandomFolders={(folderIds) => void ctrl.rollAllRandomFolders(folderIds)}
              onCreateProfile={() => overlays.setProfileDialogState({ open: true, initial: null })}
              onEditProfile={(profile) =>
                overlays.setProfileDialogState({ open: true, initial: profile })
              }
              onDeleteProfile={(id) => void ctrl.deleteProfile(id)}
              onApplyProfile={(id) => void ctrl.applyProfile(id)}
              onSaveLoadOrder={handleSaveLoadOrder}
              onResetLoadOrder={handleResetLoadOrder}
              onBulkToggle={handleBatchToggle}
              onSelectContentTag={nav.filterByContentTag}
              onOpenFilterInLibrary={nav.openFilterInLibrary}
            />
          )}

          {snap && nav.destination === 'reconcile' && (
            <ReconcileView
              issues={snap.openIssues}
              addons={snap.addons}
              config={snap.config}
              busy={ctrl.busy}
              scanning={ctrl.scanning}
              onScan={() => void ctrl.scan()}
              onResolve={ctrl.resolveIssue}
              onResolveBatch={ctrl.resolveIssuesBatch}
              onOpenInFileManager={handleOpenInFileManager}
              onOpenBypassSettings={nav.openBypassSettings}
            />
          )}

          {snap && nav.destination === 'workshop' && (
            <WorkshopView
              addons={snap.addons}
              collections={snap.collections}
              liveDownloads={ctrl.liveDownloads}
              busy={ctrl.busy}
              onSearch={ctrl.searchWorkshop}
              onCheckDependencies={ctrl.checkWorkshopDependencies}
              onImportSubscribed={ctrl.getSubscribedWorkshopIds}
              onDownload={ctrl.downloadWorkshopItem}
              onUpdate={ctrl.updateWorkshopItem}
              onCancelDownload={(wid) => void ctrl.cancelDownload(wid)}
              onTrackCollection={ctrl.trackCollection}
              onOpenSourcesSettings={nav.openSourcesSettings}
              onOpenExternal={overlays.setExternalUrl}
              onNotify={(msg) => ctrl.notify(msg)}
            />
          )}

          {snap && nav.destination === 'settings' && (
            <SettingsView
              config={snap.config}
              hostOs={snap.hostOs}
              section={nav.settingsSection}
              onSectionChange={nav.setSettingsSection}
              steamCaps={ctrl.steamCaps}
              checkingSteamCaps={ctrl.checkingSteamCaps}
              busy={ctrl.busy}
              themePref={themePref}
              language={language}
              addons={snap.addons}
              exclusions={snap.filterExclusions}
              localFilterStatus={ctrl.localFilterStatus}
              filterStatusBusy={ctrl.filterStatusBusy}
              filterEvaluationLog={ctrl.filterEvaluationLog}
              onSaveConfig={ctrl.saveConfig}
              onDetectPath={ctrl.detectGamePath}
              onOpenInFileManager={handleOpenInFileManager}
              onRefreshSteamCaps={() => void ctrl.refreshSteamCapabilities()}
              onChangeTheme={handleChangeTheme}
              onChangeLanguage={setAppLanguage}
              onNotify={notifyWithTone}
              onRefreshLocalFilterStatus={ctrl.refreshLocalFilterStatus}
              onTestLocalFilterCommand={ctrl.testLocalFilterCommand}
              onStartLocalFilterService={ctrl.startLocalFilterService}
              onStopLocalFilterService={ctrl.stopLocalFilterService}
              onOpenExternalUrl={ctrl.openExternalUrl}
              onClearFilterCache={ctrl.clearFilterCache}
              onRetryFailedEvaluations={ctrl.retryFailedEvaluations}
              onEvaluateSandboxTarget={ctrl.evaluateSandboxTarget}
              onUpsertFilterExclusion={ctrl.upsertFilterExclusion}
              onDeleteFilterExclusion={ctrl.deleteFilterExclusion}
              onSelectAddon={(addon) => overlays.setDetailAddonId(addon.id)}
              gameStatus={ctrl.gameStatus}
              gameBusy={ctrl.gameBusy}
              lastHotplugReport={ctrl.lastHotplugReport}
              onRefreshGameStatus={ctrl.refreshGameStatus}
              onLaunchGame={ctrl.launchGame}
              onAttachGameHook={ctrl.attachGameHook}
              onDetachGameHook={ctrl.detachGameHook}
              onSyncGameHotplug={ctrl.syncGameHotplug}
              onRegisterFlushGameDraft={registerFlushGameDraft}
            />
          )}
        </main>

        <AppOverlayHost
          ctrl={ctrl}
          overlays={overlays}
          addons={addons}
          addonsById={addonsById}
          bundles={bundles}
          folders={folders}
          cohesiveAddonFolder={cohesiveAddonFolder}
          onToggleSingle={handleToggleSingle}
          onMoveSingle={handleMoveSingle}
          onSyncAndNotify={() => void handleSyncAndNotify()}
          onFilterByContentTag={nav.filterByContentTag}
          onSaveLoadOrder={handleSaveLoadOrder}
          onOpenLoadPriority={nav.openLoadPriority}
          onOpenInFileManager={handleOpenInFileManager}
          onCopy={handleCopy}
        />

        <AppToastStack
          ctrl={ctrl}
          addonsByWid={addonsByWid}
          uniqueMissingDeps={uniqueMissingDeps}
          onChooseMissingDepsInTasks={() => overlays.openTasks('queue')}
        />

        <TooltipHost />
      </div>
    </ContentFilterContext.Provider>
  );
}

export default App;
