import { useEffect, useState } from 'react';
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
      <rect
        x="1.75"
        y="1.75"
        width="8.5"
        height="8.5"
        rx="1.5"
        stroke="currentColor"
        strokeWidth="1.25"
      />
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
      <rect
        x="1.5"
        y="3.75"
        width="6.75"
        height="6.75"
        rx="1.25"
        stroke="currentColor"
        strokeWidth="1.2"
      />
    </svg>
  );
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
      .onResized(() => {
        void syncState();
      })
      .then((fn) => {
        if (!active) fn();
        else unlisten = fn;
      })
      .catch(() => {
        // Ignore when event API is unavailable.
      });

    return () => {
      active = false;
      unlisten?.();
    };
  }, [desktop]);

  const handleMinimize = () => {
    if (!desktop) return;
    void getCurrentWindow().minimize().catch(() => {});
  };

  const handleToggleMaximize = () => {
    if (!desktop) return;
    const win = getCurrentWindow();
    void win
      .toggleMaximize()
      .then(() => win.isMaximized())
      .then((next) => setMaximized(next))
      .catch(() => {});
  };

  const handleClose = () => {
    if (!desktop) return;
    void getCurrentWindow().close().catch(() => {});
  };

  const handleDragMouseDown = (e: React.MouseEvent<HTMLDivElement>) => {
    if (!desktop || e.button !== 0 || e.detail > 1) return;
    if ((e.target as HTMLElement).closest('button, a, input')) return;
    void getCurrentWindow().startDragging().catch(() => {});
  };

  const renderTrailingGameAction = () => {
    if (!gameStatus) return null;
    if (gameStatus.canAttachHook && !gameStatus.hookAttached) {
      return (
        <button
          type="button"
          className="l4a-titlebar-game-gear"
          data-tone="plug"
          disabled={gameBusy}
          aria-label={t('game.titlebarAttachHook')}
          data-tooltip={t('game.titlebarAttachHook')}
          onClick={() => (onAttachGameHook ? onAttachGameHook() : onOpenGameSettings?.())}
        >
          <Plug size={14} />
        </button>
      );
    }
    if (!onOpenGameSettings) return null;
    return (
      <button
        type="button"
        className="l4a-titlebar-game-gear"
        aria-label={t('game.titlebarOpenSettings')}
        data-tooltip={t('game.titlebarOpenSettings')}
        onClick={onOpenGameSettings}
      >
        <Gamepad2 size={14} />
      </button>
    );
  };

  const renderGameControl = () => {
    if (!gameStatus) return null;
    const state = gameStatus.state;
    const phaseLabel =
      gameStatus.phase !== 'loading_map' && gameStatus.currentMap
        ? gameStatus.currentMap
        : t(`game.phase.${gameStatus.phase}`);

    if (state === 'stopped') {
      return (
        <div className="l4a-titlebar-game-group">
          <button
            type="button"
            className="l4a-titlebar-game-pill"
            data-tone="surface"
            disabled={gameBusy}
            onClick={() => (onLaunchGame ? onLaunchGame() : onOpenGameSettings?.())}
          >
            <Play size={12} />
            <span>{t('game.titlebarLaunch')}</span>
          </button>
          {renderTrailingGameAction()}
        </div>
      );
    }

    if (state === 'hook_ready' || (gameStatus.hookAttached && state !== 'error')) {
      const restricted = Boolean(gameStatus.addonsRestrictedByServer);
      const restrictionReason = formatServerRestrictionReason(gameStatus);
      const tooltip = restricted
        ? t('game.titlebarHookRestrictedTooltip', {
            reason: restrictionReason,
            count: gameStatus.mountedVpkCount,
            phase: phaseLabel,
          })
        : t('game.titlebarHookTooltip', {
            count: gameStatus.mountedVpkCount,
            phase: phaseLabel,
          });
      const pillLabel = `${t('game.titlebarHotplug')} · ${phaseLabel}${
        restricted ? ` · ${t('game.titlebarRestrictedTag')}` : ''
      }`;
      return (
        <div className="l4a-titlebar-game-group">
          <button
            type="button"
            className="l4a-titlebar-game-pill"
            data-tone={restricted ? 'warning' : 'ready'}
            aria-label={pillLabel}
            data-tooltip={tooltip}
            onClick={onOpenGameSettings}
          >
            {restricted ? (
              <ShieldAlert size={12} />
            ) : (
              <span className="l4a-titlebar-game-dot" aria-hidden="true" />
            )}
            <span>{t('game.titlebarHotplug')}</span>
            <span className="l4a-titlebar-game-meta">
              · {phaseLabel}
              {restricted ? ` · ${t('game.titlebarRestrictedTag')}` : ''}
            </span>
          </button>
          {renderTrailingGameAction()}
        </div>
      );
    }

    if (state === 'launching' || state === 'waiting_for_engine' || state === 'connecting_hook') {
      const label =
        state === 'launching'
          ? t('game.titlebarLaunching')
          : state === 'waiting_for_engine'
            ? t('game.state.waiting_for_engine')
            : t('game.titlebarConnecting');
      return (
        <div className="l4a-titlebar-game-group">
          <button
            type="button"
            className="l4a-titlebar-game-pill"
            data-tone="tertiary"
            onClick={onOpenGameSettings}
          >
            <LoadingIndicator size="sm" label={label} />
            <span>{label}</span>
          </button>
          {renderTrailingGameAction()}
        </div>
      );
    }

    if (state === 'elevation_required') {
      const tooltip = gameStatus.lastError
        ? translateBackendMessage(gameStatus.lastError, t)
        : t('game.errors.elevationRequired');
      return (
        <div className="l4a-titlebar-game-group">
          <button
            type="button"
            className="l4a-titlebar-game-pill"
            data-tone="warning"
            data-tooltip={tooltip}
            onClick={onOpenGameSettings}
          >
            <ShieldAlert size={12} />
            <span className="l4a-titlebar-game-label">{t('game.state.elevation_required')}</span>
          </button>
          {renderTrailingGameAction()}
        </div>
      );
    }

    const isErrorState = state === 'error';
    const tooltip = gameStatus.lastError
      ? translateBackendMessage(gameStatus.lastError, t)
      : isErrorState
        ? t('game.state.error')
        : t('game.titlebarRunningTooltip');

    return (
      <div className="l4a-titlebar-game-group">
        <button
          type="button"
          className="l4a-titlebar-game-pill"
          data-tone={isErrorState ? 'error' : 'secondary'}
          data-tooltip={tooltip}
          onClick={onOpenGameSettings}
        >
          {isErrorState ? (
            <AlertCircle size={12} />
          ) : (
            <span className="l4a-titlebar-game-dot" aria-hidden="true" />
          )}
          <span className="l4a-titlebar-game-label">
            {isErrorState ? t('game.state.error') : t('game.titlebarRunning')}
          </span>
        </button>
        {renderTrailingGameAction()}
      </div>
    );
  };

  return (
    <header
      className="l4a-titlebar"
      data-desktop={desktop ? 'true' : 'false'}
      data-maximized={maximized ? 'true' : 'false'}
      onMouseDown={handleDragMouseDown}
      onDoubleClick={(e) => {
        if ((e.target as HTMLElement).closest('button')) return;
        handleToggleMaximize();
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
        {renderGameControl()}

        {desktop && (
          <div className="l4a-window-controls" role="group" aria-label="Window controls">
            <button
              type="button"
              className="l4a-window-btn"
              aria-label={t('window.minimize')}
              data-tooltip={t('window.minimize')}
              onClick={handleMinimize}
            >
              <Minus size={14} strokeWidth={1.9} />
            </button>
            <button
              type="button"
              className="l4a-window-btn"
              aria-label={maximized ? t('window.restore') : t('window.maximize')}
              data-tooltip={maximized ? t('window.restore') : t('window.maximize')}
              onClick={handleToggleMaximize}
            >
              {maximized ? <RestoreIcon /> : <MaximizeIcon />}
            </button>
            <button
              type="button"
              className="l4a-window-btn l4a-window-btn-close"
              aria-label={t('window.close')}
              data-tooltip={t('window.close')}
              onClick={handleClose}
            >
              <X size={15} strokeWidth={1.9} />
            </button>
          </div>
        )}
      </div>
    </header>
  );
}
