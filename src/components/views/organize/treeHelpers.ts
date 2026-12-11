import type { AddonFolder, AddonSummary, BundleRecord } from '../../../api/ipc';
import {
  canCollapseCampaignBundle,
  getInstalledBundleMembers,
} from '../library/helpers';

export type OrganizeSelection =
  | { kind: 'all' }
  | { kind: 'unorganized' }
  | { kind: 'bundles' }
  | { kind: 'folder'; id: string }
  | { kind: 'preset'; id: string }
  | { kind: 'collection'; id: string };

export interface FolderTreeNode {
  folder: AddonFolder;
  depth: number;
  children: FolderTreeNode[];
  path: AddonFolder[];
  directAddonIds: string[];
  subtreeAddonIds: string[];
  directLoading: AddonSummary[];
  subtreeLoading: AddonSummary[];
  subtreeEnabledLoading: AddonSummary[];
  subtreeInstalledCount: number;
  directItemCount: number;
  recursiveItemCount: number;
  totalSize: number;
  /** For `single` / `single_random` folders: number of distinct logical units currently enabled. */
  activeLogicalUnits: number;
}

export interface FlattenedFolderOption {
  id: string;
  folder: AddonFolder;
  depth: number;
  label: string;
  pathLabel: string;
}

export interface FolderTreeIndex {
  roots: FolderTreeNode[];
  byId: Map<string, FolderTreeNode>;
  folderById: Map<string, AddonFolder>;
  addonToFolderId: Map<string, string>;
  bundleToFolderId: Map<string, string | null>;
  unorganizedAddonIds: string[];
  flattenedOptions: FlattenedFolderOption[];
}

export interface DragPayload {
  kind: 'addons' | 'folder';
  addonIds?: string[];
  folderId?: string;
}

export const L4A_DRAG_MIME = 'application/x-l4a-organize-drag';

export function serializeDragPayload(payload: DragPayload): string {
  return JSON.stringify(payload);
}

export function parseDragPayload(raw: string): DragPayload | null {
  if (!raw) return null;
  try {
    const parsed = JSON.parse(raw) as DragPayload;
    if (parsed.kind === 'addons' && Array.isArray(parsed.addonIds)) {
      return { kind: 'addons', addonIds: parsed.addonIds.filter((s) => typeof s === 'string') };
    }
    if (parsed.kind === 'folder' && typeof parsed.folderId === 'string' && parsed.folderId) {
      return { kind: 'folder', folderId: parsed.folderId };
    }
    return null;
  } catch {
    return null;
  }
}

export function sortFolders(folders: readonly AddonFolder[]): AddonFolder[] {
  return [...folders].sort((a, b) => {
    if (a.sortOrder !== b.sortOrder) return a.sortOrder - b.sortOrder;
    return a.name.localeCompare(b.name);
  });
}

/**
 * Resolves a cohesive folder placement for a collapsible multi-part bundle so that
 * bundles always stay together in the tree (e.g., if Part 1 is in `Campaigns` and a
 * newly downloaded Part 2 is still unorganized, the collapsed bundle resolves to `Campaigns`).
 */
export function resolveBundleFolderId(
  bundle: BundleRecord,
  addonsById: ReadonlyMap<string, AddonSummary>,
  addonToFolderId: ReadonlyMap<string, string>,
): string | null {
  const installed = getInstalledBundleMembers(bundle, addonsById);
  const members =
    installed.length > 0
      ? installed
      : bundle.memberAddonIds
          .map((id) => addonsById.get(id))
          .filter((a): a is AddonSummary => Boolean(a));

  const counts = new Map<string, number>();
  let firstFolderId: string | null = null;
  for (const member of members) {
    const fid = addonToFolderId.get(member.id);
    if (fid) {
      if (!firstFolderId) firstFolderId = fid;
      counts.set(fid, (counts.get(fid) ?? 0) + 1);
    }
  }
  if (counts.size === 0) return null;
  if (counts.size === 1) return firstFolderId;

  let bestId = firstFolderId;
  let bestCount = -1;
  for (const [fid, count] of counts.entries()) {
    if (count > bestCount) {
      bestCount = count;
      bestId = fid;
    }
  }
  return bestId;
}

export function buildFolderTree(
  folders: readonly AddonFolder[],
  addons: readonly AddonSummary[],
  addonsById: ReadonlyMap<string, AddonSummary>,
  bundles: readonly BundleRecord[],
  collapseBundles: boolean,
  hiddenAddonIds?: ReadonlySet<string>,
): FolderTreeIndex {
  const folderById = new Map<string, AddonFolder>();
  for (const f of folders) folderById.set(f.id, f);

  const addonToFolderId = new Map<string, string>();
  for (const f of folders) {
    for (const aid of f.addonIds) {
      if (!addonToFolderId.has(aid)) {
        addonToFolderId.set(aid, f.id);
      }
    }
  }

  // Cohesive bundle folder assignment when bundles are collapsible.
  const bundleToFolderId = new Map<string, string | null>();
  const cohesiveAddonFolder = new Map<string, string>(addonToFolderId);
  const collapsibleBundles: BundleRecord[] = [];
  for (const b of bundles) {
    const installed = getInstalledBundleMembers(b, addonsById);
    const resolvedFid = resolveBundleFolderId(b, addonsById, addonToFolderId);
    bundleToFolderId.set(b.id, resolvedFid);
    if (collapseBundles && canCollapseCampaignBundle(installed)) {
      collapsibleBundles.push(b);
      if (resolvedFid) {
        for (const m of installed) {
          if (!cohesiveAddonFolder.has(m.id)) {
            cohesiveAddonFolder.set(m.id, resolvedFid);
          }
        }
      }
    }
  }

  // Group folders by valid parentId (orphans or cycles safely fall back to root).
  const childrenMap = new Map<string | null, AddonFolder[]>();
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

  for (const f of sortFolders(folders)) {
    const rawParent = f.parentId ?? null;
    const validParent =
      rawParent && folderById.has(rawParent) && !isCycleParent(f.id, rawParent) ? rawParent : null;
    const list = childrenMap.get(validParent) ?? [];
    list.push(f);
    childrenMap.set(validParent, list);
  }

  // Direct addons per folder (including newly-bundled parts cohesively aligned to their bundle's folder).
  const directAddonsByFolder = new Map<string, string[]>();
  for (const f of folders) {
    const validIds = f.addonIds.filter(
      (id) => addonsById.has(id) && !hiddenAddonIds?.has(id),
    );
    directAddonsByFolder.set(f.id, [...validIds]);
  }
  if (collapseBundles) {
    for (const b of collapsibleBundles) {
      const targetFid = bundleToFolderId.get(b.id);
      if (!targetFid) continue;
      const list = directAddonsByFolder.get(targetFid);
      if (!list) continue;
      for (const m of getInstalledBundleMembers(b, addonsById)) {
        if (!hiddenAddonIds?.has(m.id) && !addonToFolderId.has(m.id) && !list.includes(m.id)) {
          list.push(m.id);
        }
      }
    }
  }

  const byId = new Map<string, FolderTreeNode>();

  const countVisibleLogicalItems = (addonIds: string[]): number => {
    if (!collapseBundles) return addonIds.length;
    const idSet = new Set(addonIds);
    const claimed = new Set<string>();
    let count = 0;
    for (const b of collapsibleBundles) {
      const members = b.memberAddonIds.filter((id) => idSet.has(id) && !claimed.has(id));
      if (members.length >= 2) {
        for (const m of members) claimed.add(m);
        count += 1;
      }
    }
    for (const id of addonIds) {
      if (!claimed.has(id)) count += 1;
    }
    return count;
  };

  const countActiveLogicalUnits = (
    directLoadingIds: string[],
    childNodes: FolderTreeNode[],
  ): number => {
    const idSet = new Set(directLoadingIds);
    const claimed = new Set<string>();
    let active = 0;
    for (const b of bundles) {
      const members = b.memberAddonIds.filter((id) => idSet.has(id) && !claimed.has(id));
      if (members.length >= 2) {
        for (const m of members) claimed.add(m);
        if (members.some((id) => addonsById.get(id)?.enabled)) {
          active += 1;
        }
      }
    }
    for (const id of directLoadingIds) {
      if (!claimed.has(id) && addonsById.get(id)?.enabled) {
        active += 1;
      }
    }
    for (const child of childNodes) {
      if (child.subtreeEnabledLoading.length > 0) {
        active += 1;
      }
    }
    return active;
  };

  const buildNode = (
    folder: AddonFolder,
    depth: number,
    ancestors: AddonFolder[],
  ): FolderTreeNode => {
    const path = [...ancestors, folder];
    const childFolders = childrenMap.get(folder.id) ?? [];
    const children = childFolders.map((child) => buildNode(child, depth + 1, path));

    const directAddonIds = directAddonsByFolder.get(folder.id) ?? [];
    const subtreeSet = new Set<string>(directAddonIds);
    for (const child of children) {
      for (const aid of child.subtreeAddonIds) {
        subtreeSet.add(aid);
      }
    }
    const subtreeAddonIds = Array.from(subtreeSet);

    const directAddons = directAddonIds
      .map((id) => addonsById.get(id))
      .filter((a): a is AddonSummary => Boolean(a));
    const directLoading = directAddons.filter(
      (a) => a.installState === 'installed' && a.primaryDir === 'loading',
    );

    const subtreeAddons = subtreeAddonIds
      .map((id) => addonsById.get(id))
      .filter((a): a is AddonSummary => Boolean(a));
    const subtreeInstalled = subtreeAddons.filter((a) => a.installState === 'installed');
    const subtreeLoading = subtreeInstalled.filter((a) => a.primaryDir === 'loading');
    const subtreeEnabledLoading = subtreeLoading.filter((a) => a.enabled);
    const totalSize = subtreeInstalled.reduce((sum, a) => sum + a.fileSize, 0);

    const directItemCount = countVisibleLogicalItems(directAddonIds);
    const recursiveItemCount =
      directItemCount + children.reduce((sum, c) => sum + c.recursiveItemCount, 0);

    const activeLogicalUnits = countActiveLogicalUnits(
      directLoading.map((a) => a.id),
      children,
    );

    const node: FolderTreeNode = {
      folder,
      depth,
      children,
      path,
      directAddonIds,
      subtreeAddonIds,
      directLoading,
      subtreeLoading,
      subtreeEnabledLoading,
      subtreeInstalledCount: subtreeInstalled.length,
      directItemCount,
      recursiveItemCount,
      totalSize,
      activeLogicalUnits,
    };
    byId.set(folder.id, node);
    return node;
  };

  const roots = (childrenMap.get(null) ?? []).map((f) => buildNode(f, 0, []));

  const flattenedOptions: FlattenedFolderOption[] = [];
  const walkOptions = (nodes: FolderTreeNode[]) => {
    for (const node of nodes) {
      const prefix = node.depth > 0 ? `${'  '.repeat(node.depth - 1)}└ ` : '';
      flattenedOptions.push({
        id: node.folder.id,
        folder: node.folder,
        depth: node.depth,
        label: `${prefix}${node.folder.name}`,
        pathLabel: node.path.map((p) => p.name).join(' / '),
      });
      walkOptions(node.children);
    }
  };
  walkOptions(roots);

  const unorganizedAddonIds = addons
    .filter((a) => !hiddenAddonIds?.has(a.id) && !cohesiveAddonFolder.has(a.id))
    .map((a) => a.id);

  return {
    roots,
    byId,
    folderById,
    addonToFolderId,
    bundleToFolderId,
    unorganizedAddonIds,
    flattenedOptions,
  };
}

/**
 * Checks whether toggling an addon (or bundle) needs to be routed through
 * `toggleAddonsInFolder` so that `single`, `single_random`, or `lockstep`
 * rules (either on the addon's direct folder or any ancestor folder) are enforced
 * consistently from Library, Detail Sheet, and Organize views.
 */
export function findRuleEnforcingFolderId(
  addonId: string,
  folders: readonly AddonFolder[],
): string | null {
  const folderById = new Map<string, AddonFolder>();
  let directFolder: AddonFolder | null = null;
  for (const f of folders) {
    folderById.set(f.id, f);
    if (!directFolder && f.addonIds.includes(addonId)) {
      directFolder = f;
    }
  }
  if (!directFolder) return null;
  if (directFolder.mode !== 'normal') {
    return directFolder.id;
  }
  // Check if any ancestor folder enforces `lockstep`, `single`, or `single_random`.
  let curr: string | null | undefined = directFolder.parentId;
  const seen = new Set<string>([directFolder.id]);
  let singleAncestorRule: string | null = null;
  while (curr) {
    if (seen.has(curr)) break;
    seen.add(curr);
    const parent = folderById.get(curr);
    if (!parent) break;
    if (parent.mode === 'lockstep') {
      return parent.id;
    }
    if ((parent.mode === 'single' || parent.mode === 'single_random') && !singleAncestorRule) {
      singleAncestorRule = directFolder.id;
    }
    curr = parent.parentId;
  }
  return singleAncestorRule;
}

export function getFolderPathString(
  folderId: string | null | undefined,
  folders: readonly AddonFolder[],
): string | null {
  if (!folderId) return null;
  const byId = new Map(folders.map((f) => [f.id, f]));
  const names: string[] = [];
  let curr: string | null | undefined = folderId;
  const seen = new Set<string>();
  while (curr) {
    if (seen.has(curr)) break;
    seen.add(curr);
    const f = byId.get(curr);
    if (!f) break;
    names.unshift(f.name);
    curr = f.parentId;
  }
  return names.length > 0 ? names.join(' / ') : null;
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
