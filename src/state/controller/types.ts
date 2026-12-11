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
    return ipc satisfies DesktopClient;
  }
  return new Proxy({} as DesktopClient, {
    get(_target, prop: string) {
      if (prop === 'subscribeCoreEvents') {
        return async (handler: (ev: CoreEvent) => void) => previewEngine.subscribe(handler);
      }
      const fn = Reflect.get(previewEngine, prop);
      return typeof fn === 'function' ? fn.bind(previewEngine) : fn;
    },
  });
}
