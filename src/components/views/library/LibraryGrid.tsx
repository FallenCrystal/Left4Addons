import { useTranslation } from 'react-i18next';
import { Folder, Map as MapIcon, Store } from 'lucide-react';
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
import { Button, Checkbox, LinearProgress } from '../../m3/primitives';
import { FolderBadgeChip } from '../organize/OrganizeShared';
import { collectBundleContentTags, type LibraryDisplayItem } from './helpers';
import {
  AddonActionControls,
  AddonStatusPills,
  BundlePartialStatusPill,
  BundleStatusPills,
  BundleTrailingControls,
} from './LibraryItemShared';
import {
  useLibraryAddonItemState,
  useLibraryBundleItemState,
  type LibraryFolderBadgeInfo,
  type LibraryItemsViewProps,
} from './useLibraryItemState';

export type { LibraryFolderBadgeInfo };

export interface LibraryGridProps extends LibraryItemsViewProps {
  showBatchBar: boolean;
}

function BundleGridCard({
  entry,
  ctx,
  folderBadge,
  priorityRank = null,
}: {
  entry: Extract<LibraryDisplayItem, { kind: 'bundle' }>;
  ctx: LibraryGridProps;
  folderBadge: LibraryFolderBadgeInfo | null;
  priorityRank?: number | null;
}) {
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

  const handleOpenOrSelect = () => {
    if (batchMode) onToggleSelectMany(visibleIds);
    else onInspectBundle(bundle.id);
  };

  return (
    <article
      className="md-card l4a-bundle-card"
      data-clickable="true"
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
        className="l4a-blur-card-inner"
        inert={coverPres.blurWholeCard || undefined}
        aria-hidden={coverPres.blurWholeCard || undefined}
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
              {priorityRank !== null && (
                <span
                  className="md-pill md-mono"
                  data-tone={priorityRank === 1 ? 'primary' : 'secondary'}
                >
                  #{priorityRank}
                </span>
              )}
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
          <div className="l4a-addon-meta">
            <span className="l4a-truncate">{authorText}</span>
            <span>·</span>
            <span style={{ flexShrink: 0 }}>{formatBytes(summary.totalSize)}</span>
            {visibleMapsCount > 0 && (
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
                  {visibleMapsCount}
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

          <div className="l4a-addon-card-footer">
            <div className="l4a-row-wrap" style={{ gap: 6 }}>
              {visibleSummary.primaryDir && (
                <span className="md-pill" data-tone="surface">
                  {visibleSummary.primaryDir === 'loading' ? (
                    <Folder size={11} />
                  ) : (
                    <Store size={11} />
                  )}
                  {visibleSummary.primaryDir === 'loading'
                    ? t('library.loadingDir')
                    : t('library.workshopDir')}
                </span>
              )}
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
      </div>
    </article>
  );
}

function AddonGridCard({
  addon,
  ctx,
  folderBadge,
  priorityRank = null,
}: {
  addon: AddonSummary;
  ctx: LibraryGridProps;
  folderBadge: LibraryFolderBadgeInfo | null;
  priorityRank?: number | null;
}) {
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
              {priorityRank !== null && (
                <span
                  className="md-pill md-mono"
                  data-tone={priorityRank === 1 ? 'primary' : 'secondary'}
                >
                  #{priorityRank}
                </span>
              )}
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

export function LibraryGrid(props: LibraryGridProps) {
  const { displayItems, getFolderBadge, getPriorityRank } = props;
  return (
    <div className="l4a-grid">
      {displayItems.map((entry) => {
        const folderBadge = getFolderBadge?.(entry) ?? null;
        const priorityRank = getPriorityRank?.(entry) ?? null;
        return entry.kind === 'bundle' ? (
          <BundleGridCard
            key={`bundle:${entry.bundle.id}`}
            entry={entry}
            ctx={props}
            folderBadge={folderBadge}
            priorityRank={priorityRank}
          />
        ) : (
          <AddonGridCard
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
