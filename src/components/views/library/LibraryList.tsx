import { useTranslation } from 'react-i18next';
import type { AddonSummary } from '../../../api/ipc';
import { AddonCover } from '../../m3/AddonCover';
import { FilterableItemFrame, RevealedDescription } from '../../m3/ContentFilterIndicators';
import { Button, Checkbox } from '../../m3/primitives';
import { FolderBadgeChip } from '../organize/OrganizeShared';
import type { LibraryDisplayItem } from './helpers';
import {
  AddonActionControls,
  AddonStatusPills,
  BundleStatusPills,
  BundleTrailingControls,
  LibraryCardContentTags,
  LibraryDirPill,
  LibraryMetaLine,
  PriorityRankPill,
} from './LibraryItemShared';
import {
  useLibraryAddonItemState,
  useLibraryBundleItemState,
  type LibraryFolderBadgeInfo,
  type LibraryItemsViewProps,
} from './useLibraryItemState';

export type LibraryListProps = LibraryItemsViewProps;

function BundleListRow({
  entry,
  ctx,
  folderBadge,
  priorityRank = null,
}: {
  entry: Extract<LibraryDisplayItem, { kind: 'bundle' }>;
  ctx: LibraryListProps;
  folderBadge: LibraryFolderBadgeInfo | null;
  priorityRank?: number | null;
}) {
  const { bundle, allMembers, allKnownMembers, visibleMembers } = entry;
  const {
    useIdiomaticWeaponNames = true,
    validSelectedIds,
    batchMode,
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
      as="div"
      className="l4a-list-row"
      innerClassName="l4a-blur-row-inner"
      selected={selected}
      muted={muted}
      state={coverPres}
      onReveal={() => {
        if (batchMode) onToggleSelectMany(visibleIds);
        else revealAll();
      }}
    >
      <Checkbox
        checked={selected}
        label={bundleDisplayName}
        onChange={() => onToggleSelectMany(visibleIds)}
      />
      <div
        className="l4a-list-thumb"
        style={{ cursor: 'pointer' }}
        onClick={handleOpenOrSelect}
      >
        <AddonCover
          compact
          src={coverPres.src}
          fallbackSrc={coverPres.fallbackSrc}
          title={bundleDisplayName}
          category="Campaign"
          filterMode={coverPres.coverMode}
          evaluation={coverPres.coverEvaluation}
        />
      </div>
      <div className="l4a-list-main">
        <button type="button" className="l4a-card-trigger" onClick={handleOpenOrSelect}>
          <div className="l4a-row-wrap" style={{ gap: 6 }}>
            <PriorityRankPill rank={priorityRank} />
            <span className="md-title-small l4a-truncate">{bundleDisplayName}</span>
            <BundleStatusPills
              coverPres={coverPres}
              partsCount={allMembers.length}
              summary={summary}
              iconSize={11}
              visibleSummaryForPartial={visibleSummary}
            />
          </div>
          <LibraryMetaLine
            authorText={authorText}
            fileSize={summary.totalSize}
            mapsCount={visibleMapsCount}
            compact
          />
        </button>
        <LibraryCardContentTags
          tags={contentTags}
          useIdiomaticWeaponNames={useIdiomaticWeaponNames}
          activeTag={activeContentTag}
          onSelectTag={onSelectContentTag}
          onOverflowClick={() => onInspectBundle(bundle.id)}
        />
      </div>
      <div className="l4a-list-trailing">
        {folderBadge && (
          <FolderBadgeChip
            badge={folderBadge}
            tooltip={t('organize.openFolder', { name: folderBadge.pathLabel })}
            onClick={() => onOpenFolder?.(folderBadge.id)}
          />
        )}
        <LibraryDirPill dir={visibleSummary.primaryDir} className="l4a-list-dir-pill" />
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
    </FilterableItemFrame>
  );
}

function AddonListRow({
  addon,
  ctx,
  folderBadge,
  priorityRank = null,
}: {
  addon: AddonSummary;
  ctx: LibraryListProps;
  folderBadge: LibraryFolderBadgeInfo | null;
  priorityRank?: number | null;
}) {
  const {
    namePreference,
    useIdiomaticWeaponNames = true,
    validSelectedIds,
    batchMode,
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
      as="div"
      className="l4a-list-row"
      innerClassName="l4a-blur-row-inner"
      selected={selected}
      muted={installed && !addon.enabled}
      state={cardFilter}
      onReveal={() => {
        if (batchMode) onToggleSelect(addon.id);
        else reveal();
      }}
    >
      <Checkbox
        checked={selected}
        label={displayName}
        onChange={() => onToggleSelect(addon.id)}
      />
      <div
        className="l4a-list-thumb"
        style={{ cursor: 'pointer' }}
        onClick={handleOpenOrSelect}
      >
        <AddonCover
          compact
          src={addon.coverImage}
          fallbackSrc={fallbackCoverSrc}
          title={displayName}
          category={addon.categories[0]}
          filterMode={cardFilter.coverMode}
          evaluation={cardFilter}
        />
      </div>
      <div className="l4a-list-main">
        <button type="button" className="l4a-card-trigger" onClick={handleOpenOrSelect}>
          <div className="l4a-row-wrap" style={{ gap: 6 }}>
            <PriorityRankPill rank={priorityRank} />
            <span className="md-title-small l4a-truncate">{displayName}</span>
            <AddonStatusPills
              addon={addon}
              cardFilter={cardFilter}
              verdict={verdict}
              variant="list"
            />
          </div>
          <LibraryMetaLine
            authorText={authorText}
            fileSize={addon.fileSize}
            workshopId={addon.workshopId}
            compact
          />
          <RevealedDescription
            state={cardFilter}
            description={description}
            showWhenUnrevealed={false}
          />
        </button>
        <LibraryCardContentTags
          tags={contentTags}
          useIdiomaticWeaponNames={useIdiomaticWeaponNames}
          activeTag={activeContentTag}
          onSelectTag={onSelectContentTag}
          onOverflowClick={() => onSelectAddon(addon)}
        />
      </div>
      <div className="l4a-list-trailing">
        {cardFilter.isBlurCardRevealed && (
          <Button variant="text" size="sm" onClick={() => onSelectAddon(addon)}>
            {t('common.inspect')}
          </Button>
        )}
        {folderBadge && (
          <FolderBadgeChip
            badge={folderBadge}
            tooltip={t('organize.openFolder', { name: folderBadge.pathLabel })}
            onClick={() => onOpenFolder?.(folderBadge.id)}
          />
        )}
        <LibraryDirPill dir={addon.primaryDir} className="l4a-list-dir-pill" />
        <AddonActionControls
          addon={addon}
          namePreference={namePreference}
          displayName={displayName}
          dl={dl}
          busy={busy}
          onOpenInFileManager={onOpenInFileManager}
          onToggleSingle={onToggleSingle}
          onDownloadItem={onDownloadItem}
        />
      </div>
    </FilterableItemFrame>
  );
}

export function LibraryList(props: LibraryListProps) {
  const { displayItems, getFolderBadge, getPriorityRank } = props;
  return (
    <div className="l4a-list">
      {displayItems.map((entry) => {
        const folderBadge = getFolderBadge?.(entry) ?? null;
        const priorityRank = getPriorityRank?.(entry) ?? null;
        return entry.kind === 'bundle' ? (
          <BundleListRow
            key={`bundle:${entry.bundle.id}`}
            entry={entry}
            ctx={props}
            folderBadge={folderBadge}
            priorityRank={priorityRank}
          />
        ) : (
          <AddonListRow
            key={entry.addon.id}
            addon={entry.addon}
            ctx={props}
            folderBadge={folderBadge}
            priorityRank={priorityRank}
          />
        );
      })}
    </div>
  );
}
