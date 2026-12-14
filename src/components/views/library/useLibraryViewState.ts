import { useMemo, useState } from 'react';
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
  resolveLibraryAddonCardFilter,
  shouldRedactAddonContentTags,
} from '../../../utils/contentFilter';
import { formatContentTag } from '../../../utils/contentTags';
import { usePrioritizeFilterKeys } from '../organize/helpers';
import { buildPriorityRankMaps, resolveEffectiveLoadOrder } from '../organize/priorityHelpers';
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
import type { LibraryFolderBadgeInfo } from './useLibraryItemState';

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
  const [showingFilteredCards, setShowingFilteredCards] = useState(false);

  if (requestedContentTag && requestedContentTag.nonce !== trackedContentTagNonce) {
    setTrackedContentTagNonce(requestedContentTag.nonce);
    setContentTag(requestedContentTag.tag);
    setScope('all');
    setCategory('All');
    setQuery('');
  }

  const trimmedQuery = query.trim();
  const addonsById = useMemo(() => new Map(addons.map((a) => [a.id, a])), [addons]);
  const counts = useMemo(() => computeLibraryCounts(addons), [addons]);
  const availableCategories = useMemo(() => computeAvailableCategories(addons), [addons]);
  const effectiveScope: LibraryScope = scope === 'all' || counts[scope] > 0 ? scope : 'all';
  const effectiveCategory =
    category === 'All' || availableCategories.some(([cat]) => cat === category) ? category : 'All';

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
      bundles.some((b) => canCollapseCampaignBundle(getInstalledBundleMembers(b, addonsById))),
    [bundles, addonsById],
  );

  const filterCtx = useContentFilterContext();
  const { filterConfig } = filterCtx;

  const hiddenAddonIds = useMemo(() => {
    const hidden = new Set<string>();
    if (!filterConfig.enabled || !filterConfig.applyToLibrary) return hidden;
    for (const addon of addons) {
      if (resolveLibraryAddonCardFilter(addon, filterCtx).hiddenCard) hidden.add(addon.id);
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
  const effectiveContentTag =
    contentTag === 'All' || availableContentTags.some(([tag]) => tag === contentTag)
      ? contentTag
      : 'All';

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
    if (showingFilteredCards) setShowingFilteredCards(false);
  }

  const activePriorityRankById = useMemo(
    () =>
      buildPriorityRankMaps(
        resolveEffectiveLoadOrder(addons, loadPriority),
        addonsById,
        showingFilteredCards ? undefined : hiddenAddonIds,
      ).allRankById,
    [addons, loadPriority, addonsById, showingFilteredCards, hiddenAddonIds],
  );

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

  const prioritizedVisibleAddons = useMemo(
    () =>
      displayItems.flatMap((item) => (item.kind === 'addon' ? [item.addon] : item.visibleMembers)),
    [displayItems],
  );
  usePrioritizeFilterKeys(prioritizedVisibleAddons, 'library-visible');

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
    const addIfSelected = (addon: AddonSummary) => {
      if (validSelectedIds.has(addon.id) && !seen.has(addon.id)) {
        seen.add(addon.id);
        out.push(addon);
      }
    };
    for (const item of displayItems) {
      if (item.kind === 'addon') {
        addIfSelected(item.addon);
      } else {
        const eligible =
          item.matchedMembers.length > 0
            ? item.matchedMembers
            : item.visibleMembers.length > 0 &&
                item.visibleMembers.every((m) => validSelectedIds.has(m.id))
              ? item.visibleMembers
              : [];
        eligible.forEach(addIfSelected);
      }
    }
    return out;
  }, [displayItems, validSelectedIds]);

  const visibleSelectedIds = useMemo(
    () => visibleSelectedAddons.map((a) => a.id),
    [visibleSelectedAddons],
  );
  const showBatchBar = batchMode || validSelectedIds.size > 0;

  const updateSelection = (ids: string[], mode: 'single' | 'many') => {
    if (ids.length === 0) return;
    setSelectedIds((prev) => {
      const next = new Set<string>();
      for (const existing of prev) {
        if (existingIds.has(existing)) next.add(existing);
      }
      const remove = mode === 'single' ? next.has(ids[0]) : ids.every((id) => next.has(id));
      for (const id of ids) {
        if (remove) next.delete(id);
        else if (existingIds.has(id)) next.add(id);
      }
      return next;
    });
  };

  const clearSelection = () => {
    setSelectedIds(new Set());
    setBatchMode(false);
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

  const getPriorityRank =
    sortBy === 'priority'
      ? (entry: LibraryDisplayItem): number | null => {
          if (entry.kind === 'addon') return activePriorityRankById.get(entry.addon.id) ?? null;
          const ranks = entry.allMembers
            .map((m) => activePriorityRankById.get(m.id))
            .filter((r): r is number => r !== undefined);
          return ranks.length > 0 ? Math.min(...ranks) : null;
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
    toggleBatch: () => (showBatchBar ? clearSelection() : setBatchMode(true)),
    hasCollapsibleBundles,
    showingFilteredCards,
    toggleShowFilteredCards: () => setShowingFilteredCards((v) => !v),
    filteredOutCount,
    addonsById,
    displayItems,
    validSelectedIds,
    visibleSelectedAddons,
    visibleSelectedIds,
    hiddenSelectedCount: validSelectedIds.size - visibleSelectedAddons.length,
    toggleSelect: (id: string) => updateSelection([id], 'single'),
    toggleSelectMany: (ids: string[]) => updateSelection(ids, 'many'),
    clearSelection,
    keepOnlyVisibleSelection: () => setSelectedIds(new Set(visibleSelectedIds)),
    selectAllVisible: () => setSelectedIds(new Set(visibleAddons.map((a) => a.id))),
    inspectedBundle,
    bundleTab,
    setBundleTab,
    handleInspectBundle: (bundleId: string) => {
      setBundleTab('members');
      setInspectedBundleId(bundleId);
    },
    closeInspectedBundle: () => setInspectedBundleId(null),
    getFolderBadge,
    inspectedBundleFolderBadge,
    getPriorityRank,
    handleSelectContentTag: (tag: string) => setContentTag((prev) => (prev === tag ? 'All' : tag)),
    handleApplyContentTag: (tag: string) => {
      if (externalFilter) onClearExternalFilter();
      setScope('all');
      setCategory('All');
      setQuery('');
      setContentTag(tag);
    },
  };
}
