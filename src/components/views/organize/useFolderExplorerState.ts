import { useMemo, useState, type MouseEvent as ReactMouseEvent } from 'react';
import { useTranslation } from 'react-i18next';
import type {
  AddonNamePreference,
  AddonSummary,
  BundleRecord,
} from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import { getAddonSearchRedaction } from '../../../utils/contentFilter';
import { matchesAddonSearch } from '../../../utils/format';
import type { ContextMenuEntry, ContextMenuState } from '../../m3/primitives';
import {
  buildLibraryDisplayItems,
  canCollapseCampaignBundle,
  getInstalledBundleMembers,
  type LibrarySort,
} from '../library/helpers';
import {
  resolveContextMenuPoint,
  usePrioritizeFilterKeys,
  type ItemControlKind,
} from './helpers';
import {
  hasSingleFolderBatchConflict,
  type FolderTreeIndex,
  type FolderTreeNode,
  type OrganizeSelection,
} from './treeHelpers';
import {
  buildCreateBundleMenuEntry,
  buildFolderMoveMenuEntries,
  buildInspectMenuEntry,
  buildOpenExplorerMenuEntry,
  buildPriorityActionMenuEntries,
  buildToggleItemMenuEntry,
} from './useOrganizeContextMenus';
import type { OrganizeDragSource } from './useOrganizeDragDrop';

export interface ItemContextMenuParams {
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
}

export function useFolderExplorerState({
  selection,
  tree,
  addons,
  addonsById,
  bundles,
  priorityRankById,
  hiddenAddonIds,
  namePreference,
  collapseBundles,
  query,
  busy,
  onOpenMoveDialog,
  onMoveAddonsToFolder,
  onCreateBundle,
  onBoostPriority,
  onDemotePriority,
  onToggleSingle,
  onBulkToggle,
  onOpenInFileManager,
  onOpenContextMenu,
}: {
  selection: Extract<OrganizeSelection, { kind: 'all' | 'unorganized' | 'folder' }>;
  tree: FolderTreeIndex;
  addons: AddonSummary[];
  addonsById: Map<string, AddonSummary>;
  bundles: BundleRecord[];
  priorityRankById?: ReadonlyMap<string, number>;
  hiddenAddonIds: ReadonlySet<string>;
  namePreference: AddonNamePreference;
  collapseBundles: boolean;
  query: string;
  busy: boolean;
  onOpenMoveDialog: (addonIds: string[]) => void;
  onMoveAddonsToFolder: (addonIds: string[], folderId: string | null) => void;
  onCreateBundle: (addonIds: string[]) => void;
  onBoostPriority?: (addonIds: string[]) => void;
  onDemotePriority?: (addonIds: string[]) => void;
  onToggleSingle: (addon: AddonSummary, enabled: boolean) => void;
  onBulkToggle: (addonIds: string[], enabled: boolean) => void;
  onOpenInFileManager: (path: string) => void;
  onOpenContextMenu: (menu: ContextMenuState) => void;
}) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();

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
    if (selection.kind === 'all') return addons.map((a) => a.id);
    if (selection.kind === 'unorganized') return tree.unorganizedAddonIds;
    if (!currentNode) return [];
    return includeSubtreeItems ? currentNode.subtreeAddonIds : currentNode.directAddonIds;
  }, [selection.kind, addons, tree.unorganizedAddonIds, currentNode, includeSubtreeItems]);

  const scopedAddons = useMemo(() => {
    const idSet = new Set(scopedAddonIds);
    return addons.filter((a) => idSet.has(a.id));
  }, [addons, scopedAddonIds]);

  const hasCollapsibleBundles = useMemo(() => {
    const candidateSet = new Set(currentNode ? currentNode.subtreeAddonIds : scopedAddonIds);
    return bundles.some((b) =>
      canCollapseCampaignBundle(
        getInstalledBundleMembers(b, addonsById).filter((m) => candidateSet.has(m.id)),
      ),
    );
  }, [addonsById, bundles, currentNode, scopedAddonIds]);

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
        priorityRankById,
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
      priorityRankById,
      namePreference,
      hiddenAddonIds,
      filterCtx,
    ],
  );

  usePrioritizeFilterKeys(visibleAddons, 'organize-explorer');

  const selectableAddonIds = useMemo(() => {
    const ids: string[] = [];
    const seen = new Set<string>();
    for (const item of displayItems) {
      const members = item.kind === 'bundle' ? item.allMembers : [item.addon];
      for (const m of members) {
        if (!seen.has(m.id)) {
          seen.add(m.id);
          ids.push(m.id);
        }
      }
    }
    return ids;
  }, [displayItems]);

  const visibleIdSet = useMemo(() => new Set(selectableAddonIds), [selectableAddonIds]);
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

  const allFolders = useMemo(() => Array.from(tree.folderById.values()), [tree.folderById]);
  const batchEnableConflictsSingle = useMemo(
    () =>
      hasSingleFolderBatchConflict(
        selectedLoadingIds,
        allFolders,
        bundles,
        tree.cohesiveAddonFolder,
      ),
    [selectedLoadingIds, allFolders, bundles, tree.cohesiveAddonFolder],
  );

  const showBatchBar = batchMode || selectedArray.length > 0;
  const canBatchRemoveFromFolder =
    selection.kind === 'folder' || selectedArray.some((id) => tree.cohesiveAddonFolder.has(id));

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

  const toggleItem = (addonIds: string[], next: boolean, singleAddon?: AddonSummary) => {
    if (singleAddon) onToggleSingle(singleAddon, next);
    else onBulkToggle(addonIds, next);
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

  const openItemContextMenu = (e: ReactMouseEvent, params: ItemContextMenuParams) => {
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
    if (!multiBatch && !params.blurred) {
      entries.push(buildInspectMenuEntry(t('common.inspect'), params.onInspect));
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
      entries.push(
        buildToggleItemMenuEntry(
          nextEnabled,
          toggleLabel,
          busy,
          () => toggleItem(params.toggleableIds, nextEnabled, params.singleAddon),
        ),
      );
    }

    if (entries.length > 0) {
      entries.push({ type: 'divider', id: 'div-move' });
    }
    entries.push(
      ...buildFolderMoveMenuEntries({
        busy,
        moveLabel: t('organize.moveToFolder'),
        removeLabel: t('organize.removeFromFolder'),
        canRemove: canRemoveFromFolder,
        removeIcon: 'inbox',
        onMove: () => onOpenMoveDialog(targetIds),
        onRemove: () => onMoveAddonsToFolder(targetIds, null),
      }),
    );

    if (multiBatch) {
      entries.push(
        buildCreateBundleMenuEntry(t('library.createBundle'), busy, () =>
          onCreateBundle(targetIds),
        ),
      );
    }

    const installedTargetIds = targetIds.filter(
      (id) => addonsById.get(id)?.installState === 'installed',
    );
    if (installedTargetIds.length > 0 && (onBoostPriority || onDemotePriority)) {
      entries.push({ type: 'divider', id: 'div-priority' });
      entries.push(
        ...buildPriorityActionMenuEntries({
          busy,
          boostLabel: t('priority.boostToTop'),
          demoteLabel: t('priority.demoteToBottom'),
          onBoost: onBoostPriority ? () => onBoostPriority(installedTargetIds) : undefined,
          onDemote: onDemotePriority ? () => onDemotePriority(installedTargetIds) : undefined,
        }),
      );
    }

    if (!multiBatch && !params.blurred && params.filePath) {
      entries.push({ type: 'divider', id: 'div-file' });
      entries.push(
        buildOpenExplorerMenuEntry(
          t('common.openInExplorer'),
          params.filePath,
          onOpenInFileManager,
        ),
      );
    }

    const pt = resolveContextMenuPoint(e);
    onOpenContextMenu({
      x: pt.x,
      y: pt.y,
      header: multiBatch ? t('common.selected', { count: targetIds.length }) : params.header,
      entries,
    });
  };

  const toggleFlatten = () => {
    if (flatten && !trimmedQuery && currentNode) {
      const directSet = new Set(currentNode.directAddonIds);
      setSelectedIds((prev) => {
        const next = new Set<string>();
        for (const id of prev) {
          if (directSet.has(id)) next.add(id);
        }
        return next;
      });
    }
    setFlatten((v) => !v);
  };

  const toggleBatchMode = () => {
    if (showBatchBar) {
      setSelectedIds(new Set());
      setBatchMode(false);
    } else {
      setBatchMode(true);
    }
  };

  const closeBatchBar = () => {
    setSelectedIds(new Set());
    setBatchMode(false);
  };

  const selectAllItems = () => setSelectedIds(new Set(selectableAddonIds));
  const clearSelection = () => setSelectedIds(new Set());

  return {
    currentNode,
    trimmedQuery,
    visibleSubfolders,
    includeSubtreeItems,
    hasCollapsibleBundles,
    displayItems,
    flatten,
    toggleFlatten,
    sortBy,
    setSortBy,
    layout,
    setLayout,
    batchMode,
    showBatchBar,
    toggleBatchMode,
    closeBatchBar,
    selectAllItems,
    clearSelection,
    validSelectedIds,
    selectedArray,
    selectedLoadingIds,
    batchEnableConflictsSingle,
    canBatchRemoveFromFolder,
    toggleSelectMany,
    toggleItem,
    buildAddonDragSource,
    openItemContextMenu,
  };
}
