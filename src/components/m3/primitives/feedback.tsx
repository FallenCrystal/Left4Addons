import type { ReactNode } from 'react';
import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { M3LoadingIndicator } from '@alerix/m3-loading-indicator/react';
import { X } from 'lucide-react';
import { IconButton } from './actions';

const LOADING_SIZE_PX = { sm: 18, md: 28, lg: 48 } as const;

export function LoadingIndicator({
  size = 'md',
  contained = false,
  label,
}: {
  size?: 'sm' | 'md' | 'lg';
  contained?: boolean;
  label?: string;
}) {
  const paused =
    typeof window !== 'undefined' &&
    typeof window.matchMedia === 'function' &&
    window.matchMedia('(prefers-reduced-motion: reduce)').matches;

  return (
    <span
      className="md-loading-indicator"
      role="progressbar"
      aria-label={label}
      data-size={size}
      data-contained={contained ? 'true' : 'false'}
    >
      <M3LoadingIndicator
        size={LOADING_SIZE_PX[size]}
        sizeRatio={contained ? 0.79 : 0.92}
        color="currentColor"
        paused={paused}
        aria-hidden="true"
        aria-label={undefined}
      />
    </span>
  );
}

export function LinearProgress({
  value,
  indeterminate = false,
  label,
}: {
  value?: number;
  indeterminate?: boolean;
  label?: string;
}) {
  const clamped = Math.max(0, Math.min(100, value ?? 0));
  return (
    <div
      className="md-progress"
      role="progressbar"
      aria-label={label}
      aria-valuenow={indeterminate ? undefined : clamped}
      aria-valuemin={0}
      aria-valuemax={100}
      data-indeterminate={indeterminate ? 'true' : 'false'}
    >
      <div
        className="md-progress-bar"
        style={indeterminate ? undefined : { width: `${clamped}%` }}
      />
    </div>
  );
}

export function EmptyState({
  icon,
  title,
  description,
  action,
}: {
  icon: ReactNode;
  title: string;
  description?: string;
  action?: ReactNode;
}) {
  return (
    <div className="md-empty">
      <div className="md-empty-icon">{icon}</div>
      <div className="md-title-medium">{title}</div>
      {description && (
        <div
          className="md-body-small"
          style={{ color: 'var(--md-sys-color-on-surface-variant)', maxWidth: 460 }}
        >
          {description}
        </div>
      )}
      {action}
    </div>
  );
}

export interface SnackbarData {
  id: number;
  message: string;
  tone?: 'default' | 'error';
  actionLabel?: string;
  onAction?: () => void;
}

export function Snackbar({
  item,
  onClose,
}: {
  item: SnackbarData | null;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [displayed, setDisplayed] = useState<SnackbarData | null>(item);

  if (item && item.id !== displayed?.id) {
    setDisplayed(item);
  }

  useEffect(() => {
    if (item || !displayed) return;
    const timer = window.setTimeout(() => {
      setDisplayed(null);
    }, 200);
    return () => window.clearTimeout(timer);
  }, [item, displayed]);

  const active = item ?? displayed;
  if (!active) return null;

  const tone = active.tone ?? 'default';
  const state = item ? 'open' : 'closing';

  return (
    <div
      key={active.id}
      className="md-snackbar"
      role="status"
      aria-live={tone === 'error' ? 'assertive' : 'polite'}
      data-tone={tone}
      data-state={state}
    >
      <span className="md-snackbar-text">{active.message}</span>
      {active.actionLabel && active.onAction && (
        <button
          type="button"
          className="md-snackbar-action"
          onClick={() => {
            active.onAction?.();
            onClose();
          }}
        >
          {active.actionLabel}
        </button>
      )}
      <IconButton
        label={t('common.dismiss')}
        size="sm"
        onClick={onClose}
        style={{ color: 'inherit' }}
      >
        <X size={16} />
      </IconButton>
    </div>
  );
}

export interface PersistentToastAction {
  label: string;
  variant?: 'primary' | 'subtle';
  disabled?: boolean;
  onClick: () => void;
}

export function PersistentToast({
  open,
  icon,
  message,
  actions,
  onClose,
}: {
  open: boolean;
  icon?: ReactNode;
  message: string;
  actions?: PersistentToastAction[];
  onClose: () => void;
}) {
  const { t } = useTranslation();
  if (!open) return null;

  return (
    <div
      className="md-snackbar md-persistent-toast"
      role="alert"
      aria-live="polite"
      data-tone="default"
      data-state="open"
    >
      {icon && <span className="md-persistent-toast-icon">{icon}</span>}
      <span className="md-snackbar-text">{message}</span>
      {actions && actions.length > 0 && (
        <div className="md-persistent-toast-actions">
          {actions.map((action) => (
            <button
              key={action.label}
              type="button"
              className="md-snackbar-action"
              data-variant={action.variant ?? 'primary'}
              disabled={action.disabled}
              onClick={action.onClick}
            >
              {action.label}
            </button>
          ))}
        </div>
      )}
      <IconButton
        label={t('common.close')}
        size="sm"
        onClick={onClose}
        style={{ color: 'inherit' }}
      >
        <X size={16} />
      </IconButton>
    </div>
  );
}
