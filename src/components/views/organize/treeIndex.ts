import type { AddonFolder, AddonSummary, BundleRecord, FolderMode } from '../../../api/ipc';
import { canCollapseCampaignBundle, getInstalledBundleMembers } from '../library/helpers';
import { buildCohesiveFolderLookup, type CohesiveFolderLookup } from './bundleCohesion';

export type OrganizeSelection =
  | { kind: 'all' }
  | { kind: 'unorganized' }
  | { kind: 'bundles' }
  | { kind: 'priority' }
  | { kind: 'folder'; id: string }
  | { kind: 'preset'; id: string }
  | { kind: 'collection'; id: string };

export type ActiveSingleUnit =
  | { kind: 'addon'; addon: AddonSummary }
  | { kind: 'bundle'; bundle: BundleRecord; members: AddonSummary[] }
  | { kind: 'subfolder'; node: FolderTreeNode };

export interface FolderBadgeInfo {
  id: string;
  name: string;
  color?: string;
  mode: FolderMode;
  pathLabel: string;
}

export interface FolderTreeNode {
  folder: AddonFolder;
  depth: number;
  children: FolderTreeNode[];
  path: AddonFolder[];
  pathLabel: string;
  directAddonIds: string[];
  subtreeAddonIds: string[];
  subtreeLoading: AddonSummary[];
  subtreeEnabledLoading: AddonSummary[];
  subtreeInstalledCount: number;
  recursiveItemCount: number;
  totalSize: number;
  /** For `single` / `single_random` folders: number of distinct logical units currently enabled. */
  activeLogicalUnits: number;
  /** For `single` / `single_random` folders with exactly 1 active unit: the active addon, bundle, or child subfolder. */
  activeSingleUnit: ActiveSingleUnit | null;
  /** True when at least one managed loading addon in the subtree is enabled. */
  hasAnyEnabled: boolean;
  /** True when toggling the folder ON would enable at least one additional item without violating single-select rules. */
  canEnableMore: boolean;
  /** True when this folder or any descendant single-select folder has >1 active units. */
  hasSubtreeConflict: boolean;
  /** True when the folder is at its full valid enabled state (accounting for single-select subfolders). */
  isEffectivelyActive: boolean;
}

export interface FlattenedFolderOption {
  id: string;
  folder: AddonFolder;
  depth: number;
  label: string;
  pathLabel: string;
}

export interface FolderTreeIndex extends CohesiveFolderLookup {
  roots: FolderTreeNode[];
  byId: Map<string, FolderTreeNode>;
  folderById: Map<string, AddonFolder>;
  unorganizedAddonIds: string[];
  totalItemCount: number;
  unorganizedItemCount: number;
  flattenedOptions: FlattenedFolderOption[];
}

export function sortFolders(folders: readonly AddonFolder[]): AddonFolder[] {
  return [...folders].sort((a, b) => a.sortOrder - b.sortOrder || a.name.localeCompare(b.name));
}

function groupFoldersByValidParent(
  folders: readonly AddonFolder[],
  excludedIds?: ReadonlySet<string>,
): Map<string | null, AddonFolder[]> {
  const folderById = new Map<string, AddonFolder>();
  for (const f of folders) {
    if (!excludedIds?.has(f.id)) folderById.set(f.id, f);
  }
  const isCycleParent = (folderId: string, candidateParent: string): boolean => {
    let curr: string | null | undefined = candidateParent;
    const seen = new Set<string>([folderId]);
    while (curr) {
      if (seen.has(curr)) return true;
      seen.add(curr);
      curr = folderById.get(curr)?.parentId;
    }
    return false;
  };
  const childrenMap = new Map<string | null, AddonFolder[]>();
  for (const f of sortFolders(folders)) {
    if (excludedIds?.has(f.id)) continue;
    const rawParent = f.parentId ?? null;
    const validParent =
      rawParent && folderById.has(rawParent) && !isCycleParent(f.id, rawParent) ? rawParent : null;
    const list = childrenMap.get(validParent) ?? [];
    list.push(f);
    childrenMap.set(validParent, list);
  }
  return childrenMap;
}

function flattenChildrenMap(
  childrenMap: ReadonlyMap<string | null, AddonFolder[]>,
): FlattenedFolderOption[] {
  const out: FlattenedFolderOption[] = [];
  const walk = (parentId: string | null, depth: number, ancestors: string[]) => {
    for (const folder of childrenMap.get(parentId) ?? []) {
      const nextAncestors = [...ancestors, folder.name];
      const prefix = depth > 0 ? `${'  '.repeat(depth - 1)}└ ` : '';
      out.push({
        id: folder.id,
        folder,
        depth,
        label: `${prefix}${folder.name}`,
        pathLabel: nextAncestors.join(' / '),
      });
      walk(folder.id, depth + 1, nextAncestors);
    }
  };
  walk(null, 0, []);
  return out;
}

export function buildFlatFolderOptions(
  folders: readonly AddonFolder[],
  excludedIds?: ReadonlySet<string>,
): FlattenedFolderOption[] {
  return flattenChildrenMap(groupFoldersByValidParent(folders, excludedIds));
}

export function getFolderBadgeFromTree(
  tree: FolderTreeIndex,
  folderId: string | null | undefined,
): FolderBadgeInfo | null {
  const node = folderId ? tree.byId.get(folderId) : undefined;
  if (!node) return null;
  const { folder, pathLabel } = node;
  return { id: folder.id, name: folder.name, color: folder.color, mode: folder.mode, pathLabel };
}

export function buildFolderTree(
  folders: readonly AddonFolder[],
  addons: readonly AddonSummary[],
  addonsById: ReadonlyMap<string, AddonSummary>,
  bundles: readonly BundleRecord[],
  collapseBundles: boolean,
  hiddenAddonIds?: ReadonlySet<string>,
): FolderTreeIndex {
  const folderById = new Map(folders.map((f) => [f.id, f]));
  const { addonToFolderId, cohesiveAddonFolder, bundleToFolderId } = buildCohesiveFolderLookup(
    folders,
    bundles,
    addonsById,
  );
  const collapsibleBundles = collapseBundles
    ? bundles.filter((b) => canCollapseCampaignBundle(getInstalledBundleMembers(b, addonsById)))
    : [];
  const childrenMap = groupFoldersByValidParent(folders);

  const directAddonsByFolder = new Map<string, string[]>(
    folders.map((f) => [
      f.id,
      f.addonIds.filter((id) => addonsById.has(id) && !hiddenAddonIds?.has(id)),
    ]),
  );
  for (const b of bundles) {
    if (b.memberAddonIds.length < 2) continue;
    const list = directAddonsByFolder.get(bundleToFolderId.get(b.id) ?? '');
    if (!list) continue;
    for (const m of getInstalledBundleMembers(b, addonsById)) {
      if (!hiddenAddonIds?.has(m.id) && !addonToFolderId.has(m.id) && !list.includes(m.id)) {
        list.push(m.id);
      }
    }
  }

  const byId = new Map<string, FolderTreeNode>();

  const countVisibleLogicalItems = (addonIds: readonly string[]): number => {
    if (!collapseBundles) return addonIds.length;
    const idSet = new Set(addonIds);
    const claimed = new Set<string>();
    let count = 0;
    for (const b of collapsibleBundles) {
      const members = b.memberAddonIds.filter((id) => idSet.has(id) && !claimed.has(id));
      if (members.length >= 2) {
        members.forEach((m) => claimed.add(m));
        count += 1;
      }
    }
    for (const id of addonIds) {
      if (!claimed.has(id)) count += 1;
    }
    return count;
  };

  const inspectActiveLogicalUnits = (directLoadingIds: string[], childNodes: FolderTreeNode[]) => {
    const idSet = new Set(directLoadingIds);
    const claimed = new Set<string>();
    const activeUnits: ActiveSingleUnit[] = [];
    for (const b of bundles) {
      const memberIds = b.memberAddonIds.filter((id) => idSet.has(id) && !claimed.has(id));
      if (memberIds.length >= 2) {
        memberIds.forEach((m) => claimed.add(m));
        const members = memberIds.map((id) => addonsById.get(id)).filter((a): a is AddonSummary => Boolean(a));
        if (members.some((a) => a.enabled)) activeUnits.push({ kind: 'bundle', bundle: b, members });
      }
    }
    for (const id of directLoadingIds) {
      if (!claimed.has(id)) {
        const addon = addonsById.get(id);
        if (addon?.enabled) activeUnits.push({ kind: 'addon', addon });
      }
    }
    for (const child of childNodes) {
      if (child.subtreeEnabledLoading.length > 0) activeUnits.push({ kind: 'subfolder', node: child });
    }
    return { count: activeUnits.length, singleUnit: activeUnits.length === 1 ? activeUnits[0] : null };
  };

  const buildNode = (folder: AddonFolder, depth: number, ancestors: AddonFolder[]): FolderTreeNode => {
    const path = [...ancestors, folder];
    const children = (childrenMap.get(folder.id) ?? []).map((child) => buildNode(child, depth + 1, path));
    const directAddonIds = directAddonsByFolder.get(folder.id) ?? [];
    const subtreeAddonIds = Array.from(
      new Set([...directAddonIds, ...children.flatMap((c) => c.subtreeAddonIds)]),
    );

    const resolveAddons = (ids: readonly string[]) =>
      ids.map((id) => addonsById.get(id)).filter((a): a is AddonSummary => Boolean(a));
    const directLoading = resolveAddons(directAddonIds).filter(
      (a) => a.installState === 'installed' && a.primaryDir === 'loading',
    );
    const subtreeInstalled = resolveAddons(subtreeAddonIds).filter((a) => a.installState === 'installed');
    const subtreeLoading = subtreeInstalled.filter((a) => a.primaryDir === 'loading');
    const subtreeEnabledLoading = subtreeLoading.filter((a) => a.enabled);

    const { count: activeLogicalUnits, singleUnit: rawSingleUnit } = inspectActiveLogicalUnits(
      directLoading.map((a) => a.id),
      children,
    );

    const isSingleMode = folder.mode === 'single' || folder.mode === 'single_random';
    const activeSingleUnit = isSingleMode ? rawSingleUnit : null;
    const hasAnyEnabled = subtreeEnabledLoading.length > 0;
    const hasSubtreeConflict =
      (isSingleMode && activeLogicalUnits > 1) || children.some((c) => c.hasSubtreeConflict);

    let canEnableMore = false;
    if (!isSingleMode) {
      canEnableMore =
        directLoading.some((a) => !a.enabled) || children.some((c) => c.canEnableMore);
    } else if (activeLogicalUnits === 0) {
      canEnableMore = subtreeLoading.length > 0;
    } else if (activeSingleUnit?.kind === 'bundle') {
      canEnableMore = activeSingleUnit.members.some((m) => !m.enabled);
    } else if (activeSingleUnit?.kind === 'subfolder') {
      canEnableMore = activeSingleUnit.node.canEnableMore;
    }

    const isEffectivelyActive = isSingleMode
      ? activeLogicalUnits === 1 && !canEnableMore && !hasSubtreeConflict
      : subtreeLoading.length > 0 && hasAnyEnabled && !canEnableMore && !hasSubtreeConflict;

    const node: FolderTreeNode = {
      folder,
      depth,
      children,
      path,
      pathLabel: path.map((p) => p.name).join(' / '),
      directAddonIds,
      subtreeAddonIds,
      subtreeLoading,
      subtreeEnabledLoading,
      subtreeInstalledCount: subtreeInstalled.length,
      recursiveItemCount:
        countVisibleLogicalItems(directAddonIds) +
        children.reduce((sum, c) => sum + c.recursiveItemCount, 0),
      totalSize: subtreeInstalled.reduce((sum, a) => sum + a.fileSize, 0),
      activeLogicalUnits,
      activeSingleUnit,
      hasAnyEnabled,
      canEnableMore,
      hasSubtreeConflict,
      isEffectivelyActive,
    };
    byId.set(folder.id, node);
    return node;
  };

  const roots = (childrenMap.get(null) ?? []).map((f) => buildNode(f, 0, []));
  const visibleAddonIds = addons.filter((a) => !hiddenAddonIds?.has(a.id)).map((a) => a.id);
  const unorganizedAddonIds = visibleAddonIds.filter((id) => !cohesiveAddonFolder.has(id));

  return {
    roots,
    byId,
    folderById,
    addonToFolderId,
    cohesiveAddonFolder,
    bundleToFolderId,
    unorganizedAddonIds,
    totalItemCount: countVisibleLogicalItems(visibleAddonIds),
    unorganizedItemCount: countVisibleLogicalItems(unorganizedAddonIds),
    flattenedOptions: flattenChildrenMap(childrenMap),
  };
}

function walkFolderAncestors(
  folderId: string | null | undefined,
  folders: readonly AddonFolder[],
): AddonFolder[] {
  if (!folderId) return [];
  const byId = new Map(folders.map((f) => [f.id, f]));
  const chain: AddonFolder[] = [];
  let curr: string | null | undefined = folderId;
  const seen = new Set<string>();
  while (curr && !seen.has(curr)) {
    seen.add(curr);
    const f = byId.get(curr);
    if (!f) break;
    chain.unshift(f);
    curr = f.parentId;
  }
  return chain;
}

export function getFolderPathString(
  folderId: string | null | undefined,
  folders: readonly AddonFolder[],
): string | null {
  const chain = walkFolderAncestors(folderId, folders);
  return chain.length > 0 ? chain.map((f) => f.name).join(' / ') : null;
}

export function collectAncestorIds(
  folders: readonly AddonFolder[],
  folderId: string | null | undefined,
): Set<string> {
  return new Set(walkFolderAncestors(folderId, folders).slice(0, -1).map((f) => f.id));
}

export function collectDescendantFolderIds(
  folderId: string,
  folders: readonly AddonFolder[],
): Set<string> {
  const out = new Set<string>([folderId]);
  let changed = true;
  while (changed) {
    changed = false;
    for (const f of folders) {
      if (f.parentId && out.has(f.parentId) && !out.has(f.id)) {
        out.add(f.id);
        changed = true;
      }
    }
  }
  return out;
}
