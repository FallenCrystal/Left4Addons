import {
  createDefaultGameInstanceStatus,
  IpcError,
  type AddonBatchReport,
  type AddonDirType,
  type AddonFolder,
  type AddonId,
  type AddonSummary,
  type AppConfig,
  type BundleRecord,
  type CoreEvent,
  type DashboardSnapshot,
  type DependencyCheckResult,
  type FilterCacheClearResult,
  type FilterEvaluationBatchResponse,
  type FilterEvaluationTarget,
  type FolderDeletePolicy,
  type FolderToggleReport,
  type GameInstanceStatus,
  type HotplugSyncReport,
  type LaunchGameRequest,
  type LoadoutProfile,
  type LoadPriorityApplyReport,
  type LoadPriorityState,
  type LocalFilterStatus,
  type ProfileApplyReport,
  type ReconcileAction,
  type ReconcileBatchItem,
  type ReconcileBatchReport,
  type RenamePreviewItem,
  type RenameRuleConfig,
  type SaveFolderRequest,
  type SearchQuery,
  type SearchResponse,
  type SteamCapabilities,
  type SyncReport,
  type TrackedCollectionRecord,
  type UpsertFilterExclusionRequest,
  type WorkshopItemRecord,
} from './ipc';
import { computeFilterPolicySignature } from '../utils/contentFilter';
import {
  collectDescendantFolderIds,
  expandBundleAddonIds,
  resolveBundleFolderId,
  sortFolders,
} from '../components/views/organize/treeHelpers';
import {
  extractWorkshopIdInput,
  isValidMaxFilenameLength,
  normalizeRenameRules,
  previewFilenameByRules,
  sanitizeVpkFilename,
} from '../utils/format';
import { createInitialSnapshot, PREVIEW_CATALOG } from './preview/fixtures';

type EventHandler = (ev: CoreEvent) => void;

function createInitialFilterStatus(): LocalFilterStatus {
  return {
    configured: true,
    serviceState: 'running',
    runningPid: 48210,
    modelName: 'Left4FiltersModel',
    modelVersion: '1.1.0',
    visionProvider: 'CPUExecutionProvider',
    stageMessage: 'Ready (browser preview)',
    cacheGeneration: 0,
  };
}

class PreviewEngine {
  private state: DashboardSnapshot = createInitialSnapshot();
  private filterStatus: LocalFilterStatus = createInitialFilterStatus();
  private gameStatus: GameInstanceStatus = createDefaultGameInstanceStatus();
  private cacheGeneration = 0;
  private folderLastEnabled = new Map<string, string[]>();
  private customLoadOrder: string[] = [];
  private listeners = new Set<EventHandler>();

  reset(): void {
    this.state = createInitialSnapshot();
    this.filterStatus = createInitialFilterStatus();
    this.gameStatus = createDefaultGameInstanceStatus();
    this.cacheGeneration = 0;
    this.folderLastEnabled.clear();
    this.customLoadOrder = [];
    this.listeners.clear();
  }

  private buildLoadPriorityState(): LoadPriorityState {
    const savedRank = new Map<string, number>();
    this.customLoadOrder.forEach((id, idx) => {
      if (!savedRank.has(id)) savedRank.set(id, idx);
    });
    const installed = this.state.addons.filter((a) => a.installState === 'installed');
    installed.sort((a, b) => {
      const ra = savedRank.get(a.id) ?? Number.MAX_SAFE_INTEGER;
      const rb = savedRank.get(b.id) ?? Number.MAX_SAFE_INTEGER;
      if (ra !== rb) return ra - rb;
      if (a.enabled !== b.enabled) return a.enabled ? -1 : 1;
      return a.title.toLowerCase().localeCompare(b.title.toLowerCase());
    });
    return {
      customOrderActive: this.customLoadOrder.length > 0,
      orderedAddonIds: installed.map((a) => a.id),
      addonlistFound: true,
      addonlistOutOfSync: false,
      addonlistDisabledAddonIds: [],
    };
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
    this.state.filterPolicySignature = computeFilterPolicySignature(this.state.config.filter);
    this.state.filterCacheGeneration = this.cacheGeneration;
    this.state.loadPriority = this.buildLoadPriorityState();
    return structuredClone(this.state);
  }

  async scanWorkspace(): Promise<DashboardSnapshot> {
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return this.getDashboardSnapshot();
  }

  async saveConfig(config: AppConfig): Promise<AppConfig> {
    if (!isValidMaxFilenameLength(config.renameRules.maxFilenameLength)) {
      throw new IpcError('invalid_input', 'maxFilenameLength is too small');
    }
    const next = structuredClone(config);
    next.renameRules = normalizeRenameRules(next.renameRules, this.state.hostOs);
    this.state.config = next;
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
      case 'trend':
        filtered.sort((a, b) => (b.subscriptions ?? 0) - (a.subscriptions ?? 0));
        break;
      case 'toprated':
        filtered.sort((a, b) => (b.favorites ?? 0) - (a.favorites ?? 0));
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
      contentTags:
        existing?.contentTags ??
        meta.tags
          .map((tag) => {
            const lower = tag.toLowerCase();
            if (lower.includes('campaign')) return 'content:campaign';
            if (lower.includes('map')) return 'content:map';
            if (lower.includes('ui') || lower.includes('hud')) return 'content:ui';
            if (lower.includes('sound') || lower.includes('audio')) return 'content:sound';
            if (lower.includes('script')) return 'content:vscript';
            return 'content:model';
          })
          .filter((v, idx, arr) => arr.indexOf(v) === idx),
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
    allowWorkshopDir = false,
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
      if (addon.primaryDir === 'workshop' && !allowWorkshopDir) {
        return {
          addonId,
          status: 'failed' as const,
          error: { code: 'conflict' as const, message: 'Workshop directory toggle blocked' },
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
    const normalized = normalizeRenameRules(rules, this.state.hostOs);
    const idSet = addonIds && addonIds.length > 0 ? new Set(addonIds) : null;
    return this.state.addons
      .filter((a) => a.installState === 'installed' && a.currentFileName && (!idSet || idSet.has(a.id)))
      .map((a) => ({
        addonId: a.id,
        currentFileName: a.currentFileName!,
        targetFileName: previewFilenameByRules(
          normalized,
          {
            workshopId: a.workshopId,
            groupName: this.state.folders.find((f) => f.addonIds.includes(a.id))?.name,
            title: a.title,
          },
          { baseDir: this.state.config.loadingDir },
        ),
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
      addon.currentFileName = sanitizeVpkFilename(newName, this.state.config.renameRules, {
        baseDir: this.state.config.loadingDir,
      });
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
      for (const f of this.state.folders) {
        f.addonIds = f.addonIds.filter((id) => !purgeIds.has(id));
      }
      this.customLoadOrder = this.customLoadOrder.filter((id) => !purgeIds.has(id));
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
    this.alignBundleFolders();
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

  private alignBundleFolders(): void {
    const addonsById = new Map(this.state.addons.map((a) => [a.id, a]));
    const addonToFolder = new Map<string, string>();
    for (const f of this.state.folders) {
      for (const id of f.addonIds) {
        if (!addonToFolder.has(id)) addonToFolder.set(id, f.id);
      }
    }
    for (const b of this.state.bundles) {
      if (b.memberAddonIds.length < 2) continue;
      const winningId = resolveBundleFolderId(b, addonsById, addonToFolder);
      if (!winningId) continue;
      const winningFolder = this.state.folders.find((f) => f.id === winningId);
      if (!winningFolder) continue;
      const memberSet = new Set(b.memberAddonIds);
      for (const f of this.state.folders) {
        if (f.id !== winningId) f.addonIds = f.addonIds.filter((id) => !memberSet.has(id));
      }
      for (const id of b.memberAddonIds) {
        if (!winningFolder.addonIds.includes(id)) winningFolder.addonIds.push(id);
        addonToFolder.set(id, winningId);
      }
    }
  }

  private assertValidFolderParent(folderId: string, parentId?: string | null): void {
    if (!parentId) return;
    if (parentId === folderId) {
      throw new IpcError('invalid_input', '不能将文件夹移动到自身下');
    }
    if (!this.state.folders.some((f) => f.id === parentId)) {
      throw new IpcError('not_found', `父文件夹不存在: ${parentId}`);
    }
    if (collectDescendantFolderIds(folderId, this.state.folders).has(parentId)) {
      throw new IpcError('invalid_input', '不能将文件夹移动到其子文件夹下');
    }
  }

  private nextSiblingOrder(parentId: string | null, excludeId: string): number {
    let maxOrder = -1;
    for (const f of this.state.folders) {
      if ((f.parentId ?? null) === parentId && f.id !== excludeId && f.sortOrder > maxOrder) {
        maxOrder = f.sortOrder;
      }
    }
    return maxOrder + 1;
  }

  private buildVirtualFolders(): {
    foldersById: Map<string, AddonFolder>;
    addonFolder: Map<string, string>;
    addonsById: Map<string, AddonSummary>;
  } {
    const addonsById = new Map(this.state.addons.map((a) => [a.id, a]));
    const foldersById = new Map<string, AddonFolder>();
    const addonFolder = new Map<string, string>();
    for (const f of sortFolders(this.state.folders)) {
      foldersById.set(f.id, { ...f, addonIds: [...f.addonIds] });
      for (const aid of f.addonIds) {
        if (!addonFolder.has(aid)) addonFolder.set(aid, f.id);
      }
    }
    for (const b of this.state.bundles) {
      if (b.memberAddonIds.length < 2) continue;
      const fid = resolveBundleFolderId(b, addonsById, addonFolder);
      if (!fid) continue;
      const folder = foldersById.get(fid);
      if (!folder) continue;
      for (const aid of b.memberAddonIds) {
        if (!addonFolder.has(aid)) {
          folder.addonIds.push(aid);
          addonFolder.set(aid, fid);
        }
      }
    }
    return { foldersById, addonFolder, addonsById };
  }

  private subtreeDirIds(
    rootId: string,
    dir: AddonDirType,
    foldersById: ReadonlyMap<string, AddonFolder>,
    addonsById: ReadonlyMap<string, AddonSummary>,
  ): string[] {
    const subtree = collectDescendantFolderIds(rootId, Array.from(foldersById.values()));
    const out: string[] = [];
    const seen = new Set<string>();
    for (const f of foldersById.values()) {
      if (!subtree.has(f.id)) continue;
      for (const aid of f.addonIds) {
        const addon = addonsById.get(aid);
        if (addon?.installState === 'installed' && addon.primaryDir === dir && !seen.has(aid)) {
          seen.add(aid);
          out.push(aid);
        }
      }
    }
    return out;
  }

  private folderLogicalEntries(
    folderId: string,
    foldersById: ReadonlyMap<string, AddonFolder>,
    addonsById: ReadonlyMap<string, AddonSummary>,
  ): Array<{ kind: 'addon' | 'bundle' | 'subfolder'; folderId?: string; loadingIds: string[] }> {
    const folder = foldersById.get(folderId);
    if (!folder) return [];
    const directLoading = folder.addonIds.filter((id) => {
      const a = addonsById.get(id);
      return a?.installState === 'installed' && a.primaryDir === 'loading';
    });
    const directSet = new Set(directLoading);
    const bundleByMember = new Map<string, string[]>();
    for (const b of this.state.bundles) {
      const members = b.memberAddonIds.filter((id) => directSet.has(id));
      if (members.length >= 2) {
        for (const m of members) bundleByMember.set(m, members);
      }
    }
    const entries: Array<{
      kind: 'addon' | 'bundle' | 'subfolder';
      folderId?: string;
      loadingIds: string[];
    }> = [];
    const consumed = new Set<string>();
    for (const id of directLoading) {
      if (consumed.has(id)) continue;
      const bMembers = bundleByMember.get(id);
      if (bMembers) {
        for (const m of bMembers) consumed.add(m);
        entries.push({ kind: 'bundle', loadingIds: [...bMembers] });
      } else {
        consumed.add(id);
        entries.push({ kind: 'addon', loadingIds: [id] });
      }
    }
    for (const child of foldersById.values()) {
      if ((child.parentId ?? null) !== folderId) continue;
      const childLoading = this.subtreeDirIds(child.id, 'loading', foldersById, addonsById);
      if (childLoading.length > 0) {
        entries.push({ kind: 'subfolder', folderId: child.id, loadingIds: childLoading });
      }
    }
    return entries;
  }

  private ancestorsWithChild(
    folderId: string,
    foldersById: ReadonlyMap<string, AddonFolder>,
  ): Array<[string, string]> {
    const chain: Array<[string, string]> = [];
    let curr = folderId;
    const seen = new Set<string>();
    while (true) {
      const parentId = foldersById.get(curr)?.parentId;
      if (!parentId || seen.has(parentId) || !foldersById.has(parentId)) break;
      seen.add(parentId);
      chain.push([parentId, curr]);
      curr = parentId;
    }
    return chain;
  }

  private outerLockstep(folderId: string, foldersById: ReadonlyMap<string, AddonFolder>): string | null {
    let outermost = foldersById.get(folderId)?.mode === 'lockstep' ? folderId : null;
    for (const [ancId] of this.ancestorsWithChild(folderId, foldersById)) {
      if (foldersById.get(ancId)?.mode === 'lockstep') outermost = ancId;
    }
    return outermost;
  }

  private pinSingleAncestors(
    leafId: string,
    stopAt: string,
    foldersById: ReadonlyMap<string, AddonFolder>,
    pinned: Map<string, ReturnType<PreviewEngine['folderLogicalEntries']>[number]>,
  ): boolean {
    if (leafId === stopAt) return false;
    let pinnedAny = false;
    for (const [ancId, activeChildId] of this.ancestorsWithChild(leafId, foldersById)) {
      const mode = foldersById.get(ancId)?.mode;
      if (mode === 'single' || mode === 'single_random') {
        pinnedAny = true;
        pinned.set(ancId, { kind: 'subfolder', folderId: activeChildId, loadingIds: [] });
      }
      if (ancId === stopAt) break;
    }
    return pinnedAny;
  }

  private planEnableScope(
    scopeId: string,
    foldersById: ReadonlyMap<string, AddonFolder>,
    addonsById: ReadonlyMap<string, AddonSummary>,
    opts: {
      rerollUnder?: ReadonlySet<string>;
      pinned?: ReadonlyMap<string, ReturnType<PreviewEngine['folderLogicalEntries']>[number]>;
      normalLeafTargets?: { leafId: string; targets: ReadonlySet<string> };
      rememberedFilter?: ReadonlySet<string>;
    } = {},
    initialSkippedWorkshop: string[] = [],
  ): FolderToggleReport {
    const activeEnableFolders = new Set<string>();
    const rememberUpdates: Array<[string, string[]]> = [];

    const selectSubtree = (fid: string, curOpts: typeof opts): string[] => {
      const folder = foldersById.get(fid);
      if (!folder) return [];
      const expand = (
        entry: ReturnType<PreviewEngine['folderLogicalEntries']>[number],
        nextOpts: typeof opts,
      ): string[] =>
        entry.kind === 'subfolder' && entry.folderId
          ? selectSubtree(entry.folderId, nextOpts)
          : [...entry.loadingIds];

      const pinnedEntry = curOpts.pinned?.get(fid);
      if (pinnedEntry) {
        const branch = expand(pinnedEntry, { ...curOpts, rememberedFilter: undefined });
        rememberUpdates.push([fid, [...branch]]);
        return branch;
      }

      const directLoading = folder.addonIds.filter((id) => {
        const a = addonsById.get(id);
        return a?.installState === 'installed' && a.primaryDir === 'loading';
      });
      const children = Array.from(foldersById.values()).filter((f) => (f.parentId ?? null) === fid);

      if (folder.mode === 'normal') {
        if (curOpts.normalLeafTargets?.leafId === fid) {
          const { targets } = curOpts.normalLeafTargets;
          return Array.from(
            new Set([
              ...directLoading.filter((id) => addonsById.get(id)?.enabled || targets.has(id)),
              ...children
                .filter((c) =>
                  this.subtreeDirIds(c.id, 'loading', foldersById, addonsById).some(
                    (id) => addonsById.get(id)?.enabled,
                  ),
                )
                .flatMap((c) => selectSubtree(c.id, curOpts)),
            ]),
          );
        }
        if (curOpts.rememberedFilter) {
          const rem = curOpts.rememberedFilter;
          const remDirect = directLoading.filter((id) => rem.has(id));
          const remChildren = children.filter((c) =>
            this.subtreeDirIds(c.id, 'loading', foldersById, addonsById).some((id) => rem.has(id)),
          );
          if (remDirect.length > 0 || remChildren.length > 0) {
            return Array.from(
              new Set([...remDirect, ...remChildren.flatMap((c) => selectSubtree(c.id, curOpts))]),
            );
          }
        }
        activeEnableFolders.add(fid);
        return Array.from(
          new Set([...directLoading, ...children.flatMap((c) => selectSubtree(c.id, curOpts))]),
        );
      }

      if (folder.mode === 'lockstep') {
        activeEnableFolders.add(fid);
        const childOpts = { ...curOpts, rememberedFilter: undefined };
        return Array.from(
          new Set([...directLoading, ...children.flatMap((c) => selectSubtree(c.id, childOpts))]),
        );
      }

      const entries = this.folderLogicalEntries(fid, foldersById, addonsById);
      if (entries.length === 0) return [];
      let chosen = entries[0];
      let usedRemembered: Set<string> | undefined;
      if (folder.mode === 'single_random' && curOpts.rerollUnder?.has(fid)) {
        const inactive = entries.filter(
          (e) => !e.loadingIds.some((id) => addonsById.get(id)?.enabled),
        );
        const pool = entries.length >= 2 && inactive.length > 0 ? inactive : entries;
        chosen = pool[Math.floor(Math.random() * pool.length)];
      } else {
        let idx = entries.findIndex((e) => e.loadingIds.some((id) => addonsById.get(id)?.enabled));
        if (idx < 0) {
          const remembered = new Set(this.folderLastEnabled.get(fid) ?? []);
          if (remembered.size > 0) {
            idx = entries.findIndex((e) => e.loadingIds.some((id) => remembered.has(id)));
            if (idx >= 0) usedRemembered = remembered;
          }
        }
        if (idx < 0) {
          idx = folder.mode === 'single_random' ? Math.floor(Math.random() * entries.length) : 0;
        }
        chosen = entries[idx];
      }
      const branch = expand(chosen, { ...curOpts, rememberedFilter: usedRemembered });
      rememberUpdates.push([fid, [...branch]]);
      return branch;
    };

    const selected = selectSubtree(scopeId, opts);
    return this.finishEnablePlan(
      scopeId,
      selected,
      rememberUpdates,
      initialSkippedWorkshop,
      activeEnableFolders,
      true,
      foldersById,
      addonsById,
    );
  }

  private recordDisabledSingleRemembers(
    toDisable: readonly string[],
    foldersById: ReadonlyMap<string, AddonFolder>,
    addonsById: ReadonlyMap<string, AddonSummary>,
    rememberUpdates: Array<[string, string[]]>,
  ): void {
    if (toDisable.length === 0) return;
    const disableSet = new Set(toDisable);
    const recorded = new Set(rememberUpdates.map(([fid]) => fid));
    for (const f of foldersById.values()) {
      if (recorded.has(f.id) || (f.mode !== 'single' && f.mode !== 'single_random')) continue;
      const active = this.subtreeDirIds(f.id, 'loading', foldersById, addonsById).filter(
        (id) => addonsById.get(id)?.enabled,
      );
      if (active.length > 0 && active.every((id) => disableSet.has(id))) {
        rememberUpdates.push([f.id, active]);
      }
    }
  }

  private finishDisablePlan(
    scopeId: string,
    foldersById: ReadonlyMap<string, AddonFolder>,
    addonsById: ReadonlyMap<string, AddonSummary>,
  ): FolderToggleReport {
    const toDisable = this.subtreeDirIds(scopeId, 'loading', foldersById, addonsById).filter(
      (id) => addonsById.get(id)?.enabled,
    );
    const skipped = this.subtreeDirIds(scopeId, 'workshop', foldersById, addonsById).filter(
      (id) => addonsById.get(id)?.enabled,
    );
    const rememberUpdates: Array<[string, string[]]> = [];
    this.recordDisabledSingleRemembers(toDisable, foldersById, addonsById, rememberUpdates);
    return this.applyFolderToggles(scopeId, [], toDisable, [], skipped, rememberUpdates);
  }

  private finishEnablePlan(
    scopeId: string,
    selectedAddonIds: string[],
    rememberUpdates: Array<[string, string[]]>,
    initialSkippedWorkshop: string[],
    activeEnableFolders: ReadonlySet<string>,
    disableUnselectedInScope: boolean,
    foldersById: ReadonlyMap<string, AddonFolder>,
    addonsById: ReadonlyMap<string, AddonSummary>,
  ): FolderToggleReport {
    const uniqueSelected = Array.from(new Set(selectedAddonIds));
    const selectedSet = new Set(uniqueSelected);
    const toEnable = uniqueSelected.filter((id) => !addonsById.get(id)?.enabled);
    const toDisable: string[] = [];
    const skippedWorkshop = [...initialSkippedWorkshop];
    const allFolders = Array.from(foldersById.values());

    if (disableUnselectedInScope) {
      for (const fid of collectDescendantFolderIds(scopeId, allFolders)) {
        const wantsWsEnabled = activeEnableFolders.has(fid);
        for (const aid of foldersById.get(fid)?.addonIds ?? []) {
          const a = addonsById.get(aid);
          if (a?.installState !== 'installed') continue;
          if (a.primaryDir === 'loading' && a.enabled && !selectedSet.has(aid)) toDisable.push(aid);
          else if (a.primaryDir === 'workshop' && a.enabled !== wantsWsEnabled) skippedWorkshop.push(aid);
        }
      }
    }

    for (const [ancestorId, activeChildId] of this.ancestorsWithChild(scopeId, foldersById)) {
      const anc = foldersById.get(ancestorId);
      if (!anc || (anc.mode !== 'single' && anc.mode !== 'single_random')) continue;
      const activeSubtree = collectDescendantFolderIds(activeChildId, allFolders);
      for (const fid of collectDescendantFolderIds(ancestorId, allFolders)) {
        if (activeSubtree.has(fid)) continue;
        for (const aid of foldersById.get(fid)?.addonIds ?? []) {
          const a = addonsById.get(aid);
          if (a?.installState !== 'installed' || !a.enabled || selectedSet.has(aid)) continue;
          if (a.primaryDir === 'loading') toDisable.push(aid);
          else if (a.primaryDir === 'workshop') skippedWorkshop.push(aid);
        }
      }
      if (uniqueSelected.length > 0) rememberUpdates.push([ancestorId, [...uniqueSelected]]);
    }

    this.recordDisabledSingleRemembers(toDisable, foldersById, addonsById, rememberUpdates);
    return this.applyFolderToggles(scopeId, toEnable, toDisable, uniqueSelected, skippedWorkshop, rememberUpdates);
  }

  private applyFolderToggles(
    folderId: string,
    toEnable: string[],
    toDisable: string[],
    selectedAddonIds: string[],
    skippedWorkshopOnly: string[],
    rememberUpdates: Array<[string, string[]]> = [],
  ): FolderToggleReport {
    const addonsById = new Map(this.state.addons.map((a) => [a.id, a]));
    const items: AddonBatchReport['items'] = [];
    let enabledCount = 0;
    let disabledCount = 0;

    // Disable outgoing items BEFORE enabling incoming items (matches Rust execute_folder_toggle_plan).
    for (const id of Array.from(new Set(toDisable))) {
      const addon = addonsById.get(id);
      if (addon?.enabled) {
        addon.enabled = false;
        disabledCount += 1;
        items.push({ addonId: id, status: 'applied' });
      }
    }
    for (const id of Array.from(new Set(toEnable))) {
      const addon = addonsById.get(id);
      if (addon && !addon.enabled) {
        addon.enabled = true;
        enabledCount += 1;
        items.push({ addonId: id, status: 'applied' });
      }
    }
    for (const [fid, remembered] of rememberUpdates) {
      this.folderLastEnabled.set(fid, [...remembered]);
    }

    this.emit({ type: 'snapshot_updated', externalChange: false });
    return {
      folderId,
      enabledCount,
      disabledCount,
      selectedAddonIds: Array.from(new Set(selectedAddonIds)),
      skippedWorkshopOnly: Array.from(new Set(skippedWorkshopOnly)),
      batch: { items },
    };
  }

  async saveFolder(request: SaveFolderRequest): Promise<AddonFolder> {
    const name = request.name.trim();
    if (!name) throw new IpcError('invalid_input', '文件夹名称不能为空');
    const id = request.id?.trim() || `fld-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
    const parentId = request.parentId ?? null;
    this.assertValidFolderParent(id, parentId);

    const existingIdx = this.state.folders.findIndex((f) => f.id === id);
    const existing = existingIdx >= 0 ? this.state.folders[existingIdx] : undefined;
    const folder: AddonFolder = {
      id,
      parentId,
      name,
      mode: request.mode ?? 'normal',
      color: request.color?.trim() || undefined,
      note: request.note.trim(),
      sortOrder:
        request.sortOrder ??
        (existing && (existing.parentId ?? null) === parentId
          ? existing.sortOrder
          : this.nextSiblingOrder(parentId, id)),
      addonIds: existing ? [...existing.addonIds] : [],
    };
    if (existingIdx >= 0) this.state.folders[existingIdx] = folder;
    else this.state.folders.push(folder);
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return structuredClone(folder);
  }

  async moveFolder(
    folderId: string,
    parentId?: string | null,
    sortOrder?: number | null,
  ): Promise<AddonFolder> {
    const folder = this.state.folders.find((f) => f.id === folderId);
    if (!folder) throw new IpcError('not_found', `文件夹不存在: ${folderId}`);
    const nextParent = parentId ?? null;
    this.assertValidFolderParent(folderId, nextParent);
    const parentChanged = (folder.parentId ?? null) !== nextParent;
    folder.parentId = nextParent;
    folder.sortOrder =
      sortOrder ?? (parentChanged ? this.nextSiblingOrder(nextParent, folderId) : folder.sortOrder);
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return structuredClone(folder);
  }

  async deleteFolder(
    folderId: string,
    policy: FolderDeletePolicy = 'promote_children',
  ): Promise<void> {
    const target = this.state.folders.find((f) => f.id === folderId);
    if (!target) throw new IpcError('not_found', `文件夹不存在: ${folderId}`);
    if (policy === 'promote_children') {
      const nextParentId = target.parentId ?? null;
      let nextOrder = this.nextSiblingOrder(nextParentId, folderId);
      const sortedChildren = sortFolders(
        this.state.folders.filter((f) => (f.parentId ?? null) === folderId),
      );
      for (const sorted of sortedChildren) {
        const child = this.state.folders.find((f) => f.id === sorted.id);
        if (child) {
          child.parentId = nextParentId;
          child.sortOrder = nextOrder++;
        }
      }
      if (nextParentId) {
        const parent = this.state.folders.find((f) => f.id === nextParentId);
        if (parent) {
          parent.addonIds = Array.from(new Set([...parent.addonIds, ...target.addonIds]));
        }
      }
      this.folderLastEnabled.delete(folderId);
      this.state.folders = this.state.folders.filter((f) => f.id !== folderId);
    } else {
      const toRemove = collectDescendantFolderIds(folderId, this.state.folders);
      for (const id of toRemove) this.folderLastEnabled.delete(id);
      this.state.folders = this.state.folders.filter((f) => !toRemove.has(f.id));
    }
    this.emit({ type: 'snapshot_updated', externalChange: false });
  }

  async moveAddonsToFolder(addonIds: string[], folderId?: string | null): Promise<void> {
    const targetId = folderId ?? null;
    const target = targetId ? this.state.folders.find((f) => f.id === targetId) : undefined;
    if (targetId && !target) {
      throw new IpcError('not_found', `文件夹不存在: ${targetId}`);
    }
    const expandedIds = expandBundleAddonIds(addonIds, this.state.bundles);
    const idSet = new Set(expandedIds);
    for (const f of this.state.folders) {
      f.addonIds = f.addonIds.filter((id) => !idSet.has(id));
    }
    if (target) {
      for (const id of expandedIds) {
        if (!target.addonIds.includes(id)) target.addonIds.push(id);
      }
    }
    this.emit({ type: 'snapshot_updated', externalChange: false });
  }

  async setFolderAddons(folderId: string, addonIds: string[]): Promise<AddonFolder> {
    const target = this.state.folders.find((f) => f.id === folderId);
    if (!target) throw new IpcError('not_found', `文件夹不存在: ${folderId}`);
    const prevSet = new Set(target.addonIds);
    const rawSet = new Set(addonIds);
    const removedMembers = new Set<string>();
    const expandableBundles: BundleRecord[] = [];
    for (const b of this.state.bundles) {
      if (b.memberAddonIds.length < 2) continue;
      const anyRemoved = b.memberAddonIds.some((id) => prevSet.has(id) && !rawSet.has(id));
      const anyAdded = b.memberAddonIds.some((id) => !prevSet.has(id) && rawSet.has(id));
      if (anyRemoved && !anyAdded) {
        for (const m of b.memberAddonIds) removedMembers.add(m);
      } else {
        expandableBundles.push(b);
      }
    }
    const nextIds = expandBundleAddonIds(
      addonIds.filter((id) => !removedMembers.has(id)),
      expandableBundles,
    );
    const nextSet = new Set(nextIds);
    for (const f of this.state.folders) {
      if (f.id === folderId) f.addonIds = nextIds;
      else f.addonIds = f.addonIds.filter((id) => !nextSet.has(id));
    }
    this.alignBundleFolders();
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return structuredClone(this.state.folders.find((f) => f.id === folderId)!);
  }

  async toggleFolder(folderId: string, enabled: boolean): Promise<FolderToggleReport> {
    const { foldersById, addonsById } = this.buildVirtualFolders();
    if (!foldersById.has(folderId)) throw new IpcError('not_found', `文件夹不存在: ${folderId}`);
    const scope = this.outerLockstep(folderId, foldersById) ?? folderId;
    if (!enabled) return this.finishDisablePlan(scope, foldersById, addonsById);

    const pinned = new Map<string, ReturnType<PreviewEngine['folderLogicalEntries']>[number]>();
    this.pinSingleAncestors(folderId, scope, foldersById, pinned);
    return this.planEnableScope(scope, foldersById, addonsById, {
      pinned: pinned.size > 0 ? pinned : undefined,
    });
  }

  async toggleAddonsInFolder(
    folderId: string,
    addonIds: string[],
    enabled: boolean,
  ): Promise<FolderToggleReport> {
    const { foldersById, addonFolder, addonsById } = this.buildVirtualFolders();
    const folder = foldersById.get(folderId);
    if (!folder) throw new IpcError('not_found', `文件夹不存在: ${folderId}`);

    const outerLock = this.outerLockstep(folderId, foldersById);
    if (!enabled && (folder.mode === 'lockstep' || outerLock)) {
      return this.finishDisablePlan(outerLock ?? folderId, foldersById, addonsById);
    }

    const subtreeFolders = collectDescendantFolderIds(folderId, Array.from(foldersById.values()));
    const subtreePool = new Set<string>();
    for (const fid of subtreeFolders) {
      for (const aid of foldersById.get(fid)?.addonIds ?? []) subtreePool.add(aid);
    }
    const scopedBundles = this.state.bundles
      .map((b) => ({ ...b, memberAddonIds: b.memberAddonIds.filter((id) => subtreePool.has(id)) }))
      .filter((b) => b.memberAddonIds.length >= 2);
    const expandedIds = expandBundleAddonIds(
      addonIds.filter((id) => subtreePool.has(id)),
      scopedBundles,
    );

    const targetLoading: string[] = [];
    const skippedWorkshop: string[] = [];
    for (const aid of expandedIds) {
      const a = addonsById.get(aid);
      if (a?.installState !== 'installed') continue;
      if (a.primaryDir === 'loading') targetLoading.push(aid);
      else if (a.primaryDir === 'workshop' && a.enabled !== enabled) skippedWorkshop.push(aid);
    }

    if (!enabled) {
      const toDisable = targetLoading.filter((id) => addonsById.get(id)?.enabled);
      const rememberUpdates: Array<[string, string[]]> = [];
      this.recordDisabledSingleRemembers(toDisable, foldersById, addonsById, rememberUpdates);
      return this.applyFolderToggles(folderId, [], toDisable, [], skippedWorkshop, rememberUpdates);
    }

    if (targetLoading.length === 0) {
      if (folder.mode === 'lockstep' && skippedWorkshop.length === 0) {
        return this.toggleFolder(folderId, true);
      }
      return this.applyFolderToggles(outerLock ?? folderId, [], [], [], skippedWorkshop);
    }

    const firstTarget = targetLoading[0];
    const leafId = addonFolder.get(firstTarget) ?? folderId;
    const leafLock = this.outerLockstep(leafId, foldersById);
    const leafMode = foldersById.get(leafId)?.mode;
    const leafIsSingle = leafMode === 'single' || leafMode === 'single_random';

    if (!leafLock && !leafIsSingle && leafId === folderId) {
      return this.finishEnablePlan(
        folderId,
        targetLoading,
        [],
        skippedWorkshop,
        new Set(),
        false,
        foldersById,
        addonsById,
      );
    }

    const scope = leafLock ?? folderId;
    const pinned = new Map<string, ReturnType<PreviewEngine['folderLogicalEntries']>[number]>();
    if (leafIsSingle) {
      const match = this.folderLogicalEntries(leafId, foldersById, addonsById).find((e) =>
        e.loadingIds.includes(firstTarget),
      );
      if (match) pinned.set(leafId, match);
    }
    const hasSingleBetween = this.pinSingleAncestors(leafId, scope, foldersById, pinned);
    return this.planEnableScope(
      scope,
      foldersById,
      addonsById,
      {
        pinned: pinned.size > 0 ? pinned : undefined,
        normalLeafTargets:
          !leafIsSingle && hasSingleBetween && leafMode === 'normal'
            ? { leafId, targets: new Set(targetLoading) }
            : undefined,
      },
      skippedWorkshop,
    );
  }

  async rollRandomFolder(folderId: string): Promise<FolderToggleReport> {
    const { foldersById, addonsById } = this.buildVirtualFolders();
    const folder = foldersById.get(folderId);
    if (!folder) throw new IpcError('not_found', `文件夹不存在: ${folderId}`);
    if (folder.mode !== 'single_random' && folder.mode !== 'single') {
      throw new IpcError('invalid_input', '仅单选或随机单选文件夹支持随机抽取');
    }
    const entries = this.folderLogicalEntries(folderId, foldersById, addonsById);
    if (entries.length === 0) {
      const skipped = this.subtreeDirIds(folderId, 'workshop', foldersById, addonsById).filter(
        (id) => addonsById.get(id)?.enabled,
      );
      return this.applyFolderToggles(folderId, [], [], [], skipped);
    }
    const scope = this.outerLockstep(folderId, foldersById) ?? folderId;
    const inactive = entries.filter((e) => !e.loadingIds.some((id) => addonsById.get(id)?.enabled));
    const pool = entries.length >= 2 && inactive.length > 0 ? inactive : entries;
    const chosen = pool[Math.floor(Math.random() * pool.length)];
    const pinned = new Map([[folderId, chosen]]);
    this.pinSingleAncestors(folderId, scope, foldersById, pinned);
    const rerollUnder = collectDescendantFolderIds(folderId, Array.from(foldersById.values()));
    return this.planEnableScope(scope, foldersById, addonsById, { rerollUnder, pinned });
  }

  async importCollectionToFolder(
    collectionId: string,
    parentId?: string | null,
  ): Promise<AddonFolder> {
    const col = this.state.collections.find((c) => c.collectionId === collectionId);
    if (!col) throw new IpcError('not_found', `未找到追踪合集 #${collectionId}`);
    const normalizedParent = parentId ?? null;
    const targetName = col.title.trim() || `Collection #${collectionId}`;
    const existing = sortFolders(this.state.folders).find(
      (f) =>
        (f.parentId ?? null) === normalizedParent &&
        f.name.toLowerCase() === targetName.toLowerCase(),
    );
    const folder =
      existing ??
      (await this.saveFolder({
        parentId: normalizedParent,
        name: targetName,
        mode: 'normal',
        note: `Steam Collection #${collectionId}`,
      }));

    const matchedIds: string[] = [];
    for (const wid of col.memberWorkshopIds) {
      for (const a of this.state.addons) {
        if (a.workshopId === wid && a.installState === 'installed') {
          matchedIds.push(a.id);
        }
      }
    }
    if (matchedIds.length > 0) {
      await this.moveAddonsToFolder(matchedIds, folder.id);
    }
    return structuredClone(this.state.folders.find((f) => f.id === folder.id)!);
  }

  async saveProfile(profile: LoadoutProfile): Promise<LoadoutProfile> {
    const idx = this.state.profiles.findIndex((p) => p.id === profile.id);
    if (idx >= 0) this.state.profiles[idx] = structuredClone(profile);
    else this.state.profiles.push(structuredClone(profile));
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return structuredClone(profile);
  }

  async deleteProfile(profileId: string): Promise<void> {
    this.state.profiles = this.state.profiles.filter((p) => p.id !== profileId);
    this.emit({ type: 'snapshot_updated', externalChange: false });
  }

  async applyProfile(profileId: string): Promise<ProfileApplyReport> {
    const profile = this.state.profiles.find((p) => p.id === profileId);
    if (!profile) throw new IpcError('not_found', `预设不存在: ${profileId}`);
    const desired = new Set(profile.enabledAddonIds);
    const byId = new Map(this.state.addons.map((a) => [a.id, a]));
    const missingAddons: string[] = [];
    const skippedWorkshopOnly: string[] = [];
    for (const aid of desired) {
      const found = byId.get(aid);
      if (!found || found.installState !== 'installed') {
        missingAddons.push(aid);
      }
    }
    let enabledCount = 0;
    let disabledCount = 0;
    const items: AddonBatchReport['items'] = [];
    for (const addon of this.state.addons) {
      if (addon.installState !== 'installed') continue;
      if (addon.primaryDir !== 'loading') {
        if (desired.has(addon.id) !== addon.enabled) {
          skippedWorkshopOnly.push(addon.id);
        }
        continue;
      }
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
      skippedWorkshopOnly,
      missingAddons,
      batch: { items },
    };
  }

  async setAddonLoadOrder(addonIds: string[]): Promise<LoadPriorityApplyReport> {
    const validIds = new Set(this.state.addons.map((a) => a.id));
    const deduped: string[] = [];
    const seen = new Set<string>();
    for (const id of addonIds) {
      if (validIds.has(id) && !seen.has(id)) {
        seen.add(id);
        deduped.push(id);
      }
    }
    this.customLoadOrder = deduped;
    this.state.loadPriority = this.buildLoadPriorityState();
    this.emit({ type: 'snapshot_updated', externalChange: false });
    const hasEnabledReal = this.state.addons.some(
      (a) => a.installState === 'installed' && a.enabled && seen.has(a.id),
    );
    const runningUnhooked =
      this.gameStatus.state !== 'stopped' &&
      this.gameStatus.state !== 'hook_ready' &&
      this.gameStatus.state !== 'error';
    return {
      orderedCount: deduped.length,
      addonlistSynced: true,
      appliedLive: this.gameStatus.state === 'hook_ready',
      requiresRestart: runningUnhooked && deduped.length > 0 && hasEnabledReal,
      warnings: [],
    };
  }

  async resetAddonLoadOrder(): Promise<LoadPriorityState> {
    this.customLoadOrder = [];
    this.state.loadPriority = this.buildLoadPriorityState();
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return structuredClone(this.state.loadPriority);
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

  async getLocalFilterStatus(): Promise<LocalFilterStatus> {
    return structuredClone({
      ...this.filterStatus,
      configured: Boolean(this.state.config.filter.localCommand.trim()),
      cacheGeneration: this.cacheGeneration,
    });
  }

  async testLocalFilterCommand(
    command: string,
    workingDir?: string | null,
  ): Promise<LocalFilterStatus> {
    const trimmedCmd = command.trim();
    if (!trimmedCmd) {
      throw new IpcError('config', '未配置本地过滤启动命令');
    }
    const trimmedCwd = workingDir?.trim() || '';
    const matchesRunning =
      this.filterStatus.serviceState === 'running' &&
      trimmedCmd === this.state.config.filter.localCommand.trim() &&
      trimmedCwd === (this.state.config.filter.localWorkingDir?.trim() || '');
    return {
      configured: true,
      serviceState: matchesRunning ? 'running' : 'stopped',
      runningPid: matchesRunning ? this.filterStatus.runningPid : undefined,
      modelName: 'Left4FiltersModel',
      modelVersion: '1.1.0',
      visionProvider: 'CPUExecutionProvider',
      cacheGeneration: this.cacheGeneration,
    };
  }

  async startLocalFilterService(): Promise<LocalFilterStatus> {
    this.filterStatus.configured = true;
    this.filterStatus.serviceState = 'running';
    this.filterStatus.runningPid = 48210;
    const status = await this.getLocalFilterStatus();
    this.emit({ type: 'local_filter_status_changed', status });
    return status;
  }

  async stopLocalFilterService(): Promise<LocalFilterStatus> {
    this.filterStatus.serviceState = 'stopped';
    this.filterStatus.runningPid = undefined;
    const status = await this.getLocalFilterStatus();
    this.emit({ type: 'local_filter_status_changed', status });
    return status;
  }

  async evaluateFilterItems(
    targets: FilterEvaluationTarget[],
    _automatic = false,
  ): Promise<FilterEvaluationBatchResponse> {
    const policySignature = computeFilterPolicySignature(this.state.config.filter);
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
