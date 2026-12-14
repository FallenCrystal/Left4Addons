import { useTranslation } from 'react-i18next';
import { Folder, Map as MapIcon, Store } from 'lucide-react';
import type { AddonSummary } from '../../../api/ipc';
import { formatBytes } from '../../../utils/format';
import { AddonCover } from '../../m3/AddonCover';
import { FilterCardOverlay } from '../../m3/ContentFilterIndicators';
import { Button, Checkbox, LinearProgress } from '../../m3/primitives';
import { FolderBadgeChip } from '../organize/OrganizeShared';
import type { LibraryGridProps } from './LibraryGrid';
import {
  AddonActionControls,
  AddonStatusPills,
  LibraryCardContentTags,
  PriorityRankPill,
} from './LibraryItemShared';
import {
  useLibraryAddonItemState,
  type LibraryFolderBadgeInfo,
} from './useLibraryItemState';

export interface AddonGridCardProps {
  addon: AddonSummary;
  ctx: LibraryGridProps;
  folderBadge: LibraryFolderBadgeInfo | null;
  priorityRank?: number | null;
}

export function AddonGridCard({
  addon,
  ctx,
  folderBadge,
  priorityRank = null,
}: AddonGridCardProps) {
  const {
    namePreference,
    useIdiomaticWeaponNames = true,
    validSelectedIds,
    batchMode,
    showBatchBar,
    liveDownloads,
    busy,
    forceShowHiddenCards = false,
    activeContentTag,
    onOpenFolder,
    onSelectContentTag,
    onToggleSelect,
    onSelectAddon,
    onToggleSingle,
    onDownloadItem,
    onOpenInFileManager,
  } = ctx;
  const selected = validSelectedIds.has(addon.id);
  const dl = addon.workshopId ? liveDownloads[addon.workshopId] : undefined;
  const { t } = useTranslation();
  const {
    verdict,
    cardFilter,
    fallbackCoverSrc,
    displayName,
    authorText,
    description,
    contentTags,
    installed,
    reveal,
  } = useLibraryAddonItemState({ addon, namePreference, forceShowHiddenCards });

  const handleOpenOrSelect = () => {
    if (batchMode) onToggleSelect(addon.id);
    else onSelectAddon(addon);
  };

  return (
    <article
      className="md-card"
      data-clickable="true"
      data-selected={selected ? 'true' : 'false'}
      data-muted={installed && !addon.enabled ? 'true' : 'false'}
      data-blur-card={cardFilter.blurWholeCard ? 'true' : 'false'}
      data-pending-eval={cardFilter.pendingEvaluation ? 'true' : undefined}
    >
      <FilterCardOverlay
        state={cardFilter}
        onReveal={() => {
          if (batchMode) onToggleSelect(addon.id);
          else reveal();
        }}
      />

      <div
        className="l4a-blur-card-inner"
        inert={cardFilter.blurWholeCard || undefined}
        aria-hidden={cardFilter.blurWholeCard || undefined}
      >
        <div className="l4a-addon-cover-wrap">
          <div
            className="l4a-card-trigger"
            style={{ height: '100%' }}
            onClick={handleOpenOrSelect}
          >
            <AddonCover
              src={addon.coverImage}
              fallbackSrc={fallbackCoverSrc}
              title={displayName}
              category={addon.categories[0]}
              filterMode={cardFilter.coverMode}
              evaluation={cardFilter}
            />
          </div>
          <div className="l4a-cover-overlay-top">
            <div
              className="l4a-card-check"
              data-visible={showBatchBar || selected ? 'true' : 'false'}
            >
              <Checkbox
                checked={selected}
                label={displayName}
                onChange={() => onToggleSelect(addon.id)}
              />
            </div>
            <div className="l4a-status-pills">
              <PriorityRankPill rank={priorityRank} />
              <AddonStatusPills
                addon={addon}
                cardFilter={cardFilter}
                verdict={verdict}
                variant="grid"
              />
            </div>
          </div>
        </div>

        {dl && (
          <LinearProgress
            value={dl.percent}
            indeterminate={dl.cancelling || dl.percent === 0}
            label={displayName}
          />
        )}

        <div className="l4a-addon-card-body">
          <button type="button" className="l4a-card-trigger" onClick={handleOpenOrSelect}>
            <div className="l4a-addon-title">{displayName}</div>
          </button>
          <div className="l4a-addon-meta">
            <span className="l4a-truncate">{authorText}</span>
            <span>·</span>
            <span style={{ flexShrink: 0 }}>{formatBytes(addon.fileSize)}</span>
            {addon.maps.length > 0 && (
              <>
                <span>·</span>
                <span
                  style={{
                    flexShrink: 0,
                    display: 'inline-flex',
                    alignItems: 'center',
                    gap: 3,
                  }}
                >
                  <MapIcon size={12} />
                  {addon.maps.length}
                </span>
              </>
            )}
          </div>

          {folderBadge && (
            <div className="l4a-card-folder-row">
              <FolderBadgeChip
                badge={folderBadge}
                tooltip={t('organize.openFolder', { name: folderBadge.pathLabel })}
                onClick={() => onOpenFolder?.(folderBadge.id)}
              />
            </div>
          )}

          <LibraryCardContentTags
            tags={contentTags}
            useIdiomaticWeaponNames={useIdiomaticWeaponNames}
            activeTag={activeContentTag}
            onSelectTag={onSelectContentTag}
            onOverflowClick={() => onSelectAddon(addon)}
          />

          {cardFilter.isBlurCardRevealed && (
            <div className="l4a-revealed-desc">
              {cardFilter.redactDescription
                ? t('filter.redactedDescription')
                : description?.trim() || t('filter.noDescription')}
            </div>
          )}

          {!cardFilter.isBlurCardRevealed &&
            cardFilter.redactDescription &&
            !cardFilter.redactTitle && (
              <div className="l4a-revealed-desc">{t('filter.redactedDescription')}</div>
            )}

          <div className="l4a-addon-card-footer">
            <div className="l4a-row-wrap" style={{ gap: 6 }}>
              {addon.primaryDir && (
                <span className="md-pill" data-tone="surface">
                  {addon.primaryDir === 'loading' ? <Folder size={11} /> : <Store size={11} />}
                  {addon.primaryDir === 'loading'
                    ? t('library.loadingDir')
                    : t('library.workshopDir')}
                </span>
              )}
              {installed && !addon.enabled && (
                <span className="md-pill" data-tone="surface">
                  {t('common.disabled')}
                </span>
              )}
              {cardFilter.isBlurCardRevealed && (
                <Button variant="text" size="sm" onClick={() => onSelectAddon(addon)}>
                  {t('common.inspect')}
                </Button>
              )}
            </div>

            <AddonActionControls
              addon={addon}
              namePreference={namePreference}
              displayName={displayName}
              dl={dl}
              busy={busy}
              wrapInstalled
              onOpenInFileManager={onOpenInFileManager}
              onToggleSingle={onToggleSingle}
              onDownloadItem={onDownloadItem}
            />
          </div>
        </div>
      </div>
    </article>
  );
}
