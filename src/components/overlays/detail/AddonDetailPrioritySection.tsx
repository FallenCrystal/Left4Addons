import { useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { ArrowDown, ArrowUp, ArrowUpDown, ArrowUpToLine } from 'lucide-react';
import type { AddonSummary, LoadPriorityState } from '../../../api/ipc';
import type { ContentFilterContextValue } from '../../../state/ContentFilterContext';
import { resolveLibraryAddonCardFilter } from '../../../utils/contentFilter';
import { Button } from '../../m3/primitives';
import {
  boostAddonIdsToTop,
  buildPriorityDisplayRows,
  buildPriorityRankMaps,
  reorderPriorityRow,
  resolveEffectiveLoadOrder,
} from '../../views/organize/priorityHelpers';

export interface AddonDetailPrioritySectionProps {
  addon: AddonSummary;
  addons: AddonSummary[];
  addonsById: ReadonlyMap<string, AddonSummary>;
  loadPriority?: LoadPriorityState;
  filterCtx: ContentFilterContextValue;
  busy: boolean;
  onClose: () => void;
  onSaveLoadOrder?: (addonIds: string[]) => Promise<boolean>;
  onOpenLoadPriority?: () => void;
}

export function AddonDetailPrioritySection({
  addon,
  addons,
  addonsById,
  loadPriority,
  filterCtx,
  busy,
  onClose,
  onSaveLoadOrder,
  onOpenLoadPriority,
}: AddonDetailPrioritySectionProps) {
  const { t } = useTranslation();

  const hiddenAddonIds = useMemo(() => {
    const hidden = new Set<string>();
    if (!filterCtx.filterConfig.enabled || !filterCtx.filterConfig.applyToLibrary) {
      return hidden;
    }
    for (const a of addons) {
      if (a.id !== addon.id && resolveLibraryAddonCardFilter(a, filterCtx).hiddenCard) {
        hidden.add(a.id);
      }
    }
    return hidden;
  }, [addons, addon.id, filterCtx]);

  const effectiveLoadOrder = useMemo(
    () => resolveEffectiveLoadOrder(addons, loadPriority),
    [addons, loadPriority],
  );

  const priorityRankMaps = useMemo(
    () => buildPriorityRankMaps(effectiveLoadOrder, addonsById, hiddenAddonIds),
    [effectiveLoadOrder, addonsById, hiddenAddonIds],
  );

  const activeRank = addon.enabled
    ? priorityRankMaps.enabledRankById.get(addon.id)
    : priorityRankMaps.allRankById.get(addon.id);
  const scopeTotal = addon.enabled ? priorityRankMaps.enabledCount : priorityRankMaps.totalCount;

  const scope = addon.enabled ? 'enabled' : 'all';
  const scopeRows = onSaveLoadOrder
    ? buildPriorityDisplayRows({
        orderedAddonIds: effectiveLoadOrder,
        addonsById,
        bundles: [],
        collapseBundles: false,
        scope,
        hiddenAddonIds,
      })
    : [];
  const rowIdx = scopeRows.findIndex((r) => r.memberIds.includes(addon.id));
  const showReorderButtons = onSaveLoadOrder && rowIdx >= 0 && scopeRows.length >= 2;
  const isFirst = rowIdx === 0;
  const isLast = rowIdx === scopeRows.length - 1;

  return (
    <div className="l4a-detail-priority-section">
      <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
        <div className="l4a-row-wrap" style={{ gap: 6 }}>
          <span
            className="md-label-medium"
            style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
          >
            {t('priority.detailTitle')}
          </span>
          {activeRank && (
            <span
              className="md-pill md-mono"
              data-tone={addon.enabled && activeRank === 1 ? 'primary' : 'secondary'}
            >
              #{activeRank} / {scopeTotal}
            </span>
          )}
          {loadPriority?.customOrderActive && (
            <span className="md-pill" data-tone="surface">
              {t('priority.statusCustom')}
            </span>
          )}
        </div>
        {onOpenLoadPriority && (
          <Button
            variant="text"
            size="sm"
            icon={<ArrowUpDown size={13} />}
            onClick={() => {
              onClose();
              onOpenLoadPriority();
            }}
          >
            {t('priority.manageInOrganize')}
          </Button>
        )}
      </div>

      {showReorderButtons && (
        <div className="l4a-row-wrap" style={{ gap: 6 }}>
          <Button
            variant="tonal"
            size="sm"
            disabled={busy || isFirst}
            icon={<ArrowUpToLine size={13} />}
            onClick={() => {
              void onSaveLoadOrder(boostAddonIdsToTop(effectiveLoadOrder, [addon.id]));
            }}
          >
            {t('priority.moveTop')}
          </Button>
          <Button
            variant="outlined"
            size="sm"
            disabled={busy || isFirst}
            icon={<ArrowUp size={13} />}
            onClick={() => {
              void onSaveLoadOrder(
                reorderPriorityRow(effectiveLoadOrder, scopeRows, rowIdx, rowIdx - 1),
              );
            }}
          >
            {t('priority.moveUp')}
          </Button>
          <Button
            variant="outlined"
            size="sm"
            disabled={busy || isLast}
            icon={<ArrowDown size={13} />}
            onClick={() => {
              void onSaveLoadOrder(
                reorderPriorityRow(effectiveLoadOrder, scopeRows, rowIdx, rowIdx + 1),
              );
            }}
          >
            {t('priority.moveDown')}
          </Button>
        </div>
      )}
    </div>
  );
}
