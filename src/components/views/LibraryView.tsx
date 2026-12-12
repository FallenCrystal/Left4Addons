import { useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Package } from 'lucide-react';
import type {
  AddonDirType,
  AddonFolder,
  AddonNamePreference,
  AddonSummary,
  BundleRecord,
  LoadPriorityState,
} from '../../api/ipc';
import type { LiveDownloadState } from '../../state/useAppController';
import { useContentFilterContext } from '../../state/ContentFilterContext';
import {
  addonFilterKey,
  resolveAddonVerdict,
  resolveLibraryAddonCardFilter,
  shouldRedactAddonContentTags,
} from '../../utils/contentFilter';
import { formatContentTag } from '../../utils/contentTags';
import { Button, EmptyState } from '../m3/primitives';
import {
  buildPriorityRankMaps,
  resolveEffectiveLoadOrder,
} from './organize/priorityHelpers';
import { buildFolderTree, getFolderBadgeFromTree } from './organize/treeHelpers';
import { BundleDetailSheet } from './library/BundleDetailSheet';
import {
  buildLibraryDisplayItems,
  canCollapseCampaignBundle,
  computeAvailableCategories,
  computeAvailableContentTags,
  computeLibraryCounts,
  getInstalledBundleMembers,
  type ExternalAddonFilter,
  type LibraryScope,
  type LibrarySort,
} from './library/helpers';
import { LibraryBatchBar } from './library/LibraryBatchBar';
import { LibraryGrid, type LibraryFolderBadgeInfo } from './library/LibraryGrid';
import { LibraryList } from './library/LibraryList';
import { LibraryToolbar } from './library/LibraryToolbar';

export type { ExternalAddonFilter, LibraryScope, LibrarySort };

export interface LibraryViewProps {
  addons: AddonSummary[];
  bundles: BundleRecord[];
  folders?: AddonFolder[];
  loadPriority?: LoadPriorityState;
  namePreference?: AddonNamePreference;
  useIdiomaticWeaponNames?: boolean;
  requestedContentTag?: { tag: string; nonce: number } | null;
  collapseBundles?: boolean;
  onToggleCollapseBundles?: (next: boolean) => void;
  liveDownloads: Record<string, LiveDownloadState>;
  externalFilter: ExternalAddonFilter | null;
  onClearExternalFilter: () => void;
  busy: boolean;
  syncing: boolean;
  onSync: () => void;
  onScan: () => void;
  onSelectAddon: (addon: AddonSummary) => void;
  onToggleSingle: (addon: AddonSummary, enabled: boolean) => void;
  onBatchToggle: (addonIds: string[], enabled: boolean) => void;
  onBatchMove: (addonIds: string[], targetDir: AddonDirType) => void;
  onBatchRename: (addonIds: string[]) => void;
  onBatchMoveToFolder: (addonIds: string[]) => void;
  onBatchRemoveFromFolder?: (addonIds: string[]) => void;
  onBatchCreateBundle: (addonIds: string[]) => void;
  onBatchDelete: (addons: AddonSummary[]) => void;
  onDownloadItem: (workshopId: string, title?: string) => void;
  onUpdateItem: (workshopId: string, title?: string) => void;
  onOpenInFileManager: (path: string) => void;
  onOpenFolderInOrganize?: (folderId: string) => void;
  onCopy: (text: string) => void;
}

export function LibraryView({
  addons,
  bundles,
  folders = [],
  loadPriority,
  namePreference = 'workshop_title',
  useIdiomaticWeaponNames = true,
  requestedContentTag = null,
  collapseBundles = true,
  onToggleCollapseBundles,
  liveDownloads,
  externalFilter,
  onClearExternalFilter,
  busy,
  syncing,
  onSync,
  onScan,
  onSelectAddon,
  onToggleSingle,
  onBatchToggle,
  onBatchMove,
  onBatchRename,
  onBatchMoveToFolder,
  onBatchRemoveFromFolder,
  onBatchCreateBundle,
  onBatchDelete,
  onDownloadItem,
  onUpdateItem,
  onOpenInFileManager,
  onOpenFolderInOrganize,
  onCopy,
}: LibraryViewProps) {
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
  const filterResetKey = `${effectiveScope}|${effectiveCategory}|${effectiveContentTag}|${extFilterKey}`;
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

  const getFolderBadge = (
    entry: (typeof displayItems)[number],
  ): LibraryFolderBadgeInfo | null => {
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
      ? (entry: (typeof displayItems)[number]): number | null => {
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
  return (
    <div className="l4a-view">
      <LibraryToolbar
        query={query}
        onQueryChange={setQuery}
        sortBy={sortBy}
        onSortChange={setSortBy}
        layout={layout}
        onToggleLayout={() => setLayout((l) => (l === 'grid' ? 'list' : 'grid'))}
        showBatchBar={showBatchBar}
        onToggleBatch={() => {
          if (showBatchBar) clearSelection();
          else setBatchMode(true);
        }}
        syncing={syncing}
        onSync={onSync}
        scope={effectiveScope}
        onScopeChange={setScope}
        counts={counts}
        hasCategories={availableCategories.length > 0}
        effectiveCategory={effectiveCategory}
        categoryOptions={categoryOptions}
        onCategoryChange={setCategory}
        hasContentTags={availableContentTags.length > 0}
        effectiveContentTag={effectiveContentTag}
        contentTagOptions={contentTagOptions}
        onContentTagChange={setContentTag}
        hasCollapsibleBundles={hasCollapsibleBundles}
        collapseBundles={collapseBundles}
        onToggleCollapseBundles={onToggleCollapseBundles}
        externalFilter={externalFilter}
        onClearExternalFilter={onClearExternalFilter}
        filteredOutCount={filteredOutCount}
        showingFilteredCards={showingFilteredCards}
        onToggleShowFilteredCards={() => setShowingFilteredCards((v) => !v)}
      />

      {showBatchBar && (
        <LibraryBatchBar
          visibleSelectedAddons={visibleSelectedAddons}
          visibleSelectedIds={visibleSelectedIds}
          hiddenSelectedCount={hiddenSelectedCount}
          namePreference={namePreference}
          busy={busy}
          onKeepOnlyVisibleSelection={keepOnlyVisibleSelection}
          onSelectAllVisible={selectAllVisible}
          onClearSelection={clearSelection}
          onBatchToggle={onBatchToggle}
          onBatchMove={onBatchMove}
          onBatchRename={onBatchRename}
          onBatchMoveToFolder={onBatchMoveToFolder}
          onBatchCreateBundle={onBatchCreateBundle}
          onBatchDelete={onBatchDelete}
          onDownloadItem={onDownloadItem}
          onUpdateItem={onUpdateItem}
        />
      )}

      <div className="l4a-view-scroll">
        {displayItems.length === 0 ? (
          <EmptyState
            icon={<Package size={26} />}
            title={addons.length === 0 ? t('common.empty') : t('common.noResults')}
            action={
              addons.length === 0 ? (
                <Button variant="filled" onClick={onScan}>
                  {t('nav.scan')}
                </Button>
              ) : undefined
            }
          />
        ) : layout === 'grid' ? (
          <LibraryGrid
            displayItems={displayItems}
            namePreference={namePreference}
            useIdiomaticWeaponNames={useIdiomaticWeaponNames}
            validSelectedIds={validSelectedIds}
            batchMode={batchMode}
            showBatchBar={showBatchBar}
            liveDownloads={liveDownloads}
            busy={busy}
            forceShowHiddenCards={showingFilteredCards}
            activeContentTag={effectiveContentTag !== 'All' ? effectiveContentTag : undefined}
            getFolderBadge={getFolderBadge}
            onOpenFolder={onOpenFolderInOrganize}
            getPriorityRank={getPriorityRank}
            onSelectContentTag={handleSelectContentTag}
            onToggleSelect={toggleSelect}
            onToggleSelectMany={toggleSelectMany}
            onSelectAddon={onSelectAddon}
            onInspectBundle={handleInspectBundle}
            onToggleSingle={onToggleSingle}
            onBatchToggle={onBatchToggle}
            onDownloadItem={onDownloadItem}
            onOpenInFileManager={onOpenInFileManager}
          />
        ) : (
          <LibraryList
            displayItems={displayItems}
            namePreference={namePreference}
            useIdiomaticWeaponNames={useIdiomaticWeaponNames}
            validSelectedIds={validSelectedIds}
            batchMode={batchMode}
            liveDownloads={liveDownloads}
            busy={busy}
            forceShowHiddenCards={showingFilteredCards}
            activeContentTag={effectiveContentTag !== 'All' ? effectiveContentTag : undefined}
            getFolderBadge={getFolderBadge}
            onOpenFolder={onOpenFolderInOrganize}
            getPriorityRank={getPriorityRank}
            onSelectContentTag={handleSelectContentTag}
            onToggleSelect={toggleSelect}
            onToggleSelectMany={toggleSelectMany}
            onSelectAddon={onSelectAddon}
            onInspectBundle={handleInspectBundle}
            onToggleSingle={onToggleSingle}
            onBatchToggle={onBatchToggle}
            onDownloadItem={onDownloadItem}
            onOpenInFileManager={onOpenInFileManager}
          />
        )}
      </div>

      <BundleDetailSheet
        bundle={inspectedBundle}
        forceShowHiddenCards={showingFilteredCards}
        folderBadge={inspectedBundleFolderBadge}
        onMoveToFolder={onBatchMoveToFolder}
        onRemoveFromFolder={onBatchRemoveFromFolder}
        onSelectContentTag={handleApplyContentTag}
        addonsById={addonsById}
        namePreference={namePreference}
        useIdiomaticWeaponNames={useIdiomaticWeaponNames}
        liveDownloads={liveDownloads}
        busy={busy}
        bundleTab={bundleTab}
        onBundleTabChange={setBundleTab}
        onClose={() => setInspectedBundleId(null)}
        onSelectAddon={onSelectAddon}
        onToggleSingle={onToggleSingle}
        onBatchToggle={onBatchToggle}
        onBatchRename={onBatchRename}
        onBatchMove={onBatchMove}
        onBatchDelete={onBatchDelete}
        onDownloadItem={onDownloadItem}
        onOpenInFileManager={onOpenInFileManager}
        onCopy={onCopy}
      />
    </div>
  );
}
