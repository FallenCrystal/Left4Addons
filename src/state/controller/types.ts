import type { useTranslation } from 'react-i18next';
import * as ipc from '../../api/ipc';
import type {
  AddonBatchReport,
  AddonDirType,
  AddonFolder,
  AddonId,
  AddonSummary,
  AppConfig,
  BundleRecord,
  CoreEvent,
  DashboardSnapshot,
  DependencyCheckResult,
  FilterEvaluationBatchResponse,
  FilterEvaluationTarget,
  FolderDeletePolicy,
  FolderToggleReport,
  GameInstanceStatus,
  HotplugSyncReport,
  LaunchGameRequest,
  LoadoutProfile,
  LocalFilterStatus,
  ProfileApplyReport,
  ReconcileAction,
  ReconcileBatchItem,
  ReconcileBatchReport,
  RenamePreviewItem,
  RenameRuleConfig,
  SaveFolderRequest,
  SearchQuery,
  SearchResponse,
  SteamCapabilities,
  SyncReport,
  TrackedCollectionRecord,
  UpsertFilterExclusionRequest,
  WorkshopDependency,
  WorkshopItemRecord,
} from '../../api/ipc';
import { previewEngine } from '../../api/previewStore';

export type TranslateFn = ReturnType<typeof useTranslation>['t'];

export interface LiveDownloadState {
  requestId: number;
  taskId: string;
  workshopId: string;
  title?: string;
  downloaded: number;
  total?: number;
  percent: number;
  speedBps: number;
  hasProgress: boolean;
  cancelling: boolean;
  updatedAt: number;
}

export interface MissingDependencyPrompt {
  parentWorkshopId: string;
  parentTitle?: string;
  dependencies: WorkshopDependency[];
  detectedAt: number;
}

export interface DownloadSpeedTracker {
  latestDownloaded: number;
  lastSampleBytes: number;
  lastSampleAt: number;
  lastEventAt: number;
  backendSpeed: boolean;
}

export interface SnackbarItem {
  id: number;
  message: string;
  tone?: 'default' | 'error';
  actionLabel?: string;
  onAction?: () => void;
}

export interface NotifyOptions {
  tone?: 'default' | 'error';
  actionLabel?: string;
  onAction?: () => void;
}

export type NotifyFn = (message: string, options?: NotifyOptions) => number | void;

export interface BatchDialogPayload {
  batch: AddonBatchReport;
  profileSummary?: {
    enabledCount: number;
    disabledCount: number;
    skippedWorkshopOnly: string[];
    missingAddons: string[];
  };
}

export interface DesktopClient {
  getDashboardSnapshot: () => Promise<DashboardSnapshot>;
  scanWorkspace: () => Promise<DashboardSnapshot>;
  saveConfig: (config: AppConfig) => Promise<AppConfig>;
  detectGameAddonsPath: () => Promise<string | null>;
  getSteamCapabilities: () => Promise<SteamCapabilities>;
  syncWorkshop: () => Promise<SyncReport>;
  searchWorkshop: (query: SearchQuery) => Promise<SearchResponse>;
  fetchWorkshopItem: (workshopId: string) => Promise<WorkshopItemRecord>;
  checkWorkshopDependencies: (workshopId: string) => Promise<DependencyCheckResult>;
  getSubscribedWorkshopIds: () => Promise<string[]>;
  downloadWorkshopItem: (workshopId: string, titleHint?: string) => Promise<AddonSummary>;
  updateWorkshopItem: (workshopId: string, titleHint?: string) => Promise<AddonSummary>;
  cancelDownload: (workshopId: string) => Promise<boolean>;
  clearTask: (taskId: string) => Promise<boolean>;
  clearFinishedTasks: () => Promise<number>;
  resolveReconcileIssue: (
    issueId: string,
    action: ReconcileAction,
  ) => Promise<DashboardSnapshot>;
  resolveReconcileIssuesBatch: (
    items: ReconcileBatchItem[],
  ) => Promise<ReconcileBatchReport>;
  moveAddons: (addonIds: string[], targetDirType: AddonDirType) => Promise<AddonBatchReport>;
  toggleAddons: (
    addonIds: string[],
    enabled: boolean,
    allowWorkshopDir?: boolean,
  ) => Promise<AddonBatchReport>;
  previewRename: (rules: RenameRuleConfig, addonIds?: string[]) => Promise<RenamePreviewItem[]>;
  applyRenames: (renames: [string, string][]) => Promise<AddonBatchReport>;
  deleteAddons: (
    addonIds: string[],
    deleteDiskFile: boolean,
    purgeKnownRecord: boolean,
  ) => Promise<AddonBatchReport>;
  safeDeleteObsoleteDependency: (
    workshopId: string,
    deleteDiskFile: boolean,
    purgeKnownRecord: boolean,
  ) => Promise<AddonBatchReport>;
  rebuildBundles: () => Promise<BundleRecord[]>;
  createManualBundle: (name: string, memberAddonIds: string[]) => Promise<BundleRecord>;
  deleteBundle: (bundleId: string) => Promise<void>;
  setBundleLocked: (bundleId: string, locked: boolean) => Promise<void>;
  trackCollection: (collectionId: string, autoSync: boolean) => Promise<TrackedCollectionRecord>;
  untrackCollection: (collectionId: string) => Promise<void>;
  saveFolder: (request: SaveFolderRequest) => Promise<AddonFolder>;
  moveFolder: (
    folderId: string,
    parentId?: string | null,
    sortOrder?: number | null,
  ) => Promise<AddonFolder>;
  deleteFolder: (folderId: string, policy?: FolderDeletePolicy) => Promise<void>;
  moveAddonsToFolder: (addonIds: string[], folderId?: string | null) => Promise<void>;
  setFolderAddons: (folderId: string, addonIds: string[]) => Promise<AddonFolder>;
  toggleFolder: (folderId: string, enabled: boolean) => Promise<FolderToggleReport>;
  toggleAddonsInFolder: (
    folderId: string,
    addonIds: string[],
    enabled: boolean,
  ) => Promise<FolderToggleReport>;
  rollRandomFolder: (folderId: string) => Promise<FolderToggleReport>;
  importCollectionToFolder: (
    collectionId: string,
    parentId?: string | null,
  ) => Promise<AddonFolder>;
  saveProfile: (profile: LoadoutProfile) => Promise<LoadoutProfile>;
  deleteProfile: (profileId: string) => Promise<void>;
  applyProfile: (profileId: string) => Promise<ProfileApplyReport>;
  searchByMapCode: (query: string) => Promise<AddonSummary[]>;
  openExternalUrl: (url: string) => Promise<void>;
  openInFileManager: (path: string) => Promise<void>;
  getLocalFilterStatus: () => Promise<LocalFilterStatus>;
  testLocalFilterCommand: (
    command: string,
    workingDir?: string | null,
  ) => Promise<LocalFilterStatus>;
  startLocalFilterService: () => Promise<LocalFilterStatus>;
  stopLocalFilterService: () => Promise<LocalFilterStatus>;
  evaluateFilterItems: (
    targets: FilterEvaluationTarget[],
    automatic?: boolean,
  ) => Promise<FilterEvaluationBatchResponse>;
  clearFilterCache: () => Promise<ipc.FilterCacheClearResult>;
  upsertFilterExclusion: (request: UpsertFilterExclusionRequest) => Promise<DashboardSnapshot>;
  deleteFilterExclusion: (addonId: AddonId) => Promise<DashboardSnapshot>;
  getGameInstanceStatus: () => Promise<GameInstanceStatus>;
  launchGame: (request?: LaunchGameRequest) => Promise<GameInstanceStatus>;
  attachGameHook: () => Promise<GameInstanceStatus>;
  detachGameHook: () => Promise<GameInstanceStatus>;
  syncGameHotplug: (forceFullReload?: boolean) => Promise<HotplugSyncReport>;
  subscribeCoreEvents: (handler: (ev: CoreEvent) => void) => Promise<() => void>;
}

export function getClient(tauri: boolean): DesktopClient {
  if (tauri) {
    return {
      getDashboardSnapshot: ipc.getDashboardSnapshot,
      scanWorkspace: ipc.scanWorkspace,
      saveConfig: ipc.saveConfig,
      detectGameAddonsPath: ipc.detectGameAddonsPath,
      getSteamCapabilities: ipc.getSteamCapabilities,
      syncWorkshop: ipc.syncWorkshop,
      searchWorkshop: ipc.searchWorkshop,
      fetchWorkshopItem: ipc.fetchWorkshopItem,
      checkWorkshopDependencies: ipc.checkWorkshopDependencies,
      getSubscribedWorkshopIds: ipc.getSubscribedWorkshopIds,
      downloadWorkshopItem: ipc.downloadWorkshopItem,
      updateWorkshopItem: ipc.updateWorkshopItem,
      cancelDownload: ipc.cancelDownload,
      clearTask: ipc.clearTask,
      clearFinishedTasks: ipc.clearFinishedTasks,
      resolveReconcileIssue: ipc.resolveReconcileIssue,
      resolveReconcileIssuesBatch: ipc.resolveReconcileIssuesBatch,
      moveAddons: ipc.moveAddons,
      toggleAddons: ipc.toggleAddons,
      previewRename: ipc.previewRename,
      applyRenames: ipc.applyRenames,
      deleteAddons: ipc.deleteAddons,
      safeDeleteObsoleteDependency: ipc.safeDeleteObsoleteDependency,
      rebuildBundles: ipc.rebuildBundles,
      createManualBundle: ipc.createManualBundle,
      deleteBundle: ipc.deleteBundle,
      setBundleLocked: ipc.setBundleLocked,
      trackCollection: ipc.trackCollection,
      untrackCollection: ipc.untrackCollection,
      saveFolder: ipc.saveFolder,
      moveFolder: ipc.moveFolder,
      deleteFolder: ipc.deleteFolder,
      moveAddonsToFolder: ipc.moveAddonsToFolder,
      setFolderAddons: ipc.setFolderAddons,
      toggleFolder: ipc.toggleFolder,
      toggleAddonsInFolder: ipc.toggleAddonsInFolder,
      rollRandomFolder: ipc.rollRandomFolder,
      importCollectionToFolder: ipc.importCollectionToFolder,
      saveProfile: ipc.saveProfile,
      deleteProfile: ipc.deleteProfile,
      applyProfile: ipc.applyProfile,
      searchByMapCode: ipc.searchByMapCode,
      openExternalUrl: ipc.openExternalUrl,
      openInFileManager: ipc.openInFileManager,
      getLocalFilterStatus: ipc.getLocalFilterStatus,
      testLocalFilterCommand: ipc.testLocalFilterCommand,
      startLocalFilterService: ipc.startLocalFilterService,
      stopLocalFilterService: ipc.stopLocalFilterService,
      evaluateFilterItems: ipc.evaluateFilterItems,
      clearFilterCache: ipc.clearFilterCache,
      upsertFilterExclusion: ipc.upsertFilterExclusion,
      deleteFilterExclusion: ipc.deleteFilterExclusion,
      getGameInstanceStatus: ipc.getGameInstanceStatus,
      launchGame: ipc.launchGame,
      attachGameHook: ipc.attachGameHook,
      detachGameHook: ipc.detachGameHook,
      syncGameHotplug: ipc.syncGameHotplug,
      subscribeCoreEvents: ipc.subscribeCoreEvents,
    };
  }
  return {
    getDashboardSnapshot: () => previewEngine.getDashboardSnapshot(),
    scanWorkspace: () => previewEngine.scanWorkspace(),
    saveConfig: (c) => previewEngine.saveConfig(c),
    detectGameAddonsPath: () => previewEngine.detectGameAddonsPath(),
    getSteamCapabilities: () => previewEngine.getSteamCapabilities(),
    syncWorkshop: () => previewEngine.syncWorkshop(),
    searchWorkshop: (q) => previewEngine.searchWorkshop(q),
    fetchWorkshopItem: (id) => previewEngine.fetchWorkshopItem(id),
    checkWorkshopDependencies: (id) => previewEngine.checkWorkshopDependencies(id),
    getSubscribedWorkshopIds: () => previewEngine.getSubscribedWorkshopIds(),
    downloadWorkshopItem: (id, titleHint) => previewEngine.downloadWorkshopItem(id, titleHint),
    updateWorkshopItem: (id, titleHint) => previewEngine.updateWorkshopItem(id, titleHint),
    cancelDownload: (id) => previewEngine.cancelDownload(id),
    clearTask: (id) => previewEngine.clearTask(id),
    clearFinishedTasks: () => previewEngine.clearFinishedTasks(),
    resolveReconcileIssue: (id, act) => previewEngine.resolveReconcileIssue(id, act),
    resolveReconcileIssuesBatch: (items) => previewEngine.resolveReconcileIssuesBatch(items),
    moveAddons: (ids, dir) => previewEngine.moveAddons(ids, dir),
    toggleAddons: (ids, en, allow) => previewEngine.toggleAddons(ids, en, allow),
    previewRename: (rules, ids) => previewEngine.previewRename(rules, ids),
    applyRenames: (r) => previewEngine.applyRenames(r),
    deleteAddons: (ids, d, p) => previewEngine.deleteAddons(ids, d, p),
    safeDeleteObsoleteDependency: (wid, d, p) =>
      previewEngine.safeDeleteObsoleteDependency(wid, d, p),
    rebuildBundles: () => previewEngine.rebuildBundles(),
    createManualBundle: (n, m) => previewEngine.createManualBundle(n, m),
    deleteBundle: (id) => previewEngine.deleteBundle(id),
    setBundleLocked: (id, l) => previewEngine.setBundleLocked(id, l),
    trackCollection: (id, a) => previewEngine.trackCollection(id, a),
    untrackCollection: (id) => previewEngine.untrackCollection(id),
    saveFolder: (req) => previewEngine.saveFolder(req),
    moveFolder: (id, p, o) => previewEngine.moveFolder(id, p, o),
    deleteFolder: (id, policy) => previewEngine.deleteFolder(id, policy),
    moveAddonsToFolder: (ids, fid) => previewEngine.moveAddonsToFolder(ids, fid),
    setFolderAddons: (fid, ids) => previewEngine.setFolderAddons(fid, ids),
    toggleFolder: (fid, en) => previewEngine.toggleFolder(fid, en),
    toggleAddonsInFolder: (fid, ids, en) => previewEngine.toggleAddonsInFolder(fid, ids, en),
    rollRandomFolder: (fid) => previewEngine.rollRandomFolder(fid),
    importCollectionToFolder: (cid, pid) => previewEngine.importCollectionToFolder(cid, pid),
    saveProfile: (p) => previewEngine.saveProfile(p),
    deleteProfile: (id) => previewEngine.deleteProfile(id),
    applyProfile: (id) => previewEngine.applyProfile(id),
    searchByMapCode: (q) => previewEngine.searchByMapCode(q),
    openExternalUrl: (u) => previewEngine.openExternalUrl(u),
    openInFileManager: (p) => previewEngine.openInFileManager(p),
    getLocalFilterStatus: () => previewEngine.getLocalFilterStatus(),
    testLocalFilterCommand: (cmd, cwd) => previewEngine.testLocalFilterCommand(cmd, cwd),
    startLocalFilterService: () => previewEngine.startLocalFilterService(),
    stopLocalFilterService: () => previewEngine.stopLocalFilterService(),
    evaluateFilterItems: (targets, automatic) => previewEngine.evaluateFilterItems(targets, automatic),
    clearFilterCache: () => previewEngine.clearFilterCache(),
    upsertFilterExclusion: (req) => previewEngine.upsertFilterExclusion(req),
    deleteFilterExclusion: (id) => previewEngine.deleteFilterExclusion(id),
    getGameInstanceStatus: () => previewEngine.getGameInstanceStatus(),
    launchGame: (req) => previewEngine.launchGame(req),
    attachGameHook: () => previewEngine.attachGameHook(),
    detachGameHook: () => previewEngine.detachGameHook(),
    syncGameHotplug: (force) => previewEngine.syncGameHotplug(force),
    subscribeCoreEvents: async (h) => previewEngine.subscribe(h),
  };
}
