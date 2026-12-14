import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import {
  AlertTriangle,
  ArrowUpCircle,
  CloudOff,
  Download,
  Folder,
  FolderOpen,
  Layers,
  Map as MapIcon,
  ShieldCheck,
  Store,
} from 'lucide-react';
import type { AddonDirType, AddonNamePreference, AddonSummary } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import type { LiveDownloadState } from '../../../state/useAppController';
import type { BundleCoverPresentation, resolveLibraryAddonCardFilter } from '../../../utils/contentFilter';
import { formatBytes } from '../../../utils/format';
import { AddonCover } from '../../m3/AddonCover';
import { ContentTagChips } from '../../m3/ContentTagChips';
import {
  FilterFailureBadge,
  FilterStatusPills,
  FilterableItemFrame,
  RevealedDescription,
} from '../../m3/ContentFilterIndicators';
import { Button, Checkbox, IconButton, LinearProgress, Switch } from '../../m3/primitives';
import { FolderBadgeChip } from '../organize/OrganizeShared';
import {
  isRemoteUnavailable,
  resolveLibraryMetadataTitle,
  type BundleSummaryInfo,
  type LibraryDisplayItem,
} from './helpers';
import {
  useLibraryAddonItemState,
  useLibraryBundleItemState,
  type LibraryFolderBadgeInfo,
  type LibraryItemsViewProps,
} from './useLibraryItemState';

export function PriorityRankPill({ rank }: { rank: number | null }) {
  if (rank === null) return null;
  return (
    <span className="md-pill md-mono" data-tone={rank === 1 ? 'primary' : 'secondary'}>
      #{rank}
    </span>
  );
}

export function LibraryMetaLine({
  authorText,
  fileSize,
  mapsCount = 0,
  workshopId,
  compact = false,
}: {
  authorText: string;
  fileSize: number;
  mapsCount?: number;
  workshopId?: string | null;
  compact?: boolean;
}) {
  return (
    <div className="l4a-addon-meta">
      <span className="l4a-truncate">{authorText}</span>
      <span>·</span>
      <span style={compact ? undefined : { flexShrink: 0 }}>{formatBytes(fileSize)}</span>
      {mapsCount > 0 && (
        <>
          <span>·</span>
          <span style={{ flexShrink: compact ? undefined : 0, display: 'inline-flex', alignItems: 'center', gap: 3 }}>
            <MapIcon size={compact ? 11 : 12} />
            {mapsCount}
          </span>
        </>
      )}
      {workshopId && (
        <>
          <span>·</span>
          <span className="md-mono">#{workshopId}</span>
        </>
      )}
    </div>
  );
}

export function LibraryDirPill({ dir, showIcon = false, className }: { dir?: AddonDirType | null; showIcon?: boolean; className?: string }) {
  const { t } = useTranslation();
  if (!dir) return null;
  return (
    <span className={className ? `md-pill ${className}` : 'md-pill'} data-tone="surface">
      {showIcon && (dir === 'loading' ? <Folder size={11} /> : <Store size={11} />)}
      {t(dir === 'loading' ? 'library.loadingDir' : 'library.workshopDir')}
    </span>
  );
}

export function LibraryCardContentTags({
  tags,
  useIdiomaticWeaponNames = true,
  activeTag,
  onSelectTag,
  onOverflowClick,
}: {
  tags?: readonly string[];
  useIdiomaticWeaponNames?: boolean;
  activeTag?: string;
  onSelectTag?: (tag: string) => void;
  onOverflowClick: () => void;
}) {
  if (!tags?.length) return null;
  return (
    <ContentTagChips
      tags={tags}
      useIdiomaticWeaponNames={useIdiomaticWeaponNames}
      maxVisible={3}
      compact
      interactive={Boolean(onSelectTag)}
      activeTag={activeTag}
      onSelectTag={onSelectTag}
      onOverflowClick={onOverflowClick}
    />
  );
}

export function BundlePartialStatusPill({ visibleSummary }: { visibleSummary: BundleSummaryInfo }) {
  const { t } = useTranslation();
  if (visibleSummary.loading.length === 0 || visibleSummary.allLoadingEnabled) return null;
  return (
    <span className="md-pill" data-tone={visibleSummary.noneLoadingEnabled ? 'surface' : 'tertiary'}>
      {visibleSummary.noneLoadingEnabled
        ? t('common.disabled')
        : t('organize.statusPartial', { enabled: visibleSummary.enabledLoading.length, total: visibleSummary.loading.length })}
    </span>
  );
}

export function BundleStatusPills({
  coverPres,
  partsCount,
  summary,
  iconSize = 12,
  visibleSummaryForPartial,
}: {
  coverPres: BundleCoverPresentation;
  partsCount: number;
  summary: BundleSummaryInfo;
  iconSize?: number;
  visibleSummaryForPartial?: BundleSummaryInfo;
}) {
  const { t } = useTranslation();
  return (
    <>
      <FilterFailureBadge state={coverPres} />
      <span className="md-pill" data-tone="secondary">
        <Layers size={iconSize} />
        {t('library.bundleParts', { count: partsCount })}
      </span>
      {summary.hasDummyBypass && (
        <span className="md-pill" data-tone="primary">
          <ShieldCheck size={iconSize} />
        </span>
      )}
      {summary.updateAvailable && (
        <span className="md-pill" data-tone="tertiary">
          <ArrowUpCircle size={iconSize} />
        </span>
      )}
      {summary.removedUpstream && (
        <span className="md-pill" data-tone="error">
          <CloudOff size={iconSize} />
        </span>
      )}
      {visibleSummaryForPartial && <BundlePartialStatusPill visibleSummary={visibleSummaryForPartial} />}
    </>
  );
}

export function BundleTrailingControls({
  firstPath,
  loadingIds,
  allLoadingEnabled,
  busy,
  label,
  onOpenInFileManager,
  onBatchToggle,
}: {
  firstPath?: string;
  loadingIds: string[];
  allLoadingEnabled: boolean;
  busy: boolean;
  label: string;
  onOpenInFileManager: (path: string) => void;
  onBatchToggle: (addonIds: string[], enabled: boolean) => void;
}) {
  const { t } = useTranslation();
  return (
    <>
      {firstPath && (
        <IconButton
          size="sm"
          label={t('common.openInExplorer')}
          onClick={(e) => {
            e.stopPropagation();
            onOpenInFileManager(firstPath);
          }}
        >
          <FolderOpen size={15} />
        </IconButton>
      )}
      {loadingIds.length > 0 && (
        <Switch compact checked={allLoadingEnabled} disabled={busy} label={label} onChange={(next) => onBatchToggle(loadingIds, next)} />
      )}
    </>
  );
}

export function AddonStatusPills({
  addon,
  cardFilter,
  verdict,
  variant,
}: {
  addon: AddonSummary;
  cardFilter: ReturnType<typeof resolveLibraryAddonCardFilter>;
  verdict: ReturnType<typeof useContentFilterContext>['verdicts'][string];
  variant: 'grid' | 'list';
}) {
  const { t } = useTranslation();
  const iconSize = variant === 'grid' ? 12 : 11;
  const installed = addon.installState === 'installed';
  return (
    <>
      <FilterStatusPills state={cardFilter} verdict={verdict} withExclusionPrefix />
      {addon.hasDummyBypass && (
        <span className="md-pill" data-tone="primary">
          <ShieldCheck size={iconSize} />
        </span>
      )}
      {addon.updateAvailable && (
        <span className="md-pill" data-tone="tertiary">
          <ArrowUpCircle size={iconSize} />
        </span>
      )}
      {variant === 'grid' ? (
        <>
          {isRemoteUnavailable(addon) && (
            <span className="md-pill" data-tone="error">
              <CloudOff size={12} />
              {addon.remoteStatus === 'private_or_unavailable' && t('library.privateUpstream')}
            </span>
          )}
          {addon.installState === 'uninstalled_known' && (
            <span className="md-pill" data-tone="surface">
              {t('library.uninstalledKnown')}
            </span>
          )}
          {addon.installState === 'missing_file' && (
            <span className="md-pill" data-tone="error">
              <AlertTriangle size={12} />
              {t('library.missingFile')}
            </span>
          )}
        </>
      ) : (
        <>
          {isRemoteUnavailable(addon) && (
            <span className="md-pill" data-tone="error">
              <CloudOff size={11} />
            </span>
          )}
          {addon.installState === 'missing_file' && (
            <span className="md-pill" data-tone="error">
              {t('library.missingFile')}
            </span>
          )}
          {installed && !addon.enabled && (
            <span className="md-pill" data-tone="surface">
              {t('common.disabled')}
            </span>
          )}
        </>
      )}
    </>
  );
}

export function AddonActionControls({
  addon,
  namePreference,
  displayName,
  dl,
  busy,
  wrapInstalled = false,
  onOpenInFileManager,
  onToggleSingle,
  onDownloadItem,
}: {
  addon: AddonSummary;
  namePreference: AddonNamePreference;
  displayName: string;
  dl?: LiveDownloadState;
  busy: boolean;
  wrapInstalled?: boolean;
  onOpenInFileManager: (path: string) => void;
  onToggleSingle: (addon: AddonSummary, enabled: boolean) => void;
  onDownloadItem: (workshopId: string, title?: string) => void;
}) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  if (addon.installState === 'installed') {
    const inner = (
      <>
        {addon.currentPath && (
          <IconButton
            size="sm"
            label={t('common.openInExplorer')}
            onClick={(e) => {
              e.stopPropagation();
              onOpenInFileManager(addon.currentPath!);
            }}
          >
            <FolderOpen size={15} />
          </IconButton>
        )}
        <Switch compact checked={addon.enabled} disabled={busy} label={displayName} onChange={(next) => onToggleSingle(addon, next)} />
      </>
    );
    return wrapInstalled ? (
      <div className="l4a-row-wrap" style={{ gap: 6, flexWrap: 'nowrap' }}>
        {inner}
      </div>
    ) : (
      inner
    );
  }
  if (addon.workshopId && !isRemoteUnavailable(addon)) {
    return (
      <Button
        variant="tonal"
        size="sm"
        disabled={Boolean(dl)}
        icon={<Download size={13} />}
        onClick={() => onDownloadItem(addon.workshopId!, resolveLibraryMetadataTitle(addon, namePreference, filterCtx))}
      >
        {dl ? (dl.cancelling ? t('common.cancelling') : `${dl.percent}%`) : t('common.download')}
      </Button>
    );
  }
  return null;
}

interface ItemShellProps {
  layout: 'grid' | 'list';
  gridClassName?: string;
  selected: boolean;
  muted: boolean;
  showBatchBar?: boolean;
  filterState: Parameters<typeof FilterableItemFrame>[0]['state'];
  cover: Parameters<typeof AddonCover>[0];
  displayName: string;
  priorityRank: number | null;
  statusPills: ReactNode;
  metaLine: ReactNode;
  folderBadge: LibraryFolderBadgeInfo | null;
  ctx: LibraryItemsViewProps;
  contentTags?: readonly string[];
  onOverflowClick: () => void;
  onOpenOrSelect: () => void;
  onRevealAction: () => void;
  onToggleCheckbox: () => void;
  progress?: ReactNode;
  descriptionNode?: ReactNode;
  gridFooterLeft?: ReactNode;
  gridFooterRight?: ReactNode;
  listTrailingPreFolder?: ReactNode;
  listDir?: AddonDirType | null;
  listTrailingControls?: ReactNode;
}

function LibraryItemShell({
  layout,
  gridClassName = 'md-card',
  selected,
  muted,
  showBatchBar = false,
  filterState,
  cover,
  displayName,
  priorityRank,
  statusPills,
  metaLine,
  folderBadge,
  ctx,
  contentTags,
  onOverflowClick,
  onOpenOrSelect,
  onRevealAction,
  onToggleCheckbox,
  progress,
  descriptionNode,
  gridFooterLeft,
  gridFooterRight,
  listTrailingPreFolder,
  listDir,
  listTrailingControls,
}: ItemShellProps) {
  const { t } = useTranslation();
  const folderChip = folderBadge ? (
    <FolderBadgeChip
      badge={folderBadge}
      tooltip={t('organize.openFolder', { name: folderBadge.pathLabel })}
      onClick={() => ctx.onOpenFolder?.(folderBadge.id)}
    />
  ) : null;
  const tagsNode = (
    <LibraryCardContentTags
      tags={contentTags}
      useIdiomaticWeaponNames={ctx.useIdiomaticWeaponNames ?? true}
      activeTag={ctx.activeContentTag}
      onSelectTag={ctx.onSelectContentTag}
      onOverflowClick={onOverflowClick}
    />
  );

  if (layout === 'list') {
    return (
      <FilterableItemFrame
        as="div"
        className="l4a-list-row"
        innerClassName="l4a-blur-row-inner"
        selected={selected}
        muted={muted}
        state={filterState}
        onReveal={onRevealAction}
      >
        <Checkbox checked={selected} label={displayName} onChange={onToggleCheckbox} />
        <div className="l4a-list-thumb" style={{ cursor: 'pointer' }} onClick={onOpenOrSelect}>
          <AddonCover compact {...cover} />
        </div>
        <div className="l4a-list-main">
          <button type="button" className="l4a-card-trigger" onClick={onOpenOrSelect}>
            <div className="l4a-row-wrap" style={{ gap: 6 }}>
              <PriorityRankPill rank={priorityRank} />
              <span className="md-title-small l4a-truncate">{displayName}</span>
              {statusPills}
            </div>
            {metaLine}
            {descriptionNode}
          </button>
          {tagsNode}
        </div>
        <div className="l4a-list-trailing">
          {listTrailingPreFolder}
          {folderChip}
          <LibraryDirPill dir={listDir} className="l4a-list-dir-pill" />
          {listTrailingControls}
        </div>
      </FilterableItemFrame>
    );
  }

  return (
    <FilterableItemFrame
      className={gridClassName}
      clickable
      selected={selected}
      muted={muted}
      state={filterState}
      onReveal={onRevealAction}
    >
      <div className="l4a-addon-cover-wrap">
        <div className="l4a-card-trigger" style={{ height: '100%' }} onClick={onOpenOrSelect}>
          <AddonCover {...cover} />
        </div>
        <div className="l4a-cover-overlay-top">
          <div className="l4a-card-check" data-visible={showBatchBar || selected ? 'true' : 'false'}>
            <Checkbox checked={selected} label={displayName} onChange={onToggleCheckbox} />
          </div>
          <div className="l4a-status-pills">
            <PriorityRankPill rank={priorityRank} />
            {statusPills}
          </div>
        </div>
      </div>
      {progress}
      <div className="l4a-addon-card-body">
        <button type="button" className="l4a-card-trigger" onClick={onOpenOrSelect}>
          <div className="l4a-addon-title">{displayName}</div>
        </button>
        {metaLine}
        {folderChip && <div className="l4a-card-folder-row">{folderChip}</div>}
        {tagsNode}
        {descriptionNode}
        <div className="l4a-addon-card-footer">
          {gridFooterLeft}
          {gridFooterRight}
        </div>
      </div>
    </FilterableItemFrame>
  );
}

export function LibraryAddonItem({
  layout,
  addon,
  ctx,
  folderBadge,
  priorityRank = null,
  showBatchBar = false,
}: {
  layout: 'grid' | 'list';
  addon: AddonSummary;
  ctx: LibraryItemsViewProps;
  folderBadge: LibraryFolderBadgeInfo | null;
  priorityRank?: number | null;
  showBatchBar?: boolean;
}) {
  const { t } = useTranslation();
  const selected = ctx.validSelectedIds.has(addon.id);
  const dl = addon.workshopId ? ctx.liveDownloads[addon.workshopId] : undefined;
  const { verdict, cardFilter, fallbackCoverSrc, displayName, authorText, description, contentTags, installed, reveal } =
    useLibraryAddonItemState({
      addon,
      namePreference: ctx.namePreference,
      forceShowHiddenCards: ctx.forceShowHiddenCards ?? false,
    });
  const openOrSelect = () => (ctx.batchMode ? ctx.onToggleSelect(addon.id) : ctx.onSelectAddon(addon));
  const actionControls = (
    <AddonActionControls
      addon={addon}
      namePreference={ctx.namePreference}
      displayName={displayName}
      dl={dl}
      busy={ctx.busy}
      wrapInstalled={layout === 'grid'}
      onOpenInFileManager={ctx.onOpenInFileManager}
      onToggleSingle={ctx.onToggleSingle}
      onDownloadItem={ctx.onDownloadItem}
    />
  );
  const inspectBtn = cardFilter.isBlurCardRevealed && (
    <Button variant="text" size="sm" onClick={() => ctx.onSelectAddon(addon)}>
      {t('common.inspect')}
    </Button>
  );

  return (
    <LibraryItemShell
      layout={layout}
      selected={selected}
      muted={installed && !addon.enabled}
      showBatchBar={showBatchBar}
      filterState={cardFilter}
      cover={{
        src: addon.coverImage,
        fallbackSrc: fallbackCoverSrc,
        title: displayName,
        category: addon.categories[0],
        filterMode: cardFilter.coverMode,
        evaluation: cardFilter,
      }}
      displayName={displayName}
      priorityRank={priorityRank}
      statusPills={<AddonStatusPills addon={addon} cardFilter={cardFilter} verdict={verdict} variant={layout} />}
      metaLine={
        <LibraryMetaLine
          authorText={authorText}
          fileSize={addon.fileSize}
          mapsCount={layout === 'grid' ? addon.maps.length : undefined}
          workshopId={layout === 'list' ? addon.workshopId : undefined}
          compact={layout === 'list'}
        />
      }
      folderBadge={folderBadge}
      ctx={ctx}
      contentTags={contentTags}
      onOverflowClick={() => ctx.onSelectAddon(addon)}
      onOpenOrSelect={openOrSelect}
      onRevealAction={() => (ctx.batchMode ? ctx.onToggleSelect(addon.id) : reveal())}
      onToggleCheckbox={() => ctx.onToggleSelect(addon.id)}
      progress={dl && <LinearProgress value={dl.percent} indeterminate={dl.cancelling || dl.percent === 0} label={displayName} />}
      descriptionNode={
        <RevealedDescription state={cardFilter} description={description} showWhenUnrevealed={layout === 'grid'} />
      }
      gridFooterLeft={
        <div className="l4a-row-wrap" style={{ gap: 6 }}>
          <LibraryDirPill dir={addon.primaryDir} showIcon />
          {installed && !addon.enabled && (
            <span className="md-pill" data-tone="surface">
              {t('common.disabled')}
            </span>
          )}
          {inspectBtn}
        </div>
      }
      gridFooterRight={actionControls}
      listTrailingPreFolder={inspectBtn}
      listDir={addon.primaryDir}
      listTrailingControls={actionControls}
    />
  );
}

export function LibraryBundleItem({
  layout,
  entry,
  ctx,
  folderBadge,
  priorityRank = null,
  showBatchBar = false,
}: {
  layout: 'grid' | 'list';
  entry: Extract<LibraryDisplayItem, { kind: 'bundle' }>;
  ctx: LibraryItemsViewProps;
  folderBadge: LibraryFolderBadgeInfo | null;
  priorityRank?: number | null;
  showBatchBar?: boolean;
}) {
  const { bundle, allMembers, allKnownMembers, visibleMembers } = entry;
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
    validSelectedIds: ctx.validSelectedIds,
    forceShowHiddenCards: ctx.forceShowHiddenCards ?? false,
  });
  const openOrSelect = () =>
    ctx.batchMode ? ctx.onToggleSelectMany(visibleIds) : ctx.onInspectBundle(bundle.id);
  const trailingControls = (
    <BundleTrailingControls
      firstPath={firstPath}
      loadingIds={loadingIds}
      allLoadingEnabled={visibleSummary.allLoadingEnabled}
      busy={ctx.busy}
      label={bundleDisplayName}
      onOpenInFileManager={ctx.onOpenInFileManager}
      onBatchToggle={ctx.onBatchToggle}
    />
  );

  return (
    <LibraryItemShell
      layout={layout}
      gridClassName="md-card l4a-bundle-card"
      selected={selected}
      muted={muted}
      showBatchBar={showBatchBar}
      filterState={coverPres}
      cover={{
        src: coverPres.src,
        fallbackSrc: coverPres.fallbackSrc,
        title: bundleDisplayName,
        category: 'Campaign',
        filterMode: coverPres.coverMode,
        evaluation: coverPres.coverEvaluation,
      }}
      displayName={bundleDisplayName}
      priorityRank={priorityRank}
      statusPills={
        <BundleStatusPills
          coverPres={coverPres}
          partsCount={allMembers.length}
          summary={summary}
          iconSize={layout === 'grid' ? 12 : 11}
          visibleSummaryForPartial={layout === 'list' ? visibleSummary : undefined}
        />
      }
      metaLine={
        <LibraryMetaLine authorText={authorText} fileSize={summary.totalSize} mapsCount={visibleMapsCount} compact={layout === 'list'} />
      }
      folderBadge={folderBadge}
      ctx={ctx}
      contentTags={contentTags}
      onOverflowClick={() => ctx.onInspectBundle(bundle.id)}
      onOpenOrSelect={openOrSelect}
      onRevealAction={() => (ctx.batchMode ? ctx.onToggleSelectMany(visibleIds) : revealAll())}
      onToggleCheckbox={() => ctx.onToggleSelectMany(visibleIds)}
      gridFooterLeft={
        <div className="l4a-row-wrap" style={{ gap: 6 }}>
          <LibraryDirPill dir={visibleSummary.primaryDir} showIcon />
          <BundlePartialStatusPill visibleSummary={visibleSummary} />
        </div>
      }
      gridFooterRight={
        (firstPath || loadingIds.length > 0) && (
          <div className="l4a-row-wrap" style={{ gap: 6, flexWrap: 'nowrap' }}>
            {trailingControls}
          </div>
        )
      }
      listDir={visibleSummary.primaryDir}
      listTrailingControls={trailingControls}
    />
  );
}
