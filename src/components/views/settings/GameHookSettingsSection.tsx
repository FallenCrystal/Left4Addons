import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Gamepad2, Play, Plug, RefreshCw } from 'lucide-react';
import type {
  AppConfig,
  GameInstanceStatus,
  HotplugSyncReport,
  LaunchGameRequest,
} from '../../../api/ipc';
import { Button, TextField } from '../../m3/primitives';
import { HotplugNoticeDialog } from './HotplugNoticeDialog';
import { HotplugRuntimeCard } from './HotplugRuntimeCard';
import { SettingSwitchRow } from './SettingPrimitives';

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

const KNOWN_GAME_STATES = new Set([
  'stopped',
  'launching',
  'waiting_for_engine',
  'connecting_hook',
  'elevation_required',
  'error',
]);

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
  const hookReady = gameStatus.hookAttached && gameStatus.state === 'hook_ready';

  const runAfterSave = async (action: () => Promise<unknown>) => {
    if (busy || gameBusy) return;
    if (dirty && !(await onSaveDraftFirst())) return;
    await action();
  };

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
                        : transitioning
                          ? 'tertiary'
                          : 'secondary'
              }
            >
              {hookReady
                ? `${t('game.titlebarHotplug')} · ${hookedLocationLabel}`
                : KNOWN_GAME_STATES.has(gameStatus.state)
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
                onClick={() => void runAfterSave(() => onLaunchGame({ map: startupMap.trim() || null }))}
              >
                {t('game.settings.launchBtn')}
              </Button>
            </div>
          </>
        )}

        <div className="l4a-divider" />
        <SettingSwitchRow
          label={t('game.settings.inheritSteamArgs')}
          hint={t('game.settings.inheritSteamArgsHint')}
          checked={effectiveConfig.inheritSteamLaunchArgs}
          disabled={Boolean(effectiveConfig.gameExePath?.trim())}
          onChange={(inheritSteamLaunchArgs) => onUpdateConfig((curr) => ({ ...curr, inheritSteamLaunchArgs }))}
        />
        <div className="l4a-divider" />
        <TextField
          label={t('game.settings.launchArgsLabel')}
          placeholder={t('game.settings.launchArgsPlaceholder')}
          value={effectiveConfig.gameLaunchArgs}
          onChange={(e) => onUpdateConfig((curr) => ({ ...curr, gameLaunchArgs: e.target.value }))}
        />
        <div className="l4a-divider" />
        <TextField
          label={t('game.settings.exePathLabel')}
          placeholder={gameStatus.resolvedExePath || t('game.settings.exePathPlaceholder')}
          value={effectiveConfig.gameExePath ?? ''}
          onChange={(e) => onUpdateConfig((curr) => ({ ...curr, gameExePath: e.target.value || null }))}
        />
        {!effectiveConfig.gameExePath?.trim() && gameStatus.resolvedExePath && (
          <span className="md-body-small md-mono selectable" style={{ color: 'var(--md-sys-color-on-surface-variant)' }}>
            {t('game.settings.resolvedExeHint', { path: gameStatus.resolvedExePath })}
          </span>
        )}
      </section>

      <section className="l4a-section-card">
        <div className="l4a-row-wrap" style={{ gap: 8 }}>
          <Plug size={17} style={{ color: 'var(--md-sys-color-primary)' }} />
          <span className="md-title-medium">{t('game.settings.hotplugCardTitle')}</span>
        </div>
        <SettingSwitchRow
          label={t('game.settings.enableHotplug')}
          hint={t('game.settings.enableHotplugHint')}
          checked={effectiveConfig.enableHotplug}
          disabled={busy || gameBusy}
          onChange={(next) => {
            if (busy || gameBusy) return;
            if (next) setNoticeOpen(true);
            else void onSetHotplugEnabled(false);
          }}
        />
        {effectiveConfig.enableHotplug && (
          <>
            <div className="l4a-divider" />
            <SettingSwitchRow
              label={t('game.settings.enableLiveHotplug')}
              hint={t('game.settings.enableLiveHotplugHint')}
              checked={effectiveConfig.enableLiveHotplug}
              onChange={(enableLiveHotplug) => onUpdateConfig((curr) => ({ ...curr, enableLiveHotplug }))}
            />
            <div className="l4a-divider" />
            <HotplugRuntimeCard
              busy={busy}
              gameBusy={gameBusy}
              gameStatus={gameStatus}
              lastHotplugReport={lastHotplugReport}
              transitioning={transitioning}
              hookReady={hookReady}
              onAttach={() => void runAfterSave(onAttachGameHook)}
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
          onConfirmEnable={async () => {
            if (await onSetHotplugEnabled(true)) setNoticeOpen(false);
          }}
        />
      )}
    </>
  );
}
