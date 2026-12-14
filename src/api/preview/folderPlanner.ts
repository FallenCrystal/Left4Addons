import {
  IpcError,
  type AddonBatchReport,
  type AddonDirType,
  type AddonFolder,
  type AddonSummary,
  type FolderToggleReport,
} from '../ipc';
import {
  collectDescendantFolderIds,
  resolveBundleFolderId,
  sortFolders,
} from '../../components/views/organize/treeHelpers';
import type { PreviewContext } from './context';

export interface FolderLogicalEntry {
  kind: 'addon' | 'bundle' | 'subfolder';
  folderId?: string;
  loadingIds: string[];
}

export function alignBundleFolders(ctx: PreviewContext): void {
  const addonsById = ctx.addonMap();
  const addonToFolder = new Map<string, string>();
  for (const f of ctx.state.folders) {
    for (const id of f.addonIds) {
      if (!addonToFolder.has(id)) addonToFolder.set(id, f.id);
    }
  }
  for (const b of ctx.state.bundles) {
    if (b.memberAddonIds.length < 2) continue;
    const winningId = resolveBundleFolderId(b, addonsById, addonToFolder);
    if (!winningId) continue;
    const winningFolder = ctx.state.folders.find((f) => f.id === winningId);
    if (!winningFolder) continue;
    const memberSet = new Set(b.memberAddonIds);
    for (const f of ctx.state.folders) {
      if (f.id !== winningId) f.addonIds = f.addonIds.filter((id) => !memberSet.has(id));
    }
    for (const id of b.memberAddonIds) {
      if (!winningFolder.addonIds.includes(id)) winningFolder.addonIds.push(id);
      addonToFolder.set(id, winningId);
    }
  }
}

export function assertValidFolderParent(
  ctx: PreviewContext,
  folderId: string,
  parentId?: string | null,
): void {
  if (!parentId) return;
  if (parentId === folderId) {
    throw new IpcError('invalid_input', '不能将文件夹移动到自身下');
  }
  if (!ctx.state.folders.some((f) => f.id === parentId)) {
    throw new IpcError('not_found', `父文件夹不存在: ${parentId}`);
  }
  if (collectDescendantFolderIds(folderId, ctx.state.folders).has(parentId)) {
    throw new IpcError('invalid_input', '不能将文件夹移动到其子文件夹下');
  }
}

export function nextSiblingOrder(
  ctx: PreviewContext,
  parentId: string | null,
  excludeId: string,
): number {
  let maxOrder = -1;
  for (const f of ctx.state.folders) {
    if ((f.parentId ?? null) === parentId && f.id !== excludeId && f.sortOrder > maxOrder) {
      maxOrder = f.sortOrder;
    }
  }
  return maxOrder + 1;
}

export function buildVirtualFolders(ctx: PreviewContext): {
  foldersById: Map<string, AddonFolder>;
  addonFolder: Map<string, string>;
  addonsById: Map<string, AddonSummary>;
} {
  const addonsById = ctx.addonMap();
  const foldersById = new Map<string, AddonFolder>();
  const addonFolder = new Map<string, string>();
  for (const f of sortFolders(ctx.state.folders)) {
    foldersById.set(f.id, { ...f, addonIds: [...f.addonIds] });
    for (const aid of f.addonIds) {
      if (!addonFolder.has(aid)) addonFolder.set(aid, f.id);
    }
  }
  for (const b of ctx.state.bundles) {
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

export function subtreeDirIds(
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

export function folderLogicalEntries(
  ctx: PreviewContext,
  folderId: string,
  foldersById: ReadonlyMap<string, AddonFolder>,
  addonsById: ReadonlyMap<string, AddonSummary>,
): FolderLogicalEntry[] {
  const folder = foldersById.get(folderId);
  if (!folder) return [];
  const directLoading = folder.addonIds.filter((id) => {
    const a = addonsById.get(id);
    return a?.installState === 'installed' && a.primaryDir === 'loading';
  });
  const directSet = new Set(directLoading);
  const bundleByMember = new Map<string, string[]>();
  for (const b of ctx.state.bundles) {
    const members = b.memberAddonIds.filter((id) => directSet.has(id));
    if (members.length >= 2) {
      for (const m of members) bundleByMember.set(m, members);
    }
  }
  const entries: FolderLogicalEntry[] = [];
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
    const childLoading = subtreeDirIds(child.id, 'loading', foldersById, addonsById);
    if (childLoading.length > 0) {
      entries.push({ kind: 'subfolder', folderId: child.id, loadingIds: childLoading });
    }
  }
  return entries;
}

function ancestorsWithChild(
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

export function outerLockstep(
  folderId: string,
  foldersById: ReadonlyMap<string, AddonFolder>,
): string | null {
  let outermost = foldersById.get(folderId)?.mode === 'lockstep' ? folderId : null;
  for (const [ancId] of ancestorsWithChild(folderId, foldersById)) {
    if (foldersById.get(ancId)?.mode === 'lockstep') outermost = ancId;
  }
  return outermost;
}

export function pinSingleAncestors(
  leafId: string,
  stopAt: string,
  foldersById: ReadonlyMap<string, AddonFolder>,
  pinned: Map<string, FolderLogicalEntry>,
): boolean {
  if (leafId === stopAt) return false;
  let pinnedAny = false;
  for (const [ancId, activeChildId] of ancestorsWithChild(leafId, foldersById)) {
    const mode = foldersById.get(ancId)?.mode;
    if (mode === 'single' || mode === 'single_random') {
      pinnedAny = true;
      pinned.set(ancId, { kind: 'subfolder', folderId: activeChildId, loadingIds: [] });
    }
    if (ancId === stopAt) break;
  }
  return pinnedAny;
}

export function recordDisabledSingleRemembers(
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
    const active = subtreeDirIds(f.id, 'loading', foldersById, addonsById).filter(
      (id) => addonsById.get(id)?.enabled,
    );
    if (active.length > 0 && active.every((id) => disableSet.has(id))) {
      rememberUpdates.push([f.id, active]);
    }
  }
}

export function applyFolderToggles(
  ctx: PreviewContext,
  folderId: string,
  toEnable: string[],
  toDisable: string[],
  selectedAddonIds: string[],
  skippedWorkshopOnly: string[],
  rememberUpdates: Array<[string, string[]]> = [],
): FolderToggleReport {
  const addonsById = ctx.addonMap();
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
    ctx.folderLastEnabled.set(fid, [...remembered]);
  }

  ctx.emitSnapshotUpdated();
  return {
    folderId,
    enabledCount,
    disabledCount,
    selectedAddonIds: Array.from(new Set(selectedAddonIds)),
    skippedWorkshopOnly: Array.from(new Set(skippedWorkshopOnly)),
    batch: { items },
  };
}

export function finishDisablePlan(
  ctx: PreviewContext,
  scopeId: string,
  foldersById: ReadonlyMap<string, AddonFolder>,
  addonsById: ReadonlyMap<string, AddonSummary>,
): FolderToggleReport {
  const toDisable = subtreeDirIds(scopeId, 'loading', foldersById, addonsById).filter(
    (id) => addonsById.get(id)?.enabled,
  );
  const skipped = subtreeDirIds(scopeId, 'workshop', foldersById, addonsById).filter(
    (id) => addonsById.get(id)?.enabled,
  );
  const rememberUpdates: Array<[string, string[]]> = [];
  recordDisabledSingleRemembers(toDisable, foldersById, addonsById, rememberUpdates);
  return applyFolderToggles(ctx, scopeId, [], toDisable, [], skipped, rememberUpdates);
}

export function finishEnablePlan(
  ctx: PreviewContext,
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

  for (const [ancestorId, activeChildId] of ancestorsWithChild(scopeId, foldersById)) {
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

  recordDisabledSingleRemembers(toDisable, foldersById, addonsById, rememberUpdates);
  return applyFolderToggles(ctx, scopeId, toEnable, toDisable, uniqueSelected, skippedWorkshop, rememberUpdates);
}

export function planEnableScope(
  ctx: PreviewContext,
  scopeId: string,
  foldersById: ReadonlyMap<string, AddonFolder>,
  addonsById: ReadonlyMap<string, AddonSummary>,
  opts: {
    rerollUnder?: ReadonlySet<string>;
    pinned?: ReadonlyMap<string, FolderLogicalEntry>;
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
    const expand = (entry: FolderLogicalEntry, nextOpts: typeof opts): string[] =>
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
                subtreeDirIds(c.id, 'loading', foldersById, addonsById).some(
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
          subtreeDirIds(c.id, 'loading', foldersById, addonsById).some((id) => rem.has(id)),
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

    const entries = folderLogicalEntries(ctx, fid, foldersById, addonsById);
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
        const remembered = new Set(ctx.folderLastEnabled.get(fid) ?? []);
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
  return finishEnablePlan(
    ctx,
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
