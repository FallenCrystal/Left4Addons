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
  private listeners = new Set<EventHandler>();

  reset(): void {
    this.state = createInitialSnapshot();
    this.filterStatus = createInitialFilterStatus();
    this.gameStatus = createDefaultGameInstanceStatus();
    this.cacheGeneration = 0;
    this.folderLastEnabled.clear();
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
    this.state.filterPolicySignature = computeFilterPolicySignature(this.state.config.filter);
    this.state.filterCacheGeneration = this.cacheGeneration;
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
    for (const b of this.state.bundles) {
      if (b.memberAddonIds.length < 2) continue;
      let winningFolder: AddonFolder | undefined;
      let bestCount = 0;
      for (const f of this.state.folders) {
        const count = b.memberAddonIds.filter((id) => f.addonIds.includes(id)).length;
        if (count > bestCount) {
          bestCount = count;
          winningFolder = f;
        }
      }
      if (!winningFolder) continue;
      const memberSet = new Set(b.memberAddonIds);
      for (const f of this.state.folders) {
        if (f.id !== winningFolder.id) {
          f.addonIds = f.addonIds.filter((id) => !memberSet.has(id));
        }
      }
      for (const id of b.memberAddonIds) {
        if (!winningFolder.addonIds.includes(id)) winningFolder.addonIds.push(id);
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

  private subtreeDirIds(rootId: string, dir: AddonDirType): string[] {
    const addonsById = new Map(this.state.addons.map((a) => [a.id, a]));
    const subtree = collectDescendantFolderIds(rootId, this.state.folders);
    const out: string[] = [];
    const seen = new Set<string>();
    for (const f of this.state.folders) {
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
  ): Array<{ kind: 'addon' | 'bundle' | 'subfolder'; folderId?: string; loadingIds: string[] }> {
    const folder = this.state.folders.find((f) => f.id === folderId);
    if (!folder) return [];
    const addonsById = new Map(this.state.addons.map((a) => [a.id, a]));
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
    for (const child of this.state.folders.filter((f) => (f.parentId ?? null) === folderId)) {
      const childLoading = this.subtreeDirIds(child.id, 'loading');
      if (childLoading.length > 0) {
        entries.push({ kind: 'subfolder', folderId: child.id, loadingIds: childLoading });
      }
    }
    return entries;
  }

  private selectEnableSubtree(
    folderId: string,
    rerollRandom = false,
    overrideByFolder?: ReadonlyMap<string, string[]>,
  ): string[] {
    const folder = this.state.folders.find((f) => f.id === folderId);
    if (!folder) return [];
    const override = overrideByFolder?.get(folderId);
    if (override) {
      this.folderLastEnabled.set(folderId, [...override]);
      return [...override];
    }
    const addonsById = new Map(this.state.addons.map((a) => [a.id, a]));
    if (folder.mode === 'normal' || folder.mode === 'lockstep') {
      const out = folder.addonIds.filter((id) => {
        const a = addonsById.get(id);
        return a?.installState === 'installed' && a.primaryDir === 'loading';
      });
      for (const child of this.state.folders.filter((f) => (f.parentId ?? null) === folderId)) {
        out.push(...this.selectEnableSubtree(child.id, rerollRandom, overrideByFolder));
      }
      return Array.from(new Set(out));
    }
    const entries = this.folderLogicalEntries(folderId);
    if (entries.length === 0) return [];

    let chosen = entries[0];
    if (rerollRandom && folder.mode === 'single_random') {
      const inactive = entries.filter((e) => !e.loadingIds.some((id) => addonsById.get(id)?.enabled));
      const pool = entries.length >= 2 && inactive.length > 0 ? inactive : entries;
      chosen = pool[Math.floor(Math.random() * pool.length)];
    } else {
      let chosenIdx = entries.findIndex((e) =>
        e.loadingIds.some((id) => addonsById.get(id)?.enabled),
      );
      if (chosenIdx < 0) {
        const remembered = new Set(this.folderLastEnabled.get(folderId) ?? []);
        if (remembered.size > 0) {
          chosenIdx = entries.findIndex((e) => e.loadingIds.some((id) => remembered.has(id)));
        }
      }
      if (chosenIdx < 0) {
        chosenIdx =
          folder.mode === 'single_random' ? Math.floor(Math.random() * entries.length) : 0;
      }
      chosen = entries[chosenIdx];
    }

    const picked =
      chosen.kind === 'subfolder' && chosen.folderId
        ? this.selectEnableSubtree(chosen.folderId, rerollRandom, overrideByFolder)
        : chosen.loadingIds;
    this.folderLastEnabled.set(folderId, [...picked]);
    return picked;
  }

  private findOutermostLockstepAncestor(folderId: string): string | null {
    const byId = new Map(this.state.folders.map((f) => [f.id, f]));
    let curr: AddonFolder | undefined = byId.get(folderId);
    let outermost: string | null = null;
    const seen = new Set<string>();
    while (curr && !seen.has(curr.id)) {
      seen.add(curr.id);
      if (curr.mode === 'lockstep') outermost = curr.id;
      curr = curr.parentId ? byId.get(curr.parentId) : undefined;
    }
    return outermost;
  }

  private disableAncestorSingleSiblings(folderId: string, selectedSet: Set<string>): string[] {
    const byId = new Map(this.state.folders.map((f) => [f.id, f]));
    const addonsById = new Map(this.state.addons.map((a) => [a.id, a]));
    const toDisable: string[] = [];
    let currId = folderId;
    const seen = new Set<string>();
    while (true) {
      const parentId = byId.get(currId)?.parentId;
      if (!parentId || seen.has(parentId)) break;
      seen.add(parentId);
      const ancestor = byId.get(parentId);
      if (ancestor && (ancestor.mode === 'single' || ancestor.mode === 'single_random')) {
        if (selectedSet.size > 0) {
          this.folderLastEnabled.set(parentId, Array.from(selectedSet));
        }
        for (const aid of ancestor.addonIds) {
          const a = addonsById.get(aid);
          if (
            a?.installState === 'installed' &&
            a.primaryDir === 'loading' &&
            a.enabled &&
            !selectedSet.has(aid)
          ) {
            toDisable.push(aid);
          }
        }
        for (const sib of this.state.folders.filter(
          (f) => (f.parentId ?? null) === parentId && f.id !== currId,
        )) {
          for (const aid of this.subtreeDirIds(sib.id, 'loading')) {
            if (addonsById.get(aid)?.enabled && !selectedSet.has(aid)) {
              toDisable.push(aid);
            }
          }
        }
      }
      currId = parentId;
    }
    return toDisable;
  }

  private applyFolderToggles(
    folderId: string,
    toEnable: string[],
    toDisable: string[],
    selectedAddonIds: string[],
    skippedWorkshopOnly: string[],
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
      for (const child of this.state.folders) {
        if ((child.parentId ?? null) === folderId) {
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
    const removedBundles = new Set<string>();
    for (const b of this.state.bundles) {
      if (
        b.memberAddonIds.length >= 2 &&
        b.memberAddonIds.some((id) => prevSet.has(id)) &&
        !b.memberAddonIds.every((id) => rawSet.has(id))
      ) {
        for (const m of b.memberAddonIds) removedBundles.add(m);
      }
    }
    const nextIds = expandBundleAddonIds(
      addonIds.filter((id) => !removedBundles.has(id)),
      this.state.bundles,
    );
    const nextSet = new Set(nextIds);
    for (const f of this.state.folders) {
      if (f.id === folderId) f.addonIds = nextIds;
      else f.addonIds = f.addonIds.filter((id) => !nextSet.has(id));
    }
    this.emit({ type: 'snapshot_updated', externalChange: false });
    return structuredClone(target);
  }

  async toggleFolder(folderId: string, enabled: boolean): Promise<FolderToggleReport> {
    const folder = this.state.folders.find((f) => f.id === folderId);
    if (!folder) throw new IpcError('not_found', `文件夹不存在: ${folderId}`);
    const addonsById = new Map(this.state.addons.map((a) => [a.id, a]));
    const subtreeLoading = this.subtreeDirIds(folderId, 'loading');
    const skipped = this.subtreeDirIds(folderId, 'workshop').filter(
      (id) => Boolean(addonsById.get(id)?.enabled) !== enabled,
    );

    if (!enabled) {
      for (const fid of collectDescendantFolderIds(folderId, this.state.folders)) {
        const f = this.state.folders.find((entry) => entry.id === fid);
        if (f && (f.mode === 'single' || f.mode === 'single_random')) {
          const active = this.subtreeDirIds(fid, 'loading').filter((id) => addonsById.get(id)?.enabled);
          if (active.length > 0) this.folderLastEnabled.set(fid, active);
        }
      }
      return this.applyFolderToggles(folderId, [], subtreeLoading, [], skipped);
    }

    const selected = this.selectEnableSubtree(folderId);
    const selectedSet = new Set(selected);
    const toDisable = [
      ...subtreeLoading.filter((id) => !selectedSet.has(id)),
      ...this.disableAncestorSingleSiblings(folderId, selectedSet),
    ];
    return this.applyFolderToggles(folderId, selected, toDisable, selected, skipped);
  }

  async toggleAddonsInFolder(
    folderId: string,
    addonIds: string[],
    enabled: boolean,
  ): Promise<FolderToggleReport> {
    const folder = this.state.folders.find((f) => f.id === folderId);
    if (!folder) throw new IpcError('not_found', `文件夹不存在: ${folderId}`);
    const outerLockstep = this.findOutermostLockstepAncestor(folderId);
    if (folder.mode === 'lockstep' || (!enabled && outerLockstep)) {
      return this.toggleFolder(outerLockstep ?? folderId, enabled);
    }

    const addonsById = new Map(this.state.addons.map((a) => [a.id, a]));
    const expandedIds = expandBundleAddonIds(addonIds, this.state.bundles);
    const targetLoading = expandedIds.filter((id) => {
      const a = addonsById.get(id);
      return a?.installState === 'installed' && a.primaryDir === 'loading';
    });
    const skipped = [...expandedIds];
    if (folder.mode === 'single' || folder.mode === 'single_random') {
      if (enabled) skipped.push(...this.subtreeDirIds(folderId, 'workshop'));
    }
    const skippedWorkshop = Array.from(new Set(skipped)).filter((id) => {
      const a = addonsById.get(id);
      return (
        a?.installState === 'installed' &&
        a.primaryDir === 'workshop' &&
        (folder.mode === 'normal' ? a.enabled !== enabled : !enabled ? !a.enabled : true)
      );
    });

    if (folder.mode === 'single' || folder.mode === 'single_random') {
      if (enabled) {
        if (targetLoading.length === 0) {
          return this.applyFolderToggles(folderId, [], [], [], skippedWorkshop);
        }
        this.folderLastEnabled.set(folderId, targetLoading);
        if (outerLockstep) {
          const selected = this.selectEnableSubtree(
            outerLockstep,
            false,
            new Map([[folderId, targetLoading]]),
          );
          const selectedSet = new Set(selected);
          const toDisable = [
            ...this.subtreeDirIds(outerLockstep, 'loading').filter((id) => !selectedSet.has(id)),
            ...this.disableAncestorSingleSiblings(outerLockstep, selectedSet),
          ];
          return this.applyFolderToggles(folderId, selected, toDisable, selected, skippedWorkshop);
        }
        const targetSet = new Set(targetLoading);
        const toDisable = [
          ...this.subtreeDirIds(folderId, 'loading').filter((id) => !targetSet.has(id)),
          ...this.disableAncestorSingleSiblings(folderId, targetSet),
        ];
        return this.applyFolderToggles(folderId, targetLoading, toDisable, targetLoading, skippedWorkshop);
      }
      const active = targetLoading.filter((id) => addonsById.get(id)?.enabled);
      if (active.length > 0) this.folderLastEnabled.set(folderId, active);
      return this.applyFolderToggles(folderId, [], targetLoading, [], skippedWorkshop);
    }

    // Normal mode
    if (enabled) {
      const targetSet = new Set(targetLoading);
      return this.applyFolderToggles(
        folderId,
        targetLoading,
        this.disableAncestorSingleSiblings(folderId, targetSet),
        targetLoading,
        skippedWorkshop,
      );
    }
    return this.applyFolderToggles(folderId, [], targetLoading, [], skippedWorkshop);
  }

  async rollRandomFolder(folderId: string): Promise<FolderToggleReport> {
    const folder = this.state.folders.find((f) => f.id === folderId);
    if (!folder) throw new IpcError('not_found', `文件夹不存在: ${folderId}`);
    if (folder.mode !== 'single_random' && folder.mode !== 'single') {
      throw new IpcError('invalid_input', '仅单选或随机单选文件夹支持随机抽取');
    }
    const addonsById = new Map(this.state.addons.map((a) => [a.id, a]));
    const entries = this.folderLogicalEntries(folderId);
    if (entries.length === 0) {
      return this.applyFolderToggles(folderId, [], [], [], []);
    }
    const inactive = entries.filter((e) => !e.loadingIds.some((id) => addonsById.get(id)?.enabled));
    const pool = entries.length >= 2 && inactive.length > 0 ? inactive : entries;
    const chosen = pool[Math.floor(Math.random() * pool.length)];
    const selected =
      chosen.kind === 'subfolder' && chosen.folderId
        ? this.selectEnableSubtree(chosen.folderId, true)
        : chosen.loadingIds;
    const selectedSet = new Set(selected);
    this.folderLastEnabled.set(folderId, [...selected]);
    const toDisable = [
      ...this.subtreeDirIds(folderId, 'loading').filter((id) => !selectedSet.has(id)),
      ...this.disableAncestorSingleSiblings(folderId, selectedSet),
    ];
    const skipped = this.subtreeDirIds(folderId, 'workshop').filter(
      (id) => addonsById.get(id)?.enabled && !selectedSet.has(id),
    );
    return this.applyFolderToggles(folderId, selected, toDisable, selected, skipped);
  }

  async importCollectionToFolder(
    collectionId: string,
    parentId?: string | null,
  ): Promise<AddonFolder> {
    const col = this.state.collections.find((c) => c.collectionId === collectionId);
    if (!col) throw new IpcError('not_found', `未找到追踪合集 #${collectionId}`);
    const normalizedParent = parentId ?? null;
    const existing = this.state.folders.find(
      (f) =>
        (f.parentId ?? null) === normalizedParent &&
        f.name.toLowerCase() === col.title.trim().toLowerCase(),
    );
    const folder =
      existing ??
      (await this.saveFolder({
        parentId: normalizedParent,
        name: col.title.trim() || `Collection #${collectionId}`,
        mode: 'normal',
        note: `Steam Collection #${collectionId}`,
      }));

    const widToId = new Map<string, string>();
    for (const a of this.state.addons) {
      if (a.workshopId) widToId.set(a.workshopId, a.id);
    }
    const matchedIds = col.memberWorkshopIds
      .map((wid) => widToId.get(wid))
      .filter((id): id is string => Boolean(id));
    if (matchedIds.length > 0) {
      await this.moveAddonsToFolder(matchedIds, folder.id);
    }
    return structuredClone(this.state.folders.find((f) => f.id === folder.id)!);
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
      if (addon.installState !== 'installed' || addon.primaryDir !== 'loading') continue;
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
