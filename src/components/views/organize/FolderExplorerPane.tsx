import { useEffect, useMemo, useState, type CSSProperties } from 'react';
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
  GripVertical,
  Inbox,
  Layers,
  LayoutGrid,
  Link2,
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
  Radio,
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
  findRuleEnforcingFolderId,
  type ActiveSingleUnit,
  type FolderTreeIndex,
  type FolderTreeNode,
  type OrganizeSelection,
} from './treeHelpers';
import type { OrganizeDragSource, useOrganizeDragDrop } from './useOrganizeDragDrop';

export interface FolderExplorerPaneProps {
  selection: Extract<OrganizeSelection, { kind: 'all' | 'unorganized' | 'folder' }>;
  tree: FolderTreeIndex;
  dnd: ReturnType<typeof useOrganizeDragDrop>;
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
  dnd,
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

  // Direct folders / subfolders remain visible even when flatten is active so users can still navigate & drop into them.
  const visibleSubfolders = useMemo<FolderTreeNode[]>(() => {
    if (selection.kind === 'unorganized') return [];
    const base =
      selection.kind === 'folder'
        ? (currentNode?.children ?? [])
        : tree.roots;
    if (!queryLower) return base;
    return base.filter((child) => {
      if (
        child.folder.name.toLowerCase().includes(queryLower) ||
        child.folder.note.toLowerCase().includes(queryLower)
      ) {
        return true;
      }
      return child.subtreeAddonIds.some((id) => {
        const a = addonsById.get(id);
        if (!a || hiddenAddonIds.has(id)) return false;
        const title = formatFilteredAddonTitle(a, namePreference, filterCtx, t);
        return (
          title.toLowerCase().includes(queryLower) ||
          (a.workshopId?.includes(queryLower) ?? false)
        );
      });
    });
  }, [
    selection.kind,
    currentNode,
    tree.roots,
    queryLower,
    addonsById,
    hiddenAddonIds,
    namePreference,
    filterCtx,
    t,
  ]);

  const includeSubtreeItems = flatten || Boolean(trimmedQuery);

  const scopedAddonIds = useMemo<string[]>(() => {
    if (selection.kind === 'all') {
      return addons.map((a) => a.id);
    }
    if (selection.kind === 'unorganized') {
      return tree.unorganizedAddonIds;
    }
    if (!currentNode) return [];
    return includeSubtreeItems ? currentNode.subtreeAddonIds : currentNode.directAddonIds;
  }, [selection.kind, addons, tree.unorganizedAddonIds, currentNode, includeSubtreeItems]);

  const scopedAddons = useMemo(() => {
    const idSet = new Set(scopedAddonIds);
    return addons.filter((a) => idSet.has(a.id));
  }, [addons, scopedAddonIds]);

  // Keep Group Parts toggle available whenever any collapsible bundle exists in the current folder's subtree.
  const hasCollapsibleBundles = useMemo(() => {
    const candidateIds = currentNode ? currentNode.subtreeAddonIds : scopedAddonIds;
    const candidateSet = new Set(candidateIds);
    const candidateMap = new Map<string, AddonSummary>();
    for (const a of addons) {
      if (candidateSet.has(a.id)) candidateMap.set(a.id, a);
    }
    return bundles.some((b) =>
      canCollapseCampaignBundle(getInstalledBundleMembers(b, candidateMap)),
    );
  }, [addons, bundles, currentNode, scopedAddonIds]);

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

  const allFolders = useMemo(() => Array.from(tree.folderById.values()), [tree.folderById]);

  const handleToggleItemInContext = (
    addonIds: string[],
    enabled: boolean,
    singleAddon?: AddonSummary,
  ) => {
    if (singleAddon && singleAddon.primaryDir === 'workshop') {
      onToggleSingle(singleAddon, enabled);
      return;
    }
    const ruleFolderId =
      addonIds
        .map((id) => findRuleEnforcingFolderId(id, allFolders))
        .find((fid): fid is string => Boolean(fid)) ?? null;
    if (ruleFolderId) {
      onToggleInFolder(ruleFolderId, addonIds, enabled);
    } else if (singleAddon) {
      onToggleSingle(singleAddon, enabled);
    } else {
      onBulkToggle(addonIds, enabled);
    }
  };

  const buildAddonDragSource = (
    addonIds: string[],
    primaryLabel: string,
    isBundle?: boolean,
  ): OrganizeDragSource => {
    const multiBatch =
      selectedArray.length > 1 && addonIds.some((id) => validSelectedIds.has(id));
    const draggedIds = multiBatch ? selectedArray : addonIds;
    const folderIds = new Set<string>();
    for (const id of draggedIds) {
      const fid = tree.addonToFolderId.get(id);
      if (fid) folderIds.add(fid);
    }
    return {
      kind: 'addons',
      addonIds: draggedIds,
      label: primaryLabel,
      count: multiBatch ? draggedIds.length : 1,
      isBundle: isBundle && !multiBatch,
      currentFolderIds: folderIds,
      hasAnyOrganized: folderIds.size > 0,
    };
  };

  const formatRelativeFolderPill = (folderNode: FolderTreeNode | null): string | null => {
    if (!folderNode) return null;
    if (selection.kind === 'all') {
      return folderNode.path.map((p) => p.name).join(' / ');
    }
    if (
      selection.kind === 'folder' &&
      currentNode &&
      folderNode.folder.id !== currentNode.folder.id
    ) {
      const baseDepth = currentNode.path.length;
      const rel = folderNode.path.slice(baseDepth).map((p) => p.name);
      return rel.length > 0 ? rel.join(' / ') : folderNode.folder.name;
    }
    return null;
  };

  const formatActiveSingleUnitName = (unit: ActiveSingleUnit | null): string | null => {
    if (!unit) return null;
    if (unit.kind === 'subfolder') {
      return unit.node.folder.name;
    }
    if (unit.kind === 'addon') {
      return formatFilteredAddonTitle(unit.addon, namePreference, filterCtx, t);
    }
    const visibleMembers = unit.members.filter(
      (m) => !resolveLibraryAddonCardFilter(m, filterCtx).hiddenCard,
    );
    const coverPres = resolveBundleCoverPresentation(visibleMembers, filterCtx, {
      allMembers: unit.members,
      bundleCoverImage: unit.bundle.coverImage,
      bundleName: unit.bundle.name,
    });
    if (coverPres.redactTitle || coverPres.blurWholeCard) {
      return formatRedactedAddonLabel(
        unit.members.find((m) => m.workshopId)?.workshopId,
        t,
        coverPres.failureDisplay,
      );
    }
    return unit.bundle.name;
  };

  const resolveItemControlKind = (
    folderNode: FolderTreeNode | null,
    isWorkshopOnly: boolean,
  ): 'radio' | 'lockstep_linked' | 'switch' => {
    if (isWorkshopOnly) return 'switch';
    const insideLockstepHero = Boolean(
      currentNode &&
        currentNode.folder.mode === 'lockstep' &&
        folderNode &&
        folderNode.path.some((p) => p.id === currentNode.folder.id),
    );
    if (insideLockstepHero) return 'lockstep_linked';
    const hasLockstepAncestor = Boolean(folderNode?.path.some((p) => p.mode === 'lockstep'));
    if (hasLockstepAncestor) return 'switch';
    const directMode = folderNode?.folder.mode ?? 'normal';
    if (directMode === 'single' || directMode === 'single_random') {
      return 'radio';
    }
    return 'switch';
  };

  const renderFolderJumpBadge = (folderNode: FolderTreeNode | null, label: string | null) => {
    if (!folderNode || !label) return null;
    const fullPath = folderNode.path.map((p) => p.name).join(' / ');
    return (
      <button
        type="button"
        className="l4a-folder-badge"
        data-tooltip={t('organize.openFolder', { name: fullPath })}
        aria-label={t('organize.openFolder', { name: fullPath })}
        style={
          {
            '--folder-accent': folderNode.folder.color || undefined,
          } as CSSProperties
        }
        onClick={(e) => {
          e.stopPropagation();
          onSelect({ kind: 'folder', id: folderNode.folder.id });
        }}
      >
        <FolderModeIcon mode={folderNode.folder.mode} size={11} />
        <span className="l4a-truncate">{label}</span>
      </button>
    );
  };

  const renderItemToggleControl = ({
    controlKind,
    checked,
    hasConflict = false,
    label,
    onToggle,
  }: {
    controlKind: 'radio' | 'lockstep_linked' | 'switch';
    checked: boolean;
    hasConflict?: boolean;
    label: string;
    onToggle: (next: boolean) => void;
  }) => {
    if (controlKind === 'lockstep_linked') {
      return (
        <span
          className="md-pill"
          data-tone={checked ? 'primary' : 'surface'}
          data-tooltip={t('organize.lockstepLinked')}
        >
          <Link2 size={11} />
          {checked ? t('common.enabled') : t('common.disabled')}
        </span>
      );
    }
    if (controlKind === 'radio') {
      const nextEnabled = hasConflict ? true : !checked;
      return (
        <Radio
          checked={checked}
          disabled={busy}
          label={label}
          tooltip={
            nextEnabled ? t('organize.singleClickToSelect') : t('organize.singleClickToDisable')
          }
          onSelect={() => onToggle(nextEnabled)}
        />
      );
    }
    return (
      <Switch
        compact
        checked={checked}
        disabled={busy}
        label={label}
        onChange={onToggle}
      />
    );
  };

  const renderFolderStatusPill = (node: FolderTreeNode) => {
    if (node.subtreeLoading.length === 0) {
      if (node.subtreeInstalledCount > 0 || node.subtreeAddonIds.length > 0) {
        return (
          <span className="md-pill" data-tone="secondary">
            {t('organize.statusWorkshop')}
          </span>
        );
      }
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
          {t('organize.singleNoneActive')}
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
    if (node.subtreeEnabledLoading.length === node.subtreeLoading.length) {
      return (
        <span className="md-pill" data-tone="primary">
          {t('organize.statusEnabled')}
        </span>
      );
    }
    if (!node.canEnableMore && !node.hasSubtreeConflict) {
      return (
        <span className="md-pill" data-tone="primary">
          {t('organize.statusActiveCount', { count: node.subtreeEnabledLoading.length })}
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

  const renderFolderTileSubtitle = (node: FolderTreeNode) => {
    const { folder } = node;
    const isSingle = folder.mode === 'single' || folder.mode === 'single_random';
    const hasConflict = isSingle && node.activeLogicalUnits > 1;
    const baseParts: string[] = [t('common.items', { count: node.recursiveItemCount })];

    if (folder.mode === 'normal' && node.children.length > 0) {
      baseParts.push(t('organize.subfolderCount', { count: node.children.length }));
    } else if (folder.mode === 'lockstep') {
      baseParts.push(t('organize.folderModes.lockstep'));
    }

    if (!hasConflict) {
      if (node.subtreeAddonIds.length === 0) {
        baseParts.push(t('organize.statusEmpty'));
      } else if (node.subtreeLoading.length === 0) {
        baseParts.push(t('organize.statusWorkshop'));
      } else if (isSingle) {
        const activeName = formatActiveSingleUnitName(node.activeSingleUnit);
        if (activeName) {
          baseParts.push(t('organize.singleActiveTarget', { name: activeName }));
        } else {
          baseParts.push(t('organize.singleNoneActive'));
        }
      } else if (node.subtreeEnabledLoading.length === 0) {
        baseParts.push(t('organize.statusDisabled'));
      } else if (node.subtreeEnabledLoading.length === node.subtreeLoading.length) {
        baseParts.push(t('organize.statusEnabled'));
      } else if (!node.canEnableMore && !node.hasSubtreeConflict) {
        baseParts.push(
          t('organize.statusActiveCount', { count: node.subtreeEnabledLoading.length }),
        );
      } else {
        baseParts.push(
          t('organize.statusPartial', {
            enabled: node.subtreeEnabledLoading.length,
            total: node.subtreeLoading.length,
          }),
        );
      }
    }

    return (
      <div className="l4a-folder-tile-meta">
        <span className="l4a-truncate">{baseParts.join(' · ')}</span>
        {hasConflict && (
          <>
            <span>·</span>
            <span style={{ color: 'var(--md-sys-color-error)', fontWeight: 600, flexShrink: 0 }}>
              {t('organize.singleConflictPill', { count: node.activeLogicalUnits })}
            </span>
          </>
        )}
      </div>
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
      const muted =
        visibleSummary.installed.length > 0 && visibleSummary.enabledInstalled.length === 0;
      const isBeingDragged = allMemberIds.some((id) => dnd.draggingAddonIdSet.has(id));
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
      const folderNode = resolvedFid ? (tree.byId.get(resolvedFid) ?? null) : null;
      const folderPillText = formatRelativeFolderPill(folderNode);
      const controlKind = resolveItemControlKind(folderNode, loadingIds.length === 0);
      const isBundleActive =
        controlKind === 'radio'
          ? summary.enabledLoading.length > 0
          : summary.allLoadingEnabled;
      const radioActive = controlKind === 'radio' && isBundleActive;

      if (layout === 'list') {
        return (
          <div
            key={`bundle:${bundle.id}`}
            className="l4a-list-row l4a-list-row-dense l4a-draggable-item"
            data-selected={selected ? 'true' : 'false'}
            data-radio-active={radioActive ? 'true' : 'false'}
            data-muted={muted ? 'true' : 'false'}
            data-dragging={isBeingDragged ? 'true' : 'false'}
            data-blur-card={coverPres.blurWholeCard ? 'true' : 'false'}
            onPointerDown={(e) =>
              dnd.startPointerDrag(
                e,
                buildAddonDragSource(allMemberIds, bundleDisplayName, true),
              )
            }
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
              <span className="l4a-drag-grip" aria-hidden="true">
                <GripVertical size={14} />
              </span>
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
                {renderFolderJumpBadge(folderNode, folderPillText)}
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
                {loadingIds.length > 0 &&
                  renderItemToggleControl({
                    controlKind,
                    checked: isBundleActive,
                    hasConflict: Boolean(folderNode && folderNode.activeLogicalUnits > 1),
                    label: bundleDisplayName,
                    onToggle: (next) => handleToggleItemInContext(loadingIds, next),
                  })}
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
          data-radio-active={radioActive ? 'true' : 'false'}
          data-muted={muted ? 'true' : 'false'}
          data-dragging={isBeingDragged ? 'true' : 'false'}
          data-blur-card={coverPres.blurWholeCard ? 'true' : 'false'}
          onPointerDown={(e) =>
            dnd.startPointerDrag(
              e,
              buildAddonDragSource(allMemberIds, bundleDisplayName, true),
            )
          }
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
              {folderNode && folderPillText && (
                <div className="l4a-card-folder-row">
                  {renderFolderJumpBadge(folderNode, folderPillText)}
                </div>
              )}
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
                {loadingIds.length > 0 &&
                  renderItemToggleControl({
                    controlKind,
                    checked: isBundleActive,
                    hasConflict: Boolean(folderNode && folderNode.activeLogicalUnits > 1),
                    label: bundleDisplayName,
                    onToggle: (next) => handleToggleItemInContext(loadingIds, next),
                  })}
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
    const isBeingDragged = dnd.draggingAddonIdSet.has(addon.id);
    const folderId = tree.addonToFolderId.get(addon.id);
    const folderNode = folderId ? (tree.byId.get(folderId) ?? null) : null;
    const folderPillText = formatRelativeFolderPill(folderNode);
    const controlKind = resolveItemControlKind(folderNode, addon.primaryDir === 'workshop');
    const radioActive = installed && controlKind === 'radio' && addon.enabled;

    if (layout === 'list') {
      return (
        <div
          key={addon.id}
          className="l4a-list-row l4a-list-row-dense l4a-draggable-item"
          data-selected={selected ? 'true' : 'false'}
          data-radio-active={radioActive ? 'true' : 'false'}
          data-muted={installed && !addon.enabled ? 'true' : 'false'}
          data-dragging={isBeingDragged ? 'true' : 'false'}
          data-blur-card={cardFilter.blurWholeCard ? 'true' : 'false'}
          onPointerDown={(e) =>
            dnd.startPointerDrag(e, buildAddonDragSource([addon.id], displayName))
          }
        >
          <FilterCardOverlay state={cardFilter} onReveal={() => revealCard(cardKey)} />
          <div
            className="l4a-blur-row-inner"
            inert={cardFilter.blurWholeCard || undefined}
            aria-hidden={cardFilter.blurWholeCard || undefined}
          >
            <span className="l4a-drag-grip" aria-hidden="true">
              <GripVertical size={14} />
            </span>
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
              {renderFolderJumpBadge(folderNode, folderPillText)}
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
              {installed &&
                renderItemToggleControl({
                  controlKind,
                  checked: addon.enabled,
                  hasConflict: Boolean(folderNode && folderNode.activeLogicalUnits > 1),
                  label: displayName,
                  onToggle: (next) => handleToggleItemInContext([addon.id], next, addon),
                })}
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
        data-radio-active={radioActive ? 'true' : 'false'}
        data-muted={installed && !addon.enabled ? 'true' : 'false'}
        data-dragging={isBeingDragged ? 'true' : 'false'}
        data-blur-card={cardFilter.blurWholeCard ? 'true' : 'false'}
        onPointerDown={(e) =>
          dnd.startPointerDrag(e, buildAddonDragSource([addon.id], displayName))
        }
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
            {folderNode && folderPillText && (
              <div className="l4a-card-folder-row">
                {renderFolderJumpBadge(folderNode, folderPillText)}
              </div>
            )}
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
              {installed &&
                renderItemToggleControl({
                  controlKind,
                  checked: addon.enabled,
                  hasConflict: Boolean(folderNode && folderNode.activeLogicalUnits > 1),
                  label: displayName,
                  onToggle: (next) => handleToggleItemInContext([addon.id], next, addon),
                })}
            </div>
          </div>
        </div>
      </article>
    );
  };

  const lockstepChecked = Boolean(
    currentNode &&
      currentNode.folder.mode === 'lockstep' &&
      currentNode.subtreeLoading.length > 0 &&
      currentNode.subtreeEnabledLoading.length === currentNode.subtreeLoading.length,
  );

  const hasSingleConflict = Boolean(
    currentNode &&
      (currentNode.folder.mode === 'single' || currentNode.folder.mode === 'single_random') &&
      currentNode.activeLogicalUnits > 1,
  );

  const isParentSingle = Boolean(
    currentNode &&
      (currentNode.folder.mode === 'single' || currentNode.folder.mode === 'single_random'),
  );

  const isEmptyLeafFolder = Boolean(
    currentNode &&
      currentNode.directAddonIds.length === 0 &&
      currentNode.children.length === 0,
  );
  const isContainerOnlyFolder = Boolean(
    currentNode &&
      currentNode.children.length > 0 &&
      currentNode.directAddonIds.length === 0,
  );

  return (
    <div className="l4a-organize-explorer">
      {/* Breadcrumbs for Folder View */}
      {currentNode && (
        <nav className="l4a-breadcrumbs" aria-label={t('organize.breadcrumbs')}>
          <button
            type="button"
            className="l4a-crumb-btn"
            {...dnd.getDropZoneAttrs({
              zoneKey: 'crumb:root',
              kind: 'root',
              label: t('organize.rootLevel'),
            })}
            onClick={() => onSelect({ kind: 'all' })}
          >
            {t('organize.folders')}
          </button>
          {currentNode.path.map((crumb, idx) => {
            const isLast = idx === currentNode.path.length - 1;
            return (
              <span key={crumb.id} className="l4a-crumb-segment">
                <ChevronRight size={13} className="l4a-crumb-sep" />
                <button
                  type="button"
                  className="l4a-crumb-btn"
                  data-current={isLast ? 'true' : 'false'}
                  {...dnd.getDropZoneAttrs({
                    zoneKey: `crumb:${crumb.id}`,
                    kind: 'folder',
                    folderId: crumb.id,
                    label: crumb.name,
                  })}
                  onClick={() => onSelect({ kind: 'folder', id: crumb.id })}
                >
                  {crumb.name}
                </button>
              </span>
            );
          })}
        </nav>
      )}

      {/* Authentic M3 Hero Header for Folder vs Compact Context Bar for Smart Views */}
      {currentNode ? (
        <div
          className="l4a-pane-hero"
          style={
            {
              '--folder-accent': currentNode.folder.color || undefined,
            } as CSSProperties
          }
        >
          <div className="l4a-pane-hero-lead">
            <div className="l4a-hero-avatar" aria-hidden="true">
              <FolderModeIcon mode={currentNode.folder.mode} open size={22} />
            </div>
            <div className="l4a-pane-hero-main">
              <div className="l4a-row-wrap" style={{ gap: 8 }}>
                <h2 className="md-title-large l4a-truncate">{currentNode.folder.name}</h2>
                {currentNode.folder.mode !== 'normal' && (
                  <span className="md-pill" data-tone="secondary">
                    {t(`organize.folderModes.${currentNode.folder.mode}`)}
                  </span>
                )}
                {renderFolderStatusPill(currentNode)}
              </div>
              <div className="l4a-addon-meta" style={{ marginTop: 2 }}>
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
                  style={{ color: 'var(--md-sys-color-on-surface-variant)', margin: '4px 0 0' }}
                >
                  {currentNode.folder.note}
                </p>
              )}
            </div>
          </div>

          <div className="l4a-pane-hero-actions">
            {currentNode.folder.mode === 'lockstep' && currentNode.subtreeLoading.length > 0 && (
              <Switch
                compact
                checked={lockstepChecked}
                disabled={busy}
                label={t('organize.lockstepToggle')}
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
            {isContainerOnlyFolder && currentNode.folder.mode === 'normal' ? (
              <>
                <Button
                  variant="tonal"
                  size="sm"
                  disabled={busy}
                  icon={<FolderPlus size={14} />}
                  onClick={() => onCreateFolder(currentNode.folder.id)}
                >
                  {t('organize.newSubfolder')}
                </Button>
                <Button
                  variant="outlined"
                  size="sm"
                  disabled={busy}
                  icon={<Plus size={14} />}
                  onClick={() => onManageMembers(currentNode.folder)}
                >
                  {t('organize.addMembers')}
                </Button>
              </>
            ) : (
              <>
                <Button
                  variant={
                    isEmptyLeafFolder && currentNode.folder.mode !== 'single_random'
                      ? 'filled'
                      : 'tonal'
                  }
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
              </>
            )}
            {currentNode.folder.mode === 'normal' && currentNode.canEnableMore && (
              <IconButton
                size="sm"
                label={t('organize.enableAll')}
                disabled={busy}
                onClick={() => onToggleFolder(currentNode.folder.id, true)}
              >
                <Power size={15} />
              </IconButton>
            )}
            {currentNode.folder.mode !== 'lockstep' && currentNode.hasAnyEnabled && (
              <IconButton
                size="sm"
                label={
                  isParentSingle ? t('organize.disableActive') : t('organize.disableAll')
                }
                disabled={busy}
                onClick={() => onToggleFolder(currentNode.folder.id, false)}
              >
                <PowerOff size={15} />
              </IconButton>
            )}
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
        <div className="l4a-context-bar">
          <div className="l4a-context-bar-lead">
            <div className="l4a-context-bar-icon" aria-hidden="true">
              {selection.kind === 'unorganized' ? <Inbox size={18} /> : <Package size={18} />}
            </div>
            <div style={{ minWidth: 0, flex: 1 }}>
              <div className="l4a-row-wrap" style={{ gap: 8 }}>
                <h2 className="md-title-medium">
                  {selection.kind === 'unorganized'
                    ? t('organize.viewUnorganized')
                    : t('organize.viewAll')}
                </h2>
                <span className="md-pill" data-tone="secondary">
                  {t('common.items', { count: visibleAddons.length })}
                </span>
              </div>
              <p
                className="md-body-small l4a-truncate"
                style={{ color: 'var(--md-sys-color-on-surface-variant)', margin: '2px 0 0' }}
              >
                {selection.kind === 'unorganized'
                  ? t('organize.unorganizedHint')
                  : t('organize.allViewHint')}
              </p>
            </div>
          </div>
          <Button
            variant="filled"
            size="sm"
            disabled={busy}
            icon={<FolderPlus size={15} />}
            onClick={() => onCreateFolder(null)}
          >
            {t('organize.newFolder')}
          </Button>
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

      {/* M3 Horizontal Folder Tiles */}
      {visibleSubfolders.length > 0 && (
        <section className="l4a-organize-section">
          <div className="l4a-section-heading">
            <span className="md-label-medium">
              {selection.kind === 'folder' ? t('organize.subfolders') : t('organize.folders')}
            </span>
          </div>
          <div className="l4a-folder-grid">
            {visibleSubfolders.map((childNode) => {
              const { folder } = childNode;
              const isBeingDragged = dnd.draggingFolderId === folder.id;
              const showRadioOnTile = isParentSingle && childNode.subtreeLoading.length > 0;
              const showLockstepSwitchOnTile =
                !isParentSingle &&
                folder.mode === 'lockstep' &&
                childNode.subtreeLoading.length > 0;
              const childLockstepChecked =
                childNode.subtreeLoading.length > 0 &&
                childNode.subtreeEnabledLoading.length === childNode.subtreeLoading.length;
              const tileStyle = {
                '--folder-accent': folder.color || undefined,
              } as CSSProperties;

              return (
                <article
                  key={folder.id}
                  className="l4a-folder-tile l4a-draggable-item"
                  style={tileStyle}
                  data-dragging={isBeingDragged ? 'true' : 'false'}
                  data-radio-active={
                    showRadioOnTile && childNode.hasAnyEnabled ? 'true' : 'false'
                  }
                  {...dnd.getDropZoneAttrs({
                    zoneKey: `tile:${folder.id}`,
                    kind: 'folder',
                    folderId: folder.id,
                    label: folder.name,
                  })}
                  onPointerDown={(e) =>
                    dnd.startPointerDrag(e, {
                      kind: 'folder',
                      folderId: folder.id,
                      label: folder.name,
                      color: folder.color || undefined,
                      parentId: folder.parentId ?? null,
                    })
                  }
                >
                  <button
                    type="button"
                    className="l4a-folder-tile-trigger"
                    onClick={() => onSelect({ kind: 'folder', id: folder.id })}
                  >
                    <span className="l4a-folder-tile-icon" aria-hidden="true">
                      <FolderModeIcon mode={folder.mode} size={18} />
                    </span>
                    <div className="l4a-folder-tile-body">
                      <span className="md-title-small l4a-truncate">{folder.name}</span>
                      {renderFolderTileSubtitle(childNode)}
                    </div>
                  </button>

                  <div className="l4a-folder-tile-trailing">
                    <span className="l4a-folder-tile-edit">
                      <IconButton
                        size="sm"
                        label={t('common.edit')}
                        disabled={busy}
                        onClick={() => onEditFolder(folder)}
                      >
                        <Pencil size={13} />
                      </IconButton>
                    </span>
                    {!isParentSingle &&
                      folder.mode === 'single_random' &&
                      childNode.subtreeLoading.length > 0 && (
                        <IconButton
                          size="sm"
                          variant="tonal"
                          label={t('organize.rollRandom')}
                          disabled={busy}
                          onClick={() => onRollFolder(folder.id)}
                        >
                          <Dices size={14} />
                        </IconButton>
                      )}
                    {showRadioOnTile ? (
                      <Radio
                        checked={childNode.hasAnyEnabled}
                        disabled={busy}
                        label={folder.name}
                        tooltip={
                          hasSingleConflict || !childNode.hasAnyEnabled
                            ? t('organize.singleClickToSelect')
                            : t('organize.singleClickToDisable')
                        }
                        onSelect={() =>
                          onToggleFolder(
                            folder.id,
                            hasSingleConflict ? true : !childNode.hasAnyEnabled,
                          )
                        }
                      />
                    ) : showLockstepSwitchOnTile ? (
                      <Switch
                        compact
                        checked={childLockstepChecked}
                        disabled={busy}
                        label={folder.name}
                        onChange={(next) => onToggleFolder(folder.id, next)}
                      />
                    ) : (
                      <span className="l4a-folder-tile-chevron" aria-hidden="true">
                        <ChevronRight size={16} />
                      </span>
                    )}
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
          <div className="l4a-section-heading">
            <span className="md-label-medium">{t('organize.addonsHeading')}</span>
          </div>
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
