import type { AddonFolder, AddonSummary, BundleRecord, FolderMode } from '../../../api/ipc';
import {
  canCollapseCampaignBundle,
  getInstalledBundleMembers,
} from '../library/helpers';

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

export interface CohesiveFolderLookup {
  addonToFolderId: Map<string, string>;
  cohesiveAddonFolder: Map<string, string>;
  bundleToFolderId: Map<string, string | null>;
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
  return [...folders].sort((a, b) => {
    if (a.sortOrder !== b.sortOrder) return a.sortOrder - b.sortOrder;
    return a.name.localeCompare(b.name);
  });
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

function makeFlattenedOption(
  folder: AddonFolder,
  depth: number,
  pathLabel: string,
): FlattenedFolderOption {
  const prefix = depth > 0 ? `${'  '.repeat(depth - 1)}└ ` : '';
  return {
    id: folder.id,
    folder,
    depth,
    label: `${prefix}${folder.name}`,
    pathLabel,
  };
}

function flattenChildrenMap(
  childrenMap: ReadonlyMap<string | null, AddonFolder[]>,
): FlattenedFolderOption[] {
  const out: FlattenedFolderOption[] = [];
  const walk = (parentId: string | null, depth: number, ancestors: string[]) => {
    for (const f of childrenMap.get(parentId) ?? []) {
      const nextAncestors = [...ancestors, f.name];
      out.push(makeFlattenedOption(f, depth, nextAncestors.join(' / ')));
      walk(f.id, depth + 1, nextAncestors);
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

export function expandBundleAddonIds(
  addonIds: readonly string[],
  bundles: readonly BundleRecord[],
): string[] {
  if (addonIds.length === 0 || bundles.length === 0) return [...addonIds];
  const bundleByMember = new Map<string, readonly string[]>();
  for (const b of bundles) {
    if (b.memberAddonIds.length >= 2) {
      for (const m of b.memberAddonIds) {
        if (!bundleByMember.has(m)) bundleByMember.set(m, b.memberAddonIds);
      }
    }
  }
  const out: string[] = [];
  const seen = new Set<string>();
  for (const id of addonIds) {
    const members = bundleByMember.get(id);
    if (members) {
      for (const m of members) {
        if (!seen.has(m)) {
          seen.add(m);
          out.push(m);
        }
      }
    } else if (!seen.has(id)) {
      seen.add(id);
      out.push(id);
    }
  }
  return out;
}

/**
 * Resolves a cohesive folder placement for a multi-part bundle so that
 * bundle siblings always stay together in the tree (tie-breaking on first member order).
 */
export function resolveBundleFolderId(
  bundle: BundleRecord,
  addonsById: ReadonlyMap<string, AddonSummary>,
  addonToFolderId: ReadonlyMap<string, string>,
): string | null {
  const installed = getInstalledBundleMembers(bundle, addonsById);
  const memberIds =
    installed.length > 0 ? installed.map((m) => m.id) : bundle.memberAddonIds;

  const counts = new Map<string, number>();
  let firstFolderId: string | null = null;
  for (const memberId of memberIds) {
    const fid = addonToFolderId.get(memberId);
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

export function buildCohesiveFolderLookup(
  folders: readonly AddonFolder[],
  bundles: readonly BundleRecord[],
  addonsById: ReadonlyMap<string, AddonSummary>,
): CohesiveFolderLookup {
  const addonToFolderId = new Map<string, string>();
  for (const f of folders) {
    for (const aid of f.addonIds) {
      if (!addonToFolderId.has(aid)) {
        addonToFolderId.set(aid, f.id);
      }
    }
  }
  const bundleToFolderId = new Map<string, string | null>();
  const cohesiveAddonFolder = new Map<string, string>(addonToFolderId);
  for (const b of bundles) {
    const resolvedFid = resolveBundleFolderId(b, addonsById, addonToFolderId);
    bundleToFolderId.set(b.id, resolvedFid);
    if (resolvedFid && b.memberAddonIds.length >= 2) {
      for (const mid of b.memberAddonIds) {
        if (!cohesiveAddonFolder.has(mid)) {
          cohesiveAddonFolder.set(mid, resolvedFid);
        }
      }
    }
  }
  return { addonToFolderId, cohesiveAddonFolder, bundleToFolderId };
}

export function getFolderBadgeFromTree(
  tree: FolderTreeIndex,
  folderId: string | null | undefined,
): FolderBadgeInfo | null {
  if (!folderId) return null;
  const node = tree.byId.get(folderId);
  if (!node) return null;
  return {
    id: node.folder.id,
    name: node.folder.name,
    color: node.folder.color,
    mode: node.folder.mode,
    pathLabel: node.pathLabel,
  };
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

  const { addonToFolderId, cohesiveAddonFolder, bundleToFolderId } = buildCohesiveFolderLookup(
    folders,
    bundles,
    addonsById,
  );
  const collapsibleBundles = collapseBundles
    ? bundles.filter((b) => canCollapseCampaignBundle(getInstalledBundleMembers(b, addonsById)))
    : [];

  const childrenMap = groupFoldersByValidParent(folders);

  const directAddonsByFolder = new Map<string, string[]>();
  for (const f of folders) {
    const validIds = f.addonIds.filter(
      (id) => addonsById.has(id) && !hiddenAddonIds?.has(id),
    );
    directAddonsByFolder.set(f.id, [...validIds]);
  }
  for (const b of bundles) {
    if (b.memberAddonIds.length < 2) continue;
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

  const byId = new Map<string, FolderTreeNode>();

  const countVisibleLogicalItems = (addonIds: readonly string[]): number => {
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

  const inspectActiveLogicalUnits = (
    directLoadingIds: string[],
    childNodes: FolderTreeNode[],
  ): { count: number; singleUnit: ActiveSingleUnit | null } => {
    const idSet = new Set(directLoadingIds);
    const claimed = new Set<string>();
    const activeUnits: ActiveSingleUnit[] = [];
    for (const b of bundles) {
      const memberIds = b.memberAddonIds.filter((id) => idSet.has(id) && !claimed.has(id));
      if (memberIds.length >= 2) {
        for (const m of memberIds) claimed.add(m);
        const members = memberIds
          .map((id) => addonsById.get(id))
          .filter((a): a is AddonSummary => Boolean(a));
        if (members.some((a) => a.enabled)) {
          activeUnits.push({ kind: 'bundle', bundle: b, members });
        }
      }
    }
    for (const id of directLoadingIds) {
      if (!claimed.has(id)) {
        const addon = addonsById.get(id);
        if (addon?.enabled) {
          activeUnits.push({ kind: 'addon', addon });
        }
      }
    }
    for (const child of childNodes) {
      if (child.subtreeEnabledLoading.length > 0) {
        activeUnits.push({ kind: 'subfolder', node: child });
      }
    }
    return {
      count: activeUnits.length,
      singleUnit: activeUnits.length === 1 ? activeUnits[0] : null,
    };
  };

  const buildNode = (
    folder: AddonFolder,
    depth: number,
    ancestors: AddonFolder[],
  ): FolderTreeNode => {
    const path = [...ancestors, folder];
    const pathLabel = path.map((p) => p.name).join(' / ');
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

    const directLoading = directAddonIds
      .map((id) => addonsById.get(id))
      .filter(
        (a): a is AddonSummary =>
          a !== undefined && a.installState === 'installed' && a.primaryDir === 'loading',
      );

    const subtreeAddons = subtreeAddonIds
      .map((id) => addonsById.get(id))
      .filter((a): a is AddonSummary => Boolean(a));
    const subtreeInstalled = subtreeAddons.filter((a) => a.installState === 'installed');
    const subtreeLoading = subtreeInstalled.filter((a) => a.primaryDir === 'loading');
    const subtreeEnabledLoading = subtreeLoading.filter((a) => a.enabled);
    const totalSize = subtreeInstalled.reduce((sum, a) => sum + a.fileSize, 0);

    const recursiveItemCount =
      countVisibleLogicalItems(directAddonIds) +
      children.reduce((sum, c) => sum + c.recursiveItemCount, 0);

    const { count: activeLogicalUnits, singleUnit: rawSingleUnit } = inspectActiveLogicalUnits(
      directLoading.map((a) => a.id),
      children,
    );

    const isSingleMode = folder.mode === 'single' || folder.mode === 'single_random';
    const activeSingleUnit = isSingleMode ? rawSingleUnit : null;
    const hasAnyEnabled = subtreeEnabledLoading.length > 0;
    const hasOwnConflict = isSingleMode && activeLogicalUnits > 1;
    const hasSubtreeConflict = hasOwnConflict || children.some((c) => c.hasSubtreeConflict);

    let canEnableMore = false;
    if (isSingleMode) {
      if (activeLogicalUnits === 0) {
        canEnableMore = subtreeLoading.length > 0;
      } else if (activeSingleUnit?.kind === 'bundle') {
        canEnableMore = activeSingleUnit.members.some((m) => !m.enabled);
      } else if (activeSingleUnit?.kind === 'subfolder') {
        canEnableMore = activeSingleUnit.node.canEnableMore;
      }
    } else {
      canEnableMore =
        directLoading.some((a) => !a.enabled) || children.some((c) => c.canEnableMore);
    }

    const isEffectivelyActive = isSingleMode
      ? activeLogicalUnits === 1 && !canEnableMore && !hasSubtreeConflict
      : subtreeLoading.length > 0 && hasAnyEnabled && !canEnableMore && !hasSubtreeConflict;

    const node: FolderTreeNode = {
      folder,
      depth,
      children,
      path,
      pathLabel,
      directAddonIds,
      subtreeAddonIds,
      subtreeLoading,
      subtreeEnabledLoading,
      subtreeInstalledCount: subtreeInstalled.length,
      recursiveItemCount,
      totalSize,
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
  const flattenedOptions = flattenChildrenMap(childrenMap);

  const visibleAddonIds = addons
    .filter((a) => !hiddenAddonIds?.has(a.id))
    .map((a) => a.id);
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
    flattenedOptions,
  };
}

/**
 * Resolves the rule-enforcing folder ID for an addon:
 * - If the addon's direct folder is `single` or `single_random`, returns `directFolder.id`.
 * - If any ancestor is `single` or `single_random`, returns `directFolder.id`
 *   (backend/previewStore propagates any outer `lockstep` ancestor while pinning the `single` branch).
 * - Otherwise if `directFolder` or any ancestor is `lockstep`, returns the outermost `lockstep` folder ID.
 */
export function findRuleEnforcingFolderId(
  addonId: string,
  folders: readonly AddonFolder[],
  addonToFolderOverride?: ReadonlyMap<string, string>,
): string | null {
  const folderById = new Map<string, AddonFolder>();
  let directFolder: AddonFolder | null = null;
  const overrideFid = addonToFolderOverride?.get(addonId);
  for (const f of folders) {
    folderById.set(f.id, f);
    if (!directFolder && (overrideFid ? f.id === overrideFid : f.addonIds.includes(addonId))) {
      directFolder = f;
    }
  }
  if (!directFolder) return null;
  if (directFolder.mode === 'single' || directFolder.mode === 'single_random') {
    return directFolder.id;
  }

  let outermostLockstepId: string | null =
    directFolder.mode === 'lockstep' ? directFolder.id : null;
  let hasSingleAncestor = false;
  let curr: string | null | undefined = directFolder.parentId;
  const seen = new Set<string>([directFolder.id]);
  while (curr && !seen.has(curr)) {
    seen.add(curr);
    const parent = folderById.get(curr);
    if (!parent) break;
    if (parent.mode === 'lockstep') {
      outermostLockstepId = parent.id;
    } else if (parent.mode === 'single' || parent.mode === 'single_random') {
      hasSingleAncestor = true;
    }
    curr = parent.parentId;
  }

  if (hasSingleAncestor) return directFolder.id;
  return outermostLockstepId;
}

function groupBatchLogicalUnits(
  addonIds: readonly string[],
  bundles: readonly BundleRecord[],
): Array<{ repId: string; ids: string[] }> {
  const idSet = new Set(addonIds);
  const claimed = new Set<string>();
  const units: Array<{ repId: string; ids: string[] }> = [];
  for (const b of bundles) {
    if (b.memberAddonIds.length < 2) continue;
    const matched = b.memberAddonIds.filter((id) => idSet.has(id) && !claimed.has(id));
    if (matched.length > 0) {
      for (const m of matched) claimed.add(m);
      units.push({ repId: matched[0], ids: matched });
    }
  }
  for (const id of addonIds) {
    if (!claimed.has(id)) {
      claimed.add(id);
      units.push({ repId: id, ids: [id] });
    }
  }
  return units;
}

function collectSingleFolderChoices(
  repId: string,
  directFid: string,
  folderById: ReadonlyMap<string, AddonFolder>,
): Array<[string, string]> {
  const choices: Array<[string, string]> = [];
  const direct = folderById.get(directFid);
  if (!direct) return choices;
  if (direct.mode === 'single' || direct.mode === 'single_random') {
    choices.push([direct.id, `unit:${repId}`]);
  }
  let childId = direct.id;
  let parentId = direct.parentId;
  const seen = new Set<string>([direct.id]);
  while (parentId && !seen.has(parentId)) {
    seen.add(parentId);
    const parent = folderById.get(parentId);
    if (!parent) break;
    if (parent.mode === 'single' || parent.mode === 'single_random') {
      choices.push([parent.id, `sub:${childId}`]);
    }
    childId = parent.id;
    parentId = parent.parentId;
  }
  return choices;
}

export function hasSingleFolderBatchConflict(
  addonIds: readonly string[],
  folders: readonly AddonFolder[],
  bundles: readonly BundleRecord[],
  cohesiveAddonFolder?: ReadonlyMap<string, string>,
): boolean {
  if (addonIds.length < 2) return false;
  const folderById = new Map(folders.map((f) => [f.id, f]));
  const units = groupBatchLogicalUnits(addonIds, bundles);
  const claimed = new Map<string, string>();
  for (const unit of units) {
    const directFid =
      cohesiveAddonFolder?.get(unit.repId) ??
      folders.find((f) => f.addonIds.includes(unit.repId))?.id;
    if (!directFid) continue;
    for (const [singleFid, choiceKey] of collectSingleFolderChoices(
      unit.repId,
      directFid,
      folderById,
    )) {
      const prev = claimed.get(singleFid);
      if (prev !== undefined && prev !== choiceKey) return true;
      claimed.set(singleFid, choiceKey);
    }
  }
  return false;
}

export function partitionBatchToggleTargets(
  addonIds: readonly string[],
  folders: readonly AddonFolder[],
  bundles: readonly BundleRecord[],
  cohesiveAddonFolder: ReadonlyMap<string, string>,
  enabled: boolean,
): { unruledIds: string[]; ruledByFolder: Map<string, string[]> } {
  const unruledIds: string[] = [];
  const ruledByFolder = new Map<string, string[]>();
  if (addonIds.length === 0) return { unruledIds, ruledByFolder };

  const folderById = new Map(folders.map((f) => [f.id, f]));
  const units = groupBatchLogicalUnits(addonIds, bundles);
  const claimedSingleChoices = new Map<string, string>();

  for (const unit of units) {
    const ruleFid = findRuleEnforcingFolderId(unit.repId, folders, cohesiveAddonFolder);
    if (!ruleFid) {
      unruledIds.push(...unit.ids);
      continue;
    }
    if (enabled) {
      const directFid =
        cohesiveAddonFolder.get(unit.repId) ??
        folders.find((f) => f.addonIds.includes(unit.repId))?.id;
      if (directFid) {
        const choices = collectSingleFolderChoices(unit.repId, directFid, folderById);
        const conflicts = choices.some(([singleFid, choiceKey]) => {
          const prev = claimedSingleChoices.get(singleFid);
          return prev !== undefined && prev !== choiceKey;
        });
        if (conflicts) continue;
        for (const [singleFid, choiceKey] of choices) {
          claimedSingleChoices.set(singleFid, choiceKey);
        }
      }
    }
    const list = ruledByFolder.get(ruleFid) ?? [];
    list.push(...unit.ids);
    ruledByFolder.set(ruleFid, list);
  }

  return { unruledIds, ruledByFolder };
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
  const chain = walkFolderAncestors(folderId, folders);
  return new Set(chain.slice(0, -1).map((f) => f.id));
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
