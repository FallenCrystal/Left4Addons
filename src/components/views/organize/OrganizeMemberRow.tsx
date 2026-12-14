import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { ArrowUpCircle, Download, FolderOpen, Map as MapIcon } from 'lucide-react';
import type { AddonNamePreference, AddonSummary } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import type { LiveDownloadState } from '../../../state/useAppController';
import {
  addonFilterKey,
  formatRedactedAddonLabel,
  getCardSearchRedaction,
  getFilteredAddonFallbackCover,
  resolveLibraryAddonCardFilter,
} from '../../../utils/contentFilter';
import { formatAddonDisplayName, formatBytes } from '../../../utils/format';
import { AddonCover } from '../../m3/AddonCover';
import { FilterCardOverlay, FilterStatusPills } from '../../m3/ContentFilterIndicators';
import { Button, IconButton, Switch } from '../../m3/primitives';
import { isRemoteUnavailable, resolveLibraryMetadataTitle } from '../library/helpers';
import type { MemberRowBadge } from './helpers';

export interface OrganizeMemberRowProps {
  addon: AddonSummary;
  namePreference: AddonNamePreference;
  busy: boolean;
  displayLabel?: string;
  indexBadge?: number;
  showFileName?: boolean;
  showDirInMeta?: boolean;
  includeHiddenAsRedacted?: boolean;
  forceShowHiddenCards?: boolean;
  badge?: MemberRowBadge;
  metaOverride?: ReactNode;
  trailingOverride?: ReactNode;
  liveDownload?: LiveDownloadState;
  onDownloadItem?: (workshopId: string, title?: string) => void;
  onSelectAddon: (addon: AddonSummary) => void;
  onOpenInFileManager: (path: string) => void;
  onToggleSingle?: (addon: AddonSummary, enabled: boolean) => void;
}

export function OrganizeMemberRow({
  addon,
  namePreference,
  busy,
  displayLabel,
  indexBadge,
  showFileName,
  showDirInMeta = true,
  includeHiddenAsRedacted = false,
  forceShowHiddenCards = false,
  badge,
  metaOverride,
  trailingOverride,
  liveDownload,
  onDownloadItem,
  onSelectAddon,
  onOpenInFileManager,
  onToggleSingle,
}: OrganizeMemberRowProps) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const { verdicts, revealCard } = filterCtx;

  const cardKey = addonFilterKey(addon.id);
  const verdict = verdicts[cardKey];
  const cardFilter = resolveLibraryAddonCardFilter(addon, filterCtx, { forceShowHiddenCards });

  if (cardFilter.hiddenCard && !includeHiddenAsRedacted) {
    return null;
  }

  const installed = addon.installState === 'installed';
  const remoteUnavailable = isRemoteUnavailable(addon);
  const redaction = getCardSearchRedaction(cardFilter);
  const rawLabel = displayLabel ?? formatAddonDisplayName(addon, namePreference);
  const redactLabel = redaction.redactTitle || (includeHiddenAsRedacted && cardFilter.hiddenCard);
  const redactAuthor = redaction.redactMeta || (includeHiddenAsRedacted && cardFilter.hiddenCard);
  const resolvedLabel = redactLabel
    ? formatRedactedAddonLabel(addon.workshopId, t, cardFilter.failureDisplay)
    : rawLabel;
  const description = addon.addonInfo.addondescription ?? addon.addonInfo.description;

  return (
    <div
      className="l4a-list-row l4a-list-row-dense"
      data-muted={installed && !addon.enabled ? 'true' : 'false'}
      data-blur-card={cardFilter.blurWholeCard ? 'true' : 'false'}
      data-pending-eval={cardFilter.pendingEvaluation ? 'true' : undefined}
    >
      <FilterCardOverlay state={cardFilter} onReveal={() => revealCard(cardKey)} />

      <div
        className="l4a-blur-row-inner"
        inert={cardFilter.blurWholeCard || undefined}
        aria-hidden={cardFilter.blurWholeCard || undefined}
      >
        <div className="l4a-picker-thumb">
          <AddonCover
            compact
            src={addon.coverImage}
            fallbackSrc={getFilteredAddonFallbackCover(addon, filterCtx)}
            title={resolvedLabel}
            category={addon.categories[0]}
            filterMode={cardFilter.coverMode}
            evaluation={cardFilter}
          />
        </div>
        <button
          type="button"
          className="l4a-card-trigger l4a-list-main"
          onClick={() => onSelectAddon(addon)}
        >
          <div className="l4a-row-wrap" style={{ gap: 6 }}>
            {indexBadge !== undefined && (
              <span className="md-pill md-mono" data-tone="secondary">
                #{indexBadge}
              </span>
            )}
            <span className="md-title-small l4a-truncate">{resolvedLabel}</span>
            <FilterStatusPills state={cardFilter} verdict={verdict} />
            {addon.updateAvailable && (
              <span className="md-pill" data-tone="tertiary">
                <ArrowUpCircle size={11} />
              </span>
            )}
            {addon.installState === 'missing_file' && (
              <span className="md-pill" data-tone="error">
                {t('library.missingFile')}
              </span>
            )}
            {addon.installState === 'uninstalled_known' && !badge && (
              <span className="md-pill" data-tone="surface">
                {t('scope.uninstalled')}
              </span>
            )}
            {badge && (
              <span className="md-pill" data-tone={badge.tone}>
                {badge.text}
              </span>
            )}
          </div>
          <div className="l4a-addon-meta">
            {metaOverride ?? (
              <>
                {redactAuthor ? (
                  <span className="l4a-truncate">{t('filter.redactedAuthor')}</span>
                ) : showFileName && addon.currentFileName && !redactLabel ? (
                  <span className="md-mono l4a-truncate">{addon.currentFileName}</span>
                ) : (
                  <span className="l4a-truncate">{addon.author || t('common.unknown')}</span>
                )}
                <span>·</span>
                <span>{formatBytes(addon.fileSize)}</span>
                {addon.maps.length > 0 && (
                  <>
                    <span>·</span>
                    <span style={{ display: 'inline-flex', alignItems: 'center', gap: 3 }}>
                      <MapIcon size={11} />
                      {addon.maps.length}
                    </span>
                  </>
                )}
                {showDirInMeta && addon.primaryDir && (
                  <>
                    <span>·</span>
                    <span>
                      {addon.primaryDir === 'loading'
                        ? t('library.loadingDir')
                        : t('library.workshopDir')}
                    </span>
                  </>
                )}
              </>
            )}
          </div>
          {cardFilter.isBlurCardRevealed && (
            <div className="l4a-revealed-desc">
              {cardFilter.redactDescription
                ? t('filter.redactedDescription')
                : description?.trim() || t('filter.noDescription')}
            </div>
          )}
        </button>
        <div className="l4a-list-trailing">
          {trailingOverride !== undefined ? (
            trailingOverride
          ) : installed ? (
            <>
              {addon.currentPath && (
                <IconButton
                  size="sm"
                  label={t('common.openInExplorer')}
                  onClick={() => onOpenInFileManager(addon.currentPath!)}
                >
                  <FolderOpen size={15} />
                </IconButton>
              )}
              {onToggleSingle && (
                <Switch
                  compact
                  checked={addon.enabled}
                  disabled={busy}
                  label={resolvedLabel}
                  onChange={(next) => onToggleSingle(addon, next)}
                />
              )}
            </>
          ) : onDownloadItem && addon.workshopId && !remoteUnavailable ? (
            <Button
              variant="tonal"
              size="sm"
              disabled={Boolean(liveDownload)}
              icon={<Download size={13} />}
              onClick={() =>
                onDownloadItem(
                  addon.workshopId!,
                  resolveLibraryMetadataTitle(addon, namePreference, filterCtx),
                )
              }
            >
              {liveDownload
                ? liveDownload.cancelling
                  ? t('common.cancelling')
                  : `${liveDownload.percent}%`
                : t('common.download')}
            </Button>
          ) : null}
        </div>
      </div>
    </div>
  );
}
