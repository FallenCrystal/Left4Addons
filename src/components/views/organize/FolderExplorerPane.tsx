import {
  useMemo,
  useState,
  type CSSProperties,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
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
  X,
} from 'lucide-react';
import type {
  AddonNamePreference,
  AddonSummary,
  BundleRecord,
} from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import {
  addonFilterKey,
  formatFilteredAddonTitle,
  formatRedactedAddonLabel,
  getAddonSearchRedaction,
  getFilteredAddonFallbackCover,
  resolveBundleCoverPresentation,
  resolveLibraryAddonCardFilter,
  type CoverFilterMode,
} from '../../../utils/contentFilter';
import { formatBytes, matchesAddonSearch } from '../../../utils/format';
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
import {
  countVisibleBundleMaps,
  resolveFilteredBundleTitle,
  usePrioritizeFilterKeys,
} from './helpers';
import {
  FolderBadgeChip,
  FolderModeIcon,
  OrganizeSearchField,
} from './OrganizeShared';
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
  hiddenAddonIds: ReadonlySet<string>;
  namePreference: AddonNamePreference;
  collapseBundles: boolean;
  onToggleCollapseBundles?: (next: boolean) => void;
  query: string;
  onQueryChange: (next: string) => void;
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

type ItemControlKind = 'radio' | 'lockstep_linked' | 'switch';

interface ExplorerItemView {
  key: string;
  isBundle: boolean;
  gridClassName: string;
  displayName: string;
  safeLabel: string;
  dragAddonIds: string[];
  selectIds: string[];
  toggleIds: string[];
  singleAddon?: AddonSummary;
  selected: boolean;
  muted: boolean;
  isBeingDragged: boolean;
  overlayState: Parameters<typeof FilterCardOverlay>[0]['state'];
  failureState: Parameters<typeof FilterFailureBadge>[0]['state'];
  blurWholeCard: boolean;
  pendingEvaluation: boolean;
  onReveal: () => void;
  onInspect: () => void;
  cover: {
    src?: string;
    fallbackSrc?: string;
    category?: string;
    filterMode: CoverFilterMode;
    evaluation: Parameters<typeof AddonCover>[0]['evaluation'];
  };
  bundlePartsCount?: number;
  listMeta: ReactNode;
  gridMeta: ReactNode;
  folderNode: FolderTreeNode | null;
  folderPillText: string | null;
  showToggle: boolean;
  controlKind: ItemControlKind;
  isEnabled: boolean;
  radioActive: boolean;
  hasConflict: boolean;
  filePath: string | null;
}

export function FolderExplorerPane({
  selection,
  tree,
  dnd,
  addons,
  addonsById,
  bundles,
  hiddenAddonIds,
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
  const { revealCard } = filterCtx;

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
        return matchesAddonSearch(a, trimmedQuery, getAddonSearchRedaction(a, filterCtx));
      });
    });
  }, [
    selection.kind,
    currentNode,
    queryLower,
    trimmedQuery,
    addonsById,
    hiddenAddonIds,
    filterCtx,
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

  usePrioritizeFilterKeys(visibleAddons, 'organize-explorer');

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

  const bundleIdByMemberId = useMemo(() => {
    const map = new Map<string, string>();
    for (const b of bundles) {
      const installed = getInstalledBundleMembers(b, addonsById);
      if (!canCollapseCampaignBundle(installed)) continue;
      if (!tree.bundleToFolderId.has(b.id)) continue;
      for (const m of installed) {
        if (!map.has(m.id)) map.set(m.id, b.id);
      }
    }
    return map;
  }, [bundles, addonsById, tree.bundleToFolderId]);

  const batchEnableConflictsSingle = useMemo(() => {
    if (selectedLoadingIds.length < 2) return false;
    const unitsBySingleFolder = new Map<string, Set<string>>();
    for (const id of selectedLoadingIds) {
      const fid = tree.cohesiveAddonFolder.get(id);
      const node = fid ? tree.byId.get(fid) : undefined;
      if (!node) continue;
      for (let i = 0; i < node.path.length; i += 1) {
        const crumb = node.path[i];
        if (crumb.mode !== 'single' && crumb.mode !== 'single_random') continue;
        const nextCrumb = node.path[i + 1];
        const bundleId = bundleIdByMemberId.get(id);
        const unitKey = nextCrumb
          ? `sub:${nextCrumb.id}`
          : bundleId
            ? `bundle:${bundleId}`
            : `addon:${id}`;
        let units = unitsBySingleFolder.get(crumb.id);
        if (!units) {
          units = new Set();
          unitsBySingleFolder.set(crumb.id, units);
        }
        units.add(unitKey);
        if (units.size > 1) return true;
      }
    }
    return false;
  }, [selectedLoadingIds, tree.cohesiveAddonFolder, tree.byId, bundleIdByMemberId]);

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
        .map((id) => findRuleEnforcingFolderId(id, allFolders, tree.cohesiveAddonFolder))
        .find((fid): fid is string => Boolean(fid)) ?? null;
    if (ruleFolderId) {
      onToggleInFolder(ruleFolderId, addonIds, enabled);
    } else if (singleAddon) {
      onToggleSingle(singleAddon, enabled);
    } else {
      onBulkToggle(addonIds, enabled);
    }
  };

  const handleBatchToggle = (enabled: boolean) => {
    const ruleFolders = new Set(
      selectedLoadingIds.map((id) =>
        findRuleEnforcingFolderId(id, allFolders, tree.cohesiveAddonFolder),
      ),
    );
    if (ruleFolders.size === 1) {
      const [onlyRuleFolder] = ruleFolders;
      if (onlyRuleFolder) {
        onToggleInFolder(onlyRuleFolder, selectedLoadingIds, enabled);
        return;
      }
    }
    onBulkToggle(selectedLoadingIds, enabled);
  };

  const buildAddonDragSource = (
    addonIds: string[],
    primaryLabel: string,
    isBundle?: boolean,
  ): OrganizeDragSource => {
    const multiBatch =
      selectedArray.length > 1 && addonIds.some((id) => validSelectedIds.has(id));
    const draggedIds = multiBatch ? selectedArray : addonIds;
    return {
      kind: 'addons',
      addonIds: draggedIds,
      label: primaryLabel,
      count: multiBatch ? draggedIds.length : 1,
      isBundle: isBundle && !multiBatch,
    };
  };

  const openItemContextMenu = (
    e: ReactMouseEvent,
    params: {
      header: string;
      blurred: boolean;
      addonIds: string[];
      toggleableIds: string[];
      singleAddon?: AddonSummary;
      isEnabled: boolean;
      controlKind: ItemControlKind;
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
      targetIds.some((id) => tree.cohesiveAddonFolder.has(id));

    const entries: ContextMenuEntry[] = [];
    if (!params.blurred) {
      entries.push({
        id: 'inspect',
        label: t('common.inspect'),
        icon: <Eye size={15} />,
        onSelect: params.onInspect,
      });
    }

    if (!multiBatch && params.toggleableIds.length > 0) {
      const nextEnabled =
        params.controlKind === 'radio' && params.hasConflict ? true : !params.isEnabled;
      const toggleLabel =
        params.controlKind === 'radio'
          ? nextEnabled
            ? t('organize.singleClickToSelect')
            : t('organize.singleClickToDisable')
          : params.controlKind === 'lockstep_linked'
            ? t('organize.lockstepToggle')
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

    if (entries.length > 0) {
      entries.push({ type: 'divider', id: 'div-move' });
    }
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

    if (!multiBatch && !params.blurred && params.filePath) {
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
      return folderNode.pathLabel;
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
      const cardFilter = resolveLibraryAddonCardFilter(unit.addon, filterCtx);
      if (cardFilter.blurWholeCard) {
        return formatRedactedAddonLabel(unit.addon.workshopId, t, cardFilter.failureDisplay);
      }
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
    return resolveFilteredBundleTitle(unit.bundle, coverPres, visibleMembers, unit.members, t);
  };

  const resolveItemControlKind = (
    folderNode: FolderTreeNode | null,
    isWorkshopOnly: boolean,
  ): ItemControlKind => {
    if (isWorkshopOnly) return 'switch';
    const directMode = folderNode?.folder.mode ?? 'normal';
    if (directMode === 'single' || directMode === 'single_random') {
      return 'radio';
    }
    if (folderNode?.path.some((p) => p.mode === 'lockstep')) {
      return 'lockstep_linked';
    }
    return 'switch';
  };

  const renderFolderJumpBadge = (folderNode: FolderTreeNode | null, label: string | null) => {
    if (!folderNode || !label) return null;
    return (
      <FolderBadgeChip
        badge={{
          id: folderNode.folder.id,
          name: folderNode.folder.name,
          pathLabel: label,
          color: folderNode.folder.color,
          mode: folderNode.folder.mode,
        }}
        tooltip={t('organize.openFolder', { name: folderNode.pathLabel })}
        onClick={() => onSelect({ kind: 'folder', id: folderNode.folder.id })}
      />
    );
  };

  const renderItemToggleControl = ({
    controlKind,
    checked,
    hasConflict = false,
    label,
    onToggle,
  }: {
    controlKind: ItemControlKind;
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

  const resolveFolderStatus = (
    node: FolderTreeNode,
    forSubtitle: boolean,
  ): {
    tone: 'surface' | 'secondary' | 'primary' | 'tertiary' | 'error';
    text: string;
    isConflict?: boolean;
  } => {
    const isSingle = node.folder.mode === 'single' || node.folder.mode === 'single_random';
    if (node.subtreeLoading.length === 0) {
      return node.subtreeInstalledCount > 0 || node.subtreeAddonIds.length > 0
        ? { tone: 'secondary', text: t('organize.statusWorkshop') }
        : { tone: 'surface', text: t('organize.statusEmpty') };
    }
    if (isSingle) {
      if (node.activeLogicalUnits > 1) {
        return {
          tone: 'error',
          text: t('organize.singleConflictPill', { count: node.activeLogicalUnits }),
          isConflict: true,
        };
      }
      if (node.activeLogicalUnits === 1) {
        const activeName = forSubtitle ? formatActiveSingleUnitName(node.activeSingleUnit) : null;
        return {
          tone: 'primary',
          text: activeName
            ? t('organize.singleActiveTarget', { name: activeName })
            : t('organize.singleActivePill'),
        };
      }
      return { tone: 'surface', text: t('organize.singleNoneActive') };
    }
    if (node.subtreeEnabledLoading.length === 0) {
      return { tone: 'surface', text: t('organize.statusDisabled') };
    }
    if (node.subtreeEnabledLoading.length === node.subtreeLoading.length) {
      return { tone: 'primary', text: t('organize.statusEnabled') };
    }
    if (!node.canEnableMore && !node.hasSubtreeConflict) {
      return {
        tone: 'primary',
        text: t('organize.statusActiveCount', { count: node.subtreeEnabledLoading.length }),
      };
    }
    return {
      tone: 'tertiary',
      text: t('organize.statusPartial', {
        enabled: node.subtreeEnabledLoading.length,
        total: node.subtreeLoading.length,
      }),
    };
  };

  const renderFolderStatusPill = (node: FolderTreeNode) => {
    const status = resolveFolderStatus(node, false);
    return (
      <span className="md-pill" data-tone={status.tone}>
        {status.isConflict && <AlertTriangle size={11} />}
        {status.text}
      </span>
    );
  };

  const renderFolderTileSubtitle = (node: FolderTreeNode) => {
    const { folder } = node;
    const status = resolveFolderStatus(node, true);
    const baseParts: string[] = [t('common.items', { count: node.recursiveItemCount })];

    if (folder.mode === 'normal' && node.children.length > 0) {
      baseParts.push(t('organize.subfolderCount', { count: node.children.length }));
    } else if (folder.mode === 'lockstep') {
      baseParts.push(t('organize.folderModes.lockstep'));
    }
    if (!status.isConflict) {
      baseParts.push(status.text);
    }

    return (
      <div className="l4a-folder-tile-meta">
        <span className="l4a-truncate">{baseParts.join(' · ')}</span>
        {status.isConflict && (
          <>
            <span>·</span>
            <span style={{ color: 'var(--md-sys-color-error)', fontWeight: 600, flexShrink: 0 }}>
              {status.text}
            </span>
          </>
        )}
      </div>
    );
  };

  const buildItemView = (item: LibraryDisplayItem): ExplorerItemView => {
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
      const bundleDisplayName = resolveFilteredBundleTitle(
        bundle,
        coverPres,
        visibleMembers,
        allMembers,
        t,
      );
      const visibleMapsCount = countVisibleBundleMaps(bundle, visibleMembers, allMembers);
      const resolvedFid = tree.bundleToFolderId.get(bundle.id);
      const folderNode = resolvedFid ? (tree.byId.get(resolvedFid) ?? null) : null;
      const controlKind = resolveItemControlKind(folderNode, loadingIds.length === 0);
      const isBundleActive =
        controlKind === 'radio'
          ? summary.enabledLoading.length > 0
          : summary.allLoadingEnabled;
      const metaNode = (
        <>
          <span>{formatBytes(summary.totalSize)}</span>
          {visibleMapsCount > 0 && (
            <>
              <span>·</span>
              <span style={{ display: 'inline-flex', alignItems: 'center', gap: 3 }}>
                <MapIcon size={11} />
                {visibleMapsCount}
              </span>
            </>
          )}
        </>
      );

      return {
        key: `bundle:${bundle.id}`,
        isBundle: true,
        gridClassName: 'md-card l4a-bundle-card l4a-draggable-item',
        displayName: bundleDisplayName,
        safeLabel: bundleDisplayName,
        dragAddonIds: allMemberIds,
        selectIds: visibleIds,
        toggleIds: loadingIds,
        selected,
        muted,
        isBeingDragged,
        overlayState: coverPres,
        failureState: coverPres,
        blurWholeCard: coverPres.blurWholeCard,
        pendingEvaluation: coverPres.pendingEvaluation,
        onReveal: () => {
          for (const m of visibleMembers) revealCard(addonFilterKey(m.id));
        },
        onInspect: () => onInspectBundle(bundle.id),
        cover: {
          src: coverPres.src ?? undefined,
          fallbackSrc: coverPres.fallbackSrc ?? undefined,
          category: 'Campaign',
          filterMode: coverPres.coverMode,
          evaluation: coverPres.coverEvaluation,
        },
        bundlePartsCount: allMembers.length,
        listMeta: metaNode,
        gridMeta: metaNode,
        folderNode,
        folderPillText: formatRelativeFolderPill(folderNode),
        showToggle: loadingIds.length > 0,
        controlKind,
        isEnabled: isBundleActive,
        radioActive: controlKind === 'radio' && isBundleActive,
        hasConflict: Boolean(folderNode && folderNode.activeLogicalUnits > 1),
        filePath: summary.firstPath ?? null,
      };
    }

    const { addon } = item;
    const cardKey = addonFilterKey(addon.id);
    const cardFilter = resolveLibraryAddonCardFilter(addon, filterCtx);
    const displayName = formatFilteredAddonTitle(addon, namePreference, filterCtx, t);
    const safeLabel = cardFilter.blurWholeCard
      ? formatRedactedAddonLabel(addon.workshopId, t, cardFilter.failureDisplay)
      : displayName;
    const installed = addon.installState === 'installed';
    const folderId = tree.cohesiveAddonFolder.get(addon.id);
    const folderNode = folderId ? (tree.byId.get(folderId) ?? null) : null;
    const controlKind = resolveItemControlKind(folderNode, addon.primaryDir === 'workshop');
    const authorText = cardFilter.redactMeta
      ? t('filter.redactedAuthor')
      : addon.author || t('common.unknown');

    return {
      key: addon.id,
      isBundle: false,
      gridClassName: 'md-card l4a-draggable-item',
      displayName,
      safeLabel,
      dragAddonIds: [addon.id],
      selectIds: [addon.id],
      toggleIds: installed ? [addon.id] : [],
      singleAddon: addon,
      selected: validSelectedIds.has(addon.id),
      muted: installed && !addon.enabled,
      isBeingDragged: dnd.draggingAddonIdSet.has(addon.id),
      overlayState: cardFilter,
      failureState: cardFilter,
      blurWholeCard: cardFilter.blurWholeCard,
      pendingEvaluation: cardFilter.pendingEvaluation,
      onReveal: () => revealCard(cardKey),
      onInspect: () => onSelectAddon(addon),
      cover: {
        src: addon.coverImage ?? undefined,
        fallbackSrc: getFilteredAddonFallbackCover(addon, filterCtx) ?? undefined,
        category: addon.categories[0],
        filterMode: cardFilter.coverMode,
        evaluation: cardFilter,
      },
      listMeta: (
        <>
          <span className="l4a-truncate">{authorText}</span>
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
        </>
      ),
      gridMeta: (
        <>
          <span className="l4a-truncate">{authorText}</span>
          <span>·</span>
          <span>{formatBytes(addon.fileSize)}</span>
        </>
      ),
      folderNode,
      folderPillText: formatRelativeFolderPill(folderNode),
      showToggle: installed,
      controlKind,
      isEnabled: addon.enabled,
      radioActive: installed && controlKind === 'radio' && addon.enabled,
      hasConflict: Boolean(folderNode && folderNode.activeLogicalUnits > 1),
      filePath: installed ? (addon.currentPath ?? null) : null,
    };
  };

  const renderDisplayItem = (item: LibraryDisplayItem) => {
    const view = buildItemView(item);

    const handlePrimaryClick = () => {
      if (batchMode) toggleSelectMany(view.selectIds);
      else view.onInspect();
    };

    const handleOverlayReveal = () => {
      if (batchMode) toggleSelectMany(view.selectIds);
      else view.onReveal();
    };

    const handleContextMenu = (e: ReactMouseEvent) =>
      openItemContextMenu(e, {
        header: view.safeLabel,
        blurred: view.blurWholeCard,
        addonIds: view.dragAddonIds,
        toggleableIds: view.toggleIds,
        singleAddon: view.singleAddon,
        isEnabled: view.isEnabled,
        controlKind: view.controlKind,
        hasConflict: view.hasConflict,
        inFolder: Boolean(view.folderNode),
        filePath: view.filePath,
        onInspect: view.onInspect,
      });

    const handlePointerDown = (e: ReactPointerEvent<HTMLElement>) => {
      if (view.pendingEvaluation) return;
      dnd.startPointerDrag(
        e,
        buildAddonDragSource(view.dragAddonIds, view.safeLabel, view.isBundle),
      );
    };

    const toggleControl =
      view.showToggle &&
      renderItemToggleControl({
        controlKind: view.controlKind,
        checked: view.isEnabled,
        hasConflict: view.hasConflict,
        label: view.safeLabel,
        onToggle: (next) =>
          handleToggleItemInContext(view.toggleIds, next, view.singleAddon),
      });

    if (layout === 'list') {
      return (
        <div
          key={view.key}
          className="l4a-list-row l4a-list-row-dense l4a-draggable-item"
          data-selected={view.selected ? 'true' : 'false'}
          data-radio-active={view.radioActive ? 'true' : 'false'}
          data-muted={view.muted ? 'true' : 'false'}
          data-dragging={view.isBeingDragged ? 'true' : 'false'}
          data-blur-card={view.blurWholeCard ? 'true' : 'false'}
          data-pending-eval={view.pendingEvaluation ? 'true' : undefined}
          onContextMenu={handleContextMenu}
          onPointerDown={handlePointerDown}
        >
          <FilterCardOverlay state={view.overlayState} onReveal={handleOverlayReveal} />
          <div
            className="l4a-blur-row-inner"
            inert={view.blurWholeCard || undefined}
            aria-hidden={view.blurWholeCard || undefined}
          >
            {showBatchBar && (
              <Checkbox
                checked={view.selected}
                label={view.safeLabel}
                onChange={() => toggleSelectMany(view.selectIds)}
              />
            )}
            <div className="l4a-picker-thumb">
              <AddonCover
                compact
                src={view.cover.src}
                fallbackSrc={view.cover.fallbackSrc}
                title={view.displayName}
                category={view.cover.category}
                filterMode={view.cover.filterMode}
                evaluation={view.cover.evaluation}
              />
            </div>
            <button
              type="button"
              className="l4a-card-trigger l4a-list-main"
              onClick={handlePrimaryClick}
            >
              <div className="l4a-row-wrap" style={{ gap: 6 }}>
                {view.bundlePartsCount !== undefined && (
                  <span className="md-pill" data-tone="secondary">
                    <Layers size={11} />
                    {t('library.bundleParts', { count: view.bundlePartsCount })}
                  </span>
                )}
                <span className="md-title-small l4a-truncate">{view.displayName}</span>
                <FilterFailureBadge state={view.failureState} />
              </div>
              <div className="l4a-addon-meta">{view.listMeta}</div>
            </button>
            <div className="l4a-list-trailing">
              {renderFolderJumpBadge(view.folderNode, view.folderPillText)}
              {toggleControl}
            </div>
          </div>
        </div>
      );
    }

    return (
      <article
        key={view.key}
        className={view.gridClassName}
        data-clickable="true"
        data-selected={view.selected ? 'true' : 'false'}
        data-radio-active={view.radioActive ? 'true' : 'false'}
        data-muted={view.muted ? 'true' : 'false'}
        data-dragging={view.isBeingDragged ? 'true' : 'false'}
        data-blur-card={view.blurWholeCard ? 'true' : 'false'}
        data-pending-eval={view.pendingEvaluation ? 'true' : undefined}
        onContextMenu={handleContextMenu}
        onPointerDown={handlePointerDown}
      >
        <FilterCardOverlay state={view.overlayState} onReveal={handleOverlayReveal} />
        <div
          className="l4a-blur-card-inner"
          inert={view.blurWholeCard || undefined}
          aria-hidden={view.blurWholeCard || undefined}
        >
          <div className="l4a-addon-cover-wrap">
            <div
              className="l4a-card-trigger"
              style={{ height: '100%' }}
              onClick={handlePrimaryClick}
            >
              <AddonCover
                src={view.cover.src}
                fallbackSrc={view.cover.fallbackSrc}
                title={view.displayName}
                category={view.cover.category}
                filterMode={view.cover.filterMode}
                evaluation={view.cover.evaluation}
              />
            </div>
            <div className="l4a-cover-overlay-top">
              {view.bundlePartsCount !== undefined ? (
                <div className="l4a-row-wrap" style={{ gap: 6 }}>
                  {showBatchBar && (
                    <Checkbox
                      checked={view.selected}
                      label={view.safeLabel}
                      onChange={() => toggleSelectMany(view.selectIds)}
                    />
                  )}
                  <span className="md-pill" data-tone="secondary">
                    <Layers size={11} />
                    {t('library.bundleParts', { count: view.bundlePartsCount })}
                  </span>
                </div>
              ) : showBatchBar ? (
                <Checkbox
                  checked={view.selected}
                  label={view.safeLabel}
                  onChange={() => toggleSelectMany(view.selectIds)}
                />
              ) : (
                <span />
              )}
              <FilterFailureBadge state={view.failureState} />
            </div>
          </div>
          <div className="l4a-addon-card-body">
            <button
              type="button"
              className="l4a-card-trigger"
              onClick={handlePrimaryClick}
            >
              <div className="md-title-small l4a-truncate">{view.displayName}</div>
              <div className="l4a-addon-meta" style={{ marginTop: 4 }}>
                {view.gridMeta}
              </div>
            </button>
            <div className="l4a-addon-card-footer">
              <div className="l4a-card-folder-row">
                {renderFolderJumpBadge(view.folderNode, view.folderPillText)}
              </div>
              {toggleControl}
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

  const isParentSingle = Boolean(
    currentNode &&
      (currentNode.folder.mode === 'single' || currentNode.folder.mode === 'single_random'),
  );

  const hasSingleConflict = Boolean(
    isParentSingle && currentNode && currentNode.activeLogicalUnits > 1,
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
                  aria-current={isLast ? 'page' : undefined}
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
        <OrganizeSearchField
          value={query}
          onChange={onQueryChange}
          placeholder={
            currentNode
              ? t('organize.searchCurrentFolder', { name: currentNode.folder.name })
              : t('organize.searchCurrentPage')
          }
        />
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
            disabled={busy || selectedLoadingIds.length === 0 || batchEnableConflictsSingle}
            icon={<Power size={14} />}
            onClick={() => handleBatchToggle(true)}
          >
            {t('common.enable')}
          </Button>
          <Button
            variant="text"
            size="sm"
            disabled={busy || selectedLoadingIds.length === 0}
            icon={<PowerOff size={14} />}
            onClick={() => handleBatchToggle(false)}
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
          <div
            className="l4a-folder-grid"
            role={isParentSingle ? 'radiogroup' : undefined}
            aria-label={
              isParentSingle && currentNode
                ? `${currentNode.folder.name} · ${t('organize.subfolders')}`
                : undefined
            }
          >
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
                    <div
                      className="l4a-folder-tile-trailing"
                      onClick={(e) => e.stopPropagation()}
                    >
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
        ) : (
          <div
            className={layout === 'grid' ? 'l4a-grid' : 'l4a-list'}
            role={isParentSingle ? 'radiogroup' : undefined}
            aria-label={isParentSingle && currentNode ? currentNode.folder.name : undefined}
          >
            {displayItems.map(renderDisplayItem)}
          </div>
        )}
      </section>
    </div>
  );
}
