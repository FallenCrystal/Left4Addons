import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  AlertCircle,
  AlertTriangle,
  Gamepad2,
  Play,
  Plug,
  RefreshCw,
  Shield,
  ShieldAlert,
  Unplug,
} from 'lucide-react';
import {
  formatServerRestrictionReason,
  type AppConfig,
  type GameInstanceStatus,
  type HotplugSyncReport,
  type LaunchGameRequest,
} from '../../../api/ipc';
import { translateBackendMessage } from '../../../utils/format';
import { Button, Dialog, Switch, TextField } from '../../m3/primitives';

const HOTPLUG_NOTICE_COUNTDOWN_SECONDS = 5;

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

interface HotplugNoticeDialogProps {
  busy: boolean;
  onBack: () => void;
  onConfirmEnable: () => void;
}

function HotplugNoticeDialog({
  busy,
  onBack,
  onConfirmEnable,
}: HotplugNoticeDialogProps) {
  const { t } = useTranslation();
  const [remainingSeconds, setRemainingSeconds] = useState(HOTPLUG_NOTICE_COUNTDOWN_SECONDS);

  useEffect(() => {
    const timer = window.setInterval(() => {
      setRemainingSeconds((prev) => {
        if (prev <= 1) {
          window.clearInterval(timer);
          return 0;
        }
        return prev - 1;
      });
    }, 1000);
    return () => window.clearInterval(timer);
  }, []);

  const canEnable = remainingSeconds <= 0 && !busy;

  return (
    <Dialog
      open
      wide
      title={t('game.notice.title')}
      onClose={onBack}
      actions={
        <>
          <Button variant="outlined" onClick={onBack}>
            {t('game.notice.backBtn')}
          </Button>
          <Button
            variant="filled"
            disabled={!canEnable}
            onClick={onConfirmEnable}
          >
            {remainingSeconds > 0
              ? t('game.notice.enableCountdownBtn', { seconds: remainingSeconds })
              : t('game.notice.enableBtn')}
          </Button>
        </>
      }
    >
      <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
        <div className="l4a-callout">
          <AlertTriangle size={16} style={{ flexShrink: 0, marginTop: 2 }} />
          <span className="md-body-medium">{t('game.notice.p1')}</span>
        </div>
        <p className="md-body-medium" style={{ margin: 0, lineHeight: 1.6 }}>
          {t('game.notice.p2')}
        </p>
        <p
          className="md-body-small"
          style={{
            margin: 0,
            lineHeight: 1.6,
            color: 'var(--md-sys-color-on-surface-variant)',
          }}
        >
          {t('game.notice.p3')}
        </p>
      </div>
    </Dialog>
  );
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

  const stateTone: 'primary' | 'secondary' | 'tertiary' | 'error' | 'surface' =
    gameStatus.state === 'hook_ready'
      ? 'primary'
      : gameStatus.state === 'running_insecure_unattached'
        ? 'secondary'
        : gameStatus.state === 'error'
          ? 'error'
          : gameStatus.state === 'stopped'
            ? 'surface'
            : 'tertiary';

  const mapAndMode = [gameStatus.currentMap, gameStatus.currentGameMode]
    .filter((part): part is string => Boolean(part))
    .join(' · ');
  const phaseText = mapAndMode
    ? `${t(`game.phase.${gameStatus.phase}`)} (${mapAndMode})`
    : t(`game.phase.${gameStatus.phase}`);
  const restrictionReason = formatServerRestrictionReason(gameStatus);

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

  const translatedLastError = gameStatus.lastError
    ? translateBackendMessage(gameStatus.lastError, t)
    : null;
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

        <div className="l4a-setting-row">
          <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
            <span className="md-title-small">{t('game.settings.inheritSteamArgs')}</span>
            <span
              className="md-body-small"
              style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
            >
              {t('game.settings.inheritSteamArgsHint')}
            </span>
          </div>
          <Switch
            checked={effectiveConfig.inheritSteamLaunchArgs}
            disabled={Boolean(effectiveConfig.gameExePath?.trim())}
            label={t('game.settings.inheritSteamArgs')}
            onChange={(next) =>
              onUpdateConfig((curr) => ({ ...curr, inheritSteamLaunchArgs: next }))
            }
          />
        </div>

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

        <div className="l4a-setting-row">
          <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
            <span className="md-title-small">{t('game.settings.enableHotplug')}</span>
            <span
              className="md-body-small"
              style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
            >
              {t('game.settings.enableHotplugHint')}
            </span>
          </div>
          <Switch
            checked={effectiveConfig.enableHotplug}
            disabled={busy || gameBusy}
            label={t('game.settings.enableHotplug')}
            onChange={handleMasterSwitchChange}
          />
        </div>

        {effectiveConfig.enableHotplug && (
          <>
            <div className="l4a-divider" />

            <div className="l4a-setting-row">
              <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                <span className="md-title-small">{t('game.settings.enableLiveHotplug')}</span>
                <span
                  className="md-body-small"
                  style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                >
                  {t('game.settings.enableLiveHotplugHint')}
                </span>
              </div>
              <Switch
                checked={effectiveConfig.enableLiveHotplug}
                label={t('game.settings.enableLiveHotplug')}
                onChange={(next) =>
                  onUpdateConfig((curr) => ({ ...curr, enableLiveHotplug: next }))
                }
              />
            </div>

            <div className="l4a-divider" />

            <span className="md-title-small">{t('game.settings.runtimeTitle')}</span>

            <div className="md-chip-row">
              <span className="md-pill" data-tone={stateTone}>
                {t(`game.state.${gameStatus.state}`)}
              </span>
              <span
                className="md-pill"
                data-tone={gameStatus.hookDllStaged ? 'primary' : 'surface'}
              >
                {gameStatus.hookDllStaged
                  ? t('game.settings.hookDllReady')
                  : t('game.settings.hookDllMissing')}
              </span>
              {gameStatus.insecureMode && (
                <span className="md-pill" data-tone="secondary">
                  {t('game.settings.insecureBadge')}
                </span>
              )}
              {gameStatus.hookProtocolVersion != null && (
                <span className="md-pill md-mono" data-tone="surface">
                  {t('game.settings.protocolBadge', { version: gameStatus.hookProtocolVersion })}
                </span>
              )}
              {gameStatus.pendingMainMenuSync && (
                <span className="md-pill" data-tone="tertiary">
                  {t('game.settings.pendingMainMenuBadge')}
                </span>
              )}
              {(gameStatus.svPureLevel ?? 0) > 0 && (
                <span className="md-pill md-mono" data-tone="tertiary">
                  {t('game.settings.svPureBadge', { level: gameStatus.svPureLevel })}
                </span>
              )}
              {gameStatus.serverVanillaMode && (
                <span className="md-pill" data-tone="tertiary">
                  {t('game.settings.serverVanillaBadge')}
                </span>
              )}
            </div>

            <div className="l4a-filter-box">
              <div className="l4a-kv-grid">
                <div className="l4a-kv-item">
                  <span className="l4a-kv-label">{t('game.settings.phaseLabel')}</span>
                  <span className="l4a-kv-value">{phaseText}</span>
                </div>
                <div className="l4a-kv-item">
                  <span className="l4a-kv-label">{t('game.settings.pidLabel')}</span>
                  <span className="l4a-kv-value md-mono">{gameStatus.pid ?? '—'}</span>
                </div>
                <div className="l4a-kv-item">
                  <span className="l4a-kv-label">{t('game.settings.mountedVpksLabel')}</span>
                  <span className="l4a-kv-value">
                    {t('game.settings.mountedVpksCount', { count: gameStatus.mountedVpkCount })}
                  </span>
                </div>
                <div className="l4a-kv-item">
                  <span className="l4a-kv-label">{t('game.settings.exeResolvedLabel')}</span>
                  <span className="l4a-kv-value md-mono selectable">
                    {gameStatus.exePath ?? gameStatus.resolvedExePath ?? '—'}
                  </span>
                </div>
              </div>

              {lastHotplugReport && (
                <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                  <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
                    <span
                      className="md-body-small"
                      style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                    >
                      {t('game.settings.lastSyncSummary', {
                        mounted: lastHotplugReport.mountedVpks.length,
                        unmounted: lastHotplugReport.unmountedVpks.length,
                      })}
                    </span>
                    {lastHotplugReport.deferredToMainMenu && (
                      <span
                        className="md-body-small"
                        style={{ color: 'var(--md-sys-color-tertiary)' }}
                      >
                        {t('game.settings.lastSyncDeferred')}
                      </span>
                    )}
                  </div>
                  {lastHotplugReport.warnings.map((warning, idx) => (
                    <div
                      key={`${idx}-${warning}`}
                      className="l4a-path-chip"
                      style={{ color: 'var(--md-sys-color-on-surface)' }}
                    >
                      <AlertTriangle
                        size={14}
                        style={{ color: 'var(--md-sys-color-tertiary)', flexShrink: 0 }}
                      />
                      <span className="md-body-small selectable">
                        {translateBackendMessage(warning, t)}
                      </span>
                    </div>
                  ))}
                </div>
              )}
            </div>

            {gameStatus.addonsRestrictedByServer && (
              <div className="l4a-callout">
                <ShieldAlert size={16} style={{ flexShrink: 0, marginTop: 2 }} />
                <span className="md-body-small">
                  {t('game.settings.serverRestrictedNote', { reason: restrictionReason })}
                </span>
              </div>
            )}

            {gameStatus.state === 'running_secured' && (
              <div className="l4a-callout">
                <Shield size={16} style={{ flexShrink: 0, marginTop: 2 }} />
                <span className="md-body-small">{t('game.settings.securedSafetyNote')}</span>
              </div>
            )}

            {gameStatus.state === 'elevation_required' && (
              <div className="l4a-callout">
                <ShieldAlert size={16} style={{ flexShrink: 0, marginTop: 2 }} />
                <span className="md-body-small">{t('game.settings.elevationNote')}</span>
              </div>
            )}

            {translatedLastError && (
              <div className="l4a-path-chip">
                <AlertCircle
                  size={14}
                  style={{ color: 'var(--md-sys-color-error)', flexShrink: 0 }}
                />
                <span className="md-body-small selectable">{translatedLastError}</span>
              </div>
            )}

            <div className="l4a-row-wrap">
              {gameStatus.hookDllStaged &&
                (gameStatus.canAttachHook ||
                  (!gameStatus.hookAttached &&
                    gameStatus.insecureMode &&
                    gameStatus.state === 'running_insecure_unattached')) && (
                  <Button
                    variant="filled"
                    disabled={busy || gameBusy}
                    icon={<Plug size={15} />}
                    onClick={() => void handleAttach()}
                  >
                    {t('game.settings.attachBtn')}
                  </Button>
                )}

              {hookReady && (
                <Button
                  variant="filled"
                  disabled={busy || gameBusy || transitioning}
                  icon={<RefreshCw size={15} className={gameBusy ? 'md-spin' : undefined} />}
                  onClick={() => void onSyncGameHotplug(true)}
                >
                  {t('game.settings.forceReloadBtn')}
                </Button>
              )}
              {gameStatus.hookAttached && (
                <Button
                  variant="outlined"
                  disabled={busy || gameBusy || (hookReady && transitioning)}
                  icon={<Unplug size={15} />}
                  onClick={() => void onDetachGameHook()}
                >
                  {t('game.settings.detachBtn')}
                </Button>
              )}
            </div>

            {gameStatus.mountedAddonVpks.length > 0 && (
              <details className="l4a-filter-log">
                <summary className="md-title-small">
                  {t('game.settings.mountedListSummary', {
                    count: gameStatus.mountedAddonVpks.length,
                  })}
                </summary>
                <div className="l4a-filter-log-body">
                  <ul className="l4a-filter-log-entries">
                    {gameStatus.mountedAddonVpks.map((vpk) => (
                      <li key={vpk} className="md-body-small md-mono selectable">
                        {vpk}
                      </li>
                    ))}
                  </ul>
                </div>
              </details>
            )}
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
