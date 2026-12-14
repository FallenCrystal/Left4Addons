import { useEffect, useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { getCurrentWindow } from '@tauri-apps/api/window';
import {
  AlertCircle,
  Gamepad2,
  Minus,
  Play,
  Plug,
  ShieldAlert,
  X,
} from 'lucide-react';
import {
  formatServerRestrictionReason,
  isTauriRuntime,
  type GameInstanceStatus,
} from '../../api/ipc';
import { translateBackendMessage } from '../../utils/format';
import { LoadingIndicator } from '../m3/primitives';

export interface TitleBarProps {
  activityLabel?: string | null;
  isPreview: boolean;
  gameStatus?: GameInstanceStatus;
  gameBusy?: boolean;
  onLaunchGame?: () => void;
  onAttachGameHook?: () => void;
  onOpenGameSettings?: () => void;
}

function BrandMark() {
  return (
    <svg width="18" height="18" viewBox="0 0 28 28" fill="none" aria-hidden="true">
      <rect x="2" y="2" width="10.5" height="10.5" rx="3" fill="currentColor" />
      <rect x="15.5" y="2" width="10.5" height="10.5" rx="5.25" fill="currentColor" opacity="0.48" />
      <rect x="2" y="15.5" width="10.5" height="10.5" rx="3" fill="currentColor" opacity="0.74" />
      <rect x="15.5" y="15.5" width="10.5" height="10.5" rx="3" fill="currentColor" />
    </svg>
  );
}

function MaximizeIcon() {
  return (
    <svg width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true">
      <rect x="1.75" y="1.75" width="8.5" height="8.5" rx="1.5" stroke="currentColor" strokeWidth="1.25" />
    </svg>
  );
}

function RestoreIcon() {
  return (
    <svg width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true">
      <path
        d="M3.75 3.75V2.5C3.75 1.95 4.2 1.5 4.75 1.5H9.5C10.05 1.5 10.5 1.95 10.5 2.5V7.25C10.5 7.8 10.05 8.25 9.5 8.25H8.25"
        stroke="currentColor"
        strokeWidth="1.2"
        strokeLinecap="round"
      />
      <rect x="1.5" y="3.75" width="6.75" height="6.75" rx="1.25" stroke="currentColor" strokeWidth="1.2" />
    </svg>
  );
}

interface GamePillSpec {
  tone: string;
  disabled?: boolean;
  ariaLabel?: string;
  tooltip?: string;
  onClick?: () => void;
  icon: ReactNode;
  label: string;
  labelClass?: string;
  meta?: string;
}

export function TitleBar({
  activityLabel,
  isPreview,
  gameStatus,
  gameBusy = false,
  onLaunchGame,
  onAttachGameHook,
  onOpenGameSettings,
}: TitleBarProps) {
  const { t } = useTranslation();
  const desktop = isTauriRuntime();
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    if (!desktop) return;
    let active = true;
    let unlisten: (() => void) | undefined;

    const appWindow = getCurrentWindow();
    const syncState = async () => {
      try {
        const isMax = await appWindow.isMaximized();
        if (active) setMaximized(isMax);
      } catch {
        // Ignore in restricted environments/tests.
      }
    };

    void syncState();
    void appWindow
      .onResized(() => void syncState())
      .then((fn) => {
        if (!active) fn();
        else unlisten = fn;
      })
      .catch(() => {});

    return () => {
      active = false;
      unlisten?.();
    };
  }, [desktop]);

  const handleToggleMaximize = () => {
    if (!desktop) return;
    const win = getCurrentWindow();
    void win.toggleMaximize().then(() => win.isMaximized()).then(setMaximized).catch(() => {});
  };

  const handleDragMouseDown = (e: React.MouseEvent<HTMLDivElement>) => {
    if (!desktop || e.button !== 0 || e.detail > 1) return;
    if ((e.target as HTMLElement).closest('button, a, input')) return;
    void getCurrentWindow().startDragging().catch(() => {});
  };

  const resolveGamePill = (status: GameInstanceStatus): GamePillSpec => {
    const { state } = status;
    const phaseLabel =
      status.phase !== 'loading_map' && status.currentMap
        ? status.currentMap
        : t(`game.phase.${status.phase}`);

    if (state === 'stopped') {
      return {
        tone: 'surface',
        disabled: gameBusy,
        onClick: () => (onLaunchGame ? onLaunchGame() : onOpenGameSettings?.()),
        icon: <Play size={12} />,
        label: t('game.titlebarLaunch'),
      };
    }

    if (state === 'hook_ready' || (status.hookAttached && state !== 'error')) {
      const restricted = Boolean(status.addonsRestrictedByServer);
      const meta = `· ${phaseLabel}${restricted ? ` · ${t('game.titlebarRestrictedTag')}` : ''}`;
      return {
        tone: restricted ? 'warning' : 'ready',
        ariaLabel: `${t('game.titlebarHotplug')} ${meta}`,
        tooltip: restricted
          ? t('game.titlebarHookRestrictedTooltip', {
              reason: formatServerRestrictionReason(status),
              count: status.mountedVpkCount,
              phase: phaseLabel,
            })
          : t('game.titlebarHookTooltip', { count: status.mountedVpkCount, phase: phaseLabel }),
        onClick: onOpenGameSettings,
        icon: restricted ? (
          <ShieldAlert size={12} />
        ) : (
          <span className="l4a-titlebar-game-dot" aria-hidden="true" />
        ),
        label: t('game.titlebarHotplug'),
        meta,
      };
    }

    if (state === 'launching' || state === 'waiting_for_engine' || state === 'connecting_hook') {
      const label =
        state === 'launching'
          ? t('game.titlebarLaunching')
          : state === 'waiting_for_engine'
            ? t('game.state.waiting_for_engine')
            : t('game.titlebarConnecting');
      return {
        tone: 'tertiary',
        onClick: onOpenGameSettings,
        icon: <LoadingIndicator size="sm" label={label} />,
        label,
      };
    }

    if (state === 'elevation_required') {
      return {
        tone: 'warning',
        tooltip: status.lastError
          ? translateBackendMessage(status.lastError, t)
          : t('game.errors.elevationRequired'),
        onClick: onOpenGameSettings,
        icon: <ShieldAlert size={12} />,
        label: t('game.state.elevation_required'),
        labelClass: 'l4a-titlebar-game-label',
      };
    }

    const isError = state === 'error';
    return {
      tone: isError ? 'error' : 'secondary',
      tooltip: status.lastError
        ? translateBackendMessage(status.lastError, t)
        : t(isError ? 'game.state.error' : 'game.titlebarRunningTooltip'),
      onClick: onOpenGameSettings,
      icon: isError ? (
        <AlertCircle size={12} />
      ) : (
        <span className="l4a-titlebar-game-dot" aria-hidden="true" />
      ),
      label: t(isError ? 'game.state.error' : 'game.titlebarRunning'),
      labelClass: 'l4a-titlebar-game-label',
    };
  };

  const gamePill = gameStatus ? resolveGamePill(gameStatus) : null;
  const canAttachHook = Boolean(gameStatus?.canAttachHook && !gameStatus.hookAttached);

  return (
    <header
      className="l4a-titlebar"
      data-desktop={desktop ? 'true' : 'false'}
      data-maximized={maximized ? 'true' : 'false'}
      onMouseDown={handleDragMouseDown}
      onDoubleClick={(e) => {
        if (!(e.target as HTMLElement).closest('button')) handleToggleMaximize();
      }}
    >
      <div className="l4a-titlebar-drag" data-tauri-drag-region>
        <div className="l4a-titlebar-brand" data-tauri-drag-region>
          <span className="l4a-titlebar-logo" data-tauri-drag-region>
            <BrandMark />
          </span>
          <span className="l4a-titlebar-name" data-tauri-drag-region>
            Left4Addons
          </span>
          {isPreview && <span className="l4a-preview-dot">{t('nav.preview')}</span>}
        </div>

        <div
          className="l4a-titlebar-activity"
          data-visible={activityLabel ? 'true' : 'false'}
          aria-live="polite"
          data-tauri-drag-region
        >
          {activityLabel && (
            <>
              <LoadingIndicator size="sm" label={activityLabel} />
              <span className="md-label-medium">{activityLabel}</span>
            </>
          )}
        </div>
      </div>

      <div className="l4a-titlebar-right">
        {gamePill && (
          <div className="l4a-titlebar-game-group">
            <button
              type="button"
              className="l4a-titlebar-game-pill"
              data-tone={gamePill.tone}
              disabled={gamePill.disabled}
              aria-label={gamePill.ariaLabel}
              data-tooltip={gamePill.tooltip}
              onClick={gamePill.onClick}
            >
              {gamePill.icon}
              <span className={gamePill.labelClass}>{gamePill.label}</span>
              {gamePill.meta && <span className="l4a-titlebar-game-meta">{gamePill.meta}</span>}
            </button>
            {(canAttachHook || onOpenGameSettings) && (
              <button
                type="button"
                className="l4a-titlebar-game-gear"
                data-tone={canAttachHook ? 'plug' : undefined}
                disabled={canAttachHook ? gameBusy : false}
                aria-label={t(canAttachHook ? 'game.titlebarAttachHook' : 'game.titlebarOpenSettings')}
                data-tooltip={t(canAttachHook ? 'game.titlebarAttachHook' : 'game.titlebarOpenSettings')}
                onClick={
                  canAttachHook
                    ? () => (onAttachGameHook ? onAttachGameHook() : onOpenGameSettings?.())
                    : onOpenGameSettings
                }
              >
                {canAttachHook ? <Plug size={14} /> : <Gamepad2 size={14} />}
              </button>
            )}
          </div>
        )}

        {desktop && (
          <div className="l4a-window-controls" role="group" aria-label="Window controls">
            {[
              {
                id: 'minimize',
                label: t('window.minimize'),
                icon: <Minus size={14} strokeWidth={1.9} />,
                onClick: () => void getCurrentWindow().minimize().catch(() => {}),
              },
              {
                id: 'maximize',
                label: maximized ? t('window.restore') : t('window.maximize'),
                icon: maximized ? <RestoreIcon /> : <MaximizeIcon />,
                onClick: handleToggleMaximize,
              },
              {
                id: 'close',
                label: t('window.close'),
                className: 'l4a-window-btn l4a-window-btn-close',
                icon: <X size={15} strokeWidth={1.9} />,
                onClick: () => void getCurrentWindow().close().catch(() => {}),
              },
            ].map((btn) => (
              <button
                key={btn.id}
                type="button"
                className={btn.className ?? 'l4a-window-btn'}
                aria-label={btn.label}
                data-tooltip={btn.label}
                onClick={btn.onClick}
              >
                {btn.icon}
              </button>
            ))}
          </div>
        )}
      </div>
    </header>
  );
}
