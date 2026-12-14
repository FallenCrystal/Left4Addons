import { useTranslation } from 'react-i18next';
import { AddonCover } from '../../m3/AddonCover';
import { FilterableItemFrame } from '../../m3/ContentFilterIndicators';
import { Checkbox } from '../../m3/primitives';
import { FolderBadgeChip } from '../organize/OrganizeShared';
import type { LibraryDisplayItem } from './helpers';
import type { LibraryGridProps } from './LibraryGrid';
import {
  BundlePartialStatusPill,
  BundleStatusPills,
  BundleTrailingControls,
  LibraryCardContentTags,
  LibraryDirPill,
  LibraryMetaLine,
  PriorityRankPill,
} from './LibraryItemShared';
import {
  useLibraryBundleItemState,
  type LibraryFolderBadgeInfo,
} from './useLibraryItemState';

export interface BundleGridCardProps {
  entry: Extract<LibraryDisplayItem, { kind: 'bundle' }>;
  ctx: LibraryGridProps;
  folderBadge: LibraryFolderBadgeInfo | null;
  priorityRank?: number | null;
}

export function BundleGridCard({
  entry,
  ctx,
  folderBadge,
  priorityRank = null,
}: BundleGridCardProps) {
  const { bundle, allMembers, allKnownMembers, visibleMembers } = entry;
  const {
    useIdiomaticWeaponNames = true,
    validSelectedIds,
    batchMode,
    showBatchBar,
    busy,
    forceShowHiddenCards = false,
    activeContentTag,
    onOpenFolder,
    onSelectContentTag,
    onToggleSelectMany,
    onInspectBundle,
    onBatchToggle,
    onOpenInFileManager,
  } = ctx;
  const { t } = useTranslation();
  const {
    summary,
    visibleSummary,
    visibleIds,
    selected,
    loadingIds,
    muted,
    firstPath,
    coverPres,
    bundleDisplayName,
    visibleMapsCount,
    authorText,
    contentTags,
    revealAll,
  } = useLibraryBundleItemState({
    bundle,
    allMembers,
    allKnownMembers,
    visibleMembers,
    validSelectedIds,
    forceShowHiddenCards,
  });

  const handleOpenOrSelect = () => {
    if (batchMode) onToggleSelectMany(visibleIds);
    else onInspectBundle(bundle.id);
  };

  return (
    <FilterableItemFrame
      className="md-card l4a-bundle-card"
      clickable
      selected={selected}
      muted={muted}
      state={coverPres}
      onReveal={() => {
        if (batchMode) onToggleSelectMany(visibleIds);
        else revealAll();
      }}
    >
      <div className="l4a-addon-cover-wrap">
        <div
          className="l4a-card-trigger"
          style={{ height: '100%' }}
          onClick={handleOpenOrSelect}
        >
          <AddonCover
            src={coverPres.src}
            fallbackSrc={coverPres.fallbackSrc}
            title={bundleDisplayName}
            category="Campaign"
            filterMode={coverPres.coverMode}
            evaluation={coverPres.coverEvaluation}
          />
        </div>
        <div className="l4a-cover-overlay-top">
          <div
            className="l4a-card-check"
            data-visible={showBatchBar || selected ? 'true' : 'false'}
          >
            <Checkbox
              checked={selected}
              label={bundleDisplayName}
              onChange={() => onToggleSelectMany(visibleIds)}
            />
          </div>
          <div className="l4a-status-pills">
            <PriorityRankPill rank={priorityRank} />
            <BundleStatusPills
              coverPres={coverPres}
              partsCount={allMembers.length}
              summary={summary}
              iconSize={12}
            />
          </div>
        </div>
      </div>

      <div className="l4a-addon-card-body">
        <button type="button" className="l4a-card-trigger" onClick={handleOpenOrSelect}>
          <div className="l4a-addon-title">{bundleDisplayName}</div>
        </button>
        <LibraryMetaLine
          authorText={authorText}
          fileSize={summary.totalSize}
          mapsCount={visibleMapsCount}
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
          onOverflowClick={() => onInspectBundle(bundle.id)}
        />

        <div className="l4a-addon-card-footer">
          <div className="l4a-row-wrap" style={{ gap: 6 }}>
            <LibraryDirPill dir={visibleSummary.primaryDir} showIcon />
            <BundlePartialStatusPill visibleSummary={visibleSummary} />
          </div>

          {(firstPath || loadingIds.length > 0) && (
            <div className="l4a-row-wrap" style={{ gap: 6, flexWrap: 'nowrap' }}>
              <BundleTrailingControls
                firstPath={firstPath}
                loadingIds={loadingIds}
                allLoadingEnabled={visibleSummary.allLoadingEnabled}
                busy={busy}
                label={bundleDisplayName}
                onOpenInFileManager={onOpenInFileManager}
                onBatchToggle={onBatchToggle}
              />
            </div>
          )}
        </div>
      </div>
    </FilterableItemFrame>
  );
}
