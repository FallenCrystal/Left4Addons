import type {
  AddonSummary,
  BundleRecord,
  LoadPriorityState,
} from '../../../api/ipc';
import {
  canCollapseCampaignBundle,
  getInstalledBundleMembers,
} from '../library/helpers';
import type { FolderTreeIndex, FolderTreeNode } from './treeHelpers';

export const DEFAULT_LOAD_PRIORITY_STATE: LoadPriorityState = {
  customOrderActive: false,
  orderedAddonIds: [],
  addonlistFound: false,
  addonlistOutOfSync: false,
  addonlistDisabledAddonIds: [],
};

export type PriorityScope = 'enabled' | 'all';

export type PriorityDisplayRow =
  | {
      kind: 'addon';
      key: string;
      addon: AddonSummary;
      memberIds: string[];
      enabledCount: number;
      totalCount: number;
      anyEnabled: boolean;
    }
  | {
      kind: 'bundle';
      key: string;
      bundle: BundleRecord;
      members: AddonSummary[];
      memberIds: string[];
      enabledCount: number;
      totalCount: number;
      anyEnabled: boolean;
    };

export interface PriorityRankMaps {
  allRankById: Map<string, number>;
  enabledRankById: Map<string, number>;
  enabledCount: number;
  totalCount: number;
}

export function areOrdersEqual(a: readonly string[], b: readonly string[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

/**
 * Resolves a complete, deduplicated load order containing every installed addon.
 * Preserves backend `loadPriority.orderedAddonIds` first, then appends any remaining
 * installed addons deterministically (enabled first, then alphabetical by title).
 */
export function resolveEffectiveLoadOrder(
  addons: readonly AddonSummary[],
  loadPriority?: LoadPriorityState | null,
): string[] {
  const installedById = new Map<string, AddonSummary>();
  for (const addon of addons) {
    if (addon.installState === 'installed') {
      installedById.set(addon.id, addon);
    }
  }

  const ordered: string[] = [];
  const seen = new Set<string>();
  for (const id of loadPriority?.orderedAddonIds ?? []) {
    if (installedById.has(id) && !seen.has(id)) {
      seen.add(id);
      ordered.push(id);
    }
  }

  const remaining: AddonSummary[] = [];
  for (const addon of installedById.values()) {
    if (!seen.has(addon.id)) {
      remaining.push(addon);
    }
  }
  remaining.sort((a, b) => {
    if (a.enabled !== b.enabled) return a.enabled ? -1 : 1;
    const byTitle = a.title.toLowerCase().localeCompare(b.title.toLowerCase());
    return byTitle !== 0 ? byTitle : a.id.localeCompare(b.id);
  });
  for (const addon of remaining) {
    ordered.push(addon.id);
  }
  return ordered;
}

/**
 * Reconciles a local draft order against a refreshed committed order so newly installed
 * addons are appended and uninstalled addons are dropped without discarding user edits.
 */
export function reconcileDraftOrder(
  draftOrder: readonly string[],
  committedOrder: readonly string[],
): string[] {
  const validSet = new Set(committedOrder);
  const next: string[] = [];
  const seen = new Set<string>();
  for (const id of draftOrder) {
    if (validSet.has(id) && !seen.has(id)) {
      seen.add(id);
      next.push(id);
    }
  }
  for (const id of committedOrder) {
    if (!seen.has(id)) {
      seen.add(id);
      next.push(id);
    }
  }
  return next;
}

/**
 * Returns true when a committed `LoadPriorityState` changed due to an explicit save, reorder,
 * or reset (as opposed to background addon installs/deletions that preserve surviving order).
 */
export function didCommittedLoadOrderChange(
  prev: { customOrderActive: boolean; orderedAddonIds: readonly string[] },
  next: { customOrderActive: boolean; orderedAddonIds: readonly string[] },
): boolean {
  if (prev.customOrderActive !== next.customOrderActive) {
    return true;
  }
  if (!next.customOrderActive) {
    return false;
  }
  const nextSet = new Set(next.orderedAddonIds);
  const prevCommon = prev.orderedAddonIds.filter((id) => nextSet.has(id));
  const prevSet = new Set(prevCommon);
  const nextCommon = next.orderedAddonIds.filter((id) => prevSet.has(id));
  return !areOrdersEqual(prevCommon, nextCommon);
}

export function buildPriorityRankMaps(
  orderedAddonIds: readonly string[],
  addonsById: ReadonlyMap<string, AddonSummary>,
  hiddenAddonIds?: ReadonlySet<string>,
): PriorityRankMaps {
  const allRankById = new Map<string, number>();
  const enabledRankById = new Map<string, number>();
  let totalCount = 0;
  let enabledCount = 0;

  for (const id of orderedAddonIds) {
    const addon = addonsById.get(id);
    if (!addon || addon.installState !== 'installed' || hiddenAddonIds?.has(id)) continue;
    totalCount += 1;
    allRankById.set(id, totalCount);
    if (addon.enabled) {
      enabledCount += 1;
      enabledRankById.set(id, enabledCount);
    }
  }

  return { allRankById, enabledRankById, enabledCount, totalCount };
}

export interface BuildPriorityDisplayRowsParams {
  orderedAddonIds: readonly string[];
  addonsById: ReadonlyMap<string, AddonSummary>;
  bundles: readonly BundleRecord[];
  collapseBundles: boolean;
  scope: PriorityScope;
  hiddenAddonIds?: ReadonlySet<string>;
}

/**
 * Builds the visible priority list rows for the given scope.
 * Hidden addons (from content filter) are omitted from the visual list while staying intact
 * in the underlying `orderedAddonIds` array.
 */
export function buildPriorityDisplayRows({
  orderedAddonIds,
  addonsById,
  bundles,
  collapseBundles,
  scope,
  hiddenAddonIds,
}: BuildPriorityDisplayRowsParams): PriorityDisplayRow[] {
  const inScope = (addon: AddonSummary): boolean =>
    addon.installState === 'installed' &&
    !hiddenAddonIds?.has(addon.id) &&
    (scope === 'all' || addon.enabled);

  const posById = new Map<string, number>();
  orderedAddonIds.forEach((id, idx) => {
    if (!posById.has(id)) posById.set(id, idx);
  });

  // Map each visible member of a collapsible bundle to its bundle descriptor.
  const bundleByMemberId = new Map<
    string,
    {
      bundle: BundleRecord;
      visibleMembers: AddonSummary[];
      allInstalledIds: string[];
    }
  >();

  if (collapseBundles) {
    const claimed = new Set<string>();
    for (const bundle of bundles) {
      const installed = getInstalledBundleMembers(bundle, addonsById).filter(
        (m) => !claimed.has(m.id),
      );
      if (!canCollapseCampaignBundle(installed)) continue;

      const sortedInstalled = [...installed].sort(
        (a, b) => (posById.get(a.id) ?? Number.MAX_SAFE_INTEGER) - (posById.get(b.id) ?? Number.MAX_SAFE_INTEGER),
      );
      const visibleMembers = sortedInstalled.filter(inScope);
      if (visibleMembers.length < 2) continue;

      const allInstalledIds = sortedInstalled.map((m) => m.id);
      const descriptor = { bundle, visibleMembers, allInstalledIds };
      for (const m of sortedInstalled) {
        claimed.add(m.id);
      }
      for (const m of visibleMembers) {
        bundleByMemberId.set(m.id, descriptor);
      }
    }
  }

  const rows: PriorityDisplayRow[] = [];
  const emittedBundleIds = new Set<string>();

  for (const id of orderedAddonIds) {
    const addon = addonsById.get(id);
    if (!addon || !inScope(addon)) continue;

    const bundled = bundleByMemberId.get(id);
    if (bundled) {
      if (emittedBundleIds.has(bundled.bundle.id)) continue;
      emittedBundleIds.add(bundled.bundle.id);
      const enabledCount = bundled.visibleMembers.filter((m) => m.enabled).length;
      rows.push({
        kind: 'bundle',
        key: `bundle:${bundled.bundle.id}`,
        bundle: bundled.bundle,
        members: bundled.visibleMembers,
        memberIds: bundled.allInstalledIds,
        enabledCount,
        totalCount: bundled.visibleMembers.length,
        anyEnabled: enabledCount > 0,
      });
      continue;
    }

    rows.push({
      kind: 'addon',
      key: `addon:${addon.id}`,
      addon,
      memberIds: [addon.id],
      enabledCount: addon.enabled ? 1 : 0,
      totalCount: 1,
      anyEnabled: addon.enabled,
    });
  }

  return rows;
}

/**
 * Reorders `visibleRows[fromIndex]` to `toIndex` inside the full `fullOrder` array while
 * keeping hidden or out-of-scope (e.g. disabled) addons in their relative positions.
 */
export function reorderPriorityRow(
  fullOrder: readonly string[],
  visibleRows: readonly PriorityDisplayRow[],
  fromIndex: number,
  toIndex: number,
): string[] {
  if (
    visibleRows.length < 2 ||
    fromIndex < 0 ||
    fromIndex >= visibleRows.length
  ) {
    return [...fullOrder];
  }
  const clampedTarget = Math.max(0, Math.min(visibleRows.length - 1, Math.trunc(toIndex)));
  if (clampedTarget === fromIndex) {
    return [...fullOrder];
  }

  const movingRow = visibleRows[fromIndex];
  const movingSet = new Set(movingRow.memberIds);
  const movingIds = fullOrder.filter((id) => movingSet.has(id));
  if (movingIds.length === 0) {
    return [...fullOrder];
  }

  const remaining = fullOrder.filter((id) => !movingSet.has(id));
  const remainingRows = visibleRows.filter((_, idx) => idx !== fromIndex);

  if (clampedTarget === 0) {
    return [...movingIds, ...remaining];
  }
  if (clampedTarget >= remainingRows.length) {
    return [...remaining, ...movingIds];
  }

  const anchorRow = remainingRows[clampedTarget];
  const anchorIds =
    anchorRow.kind === 'bundle'
      ? anchorRow.members.map((m) => m.id)
      : anchorRow.memberIds;
  const anchorSet = new Set(anchorIds);
  const insertPos = remaining.findIndex((id) => anchorSet.has(id));
  if (insertPos < 0) {
    return [...remaining, ...movingIds];
  }

  const next = [...remaining];
  next.splice(insertPos, 0, ...movingIds);
  return next;
}

export interface PriorityDropTarget {
  hoverIndex: number;
  placement: 'before' | 'after';
  toIndex: number;
}

/**
 * Computes the visual drop target and destination index in `allScopeRows` when dragging a row
 * across either an unfiltered or search-filtered list. Suppresses visual no-op drops adjacent
 * to the dragged item in the visible list.
 */
export function computePriorityDropTarget(
  fromDisplayIndex: number,
  hoverDisplayIndex: number,
  fromScopeIndex: number,
  hoverScopeIndex: number,
  placement: 'before' | 'after',
): PriorityDropTarget | null {
  const displaySlot = placement === 'before' ? hoverDisplayIndex : hoverDisplayIndex + 1;
  if (displaySlot === fromDisplayIndex || displaySlot === fromDisplayIndex + 1) {
    return null;
  }
  const scopeSlot = placement === 'before' ? hoverScopeIndex : hoverScopeIndex + 1;
  const toIndex = scopeSlot > fromScopeIndex ? scopeSlot - 1 : scopeSlot;
  return { hoverIndex: hoverScopeIndex, placement, toIndex };
}

/**
 * Moves `targetIds` to the top (index 0) of `fullOrder`, preserving their existing order.
 */
export function boostAddonIdsToTop(
  fullOrder: readonly string[],
  targetIds: readonly string[],
): string[] {
  if (targetIds.length === 0) return [...fullOrder];
  const targetSet = new Set(targetIds);
  const moving = fullOrder.filter((id) => targetSet.has(id));
  if (moving.length === 0) return [...fullOrder];
  const rest = fullOrder.filter((id) => !targetSet.has(id));
  return [...moving, ...rest];
}

/**
 * Moves `targetIds` to the bottom (end) of `fullOrder`, preserving their existing order.
 */
export function demoteAddonIdsToBottom(
  fullOrder: readonly string[],
  targetIds: readonly string[],
): string[] {
  if (targetIds.length === 0) return [...fullOrder];
  const targetSet = new Set(targetIds);
  const moving = fullOrder.filter((id) => targetSet.has(id));
  if (moving.length === 0) return [...fullOrder];
  const rest = fullOrder.filter((id) => !targetSet.has(id));
  return [...rest, ...moving];
}

/**
 * Sorts installed addons by the folder tree DFS order (respecting folder `sortOrder` and
 * per-folder member ordering), followed by unorganized addons in their existing order.
 */
export function sortOrderByFolderTree(
  tree: FolderTreeIndex,
  fullOrder: readonly string[],
  addonsById: ReadonlyMap<string, AddonSummary>,
): string[] {
  const installedSet = new Set<string>();
  for (const id of fullOrder) {
    if (addonsById.get(id)?.installState === 'installed') {
      installedSet.add(id);
    }
  }

  const next: string[] = [];
  const seen = new Set<string>();
  const pushIfValid = (id: string) => {
    if (installedSet.has(id) && !seen.has(id)) {
      seen.add(id);
      next.push(id);
    }
  };

  const walk = (nodes: readonly FolderTreeNode[]) => {
    for (const node of nodes) {
      for (const aid of node.folder.addonIds) {
        pushIfValid(aid);
      }
      for (const aid of node.directAddonIds) {
        pushIfValid(aid);
      }
      walk(node.children);
    }
  };
  walk(tree.roots);

  for (const id of fullOrder) {
    pushIfValid(id);
  }
  return next;
}

/**
 * Computes per-row rank delta (`committedIndex - draftIndex`).
 * Positive means moved higher (toward #1), negative means moved lower.
 */
export function computeRowRankDeltas(
  committedRows: readonly PriorityDisplayRow[],
  draftRows: readonly PriorityDisplayRow[],
): Map<string, number> {
  const committedIdx = new Map<string, number>();
  committedRows.forEach((row, idx) => committedIdx.set(row.key, idx));

  const deltas = new Map<string, number>();
  draftRows.forEach((row, idx) => {
    const prev = committedIdx.get(row.key);
    if (prev !== undefined && prev !== idx) {
      deltas.set(row.key, prev - idx);
    }
  });
  return deltas;
}
