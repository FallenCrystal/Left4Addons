import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { AlertCircle, AlertTriangle, RefreshCw } from 'lucide-react';
import type { AddonDirType, AddonFolder, AddonSummary, LoadoutProfile } from './api/ipc';
import { NavigationRail, type NavDestination } from './components/layout/NavigationRail';
import { TitleBar } from './components/layout/TitleBar';
import {
  Button,
  EmptyState,
  LoadingIndicator,
  PersistentToast,
  Snackbar,
  TooltipHost,
} from './components/m3/primitives';
import { AddonDetailSheet } from './components/overlays/AddonDetailSheet';
import { BatchReportDialog } from './components/overlays/BatchReportDialog';
import { DeleteDialog } from './components/overlays/DeleteDialog';
import {
  DeleteFolderDialog,
  ExternalLinkDialog,
  FolderDialog,
  ManageFolderMembersDialog,
  ManualBundleDialog,
  MoveToFolderDialog,
  ProfileDialog,
  TrackCollectionDialog,
  WorkshopToggleDialog,
} from './components/overlays/OrganizeDialogs';
import { BatchRenameDialog, SingleRenameDialog } from './components/overlays/RenameDialog';
import { TaskCenterSheet } from './components/overlays/TaskCenterSheet';
import { LibraryView, type ExternalAddonFilter } from './components/views/LibraryView';
import { OrganizeView } from './components/views/OrganizeView';
import {
  buildCohesiveFolderLookup,
  findRuleEnforcingFolderId,
  getFolderPathString,
  partitionBatchToggleTargets,
  type FolderBadgeInfo,
  type OrganizeSelection,
} from './components/views/organize/treeHelpers';
import { ReconcileView } from './components/views/ReconcileView';
import { SettingsView, type SettingsSection } from './components/views/SettingsView';
import { WorkshopView } from './components/views/WorkshopView';
import { setAppLanguage } from './i18n';
import { ContentFilterContext } from './state/ContentFilterContext';
import { useAppController } from './state/useAppController';
import { formatRedactedAddonLabel, isLinkedWorkshopTitleRedacted } from './utils/contentFilter';
import { formatAddonDisplayName, summarizeBatchReport } from './utils/format';
import {
  applyThemePreference,
  loadThemePreference,
  resolveColorScheme,
  type ThemePreference,
} from './utils/theme';

export function App() {
  const { t, i18n } = useTranslation();
  const [destination, setDestination] = useState<NavDestination>('library');
  const [organizeSelectionReq, setOrganizeSelectionReq] = useState<{
    selection: OrganizeSelection;
    nonce: number;
  }>({ selection: { kind: 'all' }, nonce: 0 });
  const [settingsSection, setSettingsSection] = useState<SettingsSection>('paths');
  const [themePref, setThemePref] = useState<ThemePreference>(() => loadThemePreference());
  const [systemScheme, setSystemScheme] = useState<'light' | 'dark'>(() =>
    resolveColorScheme('system'),
  );
  const resolvedTheme: 'light' | 'dark' =
    themePref.mode === 'system' ? systemScheme : themePref.mode;

  const [externalFilter, setExternalFilter] = useState<ExternalAddonFilter | null>(null);
  const [libraryContentTagReq, setLibraryContentTagReq] = useState<{
    tag: string;
    nonce: number;
  } | null>(null);
  const [detailAddonId, setDetailAddonId] = useState<string | null>(null);
  const [tasksOpen, setTasksOpen] = useState(false);
  const [tasksTab, setTasksTab] = useState<'queue' | 'sync'>('queue');

  const [singleRenameAddon, setSingleRenameAddon] = useState<AddonSummary | null>(null);
  const [batchRenameIds, setBatchRenameIds] = useState<string[] | null>(null);
  const [deleteTargets, setDeleteTargets] = useState<AddonSummary[]>([]);
  const [moveToFolderIds, setMoveToFolderIds] = useState<string[]>([]);
  const [bundleDialogIds, setBundleDialogIds] = useState<string[] | null>(null);
  const [folderDialogState, setFolderDialogState] = useState<{
    open: boolean;
    initial: AddonFolder | null;
    defaultParentId?: string | null;
    preselectedAddonIds?: string[];
  }>({ open: false, initial: null, defaultParentId: null });
  const [manageMembersFolder, setManageMembersFolder] = useState<AddonFolder | null>(null);
  const [deleteFolderTarget, setDeleteFolderTarget] = useState<AddonFolder | null>(null);
  const [profileDialogState, setProfileDialogState] = useState<{
    open: boolean;
    initial: LoadoutProfile | null;
  }>({ open: false, initial: null });
  const [trackDialogOpen, setTrackDialogOpen] = useState(false);
  const [workshopToggleTarget, setWorkshopToggleTarget] = useState<{
    addon: AddonSummary;
    enabled: boolean;
  } | null>(null);
  const [externalUrl, setExternalUrl] = useState<string | null>(null);

  const openReconcile = useCallback(() => {
    setLibraryContentTagReq(null);
    setDestination('reconcile');
  }, []);
  const ctrl = useAppController(openReconcile);
  const flushGameDraftRef = useRef<(() => Promise<boolean>) | null>(null);
  const registerFlushGameDraft = useCallback((fn: (() => Promise<boolean>) | null) => {
    flushGameDraftRef.current = fn;
  }, []);
  const handleTitleBarLaunch = useCallback(async () => {
    if (flushGameDraftRef.current) {
      const ok = await flushGameDraftRef.current();
      if (!ok) return;
    }
    await ctrl.launchGame();
  }, [ctrl]);
  const handleTitleBarAttach = useCallback(async () => {
    if (flushGameDraftRef.current) {
      const ok = await flushGameDraftRef.current();
      if (!ok) return;
    }
    await ctrl.attachGameHook();
  }, [ctrl]);

  const handleChangeTheme = useCallback((next: ThemePreference) => {
    setThemePref(next);
    if (next.mode === 'system') {
      setSystemScheme(resolveColorScheme('system'));
    }
  }, []);

  useEffect(() => {
    applyThemePreference(themePref);
    if (themePref.mode !== 'system' || typeof window.matchMedia !== 'function') {
      return;
    }
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const listener = () => {
      const next = applyThemePreference(themePref);
      setSystemScheme(next);
    };
    mq.addEventListener('change', listener);
    return () => mq.removeEventListener('change', listener);
  }, [themePref]);

  const addons = useMemo(() => ctrl.snapshot?.addons ?? [], [ctrl.snapshot]);
  const folders = useMemo(() => ctrl.snapshot?.folders ?? [], [ctrl.snapshot]);
  const addonsById = useMemo(() => {
    const map = new Map<string, AddonSummary>();
    for (const a of addons) map.set(a.id, a);
    return map;
  }, [addons]);
  const addonsByWid = useMemo(() => {
    const map = new Map<string, AddonSummary>();
    for (const a of addons) {
      if (a.workshopId) map.set(a.workshopId, a);
    }
    return map;
  }, [addons]);

  const activeDetailAddon = detailAddonId ? (addonsById.get(detailAddonId) ?? null) : null;
  const language: 'zh' | 'en' = i18n.language?.startsWith('en') ? 'en' : 'zh';

  const handleCopy = useCallback(
    async (text: string) => {
      if (!navigator.clipboard?.writeText) {
        ctrl.notify(t('common.copyFailed'), { tone: 'error' });
        return;
      }
      try {
        await navigator.clipboard.writeText(text);
        ctrl.notify(t('common.copied'));
      } catch {
        ctrl.notify(t('common.copyFailed'), { tone: 'error' });
      }
    },
    [ctrl, t],
  );

  const bundles = useMemo(() => ctrl.snapshot?.bundles ?? [], [ctrl.snapshot]);
  const { cohesiveAddonFolder } = useMemo(
    () => buildCohesiveFolderLookup(folders, bundles, addonsById),
    [folders, bundles, addonsById],
  );
  const activeDetailFolderBadge = useMemo<FolderBadgeInfo | null>(() => {
    if (!activeDetailAddon) return null;
    const fid = cohesiveAddonFolder.get(activeDetailAddon.id);
    const found = fid ? folders.find((f) => f.id === fid) : null;
    if (!found) return null;
    return {
      id: found.id,
      name: found.name,
      color: found.color,
      mode: found.mode,
      pathLabel: getFolderPathString(found.id, folders) ?? found.name,
    };
  }, [activeDetailAddon, cohesiveAddonFolder, folders]);

  const handleToggleSingle = useCallback(
    (addon: AddonSummary, enabled: boolean) => {
      if (addon.primaryDir === 'workshop') {
        setWorkshopToggleTarget({ addon, enabled });
        return;
      }
      const ruleFolderId = findRuleEnforcingFolderId(addon.id, folders, cohesiveAddonFolder);
      if (ruleFolderId) {
        void ctrl.toggleAddonsInFolder(ruleFolderId, [addon.id], enabled);
        return;
      }
      void ctrl.toggleAddons([addon.id], enabled, false);
    },
    [cohesiveAddonFolder, ctrl, folders],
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
    (path: string) => {
      void ctrl.openInFileManager(path);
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
      onAction: hasFindings
        ? () => {
            setTasksTab('sync');
            setTasksOpen(true);
          }
        : undefined,
    });
  }, [ctrl, t]);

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

  const openFilterSettings = useCallback(() => {
    setLibraryContentTagReq(null);
    setSettingsSection('filter');
    setDestination('settings');
  }, []);

  const openGameSettings = useCallback(() => {
    setLibraryContentTagReq(null);
    setSettingsSection('game');
    setDestination('settings');
  }, []);

  const openLoadPriority = useCallback(() => {
    setLibraryContentTagReq(null);
    setOrganizeSelectionReq((prev) => ({
      selection: { kind: 'priority' },
      nonce: prev.nonce + 1,
    }));
    setDestination('organize');
  }, []);

  const libraryContentTagNonceRef = useRef(0);
  const handleFilterByContentTag = useCallback((tag: string) => {
    setExternalFilter(null);
    libraryContentTagNonceRef.current += 1;
    setLibraryContentTagReq({
      tag,
      nonce: libraryContentTagNonceRef.current,
    });
    setDestination('library');
  }, []);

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
      onOpenFilterSettings: openFilterSettings,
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
      openFilterSettings,
    ],
  );

  const missingDepsToastMessage = useMemo(() => {
    if (ctrl.missingDependencyPrompts.length === 0) return '';
    if (ctrl.missingDependencyPrompts.length === 1) {
      const prompt = ctrl.missingDependencyPrompts[0];
      const parentLocal = addonsByWid.get(prompt.parentWorkshopId);
      const namePref = ctrl.snapshot?.config.addonNamePreference ?? 'workshop_title';
      const parentRedacted = isLinkedWorkshopTitleRedacted(
        prompt.parentWorkshopId,
        parentLocal,
        prompt.parentTitle,
        filterContextValue,
      );
      const safeParentLabel = parentRedacted
        ? formatRedactedAddonLabel(prompt.parentWorkshopId, t)
        : prompt.parentTitle?.trim() ||
          (parentLocal
            ? formatAddonDisplayName(parentLocal, namePref)
            : `#${prompt.parentWorkshopId}`);
      return t('toast.missingDepsSingle', {
        title: safeParentLabel,
        count: prompt.dependencies.length,
      });
    }
    return t('toast.missingDepsMulti', {
      count: uniqueMissingDeps.length,
      parents: ctrl.missingDependencyPrompts.length,
    });
  }, [
    addonsByWid,
    ctrl.missingDependencyPrompts,
    ctrl.snapshot?.config.addonNamePreference,
    filterContextValue,
    t,
    uniqueMissingDeps.length,
  ]);

  const activityLabel = ctrl.syncing
    ? t('window.syncing')
    : ctrl.scanning
      ? t('window.scanning')
      : ctrl.loading && ctrl.snapshot
        ? t('window.loading')
        : null;

  return (
    <ContentFilterContext.Provider value={filterContextValue}>
      <div className="l4a-shell">
      <TitleBar
        activityLabel={activityLabel}
        isPreview={!ctrl.isTauri}
        gameStatus={ctrl.gameStatus}
        gameBusy={ctrl.gameBusy}
        onLaunchGame={() => void handleTitleBarLaunch()}
        onAttachGameHook={() => void handleTitleBarAttach()}
        onOpenGameSettings={openGameSettings}
      />

      <NavigationRail
        active={destination}
        onSelect={(next) => {
          setOrganizeSelectionReq((prev) =>
            prev.selection.kind === 'all' ? prev : { selection: { kind: 'all' }, nonce: prev.nonce },
          );
          setLibraryContentTagReq(null);
          setDestination(next);
        }}
        onScan={() => void ctrl.scan()}
        scanning={ctrl.scanning}
        openIssuesCount={ctrl.snapshot?.openIssues.length ?? 0}
        activeTasksCount={runningTasksCount}
        onOpenTasks={() => {
          setTasksTab('queue');
          setTasksOpen(true);
        }}
        resolvedTheme={resolvedTheme}
        onToggleTheme={() =>
          handleChangeTheme({
            ...themePref,
            mode: resolvedTheme === 'dark' ? 'light' : 'dark',
          })
        }
        language={language}
        onToggleLanguage={() => setAppLanguage(language === 'zh' ? 'en' : 'zh')}
        isPreview={!ctrl.isTauri}
      />

      <main className="l4a-workspace">
        {!ctrl.snapshot && ctrl.loading && !ctrl.initError && (
          <div className="l4a-loading-center">
            <LoadingIndicator size="lg" contained label={t('window.loading')} />
          </div>
        )}

        {!ctrl.snapshot && ctrl.initError && (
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

        {ctrl.snapshot && destination === 'library' && (
          <LibraryView
            addons={ctrl.snapshot.addons}
            bundles={ctrl.snapshot.bundles}
            folders={ctrl.snapshot.folders}
            loadPriority={ctrl.snapshot.loadPriority}
            namePreference={ctrl.snapshot.config.addonNamePreference ?? 'workshop_title'}
            useIdiomaticWeaponNames={ctrl.snapshot.config.useIdiomaticWeaponNames ?? true}
            requestedContentTag={libraryContentTagReq}
            collapseBundles={ctrl.snapshot.config.collapseCampaignBundles ?? true}
            onToggleCollapseBundles={(next) => {
              if (!ctrl.snapshot) return;
              void ctrl.saveConfig(
                { ...ctrl.snapshot.config, collapseCampaignBundles: next },
                false,
                true,
              );
            }}
            liveDownloads={ctrl.liveDownloads}
            externalFilter={externalFilter}
            onClearExternalFilter={() => setExternalFilter(null)}
            busy={ctrl.busy}
            syncing={ctrl.syncing}
            onSync={() => void handleSyncAndNotify()}
            onScan={() => void ctrl.scan()}
            onSelectAddon={(addon) => setDetailAddonId(addon.id)}
            onToggleSingle={handleToggleSingle}
            onBatchToggle={handleBatchToggle}
            onBatchMove={(ids, dir) => void ctrl.moveAddons(ids, dir)}
            onBatchRename={(ids) => setBatchRenameIds(ids)}
            onBatchMoveToFolder={(ids) => setMoveToFolderIds(ids)}
            onBatchRemoveFromFolder={(ids) => void ctrl.moveAddonsToFolder(ids, null)}
            onBatchCreateBundle={(ids) => setBundleDialogIds(ids)}
            onBatchDelete={(items) => setDeleteTargets(items)}
            onDownloadItem={(wid, title) => void ctrl.downloadWorkshopItem(wid, title)}
            onUpdateItem={(wid, title) => void ctrl.updateWorkshopItem(wid, title)}
            onOpenInFileManager={handleOpenInFileManager}
            onOpenFolderInOrganize={(folderId) => {
              setLibraryContentTagReq(null);
              setOrganizeSelectionReq((prev) => ({
                selection: { kind: 'folder', id: folderId },
                nonce: prev.nonce + 1,
              }));
              setDestination('organize');
            }}
            onCopy={(text) => void handleCopy(text)}
          />
        )}

        {ctrl.snapshot && destination === 'organize' && (
          <OrganizeView
            addons={ctrl.snapshot.addons}
            namePreference={ctrl.snapshot.config.addonNamePreference ?? 'workshop_title'}
            useIdiomaticWeaponNames={ctrl.snapshot.config.useIdiomaticWeaponNames ?? true}
            collapseBundles={ctrl.snapshot.config.collapseCampaignBundles ?? true}
            onToggleCollapseBundles={(next) => {
              if (!ctrl.snapshot) return;
              void ctrl.saveConfig(
                { ...ctrl.snapshot.config, collapseCampaignBundles: next },
                false,
                true,
              );
            }}
            bundles={ctrl.snapshot.bundles}
            collections={ctrl.snapshot.collections}
            folders={ctrl.snapshot.folders}
            profiles={ctrl.snapshot.profiles}
            loadPriority={ctrl.snapshot.loadPriority}
            gameStatus={ctrl.gameStatus}
            initialSelection={organizeSelectionReq.selection}
            selectionNonce={organizeSelectionReq.nonce}
            liveDownloads={ctrl.liveDownloads}
            busy={ctrl.busy}
            onRebuildBundles={() => void ctrl.rebuildBundles()}
            onCreateBundle={(ids) => setBundleDialogIds(ids ?? [])}
            onDeleteBundle={(id) => void ctrl.deleteBundle(id)}
            onToggleBundleLock={(id, locked) => void ctrl.setBundleLocked(id, locked)}
            onTrackCollection={() => setTrackDialogOpen(true)}
            onUntrackCollection={(id) => void ctrl.untrackCollection(id)}
            onImportCollectionToFolder={(id) => ctrl.importCollectionToFolder(id)}
            onDownloadWorkshopItem={(wid, title) => void ctrl.downloadWorkshopItem(wid, title)}
            onCreateFolder={(parentId) =>
              setFolderDialogState({ open: true, initial: null, defaultParentId: parentId })
            }
            onEditFolder={(folder) =>
              setFolderDialogState({ open: true, initial: folder, defaultParentId: folder.parentId })
            }
            onDeleteFolder={(folder) => setDeleteFolderTarget(folder)}
            onManageFolderMembers={(folder) => setManageMembersFolder(folder)}
            onMoveFolder={(folderId, newParentId) => void ctrl.moveFolder(folderId, newParentId)}
            onMoveAddonsToFolder={(ids, targetFolderId) =>
              void ctrl.moveAddonsToFolder(ids, targetFolderId)
            }
            onOpenMoveToFolderDialog={(ids) => setMoveToFolderIds(ids)}
            onToggleFolder={(folderId, enabled) => void ctrl.toggleFolder(folderId, enabled)}
            onRollRandomFolder={(folderId) => ctrl.rollRandomFolder(folderId)}
            onRollAllRandomFolders={(folderIds) => void ctrl.rollAllRandomFolders(folderIds)}
            onCreateProfile={() => setProfileDialogState({ open: true, initial: null })}
            onEditProfile={(profile) => setProfileDialogState({ open: true, initial: profile })}
            onDeleteProfile={(id) => void ctrl.deleteProfile(id)}
            onApplyProfile={(id) => void ctrl.applyProfile(id)}
            onSaveLoadOrder={handleSaveLoadOrder}
            onResetLoadOrder={handleResetLoadOrder}
            onBulkToggle={handleBatchToggle}
            onToggleSingle={handleToggleSingle}
            onSelectAddon={(addon) => setDetailAddonId(addon.id)}
            onSelectContentTag={handleFilterByContentTag}
            onOpenInFileManager={handleOpenInFileManager}
            onOpenFilterInLibrary={(filter) => {
              setLibraryContentTagReq(null);
              setExternalFilter(filter);
              setDestination('library');
            }}
            onCopy={(text) => void handleCopy(text)}
          />
        )}

        {ctrl.snapshot && destination === 'reconcile' && (
          <ReconcileView
            issues={ctrl.snapshot.openIssues}
            addons={ctrl.snapshot.addons}
            config={ctrl.snapshot.config}
            busy={ctrl.busy}
            scanning={ctrl.scanning}
            onScan={() => void ctrl.scan()}
            onResolve={(id, action) => ctrl.resolveIssue(id, action)}
            onResolveBatch={ctrl.resolveIssuesBatch}
            onOpenInFileManager={handleOpenInFileManager}
            onOpenBypassSettings={() => {
              setSettingsSection('bypass');
              setDestination('settings');
            }}
          />
        )}

        {ctrl.snapshot && destination === 'workshop' && (
          <WorkshopView
            addons={ctrl.snapshot.addons}
            collections={ctrl.snapshot.collections}
            liveDownloads={ctrl.liveDownloads}
            busy={ctrl.busy}
            onSearch={ctrl.searchWorkshop}
            onCheckDependencies={ctrl.checkWorkshopDependencies}
            onImportSubscribed={ctrl.getSubscribedWorkshopIds}
            onDownload={ctrl.downloadWorkshopItem}
            onUpdate={ctrl.updateWorkshopItem}
            onCancelDownload={(wid) => void ctrl.cancelDownload(wid)}
            onTrackCollection={ctrl.trackCollection}
            onOpenSourcesSettings={() => {
              setSettingsSection('sources');
              setDestination('settings');
            }}
            onOpenExternal={(url) => setExternalUrl(url)}
            onNotify={(msg) => ctrl.notify(msg)}
          />
        )}

        {ctrl.snapshot && destination === 'settings' && (
          <SettingsView
            config={ctrl.snapshot.config}
            hostOs={ctrl.snapshot.hostOs}
            section={settingsSection}
            onSectionChange={setSettingsSection}
            steamCaps={ctrl.steamCaps}
            checkingSteamCaps={ctrl.checkingSteamCaps}
            busy={ctrl.busy}
            themePref={themePref}
            language={language}
            addons={ctrl.snapshot.addons}
            exclusions={ctrl.snapshot.filterExclusions}
            localFilterStatus={ctrl.localFilterStatus}
            filterStatusBusy={ctrl.filterStatusBusy}
            filterEvaluationLog={ctrl.filterEvaluationLog}
            onSaveConfig={ctrl.saveConfig}
            onDetectPath={ctrl.detectGamePath}
            onOpenInFileManager={handleOpenInFileManager}
            onRefreshSteamCaps={() => void ctrl.refreshSteamCapabilities()}
            onChangeTheme={handleChangeTheme}
            onChangeLanguage={setAppLanguage}
            onNotify={(msg, tone) => ctrl.notify(msg, { tone })}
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
            onSelectAddon={(addon) => setDetailAddonId(addon.id)}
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

      <AddonDetailSheet
        addon={activeDetailAddon}
        addons={addons}
        liveDownloads={ctrl.liveDownloads}
        namePreference={ctrl.snapshot?.config.addonNamePreference ?? 'workshop_title'}
        useIdiomaticWeaponNames={ctrl.snapshot?.config.useIdiomaticWeaponNames ?? true}
        bundles={bundles}
        folders={folders}
        folderBadge={activeDetailFolderBadge}
        loadPriority={ctrl.snapshot?.loadPriority}
        busy={ctrl.busy}
        onClose={() => setDetailAddonId(null)}
        onToggle={handleToggleSingle}
        onMove={handleMoveSingle}
        onRename={(addon) => setSingleRenameAddon(addon)}
        onDelete={(addon) => setDeleteTargets([addon])}
        onDownload={(wid, title) => void ctrl.downloadWorkshopItem(wid, title)}
        onUpdate={(wid, title) => void ctrl.updateWorkshopItem(wid, title)}
        onCheckDependencies={ctrl.checkWorkshopDependencies}
        onSelectAddon={(addon) => setDetailAddonId(addon.id)}
        onSelectContentTag={handleFilterByContentTag}
        onMoveToFolder={(addon) => setMoveToFolderIds([addon.id])}
        onRemoveFromFolder={(addonId) => void ctrl.moveAddonsToFolder([addonId], null)}
        onSaveLoadOrder={handleSaveLoadOrder}
        onOpenLoadPriority={openLoadPriority}
        onOpenExternal={(url) => setExternalUrl(url)}
        onOpenInFileManager={handleOpenInFileManager}
        onCopy={(text) => void handleCopy(text)}
      />

      <TaskCenterSheet
        open={tasksOpen}
        tab={tasksTab}
        onTabChange={setTasksTab}
        onClose={() => setTasksOpen(false)}
        addons={addons}
        namePreference={ctrl.snapshot?.config.addonNamePreference ?? 'workshop_title'}
        tasks={ctrl.snapshot?.tasks ?? []}
        liveDownloads={ctrl.liveDownloads}
        missingDependencyPrompts={ctrl.missingDependencyPrompts}
        syncReport={ctrl.syncReport}
        syncing={ctrl.syncing}
        busy={ctrl.busy}
        onSync={() => void handleSyncAndNotify()}
        onCancelDownload={(wid) => void ctrl.cancelDownload(wid)}
        onClearTask={ctrl.clearTask}
        onClearFinishedTasks={ctrl.clearFinishedTasks}
        onDownloadItem={(wid, title) => void ctrl.downloadWorkshopItem(wid, title)}
        onDownloadMissingDependencies={ctrl.downloadMissingDependencies}
        onIgnoreMissingDependencies={ctrl.ignoreMissingDependencies}
        onUpdateItem={(wid, title) => void ctrl.updateWorkshopItem(wid, title)}
        onSafeDeleteObsolete={(wid) => void ctrl.safeDeleteObsoleteDependency(wid, true, false)}
      />

      <SingleRenameDialog
        key={`single-rename:${singleRenameAddon?.id ?? 'closed'}`}
        addon={singleRenameAddon}
        namePreference={ctrl.snapshot?.config.addonNamePreference ?? 'workshop_title'}
        busy={ctrl.busy}
        onClose={() => setSingleRenameAddon(null)}
        onConfirm={async (addonId, fileName) => {
          const report = await ctrl.applyRenames([[addonId, fileName]]);
          if (report && !summarizeBatchReport(report).hasIssue) {
            setSingleRenameAddon(null);
          }
        }}
      />

      {ctrl.snapshot && (
        <BatchRenameDialog
          key={`batch-rename:${batchRenameIds ? batchRenameIds.join(',') : 'closed'}`}
          open={batchRenameIds !== null}
          addonIds={batchRenameIds ?? []}
          initialRules={ctrl.snapshot.config.renameRules}
          hostOs={ctrl.snapshot.hostOs}
          busy={ctrl.busy}
          onPreview={ctrl.previewRename}
          onClose={() => setBatchRenameIds(null)}
          onConfirm={async (rules, renames) => {
            if (
              ctrl.snapshot &&
              JSON.stringify(rules) !== JSON.stringify(ctrl.snapshot.config.renameRules)
            ) {
              const saved = await ctrl.saveConfig(
                { ...ctrl.snapshot.config, renameRules: rules },
                false,
              );
              if (!saved) return;
            }
            const report = await ctrl.applyRenames(renames);
            if (report && !summarizeBatchReport(report).hasIssue) {
              setBatchRenameIds(null);
            }
          }}
        />
      )}

      <DeleteDialog
        key={`delete:${deleteTargets.map((item) => item.id).join(',') || 'closed'}`}
        addons={deleteTargets}
        namePreference={ctrl.snapshot?.config.addonNamePreference ?? 'workshop_title'}
        busy={ctrl.busy}
        onClose={() => setDeleteTargets([])}
        onConfirm={async (ids, deleteDiskFile, purgeKnownRecord) => {
          const report = await ctrl.deleteAddons(ids, deleteDiskFile, purgeKnownRecord);
          if (report) {
            const failedIds = new Set(
              report.items
                .filter((i) => i.status === 'failed' || i.status === 'not_attempted')
                .map((i) => i.addonId),
            );
            if (
              detailAddonId &&
              ids.includes(detailAddonId) &&
              purgeKnownRecord &&
              !failedIds.has(detailAddonId)
            ) {
              setDetailAddonId(null);
            }
            if (!summarizeBatchReport(report).hasIssue) {
              setDeleteTargets([]);
            } else {
              setDeleteTargets((prev) => prev.filter((item) => failedIds.has(item.id)));
            }
          }
        }}
      />

      <BatchReportDialog
        payload={ctrl.batchReport}
        addonsById={addonsById}
        namePreference={ctrl.snapshot?.config.addonNamePreference ?? 'workshop_title'}
        onClose={() => ctrl.setBatchReport(null)}
        onRescan={ctrl.scan}
      />

      <FolderDialog
        key={`folder:${folderDialogState.open ? (folderDialogState.initial?.id ?? `new-${folderDialogState.defaultParentId ?? 'root'}-${folderDialogState.preselectedAddonIds?.join(',') ?? ''}`) : 'closed'}`}
        open={folderDialogState.open}
        initial={folderDialogState.initial}
        defaultParentId={folderDialogState.defaultParentId}
        folders={folders}
        preselectedAddonIds={folderDialogState.preselectedAddonIds}
        addons={addons}
        bundles={bundles}
        namePreference={ctrl.snapshot?.config.addonNamePreference ?? 'workshop_title'}
        busy={ctrl.busy}
        onClose={() =>
          setFolderDialogState({ open: false, initial: null, defaultParentId: null })
        }
        onSave={async (request, initialAddonIds) => {
          const saved = await ctrl.saveFolder(request, initialAddonIds);
          if (saved) {
            setFolderDialogState({ open: false, initial: null, defaultParentId: null });
          }
        }}
      />

      <ManageFolderMembersDialog
        key={`folder-members:${manageMembersFolder?.id ?? 'closed'}`}
        folder={
          manageMembersFolder
            ? (folders.find((f) => f.id === manageMembersFolder.id) ?? manageMembersFolder)
            : null
        }
        folders={folders}
        addons={addons}
        bundles={bundles}
        namePreference={ctrl.snapshot?.config.addonNamePreference ?? 'workshop_title'}
        busy={ctrl.busy}
        onClose={() => setManageMembersFolder(null)}
        onSave={async (folderId, addonIds) => {
          const updated = await ctrl.setFolderAddons(folderId, addonIds);
          if (updated) setManageMembersFolder(null);
        }}
      />

      <DeleteFolderDialog
        key={`delete-folder:${deleteFolderTarget?.id ?? 'closed'}`}
        folder={deleteFolderTarget}
        hasSubfolders={
          deleteFolderTarget
            ? folders.some((f) => f.parentId === deleteFolderTarget.id)
            : false
        }
        hasAddons={Boolean(deleteFolderTarget && deleteFolderTarget.addonIds.length > 0)}
        busy={ctrl.busy}
        onClose={() => setDeleteFolderTarget(null)}
        onConfirm={async (folderId, policy) => {
          const ok = await ctrl.deleteFolder(folderId, policy);
          if (ok) setDeleteFolderTarget(null);
        }}
      />

      <ManualBundleDialog
        key={`manual-bundle:${bundleDialogIds ? bundleDialogIds.join(',') || 'new' : 'closed'}`}
        open={bundleDialogIds !== null}
        preselectedIds={bundleDialogIds ?? undefined}
        addons={addons}
        namePreference={ctrl.snapshot?.config.addonNamePreference ?? 'workshop_title'}
        busy={ctrl.busy}
        onClose={() => setBundleDialogIds(null)}
        onCreate={async (name, memberIds) => {
          const ok = await ctrl.createManualBundle(name, memberIds);
          if (ok) setBundleDialogIds(null);
        }}
      />

      <TrackCollectionDialog
        key={`track-collection:${trackDialogOpen ? 'open' : 'closed'}`}
        open={trackDialogOpen}
        busy={ctrl.busy}
        onClose={() => setTrackDialogOpen(false)}
        onTrack={async (collectionId, autoSync) => {
          const record = await ctrl.trackCollection(collectionId, autoSync);
          if (record) setTrackDialogOpen(false);
        }}
      />

      <ProfileDialog
        key={`profile:${profileDialogState.open ? (profileDialogState.initial?.id ?? 'new') : 'closed'}`}
        open={profileDialogState.open}
        initial={profileDialogState.initial}
        addons={addons}
        bundles={bundles}
        folders={folders}
        namePreference={ctrl.snapshot?.config.addonNamePreference ?? 'workshop_title'}
        busy={ctrl.busy}
        onClose={() => setProfileDialogState({ open: false, initial: null })}
        onSave={async (profile) => {
          const ok = await ctrl.saveProfile(profile);
          if (ok) setProfileDialogState({ open: false, initial: null });
        }}
      />

      <MoveToFolderDialog
        addonIds={moveToFolderIds}
        folders={folders}
        addons={addons}
        bundles={bundles}
        busy={ctrl.busy}
        onClose={() => setMoveToFolderIds([])}
        onCreateNewFolder={(ids) => {
          setMoveToFolderIds([]);
          setFolderDialogState({
            open: true,
            initial: null,
            defaultParentId: null,
            preselectedAddonIds: ids,
          });
        }}
        onMove={async (ids, targetFolderId) => {
          const ok = await ctrl.moveAddonsToFolder(ids, targetFolderId);
          if (ok) setMoveToFolderIds([]);
        }}
      />

      <WorkshopToggleDialog
        target={workshopToggleTarget}
        namePreference={ctrl.snapshot?.config.addonNamePreference ?? 'workshop_title'}
        busy={ctrl.busy}
        onClose={() => setWorkshopToggleTarget(null)}
        onMoveThenToggle={async (addon, enabled) => {
          setWorkshopToggleTarget(null);
          const moved = await ctrl.moveAddons([addon.id], 'loading');
          const moveEntry = moved?.items.find((i) => i.addonId === addon.id);
          if (moveEntry && (moveEntry.status === 'applied' || moveEntry.status === 'unchanged')) {
            const ruleFolderId = findRuleEnforcingFolderId(
              addon.id,
              folders,
              cohesiveAddonFolder,
            );
            if (ruleFolderId) {
              await ctrl.toggleAddonsInFolder(ruleFolderId, [addon.id], enabled);
            } else {
              await ctrl.toggleAddons([addon.id], enabled, false);
            }
          }
        }}
        onToggleDirectly={async (addon, enabled) => {
          setWorkshopToggleTarget(null);
          await ctrl.toggleAddons([addon.id], enabled, true);
        }}
      />

      <ExternalLinkDialog
        key={`ext-link:${externalUrl ?? 'closed'}`}
        url={externalUrl}
        onOpen={ctrl.openExternalUrl}
        onClose={() => setExternalUrl(null)}
      />

        <div className="md-toast-stack">
          <PersistentToast
            open={ctrl.hotplugReloadToastOpen}
            icon={<RefreshCw size={16} />}
            message={t('priority.toastHotplugConnectedReloadPrompt')}
            actions={[
              {
                label: t('priority.reloadAddons'),
                variant: 'primary',
                disabled: ctrl.gameBusy,
                onClick: () => {
                  void ctrl.syncGameHotplug(true);
                },
              },
              {
                label: t('priority.reloadLater'),
                variant: 'subtle',
                onClick: ctrl.dismissHotplugReloadToast,
              },
            ]}
            onClose={ctrl.dismissHotplugReloadToast}
          />
          <PersistentToast
            open={ctrl.missingDepsToastOpen}
            icon={<AlertTriangle size={16} />}
            message={missingDepsToastMessage}
            actions={[
              {
                label: t('toast.chooseInTasks'),
                variant: 'primary',
                onClick: () => {
                  setTasksTab('queue');
                  setTasksOpen(true);
                  ctrl.dismissMissingDepsToast();
                },
              },
              {
                label: t('toast.downloadAll'),
                variant: 'primary',
                onClick: () => {
                  ctrl.downloadMissingDependencies(
                    uniqueMissingDeps.map((dep) => {
                      const depLocal = addonsByWid.get(dep.workshopId);
                      const redacted = isLinkedWorkshopTitleRedacted(
                        dep.workshopId,
                        depLocal,
                        dep.title,
                        filterContextValue,
                      );
                      return {
                        workshopId: dep.workshopId,
                        title: redacted ? undefined : dep.title,
                      };
                    }),
                  );
                },
              },
              {
                label: t('toast.ignoreDeps'),
                variant: 'subtle',
                onClick: () => ctrl.ignoreMissingDependencies(),
              },
            ]}
            onClose={ctrl.dismissMissingDepsToast}
          />
          <Snackbar item={ctrl.snackbar} onClose={ctrl.dismissSnackbar} />
        </div>
        <TooltipHost />
      </div>
    </ContentFilterContext.Provider>
  );
}

export default App;
