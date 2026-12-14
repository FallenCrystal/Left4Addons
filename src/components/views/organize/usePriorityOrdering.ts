import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
} from 'react';
import { useTranslation } from 'react-i18next';
import type {
  AddonSummary,
  BundleRecord,
  LoadPriorityState,
} from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import { getAddonSearchRedaction } from '../../../utils/contentFilter';
import { matchesAddonSearch } from '../../../utils/format';
import type { ContextMenuEntry, ContextMenuState } from '../../m3/primitives';
import {
  canCollapseCampaignBundle,
  getInstalledBundleMembers,
} from '../library/helpers';
import {
  matchesBundleSearch,
  resolveContextMenuPoint,
  usePrioritizeFilterKeys,
} from './helpers';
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
import type {
  FolderBadgeInfo,
  FolderTreeIndex,
  OrganizeSelection,
} from './treeHelpers';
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
    () =>
      bundles.some((b) =>
        canCollapseCampaignBundle(getInstalledBundleMembers(b, addonsById)),
      ),
    [bundles, addonsById],
  );

  const { enabledRows, allRows } = useMemo(
    () => ({
      enabledRows: buildPriorityDisplayRows({
        orderedAddonIds: draftOrder,
        addonsById,
        bundles,
        collapseBundles,
        scope: 'enabled',
        hiddenAddonIds,
      }),
      allRows: buildPriorityDisplayRows({
        orderedAddonIds: draftOrder,
        addonsById,
        bundles,
        collapseBundles,
        scope: 'all',
        hiddenAddonIds,
      }),
    }),
    [draftOrder, addonsById, bundles, collapseBundles, hiddenAddonIds],
  );

  const enabledRowsCount = enabledRows.length;
  const allRowsCount = allRows.length;
  const disabledRowsCount = Math.max(0, allRowsCount - enabledRowsCount);
  const allScopeRows = scope === 'enabled' ? enabledRows : allRows;

  const committedScopeRows = useMemo(
    () =>
      buildPriorityDisplayRows({
        orderedAddonIds: committedOrder,
        addonsById,
        bundles,
        collapseBundles,
        scope,
        hiddenAddonIds,
      }),
    [committedOrder, addonsById, bundles, collapseBundles, scope, hiddenAddonIds],
  );

  const rankDeltas = useMemo(
    () =>
      isDirty ? computeRowRankDeltas(committedScopeRows, allScopeRows) : new Map<string, number>(),
    [isDirty, committedScopeRows, allScopeRows],
  );

  const trimmedQuery = query.trim();
  const isSearching = trimmedQuery.length > 0;

  const displayedEntries = useMemo<Array<{ row: PriorityDisplayRow; scopeIndex: number }>>(() => {
    if (!isSearching) {
      return allScopeRows.map((row, scopeIndex) => ({ row, scopeIndex }));
    }
    const out: Array<{ row: PriorityDisplayRow; scopeIndex: number }> = [];
    allScopeRows.forEach((row, scopeIndex) => {
      if (row.kind === 'addon') {
        if (
          matchesAddonSearch(row.addon, trimmedQuery, getAddonSearchRedaction(row.addon, filterCtx))
        ) {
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

  const visibleAddonsForFilter = useMemo(() => {
    const out: AddonSummary[] = [];
    for (const { row } of displayedEntries) {
      if (row.kind === 'addon') out.push(row.addon);
      else out.push(...row.members);
    }
    return out;
  }, [displayedEntries]);

  usePrioritizeFilterKeys(visibleAddonsForFilter, 'organize-priority');

  const moveRowToIndex = useCallback(
    (fromIndex: number, toIndex: number) => {
      const next = reorderPriorityRow(draftOrder, allScopeRows, fromIndex, toIndex);
      if (!areOrdersEqual(next, draftOrder)) {
        onDraftChange(areOrdersEqual(next, committedOrder) ? null : next);
      }
    },
    [draftOrder, allScopeRows, committedOrder, onDraftChange],
  );

  const handleSortByFolders = useCallback(() => {
    const next = sortOrderByFolderTree(tree, draftOrder, addonsById);
    if (!areOrdersEqual(next, draftOrder)) {
      onDraftChange(areOrdersEqual(next, committedOrder) ? null : next);
    }
  }, [tree, draftOrder, addonsById, committedOrder, onDraftChange]);

  const handleSave = useCallback(async () => {
    const ok = await onSaveOrder(draftOrder);
    if (ok) {
      onDraftChange(null);
      setEditingRankKey(null);
    }
  }, [draftOrder, onSaveOrder, onDraftChange]);

  const handleReapplySaved = useCallback(async () => {
    const ok = await onSaveOrder(committedOrder);
    if (ok) {
      onDraftChange(null);
    }
  }, [committedOrder, onSaveOrder, onDraftChange]);

  const handleReset = useCallback(async () => {
    const ok = await onResetOrder();
    if (ok) {
      onDraftChange(null);
      setEditingRankKey(null);
    }
  }, [onResetOrder, onDraftChange]);

  const discardDraft = useCallback(() => {
    onDraftChange(null);
    setEditingRankKey(null);
  }, [onDraftChange]);

  const latestRef = useRef({
    busy,
    allScopeRows,
    displayedEntries,
    moveRowToIndex,
  });
  useEffect(() => {
    latestRef.current = { busy, allScopeRows, displayedEntries, moveRowToIndex };
  });

  const {
    activeDrag,
    hoveredTarget: dropTarget,
    ghostRef,
    startPointerDrag: startRowPointerDrag,
  } = usePointerDragSession<PriorityDragSource, PriorityDropTarget>({
    noDragSelector: INTERACTIVE_NO_DRAG_SELECTOR,
    canStart: () => !latestRef.current.busy && latestRef.current.displayedEntries.length >= 2,
    resolveTarget: (clientX, clientY, _fallbackTarget, source) => {
      if (typeof document === 'undefined' || typeof document.elementFromPoint !== 'function') {
        return null;
      }
      const entries = latestRef.current.displayedEntries;
      const fromDisplayIndex = entries.findIndex((entry) => entry.row.key === source.rowKey);
      if (fromDisplayIndex < 0) return null;
      const fromScopeIndex = entries[fromDisplayIndex].scopeIndex;

      let rowEl: HTMLElement | null =
        document
          .elementFromPoint(clientX, clientY)
          ?.closest<HTMLElement>('[data-priority-row-index]') ?? null;

      // Resolve inter-row gap hits (e.g. directly over the 6px drop indicator gap) by vertical
      // proximity within the priority list bounds so dragging never flickers or silently aborts.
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
          let bestEl: HTMLElement | null = null;
          let bestDist = Number.POSITIVE_INFINITY;
          listRef.current
            .querySelectorAll<HTMLElement>('[data-priority-row-index]')
            .forEach((candidate) => {
              const rect = candidate.getBoundingClientRect();
              if (rect.height <= 0) return;
              const dist =
                clientY < rect.top
                  ? rect.top - clientY
                  : clientY > rect.bottom
                    ? clientY - rect.bottom
                    : 0;
              if (dist < bestDist) {
                bestDist = dist;
                bestEl = candidate;
              }
            });
          rowEl = bestEl;
        }
      }

      if (!rowEl) return null;
      const rawIdx = rowEl.getAttribute('data-priority-row-index');
      if (rawIdx === null) return null;
      const hoverScopeIndex = Number.parseInt(rawIdx, 10);
      if (!Number.isFinite(hoverScopeIndex) || hoverScopeIndex < 0) return null;
      const hoverDisplayIndex = entries.findIndex((entry) => entry.scopeIndex === hoverScopeIndex);
      if (hoverDisplayIndex < 0) return null;
      const rect = rowEl.getBoundingClientRect();
      const placement: 'before' | 'after' =
        clientY < rect.top + rect.height * 0.5 ? 'before' : 'after';
      return computePriorityDropTarget(
        fromDisplayIndex,
        hoverDisplayIndex,
        fromScopeIndex,
        hoverScopeIndex,
        placement,
      );
    },
    areTargetsEqual: (a, b) =>
      a?.hoverIndex === b?.hoverIndex &&
      a?.placement === b?.placement &&
      a?.toIndex === b?.toIndex,
    onDrop: (source, target) => {
      if (!target || latestRef.current.busy) return;
      const fromIndex = latestRef.current.allScopeRows.findIndex((r) => r.key === source.rowKey);
      if (fromIndex < 0) return;
      latestRef.current.moveRowToIndex(fromIndex, target.toIndex);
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
    if (clampedTarget !== scopeIndex) {
      moveRowToIndex(scopeIndex, clampedTarget);
    }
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
    const isFirst = params.scopeIndex <= 0;
    const isLast = params.scopeIndex >= lastIdx;

    const entries: ContextMenuEntry[] = [];
    if (!params.blurred) {
      entries.push(buildInspectMenuEntry(t('common.inspect'), params.onInspect));
      entries.push({ type: 'divider', id: 'div-inspect' });
    }

    entries.push(
      ...buildPriorityMoveMenuEntries({
        busy,
        isFirst,
        isLast,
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
          if (params.prevVisibleScopeIndex !== null) {
            moveRowToIndex(params.scopeIndex, params.prevVisibleScopeIndex);
          }
        },
        onMoveDown: () => {
          if (params.nextVisibleScopeIndex !== null) {
            moveRowToIndex(params.scopeIndex, params.nextVisibleScopeIndex);
          }
        },
        onMoveBottom: () => moveRowToIndex(params.scopeIndex, lastIdx),
      }),
    );

    if (params.folderBadge) {
      const folderId = params.folderBadge.id;
      entries.push({ type: 'divider', id: 'div-folder' });
      entries.push(
        buildOpenFolderMenuEntry(
          t('organize.openFolder', { name: params.folderBadge.name }),
          () => onSelect({ kind: 'folder', id: folderId }),
        ),
      );
    }

    if (!params.blurred && params.filePath) {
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
