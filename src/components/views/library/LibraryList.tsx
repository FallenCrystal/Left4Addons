import { useTranslation } from 'react-i18next';
import { Map as MapIcon } from 'lucide-react';
import type { AddonSummary } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import {
  resolveLibraryAddonCardFilter,
  shouldRedactAddonContentTags,
} from '../../../utils/contentFilter';
import { formatBytes } from '../../../utils/format';
import { AddonCover } from '../../m3/AddonCover';
import { ContentTagChips } from '../../m3/ContentTagChips';
import { FilterCardOverlay } from '../../m3/ContentFilterIndicators';
import { Button, Checkbox } from '../../m3/primitives';
import { FolderBadgeChip } from '../organize/OrganizeShared';
import { collectBundleContentTags, type LibraryDisplayItem } from './helpers';
import {
  AddonActionControls,
  AddonStatusPills,
  BundleStatusPills,
  BundleTrailingControls,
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
  const filterCtx = useContentFilterContext();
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
    revealAll,
  } = useLibraryBundleItemState({
    bundle,
    allMembers,
    allKnownMembers,
    visibleMembers,
    validSelectedIds,
    forceShowHiddenCards,
  });

  return (
    <div
      className="l4a-list-row"
      data-selected={selected ? 'true' : 'false'}
      data-muted={muted ? 'true' : 'false'}
      data-blur-card={coverPres.blurWholeCard ? 'true' : 'false'}
      data-pending-eval={coverPres.pendingEvaluation ? 'true' : undefined}
    >
      <FilterCardOverlay
        state={coverPres}
        onReveal={() => {
          if (batchMode) onToggleSelectMany(visibleIds);
          else revealAll();
        }}
      />

      <div
        className="l4a-blur-row-inner"
        inert={coverPres.blurWholeCard || undefined}
        aria-hidden={coverPres.blurWholeCard || undefined}
      >
        <Checkbox
          checked={selected}
          label={bundleDisplayName}
          onChange={() => onToggleSelectMany(visibleIds)}
        />
        <div className="l4a-list-thumb">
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
          <button
            type="button"
            className="l4a-card-trigger"
            onClick={() => {
              if (batchMode) onToggleSelectMany(visibleIds);
              else onInspectBundle(bundle.id);
            }}
          >
            <div className="l4a-row-wrap" style={{ gap: 6 }}>
              {priorityRank !== null && (
                <span
                  className="md-pill md-mono"
                  data-tone={priorityRank === 1 ? 'primary' : 'secondary'}
                >
                  #{priorityRank}
                </span>
              )}
              <span className="md-title-small l4a-truncate">{bundleDisplayName}</span>
              <BundleStatusPills
                coverPres={coverPres}
                partsCount={allMembers.length}
                summary={summary}
                iconSize={11}
                visibleSummaryForPartial={visibleSummary}
              />
            </div>
            <div className="l4a-addon-meta">
              <span className="l4a-truncate">{authorText}</span>
              <span>·</span>
              <span>{formatBytes(summary.totalSize)}</span>
              {visibleMapsCount > 0 && (
                <>
                  <span>·</span>
                  <span style={{ display: 'inline-flex', alignItems: 'center', gap: 3 }}>
                    <MapIcon size={11} />
                    {visibleMapsCount}
                  </span>
                </>
              )}
            </div>
          </button>
          {!coverPres.redactAuthor && !coverPres.redactTitle && !coverPres.blurWholeCard && (
            <ContentTagChips
              tags={collectBundleContentTags(
                visibleMembers.filter(
                  (member) =>
                    !shouldRedactAddonContentTags(
                      resolveLibraryAddonCardFilter(member, filterCtx, { forceShowHiddenCards }),
                      { includeHidden: !forceShowHiddenCards },
                    ),
                ),
              )}
              useIdiomaticWeaponNames={useIdiomaticWeaponNames}
              maxVisible={3}
              compact
              interactive={Boolean(onSelectContentTag)}
              activeTag={activeContentTag}
              onSelectTag={onSelectContentTag}
              onOverflowClick={() => onInspectBundle(bundle.id)}
            />
          )}
        </div>
        <div className="l4a-list-trailing">
          {folderBadge && (
            <FolderBadgeChip
              badge={folderBadge}
              tooltip={t('organize.openFolder', { name: folderBadge.pathLabel })}
              onClick={() => onOpenFolder?.(folderBadge.id)}
            />
          )}
          {visibleSummary.primaryDir && (
            <span className="md-pill l4a-list-dir-pill" data-tone="surface">
              {visibleSummary.primaryDir === 'loading'
                ? t('library.loadingDir')
                : t('library.workshopDir')}
            </span>
          )}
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
      </div>
    </div>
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
    installed,
    reveal,
  } = useLibraryAddonItemState({ addon, namePreference, forceShowHiddenCards });

  return (
    <div
      className="l4a-list-row"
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
        className="l4a-blur-row-inner"
        inert={cardFilter.blurWholeCard || undefined}
        aria-hidden={cardFilter.blurWholeCard || undefined}
      >
        <Checkbox
          checked={selected}
          label={displayName}
          onChange={() => onToggleSelect(addon.id)}
        />
        <div className="l4a-list-thumb">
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
          <button
            type="button"
            className="l4a-card-trigger"
            onClick={() => {
              if (batchMode) onToggleSelect(addon.id);
              else onSelectAddon(addon);
            }}
          >
            <div className="l4a-row-wrap" style={{ gap: 6 }}>
              {priorityRank !== null && (
                <span
                  className="md-pill md-mono"
                  data-tone={priorityRank === 1 ? 'primary' : 'secondary'}
                >
                  #{priorityRank}
                </span>
              )}
              <span className="md-title-small l4a-truncate">{displayName}</span>
              <AddonStatusPills
                addon={addon}
                cardFilter={cardFilter}
                verdict={verdict}
                variant="list"
              />
            </div>
            <div className="l4a-addon-meta">
              <span className="l4a-truncate">{authorText}</span>
              <span>·</span>
              <span>{formatBytes(addon.fileSize)}</span>
              {addon.workshopId && (
                <>
                  <span>·</span>
                  <span className="md-mono">#{addon.workshopId}</span>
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
          {!shouldRedactAddonContentTags(cardFilter) && (
            <ContentTagChips
              tags={addon.contentTags}
              useIdiomaticWeaponNames={useIdiomaticWeaponNames}
              maxVisible={3}
              compact
              interactive={Boolean(onSelectContentTag)}
              activeTag={activeContentTag}
              onSelectTag={onSelectContentTag}
              onOverflowClick={() => onSelectAddon(addon)}
            />
          )}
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
          {addon.primaryDir && (
            <span className="md-pill l4a-list-dir-pill" data-tone="surface">
              {addon.primaryDir === 'loading'
                ? t('library.loadingDir')
                : t('library.workshopDir')}
            </span>
          )}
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
      </div>
    </div>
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
