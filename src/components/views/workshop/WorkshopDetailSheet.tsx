import { useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { Download, ExternalLink, Eye, ShieldAlert } from 'lucide-react';
import type { AddonSummary, WorkshopItemRecord } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import type { LiveDownloadState } from '../../../state/useAppController';
import {
  collectWorkshopImageUrls,
  formatRedactedAddonLabel,
  hasFilterableWorkshopContent,
  isAddonTitleRedacted,
  resolveCardFilterState,
  resolveDetailFilterState,
  resolveWorkshopVerdict,
  workshopFilterKey,
} from '../../../utils/contentFilter';
import {
  buildSteamProtocolUrl,
  buildWorkshopUrl,
  formatBytes,
  formatCompactNumber,
  formatTimestamp,
} from '../../../utils/format';
import { AddonCover } from '../../m3/AddonCover';
import { FilterFailureBadge } from '../../m3/ContentFilterIndicators';
import { WorkshopDependenciesSection } from '../../m3/WorkshopDependenciesSection';
import type { WorkshopDependencyCheckController } from '../../m3/useWorkshopDependencyCheck';
import { Button, SideSheet } from '../../m3/primitives';
import { WorkshopPrimaryAction } from './WorkshopCard';

export interface WorkshopDetailSheetProps {
  activeItem: WorkshopItemRecord | null;
  localByWorkshopId: ReadonlyMap<string, AddonSummary>;
  trackedIds: ReadonlySet<string>;
  trackingCollectionIds: ReadonlySet<string>;
  liveDownloads: Record<string, LiveDownloadState>;
  busy: boolean;
  showingFilteredCards: boolean;
  depCheck: WorkshopDependencyCheckController;
  canCheckDeps: boolean;
  hasCheckDependenciesHandler: boolean;
  onClose: () => void;
  onOpenExternal: (url: string) => void;
  onDownload: (workshopId: string, title?: string) => void;
  onUpdate: (workshopId: string, title?: string) => void;
  onCancelDownload: (workshopId: string) => void;
  onTrackCollection: (collectionId: string) => void;
}

export function WorkshopDetailSheet({
  activeItem,
  localByWorkshopId,
  trackedIds,
  trackingCollectionIds,
  liveDownloads,
  busy,
  showingFilteredCards,
  depCheck,
  canCheckDeps,
  hasCheckDependenciesHandler,
  onClose,
  onOpenExternal,
  onDownload,
  onUpdate,
  onCancelDownload,
  onTrackCollection,
}: WorkshopDetailSheetProps) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const { filterConfig, revealedCardIds, failedTargetKeys, revealCard } = filterCtx;

  const activeGalleryUrls = useMemo(
    () => (activeItem ? collectWorkshopImageUrls(activeItem) : []),
    [activeItem],
  );
  const activeKey = activeItem ? workshopFilterKey(activeItem.workshopId) : undefined;
  const activeVerdict = activeItem ? resolveWorkshopVerdict(activeItem, filterCtx) : undefined;
  const activeRevealed = activeKey !== undefined && revealedCardIds.has(activeKey);
  const activeDetailFilter = useMemo(
    () =>
      resolveDetailFilterState({
        config: filterConfig,
        scope: 'workshop',
        verdict: activeVerdict,
        revealed: activeRevealed,
        totalImages: activeGalleryUrls.length,
        hasTargetFailed: activeKey ? failedTargetKeys.has(activeKey) : false,
        hasContent: activeItem ? hasFilterableWorkshopContent(activeItem) : false,
      }),
    [
      filterConfig,
      activeKey,
      activeRevealed,
      activeVerdict,
      activeGalleryUrls.length,
      failedTargetKeys,
      activeItem,
    ],
  );
  const activeCardFilter = useMemo(
    () =>
      activeItem && activeKey
        ? resolveCardFilterState({
            config: filterConfig,
            scope: 'workshop',
            verdict: activeVerdict,
            revealed: activeRevealed,
            forceShowHiddenCards: showingFilteredCards,
            hasTargetFailed: failedTargetKeys.has(activeKey),
            hasContent: hasFilterableWorkshopContent(activeItem),
          })
        : null,
    [
      activeItem,
      activeKey,
      activeRevealed,
      activeVerdict,
      failedTargetKeys,
      filterConfig,
      showingFilteredCards,
    ],
  );
  const activeDetailTextShielded = Boolean(
    activeCardFilter &&
      !activeRevealed &&
      (activeCardFilter.blurWholeCard ||
        activeCardFilter.hiddenCard ||
        (!activeCardFilter.flagged && activeCardFilter.redactTitle)),
  );
  const activeDisplayTitle = activeItem
    ? activeDetailTextShielded
      ? formatRedactedAddonLabel(activeItem.workshopId, t, activeDetailFilter.failureDisplay)
      : activeItem.title
    : '';

  const effectiveActiveDependencies = depCheck.effectiveDependencies;

  return (
    <SideSheet
      open={Boolean(activeItem)}
      title={activeDisplayTitle}
      onClose={onClose}
      footer={
        activeItem && (
          <>
            <Button
              variant="text"
              size="sm"
              icon={<ExternalLink size={14} />}
              onClick={() => onOpenExternal(buildSteamProtocolUrl(activeItem.workshopId))}
            >
              {t('detail.openSteam')}
            </Button>
            <Button
              variant="text"
              size="sm"
              icon={<ExternalLink size={14} />}
              onClick={() => onOpenExternal(buildWorkshopUrl(activeItem.workshopId))}
            >
              {t('detail.openWeb')}
            </Button>
            <WorkshopPrimaryAction
              item={activeItem}
              local={localByWorkshopId.get(activeItem.workshopId)}
              dl={liveDownloads[activeItem.workshopId]}
              isTracked={trackedIds.has(activeItem.workshopId)}
              isTracking={trackingCollectionIds.has(activeItem.workshopId)}
              busy={busy}
              showingFilteredCards={showingFilteredCards}
              onDownload={onDownload}
              onUpdate={onUpdate}
              onCancelDownload={onCancelDownload}
              onTrackCollection={onTrackCollection}
            />
          </>
        )
      }
    >
      {activeItem && (
        <div key={activeItem.workshopId} className="md-sheet-body">
          {activeDetailFilter.flagged && activeVerdict && (
            <div className="l4a-callout">
              <ShieldAlert
                size={16}
                style={{ color: 'var(--md-sys-color-tertiary)', flexShrink: 0, marginTop: 2 }}
              />
              <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                <div className="l4a-row-wrap" style={{ gap: 6 }}>
                  <span className="md-label-large">{t('filter.flaggedBannerTitle')}</span>
                  <span className="md-pill" data-tone="tertiary">
                    {t(`filter.decisionSource.${activeVerdict.decisionSource}`)}
                  </span>
                  {activeDetailFilter.imageSensitive && (
                    <span className="md-pill" data-tone="secondary">
                      [{t('filter.modImageShort')}]
                    </span>
                  )}
                  {activeDetailFilter.textSensitive && (
                    <span className="md-pill" data-tone="secondary">
                      [{t('filter.modTextShort')}]
                    </span>
                  )}
                </div>
                <span
                  className="md-body-small"
                  style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                >
                  {t('filter.scoreSummary', {
                    score: activeVerdict.evaluatedScore.toFixed(2),
                    nsfw: activeVerdict.probabilities.nsfwProb.toFixed(2),
                    gore: activeVerdict.probabilities.goreProb.toFixed(2),
                  })}
                </span>
              </div>
            </div>
          )}

          {activeKey && activeDetailTextShielded && !activeDetailFilter.pendingEvaluation && (
            <div className="l4a-row-wrap">
              <Button
                variant="tonal"
                size="sm"
                icon={<Eye size={14} />}
                onClick={() => revealCard(activeKey)}
              >
                {t(activeDetailFilter.failureDisplay === 'notice'
                  ? 'filter.evalFailedReveal'
                  : 'filter.blurCardOverlay')}
              </Button>
            </div>
          )}

          <div
            className="l4a-addon-cover-wrap"
            style={{ borderRadius: 'var(--md-sys-shape-corner-medium)' }}
          >
            <AddonCover
              src={activeGalleryUrls[0] ?? activeItem.previewUrl}
              title={activeDisplayTitle}
              category={activeDetailTextShielded ? undefined : activeItem.tags[0]}
              filterMode={activeDetailFilter.imageModeAt(0)}
              evaluation={activeDetailFilter}
              allowPeek={activeDetailFilter.imageModeAt(0) === 'blur'}
            />
            {activeDetailFilter.failureDisplay && (
              <div className="l4a-cover-overlay-top">
                <FilterFailureBadge state={activeDetailFilter} />
              </div>
            )}
          </div>

          {activeGalleryUrls.length > 1 && (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
              <span
                className="md-label-medium"
                style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
              >
                {t('filter.screenshots', { count: activeGalleryUrls.length - 1 })}
              </span>
              <div className="l4a-gallery-grid">
                {activeGalleryUrls.slice(1).map((url, offset) => {
                  const imageIdx = offset + 1;
                  const imgMode = activeDetailFilter.imageModeAt(imageIdx);
                  return (
                    <div key={`${imageIdx}:${url}`} className="l4a-gallery-item">
                      <AddonCover
                        src={url}
                        title={`${activeDisplayTitle} #${imageIdx + 1}`}
                        category={activeDetailTextShielded ? undefined : activeItem.tags[0]}
                        filterMode={imgMode}
                        evaluation={activeDetailFilter}
                        allowPeek={imgMode === 'blur'}
                      />
                    </div>
                  );
                })}
              </div>
            </div>
          )}

          <div className="l4a-kv-grid">
            <div className="l4a-kv-item">
              <span className="l4a-kv-label">{t('detail.workshopId')}</span>
              <span className="l4a-kv-value md-mono selectable">{activeItem.workshopId}</span>
            </div>
            <div className="l4a-kv-item">
              <span className="l4a-kv-label">{t('detail.author')}</span>
              <span className="l4a-kv-value">
                {activeDetailTextShielded
                  ? t('filter.redactedAuthor')
                  : activeItem.creatorName || t('common.unknown')}
              </span>
            </div>
            <div className="l4a-kv-item">
              <span className="l4a-kv-label">{t('detail.size')}</span>
              <span className="l4a-kv-value">
                {activeItem.fileSize ? formatBytes(activeItem.fileSize) : '—'}
              </span>
            </div>
            <div className="l4a-kv-item">
              <span className="l4a-kv-label">{t('workshop.subscriptions')}</span>
              <span className="l4a-kv-value">
                {formatCompactNumber(activeItem.subscriptions)}
              </span>
            </div>
            <div className="l4a-kv-item">
              <span className="l4a-kv-label">{t('detail.remoteUpdated')}</span>
              <span className="l4a-kv-value">{formatTimestamp(activeItem.timeUpdated)}</span>
            </div>
            <div className="l4a-kv-item">
              <span className="l4a-kv-label">{t('workshop.source')}</span>
              <span className="l4a-kv-value md-mono">{activeItem.source}</span>
            </div>
          </div>

          {!activeDetailTextShielded && activeItem.tags.length > 0 && (
            <div className="md-chip-row">
              {activeItem.tags.map((tag) => (
                <span key={tag} className="md-pill" data-tone="secondary">
                  {tag}
                </span>
              ))}
            </div>
          )}

          {activeItem.description && (
            <div className="md-body-small selectable l4a-description-box">
              {activeDetailTextShielded
                ? activeDetailFilter.pendingEvaluation
                  ? t('filter.evaluatingMedia')
                  : t('filter.redactedDescription')
                : activeItem.description}
            </div>
          )}

          {(activeItem.fileType === 'item' || effectiveActiveDependencies.length > 0) && (
            <WorkshopDependenciesSection
              label={t('workshop.dependencies')}
              controller={depCheck}
              canManualCheck={Boolean(canCheckDeps && hasCheckDependenciesHandler)}
              addonsByWid={localByWorkshopId}
              liveDownloads={liveDownloads}
              onDownload={onDownload}
            />
          )}

          {activeItem.collectionChildren.length > 0 && (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
              <span className="md-label-medium">
                {t('workshop.collectionItems')} ({activeItem.collectionChildren.length})
              </span>
              <div className="md-chip-row">
                {activeItem.collectionChildren.map((cid) => {
                  const childLocal = localByWorkshopId.get(cid);
                  const installed = childLocal?.installState === 'installed';
                  const safeChildTitle =
                    childLocal && !isAddonTitleRedacted(childLocal, filterCtx)
                      ? childLocal.title
                      : undefined;
                  return (
                    <Button
                      key={cid}
                      variant={installed ? 'text' : 'outlined'}
                      size="sm"
                      disabled={installed || Boolean(liveDownloads[cid])}
                      icon={<Download size={12} />}
                      onClick={() => onDownload(cid, safeChildTitle)}
                    >
                      #{cid}
                    </Button>
                  );
                })}
              </div>
            </div>
          )}
        </div>
      )}
    </SideSheet>
  );
}
