import {
  IpcError,
  type AddonSummary,
  type DependencyCheckResult,
  type SearchQuery,
  type SearchResponse,
  type SyncReport,
  type WorkshopItemRecord,
} from '../ipc';
import { extractWorkshopIdInput } from '../../utils/format';
import type { PreviewContext } from './context';
import { PREVIEW_CATALOG } from './fixtures';

export function syncWorkshop(ctx: PreviewContext): SyncReport {
  const now = new Date().toISOString();
  ctx.state.tasks.unshift({
    id: `task-sync-${Date.now()}`,
    kind: 'sync',
    status: 'completed',
    targetId: 'workshop-sync',
    progressPercent: 100,
    message: `${ctx.state.addons.length} items`,
    createdAt: now,
    updatedAt: now,
  });
  ctx.emitSnapshotUpdated();
  return {
    checkedItems: ctx.state.addons.length,
    updatesAvailable: [],
    removedUpstream: [],
    dependencyDiffs: [],
    obsoleteDependencies: [],
    collectionDiffs: [],
    warnings: [],
  };
}

export function searchWorkshop(_ctx: PreviewContext, query: SearchQuery): SearchResponse {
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

export function fetchWorkshopItem(_ctx: PreviewContext, workshopId: string): WorkshopItemRecord {
  const item = PREVIEW_CATALOG.find((entry) => entry.workshopId === workshopId.trim());
  if (!item) {
    throw new IpcError('not_found', `Workshop item ${workshopId} not found`);
  }
  return structuredClone(item);
}

export function checkWorkshopDependencies(
  _ctx: PreviewContext,
  workshopId: string,
): DependencyCheckResult {
  const item = PREVIEW_CATALOG.find((entry) => entry.workshopId === workshopId.trim());
  return {
    workshopId,
    authoritative: Boolean(item),
    dependencies: structuredClone(item?.dependencies ?? []),
  };
}

export function getSubscribedWorkshopIds(ctx: PreviewContext): string[] {
  return ctx.state.addons.map((a) => a.workshopId).filter((id): id is string => Boolean(id));
}

export function downloadWorkshopItem(
  ctx: PreviewContext,
  workshopId: string,
  _titleHint?: string,
): AddonSummary {
  const existingIdx = ctx.state.addons.findIndex((a) => a.workshopId === workshopId);
  const existing = existingIdx >= 0 ? ctx.state.addons[existingIdx] : undefined;
  if (existing && existing.installState === 'installed') {
    return structuredClone(existing);
  }
  const meta = fetchWorkshopItem(ctx, workshopId);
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
    currentPath: `${ctx.state.config.loadingDir}/${fileName}`,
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
    hasDummyBypass: ctx.state.config.enableDummyBypass,
    remoteStatus: 'active',
    remoteTimeUpdated: meta.timeUpdated ?? existing?.remoteTimeUpdated,
    localTimeUpdated: meta.timeUpdated ?? existing?.localTimeUpdated,
    updateAvailable: false,
    addonInfo: existing?.addonInfo ?? {
      addontitle: meta.title,
      addondescription: meta.description ?? '',
    },
  };
  if (existingIdx >= 0) ctx.state.addons[existingIdx] = addon;
  else ctx.state.addons.unshift(addon);
  return ctx.commitValue(addon);
}

export function updateWorkshopItem(
  ctx: PreviewContext,
  workshopId: string,
  titleHint?: string,
): AddonSummary {
  const existing = ctx.state.addons.find((a) => a.workshopId === workshopId);
  if (!existing) return downloadWorkshopItem(ctx, workshopId, titleHint);
  existing.updateAvailable = false;
  return ctx.commitValue(existing);
}

export function cancelDownload(_ctx: PreviewContext, _workshopId: string): boolean {
  return false;
}

export function clearTask(ctx: PreviewContext, taskId: string): boolean {
  const trimmed = taskId.trim();
  if (!trimmed) {
    throw new IpcError('invalid_input', 'Task ID cannot be empty');
  }
  const before = ctx.state.tasks.length;
  ctx.state.tasks = ctx.state.tasks.filter(
    (t) => !(t.id === trimmed && (t.status === 'completed' || t.status === 'failed' || t.status === 'cancelled')),
  );
  const removed = ctx.state.tasks.length < before;
  if (removed) ctx.emitSnapshotUpdated();
  return removed;
}

export function clearFinishedTasks(ctx: PreviewContext): number {
  const before = ctx.state.tasks.length;
  ctx.state.tasks = ctx.state.tasks.filter(
    (t) => t.status === 'queued' || t.status === 'running',
  );
  const removed = before - ctx.state.tasks.length;
  if (removed > 0) ctx.emitSnapshotUpdated();
  return removed;
}
