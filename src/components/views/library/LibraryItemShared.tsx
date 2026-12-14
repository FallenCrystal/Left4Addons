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
import type {
  BundleCoverPresentation,
  resolveLibraryAddonCardFilter,
} from '../../../utils/contentFilter';
import { formatBytes } from '../../../utils/format';
import { ContentTagChips } from '../../m3/ContentTagChips';
import { FilterFailureBadge, FilterStatusPills } from '../../m3/ContentFilterIndicators';
import { Button, IconButton, Switch } from '../../m3/primitives';
import {
  isRemoteUnavailable,
  resolveLibraryMetadataTitle,
  type BundleSummaryInfo,
} from './helpers';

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
          <span
            style={{
              flexShrink: compact ? undefined : 0,
              display: 'inline-flex',
              alignItems: 'center',
              gap: 3,
            }}
          >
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

export function LibraryDirPill({
  dir,
  showIcon = false,
  className,
}: {
  dir?: AddonDirType | null;
  showIcon?: boolean;
  className?: string;
}) {
  const { t } = useTranslation();
  if (!dir) return null;
  return (
    <span className={className ? `md-pill ${className}` : 'md-pill'} data-tone="surface">
      {showIcon && (dir === 'loading' ? <Folder size={11} /> : <Store size={11} />)}
      {dir === 'loading' ? t('library.loadingDir') : t('library.workshopDir')}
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
  if (!tags || tags.length === 0) return null;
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

export function BundlePartialStatusPill({
  visibleSummary,
}: {
  visibleSummary: BundleSummaryInfo;
}) {
  const { t } = useTranslation();
  if (visibleSummary.loading.length === 0 || visibleSummary.allLoadingEnabled) return null;
  return (
    <span
      className="md-pill"
      data-tone={visibleSummary.noneLoadingEnabled ? 'surface' : 'tertiary'}
    >
      {visibleSummary.noneLoadingEnabled
        ? t('common.disabled')
        : t('organize.statusPartial', {
            enabled: visibleSummary.enabledLoading.length,
            total: visibleSummary.loading.length,
          })}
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
      {visibleSummaryForPartial && (
        <BundlePartialStatusPill visibleSummary={visibleSummaryForPartial} />
      )}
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
        <Switch
          compact
          checked={allLoadingEnabled}
          disabled={busy}
          label={label}
          onChange={(next) => onBatchToggle(loadingIds, next)}
        />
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
  const remoteUnavailable = isRemoteUnavailable(addon);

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
          {addon.remoteStatus === 'removed' && (
            <span className="md-pill" data-tone="error">
              <CloudOff size={12} />
            </span>
          )}
          {addon.remoteStatus === 'private_or_unavailable' && (
            <span className="md-pill" data-tone="error">
              <CloudOff size={12} />
              {t('library.privateUpstream')}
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
          {remoteUnavailable && (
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
  const installed = addon.installState === 'installed';
  const remoteUnavailable = isRemoteUnavailable(addon);

  if (installed) {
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
        <Switch
          compact
          checked={addon.enabled}
          disabled={busy}
          label={displayName}
          onChange={(next) => onToggleSingle(addon, next)}
        />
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

  if (addon.workshopId && !remoteUnavailable) {
    return (
      <Button
        variant="tonal"
        size="sm"
        disabled={Boolean(dl)}
        icon={<Download size={13} />}
        onClick={() =>
          onDownloadItem(
            addon.workshopId!,
            resolveLibraryMetadataTitle(addon, namePreference, filterCtx),
          )
        }
      >
        {dl
          ? dl.cancelling
            ? t('common.cancelling')
            : `${dl.percent}%`
          : t('common.download')}
      </Button>
    );
  }

  return null;
}
