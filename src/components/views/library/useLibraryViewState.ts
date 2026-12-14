import { useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import type {
  AddonFolder,
  AddonNamePreference,
  AddonSummary,
  BundleRecord,
  LoadPriorityState,
} from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import {
  addonFilterKey,
  resolveAddonVerdict,
  resolveLibraryAddonCardFilter,
  shouldRedactAddonContentTags,
} from '../../../utils/contentFilter';
import { formatContentTag } from '../../../utils/contentTags';
import {
  buildPriorityRankMaps,
  resolveEffectiveLoadOrder,
} from '../organize/priorityHelpers';
import { buildFolderTree, getFolderBadgeFromTree } from '../organize/treeHelpers';
import {
  buildLibraryDisplayItems,
  canCollapseCampaignBundle,
  computeAvailableCategories,
  computeAvailableContentTags,
  computeLibraryCounts,
  getInstalledBundleMembers,
  type ExternalAddonFilter,
  type LibraryDisplayItem,
  type LibraryScope,
  type LibrarySort,
} from './helpers';
import type { LibraryFolderBadgeInfo } from './LibraryGrid';

export interface UseLibraryViewStateParams {
  addons: AddonSummary[];
  bundles: BundleRecord[];
  folders: AddonFolder[];
  loadPriority?: LoadPriorityState;
  namePreference: AddonNamePreference;
  useIdiomaticWeaponNames: boolean;
  requestedContentTag: { tag: string; nonce: number } | null;
  collapseBundles: boolean;
  externalFilter: ExternalAddonFilter | null;
  onClearExternalFilter: () => void;
}

export function useLibraryViewState({
  addons,
  bundles,
  folders,
  loadPriority,
  namePreference,
  useIdiomaticWeaponNames,
  requestedContentTag,
  collapseBundles,
  externalFilter,
  onClearExternalFilter,
}: UseLibraryViewStateParams) {
  const { t } = useTranslation();
  const [query, setQuery] = useState('');
  const [scope, setScope] = useState<LibraryScope>('all');
  const [category, setCategory] = useState<string>('All');
  const [contentTag, setContentTag] = useState<string>(() => requestedContentTag?.tag ?? 'All');
  const [trackedContentTagNonce, setTrackedContentTagNonce] = useState<number>(
    requestedContentTag?.nonce ?? 0,
  );
  const [sortBy, setSortBy] = useState<LibrarySort>('title');
  const [layout, setLayout] = useState<'grid' | 'list'>('grid');
  const [batchMode, setBatchMode] = useState(false);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());
  const [inspectedBundleId, setInspectedBundleId] = useState<string | null>(null);
  const [bundleTab, setBundleTab] = useState<'members' | 'maps'>('members');

  if (requestedContentTag && requestedContentTag.nonce !== trackedContentTagNonce) {
    setTrackedContentTagNonce(requestedContentTag.nonce);
    setContentTag(requestedContentTag.tag);
    setScope('all');
    setCategory('All');
    setQuery('');
  }

  const trimmedQuery = query.trim();

  const addonsById = useMemo(() => {
    const map = new Map<string, AddonSummary>();
    for (const a of addons) map.set(a.id, a);
    return map;
  }, [addons]);

  const counts = useMemo(() => computeLibraryCounts(addons), [addons]);
  const availableCategories = useMemo(() => computeAvailableCategories(addons), [addons]);

  const effectiveScope = useMemo<LibraryScope>(() => {
    if (scope === 'loading' && counts.loading === 0) return 'all';
    if (scope === 'workshop' && counts.workshop === 0) return 'all';
    if (scope === 'disabled' && counts.disabled === 0) return 'all';
    if (scope === 'updates' && counts.updates === 0) return 'all';
    if (scope === 'removed' && counts.removed === 0) return 'all';
    return scope;
  }, [scope, counts]);

  const effectiveCategory = useMemo(() => {
    if (category === 'All') return 'All';
    return availableCategories.some(([cat]) => cat === category) ? category : 'All';
  }, [category, availableCategories]);

  const categoryOptions = useMemo(
    () => [
      { value: 'All', label: t('library.allCategories'), count: addons.length },
      ...availableCategories
        .filter(([, count]) => count > 0)
        .map(([cat, count]) => ({
          value: cat,
          label: t(`categories.${cat}`, { defaultValue: cat }),
          count,
        })),
    ],
    [addons.length, availableCategories, t],
  );

  const hasCollapsibleBundles = useMemo(
    () =>
      bundles.some((bundle) =>
        canCollapseCampaignBundle(getInstalledBundleMembers(bundle, addonsById)),
      ),
    [bundles, addonsById],
  );

  const filterCtx = useContentFilterContext();
  const { filterConfig, prioritizeFilterTargets } = filterCtx;
  const [showingFilteredCards, setShowingFilteredCards] = useState(false);

  const hiddenAddonIds = useMemo(() => {
    const hidden = new Set<string>();
    if (!filterConfig.enabled || !filterConfig.applyToLibrary) {
      return hidden;
    }
    for (const addon of addons) {
      if (resolveLibraryAddonCardFilter(addon, filterCtx).hiddenCard) {
        hidden.add(addon.id);
      }
    }
    return hidden;
  }, [addons, filterConfig.applyToLibrary, filterConfig.enabled, filterCtx]);

  const redactedTagAddonIds = useMemo(() => {
    const redacted = new Set<string>();
    for (const addon of addons) {
      const state = resolveLibraryAddonCardFilter(addon, filterCtx, {
        forceShowHiddenCards: showingFilteredCards,
      });
      if (shouldRedactAddonContentTags(state, { includeHidden: !showingFilteredCards })) {
        redacted.add(addon.id);
      }
    }
    return redacted;
  }, [addons, filterCtx, showingFilteredCards]);

  const availableContentTags = useMemo(
    () => computeAvailableContentTags(addons, redactedTagAddonIds),
    [addons, redactedTagAddonIds],
  );

  const effectiveContentTag = useMemo(() => {
    if (contentTag === 'All') return 'All';
    return availableContentTags.some(([tag]) => tag === contentTag) ? contentTag : 'All';
  }, [contentTag, availableContentTags]);

  const contentTagOptions = useMemo(() => {
    const visibleAllCount = showingFilteredCards
      ? addons.length
      : addons.length - hiddenAddonIds.size;
    return [
      { value: 'All', label: t('library.allContentTags'), count: visibleAllCount },
      ...availableContentTags.map(([tag, count]) => ({
        value: tag,
        label: formatContentTag(tag, t, useIdiomaticWeaponNames),
        count,
      })),
    ];
  }, [
    addons.length,
    availableContentTags,
    hiddenAddonIds.size,
    showingFilteredCards,
    t,
    useIdiomaticWeaponNames,
  ]);

  const folderTree = useMemo(
    () => buildFolderTree(folders, addons, addonsById, bundles, collapseBundles),
    [folders, addons, addonsById, bundles, collapseBundles],
  );

  const extFilterKey = externalFilter
    ? `${externalFilter.label}|${externalFilter.addonIds?.join(',') ?? ''}|${externalFilter.workshopIds?.join(',') ?? ''}`
    : '';
  const filterResetKey = `${effectiveScope}|${effectiveCategory}|${extFilterKey}`;
  const [trackedFilterResetKey, setTrackedFilterResetKey] = useState(filterResetKey);
  if (trackedFilterResetKey !== filterResetKey) {
    setTrackedFilterResetKey(filterResetKey);
    if (showingFilteredCards) {
      setShowingFilteredCards(false);
    }
  }

  const priorityRankMaps = useMemo(
    () =>
      buildPriorityRankMaps(
        resolveEffectiveLoadOrder(addons, loadPriority),
        addonsById,
        showingFilteredCards ? undefined : hiddenAddonIds,
      ),
    [addons, loadPriority, addonsById, showingFilteredCards, hiddenAddonIds],
  );
  const activePriorityRankById = priorityRankMaps.allRankById;

  const { displayItems, visibleAddons, filteredOutCount } = useMemo(
    () =>
      buildLibraryDisplayItems({
        addons,
        addonsById,
        bundles,
        collapseBundles,
        externalFilter,
        scope: effectiveScope,
        effectiveCategory,
        effectiveContentTag,
        redactedTagAddonIds,
        trimmedQuery,
        sortBy,
        priorityRankById: activePriorityRankById,
        namePreference,
        hiddenAddonIds,
        enforceHide: !showingFilteredCards,
        filterCtx,
      }),
    [
      addons,
      addonsById,
      bundles,
      collapseBundles,
      externalFilter,
      effectiveScope,
      effectiveCategory,
      effectiveContentTag,
      redactedTagAddonIds,
      trimmedQuery,
      sortBy,
      activePriorityRankById,
      namePreference,
      hiddenAddonIds,
      showingFilteredCards,
      filterCtx,
    ],
  );

  const prioritizedVisibleKeysSig = useMemo(() => {
    const keys: string[] = [];
    const seen = new Set<string>();
    const limit = 24;
    const pushIfPending = (addon: AddonSummary) => {
      if (keys.length >= limit) return;
      if (filterCtx.exclusionsByAddonId.get(addon.id)?.fingerprintValid) return;
      const verdict = resolveAddonVerdict(addon, filterCtx);
      if (verdict === null || (verdict !== undefined && verdict.complete !== false)) return;
      const key = addonFilterKey(addon.id);
      if (!seen.has(key)) {
        seen.add(key);
        keys.push(key);
      }
    };
    for (const item of displayItems) {
      if (keys.length >= limit) break;
      if (item.kind === 'addon') {
        pushIfPending(item.addon);
      } else {
        for (const member of item.visibleMembers) {
          if (keys.length >= limit) break;
          pushIfPending(member);
        }
      }
    }
    return keys.join('\0');
  }, [displayItems, filterCtx]);

  useEffect(() => {
    prioritizeFilterTargets(
      prioritizedVisibleKeysSig ? prioritizedVisibleKeysSig.split('\0') : [],
      { owner: 'library-visible' },
    );
  }, [prioritizedVisibleKeysSig, prioritizeFilterTargets]);

  useEffect(() => {
    return () => {
      prioritizeFilterTargets([], { owner: 'library-visible' });
    };
  }, [prioritizeFilterTargets]);

  const existingIds = useMemo(() => new Set(addons.map((a) => a.id)), [addons]);
  const validSelectedIds = useMemo(() => {
    const next = new Set<string>();
    for (const id of selectedIds) {
      if (existingIds.has(id)) next.add(id);
    }
    return next;
  }, [selectedIds, existingIds]);

  const visibleSelectedAddons = useMemo(() => {
    const out: AddonSummary[] = [];
    const seen = new Set<string>();
    for (const item of displayItems) {
      if (item.kind === 'addon') {
        if (validSelectedIds.has(item.addon.id) && !seen.has(item.addon.id)) {
          seen.add(item.addon.id);
          out.push(item.addon);
        }
      } else {
        const eligible =
          item.matchedMembers.length > 0
            ? item.matchedMembers
            : item.visibleMembers.length > 0 &&
                item.visibleMembers.every((m) => validSelectedIds.has(m.id))
              ? item.visibleMembers
              : [];
        for (const m of eligible) {
          if (validSelectedIds.has(m.id) && !seen.has(m.id)) {
            seen.add(m.id);
            out.push(m);
          }
        }
      }
    }
    return out;
  }, [displayItems, validSelectedIds]);

  const visibleSelectedIds = useMemo(
    () => visibleSelectedAddons.map((a) => a.id),
    [visibleSelectedAddons],
  );
  const hiddenSelectedCount = validSelectedIds.size - visibleSelectedAddons.length;
  const showBatchBar = batchMode || validSelectedIds.size > 0;

  const toggleSelect = (id: string) => {
    setSelectedIds((prev) => {
      const next = new Set<string>();
      for (const existing of prev) {
        if (existingIds.has(existing)) next.add(existing);
      }
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const toggleSelectMany = (ids: string[]) => {
    if (ids.length === 0) return;
    setSelectedIds((prev) => {
      const next = new Set<string>();
      for (const existing of prev) {
        if (existingIds.has(existing)) next.add(existing);
      }
      const allSelected = ids.every((id) => next.has(id));
      for (const id of ids) {
        if (allSelected) next.delete(id);
        else if (existingIds.has(id)) next.add(id);
      }
      return next;
    });
  };

  const clearSelection = () => {
    setSelectedIds(new Set());
    setBatchMode(false);
  };

  const keepOnlyVisibleSelection = () => {
    setSelectedIds(new Set(visibleSelectedIds));
  };

  const selectAllVisible = () => {
    setSelectedIds(new Set(visibleAddons.map((a) => a.id)));
  };

  const handleInspectBundle = (bundleId: string) => {
    setBundleTab('members');
    setInspectedBundleId(bundleId);
  };

  const inspectedBundle = useMemo(
    () => (inspectedBundleId ? (bundles.find((b) => b.id === inspectedBundleId) ?? null) : null),
    [bundles, inspectedBundleId],
  );

  const getFolderBadge = (entry: LibraryDisplayItem): LibraryFolderBadgeInfo | null => {
    const fid =
      entry.kind === 'bundle'
        ? folderTree.bundleToFolderId.get(entry.bundle.id)
        : folderTree.cohesiveAddonFolder.get(entry.addon.id);
    return getFolderBadgeFromTree(folderTree, fid);
  };

  const inspectedBundleFolderBadge = useMemo<LibraryFolderBadgeInfo | null>(
    () =>
      inspectedBundle
        ? getFolderBadgeFromTree(folderTree, folderTree.bundleToFolderId.get(inspectedBundle.id))
        : null,
    [inspectedBundle, folderTree],
  );

  const handleSelectContentTag = (tag: string) => {
    setContentTag((prev) => (prev === tag ? 'All' : tag));
  };

  const handleApplyContentTag = (tag: string) => {
    if (externalFilter) onClearExternalFilter();
    setScope('all');
    setCategory('All');
    setQuery('');
    setContentTag(tag);
  };

  const getPriorityRank =
    sortBy === 'priority'
      ? (entry: LibraryDisplayItem): number | null => {
          if (entry.kind === 'addon') {
            return activePriorityRankById.get(entry.addon.id) ?? null;
          }
          let best: number | null = null;
          for (const m of entry.allMembers) {
            const rank = activePriorityRankById.get(m.id);
            if (rank !== undefined && (best === null || rank < best)) {
              best = rank;
            }
          }
          return best;
        }
      : undefined;

  return {
    query,
    setQuery,
    effectiveScope,
    setScope,
    counts,
    availableCategories,
    effectiveCategory,
    categoryOptions,
    setCategory,
    availableContentTags,
    effectiveContentTag,
    contentTagOptions,
    setContentTag,
    sortBy,
    setSortBy,
    layout,
    toggleLayout: () => setLayout((l) => (l === 'grid' ? 'list' : 'grid')),
    batchMode,
    showBatchBar,
    toggleBatch: () => {
      if (showBatchBar) clearSelection();
      else setBatchMode(true);
    },
    hasCollapsibleBundles,
    showingFilteredCards,
    toggleShowFilteredCards: () => setShowingFilteredCards((v) => !v),
    filteredOutCount,
    addonsById,
    displayItems,
    validSelectedIds,
    visibleSelectedAddons,
    visibleSelectedIds,
    hiddenSelectedCount,
    toggleSelect,
    toggleSelectMany,
    clearSelection,
    keepOnlyVisibleSelection,
    selectAllVisible,
    inspectedBundle,
    bundleTab,
    setBundleTab,
    handleInspectBundle,
    closeInspectedBundle: () => setInspectedBundleId(null),
    getFolderBadge,
    inspectedBundleFolderBadge,
    getPriorityRank,
    handleSelectContentTag,
    handleApplyContentTag,
  };
}
