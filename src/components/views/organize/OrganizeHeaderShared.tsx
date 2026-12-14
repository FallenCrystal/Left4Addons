import type { CSSProperties, MouseEvent as ReactMouseEvent, ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import {
  CircleDot,
  Dices,
  EyeOff,
  Folder,
  FolderInput,
  FolderOpen,
  Link2,
  MoreVertical,
} from 'lucide-react';
import type { FolderMode } from '../../../api/ipc';
import { FilterChip, IconButton, SearchField } from '../../m3/primitives';
import type { BundleSummaryInfo } from '../library/helpers';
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
