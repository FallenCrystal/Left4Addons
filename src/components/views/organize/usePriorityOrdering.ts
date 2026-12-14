import {
  useCallback,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
} from 'react';
import { useTranslation } from 'react-i18next';
import type { AddonSummary, BundleRecord, LoadPriorityState } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import { getAddonSearchRedaction } from '../../../utils/contentFilter';
import { matchesAddonSearch } from '../../../utils/format';
import type { ContextMenuEntry, ContextMenuState } from '../../m3/primitives';
import { canCollapseCampaignBundle, getInstalledBundleMembers } from '../library/helpers';
import { matchesBundleSearch, resolveContextMenuPoint, usePrioritizeFilterKeys } from './helpers';
import {
  areOrdersEqual,
  buildPriorityDisplayRows,
  computePriorityDropTarget,
  computeRowRankDeltas,
  reconcileDraftOrder,
  reorderPriorityRow,
  resolveEffectiveLoadOrder,
  sortOrderByFolderTree,
  type PriorityDisplayRow,
  type PriorityDropTarget,
  type PriorityScope,
} from './priorityHelpers';
import type { FolderBadgeInfo, FolderTreeIndex, OrganizeSelection } from './treeHelpers';
import {
  buildInspectMenuEntry,
  buildOpenExplorerMenuEntry,
  buildOpenFolderMenuEntry,
  buildPriorityMoveMenuEntries,
} from './useOrganizeContextMenus';
import { usePointerDragSession } from './usePointerDragSession';

export interface PriorityDragSource {
  rowKey: string;
  initialRank: number;
  label: string;
  isBundle: boolean;
}

const INTERACTIVE_NO_DRAG_SELECTOR = [
  'input, textarea, select, a[href]',
  'button:not(.l4a-priority-drag-handle):not(.l4a-card-trigger)',
  '[role="menu"], [role="menuitem"], .md-context-menu, .l4a-blur-card-overlay, [data-no-drag="true"]',
].join(', ');

export function usePriorityOrdering({
  addons,
  addonsById,
  bundles,
  tree,
  loadPriority,
  hiddenAddonIds,
  collapseBundles,
  query,
  draftOverride,
  onDraftChange,
  busy,
  onSaveOrder,
  onResetOrder,
  onSelect,
  onOpenInFileManager,
  onOpenContextMenu,
}: {
  addons: AddonSummary[];
  addonsById: Map<string, AddonSummary>;
  bundles: BundleRecord[];
  tree: FolderTreeIndex;
  loadPriority: LoadPriorityState;
  hiddenAddonIds: ReadonlySet<string>;
  collapseBundles: boolean;
  query: string;
  draftOverride: string[] | null;
  onDraftChange: (next: string[] | null) => void;
  busy: boolean;
  onSaveOrder: (addonIds: string[]) => Promise<boolean>;
  onResetOrder: () => Promise<boolean>;
  onSelect: (next: OrganizeSelection) => void;
  onOpenInFileManager: (path: string) => void;
  onOpenContextMenu: (menu: ContextMenuState) => void;
}) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const [scope, setScope] = useState<PriorityScope>('enabled');
  const [editingRankKey, setEditingRankKey] = useState<string | null>(null);
  const [editingRankValue, setEditingRankValue] = useState('');
  const listRef = useRef<HTMLDivElement | null>(null);
  const rankJumpCancelledRef = useRef(false);

  const committedOrder = useMemo(
    () => resolveEffectiveLoadOrder(addons, loadPriority),
    [addons, loadPriority],
  );
  const draftOrder = useMemo(
    () => (draftOverride ? reconcileDraftOrder(draftOverride, committedOrder) : committedOrder),
    [draftOverride, committedOrder],
  );
  const isDirty = useMemo(
    () => draftOverride !== null && !areOrdersEqual(draftOrder, committedOrder),
    [draftOverride, draftOrder, committedOrder],
  );
  const addonlistDisabledSet = useMemo(
    () => new Set(loadPriority.addonlistDisabledAddonIds),
    [loadPriority.addonlistDisabledAddonIds],
  );
  const hasCollapsibleBundles = useMemo(
    () => bundles.some((b) => canCollapseCampaignBundle(getInstalledBundleMembers(b, addonsById))),
    [bundles, addonsById],
  );

  const buildRows = useCallback(
    (orderedAddonIds: readonly string[], targetScope: PriorityScope) =>
      buildPriorityDisplayRows({
        orderedAddonIds,
        addonsById,
        bundles,
        collapseBundles,
        scope: targetScope,
        hiddenAddonIds,
      }),
    [addonsById, bundles, collapseBundles, hiddenAddonIds],
  );

  const enabledRows = useMemo(() => buildRows(draftOrder, 'enabled'), [buildRows, draftOrder]);
  const allRows = useMemo(() => buildRows(draftOrder, 'all'), [buildRows, draftOrder]);
  const allRowsCount = allRows.length;
  const disabledRowsCount = Math.max(0, allRowsCount - enabledRows.length);
  const allScopeRows = scope === 'enabled' ? enabledRows : allRows;

  const committedScopeRows = useMemo(
    () => buildRows(committedOrder, scope),
    [buildRows, committedOrder, scope],
  );
  const rankDeltas = useMemo(
    () => (isDirty ? computeRowRankDeltas(committedScopeRows, allScopeRows) : new Map<string, number>()),
    [isDirty, committedScopeRows, allScopeRows],
  );

  const trimmedQuery = query.trim();
  const isSearching = trimmedQuery.length > 0;

  const displayedEntries = useMemo<Array<{ row: PriorityDisplayRow; scopeIndex: number }>>(() => {
    if (!isSearching) return allScopeRows.map((row, scopeIndex) => ({ row, scopeIndex }));
    const out: Array<{ row: PriorityDisplayRow; scopeIndex: number }> = [];
    allScopeRows.forEach((row, scopeIndex) => {
      if (row.kind === 'addon') {
        if (matchesAddonSearch(row.addon, trimmedQuery, getAddonSearchRedaction(row.addon, filterCtx))) {
          out.push({ row, scopeIndex });
        }
        return;
      }
      const allMembers = row.bundle.memberAddonIds
        .map((id) => addonsById.get(id))
        .filter((a): a is AddonSummary => Boolean(a));
      if (matchesBundleSearch(row.bundle, row.members, trimmedQuery, filterCtx, allMembers)) {
        out.push({ row, scopeIndex });
      }
    });
    return out;
  }, [allScopeRows, addonsById, isSearching, trimmedQuery, filterCtx]);

  const visibleAddonsForFilter = useMemo(
    () => displayedEntries.flatMap(({ row }) => (row.kind === 'addon' ? [row.addon] : row.members)),
    [displayedEntries],
  );
  usePrioritizeFilterKeys(visibleAddonsForFilter, 'organize-priority');

  const applyDraft = useCallback(
    (next: string[]) => {
      if (!areOrdersEqual(next, draftOrder)) {
        onDraftChange(areOrdersEqual(next, committedOrder) ? null : next);
      }
    },
    [draftOrder, committedOrder, onDraftChange],
  );

  const moveRowToIndex = useCallback(
    (fromIndex: number, toIndex: number) =>
      applyDraft(reorderPriorityRow(draftOrder, allScopeRows, fromIndex, toIndex)),
    [applyDraft, draftOrder, allScopeRows],
  );

  const handleSortByFolders = useCallback(
    () => applyDraft(sortOrderByFolderTree(tree, draftOrder, addonsById)),
    [applyDraft, tree, draftOrder, addonsById],
  );

  const handleSave = useCallback(async () => {
    if (await onSaveOrder(draftOrder)) {
      onDraftChange(null);
      setEditingRankKey(null);
    }
  }, [draftOrder, onSaveOrder, onDraftChange]);

  const handleReapplySaved = useCallback(async () => {
    if (await onSaveOrder(committedOrder)) onDraftChange(null);
  }, [committedOrder, onSaveOrder, onDraftChange]);

  const handleReset = useCallback(async () => {
    if (await onResetOrder()) {
      onDraftChange(null);
      setEditingRankKey(null);
    }
  }, [onResetOrder, onDraftChange]);

  const discardDraft = useCallback(() => {
    onDraftChange(null);
    setEditingRankKey(null);
  }, [onDraftChange]);

  const {
    activeDrag,
    hoveredTarget: dropTarget,
    ghostRef,
    startPointerDrag: startRowPointerDrag,
  } = usePointerDragSession<PriorityDragSource, PriorityDropTarget>({
    noDragSelector: INTERACTIVE_NO_DRAG_SELECTOR,
    canStart: () => !busy && displayedEntries.length >= 2,
    resolveTarget: (clientX, clientY, _fallbackTarget, source) => {
      if (typeof document === 'undefined' || typeof document.elementFromPoint !== 'function') {
        return null;
      }
      const fromDisplayIndex = displayedEntries.findIndex((e) => e.row.key === source.rowKey);
      if (fromDisplayIndex < 0) return null;
      const fromScopeIndex = displayedEntries[fromDisplayIndex].scopeIndex;

      let rowEl =
        document
          .elementFromPoint(clientX, clientY)
          ?.closest<HTMLElement>('[data-priority-row-index]') ?? null;

      // Resolve inter-row gap hits by vertical proximity within the list bounds so dragging never flickers.
      if (!rowEl && listRef.current) {
        const listRect = listRef.current.getBoundingClientRect();
        if (
          listRect.width > 0 &&
          listRect.height > 0 &&
          clientX >= listRect.left - 12 &&
          clientX <= listRect.right + 12 &&
          clientY >= listRect.top - 12 &&
          clientY <= listRect.bottom + 12
        ) {
          let bestDist = Number.POSITIVE_INFINITY;
          listRef.current.querySelectorAll<HTMLElement>('[data-priority-row-index]').forEach((el) => {
            const r = el.getBoundingClientRect();
            if (r.height <= 0) return;
            const dist = clientY < r.top ? r.top - clientY : clientY > r.bottom ? clientY - r.bottom : 0;
            if (dist < bestDist) {
              bestDist = dist;
              rowEl = el;
            }
          });
        }
      }

      if (!rowEl) return null;
      const hoverScopeIndex = Number.parseInt(rowEl.getAttribute('data-priority-row-index') ?? '', 10);
      const hoverDisplayIndex = Number.isFinite(hoverScopeIndex)
        ? displayedEntries.findIndex((e) => e.scopeIndex === hoverScopeIndex)
        : -1;
      if (hoverDisplayIndex < 0) return null;
      const rect = rowEl.getBoundingClientRect();
      return computePriorityDropTarget(
        fromDisplayIndex,
        hoverDisplayIndex,
        fromScopeIndex,
        hoverScopeIndex,
        clientY < rect.top + rect.height * 0.5 ? 'before' : 'after',
      );
    },
    areTargetsEqual: (a, b) =>
      a?.hoverIndex === b?.hoverIndex &&
      a?.placement === b?.placement &&
      a?.toIndex === b?.toIndex,
    onDrop: (source, target) => {
      if (!target || busy) return;
      const fromIndex = allScopeRows.findIndex((r) => r.key === source.rowKey);
      if (fromIndex >= 0) moveRowToIndex(fromIndex, target.toIndex);
    },
  });

  const startRankEdit = (rowKey: string, rank: number) => {
    rankJumpCancelledRef.current = false;
    setEditingRankKey(rowKey);
    setEditingRankValue(String(rank));
  };

  const commitRankJump = (scopeIndex: number) => {
    if (rankJumpCancelledRef.current) {
      rankJumpCancelledRef.current = false;
      return;
    }
    rankJumpCancelledRef.current = true;
    const parsed = Number.parseInt(editingRankValue.trim(), 10);
    setEditingRankKey(null);
    if (!Number.isFinite(parsed) || allScopeRows.length < 2) return;
    const clampedTarget = Math.max(0, Math.min(allScopeRows.length - 1, parsed - 1));
    if (clampedTarget !== scopeIndex) moveRowToIndex(scopeIndex, clampedTarget);
  };

  const handleRankInputKeyDown = (e: ReactKeyboardEvent<HTMLInputElement>, scopeIndex: number) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      rankJumpCancelledRef.current = false;
      commitRankJump(scopeIndex);
    } else if (e.key === 'Escape') {
      e.preventDefault();
      rankJumpCancelledRef.current = true;
      setEditingRankKey(null);
    }
  };

  const openRowContextMenu = (
    e: ReactMouseEvent,
    params: {
      scopeIndex: number;
      prevVisibleScopeIndex: number | null;
      nextVisibleScopeIndex: number | null;
      displayName: string;
      blurred: boolean;
      folderBadge: FolderBadgeInfo | null;
      filePath: string | null;
      onInspect: () => void;
    },
  ) => {
    e.preventDefault();
    e.stopPropagation();
    const lastIdx = allScopeRows.length - 1;
    const entries: ContextMenuEntry[] = [
      ...(!params.blurred
        ? [buildInspectMenuEntry(t('common.inspect'), params.onInspect), { type: 'divider' as const, id: 'div-inspect' }]
        : []),
      ...buildPriorityMoveMenuEntries({
        busy,
        isFirst: params.scopeIndex <= 0,
        isLast: params.scopeIndex >= lastIdx,
        canMoveUp: params.prevVisibleScopeIndex !== null,
        canMoveDown: params.nextVisibleScopeIndex !== null,
        labels: {
          top: t('priority.moveTop'),
          up: t('priority.moveAbovePrevious'),
          down: t('priority.moveBelowNext'),
          bottom: t('priority.moveBottom'),
        },
        onMoveTop: () => moveRowToIndex(params.scopeIndex, 0),
        onMoveUp: () => {
          if (params.prevVisibleScopeIndex !== null) moveRowToIndex(params.scopeIndex, params.prevVisibleScopeIndex);
        },
        onMoveDown: () => {
          if (params.nextVisibleScopeIndex !== null) moveRowToIndex(params.scopeIndex, params.nextVisibleScopeIndex);
        },
        onMoveBottom: () => moveRowToIndex(params.scopeIndex, lastIdx),
      }),
      ...(params.folderBadge
        ? [
            { type: 'divider' as const, id: 'div-folder' },
            buildOpenFolderMenuEntry(
              t('organize.openFolder', { name: params.folderBadge.name }),
              () => onSelect({ kind: 'folder', id: params.folderBadge!.id }),
            ),
          ]
        : []),
      ...(!params.blurred && params.filePath
        ? [
            { type: 'divider' as const, id: 'div-file' },
            buildOpenExplorerMenuEntry(t('common.openInExplorer'), params.filePath, onOpenInFileManager),
          ]
        : []),
    ];
    const pt = resolveContextMenuPoint(e);
    onOpenContextMenu({
      x: pt.x,
      y: pt.y,
      header: `#${params.scopeIndex + 1} · ${params.displayName}`,
      entries,
    });
  };

  return {
    scope,
    setScope,
    editingRankKey,
    editingRankValue,
    setEditingRankValue,
    listRef,
    isDirty,
    addonlistDisabledSet,
    hasCollapsibleBundles,
    allRowsCount,
    disabledRowsCount,
    allScopeRows,
    rankDeltas,
    isSearching,
    displayedEntries,
    moveRowToIndex,
    handleSortByFolders,
    handleSave,
    handleReapplySaved,
    handleReset,
    discardDraft,
    activeDrag,
    dropTarget,
    ghostRef,
    startRowPointerDrag,
    startRankEdit,
    commitRankJump,
    handleRankInputKeyDown,
    openRowContextMenu,
  };
}
