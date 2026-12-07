import type {
  AddonBatchReport,
  AddonDirType,
  AddonId,
  AddonSummary,
  AppConfig,
  BundleRecord,
  CoreEvent,
  DashboardSnapshot,
  DependencyCheckResult,
  DeployLocalFilterRequest,
  FilterCacheClearResult,
  FilterEvaluationBatchResponse,
  FilterEvaluationTarget,
  FilterTokenStatus,
  GameInstanceStatus,
  HotplugSyncReport,
  LaunchGameRequest,
  LoadoutProfile,
  LocalFilterDeploymentStatus,
  ProfileApplyReport,
  ReconcileAction,
  ReconcileBatchItem,
  ReconcileBatchReport,
  RenamePreviewItem,
  RenameRuleConfig,
  SearchQuery,
  SearchResponse,
  SteamCapabilities,
  SyncReport,
  TrackedCollectionRecord,
  UpsertFilterExclusionRequest,
  UserGroup,
  WorkshopItemRecord,
} from './ipc';
import { IpcError } from './ipc';
import { computeFilterPolicySignature } from '../utils/contentFilter';
import {
  deletePreviewFilterExclusion,
  PreviewFilterRuntime,
  reconcilePreviewExclusions,
  upsertPreviewFilterExclusion,
} from './preview/filter';
import { createInitialSnapshot } from './preview/fixtures';
import { PreviewGameRuntime, type PreviewSimulatedGameOptions } from './preview/game';
import {
  applyPreviewProfile,
  applyPreviewRenames,
  buildPreviewRenames,
  createPreviewManualBundle,
  deletePreviewAddons,
  movePreviewAddons,
  resolvePreviewReconcileIssue,
  resolvePreviewReconcileIssuesBatch,
  safeDeletePreviewObsoleteDependency,
  togglePreviewAddons,
  trackPreviewCollection,
} from './preview/operations';
import type { PreviewDownloadToken } from './preview/workshop';
import {
  checkPreviewWorkshopDependencies,
  fetchPreviewWorkshopItem,
  getPreviewSubscribedWorkshopIds,
  runPreviewTransfer,
  searchPreviewWorkshop,
  syncPreviewWorkshop,
} from './preview/workshop';

class PreviewEngine {
  private state: DashboardSnapshot = createInitialSnapshot();
  private listeners = new Set<(event: CoreEvent) => void>();
  private activeDownloads = new Map<string, PreviewDownloadToken>();
  private filterRuntime = new PreviewFilterRuntime();
  private gameRuntime = new PreviewGameRuntime();

  reset(): void {
    this.state = createInitialSnapshot();
    this.activeDownloads.clear();
    this.filterRuntime.reset();
    this.gameRuntime.reset();
  }

  private cloneSnapshot(): DashboardSnapshot {
    reconcilePreviewExclusions(this.state);
    this.state.filterPolicySignature = computeFilterPolicySignature(this.state.config.filter, {
      catalogServerUrl: this.state.config.catalogServerUrl,
      httpsOnly: this.state.config.httpsOnly,
    });
    this.state.cachedFilterVerdicts = this.filterRuntime.getCachedVerdictsForSnapshot(this.state);
    this.state.filterCacheGeneration = this.filterRuntime.cacheGeneration;
    return structuredClone(this.state);
  }

  private emit = (event: CoreEvent): void => {
    for (const listener of this.listeners) {
      listener(event);
    }
  };

  subscribe(handler: (event: CoreEvent) => void): () => void {
    this.listeners.add(handler);
    return () => {
      this.listeners.delete(handler);
    };
  }

  async getDashboardSnapshot(): Promise<DashboardSnapshot> {
    return this.cloneSnapshot();
  }

  async scanWorkspace(): Promise<DashboardSnapshot> {
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return this.cloneSnapshot();
  }

  async saveConfig(config: AppConfig): Promise<AppConfig> {
    this.state.config = structuredClone(config);
    this.gameRuntime.onConfigUpdated(this.state, this.emit);
    return structuredClone(this.state.config);
  }

  simulateGameProcess(options: PreviewSimulatedGameOptions | null): GameInstanceStatus {
    return this.gameRuntime.simulateProcess(this.state, options, this.emit);
  }

  setSteamLaunchOptions(args: string | null): void {
    this.gameRuntime.setSteamLaunchOptions(args);
  }

  async detectGameAddonsPath(): Promise<string | null> {
    return '/SteamLibrary/steamapps/common/Left 4 Dead 2/left4dead2/addons';
  }

  async getSteamCapabilities(): Promise<SteamCapabilities> {
    const disabled = this.state.config.disableSteamworksSdk;
    return {
      bridgeAvailable: !disabled,
      bridgeInitialized: !disabled,
      bridgeVersion: disabled ? null : '2.0.0-preview',
      currentUserSteamId: disabled ? null : '76561198000000001',
      lastError: disabled ? 'Disabled in config' : null,
    };
  }

  async syncWorkshop(): Promise<SyncReport> {
    return syncPreviewWorkshop(this.state, this.emit);
  }

  async searchWorkshop(query: SearchQuery): Promise<SearchResponse> {
    return searchPreviewWorkshop(query);
  }

  async fetchWorkshopItem(workshopId: string): Promise<WorkshopItemRecord> {
    return fetchPreviewWorkshopItem(workshopId);
  }

  async checkWorkshopDependencies(workshopId: string): Promise<DependencyCheckResult> {
    return checkPreviewWorkshopDependencies(this.state, this.emit, workshopId);
  }

  async getSubscribedWorkshopIds(): Promise<string[]> {
    return getPreviewSubscribedWorkshopIds(this.state);
  }

  async downloadWorkshopItem(workshopId: string, titleHint?: string): Promise<AddonSummary> {
    const summary = await runPreviewTransfer(
      this.state,
      this.activeDownloads,
      this.emit,
      workshopId,
      'install',
      titleHint,
    );
    this.gameRuntime.syncAfterAddonMutation(this.state, this.emit);
    return summary;
  }

  async updateWorkshopItem(workshopId: string, titleHint?: string): Promise<AddonSummary> {
    const existing = this.state.addons.find((a) => a.workshopId === workshopId);
    if (existing?.installState === 'installed') {
      this.gameRuntime.assertUnhookedMutationAllowed([existing.id]);
    }
    const summary = await runPreviewTransfer(
      this.state,
      this.activeDownloads,
      this.emit,
      workshopId,
      'update',
      titleHint,
    );
    this.gameRuntime.syncAfterAddonMutation(this.state, this.emit);
    return summary;
  }

  async cancelDownload(workshopId: string): Promise<boolean> {
    const active = this.activeDownloads.get(workshopId);
    if (!active) return false;
    active.cancelled = true;
    return true;
  }

  async clearTask(taskId: string): Promise<boolean> {
    const trimmed = taskId.trim();
    if (!trimmed) {
      throw new IpcError('invalid_input', 'Task ID cannot be empty');
    }
    const idx = this.state.tasks.findIndex((t) => t.id === trimmed);
    if (idx < 0) return false;
    const task = this.state.tasks[idx];
    if (task.status === 'queued' || task.status === 'running') {
      throw new IpcError('conflict', 'Cannot clear an active task');
    }
    this.state.tasks.splice(idx, 1);
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return true;
  }

  async clearFinishedTasks(): Promise<number> {
    const before = this.state.tasks.length;
    this.state.tasks = this.state.tasks.filter(
      (t) => t.status === 'queued' || t.status === 'running',
    );
    const removed = before - this.state.tasks.length;
    if (removed > 0) {
      this.emit({ type: 'snapshot_updated', externalChange: false });
    }
    return removed;
  }

  async resolveReconcileIssue(
    issueId: string,
    action: ReconcileAction,
  ): Promise<DashboardSnapshot> {
    if (action !== 'ignore' && action !== 'leave_in_workshop') {
      const issue = this.state.openIssues.find((i) => i.id === issueId);
      if (issue?.addonId) {
        this.gameRuntime.assertUnhookedMutationAllowed([issue.addonId]);
      }
    }
    const snapshot = resolvePreviewReconcileIssue(this.state, this.emit, issueId, action);
    this.gameRuntime.syncAfterAddonMutation(this.state, this.emit);
    return snapshot;
  }

  async resolveReconcileIssuesBatch(items: ReconcileBatchItem[]): Promise<ReconcileBatchReport> {
    const mutatingAddonIds: string[] = [];
    for (const item of items) {
      if (item.action === 'ignore' || item.action === 'leave_in_workshop') {
        continue;
      }
      const issue = this.state.openIssues.find((i) => i.id === item.issueId);
      if (issue?.addonId) {
        mutatingAddonIds.push(issue.addonId);
      }
    }
    if (mutatingAddonIds.length > 0) {
      this.gameRuntime.assertUnhookedMutationAllowed(mutatingAddonIds);
    }
    const report = resolvePreviewReconcileIssuesBatch(this.state, this.emit, items);
    this.gameRuntime.syncAfterAddonMutation(this.state, this.emit);
    return report;
  }

  async moveAddons(
    addonIds: string[],
    targetDirType: AddonDirType,
  ): Promise<AddonBatchReport> {
    this.gameRuntime.assertUnhookedMutationAllowed(addonIds);
    const report = movePreviewAddons(this.state, this.emit, addonIds, targetDirType);
    this.gameRuntime.syncAfterAddonMutation(this.state, this.emit);
    return report;
  }

  async toggleAddons(
    addonIds: string[],
    enabled: boolean,
    allowWorkshopDir = false,
  ): Promise<AddonBatchReport> {
    if (!enabled) {
      const toDisable = addonIds.filter(
        (id) => this.state.addons.find((a) => a.id === id)?.enabled,
      );
      this.gameRuntime.assertUnhookedMutationAllowed(toDisable, { includeDummyBypass: false });
    }
    const report = togglePreviewAddons(this.state, this.emit, addonIds, enabled, allowWorkshopDir);
    this.gameRuntime.syncAfterAddonMutation(this.state, this.emit);
    return report;
  }

  async previewRename(
    rules: RenameRuleConfig,
    addonIds: string[] = [],
  ): Promise<RenamePreviewItem[]> {
    return buildPreviewRenames(this.state, rules, addonIds);
  }

  async applyRenames(
    renames: [addonId: string, fileName: string][],
  ): Promise<AddonBatchReport> {
    this.gameRuntime.assertUnhookedMutationAllowed(
      renames.map(([addonId]) => addonId),
      { includeDummyBypass: false },
    );
    const report = applyPreviewRenames(this.state, this.emit, renames);
    this.gameRuntime.syncAfterAddonMutation(this.state, this.emit);
    return report;
  }

  async deleteAddons(
    addonIds: string[],
    deleteDiskFile: boolean,
    purgeKnownRecord: boolean,
  ): Promise<AddonBatchReport> {
    if (deleteDiskFile || purgeKnownRecord) {
      this.gameRuntime.assertUnhookedMutationAllowed(addonIds);
    }
    const report = deletePreviewAddons(
      this.state,
      this.emit,
      addonIds,
      deleteDiskFile,
      purgeKnownRecord,
    );
    this.gameRuntime.syncAfterAddonMutation(this.state, this.emit);
    return report;
  }

  async safeDeleteObsoleteDependency(
    workshopId: string,
    deleteDiskFile: boolean,
    purgeKnownRecord: boolean,
  ): Promise<AddonBatchReport> {
    const dep = this.state.addons.find((a) => a.workshopId === workshopId);
    if (dep && (deleteDiskFile || purgeKnownRecord)) {
      this.gameRuntime.assertUnhookedMutationAllowed([dep.id]);
    }
    const report = safeDeletePreviewObsoleteDependency(
      this.state,
      this.emit,
      workshopId,
      deleteDiskFile,
      purgeKnownRecord,
    );
    this.gameRuntime.syncAfterAddonMutation(this.state, this.emit);
    return report;
  }

  async rebuildBundles(): Promise<BundleRecord[]> {
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return structuredClone(this.state.bundles);
  }

  async createManualBundle(name: string, memberAddonIds: string[]): Promise<BundleRecord> {
    return createPreviewManualBundle(this.state, name, memberAddonIds);
  }

  async deleteBundle(bundleId: string): Promise<void> {
    this.state.bundles = this.state.bundles.filter((b) => b.id !== bundleId);
    this.emit({ type: 'snapshot_updated', externalChange: false });
  }

  async setBundleLocked(bundleId: string, locked: boolean): Promise<void> {
    const b = this.state.bundles.find((item) => item.id === bundleId);
    if (b) b.locked = locked;
  }

  async trackCollection(
    collectionId: string,
    autoSync: boolean,
  ): Promise<TrackedCollectionRecord> {
    return trackPreviewCollection(this.state, collectionId, autoSync);
  }

  async untrackCollection(collectionId: string): Promise<void> {
    this.state.collections = this.state.collections.filter(
      (c) => c.collectionId !== collectionId,
    );
  }

  async saveUserGroup(group: UserGroup): Promise<UserGroup> {
    const idx = this.state.userGroups.findIndex((g) => g.id === group.id);
    if (idx >= 0) this.state.userGroups[idx] = structuredClone(group);
    else this.state.userGroups.push(structuredClone(group));
    return structuredClone(group);
  }

  async deleteUserGroup(groupId: string): Promise<void> {
    this.state.userGroups = this.state.userGroups.filter((g) => g.id !== groupId);
  }

  async saveProfile(profile: LoadoutProfile): Promise<LoadoutProfile> {
    const idx = this.state.profiles.findIndex((p) => p.id === profile.id);
    if (idx >= 0) this.state.profiles[idx] = structuredClone(profile);
    else this.state.profiles.push(structuredClone(profile));
    return structuredClone(profile);
  }

  async deleteProfile(profileId: string): Promise<void> {
    this.state.profiles = this.state.profiles.filter((p) => p.id !== profileId);
  }

  async applyProfile(profileId: string): Promise<ProfileApplyReport> {
    const profile = this.state.profiles.find((p) => p.id === profileId);
    if (profile) {
      const desired = new Set(profile.enabledAddonIds);
      const toDisable = this.state.addons
        .filter(
          (a) =>
            a.installState === 'installed' &&
            a.primaryDir === 'loading' &&
            a.enabled &&
            !desired.has(a.id),
        )
        .map((a) => a.id);
      this.gameRuntime.assertUnhookedMutationAllowed(toDisable, { includeDummyBypass: false });
    }
    const report = applyPreviewProfile(this.state, this.emit, profileId);
    this.gameRuntime.syncAfterAddonMutation(this.state, this.emit);
    return report;
  }

  async searchByMapCode(query: string): Promise<AddonSummary[]> {
    const needle = query.trim().toLowerCase();
    if (!needle) return [];
    return structuredClone(
      this.state.addons.filter((a) =>
        a.maps.some(
          (m) => m.code.toLowerCase().includes(needle) || m.name.toLowerCase().includes(needle),
        ),
      ),
    );
  }

  async readCachedImage(_cacheKey: string): Promise<number[]> {
    throw new IpcError('not_found', 'Preview mode has no local disk image cache');
  }

  async openExternalUrl(url: string): Promise<void> {
    if (typeof window !== 'undefined') {
      window.open(url, '_blank', 'noopener,noreferrer');
    }
  }

  async openInFileManager(_path: string): Promise<void> {
    // Preview mode has no local file manager.
  }

  async getLocalFilterStatus(): Promise<LocalFilterDeploymentStatus> {
    return this.filterRuntime.getStatus();
  }

  async checkLocalFilterUpdates(): Promise<LocalFilterDeploymentStatus> {
    return this.filterRuntime.checkUpdates(this.emit);
  }

  async deployLocalFilter(
    request: DeployLocalFilterRequest,
  ): Promise<LocalFilterDeploymentStatus> {
    const status = this.filterRuntime.deploy(request, this.emit);
    const trimmedRepo = request.repoUrl?.trim();
    if (trimmedRepo && this.state.config.filter.repoUrl !== trimmedRepo) {
      this.state.config.filter.repoUrl = trimmedRepo;
    }
    if (this.state.config.filter.trackLatest !== request.trackLatest) {
      this.state.config.filter.trackLatest = request.trackLatest;
    }
    const nextPinned = request.trackLatest ? null : (request.targetCommit?.trim() || null);
    if ((this.state.config.filter.pinnedCommit ?? null) !== nextPinned) {
      this.state.config.filter.pinnedCommit = nextPinned;
    }
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return status;
  }

  async startLocalFilterService(): Promise<LocalFilterDeploymentStatus> {
    return this.filterRuntime.startService(this.emit);
  }

  async stopLocalFilterService(): Promise<LocalFilterDeploymentStatus> {
    return this.filterRuntime.stopService(this.emit);
  }

  async getFilterTokenStatus(): Promise<FilterTokenStatus> {
    return this.filterRuntime.getTokenStatus(this.state.config.filter);
  }

  async setFilterLlmToken(token: string | null): Promise<FilterTokenStatus> {
    return this.filterRuntime.setLlmToken(token, this.state.config.filter);
  }

  async evaluateFilterItems(
    targets: FilterEvaluationTarget[],
    automatic = false,
  ): Promise<FilterEvaluationBatchResponse> {
    return this.filterRuntime.evaluateItems(targets, this.state.config.filter, this.emit, {
      catalogServerUrl: this.state.config.catalogServerUrl,
      httpsOnly: this.state.config.httpsOnly,
    }, automatic);
  }

  async clearFilterCache(): Promise<FilterCacheClearResult> {
    return this.filterRuntime.clearCache();
  }

  async upsertFilterExclusion(
    request: UpsertFilterExclusionRequest,
  ): Promise<DashboardSnapshot> {
    return upsertPreviewFilterExclusion(this.state, this.emit, request);
  }

  async deleteFilterExclusion(addonId: AddonId): Promise<DashboardSnapshot> {
    return deletePreviewFilterExclusion(this.state, this.emit, addonId);
  }

  async getGameInstanceStatus(): Promise<GameInstanceStatus> {
    return this.gameRuntime.getStatus(this.state);
  }

  async launchGame(request: LaunchGameRequest = {}): Promise<GameInstanceStatus> {
    return this.gameRuntime.launch(this.state, request, this.emit);
  }

  async launchGameInsecure(request: LaunchGameRequest = {}): Promise<GameInstanceStatus> {
    return this.gameRuntime.launch(this.state, request, this.emit);
  }

  async attachGameHook(): Promise<GameInstanceStatus> {
    return this.gameRuntime.attachHook(this.state, this.emit);
  }

  async detachGameHook(): Promise<GameInstanceStatus> {
    return this.gameRuntime.detachHook(this.state, this.emit);
  }

  async syncGameHotplug(forceFullReload = false): Promise<HotplugSyncReport> {
    return this.gameRuntime.syncHotplug(this.state, forceFullReload, this.emit);
  }
}

export const previewEngine = new PreviewEngine();
