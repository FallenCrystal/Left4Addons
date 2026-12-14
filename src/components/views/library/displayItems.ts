import type { AddonNamePreference, AddonSummary, BundleRecord } from '../../../api/ipc';
import {
  getAddonSearchRedaction,
  isAddonTitleRedacted,
  resolveBundleCoverPresentation,
  type FilterLookupSource,
} from '../../../utils/contentFilter';
import { compareContentTags } from '../../../utils/contentTags';
import { formatAddonDisplayName, matchesAddonSearch } from '../../../utils/format';
import {
  canCollapseCampaignBundle,
  getInstalledBundleMembers,
  isRemoteUnavailable,
} from './bundleHelpers';

export type LibraryScope = 'all' | 'loading' | 'workshop' | 'disabled' | 'updates' | 'removed';
export type LibrarySort = 'title' | 'size' | 'enabled' | 'disabled' | 'priority';

export interface ExternalAddonFilter {
  label: string;
  addonIds?: string[];
  workshopIds?: string[];
}

export type LibraryDisplayItem =
  | { kind: 'addon'; addon: AddonSummary }
  | {
      kind: 'bundle';
      bundle: BundleRecord;
      allMembers: AddonSummary[];
      allKnownMembers: AddonSummary[];
      visibleMembers: AddonSummary[];
      matchedMembers: AddonSummary[];
    };

export interface LibraryScopeCounts {
  all: number;
  loading: number;
  workshop: number;
  disabled: number;
  updates: number;
  removed: number;
}

export function computeLibraryCounts(addons: AddonSummary[]): LibraryScopeCounts {
  const counts: LibraryScopeCounts = {
    all: addons.length,
    loading: 0,
    workshop: 0,
    disabled: 0,
    updates: 0,
    removed: 0,
  };
  for (const a of addons) {
    if (a.installState === 'installed') {
      if (a.primaryDir === 'loading') counts.loading += 1;
      if (a.primaryDir === 'workshop') counts.workshop += 1;
      if (!a.enabled) counts.disabled += 1;
    }
    if (a.updateAvailable) counts.updates += 1;
    if (isRemoteUnavailable(a)) counts.removed += 1;
  }
  return counts;
}

export function computeAvailableCategories(addons: AddonSummary[]): Array<[string, number]> {
  const map = new Map<string, number>();
  for (const a of addons) {
    for (const c of a.categories.length === 0 ? ['Other'] : a.categories) {
      map.set(c, (map.get(c) ?? 0) + 1);
    }
  }
  return Array.from(map.entries()).sort((a, b) => b[1] - a[1]);
}

export function computeAvailableContentTags(
  addons: AddonSummary[],
  excludedAddonIds?: ReadonlySet<string>,
): Array<[string, number]> {
  const map = new Map<string, number>();
  for (const a of addons) {
    if (excludedAddonIds?.has(a.id) || !a.contentTags?.length) continue;
    for (const tag of new Set(a.contentTags)) {
      map.set(tag, (map.get(tag) ?? 0) + 1);
    }
  }
  return Array.from(map.entries()).sort((a, b) => b[1] - a[1] || compareContentTags(a[0], b[0]));
}

export interface BuildLibraryDisplayItemsParams {
  addons: AddonSummary[];
  addonsById: Map<string, AddonSummary>;
  bundles: BundleRecord[];
  collapseBundles: boolean;
  externalFilter: ExternalAddonFilter | null;
  scope: LibraryScope;
  effectiveCategory: string;
  effectiveContentTag?: string;
  redactedTagAddonIds?: ReadonlySet<string>;
  trimmedQuery: string;
  sortBy: LibrarySort;
  priorityRankById?: ReadonlyMap<string, number>;
  namePreference: AddonNamePreference;
  hiddenAddonIds?: ReadonlySet<string>;
  enforceHide?: boolean;
  filterCtx?: FilterLookupSource;
}

export function buildLibraryDisplayItems({
  addons,
  addonsById,
  bundles,
  collapseBundles,
  externalFilter,
  scope,
  effectiveCategory,
  effectiveContentTag = 'All',
  redactedTagAddonIds,
  trimmedQuery,
  sortBy,
  priorityRankById,
  namePreference,
  hiddenAddonIds,
  enforceHide = true,
  filterCtx,
}: BuildLibraryDisplayItemsParams): {
  displayItems: LibraryDisplayItem[];
  visibleAddons: AddonSummary[];
  filteredOutCount: number;
} {
  const extAddonSet = externalFilter?.addonIds ? new Set(externalFilter.addonIds) : null;
  const extWorkshopSet = externalFilter?.workshopIds ? new Set(externalFilter.workshopIds) : null;

  const matchesScope = (a: AddonSummary): boolean => {
    if (extAddonSet && !extAddonSet.has(a.id)) return false;
    if (extWorkshopSet && (!a.workshopId || !extWorkshopSet.has(a.workshopId))) return false;
    const installed = a.installState === 'installed';
    switch (scope) {
      case 'loading':
        return installed && a.primaryDir === 'loading';
      case 'workshop':
        return installed && a.primaryDir === 'workshop';
      case 'disabled':
        return installed && !a.enabled;
      case 'updates':
        return Boolean(a.updateAvailable);
      case 'removed':
        return isRemoteUnavailable(a);
      default:
        return true;
    }
  };

  const matchesCategory = (a: AddonSummary): boolean =>
    effectiveCategory === 'All' ||
    (effectiveCategory === 'Other'
      ? a.categories.length === 0 || a.categories.includes('Other')
      : a.categories.includes(effectiveCategory));

  const matchesContentTag = (a: AddonSummary): boolean =>
    effectiveContentTag === 'All' ||
    (!redactedTagAddonIds?.has(a.id) && Boolean(a.contentTags?.includes(effectiveContentTag)));

  const matchesQueryWithVisibility = (a: AddonSummary, forceShowHiddenCards: boolean): boolean =>
    !trimmedQuery ||
    matchesAddonSearch(
      a,
      trimmedQuery,
      filterCtx ? getAddonSearchRedaction(a, filterCtx, { forceShowHiddenCards }) : undefined,
    );
  const matchesQuery = (a: AddonSummary) => matchesQueryWithVisibility(a, !enforceHide);
  const matchesNonQuery = (a: AddonSummary) =>
    matchesScope(a) && matchesCategory(a) && matchesContentTag(a);

  const filteredOutCount = addons.reduce(
    (n, addon) =>
      n +
      (hiddenAddonIds?.has(addon.id) &&
      matchesNonQuery(addon) &&
      matchesQueryWithVisibility(addon, false)
        ? 1
        : 0),
    0,
  );
  const isOmitted = (addon: AddonSummary) => Boolean(enforceHide && hiddenAddonIds?.has(addon.id));

  const items: LibraryDisplayItem[] = [];
  const scopedAddonIdSet = new Set(addons.map((a) => a.id));
  const claimedAddonIds = new Set<string>();
  const isGeneralBrowse =
    scope === 'all' || scope === 'loading' || scope === 'workshop' || scope === 'disabled';

  if (collapseBundles && !externalFilter) {
    for (const bundle of bundles) {
      const unclaimedMembers = getInstalledBundleMembers(bundle, addonsById).filter(
        (a) => scopedAddonIdSet.has(a.id) && !claimedAddonIds.has(a.id) && !isOmitted(a),
      );
      if (!canCollapseCampaignBundle(unclaimedMembers)) continue;

      const scopeMembers = unclaimedMembers.filter(matchesScope);
      if (scopeMembers.length < 2) continue;

      const categoryMembers =
        effectiveCategory === 'All'
          ? scopeMembers
          : effectiveCategory === 'Other'
            ? scopeMembers.every(matchesCategory)
              ? scopeMembers
              : []
            : scopeMembers.filter(matchesCategory);
      const tagMembers =
        effectiveContentTag === 'All'
          ? categoryMembers
          : categoryMembers.filter(matchesContentTag);
      if (tagMembers.length === 0) continue;

      const matchedMembers = tagMembers.filter(matchesQuery);
      const allKnownMembers = bundle.memberAddonIds
        .map((id) => addonsById.get(id))
        .filter((m): m is AddonSummary => Boolean(m));
      const bundlePres = filterCtx
        ? resolveBundleCoverPresentation(tagMembers, filterCtx, {
            allMembers: allKnownMembers,
            bundleCoverImage: bundle.coverImage,
            bundleName: bundle.name,
            forceShowHiddenCards: !enforceHide,
          })
        : null;
      const bundleNameMatched =
        Boolean(trimmedQuery) &&
        !bundlePres?.redactTitle &&
        !bundlePres?.blurWholeCard &&
        bundle.name.toLowerCase().includes(trimmedQuery.toLowerCase());

      if (
        matchedMembers.length >= 2 ||
        bundleNameMatched ||
        (isGeneralBrowse && matchedMembers.length >= 1)
      ) {
        const visibleMembers = matchedMembers.length > 0 ? matchedMembers : tagMembers;
        for (const member of unclaimedMembers) claimedAddonIds.add(member.id);
        items.push({
          kind: 'bundle',
          bundle,
          allMembers: unclaimedMembers,
          allKnownMembers,
          visibleMembers,
          matchedMembers,
        });
      }
    }
  }

  for (const addon of addons) {
    if (!claimedAddonIds.has(addon.id) && !isOmitted(addon) && matchesNonQuery(addon) && matchesQuery(addon)) {
      items.push({ kind: 'addon', addon });
    }
  }

  const itemTitle = (entry: LibraryDisplayItem): string => {
    if (entry.kind === 'bundle') {
      if (filterCtx && entry.visibleMembers.length > 0) {
        const pres = resolveBundleCoverPresentation(entry.visibleMembers, filterCtx, {
          allMembers: entry.allKnownMembers,
          bundleCoverImage: entry.bundle.coverImage,
          bundleName: entry.bundle.name,
          forceShowHiddenCards: !enforceHide,
        });
        if (pres.redactTitle || pres.blurWholeCard) {
          return entry.visibleMembers.find((m) => m.workshopId)?.workshopId ?? entry.bundle.id;
        }
      }
      return entry.bundle.name;
    }
    if (filterCtx && isAddonTitleRedacted(entry.addon, filterCtx)) {
      return entry.addon.workshopId ?? entry.addon.id;
    }
    return formatAddonDisplayName(entry.addon, namePreference);
  };

  const itemSize = (entry: LibraryDisplayItem): number =>
    entry.kind === 'bundle'
      ? entry.allMembers.reduce((sum, m) => (m.installState === 'installed' ? sum + m.fileSize : sum), 0)
      : entry.addon.fileSize;

  const itemStatusScore = (entry: LibraryDisplayItem, disabledFirst: boolean): number => {
    const [enabledScore, disabledScore] = disabledFirst ? [1, 0] : [0, 1];
    if (entry.kind === 'addon') {
      return entry.addon.installState !== 'installed' ? 2 : entry.addon.enabled ? enabledScore : disabledScore;
    }
    const installed = entry.allMembers.filter((m) => m.installState === 'installed');
    return installed.length === 0 ? 2 : installed.some((m) => m.enabled) ? enabledScore : disabledScore;
  };

  const itemPriorityRank = (entry: LibraryDisplayItem): number => {
    if (!priorityRankById) return Number.MAX_SAFE_INTEGER;
    if (entry.kind === 'addon') return priorityRankById.get(entry.addon.id) ?? Number.MAX_SAFE_INTEGER;
    let best = Number.MAX_SAFE_INTEGER;
    for (const m of entry.allMembers) {
      const rank = priorityRankById.get(m.id);
      if (rank !== undefined && rank < best) best = rank;
    }
    return best;
  };

  items.sort((a, b) => {
    if (sortBy === 'priority') {
      const diff = itemPriorityRank(a) - itemPriorityRank(b);
      if (diff !== 0) return diff;
    } else if (sortBy === 'size') {
      return itemSize(b) - itemSize(a);
    } else if (sortBy === 'enabled' || sortBy === 'disabled') {
      const diff = itemStatusScore(a, sortBy === 'disabled') - itemStatusScore(b, sortBy === 'disabled');
      if (diff !== 0) return diff;
    }
    return itemTitle(a).localeCompare(itemTitle(b));
  });

  const visibleAddons: AddonSummary[] = [];
  const seenVisible = new Set<string>();
  for (const item of items) {
    for (const a of item.kind === 'addon' ? [item.addon] : item.visibleMembers) {
      if (!seenVisible.has(a.id)) {
        seenVisible.add(a.id);
        visibleAddons.push(a);
      }
    }
  }

  return { displayItems: items, visibleAddons, filteredOutCount };
}
