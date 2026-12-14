import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Gamepad2, Play, Plug, RefreshCw } from 'lucide-react';
import type {
  AppConfig,
  GameInstanceStatus,
  HotplugSyncReport,
  LaunchGameRequest,
} from '../../../api/ipc';
import { Button, Switch, TextField } from '../../m3/primitives';
import { HotplugNoticeDialog } from './HotplugNoticeDialog';
import { HotplugRuntimeCard } from './HotplugRuntimeCard';
import { SettingRow } from './SettingPrimitives';

export interface GameHookSettingsSectionProps {
  effectiveConfig: AppConfig;
  dirty: boolean;
  busy: boolean;
  gameStatus: GameInstanceStatus;
  gameBusy: boolean;
  lastHotplugReport: HotplugSyncReport | null;
  onUpdateConfig: (updater: (curr: AppConfig) => AppConfig) => void;
  onSaveDraftFirst: () => Promise<AppConfig | null>;
  onSetHotplugEnabled: (enabled: boolean) => Promise<boolean>;
  onRefreshGameStatus: (options?: { silent?: boolean }) => Promise<GameInstanceStatus | null>;
  onLaunchGame: (request?: LaunchGameRequest) => Promise<GameInstanceStatus | null>;
  onAttachGameHook: () => Promise<GameInstanceStatus | null>;
  onDetachGameHook: () => Promise<GameInstanceStatus | null>;
  onSyncGameHotplug: (forceFullReload?: boolean) => Promise<HotplugSyncReport | null>;
}

export function GameHookSettingsSection({
  effectiveConfig,
  dirty,
  busy,
  gameStatus,
  gameBusy,
  lastHotplugReport,
  onUpdateConfig,
  onSaveDraftFirst,
  onSetHotplugEnabled,
  onRefreshGameStatus,
  onLaunchGame,
  onAttachGameHook,
  onDetachGameHook,
  onSyncGameHotplug,
}: GameHookSettingsSectionProps) {
  const { t } = useTranslation();
  const [startupMap, setStartupMap] = useState('');
  const [noticeOpen, setNoticeOpen] = useState(false);

  const transitioning =
    gameStatus.state === 'launching' ||
    gameStatus.state === 'waiting_for_engine' ||
    gameStatus.state === 'connecting_hook';

  const handleLaunch = async () => {
    if (busy || gameBusy) return;
    if (dirty) {
      const saved = await onSaveDraftFirst();
      if (!saved) return;
    }
    const trimmedMap = startupMap.trim();
    await onLaunchGame({
      map: trimmedMap || null,
    });
  };

  const handleAttach = async () => {
    if (busy || gameBusy) return;
    if (dirty) {
      const saved = await onSaveDraftFirst();
      if (!saved) return;
    }
    await onAttachGameHook();
  };

  const handleMasterSwitchChange = (next: boolean) => {
    if (busy || gameBusy) return;
    if (next) {
      setNoticeOpen(true);
    } else {
      void onSetHotplugEnabled(false);
    }
  };

  const handleConfirmEnableHotplug = async () => {
    const saved = await onSetHotplugEnabled(true);
    if (saved) {
      setNoticeOpen(false);
    }
  };

  const hookReady = gameStatus.hookAttached && gameStatus.state === 'hook_ready';

  const hookedLocationLabel =
    gameStatus.phase !== 'loading_map' && gameStatus.currentMap
      ? gameStatus.currentMap
      : t(`game.phase.${gameStatus.phase}`);

  return (
    <>
      <section className="l4a-section-card">
        <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
          <div className="l4a-row-wrap" style={{ gap: 8 }}>
            <Gamepad2 size={17} style={{ color: 'var(--md-sys-color-primary)' }} />
            <span className="md-title-medium">{t('game.settings.launchCardTitle')}</span>
            <span
              className="md-pill"
              data-tone={
                hookReady
                  ? 'primary'
                  : gameStatus.state === 'error'
                    ? 'error'
                    : gameStatus.state === 'elevation_required'
                      ? 'warning'
                      : gameStatus.state === 'stopped'
                        ? 'surface'
                        : gameStatus.state === 'launching' ||
                            gameStatus.state === 'waiting_for_engine' ||
                            gameStatus.state === 'connecting_hook'
                          ? 'tertiary'
                          : 'secondary'
              }
            >
              {hookReady
                ? `${t('game.titlebarHotplug')} · ${hookedLocationLabel}`
                : gameStatus.state === 'stopped' ||
                    gameStatus.state === 'launching' ||
                    gameStatus.state === 'waiting_for_engine' ||
                    gameStatus.state === 'connecting_hook' ||
                    gameStatus.state === 'elevation_required' ||
                    gameStatus.state === 'error'
                  ? t(`game.state.${gameStatus.state}`)
                  : t('game.titlebarRunning')}
            </span>
          </div>
          <Button
            variant="text"
            size="sm"
            disabled={gameBusy}
            icon={<RefreshCw size={14} className={gameBusy ? 'md-spin' : undefined} />}
            onClick={() => void onRefreshGameStatus({ silent: false })}
          >
            {t('game.settings.refreshStatusBtn')}
          </Button>
        </div>

        {gameStatus.state === 'stopped' && (
          <>
            <TextField
              label={t('game.settings.launchMapLabel')}
              placeholder={t('game.settings.launchMapPlaceholder')}
              value={startupMap}
              disabled={busy || gameBusy}
              onChange={(e) => setStartupMap(e.target.value)}
            />
            <div className="l4a-row-wrap">
              <Button
                variant="filled"
                disabled={busy || gameBusy}
                icon={<Play size={15} />}
                onClick={() => void handleLaunch()}
              >
                {t('game.settings.launchBtn')}
              </Button>
            </div>
          </>
        )}

        <div className="l4a-divider" />

        <SettingRow
          label={t('game.settings.inheritSteamArgs')}
          hint={t('game.settings.inheritSteamArgsHint')}
        >
          <Switch
            checked={effectiveConfig.inheritSteamLaunchArgs}
            disabled={Boolean(effectiveConfig.gameExePath?.trim())}
            label={t('game.settings.inheritSteamArgs')}
            onChange={(next) =>
              onUpdateConfig((curr) => ({ ...curr, inheritSteamLaunchArgs: next }))
            }
          />
        </SettingRow>

        <div className="l4a-divider" />

        <TextField
          label={t('game.settings.launchArgsLabel')}
          placeholder={t('game.settings.launchArgsPlaceholder')}
          value={effectiveConfig.gameLaunchArgs}
          onChange={(e) =>
            onUpdateConfig((curr) => ({
              ...curr,
              gameLaunchArgs: e.target.value,
            }))
          }
        />

        <div className="l4a-divider" />

        <TextField
          label={t('game.settings.exePathLabel')}
          placeholder={gameStatus.resolvedExePath || t('game.settings.exePathPlaceholder')}
          value={effectiveConfig.gameExePath ?? ''}
          onChange={(e) =>
            onUpdateConfig((curr) => ({
              ...curr,
              gameExePath: e.target.value || null,
            }))
          }
        />
        {!effectiveConfig.gameExePath?.trim() && gameStatus.resolvedExePath && (
          <span
            className="md-body-small md-mono selectable"
            style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
          >
            {t('game.settings.resolvedExeHint', { path: gameStatus.resolvedExePath })}
          </span>
        )}
      </section>

      <section className="l4a-section-card">
        <div className="l4a-row-wrap" style={{ gap: 8 }}>
          <Plug size={17} style={{ color: 'var(--md-sys-color-primary)' }} />
          <span className="md-title-medium">{t('game.settings.hotplugCardTitle')}</span>
        </div>

        <SettingRow
          label={t('game.settings.enableHotplug')}
          hint={t('game.settings.enableHotplugHint')}
        >
          <Switch
            checked={effectiveConfig.enableHotplug}
            disabled={busy || gameBusy}
            label={t('game.settings.enableHotplug')}
            onChange={handleMasterSwitchChange}
          />
        </SettingRow>

        {effectiveConfig.enableHotplug && (
          <>
            <div className="l4a-divider" />

            <SettingRow
              label={t('game.settings.enableLiveHotplug')}
              hint={t('game.settings.enableLiveHotplugHint')}
            >
              <Switch
                checked={effectiveConfig.enableLiveHotplug}
                label={t('game.settings.enableLiveHotplug')}
                onChange={(next) =>
                  onUpdateConfig((curr) => ({ ...curr, enableLiveHotplug: next }))
                }
              />
            </SettingRow>

            <div className="l4a-divider" />

            <HotplugRuntimeCard
              busy={busy}
              gameBusy={gameBusy}
              gameStatus={gameStatus}
              lastHotplugReport={lastHotplugReport}
              transitioning={transitioning}
              hookReady={hookReady}
              onAttach={() => void handleAttach()}
              onDetach={() => void onDetachGameHook()}
              onSyncHotplug={(forceFullReload) => void onSyncGameHotplug(forceFullReload)}
            />
          </>
        )}
      </section>

      {noticeOpen && (
        <HotplugNoticeDialog
          busy={busy || gameBusy}
          onBack={() => setNoticeOpen(false)}
          onConfirmEnable={() => void handleConfirmEnableHotplug()}
        />
      )}
    </>
  );
}
