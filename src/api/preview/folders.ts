import {
  IpcError,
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
import {
  alignBundleFolders,
  applyFolderToggles,
  assertValidFolderParent,
  buildVirtualFolders,
  finishDisablePlan,
  finishEnablePlan,
  folderLogicalEntries,
  nextSiblingOrder,
  outerLockstep,
  pinSingleAncestors,
  planEnableScope,
  recordDisabledSingleRemembers,
  subtreeDirIds,
  type FolderLogicalEntry,
} from './folderPlanner';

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
  const folder = ctx.state.folders.find((f) => f.id === folderId);
  if (!folder) throw new IpcError('not_found', `文件夹不存在: ${folderId}`);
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
  const target = ctx.state.folders.find((f) => f.id === folderId);
  if (!target) throw new IpcError('not_found', `文件夹不存在: ${folderId}`);
  if (policy === 'promote_children') {
    const nextParentId = target.parentId ?? null;
    let nextOrder = nextSiblingOrder(ctx, nextParentId, folderId);
    const sortedChildren = sortFolders(
      ctx.state.folders.filter((f) => (f.parentId ?? null) === folderId),
    );
    for (const sorted of sortedChildren) {
      const child = ctx.state.folders.find((f) => f.id === sorted.id);
      if (child) {
        child.parentId = nextParentId;
        child.sortOrder = nextOrder++;
      }
    }
    if (nextParentId) {
      const parent = ctx.state.folders.find((f) => f.id === nextParentId);
      if (parent) {
        parent.addonIds = Array.from(new Set([...parent.addonIds, ...target.addonIds]));
      }
    }
    ctx.folderLastEnabled.delete(folderId);
    ctx.state.folders = ctx.state.folders.filter((f) => f.id !== folderId);
  } else {
    const toRemove = collectDescendantFolderIds(folderId, ctx.state.folders);
    for (const id of toRemove) ctx.folderLastEnabled.delete(id);
    ctx.state.folders = ctx.state.folders.filter((f) => !toRemove.has(f.id));
  }
  ctx.emitSnapshotUpdated();
}

export function moveAddonsToFolder(
  ctx: PreviewContext,
  addonIds: string[],
  folderId?: string | null,
): void {
  const targetId = folderId ?? null;
  const target = targetId ? ctx.state.folders.find((f) => f.id === targetId) : undefined;
  if (targetId && !target) {
    throw new IpcError('not_found', `文件夹不存在: ${targetId}`);
  }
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
  const target = ctx.state.folders.find((f) => f.id === folderId);
  if (!target) throw new IpcError('not_found', `文件夹不存在: ${folderId}`);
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
  alignBundleFolders(ctx);
  return ctx.commitValue(ctx.state.folders.find((f) => f.id === folderId)!);
}

export function toggleFolder(
  ctx: PreviewContext,
  folderId: string,
  enabled: boolean,
): FolderToggleReport {
  const { foldersById, addonsById } = buildVirtualFolders(ctx);
  if (!foldersById.has(folderId)) throw new IpcError('not_found', `文件夹不存在: ${folderId}`);
  const scope = outerLockstep(folderId, foldersById) ?? folderId;
  if (!enabled) return finishDisablePlan(ctx, scope, foldersById, addonsById);

  const pinned = new Map<string, FolderLogicalEntry>();
  pinSingleAncestors(folderId, scope, foldersById, pinned);
  return planEnableScope(ctx, scope, foldersById, addonsById, {
    pinned: pinned.size > 0 ? pinned : undefined,
  });
}

export function toggleAddonsInFolder(
  ctx: PreviewContext,
  folderId: string,
  addonIds: string[],
  enabled: boolean,
): FolderToggleReport {
  const { foldersById, addonFolder, addonsById } = buildVirtualFolders(ctx);
  const folder = foldersById.get(folderId);
  if (!folder) throw new IpcError('not_found', `文件夹不存在: ${folderId}`);

  const outerLock = outerLockstep(folderId, foldersById);
  if (!enabled && (folder.mode === 'lockstep' || outerLock)) {
    return finishDisablePlan(ctx, outerLock ?? folderId, foldersById, addonsById);
  }

  const subtreeFolders = collectDescendantFolderIds(folderId, Array.from(foldersById.values()));
  const subtreePool = new Set<string>();
  for (const fid of subtreeFolders) {
    for (const aid of foldersById.get(fid)?.addonIds ?? []) subtreePool.add(aid);
  }
  const scopedBundles = ctx.state.bundles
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
    recordDisabledSingleRemembers(toDisable, foldersById, addonsById, rememberUpdates);
    return applyFolderToggles(ctx, folderId, [], toDisable, [], skippedWorkshop, rememberUpdates);
  }

  if (targetLoading.length === 0) {
    if (folder.mode === 'lockstep' && skippedWorkshop.length === 0) {
      return toggleFolder(ctx, folderId, true);
    }
    return applyFolderToggles(ctx, outerLock ?? folderId, [], [], [], skippedWorkshop);
  }

  const firstTarget = targetLoading[0];
  const leafId = addonFolder.get(firstTarget) ?? folderId;
  const leafLock = outerLockstep(leafId, foldersById);
  const leafMode = foldersById.get(leafId)?.mode;
  const leafIsSingle = leafMode === 'single' || leafMode === 'single_random';

  if (!leafLock && !leafIsSingle && leafId === folderId) {
    return finishEnablePlan(
      ctx,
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
  const pinned = new Map<string, FolderLogicalEntry>();
  if (leafIsSingle) {
    const match = folderLogicalEntries(ctx, leafId, foldersById, addonsById).find((e) =>
      e.loadingIds.includes(firstTarget),
    );
    if (match) pinned.set(leafId, match);
  }
  const hasSingleBetween = pinSingleAncestors(leafId, scope, foldersById, pinned);
  return planEnableScope(
    ctx,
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

export function rollRandomFolder(ctx: PreviewContext, folderId: string): FolderToggleReport {
  const { foldersById, addonsById } = buildVirtualFolders(ctx);
  const folder = foldersById.get(folderId);
  if (!folder) throw new IpcError('not_found', `文件夹不存在: ${folderId}`);
  if (folder.mode !== 'single_random' && folder.mode !== 'single') {
    throw new IpcError('invalid_input', '仅单选或随机单选文件夹支持随机抽取');
  }
  const entries = folderLogicalEntries(ctx, folderId, foldersById, addonsById);
  if (entries.length === 0) {
    const skipped = subtreeDirIds(folderId, 'workshop', foldersById, addonsById).filter(
      (id) => addonsById.get(id)?.enabled,
    );
    return applyFolderToggles(ctx, folderId, [], [], [], skipped);
  }
  const scope = outerLockstep(folderId, foldersById) ?? folderId;
  const inactive = entries.filter((e) => !e.loadingIds.some((id) => addonsById.get(id)?.enabled));
  const pool = entries.length >= 2 && inactive.length > 0 ? inactive : entries;
  const chosen = pool[Math.floor(Math.random() * pool.length)];
  const pinned = new Map([[folderId, chosen]]);
  pinSingleAncestors(folderId, scope, foldersById, pinned);
  const rerollUnder = collectDescendantFolderIds(folderId, Array.from(foldersById.values()));
  return planEnableScope(ctx, scope, foldersById, addonsById, { rerollUnder, pinned });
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

  const matchedIds: string[] = [];
  for (const wid of col.memberWorkshopIds) {
    for (const a of ctx.state.addons) {
      if (a.workshopId === wid && a.installState === 'installed') {
        matchedIds.push(a.id);
      }
    }
  }
  if (matchedIds.length > 0) {
    moveAddonsToFolder(ctx, matchedIds, folder.id);
  }
  return structuredClone(ctx.state.folders.find((f) => f.id === folder.id)!);
}
