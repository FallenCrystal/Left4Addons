import { useTranslation } from 'react-i18next';
import type { AddonSummary } from '../../../api/ipc';
import { AddonCover } from '../../m3/AddonCover';
import { FilterableItemFrame, RevealedDescription } from '../../m3/ContentFilterIndicators';
import { Button, Checkbox, LinearProgress } from '../../m3/primitives';
import { FolderBadgeChip } from '../organize/OrganizeShared';
import type { LibraryGridProps } from './LibraryGrid';
import {
  AddonActionControls,
  AddonStatusPills,
  LibraryCardContentTags,
  LibraryDirPill,
  LibraryMetaLine,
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
    <FilterableItemFrame
      className="md-card"
      clickable
      selected={selected}
      muted={installed && !addon.enabled}
      state={cardFilter}
      onReveal={() => {
        if (batchMode) onToggleSelect(addon.id);
        else reveal();
      }}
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
        <LibraryMetaLine
          authorText={authorText}
          fileSize={addon.fileSize}
          mapsCount={addon.maps.length}
        />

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

        <RevealedDescription state={cardFilter} description={description} />

        <div className="l4a-addon-card-footer">
          <div className="l4a-row-wrap" style={{ gap: 6 }}>
            <LibraryDirPill dir={addon.primaryDir} showIcon />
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
    </FilterableItemFrame>
  );
}
