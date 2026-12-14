import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { ArrowUpCircle, BookmarkCheck, BookmarkPlus, Download, Users, X } from 'lucide-react';
import type { AddonSummary, WorkshopItemRecord } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import type { LiveDownloadState } from '../../../state/useAppController';
import {
  formatDiagnosticVerdictBadge,
  formatRedactedAddonLabel,
  getCardSearchRedaction,
  isAddonTitleRedacted,
  resolveWorkshopCardFilter,
  resolveWorkshopVerdict,
  workshopFilterKey,
  type CardFilterState,
} from '../../../utils/contentFilter';
import { formatBytes, formatCompactNumber } from '../../../utils/format';
import { AddonCover } from '../../m3/AddonCover';
import {
  FilterableItemFrame,
  FilterFailureBadge,
  RevealedDescription,
} from '../../m3/ContentFilterIndicators';
import { Button, LinearProgress } from '../../m3/primitives';

export interface WorkshopPrimaryActionProps {
  item: WorkshopItemRecord;
  local?: AddonSummary;
  dl?: LiveDownloadState;
  isTracked: boolean;
  isTracking: boolean;
  busy: boolean;
  showingFilteredCards: boolean;
  cardFilter?: CardFilterState;
  stopProp?: boolean;
  onDownload: (workshopId: string, title?: string) => void;
  onUpdate: (workshopId: string, title?: string) => void;
  onCancelDownload: (workshopId: string) => void;
  onTrackCollection: (collectionId: string) => void;
}

export function WorkshopPrimaryAction({
  item,
  local,
  dl,
  isTracked,
  isTracking,
  busy,
  showingFilteredCards,
  cardFilter,
  stopProp = false,
  onDownload,
  onUpdate,
  onCancelDownload,
  onTrackCollection,
}: WorkshopPrimaryActionProps) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();

  const itemCardFilter =
    cardFilter ??
    resolveWorkshopCardFilter(item, filterCtx, { forceShowHiddenCards: showingFilteredCards });
  const shouldOmitTaskTitle =
    (local ? isAddonTitleRedacted(local, filterCtx) : false) ||
    Boolean(getCardSearchRedaction(itemCardFilter).redactTitle);
  const safeTaskTitle = shouldOmitTaskTitle ? undefined : item.title;

  let spec: {
    variant: 'text' | 'tonal' | 'outlined' | 'filled';
    disabled?: boolean;
    icon?: ReactNode;
    label: string;
    onClick?: () => void;
  };

  if (item.fileType === 'collection') {
    spec = {
      variant: isTracked ? 'text' : 'tonal',
      disabled: isTracked || busy || isTracking,
      icon: isTracked ? <BookmarkCheck size={14} /> : <BookmarkPlus size={14} />,
      label: isTracked ? t('workshop.tracked') : t('workshop.directTrack'),
      onClick: () => onTrackCollection(item.workshopId),
    };
  } else if (dl) {
    spec = {
      variant: 'outlined',
      disabled: dl.cancelling,
      icon: <X size={14} />,
      label: dl.cancelling ? t('common.cancelling') : `${dl.percent}%`,
      onClick: () => onCancelDownload(item.workshopId),
    };
  } else if (item.status === 'removed' || item.status === 'private_or_unavailable') {
    spec = { variant: 'text', disabled: true, label: t(`workshop.status.${item.status}`) };
  } else if (local?.installState === 'installed' && local.updateAvailable) {
    spec = {
      variant: 'filled',
      icon: <ArrowUpCircle size={14} />,
      label: t('common.update'),
      onClick: () => onUpdate(item.workshopId, safeTaskTitle),
    };
  } else if (local?.installState === 'installed') {
    spec = {
      variant: 'text',
      disabled: true,
      icon: <Download size={14} />,
      label: t('workshop.status.installed'),
    };
  } else {
    spec = {
      variant: 'tonal',
      icon: <Download size={14} />,
      label: t('common.download'),
      onClick: () => onDownload(item.workshopId, safeTaskTitle),
    };
  }

  return (
    <Button
      variant={spec.variant}
      size="sm"
      disabled={spec.disabled}
      icon={spec.icon}
      onClick={
        spec.onClick
          ? (e) => {
              if (stopProp) e.stopPropagation();
              spec.onClick?.();
            }
          : undefined
      }
    >
      {spec.label}
    </Button>
  );
}

export interface WorkshopCardProps {
  item: WorkshopItemRecord;
  local?: AddonSummary;
  dl?: LiveDownloadState;
  isTracked: boolean;
  isTracking: boolean;
  busy: boolean;
  showingFilteredCards: boolean;
  onSelect: (item: WorkshopItemRecord) => void;
  onDownload: (workshopId: string, title?: string) => void;
  onUpdate: (workshopId: string, title?: string) => void;
  onCancelDownload: (workshopId: string) => void;
  onTrackCollection: (collectionId: string) => void;
}

export function WorkshopCard({
  item,
  local,
  dl,
  isTracked,
  isTracking,
  busy,
  showingFilteredCards,
  onSelect,
  onDownload,
  onUpdate,
  onCancelDownload,
  onTrackCollection,
}: WorkshopCardProps) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const cardKey = workshopFilterKey(item.workshopId);
  const verdict = resolveWorkshopVerdict(item, filterCtx);
  const cardFilter = resolveWorkshopCardFilter(item, filterCtx, {
    forceShowHiddenCards: showingFilteredCards,
  });
  const displayTitle = cardFilter.redactTitle
    ? formatRedactedAddonLabel(item.workshopId, t, cardFilter.failureDisplay)
    : item.title;

  return (
    <FilterableItemFrame
      className="md-card"
      clickable
      state={cardFilter}
      onReveal={() => filterCtx.revealCard(cardKey)}
    >
      <div className="l4a-addon-cover-wrap">
        <div
          className="l4a-card-trigger"
          style={{ height: '100%' }}
          onClick={() => onSelect(item)}
        >
          <AddonCover
            src={item.previewUrl}
            title={displayTitle}
            category={item.tags[0]}
            filterMode={cardFilter.coverMode}
            evaluation={cardFilter}
          />
        </div>
        <div className="l4a-cover-overlay-top">
          <span className="md-pill" data-tone="surface">
            {t(`workshop.type.${item.fileType}`)}
          </span>
          <div className="l4a-status-pills">
            <FilterFailureBadge state={cardFilter} />
            {cardFilter.showDiagnosticBadge && verdict && (
              <span className="md-pill" data-tone="tertiary">
                {formatDiagnosticVerdictBadge(verdict, cardFilter, {
                  imageTag: t('filter.modImageShort'),
                  textTag: t('filter.modTextShort'),
                })}
              </span>
            )}
            {isTracked && (
              <span className="md-pill" data-tone="primary">
                {t('workshop.tracked')}
              </span>
            )}
            {local?.installState === 'installed' && (
              <span className="md-pill" data-tone="primary">
                {t('workshop.status.installed')}
              </span>
            )}
            {local && local.installState !== 'installed' && (
              <span className="md-pill" data-tone="secondary">
                {t('workshop.status.known')}
              </span>
            )}
            {(item.status === 'removed' || item.status === 'private_or_unavailable') && (
              <span className="md-pill" data-tone="error">
                {t(`workshop.status.${item.status}`)}
              </span>
            )}
          </div>
        </div>
      </div>

      {dl && (
        <LinearProgress
          value={dl.percent}
          indeterminate={dl.cancelling || dl.percent === 0}
          label={displayTitle}
        />
      )}

      <div className="l4a-addon-card-body">
        <button type="button" className="l4a-card-trigger" onClick={() => onSelect(item)}>
          <div className="l4a-addon-title">{displayTitle}</div>
        </button>
        <div className="l4a-addon-meta">
          <span className="l4a-truncate">
            {cardFilter.redactMeta
              ? t('filter.redactedAuthor')
              : item.creatorName || t('common.unknown')}
          </span>
          {item.fileSize ? (
            <>
              <span>·</span>
              <span>{formatBytes(item.fileSize)}</span>
            </>
          ) : null}
          {item.subscriptions ? (
            <>
              <span>·</span>
              <span style={{ display: 'inline-flex', alignItems: 'center', gap: 3 }}>
                <Users size={11} />
                {formatCompactNumber(item.subscriptions)}
              </span>
            </>
          ) : null}
        </div>

        <RevealedDescription state={cardFilter} description={item.description} />

        <div className="l4a-addon-card-footer">
          <div className="l4a-row-wrap" style={{ gap: 6 }}>
            <span
              className="md-body-small md-mono"
              style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
            >
              #{item.workshopId}
            </span>
            {cardFilter.isBlurCardRevealed && (
              <Button variant="text" size="sm" onClick={() => onSelect(item)}>
                {t('common.inspect')}
              </Button>
            )}
          </div>
          <WorkshopPrimaryAction
            item={item}
            local={local}
            dl={dl}
            isTracked={isTracked}
            isTracking={isTracking}
            busy={busy}
            showingFilteredCards={showingFilteredCards}
            cardFilter={cardFilter}
            stopProp
            onDownload={onDownload}
            onUpdate={onUpdate}
            onCancelDownload={onCancelDownload}
            onTrackCollection={onTrackCollection}
          />
        </div>
      </div>
    </FilterableItemFrame>
  );
}
