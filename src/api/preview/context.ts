import {
  createDefaultGameInstanceStatus,
  type AddonBatchReport,
  type AddonOperationResult,
  type AddonSummary,
  type CoreEvent,
  type DashboardSnapshot,
  type GameInstanceStatus,
  type LoadPriorityState,
  type LocalFilterStatus,
} from '../ipc';
import { computeFilterPolicySignature } from '../../utils/contentFilter';
import { resolveBundleFolderId } from '../../components/views/organize/treeHelpers';
import { createInitialSnapshot } from './fixtures';

export type EventHandler = (ev: CoreEvent) => void;

export const DEFAULT_LOCAL_FILTER_META = {
  modelName: 'Left4FiltersModel',
  modelVersion: '1.1.0',
  visionProvider: 'CPUExecutionProvider',
} as const;

export function createInitialFilterStatus(): LocalFilterStatus {
  return {
    configured: true,
    serviceState: 'running',
    runningPid: 48210,
    ...DEFAULT_LOCAL_FILTER_META,
    stageMessage: 'Ready (browser preview)',
    cacheGeneration: 0,
  };
}

export class PreviewContext {
  state: DashboardSnapshot = createInitialSnapshot();
  filterStatus: LocalFilterStatus = createInitialFilterStatus();
  gameStatus: GameInstanceStatus = createDefaultGameInstanceStatus();
  cacheGeneration = 0;
  customLoadOrder: string[] = [];
  listeners = new Set<EventHandler>();

  reset(): void {
    this.state = createInitialSnapshot();
    this.filterStatus = createInitialFilterStatus();
    this.gameStatus = createDefaultGameInstanceStatus();
    this.cacheGeneration = 0;
    this.customLoadOrder = [];
    this.listeners.clear();
  }

  subscribe(handler: EventHandler): () => void {
    this.listeners.add(handler);
    return () => {
      this.listeners.delete(handler);
    };
  }

  emit(ev: CoreEvent): void {
    for (const h of this.listeners) {
      h(ev);
    }
  }

  emitSnapshotUpdated(): void {
    this.emit({ type: 'snapshot_updated', externalChange: false });
  }

  buildLoadPriorityState(): LoadPriorityState {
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

  getSnapshot(): DashboardSnapshot {
    this.state.filterPolicySignature = computeFilterPolicySignature(this.state.config.filter);
    this.state.filterCacheGeneration = this.cacheGeneration;
    this.state.loadPriority = this.buildLoadPriorityState();
    return structuredClone(this.state);
  }

  commitSnapshotUpdate(): DashboardSnapshot {
    this.emitSnapshotUpdated();
    return this.getSnapshot();
  }

  commitValue<T>(value: T): T {
    this.emitSnapshotUpdated();
    return structuredClone(value);
  }

  addonMap(): Map<string, AddonSummary> {
    return new Map(this.state.addons.map((a) => [a.id, a]));
  }

  alignBundleFolders(): void {
    const addonsById = this.addonMap();
    const addonToFolder = new Map<string, string>();
    for (const f of this.state.folders) {
      for (const id of f.addonIds) {
        if (!addonToFolder.has(id)) addonToFolder.set(id, f.id);
      }
    }
    for (const b of this.state.bundles) {
      if (b.memberAddonIds.length < 2) continue;
      const winningId = resolveBundleFolderId(b, addonsById, addonToFolder);
      const winningFolder = winningId
        ? this.state.folders.find((f) => f.id === winningId)
        : undefined;
      if (!winningId || !winningFolder) continue;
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

  notFoundItem(addonId: string): AddonOperationResult {
    return {
      addonId,
      status: 'failed',
      error: { code: 'not_found', message: 'Not found' },
    };
  }

  makeBatchReport(
    items: AddonOperationResult[],
    emitWhen: 'always' | 'if_applied' = 'always',
  ): AddonBatchReport {
    if (emitWhen === 'always' || items.some((item) => item.status === 'applied')) {
      this.emitSnapshotUpdated();
    }
    return { items };
  }

  batchMap<T>(
    entries: readonly T[],
    getAddonId: (entry: T) => string,
    onEntry: (entry: T, addon: AddonSummary | undefined, addonId: string) => AddonOperationResult,
    emitWhen: 'always' | 'if_applied' | 'none' = 'always',
  ): AddonBatchReport {
    const byId = this.addonMap();
    const items = entries.map((entry) => {
      const addonId = getAddonId(entry);
      return onEntry(entry, byId.get(addonId), addonId);
    });
    if (emitWhen === 'none') return { items };
    return this.makeBatchReport(items, emitWhen);
  }
}
