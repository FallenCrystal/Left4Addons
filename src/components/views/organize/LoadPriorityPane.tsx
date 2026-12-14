import { useTranslation } from 'react-i18next';
import { ArrowUpDown, Check, Layers, Package, Undo2, Zap } from 'lucide-react';
import type {
  AddonNamePreference,
  AddonSummary,
  BundleRecord,
  GameInstanceStatus,
  LoadPriorityState,
} from '../../../api/ipc';
import { Button, EmptyState, type ContextMenuState } from '../../m3/primitives';
import { DragGhostPortal } from './DragGhostPortal';
import { DEFAULT_LOAD_PRIORITY_STATE } from './priorityHelpers';
import { PriorityRow } from './PriorityRow';
import { PriorityToolbar } from './PriorityToolbar';
import type { FolderTreeIndex, OrganizeSelection } from './treeHelpers';
import { usePriorityOrdering } from './usePriorityOrdering';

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
  onSelect: (next: OrganizeSelection) => void;
  onSelectAddon: (addon: AddonSummary) => void;
  onInspectBundle: (bundleId: string) => void;
  onOpenInFileManager: (path: string) => void;
  onOpenContextMenu: (menu: ContextMenuState) => void;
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
  onSelect,
  onSelectAddon,
  onInspectBundle,
  onOpenInFileManager,
  onOpenContextMenu,
}: LoadPriorityPaneProps) {
  const { t } = useTranslation();
  const { listRef, ghostRef, ...state } = usePriorityOrdering({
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
  });

  const gameHookReady = gameStatus?.state === 'hook_ready';
  const changedRowsCount = state.rankDeltas.size;

  return (
    <div className="l4a-organize-explorer l4a-priority-pane">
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
                data-tooltip={
                  loadPriority.addonlistOutOfSync ? t('priority.outOfSyncDesc') : undefined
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

      <PriorityToolbar
        scope={state.scope}
        onScopeChange={state.setScope}
        disabledRowsCount={state.disabledRowsCount}
        query={query}
        onQueryChange={onQueryChange}
        hasCollapsibleBundles={state.hasCollapsibleBundles}
        collapseBundles={collapseBundles}
        onToggleCollapseBundles={onToggleCollapseBundles}
        showReapplySaved={loadPriority.addonlistOutOfSync && !state.isDirty}
        onReapplySaved={() => void state.handleReapplySaved()}
        hasFolderRoots={tree.roots.length > 0}
        canSortByFolders={state.allScopeRows.length >= 2}
        onSortByFolders={state.handleSortByFolders}
        customOrderActive={loadPriority.customOrderActive}
        onReset={() => void state.handleReset()}
        busy={busy}
      />

      {state.displayedEntries.length === 0 ? (
        <EmptyState
          icon={<ArrowUpDown size={26} />}
          title={
            state.isSearching
              ? t('common.noResults')
              : state.scope === 'enabled'
                ? t('priority.emptyEnabled')
                : t('common.empty')
          }
          description={
            !state.isSearching && state.scope === 'enabled' && state.allRowsCount > 0
              ? t('priority.emptyEnabledDesc')
              : undefined
          }
          action={
            !state.isSearching && state.scope === 'enabled' && state.allRowsCount > 0 ? (
              <Button variant="tonal" onClick={() => state.setScope('all')}>
                {t('priority.showDisabled')}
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
          {state.displayedEntries.map(({ row, scopeIndex }, displayIndex) => {
            const prevVisibleScopeIndex =
              displayIndex > 0 ? state.displayedEntries[displayIndex - 1].scopeIndex : null;
            const nextVisibleScopeIndex =
              displayIndex < state.displayedEntries.length - 1
                ? state.displayedEntries[displayIndex + 1].scopeIndex
                : null;
            const isInGameUnchecked =
              row.kind === 'bundle'
                ? row.members.some((m) => state.addonlistDisabledSet.has(m.id))
                : state.addonlistDisabledSet.has(row.addon.id);

            return (
              <PriorityRow
                key={row.key}
                row={row}
                scopeIndex={scopeIndex}
                allScopeCount={state.allScopeRows.length}
                displayedCount={state.displayedEntries.length}
                prevVisibleScopeIndex={prevVisibleScopeIndex}
                nextVisibleScopeIndex={nextVisibleScopeIndex}
                delta={state.rankDeltas.get(row.key) ?? 0}
                isBeingDragged={state.activeDrag?.source.rowKey === row.key}
                dropState={
                  state.dropTarget?.hoverIndex === scopeIndex ? state.dropTarget.placement : 'none'
                }
                isInGameUnchecked={isInGameUnchecked}
                isEditingRank={state.editingRankKey === row.key}
                editingRankValue={state.editingRankValue}
                addonsById={addonsById}
                tree={tree}
                namePreference={namePreference}
                busy={busy}
                onStartPointerDrag={state.startRowPointerDrag}
                onOpenContextMenu={state.openRowContextMenu}
                onStartRankEdit={state.startRankEdit}
                onEditingRankValueChange={state.setEditingRankValue}
                onCommitRankJump={state.commitRankJump}
                onRankInputKeyDown={state.handleRankInputKeyDown}
                onMoveRowToIndex={state.moveRowToIndex}
                onSelectFolder={(folderId) => onSelect({ kind: 'folder', id: folderId })}
                onSelectAddon={onSelectAddon}
                onInspectBundle={onInspectBundle}
              />
            );
          })}
        </div>
      )}

      {state.isDirty && (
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
              onClick={state.discardDraft}
            >
              {t('common.discard')}
            </Button>
            <Button
              variant="filled"
              size="sm"
              disabled={busy}
              icon={<Check size={14} />}
              onClick={() => void state.handleSave()}
            >
              {t('priority.saveAndApply')}
            </Button>
          </div>
        </div>
      )}

      {state.activeDrag && (
        <DragGhostPortal
          initialX={state.activeDrag.initialX}
          initialY={state.activeDrag.initialY}
          ghostRef={ghostRef}
          icon={state.activeDrag.source.isBundle ? <Layers size={14} /> : <Package size={14} />}
          rank={state.activeDrag.source.initialRank}
          title={state.activeDrag.source.label}
        />
      )}
    </div>
  );
}
