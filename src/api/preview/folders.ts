import {
  IpcError,
  type AddonBatchReport,
  type AddonFolder,
  type BundleRecord,
  type FolderDeletePolicy,
  type FolderToggleReport,
  type SaveFolderRequest,
} from '../ipc';
import {
  collectDescendantFolderIds,
  expandBundleAddonIds,
  sortFolders,
} from '../../components/views/organize/treeHelpers';
import type { PreviewContext } from './context';

function assertValidFolderParent(
  ctx: PreviewContext,
  folderId: string,
  parentId?: string | null,
): void {
  if (!parentId) return;
  if (parentId === folderId) throw new IpcError('invalid_input', '不能将文件夹移动到自身下');
  if (!ctx.state.folders.some((f) => f.id === parentId)) {
    throw new IpcError('not_found', `父文件夹不存在: ${parentId}`);
  }
  if (collectDescendantFolderIds(folderId, ctx.state.folders).has(parentId)) {
    throw new IpcError('invalid_input', '不能将文件夹移动到其子文件夹下');
  }
}

function nextSiblingOrder(ctx: PreviewContext, parentId: string | null, excludeId: string): number {
  let maxOrder = -1;
  for (const f of ctx.state.folders) {
    if ((f.parentId ?? null) === parentId && f.id !== excludeId && f.sortOrder > maxOrder) {
      maxOrder = f.sortOrder;
    }
  }
  return maxOrder + 1;
}

function requireFolder(ctx: PreviewContext, folderId: string): AddonFolder {
  const folder = ctx.state.folders.find((f) => f.id === folderId);
  if (!folder) throw new IpcError('not_found', `文件夹不存在: ${folderId}`);
  return folder;
}

function collectSubtreeAddons(ctx: PreviewContext, folderId: string) {
  const subtree = collectDescendantFolderIds(folderId, ctx.state.folders);
  const byId = ctx.addonMap();
  const pool = new Set<string>();
  const loadingIds: string[] = [];
  const workshopIds: string[] = [];
  for (const f of ctx.state.folders) {
    if (!subtree.has(f.id)) continue;
    for (const aid of f.addonIds) {
      if (pool.has(aid)) continue;
      pool.add(aid);
      const addon = byId.get(aid);
      if (addon?.installState !== 'installed') continue;
      if (addon.primaryDir === 'loading') loadingIds.push(aid);
      else if (addon.primaryDir === 'workshop') workshopIds.push(aid);
    }
  }
  return { byId, pool, loadingIds, workshopIds };
}

function groupLoadingEntries(ctx: PreviewContext, loadingIds: string[]): string[][] {
  const loadingSet = new Set(loadingIds);
  const grouped = new Set<string>();
  const entries: string[][] = [];
  for (const aid of loadingIds) {
    if (grouped.has(aid)) continue;
    const bundle = ctx.state.bundles.find(
      (b) => b.memberAddonIds.length >= 2 && b.memberAddonIds.includes(aid),
    );
    const members = bundle
      ? bundle.memberAddonIds.filter((id) => loadingSet.has(id))
      : [aid];
    for (const id of members) grouped.add(id);
    entries.push(members);
  }
  return entries;
}

function applyToggleReport(
  ctx: PreviewContext,
  folderId: string,
  toEnable: string[],
  toDisable: string[],
  selectedAddonIds: string[],
  skippedWorkshopOnly: string[],
): FolderToggleReport {
  const byId = ctx.addonMap();
  const items: AddonBatchReport['items'] = [];
  let enabledCount = 0;
  let disabledCount = 0;
  for (const id of toEnable) {
    const addon = byId.get(id);
    if (addon && !addon.enabled) {
      addon.enabled = true;
      enabledCount += 1;
      items.push({ addonId: id, status: 'applied' });
    }
  }
  for (const id of toDisable) {
    const addon = byId.get(id);
    if (addon && addon.enabled) {
      addon.enabled = false;
      disabledCount += 1;
      items.push({ addonId: id, status: 'applied' });
    }
  }
  if (items.length > 0) ctx.emitSnapshotUpdated();
  return {
    folderId,
    enabledCount,
    disabledCount,
    selectedAddonIds,
    skippedWorkshopOnly,
    batch: { items },
  };
}

export function saveFolder(ctx: PreviewContext, request: SaveFolderRequest): AddonFolder {
  const name = request.name.trim();
  if (!name) throw new IpcError('invalid_input', '文件夹名称不能为空');
  const id = request.id?.trim() || `fld-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
  const parentId = request.parentId ?? null;
  assertValidFolderParent(ctx, id, parentId);

  const existingIdx = ctx.state.folders.findIndex((f) => f.id === id);
  const existing = existingIdx >= 0 ? ctx.state.folders[existingIdx] : undefined;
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
        : nextSiblingOrder(ctx, parentId, id)),
    addonIds: existing ? [...existing.addonIds] : [],
  };
  if (existingIdx >= 0) ctx.state.folders[existingIdx] = folder;
  else ctx.state.folders.push(folder);
  return ctx.commitValue(folder);
}

export function moveFolder(
  ctx: PreviewContext,
  folderId: string,
  parentId?: string | null,
  sortOrder?: number | null,
): AddonFolder {
  const folder = requireFolder(ctx, folderId);
  const nextParent = parentId ?? null;
  assertValidFolderParent(ctx, folderId, nextParent);
  const parentChanged = (folder.parentId ?? null) !== nextParent;
  folder.parentId = nextParent;
  folder.sortOrder =
    sortOrder ?? (parentChanged ? nextSiblingOrder(ctx, nextParent, folderId) : folder.sortOrder);
  return ctx.commitValue(folder);
}

export function deleteFolder(
  ctx: PreviewContext,
  folderId: string,
  policy: FolderDeletePolicy = 'promote_children',
): void {
  const target = requireFolder(ctx, folderId);
  if (policy === 'promote_children') {
    const nextParentId = target.parentId ?? null;
    let nextOrder = nextSiblingOrder(ctx, nextParentId, folderId);
    for (const sorted of sortFolders(
      ctx.state.folders.filter((f) => (f.parentId ?? null) === folderId),
    )) {
      const child = ctx.state.folders.find((f) => f.id === sorted.id);
      if (child) {
        child.parentId = nextParentId;
        child.sortOrder = nextOrder++;
      }
    }
    const parent = nextParentId ? ctx.state.folders.find((f) => f.id === nextParentId) : undefined;
    if (parent) {
      parent.addonIds = Array.from(new Set([...parent.addonIds, ...target.addonIds]));
    }
    ctx.state.folders = ctx.state.folders.filter((f) => f.id !== folderId);
  } else {
    const toRemove = collectDescendantFolderIds(folderId, ctx.state.folders);
    ctx.state.folders = ctx.state.folders.filter((f) => !toRemove.has(f.id));
  }
  ctx.emitSnapshotUpdated();
}

export function moveAddonsToFolder(
  ctx: PreviewContext,
  addonIds: string[],
  folderId?: string | null,
): void {
  const target = folderId ? requireFolder(ctx, folderId) : undefined;
  const expandedIds = expandBundleAddonIds(addonIds, ctx.state.bundles);
  const idSet = new Set(expandedIds);
  for (const f of ctx.state.folders) {
    f.addonIds = f.addonIds.filter((id) => !idSet.has(id));
  }
  if (target) {
    for (const id of expandedIds) {
      if (!target.addonIds.includes(id)) target.addonIds.push(id);
    }
  }
  ctx.emitSnapshotUpdated();
}

export function setFolderAddons(
  ctx: PreviewContext,
  folderId: string,
  addonIds: string[],
): AddonFolder {
  const target = requireFolder(ctx, folderId);
  const prevSet = new Set(target.addonIds);
  const rawSet = new Set(addonIds);
  const removedMembers = new Set<string>();
  const expandableBundles: BundleRecord[] = [];
  for (const b of ctx.state.bundles) {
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
  for (const f of ctx.state.folders) {
    if (f.id === folderId) f.addonIds = nextIds;
    else f.addonIds = f.addonIds.filter((id) => !nextSet.has(id));
  }
  ctx.alignBundleFolders();
  return ctx.commitValue(requireFolder(ctx, folderId));
}

export function toggleFolder(
  ctx: PreviewContext,
  folderId: string,
  enabled: boolean,
): FolderToggleReport {
  const folder = requireFolder(ctx, folderId);
  const { byId, loadingIds, workshopIds } = collectSubtreeAddons(ctx, folderId);
  const skippedWorkshop = workshopIds.filter((id) => byId.get(id)?.enabled !== enabled);
  if (!enabled) {
    return applyToggleReport(ctx, folderId, [], loadingIds, [], skippedWorkshop);
  }
  if (folder.mode === 'single' || folder.mode === 'single_random') {
    const entries = groupLoadingEntries(ctx, loadingIds);
    if (entries.length === 0) return applyToggleReport(ctx, folderId, [], [], [], skippedWorkshop);
    const chosen =
      folder.mode === 'single_random'
        ? entries[Math.floor(Math.random() * entries.length)]
        : entries[0];
    const chosenSet = new Set(chosen);
    return applyToggleReport(
      ctx,
      folderId,
      chosen,
      loadingIds.filter((id) => !chosenSet.has(id)),
      chosen,
      skippedWorkshop,
    );
  }
  return applyToggleReport(ctx, folderId, loadingIds, [], loadingIds, skippedWorkshop);
}

export function toggleAddonsInFolder(
  ctx: PreviewContext,
  folderId: string,
  addonIds: string[],
  enabled: boolean,
): FolderToggleReport {
  const folder = requireFolder(ctx, folderId);
  const { byId, pool, loadingIds } = collectSubtreeAddons(ctx, folderId);
  const scopedBundles = ctx.state.bundles
    .map((b) => ({ ...b, memberAddonIds: b.memberAddonIds.filter((id) => pool.has(id)) }))
    .filter((b) => b.memberAddonIds.length >= 2);
  const expanded = expandBundleAddonIds(
    addonIds.filter((id) => pool.has(id)),
    scopedBundles,
  );
  const targetLoading: string[] = [];
  const skippedWorkshop: string[] = [];
  for (const id of expanded) {
    const addon = byId.get(id);
    if (addon?.installState !== 'installed') continue;
    if (addon.primaryDir === 'loading') targetLoading.push(id);
    else if (addon.primaryDir === 'workshop' && addon.enabled !== enabled) skippedWorkshop.push(id);
  }
  if (!enabled) {
    const toDisable = folder.mode === 'lockstep' ? loadingIds : targetLoading;
    return applyToggleReport(ctx, folderId, [], toDisable, [], skippedWorkshop);
  }
  const isSingle = folder.mode === 'single' || folder.mode === 'single_random';
  const targetSet = new Set(targetLoading);
  const toDisable = isSingle ? loadingIds.filter((id) => !targetSet.has(id)) : [];
  return applyToggleReport(ctx, folderId, targetLoading, toDisable, targetLoading, skippedWorkshop);
}

export function rollRandomFolder(ctx: PreviewContext, folderId: string): FolderToggleReport {
  const folder = requireFolder(ctx, folderId);
  if (folder.mode !== 'single_random' && folder.mode !== 'single') {
    throw new IpcError('invalid_input', '仅单选或随机单选文件夹支持随机抽取');
  }
  const { byId, loadingIds, workshopIds } = collectSubtreeAddons(ctx, folderId);
  const entries = groupLoadingEntries(ctx, loadingIds);
  if (entries.length === 0) {
    return applyToggleReport(
      ctx,
      folderId,
      [],
      [],
      [],
      workshopIds.filter((id) => byId.get(id)?.enabled),
    );
  }
  const inactive = entries.filter((e) => !e.some((id) => byId.get(id)?.enabled));
  const pool = entries.length >= 2 && inactive.length > 0 ? inactive : entries;
  const chosen = pool[Math.floor(Math.random() * pool.length)];
  const chosenSet = new Set(chosen);
  return applyToggleReport(
    ctx,
    folderId,
    chosen,
    loadingIds.filter((id) => !chosenSet.has(id)),
    chosen,
    [],
  );
}

export function importCollectionToFolder(
  ctx: PreviewContext,
  collectionId: string,
  parentId?: string | null,
): AddonFolder {
  const col = ctx.state.collections.find((c) => c.collectionId === collectionId);
  if (!col) throw new IpcError('not_found', `未找到追踪合集 #${collectionId}`);
  const normalizedParent = parentId ?? null;
  const targetName = col.title.trim() || `Collection #${collectionId}`;
  const existing = sortFolders(ctx.state.folders).find(
    (f) =>
      (f.parentId ?? null) === normalizedParent &&
      f.name.toLowerCase() === targetName.toLowerCase(),
  );
  const folder =
    existing ??
    saveFolder(ctx, {
      parentId: normalizedParent,
      name: targetName,
      mode: 'normal',
      note: `Steam Collection #${collectionId}`,
    });

  const matchedIds = ctx.state.addons
    .filter(
      (a) =>
        a.installState === 'installed' &&
        a.workshopId !== undefined &&
        col.memberWorkshopIds.includes(a.workshopId),
    )
    .map((a) => a.id);
  if (matchedIds.length > 0) {
    moveAddonsToFolder(ctx, matchedIds, folder.id);
  }
  return structuredClone(requireFolder(ctx, folder.id));
}
