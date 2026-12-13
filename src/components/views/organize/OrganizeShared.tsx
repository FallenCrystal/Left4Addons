import type { CSSProperties, ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import {
  AlertTriangle,
  CircleDot,
  Copy,
  Dices,
  Folder,
  FolderInput,
  FolderOpen,
  Link2,
  Map as MapIcon,
  Search,
  X,
} from 'lucide-react';
import type { AddonNamePreference, AddonSummary, FolderMode } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import {
  addonFilterKey,
  formatDiagnosticVerdictBadge,
  formatRedactedAddonLabel,
  getFilteredAddonFallbackCover,
  resolveLibraryAddonCardFilter,
  type FilteredBundleMapItem,
} from '../../../utils/contentFilter';
import { formatAddonDisplayName, formatBytes } from '../../../utils/format';
import { AddonCover } from '../../m3/AddonCover';
import { FilterCardOverlay, FilterFailureBadge } from '../../m3/ContentFilterIndicators';
import { Button, FilterChip, IconButton, Switch } from '../../m3/primitives';
import type { BundleSummaryInfo } from '../library/helpers';
import type { MemberRowBadge } from './helpers';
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
  folderLabel,
  folderColor,
  busy,
  gap = 6,
  onMove,
  onRemove,
}: {
  folderLabel?: string | null;
  folderColor?: string;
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
        {!folderLabel ? (
          <span
            className="md-body-small"
            style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
          >
            {t('detail.noFolder')}
          </span>
        ) : (
          <FilterChip
            label={folderLabel}
            tone="surface"
            disabled={busy}
            icon={
              folderColor ? (
                <span
                  style={{
                    width: 8,
                    height: 8,
                    borderRadius: 999,
                    backgroundColor: folderColor,
                  }}
                />
              ) : undefined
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
    <div
      className="md-search-bar l4a-pane-search"
      onContextMenu={(e) => e.stopPropagation()}
    >
      <Search
        size={15}
        style={{ color: 'var(--md-sys-color-on-surface-variant)', flexShrink: 0 }}
      />
      <input
        className="md-search-input"
        value={value}
        onChange={(e) => onChange(e.target.value)}
        placeholder={placeholder}
        aria-label={t('common.search')}
      />
      {value && (
        <IconButton size="sm" label={t('common.clear')} onClick={() => onChange('')}>
          <X size={14} />
        </IconButton>
      )}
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
  includeHiddenAsRedacted?: boolean;
  badge?: MemberRowBadge;
  metaOverride?: ReactNode;
  trailingOverride?: ReactNode;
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
  includeHiddenAsRedacted = false,
  badge,
  metaOverride,
  trailingOverride,
  onSelectAddon,
  onOpenInFileManager,
  onToggleSingle,
}: OrganizeMemberRowProps) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const { verdicts, revealCard } = filterCtx;

  const cardKey = addonFilterKey(addon.id);
  const verdict = verdicts[cardKey];
  const cardFilter = resolveLibraryAddonCardFilter(addon, filterCtx);

  if (cardFilter.hiddenCard && !includeHiddenAsRedacted) {
    return null;
  }

  const installed = addon.installState === 'installed';
  const rawLabel = displayLabel ?? formatAddonDisplayName(addon, namePreference);
  const redactLabel =
    cardFilter.redactTitle ||
    (includeHiddenAsRedacted && (cardFilter.hiddenCard || cardFilter.blurWholeCard));
  const redactAuthor = cardFilter.redactMeta || (includeHiddenAsRedacted && cardFilter.hiddenCard);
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
            <FilterFailureBadge state={cardFilter} />
            {cardFilter.exclusionActive &&
              cardFilter.exclusionDisplayLevel &&
              cardFilter.exclusionDisplayLevel !== 'normal' && (
                <span className="md-pill" data-tone="secondary">
                  {t(`filter.levels.${cardFilter.exclusionDisplayLevel}`)}
                </span>
              )}
            {cardFilter.exclusionInvalidated && (
              <span className="md-pill" data-tone="error">
                <AlertTriangle size={11} />
                {t('filter.exclusionInvalidPill')}
              </span>
            )}
            {cardFilter.showDiagnosticBadge && verdict && (
              <span className="md-pill" data-tone="tertiary">
                {formatDiagnosticVerdictBadge(verdict, cardFilter, {
                  imageTag: t('filter.modImageShort'),
                  textTag: t('filter.modTextShort'),
                })}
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
                {addon.primaryDir && (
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
          ) : (
            <>
              {installed && addon.currentPath && (
                <IconButton
                  size="sm"
                  label={t('common.openInExplorer')}
                  onClick={() => onOpenInFileManager(addon.currentPath!)}
                >
                  <FolderOpen size={15} />
                </IconButton>
              )}
              {installed && onToggleSingle && (
                <Switch
                  compact
                  checked={addon.enabled}
                  disabled={busy}
                  label={resolvedLabel}
                  onChange={(next) => onToggleSingle(addon, next)}
                />
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
