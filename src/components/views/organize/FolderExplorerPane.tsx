import {
  useEffect,
  useMemo,
  useState,
  type CSSProperties,
  type MouseEvent as ReactMouseEvent,
} from 'react';
import { useTranslation } from 'react-i18next';
import {
  AlertTriangle,
  CheckSquare,
  ChevronRight,
  Dices,
  Eye,
  FolderInput,
  FolderOpen,
  Inbox,
  Layers,
  LayoutGrid,
  Link2,
  List,
  Map as MapIcon,
  Package,
  Power,
  PowerOff,
  Search,
  X,
} from 'lucide-react';
import type {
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
  type ContextMenuEntry,
  type ContextMenuState,
} from '../../m3/primitives';
import {
  buildLibraryDisplayItems,
  canCollapseCampaignBundle,
  getInstalledBundleMembers,
  summarizeBundle,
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
  onQueryChange: (next: string) => void;
  liveDownloads?: Record<string, LiveDownloadState>;
  busy: boolean;
  onSelect: (next: OrganizeSelection) => void;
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
  onOpenContextMenu: (menu: ContextMenuState) => void;
  onFolderContextMenu: (e: ReactMouseEvent, node: FolderTreeNode) => void;
  onRootContextMenu: (e: ReactMouseEvent) => void;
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
  onQueryChange,
  busy,
  onSelect,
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
  onOpenContextMenu,
  onFolderContextMenu,
  onRootContextMenu,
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

  // Only show direct subfolders when inside an actual folder (never duplicate root folders on All Addons).
  const visibleSubfolders = useMemo<FolderTreeNode[]>(() => {
    if (selection.kind !== 'folder' || !currentNode) return [];
    const base = currentNode.children;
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

  // Keep Group Parts toggle available whenever any collapsible bundle exists in the current view's subtree.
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

  const openItemContextMenu = (
    e: ReactMouseEvent,
    params: {
      header: string;
      addonIds: string[];
      toggleableIds: string[];
      singleAddon?: AddonSummary;
      isEnabled: boolean;
      controlKind: 'radio' | 'lockstep_linked' | 'switch';
      hasConflict: boolean;
      inFolder: boolean;
      filePath?: string | null;
      onInspect: () => void;
    },
  ) => {
    e.preventDefault();
    e.stopPropagation();

    const multiBatch =
      selectedArray.length > 1 && params.addonIds.some((id) => validSelectedIds.has(id));
    const targetIds = multiBatch ? selectedArray : params.addonIds;
    const canRemoveFromFolder =
      selection.kind === 'folder' ||
      params.inFolder ||
      targetIds.some((id) => tree.addonToFolderId.has(id));

    const entries: ContextMenuEntry[] = [
      {
        id: 'inspect',
        label: t('common.inspect'),
        icon: <Eye size={15} />,
        onSelect: params.onInspect,
      },
    ];

    if (!multiBatch && params.toggleableIds.length > 0) {
      const nextEnabled =
        params.controlKind === 'radio' && params.hasConflict ? true : !params.isEnabled;
      const toggleLabel =
        params.controlKind === 'radio'
          ? nextEnabled
            ? t('organize.singleClickToSelect')
            : t('organize.singleClickToDisable')
          : nextEnabled
            ? t('common.enable')
            : t('common.disable');
      entries.push({
        id: 'toggle',
        label: toggleLabel,
        icon: nextEnabled ? <Power size={15} /> : <PowerOff size={15} />,
        disabled: busy,
        onSelect: () =>
          handleToggleItemInContext(params.toggleableIds, nextEnabled, params.singleAddon),
      });
    }

    entries.push({ type: 'divider', id: 'div-move' });
    entries.push({
      id: 'move-to-folder',
      label: t('organize.moveToFolder'),
      icon: <FolderInput size={15} />,
      disabled: busy,
      onSelect: () => onOpenMoveDialog(targetIds),
    });

    if (canRemoveFromFolder) {
      entries.push({
        id: 'remove-from-folder',
        label: t('organize.removeFromFolder'),
        icon: <Inbox size={15} />,
        disabled: busy,
        onSelect: () => onMoveAddonsToFolder(targetIds, null),
      });
    }

    if (multiBatch) {
      entries.push({
        id: 'create-bundle',
        label: t('library.createBundle'),
        icon: <Layers size={15} />,
        disabled: busy,
        onSelect: () => onCreateBundle(targetIds),
      });
    }

    if (!multiBatch && params.filePath) {
      entries.push({ type: 'divider', id: 'div-file' });
      entries.push({
        id: 'open-explorer',
        label: t('common.openInExplorer'),
        icon: <FolderOpen size={15} />,
        onSelect: () => onOpenInFileManager(params.filePath!),
      });
    }

    onOpenContextMenu({
      x: e.clientX,
      y: e.clientY,
      header: multiBatch ? t('common.selected', { count: targetIds.length }) : params.header,
      entries,
    });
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
      const hasConflict = Boolean(folderNode && folderNode.activeLogicalUnits > 1);

      const handleContextMenu = (e: ReactMouseEvent) =>
        openItemContextMenu(e, {
          header: bundleDisplayName,
          addonIds: allMemberIds,
          toggleableIds: loadingIds,
          isEnabled: isBundleActive,
          controlKind,
          hasConflict,
          inFolder: Boolean(folderNode),
          filePath: summary.firstPath,
          onInspect: () => onInspectBundle(bundle.id),
        });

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
            onContextMenu={handleContextMenu}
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
                {loadingIds.length > 0 &&
                  renderItemToggleControl({
                    controlKind,
                    checked: isBundleActive,
                    hasConflict,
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
          onContextMenu={handleContextMenu}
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
              <div className="l4a-addon-card-footer">
                <div className="l4a-card-folder-row">
                  {renderFolderJumpBadge(folderNode, folderPillText)}
                </div>
                {loadingIds.length > 0 &&
                  renderItemToggleControl({
                    controlKind,
                    checked: isBundleActive,
                    hasConflict,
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
    const hasConflict = Boolean(folderNode && folderNode.activeLogicalUnits > 1);

    const handleContextMenu = (e: ReactMouseEvent) =>
      openItemContextMenu(e, {
        header: displayName,
        addonIds: [addon.id],
        toggleableIds: installed ? [addon.id] : [],
        singleAddon: addon,
        isEnabled: addon.enabled,
        controlKind,
        hasConflict,
        inFolder: Boolean(folderNode),
        filePath: installed ? addon.currentPath : null,
        onInspect: () => onSelectAddon(addon),
      });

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
          onContextMenu={handleContextMenu}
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
              {installed &&
                renderItemToggleControl({
                  controlKind,
                  checked: addon.enabled,
                  hasConflict,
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
        onContextMenu={handleContextMenu}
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
            <div className="l4a-addon-card-footer">
              <div className="l4a-card-folder-row">
                {renderFolderJumpBadge(folderNode, folderPillText)}
              </div>
              {installed &&
                renderItemToggleControl({
                  controlKind,
                  checked: addon.enabled,
                  hasConflict,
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

  const hasHeroLiveAction = Boolean(
    currentNode &&
      ((currentNode.folder.mode === 'lockstep' && currentNode.subtreeLoading.length > 0) ||
        currentNode.folder.mode === 'single_random'),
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
            const crumbNode = tree.byId.get(crumb.id) ?? null;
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
                  onContextMenu={(e) => {
                    if (crumbNode) onFolderContextMenu(e, crumbNode);
                  }}
                  onClick={() => onSelect({ kind: 'folder', id: crumb.id })}
                >
                  {crumb.name}
                </button>
              </span>
            );
          })}
        </nav>
      )}

      {/* Slim File-Manager Context Header (Management actions live in right-click context menu) */}
      {currentNode ? (
        <div
          className="l4a-pane-hero"
          style={
            {
              '--folder-accent': currentNode.folder.color || undefined,
            } as CSSProperties
          }
          onContextMenu={(e) => onFolderContextMenu(e, currentNode)}
        >
          <div className="l4a-pane-hero-lead">
            <div className="l4a-hero-avatar" aria-hidden="true">
              <FolderModeIcon mode={currentNode.folder.mode} open size={20} />
            </div>
            <div className="l4a-pane-hero-main">
              <div className="l4a-row-wrap" style={{ gap: 8 }}>
                <h2 className="md-title-medium l4a-truncate">{currentNode.folder.name}</h2>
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
                  className="md-body-small l4a-truncate"
                  style={{ color: 'var(--md-sys-color-on-surface-variant)', margin: '2px 0 0' }}
                >
                  {currentNode.folder.note}
                </p>
              )}
            </div>
          </div>

          {hasHeroLiveAction && (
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
            </div>
          )}
        </div>
      ) : (
        <div className="l4a-context-bar" onContextMenu={onRootContextMenu}>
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

      {/* Current-Page Search & View Controls Toolbar */}
      <div className="l4a-organize-subtoolbar">
        <div className="md-search-bar l4a-pane-search">
          <Search
            size={15}
            style={{ color: 'var(--md-sys-color-on-surface-variant)', flexShrink: 0 }}
          />
          <input
            className="md-search-input"
            value={query}
            onChange={(e) => onQueryChange(e.target.value)}
            placeholder={
              currentNode
                ? t('organize.searchCurrentFolder', { name: currentNode.folder.name })
                : t('organize.searchCurrentPage')
            }
            aria-label={t('common.search')}
          />
          {query && (
            <IconButton size="sm" label={t('common.clear')} onClick={() => onQueryChange('')}>
              <X size={14} />
            </IconButton>
          )}
        </div>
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
        <div className="l4a-subtoolbar-trailing">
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

      {/* M3 Horizontal Subfolder Tiles (only when inside a folder) */}
      {visibleSubfolders.length > 0 && (
        <section className="l4a-organize-section">
          <div className="l4a-section-heading">
            <span className="md-label-medium">{t('organize.subfolders')}</span>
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
              const showRollOnTile =
                !isParentSingle &&
                folder.mode === 'single_random' &&
                childNode.subtreeLoading.length > 0;
              const hasTrailingControls =
                showRollOnTile || showRadioOnTile || showLockstepSwitchOnTile;
              const showChevron = !showRadioOnTile && !showLockstepSwitchOnTile;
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
                  onContextMenu={(e) => onFolderContextMenu(e, childNode)}
                  onClick={(e) => {
                    if (
                      e.target instanceof Element &&
                      e.target.closest('button, [role="radio"], [role="switch"]')
                    ) {
                      return;
                    }
                    onSelect({ kind: 'folder', id: folder.id });
                  }}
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
                    {showChevron && (
                      <span className="l4a-folder-tile-chevron" aria-hidden="true">
                        <ChevronRight size={16} />
                      </span>
                    )}
                  </button>

                  {hasTrailingControls && (
                    <div className="l4a-folder-tile-trailing">
                      {showRollOnTile && (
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
                      {showRadioOnTile && (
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
                      )}
                      {showLockstepSwitchOnTile && (
                        <Switch
                          compact
                          checked={childLockstepChecked}
                          disabled={busy}
                          label={folder.name}
                          onChange={(next) => onToggleFolder(folder.id, next)}
                        />
                      )}
                    </div>
                  )}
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
