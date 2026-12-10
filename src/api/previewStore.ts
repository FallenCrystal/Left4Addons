import {
  createDefaultGameInstanceStatus,
  IpcError,
  type AddonBatchReport,
  type AddonDirType,
  type AddonId,
  type AddonSummary,
  type AppConfig,
  type BundleRecord,
  type CoreEvent,
  type DashboardSnapshot,
  type DependencyCheckResult,
  type DeployLocalFilterRequest,
  type FilterCacheClearResult,
  type FilterEvaluationBatchResponse,
  type FilterEvaluationTarget,
  type GameInstanceStatus,
  type HotplugSyncReport,
  type LaunchGameRequest,
  type LoadoutProfile,
  type LocalFilterDeploymentStatus,
  type ProfileApplyReport,
  type ReconcileAction,
  type ReconcileBatchItem,
  type ReconcileBatchReport,
  type RenamePreviewItem,
  type RenameRuleConfig,
  type SearchQuery,
  type SearchResponse,
  type SteamCapabilities,
  type SyncReport,
  type TrackedCollectionRecord,
  type UpsertFilterExclusionRequest,
  type UserGroup,
  type WorkshopItemRecord,
} from './ipc';
import { computeFilterPolicySignature } from '../utils/contentFilter';
import { extractWorkshopIdInput, previewFilenameByRules } from '../utils/format';
import { createInitialSnapshot, PREVIEW_CATALOG } from './preview/fixtures';

type EventHandler = (ev: CoreEvent) => void;

const PREVIEW_FILTER_DIR = '/home/preview/.local/share/Left4Addons/left4filters';
const PREVIEW_CURRENT_COMMIT = {
  sha: '7c3d02b198fe4120a55b63c89d01ee4298ab3319',
  shortSha: '7c3d02b',
  subject: 'perf(onnx): optimize gallery multi-image batching',
  committedAt: '2026-11-18T09:15:00Z',
};
const PREVIEW_LATEST_COMMIT = {
  sha: 'a94f18e2d3104b88c91e776201fa4b928c7d1204',
  shortSha: 'a94f18e',
  subject: 'feat(calibration): refine dual-head NSFW/Gore logit fusion',
  committedAt: '2026-11-22T14:30:00Z',
};

function createInitialFilterStatus(): LocalFilterDeploymentStatus {
  return {
    env: {
      gitAvailable: true,
      gitVersion: 'git version 2.45.2 (preview)',
      gitPath: '/usr/bin/git',
      pythonAvailable: true,
      pythonVersion: 'Python 3.12.3 (preview)',
      pythonPath: '/usr/bin/python3',
      venvAvailable: true,
    },
    deployed: true,
    webGpuEnabled: false,
    repoDir: `${PREVIEW_FILTER_DIR}/repo`,
    venvDir: `${PREVIEW_FILTER_DIR}/venv`,
    serviceState: 'running',
    serviceEndpoint: 'http://127.0.0.1:18791',
    runningPid: 48210,
    currentCommit: structuredClone(PREVIEW_CURRENT_COMMIT),
    remoteLatestCommit: structuredClone(PREVIEW_LATEST_COMMIT),
    updateAvailable: true,
    recentCommits: [structuredClone(PREVIEW_LATEST_COMMIT), structuredClone(PREVIEW_CURRENT_COMMIT)],
    stageMessage: 'Ready (browser preview)',
    cacheGeneration: 0,
  };
}

class PreviewEngine {
  private state: DashboardSnapshot = createInitialSnapshot();
  private filterStatus: LocalFilterDeploymentStatus = createInitialFilterStatus();
  private gameStatus: GameInstanceStatus = createDefaultGameInstanceStatus();
  private cacheGeneration = 0;
  private listeners = new Set<EventHandler>();

  reset(): void {
    this.state = createInitialSnapshot();
    this.filterStatus = createInitialFilterStatus();
    this.gameStatus = createDefaultGameInstanceStatus();
    this.cacheGeneration = 0;
    this.listeners.clear();
  }

  subscribe(handler: EventHandler): () => void {
    this.listeners.add(handler);
    return () => {
      this.listeners.delete(handler);
    };
  }

  private emit(ev: CoreEvent): void {
    for (const h of this.listeners) {
      h(ev);
    }
  }

  async getDashboardSnapshot(): Promise<DashboardSnapshot> {
    this.state.filterPolicySignature = computeFilterPolicySignature(this.state.config.filter, {
      httpsOnly: this.state.config.httpsOnly,
    });
    this.state.filterCacheGeneration = this.cacheGeneration;
    return structuredClone(this.state);
  }

  async scanWorkspace(): Promise<DashboardSnapshot> {
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return this.getDashboardSnapshot();
  }

  async saveConfig(config: AppConfig): Promise<AppConfig> {
    this.state.config = structuredClone(config);
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return structuredClone(this.state.config);
  }

  async detectGameAddonsPath(): Promise<string | null> {
    return '/SteamLibrary/steamapps/common/Left 4 Dead 2/left4dead2/addons';
  }

  async getSteamCapabilities(): Promise<SteamCapabilities> {
    return {
      bridgeAvailable: false,
      bridgeInitialized: false,
      lastError: 'Browser preview mode (desktop Tauri runtime not detected)',
    };
  }

  async syncWorkshop(): Promise<SyncReport> {
    const now = new Date().toISOString();
    this.state.tasks.unshift({
      id: `task-sync-${Date.now()}`,
      kind: 'sync',
      status: 'completed',
      targetId: 'workshop-sync',
      progressPercent: 100,
      message: `${this.state.addons.length} items`,
      createdAt: now,
      updatedAt: now,
    });
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return {
      checkedItems: this.state.addons.length,
      updatesAvailable: [],
      removedUpstream: [],
      dependencyDiffs: [],
      obsoleteDependencies: [],
      collectionDiffs: [],
      warnings: [],
    };
  }

  async searchWorkshop(query: SearchQuery): Promise<SearchResponse> {
    const rawQuery = (query.query ?? '').trim();
    const directId = extractWorkshopIdInput(rawQuery);
    const q = rawQuery.toLowerCase();
    const filtered = PREVIEW_CATALOG.filter((item) => {
      if (query.fileType && item.fileType !== query.fileType) return false;
      if (
        !query.fileType &&
        item.fileType === 'collection' &&
        directId !== item.workshopId &&
        !q.includes(item.workshopId)
      ) {
        return false;
      }
      if (query.tag && !item.tags.some((t) => t.toLowerCase() === query.tag!.toLowerCase())) {
        return false;
      }
      if (!rawQuery) return true;
      if (directId) return item.workshopId === directId;
      return (
        item.workshopId.includes(q) ||
        item.title.toLowerCase().includes(q) ||
        (item.description ?? '').toLowerCase().includes(q)
      );
    });
    switch (query.sort) {
      case 'updated':
        filtered.sort((a, b) => (b.timeUpdated ?? 0) - (a.timeUpdated ?? 0));
        break;
      case 'updated_asc':
        filtered.sort((a, b) => (a.timeUpdated ?? 0) - (b.timeUpdated ?? 0));
        break;
      case 'subscriptions':
        filtered.sort((a, b) => (b.subscriptions ?? 0) - (a.subscriptions ?? 0));
        break;
      case 'newest':
        filtered.sort((a, b) => (b.timeCreated ?? 0) - (a.timeCreated ?? 0));
        break;
      case 'title':
        filtered.sort((a, b) => a.title.localeCompare(b.title));
        break;
      default:
        break;
    }
    const page = Math.max(1, query.page ?? 1);
    const pageSize = Math.max(1, query.pageSize ?? 24);
    const start = (page - 1) * pageSize;
    return {
      items: structuredClone(filtered.slice(start, start + pageSize)),
      total: filtered.length,
      page,
      pageSize,
      source: 'catalog_server',
    };
  }

  async fetchWorkshopItem(workshopId: string): Promise<WorkshopItemRecord> {
    const item = PREVIEW_CATALOG.find((entry) => entry.workshopId === workshopId.trim());
    if (!item) {
      throw new IpcError('not_found', `Workshop item ${workshopId} not found`);
    }
    return structuredClone(item);
  }

  async checkWorkshopDependencies(workshopId: string): Promise<DependencyCheckResult> {
    const item = PREVIEW_CATALOG.find((entry) => entry.workshopId === workshopId.trim());
    return {
      workshopId,
      authoritative: Boolean(item),
      dependencies: structuredClone(item?.dependencies ?? []),
    };
  }

  async getSubscribedWorkshopIds(): Promise<string[]> {
    return this.state.addons.map((a) => a.workshopId).filter((id): id is string => Boolean(id));
  }

  async downloadWorkshopItem(workshopId: string, _titleHint?: string): Promise<AddonSummary> {
    const existingIdx = this.state.addons.findIndex((a) => a.workshopId === workshopId);
    const existing = existingIdx >= 0 ? this.state.addons[existingIdx] : undefined;
    if (existing && existing.installState === 'installed') {
      return structuredClone(existing);
    }
    const meta = await this.fetchWorkshopItem(workshopId);
    const fileName = `[${meta.workshopId}] ${meta.title.replace(/\s+/g, '_')}.vpk`;
    const addon: AddonSummary = {
      ...(existing ?? {}),
      id: `ws:${meta.workshopId}`,
      workshopId: meta.workshopId,
      title: meta.title,
      addonTitle: existing?.addonTitle ?? meta.title,
      workshopTitle: meta.title,
      author: meta.creatorName ?? existing?.author,
      installState: 'installed',
      primaryDir: 'loading',
      enabled: true,
      currentFileName: fileName,
      currentPath: `${this.state.config.loadingDir}/${fileName}`,
      fileSize: meta.fileSize ?? existing?.fileSize ?? 0,
      filesCount: existing?.filesCount ?? 1,
      categories: existing?.categories?.length ? existing.categories : meta.tags,
      maps: existing?.maps ?? [],
      dependencies: meta.dependencies,
      hasDummyBypass: this.state.config.enableDummyBypass,
      remoteStatus: 'active',
      remoteTimeUpdated: meta.timeUpdated ?? existing?.remoteTimeUpdated,
      localTimeUpdated: meta.timeUpdated ?? existing?.localTimeUpdated,
      updateAvailable: false,
      addonInfo: existing?.addonInfo ?? {
        addontitle: meta.title,
        addondescription: meta.description ?? '',
      },
    };
    if (existingIdx >= 0) this.state.addons[existingIdx] = addon;
    else this.state.addons.unshift(addon);
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return structuredClone(addon);
  }

  async updateWorkshopItem(workshopId: string, titleHint?: string): Promise<AddonSummary> {
    const existing = this.state.addons.find((a) => a.workshopId === workshopId);
    if (!existing) return this.downloadWorkshopItem(workshopId, titleHint);
    existing.updateAvailable = false;
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return structuredClone(existing);
  }

  async cancelDownload(_workshopId: string): Promise<boolean> {
    return false;
  }

  async clearTask(taskId: string): Promise<boolean> {
    const trimmed = taskId.trim();
    if (!trimmed) {
      throw new IpcError('invalid_input', 'Task ID cannot be empty');
    }
    const before = this.state.tasks.length;
    this.state.tasks = this.state.tasks.filter(
      (t) => !(t.id === trimmed && (t.status === 'completed' || t.status === 'failed' || t.status === 'cancelled')),
    );
    const removed = this.state.tasks.length < before;
    if (removed) this.emit({ type: 'snapshot_updated', externalChange: false });
    return removed;
  }

  async clearFinishedTasks(): Promise<number> {
    const before = this.state.tasks.length;
    this.state.tasks = this.state.tasks.filter(
      (t) => t.status === 'queued' || t.status === 'running',
    );
    const removed = before - this.state.tasks.length;
    if (removed > 0) this.emit({ type: 'snapshot_updated', externalChange: false });
    return removed;
  }

  private applyReconcileIssueAction(issueId: string, action: ReconcileAction): void {
    const issue = this.state.openIssues.find((entry) => entry.id === issueId);
    if (!issue) return;
    const addon = this.state.addons.find(
      (a) =>
        (issue.addonId && a.id === issue.addonId) ||
        (issue.workshopId && a.workshopId === issue.workshopId),
    );
    if (addon) {
      switch (action) {
        case 'adopt_workshop_update':
          addon.installState = 'installed';
          addon.primaryDir = 'loading';
          addon.hasDummyBypass = true;
          addon.updateAvailable = false;
          if (addon.remoteTimeUpdated !== undefined) {
            addon.localTimeUpdated = addon.remoteTimeUpdated;
          }
          break;
        case 'keep_local_and_regenerate_dummy':
          addon.primaryDir = 'loading';
          addon.hasDummyBypass = true;
          break;
        case 'import_to_loading_and_create_dummy':
          addon.installState = 'installed';
          addon.primaryDir = 'loading';
          addon.enabled = true;
          addon.hasDummyBypass = true;
          if (addon.currentFileName) {
            addon.currentPath = `${this.state.config.loadingDir}/${addon.currentFileName}`;
          }
          break;
        case 'keep_workshop_delete_loading':
          addon.primaryDir = 'workshop';
          addon.hasDummyBypass = false;
          addon.updateAvailable = false;
          if (issue.workshopPath) {
            addon.currentPath = issue.workshopPath;
          }
          break;
        case 'refresh_dummy':
          addon.hasDummyBypass = true;
          break;
        case 'remove_orphan_dummy':
          addon.hasDummyBypass = false;
          break;
        case 'enable_workshop_file':
          addon.enabled = true;
          break;
        case 'leave_in_workshop':
        case 'ignore':
          break;
      }
    }
    this.state.openIssues = this.state.openIssues.filter((entry) => entry.id !== issueId);
  }

  async resolveReconcileIssue(issueId: string, action: ReconcileAction): Promise<DashboardSnapshot> {
    this.applyReconcileIssueAction(issueId, action);
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return this.getDashboardSnapshot();
  }

  async resolveReconcileIssuesBatch(items: ReconcileBatchItem[]): Promise<ReconcileBatchReport> {
    for (const item of items) {
      this.applyReconcileIssueAction(item.issueId, item.action);
    }
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return {
      snapshot: await this.getDashboardSnapshot(),
      items: items.map((item) => ({
        issueId: item.issueId,
        action: item.action,
        ok: true,
      })),
    };
  }

  async moveAddons(addonIds: string[], targetDirType: AddonDirType): Promise<AddonBatchReport> {
    const items = addonIds.map((addonId) => {
      const addon = this.state.addons.find((a) => a.id === addonId);
      if (!addon) {
        return {
          addonId,
          status: 'failed' as const,
          error: { code: 'not_found' as const, message: 'Not found' },
        };
      }
      addon.primaryDir = targetDirType;
      return { addonId, status: 'applied' as const };
    });
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return { items };
  }

  async toggleAddons(
    addonIds: string[],
    enabled: boolean,
    _allowWorkshopDir = false,
  ): Promise<AddonBatchReport> {
    const items = addonIds.map((addonId) => {
      const addon = this.state.addons.find((a) => a.id === addonId);
      if (!addon) {
        return {
          addonId,
          status: 'failed' as const,
          error: { code: 'not_found' as const, message: 'Not found' },
        };
      }
      if (addon.enabled === enabled) return { addonId, status: 'unchanged' as const };
      addon.enabled = enabled;
      return { addonId, status: 'applied' as const };
    });
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return { items };
  }

  async previewRename(rules: RenameRuleConfig, addonIds?: string[]): Promise<RenamePreviewItem[]> {
    const idSet = addonIds && addonIds.length > 0 ? new Set(addonIds) : null;
    return this.state.addons
      .filter((a) => a.installState === 'installed' && a.currentFileName && (!idSet || idSet.has(a.id)))
      .map((a) => ({
        addonId: a.id,
        currentFileName: a.currentFileName!,
        targetFileName: previewFilenameByRules(rules, {
          workshopId: a.workshopId,
          title: a.title,
        }),
      }));
  }

  async applyRenames(renames: [string, string][]): Promise<AddonBatchReport> {
    const items = renames.map(([addonId, newName]) => {
      const addon = this.state.addons.find((a) => a.id === addonId);
      if (!addon) {
        return {
          addonId,
          status: 'failed' as const,
          error: { code: 'not_found' as const, message: 'Not found' },
        };
      }
      addon.currentFileName = newName;
      return { addonId, status: 'applied' as const };
    });
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return { items };
  }

  async deleteAddons(
    addonIds: string[],
    deleteDiskFile: boolean,
    purgeKnownRecord: boolean,
  ): Promise<AddonBatchReport> {
    const purgeIds = new Set<string>();
    const items: AddonBatchReport['items'] = addonIds.map((addonId) => {
      const addon = this.state.addons.find((a) => a.id === addonId);
      if (!addon) {
        return { addonId, status: 'unchanged' as const };
      }
      if (purgeKnownRecord && !deleteDiskFile && addon.installState === 'installed') {
        return {
          addonId,
          status: 'failed' as const,
          error: { code: 'conflict' as const, message: `Addon ${addonId} is still installed` },
        };
      }
      if (purgeKnownRecord) {
        purgeIds.add(addonId);
        return { addonId, status: 'applied' as const };
      }
      if (deleteDiskFile && addon.installState !== 'uninstalled_known') {
        addon.installState = 'uninstalled_known';
        addon.enabled = false;
        addon.primaryDir = undefined;
        addon.currentFileName = undefined;
        addon.currentPath = undefined;
        addon.hasDummyBypass = false;
        addon.updateAvailable = false;
        return { addonId, status: 'applied' as const };
      }
      return { addonId, status: 'unchanged' as const };
    });
    if (purgeIds.size > 0) {
      this.state.addons = this.state.addons.filter((a) => !purgeIds.has(a.id));
    }
    if (items.some((item) => item.status === 'applied')) {
      this.emit({ type: 'snapshot_updated', externalChange: false });
    }
    return { items };
  }

  async safeDeleteObsoleteDependency(
    workshopId: string,
    deleteDiskFile: boolean,
    purgeKnownRecord: boolean,
  ): Promise<AddonBatchReport> {
    return this.deleteAddons([`ws:${workshopId}`], deleteDiskFile, purgeKnownRecord);
  }

  async rebuildBundles(): Promise<BundleRecord[]> {
    return structuredClone(this.state.bundles);
  }

  async createManualBundle(name: string, memberAddonIds: string[]): Promise<BundleRecord> {
    const bundle: BundleRecord = {
      id: `bundle-manual-${Date.now()}`,
      name,
      kind: 'manual',
      locked: true,
      memberAddonIds: [...memberAddonIds],
      maps: [],
    };
    this.state.bundles.push(bundle);
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return structuredClone(bundle);
  }

  async deleteBundle(bundleId: string): Promise<void> {
    this.state.bundles = this.state.bundles.filter((b) => b.id !== bundleId);
    this.emit({ type: 'snapshot_updated', externalChange: false });
  }

  async setBundleLocked(bundleId: string, locked: boolean): Promise<void> {
    const bundle = this.state.bundles.find((b) => b.id === bundleId);
    if (bundle) bundle.locked = locked;
  }

  async trackCollection(
    collectionId: string,
    autoSync: boolean,
  ): Promise<TrackedCollectionRecord> {
    const meta = PREVIEW_CATALOG.find((item) => item.workshopId === collectionId);
    const record: TrackedCollectionRecord = {
      collectionId,
      title: meta?.title ?? `Collection ${collectionId}`,
      description: meta?.description,
      autoSync,
      memberWorkshopIds: [...(meta?.collectionChildren ?? [])],
      removedUpstreamIds: [],
      lastSyncedAt: new Date().toISOString(),
    };
    const idx = this.state.collections.findIndex((c) => c.collectionId === collectionId);
    if (idx >= 0) this.state.collections[idx] = record;
    else this.state.collections.push(record);
    return structuredClone(record);
  }

  async untrackCollection(collectionId: string): Promise<void> {
    this.state.collections = this.state.collections.filter((c) => c.collectionId !== collectionId);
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
    const desired = new Set(profile?.enabledAddonIds ?? []);
    let enabledCount = 0;
    let disabledCount = 0;
    const items: AddonBatchReport['items'] = [];
    for (const addon of this.state.addons) {
      if (addon.primaryDir !== 'loading') continue;
      const shouldEnable = desired.has(addon.id);
      if (addon.enabled !== shouldEnable) {
        addon.enabled = shouldEnable;
        if (shouldEnable) enabledCount += 1;
        else disabledCount += 1;
        items.push({ addonId: addon.id, status: 'applied' });
      }
    }
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return {
      profileId,
      enabledCount,
      disabledCount,
      skippedWorkshopOnly: [],
      missingAddons: [],
      batch: { items },
    };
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

  async openExternalUrl(url: string): Promise<void> {
    if (typeof window !== 'undefined') {
      window.open(url, '_blank', 'noopener,noreferrer');
    }
  }

  async openInFileManager(_path: string): Promise<void> {}

  async getLocalFilterStatus(): Promise<LocalFilterDeploymentStatus> {
    return structuredClone({ ...this.filterStatus, cacheGeneration: this.cacheGeneration });
  }

  async checkLocalFilterUpdates(): Promise<LocalFilterDeploymentStatus> {
    const status = await this.getLocalFilterStatus();
    this.emit({ type: 'local_filter_status_changed', status });
    return status;
  }

  async deployLocalFilter(
    request: DeployLocalFilterRequest,
  ): Promise<LocalFilterDeploymentStatus> {
    this.filterStatus.deployed = true;
    this.filterStatus.webGpuEnabled = request.installWebGpu ?? this.filterStatus.webGpuEnabled;
    this.filterStatus.currentCommit = structuredClone(PREVIEW_LATEST_COMMIT);
    this.filterStatus.updateAvailable = false;
    this.filterStatus.serviceState = request.startAfterDeploy ? 'running' : 'stopped';
    this.cacheGeneration += 1;
    const status = await this.getLocalFilterStatus();
    this.emit({ type: 'local_filter_status_changed', status });
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return status;
  }

  async startLocalFilterService(): Promise<LocalFilterDeploymentStatus> {
    this.filterStatus.serviceState = 'running';
    const status = await this.getLocalFilterStatus();
    this.emit({ type: 'local_filter_status_changed', status });
    return status;
  }

  async stopLocalFilterService(): Promise<LocalFilterDeploymentStatus> {
    this.filterStatus.serviceState = 'stopped';
    const status = await this.getLocalFilterStatus();
    this.emit({ type: 'local_filter_status_changed', status });
    return status;
  }

  async evaluateFilterItems(
    targets: FilterEvaluationTarget[],
    _automatic = false,
  ): Promise<FilterEvaluationBatchResponse> {
    const policySignature = computeFilterPolicySignature(this.state.config.filter, {
      httpsOnly: this.state.config.httpsOnly,
    });
    const now = new Date().toISOString();
    return {
      policySignature,
      cacheGeneration: this.cacheGeneration,
      items: targets.map((target) => ({
        targetKey: target.targetKey,
        status: 'completed',
        complete: true,
        verdict: {
          targetKey: target.targetKey,
          revisionHint: target.revisionHint,
          flagged: false,
          decisionSource: 'model_safe',
          evaluatedScore: 0.01,
          probabilities: { prob: 0.01, goreProb: 0.005, nsfwProb: 0.005 },
          textSensitive: false,
          titleSensitive: false,
          descriptionSensitive: false,
          imageSensitive: false,
          evaluatedImageIndices: target.imageSources.map((_, idx) => idx),
          sensitiveImageIndices: [],
          complete: true,
          evaluatedAt: now,
        },
      })),
    };
  }

  async clearFilterCache(): Promise<FilterCacheClearResult> {
    this.cacheGeneration += 1;
    return { count: 0, cacheGeneration: this.cacheGeneration };
  }

  async upsertFilterExclusion(
    request: UpsertFilterExclusionRequest,
  ): Promise<DashboardSnapshot> {
    const addon = this.state.addons.find((a) => a.id === request.addonId);
    if (!addon) throw new IpcError('not_found', 'Addon not found');
    const now = new Date().toISOString();
    const existingIdx = this.state.filterExclusions.findIndex((e) => e.addonId === request.addonId);
    const existing = this.state.filterExclusions[existingIdx];
    const bindFingerprint = request.bindFingerprint ?? existing?.bindFingerprint ?? false;
    const boundFingerprint =
      request.bindFingerprint === undefined
        ? existing?.boundFingerprint
        : request.bindFingerprint
          ? addon.contentHash
          : undefined;
    const next = {
      addonId: request.addonId,
      displayLevel: request.displayLevel,
      bindFingerprint,
      boundFingerprint,
      currentFingerprint: addon.contentHash,
      fingerprintValid: !bindFingerprint || Boolean(boundFingerprint && addon.contentHash === boundFingerprint),
      note: request.note?.trim() || undefined,
      createdAt: existing?.createdAt ?? now,
      updatedAt: now,
    };
    if (existingIdx >= 0) this.state.filterExclusions[existingIdx] = next;
    else this.state.filterExclusions.unshift(next);
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return this.getDashboardSnapshot();
  }

  async deleteFilterExclusion(addonId: AddonId): Promise<DashboardSnapshot> {
    this.state.filterExclusions = this.state.filterExclusions.filter((e) => e.addonId !== addonId);
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return this.getDashboardSnapshot();
  }

  async getGameInstanceStatus(): Promise<GameInstanceStatus> {
    return structuredClone(this.gameStatus);
  }

  async launchGame(_request: LaunchGameRequest = {}): Promise<GameInstanceStatus> {
    this.gameStatus = { ...this.gameStatus, state: 'running_secured', phase: 'main_menu', pid: 24800 };
    this.emit({ type: 'game_instance_status_changed', status: structuredClone(this.gameStatus) });
    return structuredClone(this.gameStatus);
  }

  async attachGameHook(): Promise<GameInstanceStatus> {
    return this.getGameInstanceStatus();
  }

  async detachGameHook(): Promise<GameInstanceStatus> {
    return this.getGameInstanceStatus();
  }

  async syncGameHotplug(_forceFullReload = false): Promise<HotplugSyncReport> {
    return {
      applied: false,
      phase: this.gameStatus.phase,
      deferredToMainMenu: false,
      mountedVpks: [],
      unmountedVpks: [],
      executedCommands: [],
      warnings: [],
    };
  }
}

export const previewEngine = new PreviewEngine();
