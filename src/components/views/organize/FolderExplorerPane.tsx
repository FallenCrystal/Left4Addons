import { useEffect, useMemo, useState, type DragEvent } from 'react';
import { useTranslation } from 'react-i18next';
import {
  AlertTriangle,
  CheckSquare,
  ChevronRight,
  Dices,
  ExternalLink,
  FolderInput,
  FolderOpen,
  FolderPlus,
  Inbox,
  Layers,
  LayoutGrid,
  List,
  Map as MapIcon,
  Package,
  Pencil,
  Plus,
  Power,
  PowerOff,
  Trash2,
  X,
} from 'lucide-react';
import type {
  AddonFolder,
  AddonNamePreference,
  AddonSummary,
  BundleRecord,
} from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import type { LiveDownloadState } from '../../../state/useAppController';
import {
  addonFilterKey,
  formatFilteredAddonTitle,
  formatRedactedAddonLabel,
  getFilteredAddonFallbackCover,
  resolveBundleCoverPresentation,
  resolveLibraryAddonCardFilter,
} from '../../../utils/contentFilter';
import { formatBytes } from '../../../utils/format';
import { AddonCover } from '../../m3/AddonCover';
import { FilterCardOverlay, FilterFailureBadge } from '../../m3/ContentFilterIndicators';
import {
  Button,
  Checkbox,
  EmptyState,
  FilterChip,
  IconButton,
  Select,
  Switch,
} from '../../m3/primitives';
import {
  buildLibraryDisplayItems,
  canCollapseCampaignBundle,
  getInstalledBundleMembers,
  summarizeBundle,
  type ExternalAddonFilter,
  type LibraryDisplayItem,
  type LibrarySort,
} from '../library/helpers';
import { FolderModeIcon } from './OrganizeTreeSidebar';
import {
  L4A_DRAG_MIME,
  parseDragPayload,
  serializeDragPayload,
  type FolderTreeIndex,
  type FolderTreeNode,
  type OrganizeSelection,
} from './treeHelpers';

export interface FolderExplorerPaneProps {
  selection: Extract<OrganizeSelection, { kind: 'all' | 'unorganized' | 'folder' }>;
  tree: FolderTreeIndex;
  addons: AddonSummary[];
  addonsById: Map<string, AddonSummary>;
  bundles: BundleRecord[];
  namePreference: AddonNamePreference;
  collapseBundles: boolean;
  onToggleCollapseBundles?: (next: boolean) => void;
  query: string;
  liveDownloads?: Record<string, LiveDownloadState>;
  busy: boolean;
  onSelect: (next: OrganizeSelection) => void;
  onCreateFolder: (parentId: string | null) => void;
  onEditFolder: (folder: AddonFolder) => void;
  onDeleteFolder: (folder: AddonFolder) => void;
  onManageMembers: (folder: AddonFolder) => void;
  onToggleFolder: (folderId: string, enabled: boolean) => void;
  onToggleInFolder: (folderId: string, addonIds: string[], enabled: boolean) => void;
  onRollFolder: (folderId: string) => void;
  onMoveAddonsToFolder: (addonIds: string[], folderId: string | null) => void;
  onOpenMoveDialog: (addonIds: string[]) => void;
  onMoveFolderToParent: (folderId: string, newParentId: string | null) => void;
  onCreateBundle: (addonIds: string[]) => void;
  onToggleSingle: (addon: AddonSummary, enabled: boolean) => void;
  onBulkToggle: (addonIds: string[], enabled: boolean) => void;
  onSelectAddon: (addon: AddonSummary) => void;
  onInspectBundle: (bundleId: string) => void;
  onOpenInFileManager: (path: string) => void;
  onOpenFilterInLibrary: (filter: ExternalAddonFilter) => void;
}

export function FolderExplorerPane({
  selection,
  tree,
  addons,
  addonsById,
  bundles,
  namePreference,
  collapseBundles,
  onToggleCollapseBundles,
  query,
  busy,
  onSelect,
  onCreateFolder,
  onEditFolder,
  onDeleteFolder,
  onManageMembers,
  onToggleFolder,
  onToggleInFolder,
  onRollFolder,
  onMoveAddonsToFolder,
  onOpenMoveDialog,
  onMoveFolderToParent,
  onCreateBundle,
  onToggleSingle,
  onBulkToggle,
  onSelectAddon,
  onInspectBundle,
  onOpenInFileManager,
  onOpenFilterInLibrary,
}: FolderExplorerPaneProps) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const { filterConfig, revealCard, prioritizeFilterTargets } = filterCtx;

  const [flatten, setFlatten] = useState(false);
  const [sortBy, setSortBy] = useState<LibrarySort>('title');
  const [layout, setLayout] = useState<'grid' | 'list'>('list');
  const [batchMode, setBatchMode] = useState(false);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());
  const [dropTarget, setDropTarget] = useState<string | null>(null);

  const selectionKey = selection.kind === 'folder' ? `folder:${selection.id}` : selection.kind;
  const [trackedKey, setTrackedKey] = useState(selectionKey);
  if (trackedKey !== selectionKey) {
    setTrackedKey(selectionKey);
    setSelectedIds(new Set());
    setBatchMode(false);
  }

  const currentNode: FolderTreeNode | null =
    selection.kind === 'folder' ? (tree.byId.get(selection.id) ?? null) : null;

  const hiddenAddonIds = useMemo(() => {
    const hidden = new Set<string>();
    if (!filterConfig.enabled || !filterConfig.applyToLibrary) return hidden;
    for (const a of addons) {
      if (resolveLibraryAddonCardFilter(a, filterCtx).hiddenCard) {
        hidden.add(a.id);
      }
    }
    return hidden;
  }, [addons, filterConfig.applyToLibrary, filterConfig.enabled, filterCtx]);

  const trimmedQuery = query.trim();
  const queryLower = trimmedQuery.toLowerCase();

  // Subfolders to show in the folder cards section (hidden when flatten is on or in unorganized view).
  const visibleSubfolders = useMemo<FolderTreeNode[]>(() => {
    if (selection.kind === 'unorganized') return [];
    const base =
      selection.kind === 'folder'
        ? (currentNode?.children ?? [])
        : tree.roots;
    if (flatten && selection.kind === 'folder') return [];
    if (!queryLower) return base;
    return base.filter((child) => {
      if (
        child.folder.name.toLowerCase().includes(queryLower) ||
        child.folder.note.toLowerCase().includes(queryLower)
      ) {
        return true;
      }
      // Show folder if any descendant addon matches search
      return child.subtreeAddonIds.some((id) => {
        const a = addonsById.get(id);
        if (!a || hiddenAddonIds.has(id)) return false;
        const title = formatFilteredAddonTitle(a, namePreference, filterCtx, t);
        return title.toLowerCase().includes(queryLower) || (a.workshopId?.includes(queryLower) ?? false);
      });
    });
  }, [
    selection.kind,
    currentNode,
    tree.roots,
    flatten,
    queryLower,
    addonsById,
    hiddenAddonIds,
    namePreference,
    filterCtx,
    t,
  ]);

  // Which addons belong in the items list for the current view.
  const scopedAddonIds = useMemo<string[]>(() => {
    if (selection.kind === 'all') {
      return addons.map((a) => a.id);
    }
    if (selection.kind === 'unorganized') {
      return tree.unorganizedAddonIds;
    }
    if (!currentNode) return [];
    // When searching inside a folder, automatically search across the subtree so users find nested mods easily.
    const includeSubtree = flatten || Boolean(trimmedQuery);
    return includeSubtree ? currentNode.subtreeAddonIds : currentNode.directAddonIds;
  }, [selection.kind, addons, tree.unorganizedAddonIds, currentNode, flatten, trimmedQuery]);

  const scopedAddons = useMemo(() => {
    const idSet = new Set(scopedAddonIds);
    return addons.filter((a) => idSet.has(a.id));
  }, [addons, scopedAddonIds]);

  const hasCollapsibleBundles = useMemo(() => {
    const scopedMap = new Map(scopedAddons.map((a) => [a.id, a]));
    return bundles.some((b) =>
      canCollapseCampaignBundle(getInstalledBundleMembers(b, scopedMap)),
    );
  }, [bundles, scopedAddons]);

  const { displayItems, visibleAddons } = useMemo(
    () =>
      buildLibraryDisplayItems({
        addons: scopedAddons,
        addonsById,
        bundles,
        collapseBundles,
        externalFilter: null,
        scope: 'all',
        effectiveCategory: 'All',
        trimmedQuery,
        sortBy,
        namePreference,
        hiddenAddonIds,
        enforceHide: true,
        filterCtx,
      }),
    [
      scopedAddons,
      addonsById,
      bundles,
      collapseBundles,
      trimmedQuery,
      sortBy,
      namePreference,
      hiddenAddonIds,
      filterCtx,
    ],
  );

  // Prioritize content-filter evaluation for visible items in the explorer pane.
  const prioritySig = useMemo(() => {
    const keys: string[] = [];
    const seen = new Set<string>();
    const push = (id: string) => {
      if (keys.length >= 24) return;
      const k = addonFilterKey(id);
      if (!seen.has(k)) {
        seen.add(k);
        keys.push(k);
      }
    };
    for (const item of displayItems) {
      if (keys.length >= 24) break;
      if (item.kind === 'addon') push(item.addon.id);
      else for (const m of item.visibleMembers) push(m.id);
    }
    return keys.join('\0');
  }, [displayItems]);

  useEffect(() => {
    prioritizeFilterTargets(prioritySig ? prioritySig.split('\0') : [], {
      owner: 'organize-explorer',
    });
    return () => {
      prioritizeFilterTargets([], { owner: 'organize-explorer' });
    };
  }, [prioritySig, prioritizeFilterTargets]);

  const visibleIdSet = useMemo(() => new Set(visibleAddons.map((a) => a.id)), [visibleAddons]);
  const validSelectedIds = useMemo(() => {
    const next = new Set<string>();
    for (const id of selectedIds) {
      if (visibleIdSet.has(id)) next.add(id);
    }
    return next;
  }, [selectedIds, visibleIdSet]);
  const selectedArray = useMemo(() => Array.from(validSelectedIds), [validSelectedIds]);
  const selectedLoadingIds = useMemo(
    () =>
      selectedArray.filter((id) => {
        const a = addonsById.get(id);
        return a?.installState === 'installed' && a.primaryDir === 'loading';
      }),
    [selectedArray, addonsById],
  );

  const showBatchBar = batchMode || selectedArray.length > 0;

  const toggleSelectMany = (ids: string[]) => {
    if (ids.length === 0) return;
    setSelectedIds((prev) => {
      const next = new Set(prev);
      const allIn = ids.every((id) => next.has(id));
      for (const id of ids) {
        if (allIn) next.delete(id);
        else next.add(id);
      }
      return next;
    });
  };

  const handleToggleItemInContext = (addonIds: string[], enabled: boolean, singleAddon?: AddonSummary) => {
    if (singleAddon && singleAddon.primaryDir === 'workshop') {
      onToggleSingle(singleAddon, enabled);
      return;
    }
    const targetFolderId =
      selection.kind === 'folder'
        ? selection.id
        : (addonIds.map((id) => tree.addonToFolderId.get(id)).find(Boolean) ?? null);
    if (targetFolderId) {
      onToggleInFolder(targetFolderId, addonIds, enabled);
    } else if (singleAddon) {
      onToggleSingle(singleAddon, enabled);
    } else {
      onBulkToggle(addonIds, enabled);
    }
  };

  const readPayload = (e: DragEvent) => {
    const raw =
      e.dataTransfer.getData(L4A_DRAG_MIME) || e.dataTransfer.getData('text/plain');
    return parseDragPayload(raw);
  };

  const handleDropIntoFolder = (e: DragEvent, targetFolderId: string | null) => {
    e.preventDefault();
    setDropTarget(null);
    const payload = readPayload(e);
    if (!payload) return;
    if (payload.kind === 'addons' && payload.addonIds && payload.addonIds.length > 0) {
      onMoveAddonsToFolder(payload.addonIds, targetFolderId);
    } else if (payload.kind === 'folder' && payload.folderId && payload.folderId !== targetFolderId) {
      onMoveFolderToParent(payload.folderId, targetFolderId);
    }
  };

  const startDragAddons = (e: DragEvent, addonIds: string[]) => {
    // If the dragged item is part of the current batch selection, drag all selected items together!
    const draggedIds =
      selectedArray.length > 1 && addonIds.some((id) => validSelectedIds.has(id))
        ? selectedArray
        : addonIds;
    const serialized = serializeDragPayload({ kind: 'addons', addonIds: draggedIds });
    e.dataTransfer.setData(L4A_DRAG_MIME, serialized);
    e.dataTransfer.setData('text/plain', serialized);
    e.dataTransfer.effectAllowed = 'move';
  };

  const renderFolderStatusPill = (node: FolderTreeNode) => {
    if (node.subtreeLoading.length === 0) {
      return (
        <span className="md-pill" data-tone="surface">
          {t('organize.statusEmpty')}
        </span>
      );
    }
    if (node.folder.mode === 'single' || node.folder.mode === 'single_random') {
      if (node.activeLogicalUnits > 1) {
        return (
          <span className="md-pill" data-tone="error">
            <AlertTriangle size={11} />
            {t('organize.singleConflictPill', { count: node.activeLogicalUnits })}
          </span>
        );
      }
      if (node.activeLogicalUnits === 1) {
        return (
          <span className="md-pill" data-tone="primary">
            {t('organize.singleActivePill')}
          </span>
        );
      }
      return (
        <span className="md-pill" data-tone="surface">
          {t('organize.statusDisabled')}
        </span>
      );
    }
    if (node.subtreeEnabledLoading.length === node.subtreeLoading.length) {
      return (
        <span className="md-pill" data-tone="primary">
          {t('organize.statusEnabled')}
        </span>
      );
    }
    if (node.subtreeEnabledLoading.length === 0) {
      return (
        <span className="md-pill" data-tone="surface">
          {t('organize.statusDisabled')}
        </span>
      );
    }
    return (
      <span className="md-pill" data-tone="tertiary">
        {t('organize.statusPartial', {
          enabled: node.subtreeEnabledLoading.length,
          total: node.subtreeLoading.length,
        })}
      </span>
    );
  };

  const renderDisplayItem = (item: LibraryDisplayItem) => {
    if (item.kind === 'bundle') {
      const { bundle, allMembers, visibleMembers } = item;
      const allMemberIds = bundle.memberAddonIds;
      const visibleIds = visibleMembers.map((m) => m.id);
      const summary = summarizeBundle(allMembers);
      const visibleSummary = summarizeBundle(visibleMembers);
      const loadingIds = summary.loading.map((m) => m.id);
      const selected = visibleIds.length > 0 && visibleIds.every((id) => validSelectedIds.has(id));
      const muted = visibleSummary.installed.length > 0 && visibleSummary.enabledInstalled.length === 0;
      const coverPres = resolveBundleCoverPresentation(visibleMembers, filterCtx, {
        allMembers,
        bundleCoverImage: bundle.coverImage,
        bundleName: bundle.name,
      });
      const bundleDisplayName =
        coverPres.redactTitle || coverPres.blurWholeCard
          ? formatRedactedAddonLabel(
              visibleSummary.firstWorkshopId ?? summary.firstWorkshopId,
              t,
              coverPres.failureDisplay,
            )
          : bundle.name;
      const resolvedFid = tree.bundleToFolderId.get(bundle.id);
      const folderNode = resolvedFid ? tree.byId.get(resolvedFid) : null;

      if (layout === 'list') {
        return (
          <div
            key={`bundle:${bundle.id}`}
            className="l4a-list-row l4a-list-row-dense l4a-draggable-item"
            data-selected={selected ? 'true' : 'false'}
            data-muted={muted ? 'true' : 'false'}
            data-blur-card={coverPres.blurWholeCard ? 'true' : 'false'}
            draggable={!busy}
            onDragStart={(e) => startDragAddons(e, allMemberIds)}
          >
            <FilterCardOverlay
              state={coverPres}
              onReveal={() => {
                for (const m of visibleMembers) revealCard(addonFilterKey(m.id));
              }}
            />
            <div
              className="l4a-blur-row-inner"
              inert={coverPres.blurWholeCard || undefined}
              aria-hidden={coverPres.blurWholeCard || undefined}
            >
              {showBatchBar && (
                <Checkbox
                  checked={selected}
                  label={bundleDisplayName}
                  onChange={() => toggleSelectMany(visibleIds)}
                />
              )}
              <div className="l4a-picker-thumb">
                <AddonCover
                  compact
                  src={coverPres.src}
                  fallbackSrc={coverPres.fallbackSrc}
                  title={bundleDisplayName}
                  category="Campaign"
                  filterMode={coverPres.coverMode}
                  evaluation={coverPres.coverEvaluation}
                />
              </div>
              <button
                type="button"
                className="l4a-card-trigger l4a-list-main"
                onClick={() =>
                  batchMode ? toggleSelectMany(visibleIds) : onInspectBundle(bundle.id)
                }
              >
                <div className="l4a-row-wrap" style={{ gap: 6 }}>
                  <span className="md-pill" data-tone="secondary">
                    <Layers size={11} />
                    {t('library.bundleParts', { count: visibleMembers.length })}
                  </span>
                  <span className="md-title-small l4a-truncate">{bundleDisplayName}</span>
                  <FilterFailureBadge state={coverPres} />
                  {selection.kind === 'all' && folderNode && (
                    <span className="md-pill" data-tone="surface">
                      {folderNode.path.map((p) => p.name).join(' / ')}
                    </span>
                  )}
                </div>
                <div className="l4a-addon-meta">
                  <span>{formatBytes(summary.totalSize)}</span>
                  {bundle.maps.length > 0 && (
                    <>
                      <span>·</span>
                      <span style={{ display: 'inline-flex', alignItems: 'center', gap: 3 }}>
                        <MapIcon size={11} />
                        {bundle.maps.length}
                      </span>
                    </>
                  )}
                </div>
              </button>
              <div className="l4a-list-trailing">
                <IconButton
                  size="sm"
                  label={t('organize.moveToFolder')}
                  disabled={busy}
                  onClick={() => onOpenMoveDialog(allMemberIds)}
                >
                  <FolderInput size={15} />
                </IconButton>
                {selection.kind === 'folder' && (
                  <IconButton
                    size="sm"
                    label={t('organize.removeFromFolder')}
                    disabled={busy}
                    onClick={() => onMoveAddonsToFolder(allMemberIds, null)}
                  >
                    <X size={15} />
                  </IconButton>
                )}
                {loadingIds.length > 0 && (
                  <Switch
                    compact
                    checked={summary.allLoadingEnabled}
                    disabled={busy}
                    label={bundleDisplayName}
                    onChange={(next) => handleToggleItemInContext(loadingIds, next)}
                  />
                )}
              </div>
            </div>
          </div>
        );
      }

      return (
        <article
          key={`bundle:${bundle.id}`}
          className="md-card l4a-bundle-card l4a-draggable-item"
          data-clickable="true"
          data-selected={selected ? 'true' : 'false'}
          data-muted={muted ? 'true' : 'false'}
          data-blur-card={coverPres.blurWholeCard ? 'true' : 'false'}
          draggable={!busy}
          onDragStart={(e) => startDragAddons(e, allMemberIds)}
        >
          <FilterCardOverlay
            state={coverPres}
            onReveal={() => {
              for (const m of visibleMembers) revealCard(addonFilterKey(m.id));
            }}
          />
          <div
            className="l4a-blur-card-inner"
            inert={coverPres.blurWholeCard || undefined}
            aria-hidden={coverPres.blurWholeCard || undefined}
          >
            <div className="l4a-addon-cover-wrap">
              <div
                className="l4a-card-trigger"
                style={{ height: '100%' }}
                onClick={() =>
                  batchMode ? toggleSelectMany(visibleIds) : onInspectBundle(bundle.id)
                }
              >
                <AddonCover
                  src={coverPres.src}
                  fallbackSrc={coverPres.fallbackSrc}
                  title={bundleDisplayName}
                  category="Campaign"
                  filterMode={coverPres.coverMode}
                  evaluation={coverPres.coverEvaluation}
                />
              </div>
              <div className="l4a-cover-overlay-top">
                <div className="l4a-row-wrap" style={{ gap: 6 }}>
                  {showBatchBar && (
                    <Checkbox
                      checked={selected}
                      label={bundleDisplayName}
                      onChange={() => toggleSelectMany(visibleIds)}
                    />
                  )}
                  <span className="md-pill" data-tone="secondary">
                    <Layers size={11} />
                    {t('library.bundleParts', { count: visibleMembers.length })}
                  </span>
                </div>
                <FilterFailureBadge state={coverPres} />
              </div>
            </div>
            <div className="l4a-addon-card-body">
              <button
                type="button"
                className="l4a-card-trigger"
                onClick={() =>
                  batchMode ? toggleSelectMany(visibleIds) : onInspectBundle(bundle.id)
                }
              >
                <div className="md-title-small l4a-truncate">{bundleDisplayName}</div>
                <div className="l4a-addon-meta" style={{ marginTop: 4 }}>
                  <span>{formatBytes(summary.totalSize)}</span>
                  {bundle.maps.length > 0 && (
                    <>
                      <span>·</span>
                      <span style={{ display: 'inline-flex', alignItems: 'center', gap: 3 }}>
                        <MapIcon size={11} />
                        {bundle.maps.length}
                      </span>
                    </>
                  )}
                </div>
              </button>
              <div className="l4a-addon-card-footer">
                <div className="l4a-row-wrap" style={{ gap: 4 }}>
                  <IconButton
                    size="sm"
                    label={t('organize.moveToFolder')}
                    disabled={busy}
                    onClick={() => onOpenMoveDialog(allMemberIds)}
                  >
                    <FolderInput size={14} />
                  </IconButton>
                  {selection.kind === 'folder' && (
                    <IconButton
                      size="sm"
                      label={t('organize.removeFromFolder')}
                      disabled={busy}
                      onClick={() => onMoveAddonsToFolder(allMemberIds, null)}
                    >
                      <X size={14} />
                    </IconButton>
                  )}
                  {summary.firstPath && (
                    <IconButton
                      size="sm"
                      label={t('common.openInExplorer')}
                      onClick={() => onOpenInFileManager(summary.firstPath!)}
                    >
                      <FolderOpen size={14} />
                    </IconButton>
                  )}
                </div>
                {loadingIds.length > 0 && (
                  <Switch
                    compact
                    checked={summary.allLoadingEnabled}
                    disabled={busy}
                    label={bundleDisplayName}
                    onChange={(next) => handleToggleItemInContext(loadingIds, next)}
                  />
                )}
              </div>
            </div>
          </div>
        </article>
      );
    }

    // Standalone Addon item
    const { addon } = item;
    const cardKey = addonFilterKey(addon.id);
    const cardFilter = resolveLibraryAddonCardFilter(addon, filterCtx);
    const displayName = formatFilteredAddonTitle(addon, namePreference, filterCtx, t);
    const installed = addon.installState === 'installed';
    const selected = validSelectedIds.has(addon.id);
    const folderId = tree.addonToFolderId.get(addon.id);
    const folderNode = folderId ? tree.byId.get(folderId) : null;

    if (layout === 'list') {
      return (
        <div
          key={addon.id}
          className="l4a-list-row l4a-list-row-dense l4a-draggable-item"
          data-selected={selected ? 'true' : 'false'}
          data-muted={installed && !addon.enabled ? 'true' : 'false'}
          data-blur-card={cardFilter.blurWholeCard ? 'true' : 'false'}
          draggable={!busy}
          onDragStart={(e) => startDragAddons(e, [addon.id])}
        >
          <FilterCardOverlay state={cardFilter} onReveal={() => revealCard(cardKey)} />
          <div
            className="l4a-blur-row-inner"
            inert={cardFilter.blurWholeCard || undefined}
            aria-hidden={cardFilter.blurWholeCard || undefined}
          >
            {showBatchBar && (
              <Checkbox
                checked={selected}
                label={displayName}
                onChange={() => toggleSelectMany([addon.id])}
              />
            )}
            <div className="l4a-picker-thumb">
              <AddonCover
                compact
                src={addon.coverImage}
                fallbackSrc={getFilteredAddonFallbackCover(addon, filterCtx)}
                title={displayName}
                category={addon.categories[0]}
                filterMode={cardFilter.coverMode}
                evaluation={cardFilter}
              />
            </div>
            <button
              type="button"
              className="l4a-card-trigger l4a-list-main"
              onClick={() => (batchMode ? toggleSelectMany([addon.id]) : onSelectAddon(addon))}
            >
              <div className="l4a-row-wrap" style={{ gap: 6 }}>
                <span className="md-title-small l4a-truncate">{displayName}</span>
                <FilterFailureBadge state={cardFilter} />
                {selection.kind === 'all' && folderNode && (
                  <span className="md-pill" data-tone="surface">
                    {folderNode.path.map((p) => p.name).join(' / ')}
                  </span>
                )}
              </div>
              <div className="l4a-addon-meta">
                <span className="l4a-truncate">
                  {cardFilter.redactMeta
                    ? t('filter.redactedAuthor')
                    : addon.author || t('common.unknown')}
                </span>
                <span>·</span>
                <span>{formatBytes(addon.fileSize)}</span>
                {addon.primaryDir && (
                  <>
                    <span>·</span>
                    <span>
                      {addon.primaryDir === 'loading'
                        ? t('library.loadingDir')
                        : t('library.workshopDir')}
                    </span>
                  </>
                )}
              </div>
            </button>
            <div className="l4a-list-trailing">
              <IconButton
                size="sm"
                label={t('organize.moveToFolder')}
                disabled={busy}
                onClick={() => onOpenMoveDialog([addon.id])}
              >
                <FolderInput size={15} />
              </IconButton>
              {selection.kind === 'folder' && (
                <IconButton
                  size="sm"
                  label={t('organize.removeFromFolder')}
                  disabled={busy}
                  onClick={() => onMoveAddonsToFolder([addon.id], null)}
                >
                  <X size={15} />
                </IconButton>
              )}
              {installed && (
                <Switch
                  compact
                  checked={addon.enabled}
                  disabled={busy}
                  label={displayName}
                  onChange={(next) => handleToggleItemInContext([addon.id], next, addon)}
                />
              )}
            </div>
          </div>
        </div>
      );
    }

    return (
      <article
        key={addon.id}
        className="md-card l4a-draggable-item"
        data-clickable="true"
        data-selected={selected ? 'true' : 'false'}
        data-muted={installed && !addon.enabled ? 'true' : 'false'}
        data-blur-card={cardFilter.blurWholeCard ? 'true' : 'false'}
        draggable={!busy}
        onDragStart={(e) => startDragAddons(e, [addon.id])}
      >
        <FilterCardOverlay state={cardFilter} onReveal={() => revealCard(cardKey)} />
        <div
          className="l4a-blur-card-inner"
          inert={cardFilter.blurWholeCard || undefined}
          aria-hidden={cardFilter.blurWholeCard || undefined}
        >
          <div className="l4a-addon-cover-wrap">
            <div
              className="l4a-card-trigger"
              style={{ height: '100%' }}
              onClick={() => (batchMode ? toggleSelectMany([addon.id]) : onSelectAddon(addon))}
            >
              <AddonCover
                src={addon.coverImage}
                fallbackSrc={getFilteredAddonFallbackCover(addon, filterCtx)}
                title={displayName}
                category={addon.categories[0]}
                filterMode={cardFilter.coverMode}
                evaluation={cardFilter}
              />
            </div>
            <div className="l4a-cover-overlay-top">
              {showBatchBar ? (
                <Checkbox
                  checked={selected}
                  label={displayName}
                  onChange={() => toggleSelectMany([addon.id])}
                />
              ) : (
                <span />
              )}
              <FilterFailureBadge state={cardFilter} />
            </div>
          </div>
          <div className="l4a-addon-card-body">
            <button
              type="button"
              className="l4a-card-trigger"
              onClick={() => (batchMode ? toggleSelectMany([addon.id]) : onSelectAddon(addon))}
            >
              <div className="md-title-small l4a-truncate">{displayName}</div>
              <div className="l4a-addon-meta" style={{ marginTop: 4 }}>
                <span className="l4a-truncate">
                  {cardFilter.redactMeta
                    ? t('filter.redactedAuthor')
                    : addon.author || t('common.unknown')}
                </span>
                <span>·</span>
                <span>{formatBytes(addon.fileSize)}</span>
              </div>
            </button>
            <div className="l4a-addon-card-footer">
              <div className="l4a-row-wrap" style={{ gap: 4 }}>
                <IconButton
                  size="sm"
                  label={t('organize.moveToFolder')}
                  disabled={busy}
                  onClick={() => onOpenMoveDialog([addon.id])}
                >
                  <FolderInput size={14} />
                </IconButton>
                {selection.kind === 'folder' && (
                  <IconButton
                    size="sm"
                    label={t('organize.removeFromFolder')}
                    disabled={busy}
                    onClick={() => onMoveAddonsToFolder([addon.id], null)}
                  >
                    <X size={14} />
                  </IconButton>
                )}
                {installed && addon.currentPath && (
                  <IconButton
                    size="sm"
                    label={t('common.openInExplorer')}
                    onClick={() => onOpenInFileManager(addon.currentPath!)}
                  >
                    <FolderOpen size={14} />
                  </IconButton>
                )}
              </div>
              {installed && (
                <Switch
                  compact
                  checked={addon.enabled}
                  disabled={busy}
                  label={displayName}
                  onChange={(next) => handleToggleItemInContext([addon.id], next, addon)}
                />
              )}
            </div>
          </div>
        </div>
      </article>
    );
  };

  const folderToggleChecked = currentNode
    ? currentNode.folder.mode === 'single' || currentNode.folder.mode === 'single_random'
      ? currentNode.activeLogicalUnits > 0
      : currentNode.subtreeLoading.length > 0 &&
        currentNode.subtreeEnabledLoading.length === currentNode.subtreeLoading.length
    : false;

  const hasSingleConflict = Boolean(
    currentNode &&
      (currentNode.folder.mode === 'single' || currentNode.folder.mode === 'single_random') &&
      currentNode.activeLogicalUnits > 1,
  );

  return (
    <div className="l4a-organize-explorer">
      {/* Breadcrumbs for Folder View */}
      {currentNode && (
        <nav className="l4a-breadcrumbs" aria-label={t('organize.breadcrumbs')}>
          <button
            type="button"
            className="l4a-crumb-btn"
            data-drop-target={dropTarget === 'crumb:root' ? 'true' : 'false'}
            onClick={() => onSelect({ kind: 'all' })}
            onDragOver={(e) => {
              e.preventDefault();
              setDropTarget('crumb:root');
            }}
            onDragLeave={() => {
              if (dropTarget === 'crumb:root') setDropTarget(null);
            }}
            onDrop={(e) => handleDropIntoFolder(e, null)}
          >
            {t('organize.folders')}
          </button>
          {currentNode.path.map((crumb, idx) => {
            const isLast = idx === currentNode.path.length - 1;
            const dropKey = `crumb:${crumb.id}`;
            return (
              <span key={crumb.id} className="l4a-crumb-segment">
                <ChevronRight size={13} className="l4a-crumb-sep" />
                <button
                  type="button"
                  className="l4a-crumb-btn"
                  data-current={isLast ? 'true' : 'false'}
                  data-drop-target={dropTarget === dropKey ? 'true' : 'false'}
                  onClick={() => onSelect({ kind: 'folder', id: crumb.id })}
                  onDragOver={(e) => {
                    e.preventDefault();
                    setDropTarget(dropKey);
                  }}
                  onDragLeave={() => {
                    if (dropTarget === dropKey) setDropTarget(null);
                  }}
                  onDrop={(e) => handleDropIntoFolder(e, crumb.id)}
                >
                  {crumb.name}
                </button>
              </span>
            );
          })}
        </nav>
      )}

      {/* Banner: Folder vs Smart View */}
      {currentNode ? (
        <div
          className="l4a-folder-banner"
          style={
            currentNode.folder.color
              ? { borderLeft: `4px solid ${currentNode.folder.color}` }
              : undefined
          }
        >
          <div className="l4a-folder-banner-main">
            <div className="l4a-row-wrap" style={{ gap: 8 }}>
              <FolderModeIcon
                mode={currentNode.folder.mode}
                open
                size={20}
                color={currentNode.folder.color || 'var(--md-sys-color-primary)'}
              />
              <h2 className="md-title-large l4a-truncate">{currentNode.folder.name}</h2>
              <span className="md-pill" data-tone="secondary">
                {t(`organize.folderModes.${currentNode.folder.mode}`)}
              </span>
              {renderFolderStatusPill(currentNode)}
            </div>
            <div className="l4a-addon-meta" style={{ marginTop: 6 }}>
              <span>{t('common.items', { count: currentNode.recursiveItemCount })}</span>
              {currentNode.children.length > 0 && (
                <>
                  <span>·</span>
                  <span>
                    {t('organize.subfolderCount', { count: currentNode.children.length })}
                  </span>
                </>
              )}
              {currentNode.totalSize > 0 && (
                <>
                  <span>·</span>
                  <span>{formatBytes(currentNode.totalSize)}</span>
                </>
              )}
            </div>
            {currentNode.folder.note && (
              <p
                className="md-body-small"
                style={{ color: 'var(--md-sys-color-on-surface-variant)', margin: '6px 0 0' }}
              >
                {currentNode.folder.note}
              </p>
            )}
          </div>

          <div className="l4a-row-wrap" style={{ gap: 6, flexShrink: 0 }}>
            {currentNode.subtreeLoading.length > 0 && (
              <Switch
                compact
                checked={folderToggleChecked}
                disabled={busy}
                label={t('organize.toggleFolder')}
                onChange={(next) => onToggleFolder(currentNode.folder.id, next)}
              />
            )}
            {currentNode.folder.mode === 'single_random' && (
              <Button
                variant="filled"
                size="sm"
                disabled={busy || currentNode.subtreeLoading.length === 0}
                icon={<Dices size={14} />}
                onClick={() => onRollFolder(currentNode.folder.id)}
              >
                {t('organize.rollRandom')}
              </Button>
            )}
            <Button
              variant="tonal"
              size="sm"
              disabled={busy}
              icon={<Plus size={14} />}
              onClick={() => onManageMembers(currentNode.folder)}
            >
              {t('organize.addMembers')}
            </Button>
            <Button
              variant="outlined"
              size="sm"
              disabled={busy}
              icon={<FolderPlus size={14} />}
              onClick={() => onCreateFolder(currentNode.folder.id)}
            >
              {t('organize.newSubfolder')}
            </Button>
            <IconButton
              size="sm"
              label={t('organize.filterInLibrary')}
              onClick={() =>
                onOpenFilterInLibrary({
                  label: currentNode.path.map((p) => p.name).join(' / '),
                  addonIds: currentNode.subtreeAddonIds,
                })
              }
            >
              <ExternalLink size={15} />
            </IconButton>
            <IconButton
              size="sm"
              label={t('common.edit')}
              disabled={busy}
              onClick={() => onEditFolder(currentNode.folder)}
            >
              <Pencil size={15} />
            </IconButton>
            <IconButton
              size="sm"
              label={t('common.delete')}
              disabled={busy}
              onClick={() => onDeleteFolder(currentNode.folder)}
            >
              <Trash2 size={15} />
            </IconButton>
          </div>
        </div>
      ) : (
        <div className="l4a-folder-banner">
          <div className="l4a-folder-banner-main">
            <div className="l4a-row-wrap" style={{ gap: 8 }}>
              {selection.kind === 'unorganized' ? (
                <Inbox size={20} style={{ color: 'var(--md-sys-color-primary)' }} />
              ) : (
                <Package size={20} style={{ color: 'var(--md-sys-color-primary)' }} />
              )}
              <h2 className="md-title-large">
                {selection.kind === 'unorganized'
                  ? t('organize.viewUnorganized')
                  : t('organize.viewAll')}
              </h2>
              <span className="md-pill" data-tone="secondary">
                {t('common.items', { count: displayItems.length })}
              </span>
            </div>
            <p
              className="md-body-small"
              style={{ color: 'var(--md-sys-color-on-surface-variant)', margin: '4px 0 0' }}
            >
              {selection.kind === 'unorganized'
                ? t('organize.unorganizedHint')
                : t('organize.allViewHint')}
            </p>
          </div>
          <div className="l4a-row-wrap" style={{ gap: 8 }}>
            <Button
              variant="tonal"
              size="sm"
              disabled={busy}
              icon={<FolderPlus size={14} />}
              onClick={() => onCreateFolder(null)}
            >
              {t('organize.newFolder')}
            </Button>
          </div>
        </div>
      )}

      {/* Single-select conflict notice */}
      {hasSingleConflict && currentNode && (
        <div className="l4a-callout" data-tone="error">
          <AlertTriangle size={16} style={{ flexShrink: 0, marginTop: 1 }} />
          <span className="md-body-small" style={{ flex: 1 }}>
            {t('organize.singleConflictBanner', { count: currentNode.activeLogicalUnits })}
          </span>
          <Button
            variant="tonal"
            size="sm"
            disabled={busy}
            onClick={() => onToggleFolder(currentNode.folder.id, true)}
          >
            {t('organize.singleKeepOne')}
          </Button>
        </div>
      )}

      {/* Subtoolbar */}
      <div className="l4a-organize-subtoolbar">
        {currentNode && currentNode.children.length > 0 && (
          <FilterChip
            label={t('organize.flattenSubfolders')}
            selected={flatten}
            onClick={() => setFlatten((v) => !v)}
          />
        )}
        {hasCollapsibleBundles && onToggleCollapseBundles && (
          <FilterChip
            label={t('library.collapseBundles')}
            selected={collapseBundles}
            icon={<Layers size={14} />}
            onClick={() => onToggleCollapseBundles(!collapseBundles)}
          />
        )}
        <div className="l4a-spacer" />
        <Select<LibrarySort>
          ariaLabel={t('common.sort')}
          value={sortBy}
          onChange={setSortBy}
          options={[
            { value: 'title', label: t('sort.title') },
            { value: 'size', label: t('sort.size') },
            { value: 'workshopId', label: t('sort.workshopId') },
            { value: 'status', label: t('sort.status') },
          ]}
        />
        <IconButton
          size="sm"
          label={layout === 'grid' ? t('library.listView') : t('library.gridView')}
          onClick={() => setLayout((l) => (l === 'grid' ? 'list' : 'grid'))}
        >
          {layout === 'grid' ? <List size={18} /> : <LayoutGrid size={18} />}
        </IconButton>
        <IconButton
          size="sm"
          label={t('library.batch')}
          active={showBatchBar}
          onClick={() => {
            if (showBatchBar) {
              setSelectedIds(new Set());
              setBatchMode(false);
            } else {
              setBatchMode(true);
            }
          }}
        >
          <CheckSquare size={17} />
        </IconButton>
      </div>

      {/* Batch Bar */}
      {showBatchBar && (
        <div className="l4a-batch-bar" style={{ margin: 0 }}>
          <span className="md-label-large">
            {t('common.selected', { count: selectedArray.length })}
          </span>
          <Button
            variant="text"
            size="sm"
            onClick={() => setSelectedIds(new Set(visibleAddons.map((a) => a.id)))}
          >
            {t('library.selectAll')}
          </Button>
          <div className="l4a-spacer" />
          <Button
            variant="text"
            size="sm"
            disabled={busy || selectedArray.length === 0}
            icon={<FolderInput size={14} />}
            onClick={() => onOpenMoveDialog(selectedArray)}
          >
            {t('organize.moveToFolder')}
          </Button>
          {selection.kind === 'folder' && (
            <Button
              variant="text"
              size="sm"
              disabled={busy || selectedArray.length === 0}
              icon={<X size={14} />}
              onClick={() => {
                onMoveAddonsToFolder(selectedArray, null);
                setSelectedIds(new Set());
              }}
            >
              {t('organize.removeFromFolder')}
            </Button>
          )}
          <Button
            variant="text"
            size="sm"
            disabled={busy || selectedLoadingIds.length === 0}
            icon={<Power size={14} />}
            onClick={() => onBulkToggle(selectedLoadingIds, true)}
          >
            {t('common.enable')}
          </Button>
          <Button
            variant="text"
            size="sm"
            disabled={busy || selectedLoadingIds.length === 0}
            icon={<PowerOff size={14} />}
            onClick={() => onBulkToggle(selectedLoadingIds, false)}
          >
            {t('common.disable')}
          </Button>
          <Button
            variant="text"
            size="sm"
            disabled={busy || selectedArray.length === 0}
            icon={<Layers size={14} />}
            onClick={() => onCreateBundle(selectedArray)}
          >
            {t('library.createBundle')}
          </Button>
          <IconButton
            size="sm"
            label={t('common.close')}
            onClick={() => {
              setSelectedIds(new Set());
              setBatchMode(false);
            }}
          >
            <X size={15} />
          </IconButton>
        </div>
      )}

      {/* Direct Subfolders Grid */}
      {visibleSubfolders.length > 0 && (
        <section className="l4a-organize-section">
          <span
            className="md-label-medium"
            style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
          >
            {selection.kind === 'folder' ? t('organize.subfolders') : t('organize.folders')}
          </span>
          <div className="l4a-subfolder-grid">
            {visibleSubfolders.map((childNode) => {
              const { folder } = childNode;
              const dropKey = `subcard:${folder.id}`;
              const childChecked =
                folder.mode === 'single' || folder.mode === 'single_random'
                  ? childNode.activeLogicalUnits > 0
                  : childNode.subtreeLoading.length > 0 &&
                    childNode.subtreeEnabledLoading.length === childNode.subtreeLoading.length;
              return (
                <article
                  key={folder.id}
                  className="md-card l4a-subfolder-card"
                  data-clickable="true"
                  data-drop-target={dropTarget === dropKey ? 'true' : 'false'}
                  draggable={!busy}
                  onDragStart={(e) => {
                    const serialized = serializeDragPayload({ kind: 'folder', folderId: folder.id });
                    e.dataTransfer.setData(L4A_DRAG_MIME, serialized);
                    e.dataTransfer.setData('text/plain', serialized);
                    e.dataTransfer.effectAllowed = 'move';
                  }}
                  onDragOver={(e) => {
                    e.preventDefault();
                    setDropTarget(dropKey);
                  }}
                  onDragLeave={() => {
                    if (dropTarget === dropKey) setDropTarget(null);
                  }}
                  onDrop={(e) => handleDropIntoFolder(e, folder.id)}
                >
                  <div
                    className="l4a-group-accent"
                    style={{ backgroundColor: folder.color || 'var(--md-sys-color-primary)' }}
                  />
                  <div className="l4a-subfolder-card-body">
                    <button
                      type="button"
                      className="l4a-card-trigger"
                      onClick={() => onSelect({ kind: 'folder', id: folder.id })}
                    >
                      <div className="l4a-row-wrap" style={{ justifyContent: 'space-between', gap: 6 }}>
                        <div className="l4a-row-wrap" style={{ gap: 6, minWidth: 0, flex: 1 }}>
                          <FolderModeIcon
                            mode={folder.mode}
                            size={16}
                            color={folder.color || 'var(--md-sys-color-primary)'}
                          />
                          <span className="md-title-small l4a-truncate">{folder.name}</span>
                        </div>
                        {renderFolderStatusPill(childNode)}
                      </div>
                      <div className="l4a-addon-meta" style={{ marginTop: 6 }}>
                        <span>{t('common.items', { count: childNode.recursiveItemCount })}</span>
                        {folder.mode !== 'normal' && (
                          <>
                            <span>·</span>
                            <span>{t(`organize.folderModes.${folder.mode}`)}</span>
                          </>
                        )}
                      </div>
                    </button>
                    <div className="l4a-subfolder-card-footer">
                      <div className="l4a-row-wrap" style={{ gap: 4 }}>
                        {folder.mode === 'single_random' && (
                          <IconButton
                            size="sm"
                            label={t('organize.rollRandom')}
                            disabled={busy || childNode.subtreeLoading.length === 0}
                            onClick={() => onRollFolder(folder.id)}
                          >
                            <Dices size={14} />
                          </IconButton>
                        )}
                        <IconButton
                          size="sm"
                          label={t('common.edit')}
                          disabled={busy}
                          onClick={() => onEditFolder(folder)}
                        >
                          <Pencil size={13} />
                        </IconButton>
                      </div>
                      {childNode.subtreeLoading.length > 0 && (
                        <Switch
                          compact
                          checked={childChecked}
                          disabled={busy}
                          label={folder.name}
                          onChange={(next) => onToggleFolder(folder.id, next)}
                        />
                      )}
                    </div>
                  </div>
                </article>
              );
            })}
          </div>
        </section>
      )}

      {/* Items List or Grid */}
      <section className="l4a-organize-section">
        {visibleSubfolders.length > 0 && displayItems.length > 0 && (
          <span
            className="md-label-medium"
            style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
          >
            {t('organize.members')}
          </span>
        )}
        {displayItems.length === 0 ? (
          visibleSubfolders.length === 0 ? (
            <EmptyState
              icon={selection.kind === 'unorganized' ? <Inbox size={26} /> : <Package size={26} />}
              title={
                trimmedQuery
                  ? t('common.noResults')
                  : selection.kind === 'unorganized'
                    ? t('organize.allOrganizedTitle')
                    : t('common.empty')
              }
              action={
                currentNode && !trimmedQuery ? (
                  <Button
                    variant="tonal"
                    icon={<Plus size={15} />}
                    onClick={() => onManageMembers(currentNode.folder)}
                  >
                    {t('organize.addMembers')}
                  </Button>
                ) : undefined
              }
            />
          ) : null
        ) : layout === 'grid' ? (
          <div className="l4a-grid">{displayItems.map(renderDisplayItem)}</div>
        ) : (
          <div className="l4a-list">{displayItems.map(renderDisplayItem)}</div>
        )}
      </section>
    </div>
  );
}
