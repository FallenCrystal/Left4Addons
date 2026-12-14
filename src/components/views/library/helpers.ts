import type {
  AddonDirType,
  AddonNamePreference,
  AddonSummary,
  BundleRecord,
} from '../../../api/ipc';
import {
  getAddonSearchRedaction,
  isAddonTitleRedacted,
  resolveBundleCoverPresentation,
  resolveLibraryAddonCardFilter,
  shouldRedactAddonContentTags,
  type BundleCoverPresentation,
  type FilterLookupSource,
} from '../../../utils/contentFilter';
import { compareContentTags } from '../../../utils/contentTags';
import {
  formatAddonDisplayName,
  matchesAddonSearch,
  resolveAddonMetadataTitle,
} from '../../../utils/format';

export type LibraryScope =
  | 'all'
  | 'loading'
  | 'workshop'
  | 'disabled'
  | 'updates'
  | 'removed';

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

export interface BundleSummaryInfo {
  installed: AddonSummary[];
  loading: AddonSummary[];
  workshopInstalled: AddonSummary[];
  enabledLoading: AddonSummary[];
  enabledInstalled: AddonSummary[];
  totalSize: number;
  firstPath: string | undefined;
  firstWorkshopId: string | undefined;
  hasDummyBypass: boolean;
  updateAvailable: boolean;
  removedUpstream: boolean;
  allLoadingEnabled: boolean;
  noneLoadingEnabled: boolean;
  primaryDir: AddonDirType | undefined;
}

export function isRemoteUnavailable(addon: AddonSummary): boolean {
  return (
    addon.remoteStatus === 'removed' ||
    addon.remoteStatus === 'private_or_unavailable'
  );
}

export function resolveLibraryMetadataTitle(
  addon: AddonSummary,
  namePreference: AddonNamePreference,
  filterCtx?: FilterLookupSource,
): string | undefined {
  if (filterCtx && isAddonTitleRedacted(addon, filterCtx)) {
    return undefined;
  }
  return resolveAddonMetadataTitle(
    addon,
    namePreference === 'addon_title' ? 'addon_title' : 'workshop_title',
  );
}

export function getInstalledBundleMembers(
  bundle: BundleRecord,
  addonsById: ReadonlyMap<string, AddonSummary>,
): AddonSummary[] {
  return bundle.memberAddonIds
    .map((id) => addonsById.get(id))
    .filter((addon): addon is AddonSummary => addon?.installState === 'installed');
}

export function canCollapseCampaignBundle(installedMembers: readonly AddonSummary[]): boolean {
  return (
    installedMembers.length >= 2 &&
    installedMembers.some(
      (member) =>
        member.maps.length > 0 ||
        member.categories.includes('Campaign') ||
        member.categories.includes('Map'),
    )
  );
}

export function summarizeBundle(allMembers: AddonSummary[]): BundleSummaryInfo {
  const installed = allMembers.filter((m) => m.installState === 'installed');
  const loading = installed.filter((m) => m.primaryDir === 'loading');
  const workshopInstalled = installed.filter((m) => m.primaryDir === 'workshop');
  const enabledLoading = loading.filter((m) => m.enabled);
  const enabledInstalled = installed.filter((m) => m.enabled);
  const totalSize = installed.reduce((acc, m) => acc + m.fileSize, 0);
  const firstPath = installed.find((m) => m.currentPath)?.currentPath;
  const firstWorkshopId = allMembers.find((m) => m.workshopId)?.workshopId;
  const hasDummyBypass = allMembers.some((m) => m.hasDummyBypass);
  const updateAvailable = allMembers.some((m) => m.updateAvailable);
  const removedUpstream = allMembers.some(isRemoteUnavailable);
  const allLoadingEnabled = loading.length > 0 && enabledLoading.length === loading.length;
  const noneLoadingEnabled = loading.length > 0 && enabledLoading.length === 0;
  const primaryDir: AddonDirType | undefined =
    loading.length > 0
      ? 'loading'
      : workshopInstalled.length > 0
        ? 'workshop'
        : undefined;

  return {
    installed,
    loading,
    workshopInstalled,
    enabledLoading,
    enabledInstalled,
    totalSize,
    firstPath,
    firstWorkshopId,
    hasDummyBypass,
    updateAvailable,
    removedUpstream,
    allLoadingEnabled,
    noneLoadingEnabled,
    primaryDir,
  };
}

export function computeLibraryCounts(addons: AddonSummary[]): LibraryScopeCounts {
  let loadingCount = 0;
  let workshopCount = 0;
  let disabledCount = 0;
  let updatesCount = 0;
  let removedCount = 0;

  for (const a of addons) {
    if (a.installState === 'installed') {
      if (a.primaryDir === 'loading') loadingCount += 1;
      if (a.primaryDir === 'workshop') workshopCount += 1;
      if (!a.enabled) disabledCount += 1;
    }
    if (a.updateAvailable) updatesCount += 1;
    if (isRemoteUnavailable(a)) {
      removedCount += 1;
    }
  }

  return {
    all: addons.length,
    loading: loadingCount,
    workshop: workshopCount,
    disabled: disabledCount,
    updates: updatesCount,
    removed: removedCount,
  };
}

export function computeAvailableCategories(addons: AddonSummary[]): Array<[string, number]> {
  const map = new Map<string, number>();
  for (const a of addons) {
    if (a.categories.length === 0) {
      map.set('Other', (map.get('Other') ?? 0) + 1);
    } else {
      for (const c of a.categories) {
        map.set(c, (map.get(c) ?? 0) + 1);
      }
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
    if (excludedAddonIds?.has(a.id)) continue;
    const tags = a.contentTags;
    if (!tags || tags.length === 0) continue;
    const seen = new Set<string>();
    for (const tag of tags) {
      if (!seen.has(tag)) {
        seen.add(tag);
        map.set(tag, (map.get(tag) ?? 0) + 1);
      }
    }
  }
  return Array.from(map.entries()).sort((a, b) => b[1] - a[1] || compareContentTags(a[0], b[0]));
}

export function collectBundleContentTags(members: readonly AddonSummary[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const member of members) {
    for (const tag of member.contentTags ?? []) {
      if (!seen.has(tag)) {
        seen.add(tag);
        out.push(tag);
      }
    }
  }
  return out.sort(compareContentTags);
}

export function resolveFilteredBundleContentTags(
  visibleMembers: readonly AddonSummary[],
  coverPres: Pick<BundleCoverPresentation, 'redactAuthor' | 'redactTitle' | 'blurWholeCard'>,
  filterCtx: FilterLookupSource,
  forceShowHiddenCards: boolean = false,
): string[] {
  if (coverPres.redactAuthor || coverPres.redactTitle || coverPres.blurWholeCard) {
    return [];
  }
  return collectBundleContentTags(
    visibleMembers.filter(
      (member) =>
        !shouldRedactAddonContentTags(
          resolveLibraryAddonCardFilter(member, filterCtx, { forceShowHiddenCards }),
          { includeHidden: !forceShowHiddenCards },
        ),
    ),
  );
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
  const extWorkshopSet = externalFilter?.workshopIds
    ? new Set(externalFilter.workshopIds)
    : null;

  const matchesScope = (a: AddonSummary): boolean => {
    if (extAddonSet && !extAddonSet.has(a.id)) return false;
    if (extWorkshopSet && (!a.workshopId || !extWorkshopSet.has(a.workshopId))) return false;

    if (scope === 'loading' && (a.installState !== 'installed' || a.primaryDir !== 'loading')) {
      return false;
    }
    if (scope === 'workshop' && (a.installState !== 'installed' || a.primaryDir !== 'workshop')) {
      return false;
    }
    if (scope === 'disabled' && (a.installState !== 'installed' || a.enabled)) {
      return false;
    }
    if (scope === 'updates' && !a.updateAvailable) {
      return false;
    }
    if (scope === 'removed' && !isRemoteUnavailable(a)) {
      return false;
    }
    return true;
  };

  const matchesCategory = (a: AddonSummary): boolean => {
    if (effectiveCategory === 'All') return true;
    if (effectiveCategory === 'Other') {
      return a.categories.length === 0 || a.categories.includes('Other');
    }
    return a.categories.includes(effectiveCategory);
  };

  const matchesContentTag = (a: AddonSummary): boolean => {
    if (effectiveContentTag === 'All') return true;
    if (redactedTagAddonIds?.has(a.id)) return false;
    return Boolean(a.contentTags?.includes(effectiveContentTag));
  };

  const matchesQueryWithVisibility = (a: AddonSummary, forceShowHiddenCards: boolean): boolean => {
    if (!trimmedQuery) return true;
    const redaction = filterCtx
      ? getAddonSearchRedaction(a, filterCtx, { forceShowHiddenCards })
      : undefined;
    return matchesAddonSearch(a, trimmedQuery, redaction);
  };
  const matchesQuery = (a: AddonSummary): boolean => matchesQueryWithVisibility(a, !enforceHide);

  let filteredOutCount = 0;
  for (const addon of addons) {
    if (
      hiddenAddonIds?.has(addon.id) &&
      matchesScope(addon) &&
      matchesCategory(addon) &&
      matchesContentTag(addon) &&
      matchesQueryWithVisibility(addon, false)
    ) {
      filteredOutCount += 1;
    }
  }

  const isOmittedByFilter = (addon: AddonSummary): boolean =>
    Boolean(enforceHide && hiddenAddonIds?.has(addon.id));

  const items: LibraryDisplayItem[] = [];
  const scopedAddonIdSet = new Set(addons.map((a) => a.id));
  const claimedAddonIds = new Set<string>();
  const isGeneralBrowse =
    scope === 'all' || scope === 'loading' || scope === 'workshop' || scope === 'disabled';

  if (collapseBundles && !externalFilter) {
    for (const bundle of bundles) {
      const unclaimedMembers = getInstalledBundleMembers(bundle, addonsById).filter(
        (addon) =>
          scopedAddonIdSet.has(addon.id) &&
          !claimedAddonIds.has(addon.id) &&
          !isOmittedByFilter(addon),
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
      if (categoryMembers.length === 0) continue;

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
      const bundleTitleRedacted = Boolean(bundlePres?.redactTitle || bundlePres?.blurWholeCard);
      const bundleNameMatched =
        Boolean(trimmedQuery) &&
        !bundleTitleRedacted &&
        bundle.name.toLowerCase().includes(trimmedQuery.toLowerCase());

      const shouldCollapse =
        matchedMembers.length >= 2 ||
        bundleNameMatched ||
        (isGeneralBrowse && matchedMembers.length >= 1);

      if (shouldCollapse) {
        const visibleMembers = matchedMembers.length > 0 ? matchedMembers : tagMembers;
        for (const member of unclaimedMembers) {
          claimedAddonIds.add(member.id);
        }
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
    if (claimedAddonIds.has(addon.id) || isOmittedByFilter(addon)) continue;
    if (
      matchesScope(addon) &&
      matchesCategory(addon) &&
      matchesContentTag(addon) &&
      matchesQuery(addon)
    ) {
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
      ? entry.allMembers.reduce(
          (sum, m) => (m.installState === 'installed' ? sum + m.fileSize : sum),
          0,
        )
      : entry.addon.fileSize;

  const itemStatusScore = (entry: LibraryDisplayItem, disabledFirst: boolean): number => {
    const enabledScore = disabledFirst ? 1 : 0;
    const disabledScore = disabledFirst ? 0 : 1;
    if (entry.kind === 'addon') {
      return entry.addon.installState !== 'installed'
        ? 2
        : entry.addon.enabled
          ? enabledScore
          : disabledScore;
    }
    const installed = entry.allMembers.filter((m) => m.installState === 'installed');
    if (installed.length === 0) return 2;
    return installed.some((m) => m.enabled) ? enabledScore : disabledScore;
  };

  const itemPriorityRank = (entry: LibraryDisplayItem): number => {
    if (!priorityRankById) return Number.MAX_SAFE_INTEGER;
    if (entry.kind === 'addon') {
      return priorityRankById.get(entry.addon.id) ?? Number.MAX_SAFE_INTEGER;
    }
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
    }
    if (sortBy === 'size') return itemSize(b) - itemSize(a);
    if (sortBy === 'enabled' || sortBy === 'disabled') {
      const disabledFirst = sortBy === 'disabled';
      const diff = itemStatusScore(a, disabledFirst) - itemStatusScore(b, disabledFirst);
      if (diff !== 0) return diff;
    }
    return itemTitle(a).localeCompare(itemTitle(b));
  });

  const flattenedVisible: AddonSummary[] = [];
  const seenVisible = new Set<string>();
  for (const item of items) {
    if (item.kind === 'addon') {
      if (!seenVisible.has(item.addon.id)) {
        seenVisible.add(item.addon.id);
        flattenedVisible.push(item.addon);
      }
    } else {
      for (const m of item.visibleMembers) {
        if (!seenVisible.has(m.id)) {
          seenVisible.add(m.id);
          flattenedVisible.push(m);
        }
      }
    }
  }

  return { displayItems: items, visibleAddons: flattenedVisible, filteredOutCount };
}
