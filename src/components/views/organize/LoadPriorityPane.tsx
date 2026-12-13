import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
} from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import {
  AlertTriangle,
  ArrowDown,
  ArrowDownToLine,
  ArrowUp,
  ArrowUpDown,
  ArrowUpToLine,
  Check,
  Download,
  Eye,
  Folder,
  FolderOpen,
  FolderTree,
  GripVertical,
  Info,
  Layers,
  Package,
  RotateCcw,
  Store,
  Undo2,
  Zap,
} from 'lucide-react';
import type {
  AddonNamePreference,
  AddonSummary,
  BundleRecord,
  GameInstanceStatus,
  LoadPriorityState,
} from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import { getAddonSearchRedaction } from '../../../utils/contentFilter';
import { formatBytes, matchesAddonSearch } from '../../../utils/format';
import { AddonCover } from '../../m3/AddonCover';
import { FilterCardOverlay, FilterFailureBadge } from '../../m3/ContentFilterIndicators';
import {
  Button,
  EmptyState,
  FilterChip,
  IconButton,
  SegmentedButton,
  type ContextMenuEntry,
  type ContextMenuState,
} from '../../m3/primitives';
import {
  canCollapseCampaignBundle,
  getInstalledBundleMembers,
  summarizeBundle,
} from '../library/helpers';
import {
  matchesBundleSearch,
  resolveAddonPresentation,
  resolveBundlePresentation,
  usePrioritizeFilterKeys,
} from './helpers';
import { FolderBadgeChip, OrganizeSearchField } from './OrganizeShared';
import {
  areOrdersEqual,
  buildPriorityDisplayRows,
  computeRowRankDeltas,
  DEFAULT_LOAD_PRIORITY_STATE,
  reconcileDraftOrder,
  reorderPriorityRow,
  resolveEffectiveLoadOrder,
  sortOrderByFolderTree,
  type PriorityDisplayRow,
  type PriorityScope,
} from './priorityHelpers';
import {
  getFolderBadgeFromTree,
  type FolderBadgeInfo,
  type FolderTreeIndex,
  type OrganizeSelection,
} from './treeHelpers';
import { usePointerDragSession } from './usePointerDragSession';

export interface LoadPriorityPaneProps {
  addons: AddonSummary[];
  addonsById: Map<string, AddonSummary>;
  bundles: BundleRecord[];
  tree: FolderTreeIndex;
  loadPriority?: LoadPriorityState;
  gameStatus?: GameInstanceStatus;
  hiddenAddonIds: ReadonlySet<string>;
  namePreference: AddonNamePreference;
  collapseBundles: boolean;
  onToggleCollapseBundles?: (next: boolean) => void;
  query: string;
  onQueryChange: (next: string) => void;
  draftOverride: string[] | null;
  onDraftChange: (next: string[] | null) => void;
  busy: boolean;
  onSaveOrder: (addonIds: string[]) => Promise<boolean>;
  onResetOrder: () => Promise<boolean>;
  onImportFromAddonlist: () => Promise<boolean>;
  onSelect: (next: OrganizeSelection) => void;
  onSelectAddon: (addon: AddonSummary) => void;
  onInspectBundle: (bundleId: string) => void;
  onOpenInFileManager: (path: string) => void;
  onOpenContextMenu: (menu: ContextMenuState) => void;
}

interface PriorityDragSource {
  rowKey: string;
  initialRank: number;
  label: string;
  isBundle: boolean;
}

interface PriorityDropTarget {
  hoverIndex: number;
  placement: 'before' | 'after';
  toIndex: number;
}

const INTERACTIVE_NO_DRAG_SELECTOR = [
  'input, textarea, select, a[href]',
  'button:not(.l4a-priority-drag-handle):not(.l4a-card-trigger)',
  '[role="menu"], [role="menuitem"], .md-context-menu, .l4a-blur-card-overlay, [data-no-drag="true"]',
].join(', ');

function computeDropTarget(
  fromIndex: number,
  hoverIndex: number,
  placement: 'before' | 'after',
): PriorityDropTarget | null {
  const slot = placement === 'before' ? hoverIndex : hoverIndex + 1;
  if (slot === fromIndex || slot === fromIndex + 1) {
    return null;
  }
  const toIndex = slot > fromIndex ? slot - 1 : slot;
  return { hoverIndex, placement, toIndex };
}

export function LoadPriorityPane({
  addons,
  addonsById,
  bundles,
  tree,
  loadPriority = DEFAULT_LOAD_PRIORITY_STATE,
  gameStatus,
  hiddenAddonIds,
  namePreference,
  collapseBundles,
  onToggleCollapseBundles,
  query,
  onQueryChange,
  draftOverride,
  onDraftChange,
  busy,
  onSaveOrder,
  onResetOrder,
  onImportFromAddonlist,
  onSelect,
  onSelectAddon,
  onInspectBundle,
  onOpenInFileManager,
  onOpenContextMenu,
}: LoadPriorityPaneProps) {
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
    () => (isDirty ? computeRowRankDeltas(committedScopeRows, allScopeRows) : new Map<string, number>()),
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
      if (matchesBundleSearch(row.bundle, row.members, trimmedQuery, filterCtx)) {
        out.push({ row, scopeIndex });
      }
    });
    return out;
  }, [allScopeRows, isSearching, trimmedQuery, filterCtx]);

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

  const handleImport = useCallback(async () => {
    const ok = await onImportFromAddonlist();
    if (ok) {
      onDraftChange(null);
      setEditingRankKey(null);
    }
  }, [onImportFromAddonlist, onDraftChange]);

  const latestRef = useRef({
    busy,
    isSearching,
    allScopeRows,
    moveRowToIndex,
  });
  useEffect(() => {
    latestRef.current = { busy, isSearching, allScopeRows, moveRowToIndex };
  });

  const {
    activeDrag,
    hoveredTarget: dropTarget,
    ghostRef,
    startPointerDrag: startRowPointerDrag,
  } = usePointerDragSession<PriorityDragSource, PriorityDropTarget>({
    noDragSelector: INTERACTIVE_NO_DRAG_SELECTOR,
    canStart: () => !latestRef.current.busy && !latestRef.current.isSearching,
    resolveTarget: (clientX, clientY, _fallbackTarget, source) => {
      if (typeof document === 'undefined' || typeof document.elementFromPoint !== 'function') {
        return null;
      }
      const fromIndex = latestRef.current.allScopeRows.findIndex((r) => r.key === source.rowKey);
      if (fromIndex < 0) return null;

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
      const hoverIndex = Number.parseInt(rawIdx, 10);
      if (!Number.isFinite(hoverIndex) || hoverIndex < 0) return null;
      const rect = rowEl.getBoundingClientRect();
      const placement: 'before' | 'after' =
        clientY < rect.top + rect.height * 0.5 ? 'before' : 'after';
      return computeDropTarget(fromIndex, hoverIndex, placement);
    },
    areTargetsEqual: (a, b) =>
      a?.hoverIndex === b?.hoverIndex &&
      a?.placement === b?.placement &&
      a?.toIndex === b?.toIndex,
    onDrop: (source, target) => {
      if (!target || latestRef.current.busy || latestRef.current.isSearching) return;
      const fromIndex = latestRef.current.allScopeRows.findIndex((r) => r.key === source.rowKey);
      if (fromIndex < 0) return;
      latestRef.current.moveRowToIndex(fromIndex, target.toIndex);
    },
  });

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
      entries.push({
        id: 'inspect',
        label: t('common.inspect'),
        icon: <Eye size={15} />,
        onSelect: params.onInspect,
      });
      entries.push({ type: 'divider', id: 'div-inspect' });
    }

    entries.push(
      {
        id: 'move-top',
        label: t('priority.moveTop'),
        icon: <ArrowUpToLine size={15} />,
        disabled: busy || isFirst,
        onSelect: () => moveRowToIndex(params.scopeIndex, 0),
      },
      {
        id: 'move-up',
        label: t('priority.moveUp'),
        icon: <ArrowUp size={15} />,
        disabled: busy || isSearching || isFirst,
        onSelect: () => moveRowToIndex(params.scopeIndex, params.scopeIndex - 1),
      },
      {
        id: 'move-down',
        label: t('priority.moveDown'),
        icon: <ArrowDown size={15} />,
        disabled: busy || isSearching || isLast,
        onSelect: () => moveRowToIndex(params.scopeIndex, params.scopeIndex + 1),
      },
      {
        id: 'move-bottom',
        label: t('priority.moveBottom'),
        icon: <ArrowDownToLine size={15} />,
        disabled: busy || isLast,
        onSelect: () => moveRowToIndex(params.scopeIndex, lastIdx),
      },
    );

    if (params.folderBadge) {
      const folderId = params.folderBadge.id;
      entries.push({ type: 'divider', id: 'div-folder' });
      entries.push({
        id: 'open-folder',
        label: t('organize.openFolder', { name: params.folderBadge.name }),
        icon: <Folder size={15} />,
        onSelect: () => onSelect({ kind: 'folder', id: folderId }),
      });
    }

    if (!params.blurred && params.filePath) {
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
      header: `#${params.scopeIndex + 1} · ${params.displayName}`,
      entries,
    });
  };

  const gameRunningUnhooked =
    gameStatus !== undefined &&
    gameStatus.state !== 'stopped' &&
    gameStatus.state !== 'hook_ready';
  const gameHookReady = gameStatus?.state === 'hook_ready';
  const changedRowsCount = rankDeltas.size;

  const dragGhostPortal =
    activeDrag && typeof document !== 'undefined'
      ? createPortal(
          <div
            ref={ghostRef}
            className="l4a-drag-ghost"
            style={{
              transform: `translate3d(${activeDrag.initialX + 14}px, ${activeDrag.initialY + 14}px, 0)`,
            }}
          >
            <span className="l4a-drag-ghost-icon">
              {activeDrag.source.isBundle ? <Layers size={14} /> : <Package size={14} />}
            </span>
            <span className="md-mono" style={{ opacity: 0.78, flexShrink: 0 }}>
              #{activeDrag.source.initialRank}
            </span>
            <span className="l4a-drag-ghost-title l4a-truncate">{activeDrag.source.label}</span>
          </div>,
          document.body,
        )
      : null;

  return (
    <div className="l4a-organize-explorer l4a-priority-pane">
      {/* Header */}
      <div className="l4a-context-bar">
        <div className="l4a-context-bar-lead">
          <div className="l4a-context-bar-icon" aria-hidden="true">
            <ArrowUpDown size={18} />
          </div>
          <div style={{ minWidth: 0, flex: 1 }}>
            <div className="l4a-row-wrap" style={{ gap: 8 }}>
              <h2 className="md-title-medium">{t('priority.title')}</h2>
              <span
                className="md-pill"
                data-tone={
                  loadPriority.addonlistOutOfSync
                    ? 'error'
                    : loadPriority.customOrderActive
                      ? 'primary'
                      : 'surface'
                }
              >
                {loadPriority.addonlistOutOfSync
                  ? t('priority.statusOutOfSync')
                  : loadPriority.customOrderActive
                    ? t('priority.statusCustom')
                    : t('priority.statusDefault')}
              </span>
              {gameHookReady && (
                <span className="md-pill" data-tone="tertiary">
                  <Zap size={11} />
                  {t('priority.hotplugLiveBadge')}
                </span>
              )}
            </div>
            <p
              className="md-body-small"
              style={{ color: 'var(--md-sys-color-on-surface-variant)', margin: '2px 0 0' }}
            >
              {t('priority.subtitle')}
            </p>
          </div>
        </div>
      </div>

      {/* Contextual Status Banners */}
      {loadPriority.addonlistOutOfSync && !isDirty && (
        <div className="l4a-callout" data-tone="error">
          <AlertTriangle size={16} style={{ flexShrink: 0, marginTop: 2 }} />
          <div className="l4a-priority-callout-body">
            <span className="md-label-large">{t('priority.outOfSyncTitle')}</span>
            <span className="md-body-small">{t('priority.outOfSyncDesc')}</span>
            <div className="l4a-row-wrap" style={{ gap: 8, marginTop: 4 }}>
              <Button
                variant="filled"
                size="sm"
                disabled={busy}
                icon={<Check size={14} />}
                onClick={() => void handleReapplySaved()}
              >
                {t('priority.reapplySaved')}
              </Button>
              <Button
                variant="outlined"
                size="sm"
                disabled={busy || !loadPriority.addonlistFound}
                icon={<Download size={14} />}
                onClick={() => void handleImport()}
              >
                {t('priority.importAddonlist')}
              </Button>
            </div>
          </div>
        </div>
      )}

      {!loadPriority.addonlistFound && (
        <div className="l4a-callout">
          <Info size={16} style={{ flexShrink: 0, marginTop: 2 }} />
          <span className="md-body-small">{t('priority.addonlistMissingHint')}</span>
        </div>
      )}

      {gameRunningUnhooked && (
        <div className="l4a-callout">
          <Info size={16} style={{ flexShrink: 0, marginTop: 2 }} />
          <span className="md-body-small">
            {gameStatus.canAttachHook
              ? t('priority.gameRunningCanHookHint')
              : t('priority.gameRunningRestartHint')}
          </span>
        </div>
      )}

      {/* Toolbar */}
      <div className="l4a-organize-subtoolbar l4a-priority-toolbar">
        <SegmentedButton<PriorityScope>
          ariaLabel={t('common.scope')}
          value={scope}
          onChange={setScope}
          options={[
            { value: 'enabled', label: t('priority.scopeEnabled'), count: enabledRowsCount },
            { value: 'all', label: t('priority.scopeAll'), count: allRowsCount },
          ]}
        />

        <OrganizeSearchField
          value={query}
          placeholder={t('priority.searchPlaceholder')}
          onChange={onQueryChange}
        />

        {hasCollapsibleBundles && onToggleCollapseBundles && (
          <FilterChip
            label={t('library.collapseBundles')}
            selected={collapseBundles}
            icon={<Layers size={14} />}
            onClick={() => onToggleCollapseBundles(!collapseBundles)}
          />
        )}

        <div className="l4a-spacer" />

        {tree.roots.length > 0 && (
          <Button
            variant="tonal"
            size="sm"
            disabled={busy || allScopeRows.length < 2}
            icon={<FolderTree size={14} />}
            onClick={handleSortByFolders}
          >
            {t('priority.sortByFolders')}
          </Button>
        )}

        <Button
          variant="outlined"
          size="sm"
          disabled={busy || !loadPriority.addonlistFound}
          icon={<Download size={14} />}
          onClick={() => void handleImport()}
        >
          {t('priority.importAddonlist')}
        </Button>

        {loadPriority.customOrderActive && (
          <Button
            variant="text"
            size="sm"
            disabled={busy}
            icon={<RotateCcw size={14} />}
            onClick={() => void handleReset()}
          >
            {t('priority.resetDefault')}
          </Button>
        )}
      </div>

      {isSearching && displayedEntries.length > 0 && (
        <div
          className="md-body-small"
          style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
        >
          {t('priority.searchDragPausedHint')}
        </div>
      )}

      {/* Priority Rows */}
      {displayedEntries.length === 0 ? (
        <EmptyState
          icon={<ArrowUpDown size={26} />}
          title={
            isSearching
              ? t('common.noResults')
              : scope === 'enabled'
                ? t('priority.emptyEnabled')
                : t('common.empty')
          }
          description={
            !isSearching && scope === 'enabled' && allRowsCount > 0
              ? t('priority.emptyEnabledDesc')
              : undefined
          }
          action={
            !isSearching && scope === 'enabled' && allRowsCount > 0 ? (
              <Button variant="tonal" onClick={() => setScope('all')}>
                {t('priority.scopeAll')}
              </Button>
            ) : undefined
          }
        />
      ) : (
        <div
          ref={listRef}
          className="l4a-priority-list"
          role="list"
          aria-label={t('priority.title')}
        >
          {displayedEntries.map(({ row, scopeIndex }) => {
            const rank = scopeIndex + 1;
            const lastIdx = allScopeRows.length - 1;
            const isFirst = scopeIndex <= 0;
            const isLast = scopeIndex >= lastIdx;
            const delta = rankDeltas.get(row.key) ?? 0;
            const isBeingDragged = activeDrag?.source.rowKey === row.key;
            const dropState =
              dropTarget?.hoverIndex === scopeIndex ? dropTarget.placement : 'none';
            const isInGameUnchecked =
              row.kind === 'bundle'
                ? row.members.some((m) => addonlistDisabledSet.has(m.id))
                : addonlistDisabledSet.has(row.addon.id);
            const isEditingRank = editingRankKey === row.key;

            const rowInfo = (() => {
              if (row.kind === 'bundle') {
                const allMembers = row.memberIds
                  .map((id) => addonsById.get(id))
                  .filter((a): a is AddonSummary => Boolean(a));
                const summary = summarizeBundle(allMembers);
                const pres = resolveBundlePresentation(
                  row.bundle,
                  row.members,
                  allMembers,
                  filterCtx,
                  t,
                );
                return {
                  pres,
                  onInspect: () => onInspectBundle(row.bundle.id),
                  folderBadge: getFolderBadgeFromTree(
                    tree,
                    tree.bundleToFolderId.get(row.bundle.id),
                  ),
                  filePath: summary.firstPath ?? null,
                  showRawFileName: false,
                  primaryDir: summary.primaryDir,
                  sizeBytes: summary.totalSize,
                };
              }
              const { addon } = row;
              const pres = resolveAddonPresentation(addon, namePreference, filterCtx, t);
              return {
                pres,
                onInspect: () => onSelectAddon(addon),
                folderBadge: getFolderBadgeFromTree(tree, tree.cohesiveAddonFolder.get(addon.id)),
                filePath: addon.currentPath ?? null,
                showRawFileName:
                  Boolean(addon.currentFileName) &&
                  !pres.blurWholeCard &&
                  !pres.cardFilter.redactTitle &&
                  !pres.cardFilter.redactMeta,
                primaryDir: addon.primaryDir,
                sizeBytes: addon.fileSize,
              };
            })();
            const { pres, onInspect, folderBadge, filePath, showRawFileName, primaryDir, sizeBytes } =
              rowInfo;

            return (
              <div
                key={row.key}
                role="listitem"
                className="l4a-list-row l4a-priority-row"
                data-priority-row-index={scopeIndex}
                data-priority-drop={dropState}
                data-dragging={isBeingDragged ? 'true' : 'false'}
                data-muted={!row.anyEnabled ? 'true' : 'false'}
                data-blur-card={pres.blurWholeCard ? 'true' : 'false'}
                data-pending-eval={pres.pendingEvaluation ? 'true' : undefined}
                data-changed={delta !== 0 ? 'true' : 'false'}
                onPointerDown={(e) =>
                  startRowPointerDrag(e, {
                    rowKey: row.key,
                    initialRank: rank,
                    label: pres.safeLabel,
                    isBundle: row.kind === 'bundle',
                  })
                }
                onContextMenu={(e) =>
                  openRowContextMenu(e, {
                    scopeIndex,
                    displayName: pres.safeLabel,
                    blurred: pres.blurWholeCard,
                    folderBadge,
                    filePath,
                    onInspect,
                  })
                }
              >
                <FilterCardOverlay state={pres.overlayState} onReveal={pres.onReveal} />

                <div
                  className="l4a-blur-row-inner l4a-priority-row-inner"
                  inert={pres.blurWholeCard || undefined}
                  aria-hidden={pres.blurWholeCard || undefined}
                >
                  {/* Drag Grip */}
                  <button
                    type="button"
                    className="l4a-priority-drag-handle"
                    disabled={busy || isSearching || allScopeRows.length < 2}
                    aria-label={t('priority.dragToReorder')}
                    data-tooltip={
                      isSearching ? t('priority.searchDragPausedHint') : t('priority.dragToReorder')
                    }
                    tabIndex={-1}
                  >
                    <GripVertical size={15} />
                  </button>

                  {/* Rank Badge / Inline Jump Input */}
                  {isEditingRank ? (
                    <input
                      type="text"
                      inputMode="numeric"
                      className="l4a-priority-rank-input md-mono"
                      aria-label={t('priority.jumpToRank')}
                      data-no-drag="true"
                      autoFocus
                      value={editingRankValue}
                      onFocus={(e) => e.currentTarget.select()}
                      onChange={(e) => setEditingRankValue(e.target.value.replace(/[^\d]/g, ''))}
                      onBlur={() => commitRankJump(scopeIndex)}
                      onKeyDown={(e) => handleRankInputKeyDown(e, scopeIndex)}
                    />
                  ) : (
                    <button
                      type="button"
                      className="l4a-priority-rank-btn md-mono"
                      data-top={rank === 1 ? 'true' : 'false'}
                      data-no-drag="true"
                      disabled={busy || allScopeRows.length < 2}
                      data-tooltip={t('priority.clickRankToJump')}
                      aria-label={t('priority.rankLabel', { rank })}
                      onClick={(e) => {
                        e.stopPropagation();
                        rankJumpCancelledRef.current = false;
                        setEditingRankKey(row.key);
                        setEditingRankValue(String(rank));
                      }}
                    >
                      #{rank}
                    </button>
                  )}

                  {/* Cover */}
                  <div className="l4a-picker-thumb">
                    <AddonCover
                      compact
                      src={pres.cover.src}
                      fallbackSrc={pres.cover.fallbackSrc}
                      title={pres.displayName}
                      category={pres.cover.category}
                      filterMode={pres.cover.filterMode}
                      evaluation={pres.cover.evaluation}
                    />
                  </div>

                  {/* Main Title & Meta */}
                  <button
                    type="button"
                    className="l4a-card-trigger l4a-list-main"
                    onClick={onInspect}
                  >
                    <div className="l4a-row-wrap" style={{ gap: 6 }}>
                      <span className="md-title-small l4a-truncate">{pres.displayName}</span>
                      <FilterFailureBadge state={pres.failureState} />
                      {delta !== 0 && (
                        <span
                          className="md-pill md-mono"
                          data-tone={delta > 0 ? 'primary' : 'tertiary'}
                        >
                          {delta > 0 ? `↑${delta}` : `↓${Math.abs(delta)}`}
                        </span>
                      )}
                      {row.kind === 'bundle' && (
                        <span className="md-pill" data-tone="secondary">
                          <Layers size={11} />
                          {t('library.bundleParts', { count: row.totalCount })}
                        </span>
                      )}
                      {!row.anyEnabled && (
                        <span className="md-pill" data-tone="surface">
                          {t('common.disabled')}
                        </span>
                      )}
                      {isInGameUnchecked && (
                        <span
                          className="md-pill"
                          data-tone="tertiary"
                          data-tooltip={t('priority.inGameUncheckedHint')}
                        >
                          <AlertTriangle size={11} />
                          {t('priority.inGameUnchecked')}
                        </span>
                      )}
                    </div>
                    <div className="l4a-addon-meta">
                      <span>{formatBytes(sizeBytes)}</span>
                      {primaryDir && (
                        <>
                          <span>·</span>
                          <span style={{ display: 'inline-flex', alignItems: 'center', gap: 3 }}>
                            {primaryDir === 'loading' ? (
                              <Folder size={11} />
                            ) : (
                              <Store size={11} />
                            )}
                            {primaryDir === 'loading'
                              ? t('library.loadingDir')
                              : t('library.workshopDir')}
                          </span>
                        </>
                      )}
                      {row.kind === 'addon' && showRawFileName && row.addon.currentFileName && (
                        <>
                          <span>·</span>
                          <span className="md-mono l4a-truncate">{row.addon.currentFileName}</span>
                        </>
                      )}
                    </div>
                  </button>

                  {/* Trailing Folder Badge + Quick Move Controls */}
                  <div className="l4a-list-trailing l4a-priority-trailing" data-no-drag="true">
                    {folderBadge && (
                      <span className="l4a-priority-folder-slot">
                        <FolderBadgeChip
                          badge={folderBadge}
                          tooltip={t('organize.openFolder', { name: folderBadge.pathLabel })}
                          onClick={() => onSelect({ kind: 'folder', id: folderBadge.id })}
                        />
                      </span>
                    )}
                    <div className="l4a-priority-quick-actions">
                      <IconButton
                        size="sm"
                        label={t('priority.moveTop')}
                        disabled={busy || isFirst}
                        onClick={() => moveRowToIndex(scopeIndex, 0)}
                      >
                        <ArrowUpToLine size={14} />
                      </IconButton>
                      <IconButton
                        size="sm"
                        label={t('priority.moveUp')}
                        disabled={busy || isSearching || isFirst}
                        onClick={() => moveRowToIndex(scopeIndex, scopeIndex - 1)}
                      >
                        <ArrowUp size={14} />
                      </IconButton>
                      <IconButton
                        size="sm"
                        label={t('priority.moveDown')}
                        disabled={busy || isSearching || isLast}
                        onClick={() => moveRowToIndex(scopeIndex, scopeIndex + 1)}
                      >
                        <ArrowDown size={14} />
                      </IconButton>
                      <IconButton
                        size="sm"
                        label={t('priority.moveBottom')}
                        disabled={busy || isLast}
                        onClick={() => moveRowToIndex(scopeIndex, lastIdx)}
                      >
                        <ArrowDownToLine size={14} />
                      </IconButton>
                    </div>
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      )}

      {/* Sticky Floating Save Bar */}
      {isDirty && (
        <div className="l4a-settings-save-bar l4a-priority-save-bar" role="region" aria-live="polite">
          <div className="l4a-priority-save-meta">
            <span className="md-label-large">
              {changedRowsCount > 0
                ? t('priority.unsavedChangesCount', { count: changedRowsCount })
                : t('priority.unsavedChanges')}
            </span>
            {gameHookReady && (
              <span
                className="md-body-small"
                style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
              >
                {t('priority.saveApplyLiveHint')}
              </span>
            )}
          </div>
          <div className="l4a-row-wrap" style={{ gap: 8 }}>
            <Button
              variant="text"
              size="sm"
              disabled={busy}
              icon={<Undo2 size={14} />}
              onClick={() => {
                onDraftChange(null);
                setEditingRankKey(null);
              }}
            >
              {t('common.discard')}
            </Button>
            <Button
              variant="filled"
              size="sm"
              disabled={busy}
              icon={<Check size={14} />}
              onClick={() => void handleSave()}
            >
              {t('priority.saveAndApply')}
            </Button>
          </div>
        </div>
      )}

      {dragGhostPortal}
    </div>
  );
}
