import { useTranslation } from 'react-i18next';
import { ArrowUpCircle, BookmarkCheck, BookmarkPlus, Download, Users, X } from 'lucide-react';
import type { AddonSummary, WorkshopItemRecord } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import type { LiveDownloadState } from '../../../state/useAppController';
import {
  formatDiagnosticVerdictBadge,
  formatRedactedAddonLabel,
  getCardSearchRedaction,
  hasFilterableWorkshopContent,
  isAddonTitleRedacted,
  resolveCardFilterState,
  resolveWorkshopVerdict,
  workshopFilterKey,
} from '../../../utils/contentFilter';
import { formatBytes, formatCompactNumber } from '../../../utils/format';
import { AddonCover } from '../../m3/AddonCover';
import { FilterCardOverlay, FilterFailureBadge } from '../../m3/ContentFilterIndicators';
import { Button, LinearProgress } from '../../m3/primitives';

export interface WorkshopPrimaryActionProps {
  item: WorkshopItemRecord;
  local?: AddonSummary;
  dl?: LiveDownloadState;
  isTracked: boolean;
  isTracking: boolean;
  busy: boolean;
  showingFilteredCards: boolean;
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
  stopProp = false,
  onDownload,
  onUpdate,
  onCancelDownload,
  onTrackCollection,
}: WorkshopPrimaryActionProps) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const { filterConfig, revealedCardIds, failedTargetKeys } = filterCtx;

  const isCollection = item.fileType === 'collection';
  const unavailable = item.status === 'removed' || item.status === 'private_or_unavailable';
  const itemKey = workshopFilterKey(item.workshopId);
  const itemCardFilter = resolveCardFilterState({
    config: filterConfig,
    scope: 'workshop',
    verdict: resolveWorkshopVerdict(item, filterCtx),
    revealed: revealedCardIds.has(itemKey),
    forceShowHiddenCards: showingFilteredCards,
    hasTargetFailed: failedTargetKeys.has(itemKey),
    hasContent: hasFilterableWorkshopContent(item),
  });
  const shouldOmitTaskTitle =
    (local ? isAddonTitleRedacted(local, filterCtx) : false) ||
    Boolean(getCardSearchRedaction(itemCardFilter).redactTitle);
  const safeTaskTitle = shouldOmitTaskTitle ? undefined : item.title;

  if (isCollection) {
    return (
      <Button
        variant={isTracked ? 'text' : 'tonal'}
        size="sm"
        disabled={isTracked || busy || isTracking}
        icon={isTracked ? <BookmarkCheck size={14} /> : <BookmarkPlus size={14} />}
        onClick={(e) => {
          if (stopProp) e.stopPropagation();
          onTrackCollection(item.workshopId);
        }}
      >
        {isTracked ? t('workshop.tracked') : t('workshop.directTrack')}
      </Button>
    );
  }

  if (dl) {
    return (
      <Button
        variant="outlined"
        size="sm"
        disabled={dl.cancelling}
        icon={<X size={14} />}
        onClick={(e) => {
          if (stopProp) e.stopPropagation();
          onCancelDownload(item.workshopId);
        }}
      >
        {dl.cancelling ? t('common.cancelling') : `${dl.percent}%`}
      </Button>
    );
  }

  if (unavailable) {
    return (
      <Button variant="text" size="sm" disabled>
        {t(`workshop.status.${item.status}`)}
      </Button>
    );
  }

  if (local?.installState === 'installed') {
    if (local.updateAvailable) {
      return (
        <Button
          variant="filled"
          size="sm"
          icon={<ArrowUpCircle size={14} />}
          onClick={(e) => {
            if (stopProp) e.stopPropagation();
            onUpdate(item.workshopId, safeTaskTitle);
          }}
        >
          {t('common.update')}
        </Button>
      );
    }
    return (
      <Button variant="text" size="sm" disabled icon={<Download size={14} />}>
        {t('workshop.status.installed')}
      </Button>
    );
  }

  return (
    <Button
      variant="tonal"
      size="sm"
      icon={<Download size={14} />}
      onClick={(e) => {
        if (stopProp) e.stopPropagation();
        onDownload(item.workshopId, safeTaskTitle);
      }}
    >
      {t('common.download')}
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
  const { filterConfig, revealedCardIds, failedTargetKeys, revealCard } = filterCtx;

  const cardKey = workshopFilterKey(item.workshopId);
  const verdict = resolveWorkshopVerdict(item, filterCtx);
  const cardFilter = resolveCardFilterState({
    config: filterConfig,
    scope: 'workshop',
    verdict,
    revealed: revealedCardIds.has(cardKey),
    forceShowHiddenCards: showingFilteredCards,
    hasTargetFailed: failedTargetKeys.has(cardKey),
    hasContent: hasFilterableWorkshopContent(item),
  });
  const displayTitle = cardFilter.redactTitle
    ? formatRedactedAddonLabel(item.workshopId, t, cardFilter.failureDisplay)
    : item.title;

  return (
    <article
      className="md-card"
      data-clickable="true"
      data-blur-card={cardFilter.blurWholeCard ? 'true' : 'false'}
      data-pending-eval={cardFilter.pendingEvaluation ? 'true' : undefined}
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
          <button
            type="button"
            className="l4a-card-trigger"
            onClick={() => onSelect(item)}
          >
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

          {cardFilter.isBlurCardRevealed && (
            <div className="l4a-revealed-desc">
              {cardFilter.redactDescription
                ? t('filter.redactedDescription')
                : item.description?.trim() || t('filter.noDescription')}
            </div>
          )}

          {!cardFilter.isBlurCardRevealed &&
            cardFilter.redactDescription &&
            !cardFilter.redactTitle && (
              <div className="l4a-revealed-desc">
                {t('filter.redactedDescription')}
              </div>
            )}

          <div className="l4a-addon-card-footer">
            <div className="l4a-row-wrap" style={{ gap: 6 }}>
              <span
                className="md-body-small md-mono"
                style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
              >
                #{item.workshopId}
              </span>
              {cardFilter.isBlurCardRevealed && (
                <Button
                  variant="text"
                  size="sm"
                  onClick={() => onSelect(item)}
                >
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
              stopProp
              onDownload={onDownload}
              onUpdate={onUpdate}
              onCancelDownload={onCancelDownload}
              onTrackCollection={onTrackCollection}
            />
          </div>
        </div>
      </div>
    </article>
  );
}
