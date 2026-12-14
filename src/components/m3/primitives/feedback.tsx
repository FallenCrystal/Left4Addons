import type { ReactNode } from 'react';
import { useEffect, useState, useSyncExternalStore } from 'react';
import { M3LoadingIndicator } from '@alerix/m3-loading-indicator/react';
import { X } from 'lucide-react';
import { IconButton } from './actions';
import { usePrimitiveLabel } from './labels';

const LOADING_SIZE_PX = { sm: 18, md: 28, lg: 48 } as const;
// Match the pre-refactor SVG viewBox ratio (~38/48 = 0.79) and contained 12.5% padding (0.75 * 0.79 ~= 0.60).
const LOADING_SIZE_RATIO = { default: 0.79, contained: 0.6 } as const;

const themeTokenListeners = new Set<() => void>();
let themeTokenObserver: MutationObserver | null = null;

function subscribeThemeTokens(listener: () => void): () => void {
  if (typeof document === 'undefined' || typeof MutationObserver === 'undefined') {
    return () => {};
  }
  themeTokenListeners.add(listener);
  if (!themeTokenObserver) {
    themeTokenObserver = new MutationObserver(() => {
      themeTokenListeners.forEach((fn) => fn());
    });
    themeTokenObserver.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ['data-theme', 'data-seed', 'class', 'style'],
    });
  }
  return () => {
    themeTokenListeners.delete(listener);
    if (themeTokenListeners.size === 0 && themeTokenObserver) {
      themeTokenObserver.disconnect();
      themeTokenObserver = null;
    }
  };
}

function readLoadingColor(contained: boolean): string {
  const fallback = contained ? '#002114' : '#246a4d';
  if (typeof window === 'undefined' || typeof document === 'undefined') {
    return fallback;
  }
  // Canvas 2D fillStyle does not reliably resolve `currentColor` from inherited stylesheet vars in Chromium/WebView2.
  const token = contained ? '--md-sys-color-on-primary-container' : '--md-sys-color-primary';
  const resolved = window.getComputedStyle(document.documentElement).getPropertyValue(token).trim();
  return resolved || fallback;
}

export function LoadingIndicator({
  size = 'md',
  contained = false,
  label,
}: {
  size?: 'sm' | 'md' | 'lg';
  contained?: boolean;
  label?: string;
}) {
  const color = useSyncExternalStore(
    subscribeThemeTokens,
    () => readLoadingColor(contained),
    () => (contained ? '#002114' : '#246a4d'),
  );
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
        sizeRatio={contained ? LOADING_SIZE_RATIO.contained : LOADING_SIZE_RATIO.default}
        color={color}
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
  dismissLabel,
}: {
  item: SnackbarData | null;
  onClose: () => void;
  dismissLabel?: string;
}) {
  const resolvedDismissLabel = usePrimitiveLabel('common.dismiss', dismissLabel);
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
        label={resolvedDismissLabel}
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
  closeLabel,
}: {
  open: boolean;
  icon?: ReactNode;
  message: string;
  actions?: PersistentToastAction[];
  onClose: () => void;
  closeLabel?: string;
}) {
  const resolvedCloseLabel = usePrimitiveLabel('common.close', closeLabel);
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
        label={resolvedCloseLabel}
        size="sm"
        onClick={onClose}
        style={{ color: 'inherit' }}
      >
        <X size={16} />
      </IconButton>
    </div>
  );
}
