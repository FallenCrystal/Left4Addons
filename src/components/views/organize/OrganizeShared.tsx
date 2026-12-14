import type { CSSProperties, MouseEvent as ReactMouseEvent, ReactNode } from 'react';
import { useId } from 'react';
import { useTranslation } from 'react-i18next';
import {
  ArrowUpCircle,
  CircleDot,
  Copy,
  Dices,
  Download,
  EyeOff,
  Folder,
  FolderInput,
  FolderOpen,
  Link2,
  Map as MapIcon,
  MoreVertical,
  Tag,
} from 'lucide-react';
import type { AddonNamePreference, AddonSummary, BundleRecord, FolderMode } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import type { LiveDownloadState } from '../../../state/useAppController';
import {
  addonFilterKey,
  buildFilteredBundleMaps,
  formatRedactedAddonLabel,
  getCardSearchRedaction,
  getFilteredAddonFallbackCover,
  resolveLibraryAddonCardFilter,
  type FilteredBundleMapItem,
} from '../../../utils/contentFilter';
import { formatAddonDisplayName, formatBundleMemberLabel, formatBytes } from '../../../utils/format';
import { AddonCover } from '../../m3/AddonCover';
import { ContentTagChips } from '../../m3/ContentTagChips';
import { FilterCardOverlay, FilterStatusPills } from '../../m3/ContentFilterIndicators';
import {
  Button,
  FilterChip,
  IconButton,
  SearchField,
  SideSheet,
  Switch,
  Tabs,
} from '../../m3/primitives';
import {
  isRemoteUnavailable,
  resolveFilteredBundleContentTags,
  resolveLibraryMetadataTitle,
  summarizeBundle,
  type BundleSummaryInfo,
} from '../library/helpers';
import {
  resolveBundleCardState,
  usePrioritizeFilterKeys,
  type MemberRowBadge,
} from './helpers';
import type { FolderBadgeInfo } from './treeHelpers';

export function FolderModeIcon({
  mode,
  open = false,
  size = 15,
}: {
  mode: FolderMode;
  open?: boolean;
  size?: number;
}) {
  const style = { flexShrink: 0 };
  if (mode === 'single') return <CircleDot size={size} style={style} />;
  if (mode === 'single_random') return <Dices size={size} style={style} />;
  if (mode === 'lockstep') return <Link2 size={size} style={style} />;
  return open ? <FolderOpen size={size} style={style} /> : <Folder size={size} style={style} />;
}

export function FolderBadgeChip({
  badge,
  active = false,
  tooltip,
  onClick,
}: {
  badge: FolderBadgeInfo;
  active?: boolean;
  tooltip: string;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      className="l4a-folder-badge"
      data-active={active ? 'true' : 'false'}
      data-tooltip={tooltip}
      aria-label={tooltip}
      style={{ '--folder-accent': badge.color || undefined } as CSSProperties}
      onClick={(e) => {
        e.stopPropagation();
        onClick();
      }}
    >
      <FolderModeIcon mode={badge.mode} size={11} />
      <span className="l4a-truncate">{badge.pathLabel}</span>
    </button>
  );
}

export function SheetFolderSection({
  badge,
  busy,
  gap = 6,
  onMove,
  onRemove,
}: {
  badge?: FolderBadgeInfo | null;
  busy: boolean;
  gap?: number;
  onMove: () => void;
  onRemove?: () => void;
}) {
  const { t } = useTranslation();
  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap }}>
      <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
        <span
          className="md-label-medium"
          style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
        >
          {t('detail.folder')}
        </span>
        <IconButton
          size="sm"
          label={t('library.moveToFolder')}
          disabled={busy}
          onClick={onMove}
        >
          <FolderInput size={16} />
        </IconButton>
      </div>
      <div className="md-chip-row">
        {!badge ? (
          <span
            className="md-body-small"
            style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
          >
            {t('detail.noFolder')}
          </span>
        ) : (
          <FilterChip
            label={badge.pathLabel}
            tone="surface"
            disabled={busy}
            icon={
              <span
                style={{
                  display: 'inline-flex',
                  color: badge.color || 'var(--md-sys-color-primary)',
                }}
              >
                <FolderModeIcon mode={badge.mode} size={13} />
              </span>
            }
            onClick={onMove}
            onRemove={onRemove}
          />
        )}
      </div>
    </div>
  );
}

export function BundleMapsList({
  maps,
  onCopy,
}: {
  maps: readonly FilteredBundleMapItem[];
  onCopy: (code: string) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="l4a-list">
      {maps.map((entry, idx) => {
        const { map: m, coverMode, redactText } = entry;
        const mapTitle = redactText ? m.code : m.name;
        return (
          <div
            key={`${m.code}-${idx}`}
            className="l4a-list-row"
            style={{ minHeight: 56, cursor: 'default' }}
          >
            {m.imagePath && (
              <div className="l4a-list-thumb">
                <AddonCover
                  compact
                  src={m.imagePath}
                  title={mapTitle}
                  category="Map"
                  filterMode={coverMode}
                  evaluation={entry}
                />
              </div>
            )}
            <div className="l4a-list-main">
              <span className="md-title-small">{mapTitle}</span>
              <span
                className="md-body-small md-mono"
                style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
              >
                {m.code}
              </span>
            </div>
            <Button
              variant="tonal"
              size="sm"
              icon={<Copy size={13} />}
              title={t('detail.copyMapCode')}
              aria-label={`${t('detail.copyMapCode')} ${m.code}`}
              onClick={() => onCopy(m.code)}
            >
              {t('common.copy')}
            </Button>
          </div>
        );
      })}
    </div>
  );
}

export function OrganizeSearchField({
  value,
  placeholder,
  onChange,
}: {
  value: string;
  placeholder: string;
  onChange: (next: string) => void;
}) {
  const { t } = useTranslation();
  return (
    <SearchField
      value={value}
      onChange={onChange}
      placeholder={placeholder}
      ariaLabel={t('common.search')}
      clearLabel={t('common.clear')}
      className="l4a-pane-search"
      stopContextMenu
    />
  );
}

export function OrganizePaneHero({
  icon,
  accentColor,
  title,
  titleClassName = 'md-title-medium',
  pills,
  subtitle,
  meta,
  extra,
  actions,
  moreLabel,
  onContextMenu,
  onOpenMenu,
}: {
  icon: ReactNode;
  accentColor?: string;
  title: string;
  titleClassName?: string;
  pills?: ReactNode;
  subtitle?: ReactNode;
  meta?: ReactNode;
  extra?: ReactNode;
  actions?: ReactNode;
  moreLabel?: string;
  onContextMenu?: (e: ReactMouseEvent<HTMLElement>) => void;
  onOpenMenu?: (e: ReactMouseEvent<HTMLElement>) => void;
}) {
  const { t } = useTranslation();
  return (
    <div
      className="l4a-pane-hero"
      style={accentColor ? ({ '--folder-accent': accentColor } as CSSProperties) : undefined}
      onContextMenu={onContextMenu}
    >
      <div className="l4a-pane-hero-lead">
        <div className="l4a-hero-avatar" aria-hidden="true">
          {icon}
        </div>
        <div className="l4a-pane-hero-main">
          <div className="l4a-row-wrap" style={{ gap: 8 }}>
            <h2 className={`${titleClassName} l4a-truncate`}>{title}</h2>
            {pills}
          </div>
          {subtitle}
          {meta}
          {extra}
        </div>
      </div>
      {(actions || onOpenMenu) && (
        <div className="l4a-pane-hero-actions">
          {actions}
          {onOpenMenu && (
            <IconButton
              size="sm"
              label={moreLabel ?? t('organize.contextMenuLabel')}
              onClick={onOpenMenu}
            >
              <MoreVertical size={15} />
            </IconButton>
          )}
        </div>
      )}
    </div>
  );
}

export function OrganizeContextBar({
  icon,
  title,
  countLabel,
  subtitle,
  actions,
  onContextMenu,
}: {
  icon: ReactNode;
  title: string;
  countLabel: string;
  subtitle: string;
  actions?: ReactNode;
  onContextMenu?: (e: ReactMouseEvent<HTMLElement>) => void;
}) {
  return (
    <div className="l4a-context-bar" onContextMenu={onContextMenu}>
      <div className="l4a-context-bar-lead">
        <div className="l4a-context-bar-icon" aria-hidden="true">
          {icon}
        </div>
        <div style={{ minWidth: 0, flex: 1 }}>
          <div className="l4a-row-wrap" style={{ gap: 8 }}>
            <h2 className="md-title-medium">{title}</h2>
            <span className="md-pill" data-tone="secondary">
              {countLabel}
            </span>
          </div>
          <p
            className="md-body-small l4a-truncate"
            style={{ color: 'var(--md-sys-color-on-surface-variant)', margin: '2px 0 0' }}
          >
            {subtitle}
          </p>
        </div>
      </div>
      {actions}
    </div>
  );
}

export function GroupStatusPill({
  summary,
}: {
  summary: Pick<
    BundleSummaryInfo,
    'loading' | 'installed' | 'enabledLoading' | 'allLoadingEnabled' | 'noneLoadingEnabled'
  >;
}) {
  const { t } = useTranslation();

  if (summary.loading.length === 0) {
    if (summary.installed.length > 0) {
      return (
        <span className="md-pill" data-tone="secondary">
          {t('organize.statusWorkshop')}
        </span>
      );
    }
    return (
      <span className="md-pill" data-tone="surface">
        {t('organize.statusEmpty')}
      </span>
    );
  }
  if (summary.allLoadingEnabled) {
    return (
      <span className="md-pill" data-tone="primary">
        {t('organize.statusEnabled')}
      </span>
    );
  }
  if (summary.noneLoadingEnabled) {
    return (
      <span className="md-pill" data-tone="surface">
        {t('organize.statusDisabled')}
      </span>
    );
  }
  return (
    <span className="md-pill" data-tone="tertiary">
      {t('organize.statusPartial', {
        enabled: summary.enabledLoading.length,
        total: summary.loading.length,
      })}
    </span>
  );
}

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

export interface BundleSheetRenderContext {
  bundle: BundleRecord;
  sheetTitle: string;
  summary: BundleSummaryInfo;
  allMembers: AddonSummary[];
  visibleMembers: AddonSummary[];
  hiddenMemberCount: number;
  loadingIds: string[];
  workshopIds: string[];
}

export function BundleSheetBase({
  bundle,
  addonsById,
  namePreference,
  useIdiomaticWeaponNames = true,
  busy,
  activeTab,
  onTabChange,
  forceShowHiddenCards = false,
  priorityOwner,
  folderBadge,
  liveDownloads,
  showDirInMeta = true,
  closeOnSelectAddon = false,
  onMoveToFolder,
  onRemoveFromFolder,
  onSelectContentTag,
  onClose,
  onSelectAddon,
  onToggleSingle,
  onDownloadItem,
  onOpenInFileManager,
  onCopy,
  renderHeaderTrailing,
  renderSummaryRow,
  renderFooter,
}: {
  bundle: BundleRecord | null;
  addonsById: ReadonlyMap<string, AddonSummary>;
  namePreference: AddonNamePreference;
  useIdiomaticWeaponNames?: boolean;
  busy: boolean;
  activeTab: 'members' | 'maps';
  onTabChange: (tab: 'members' | 'maps') => void;
  forceShowHiddenCards?: boolean;
  priorityOwner: string;
  folderBadge?: FolderBadgeInfo | null;
  liveDownloads?: Record<string, LiveDownloadState>;
  showDirInMeta?: boolean;
  closeOnSelectAddon?: boolean;
  onMoveToFolder?: (addonIds: string[]) => void;
  onRemoveFromFolder?: (addonIds: string[]) => void;
  onSelectContentTag?: (tag: string) => void;
  onClose: () => void;
  onSelectAddon: (addon: AddonSummary) => void;
  onToggleSingle: (addon: AddonSummary, enabled: boolean) => void;
  onDownloadItem?: (workshopId: string, title?: string) => void;
  onOpenInFileManager: (path: string) => void;
  onCopy: (text: string) => void;
  renderHeaderTrailing?: (ctx: BundleSheetRenderContext) => ReactNode;
  renderSummaryRow: (ctx: BundleSheetRenderContext) => ReactNode;
  renderFooter?: (ctx: BundleSheetRenderContext) => ReactNode;
}) {
  const { t } = useTranslation();
  const bundleTabsId = useId();
  const filterCtx = useContentFilterContext();

  const allMembers = bundle
    ? bundle.memberAddonIds
        .map((id) => addonsById.get(id))
        .filter((a): a is AddonSummary => Boolean(a))
    : [];
  const visibleMembers = allMembers.filter(
    (m) => !resolveLibraryAddonCardFilter(m, filterCtx, { forceShowHiddenCards }).hiddenCard,
  );
  usePrioritizeFilterKeys(
    forceShowHiddenCards ? allMembers : visibleMembers,
    bundle ? priorityOwner : '',
    { urgent: true },
  );

  const hiddenMemberCount = allMembers.length - visibleMembers.length;
  const summary = bundle ? summarizeBundle(visibleMembers) : null;
  const bundleCardState = bundle
    ? resolveBundleCardState(bundle, visibleMembers, allMembers, filterCtx, t, {
        forceShowHiddenCards,
      })
    : null;
  const sheetTitle = bundleCardState?.displayName ?? '';
  const bundleContentTags = bundleCardState
    ? resolveFilteredBundleContentTags(
        visibleMembers,
        bundleCardState.coverPres,
        filterCtx,
        forceShowHiddenCards,
      )
    : [];
  const filteredMaps = bundle
    ? buildFilteredBundleMaps(bundle, visibleMembers, allMembers, filterCtx)
    : [];
  const hasBundleMaps = filteredMaps.length > 0;
  const effectiveTab: 'members' | 'maps' = hasBundleMaps ? activeTab : 'members';

  const renderCtx: BundleSheetRenderContext | null =
    bundle && summary
      ? {
          bundle,
          sheetTitle,
          summary,
          allMembers,
          visibleMembers,
          hiddenMemberCount,
          loadingIds: summary.loading.map((m) => m.id),
          workshopIds: summary.workshopInstalled.map((m) => m.id),
        }
      : null;

  return (
    <SideSheet
      open={Boolean(bundle)}
      title={sheetTitle}
      onClose={onClose}
      headerTrailing={renderCtx ? renderHeaderTrailing?.(renderCtx) : undefined}
      footer={renderCtx ? renderFooter?.(renderCtx) : undefined}
    >
      {renderCtx && (
        <>
          {hasBundleMaps && (
            <Tabs
              compact
              idPrefix={bundleTabsId}
              value={effectiveTab}
              onChange={onTabChange}
              tabs={[
                {
                  value: 'members',
                  label: t('organize.members'),
                  count: visibleMembers.length,
                },
                {
                  value: 'maps',
                  label: t('detail.maps'),
                  count: filteredMaps.length,
                },
              ]}
            />
          )}

          <div
            className="md-sheet-body"
            role={hasBundleMaps ? 'tabpanel' : undefined}
            id={hasBundleMaps ? `${bundleTabsId}-panel-${effectiveTab}` : undefined}
            aria-labelledby={hasBundleMaps ? `${bundleTabsId}-tab-${effectiveTab}` : undefined}
          >
            {effectiveTab === 'members' ? (
              <>
                {renderSummaryRow(renderCtx)}

                {bundleContentTags.length > 0 && (
                  <div className="l4a-detail-tags-section">
                    <span className="l4a-detail-tags-label">
                      <Tag size={12} />
                      {t('detail.detectedContent')}
                    </span>
                    <ContentTagChips
                      tags={bundleContentTags}
                      useIdiomaticWeaponNames={useIdiomaticWeaponNames}
                      interactive={Boolean(onSelectContentTag)}
                      selectionMode="action"
                      onSelectTag={
                        onSelectContentTag
                          ? (tag) => {
                              onClose();
                              onSelectContentTag(tag);
                            }
                          : undefined
                      }
                    />
                  </div>
                )}

                {onMoveToFolder && (
                  <SheetFolderSection
                    badge={folderBadge}
                    busy={busy}
                    onMove={() => onMoveToFolder(renderCtx.bundle.memberAddonIds)}
                    onRemove={
                      onRemoveFromFolder && folderBadge
                        ? () => onRemoveFromFolder(renderCtx.bundle.memberAddonIds)
                        : undefined
                    }
                  />
                )}

                <div className="l4a-list">
                  {visibleMembers.length === 0 ? (
                    <div
                      style={{
                        padding: 20,
                        textAlign: 'center',
                        color: 'var(--md-sys-color-on-surface-variant)',
                      }}
                    >
                      {t('common.empty')}
                    </div>
                  ) : (
                    visibleMembers.map((member, idx) => (
                      <OrganizeMemberRow
                        key={member.id}
                        addon={member}
                        namePreference={namePreference}
                        busy={busy}
                        displayLabel={formatBundleMemberLabel(
                          member,
                          visibleMembers,
                          namePreference,
                          renderCtx.bundle.name,
                        )}
                        indexBadge={idx + 1}
                        showFileName
                        showDirInMeta={showDirInMeta}
                        forceShowHiddenCards={forceShowHiddenCards}
                        liveDownload={
                          member.workshopId ? liveDownloads?.[member.workshopId] : undefined
                        }
                        onDownloadItem={onDownloadItem}
                        onSelectAddon={(m) => {
                          if (closeOnSelectAddon) onClose();
                          onSelectAddon(m);
                        }}
                        onOpenInFileManager={onOpenInFileManager}
                        onToggleSingle={onToggleSingle}
                      />
                    ))
                  )}
                </div>
              </>
            ) : (
              <BundleMapsList maps={filteredMaps} onCopy={onCopy} />
            )}
          </div>
        </>
      )}
    </SideSheet>
  );
}

export function HiddenMemberCountPill({ count }: { count: number }) {
  const { t } = useTranslation();
  if (count <= 0) return null;
  return (
    <span className="md-pill" data-tone="surface">
      <EyeOff size={12} />
      {t('filter.filteredCount', { count })}
    </span>
  );
}
