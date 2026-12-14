import type {
  KeyboardEvent as ReactKeyboardEvent,
  MouseEvent as ReactMouseEvent,
  PointerEvent as ReactPointerEvent,
} from 'react';
import { useTranslation } from 'react-i18next';
import {
  AlertTriangle,
  ArrowDown,
  ArrowDownToLine,
  ArrowUp,
  ArrowUpToLine,
  Folder,
  GripVertical,
  Layers,
  Store,
} from 'lucide-react';
import type { AddonNamePreference, AddonSummary } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import { formatBytes } from '../../../utils/format';
import { AddonCover } from '../../m3/AddonCover';
import { FilterCardOverlay, FilterFailureBadge } from '../../m3/ContentFilterIndicators';
import { IconButton } from '../../m3/primitives';
import { summarizeBundle } from '../library/helpers';
import { resolveAddonPresentation, resolveBundlePresentation } from './helpers';
import { FolderBadgeChip } from './OrganizeShared';
import type { PriorityDisplayRow } from './priorityHelpers';
import {
  getFolderBadgeFromTree,
  type FolderBadgeInfo,
  type FolderTreeIndex,
} from './treeHelpers';
import type { PriorityDragSource } from './usePriorityOrdering';

export function PriorityRow({
  row,
  scopeIndex,
  allScopeCount,
  displayedCount,
  prevVisibleScopeIndex,
  nextVisibleScopeIndex,
  delta,
  isBeingDragged,
  dropState,
  isInGameUnchecked,
  isEditingRank,
  editingRankValue,
  addonsById,
  tree,
  namePreference,
  busy,
  onStartPointerDrag,
  onOpenContextMenu,
  onStartRankEdit,
  onEditingRankValueChange,
  onCommitRankJump,
  onRankInputKeyDown,
  onMoveRowToIndex,
  onSelectFolder,
  onSelectAddon,
  onInspectBundle,
}: {
  row: PriorityDisplayRow;
  scopeIndex: number;
  allScopeCount: number;
  displayedCount: number;
  prevVisibleScopeIndex: number | null;
  nextVisibleScopeIndex: number | null;
  delta: number;
  isBeingDragged: boolean;
  dropState: 'before' | 'after' | 'none';
  isInGameUnchecked: boolean;
  isEditingRank: boolean;
  editingRankValue: string;
  addonsById: ReadonlyMap<string, AddonSummary>;
  tree: FolderTreeIndex;
  namePreference: AddonNamePreference;
  busy: boolean;
  onStartPointerDrag: (e: ReactPointerEvent<HTMLElement>, source: PriorityDragSource) => void;
  onOpenContextMenu: (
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
  ) => void;
  onStartRankEdit: (rowKey: string, rank: number) => void;
  onEditingRankValueChange: (val: string) => void;
  onCommitRankJump: (scopeIndex: number) => void;
  onRankInputKeyDown: (e: ReactKeyboardEvent<HTMLInputElement>, scopeIndex: number) => void;
  onMoveRowToIndex: (fromIndex: number, toIndex: number) => void;
  onSelectFolder: (folderId: string) => void;
  onSelectAddon: (addon: AddonSummary) => void;
  onInspectBundle: (bundleId: string) => void;
}) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();

  const rank = scopeIndex + 1;
  const lastIdx = allScopeCount - 1;
  const isFirst = scopeIndex <= 0;
  const isLast = scopeIndex >= lastIdx;

  const rowInfo = (() => {
    if (row.kind === 'bundle') {
      const allMembers = row.memberIds
        .map((id) => addonsById.get(id))
        .filter((a): a is AddonSummary => Boolean(a));
      const summary = summarizeBundle(allMembers);
      const pres = resolveBundlePresentation(row.bundle, row.members, allMembers, filterCtx, t);
      return {
        pres,
        onInspect: () => onInspectBundle(row.bundle.id),
        folderBadge: getFolderBadgeFromTree(tree, tree.bundleToFolderId.get(row.bundle.id)),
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

  const { pres, onInspect, folderBadge, filePath, showRawFileName, primaryDir, sizeBytes } = rowInfo;

  return (
    <div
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
        onStartPointerDrag(e, {
          rowKey: row.key,
          initialRank: rank,
          label: pres.safeLabel,
          isBundle: row.kind === 'bundle',
        })
      }
      onContextMenu={(e) =>
        onOpenContextMenu(e, {
          scopeIndex,
          prevVisibleScopeIndex,
          nextVisibleScopeIndex,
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
        <button
          type="button"
          className="l4a-priority-drag-handle"
          disabled={busy || displayedCount < 2}
          aria-label={t('priority.dragToReorder')}
          data-tooltip={t('priority.dragToReorder')}
          tabIndex={-1}
        >
          <GripVertical size={15} />
        </button>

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
            onChange={(e) => onEditingRankValueChange(e.target.value.replace(/[^\d]/g, ''))}
            onBlur={() => onCommitRankJump(scopeIndex)}
            onKeyDown={(e) => onRankInputKeyDown(e, scopeIndex)}
          />
        ) : (
          <button
            type="button"
            className="l4a-priority-rank-btn md-mono"
            data-top={rank === 1 ? 'true' : 'false'}
            data-no-drag="true"
            disabled={busy || allScopeCount < 2}
            data-tooltip={t('priority.clickRankToJump')}
            aria-label={t('priority.rankLabel', { rank })}
            onClick={(e) => {
              e.stopPropagation();
              onStartRankEdit(row.key, rank);
            }}
          >
            #{rank}
          </button>
        )}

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

        <button type="button" className="l4a-card-trigger l4a-list-main" onClick={onInspect}>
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
                  {primaryDir === 'loading' ? <Folder size={11} /> : <Store size={11} />}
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

        <div className="l4a-list-trailing l4a-priority-trailing" data-no-drag="true">
          {folderBadge && (
            <span className="l4a-priority-folder-slot">
              <FolderBadgeChip
                badge={folderBadge}
                tooltip={t('organize.openFolder', { name: folderBadge.pathLabel })}
                onClick={() => onSelectFolder(folderBadge.id)}
              />
            </span>
          )}
          <div className="l4a-priority-quick-actions">
            <IconButton
              size="sm"
              label={t('priority.moveTop')}
              disabled={busy || isFirst}
              onClick={() => onMoveRowToIndex(scopeIndex, 0)}
            >
              <ArrowUpToLine size={14} />
            </IconButton>
            <IconButton
              size="sm"
              label={t('priority.moveAbovePrevious')}
              disabled={busy || prevVisibleScopeIndex === null}
              onClick={() => {
                if (prevVisibleScopeIndex !== null) {
                  onMoveRowToIndex(scopeIndex, prevVisibleScopeIndex);
                }
              }}
            >
              <ArrowUp size={14} />
            </IconButton>
            <IconButton
              size="sm"
              label={t('priority.moveBelowNext')}
              disabled={busy || nextVisibleScopeIndex === null}
              onClick={() => {
                if (nextVisibleScopeIndex !== null) {
                  onMoveRowToIndex(scopeIndex, nextVisibleScopeIndex);
                }
              }}
            >
              <ArrowDown size={14} />
            </IconButton>
            <IconButton
              size="sm"
              label={t('priority.moveBottom')}
              disabled={busy || isLast}
              onClick={() => onMoveRowToIndex(scopeIndex, lastIdx)}
            >
              <ArrowDownToLine size={14} />
            </IconButton>
          </div>
        </div>
      </div>
    </div>
  );
}
