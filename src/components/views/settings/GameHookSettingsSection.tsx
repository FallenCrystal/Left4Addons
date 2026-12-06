import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  AlertCircle,
  Gamepad2,
  Lock,
  Play,
  Plug,
  RefreshCw,
  Shield,
  ShieldAlert,
  Unplug,
} from 'lucide-react';
import {
  DEFAULT_GAME_LAUNCH_ARGS,
  formatServerRestrictionReason,
  type AppConfig,
  type GameInstanceStatus,
  type HotplugSyncReport,
  type LaunchGameRequest,
} from '../../../api/ipc';
import { Button, Switch, TextField } from '../../m3/primitives';

export interface GameHookSettingsSectionProps {
  effectiveConfig: AppConfig;
  dirty: boolean;
  busy: boolean;
  gameStatus: GameInstanceStatus;
  gameBusy: boolean;
  lastHotplugReport: HotplugSyncReport | null;
  onUpdateConfig: (updater: (curr: AppConfig) => AppConfig) => void;
  onSaveDraftFirst: () => Promise<AppConfig | null>;
  onRefreshGameStatus: (options?: { silent?: boolean }) => Promise<GameInstanceStatus | null>;
  onLaunchGameInsecure: (request?: LaunchGameRequest) => Promise<GameInstanceStatus | null>;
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
  onRefreshGameStatus,
  onLaunchGameInsecure,
  onAttachGameHook,
  onDetachGameHook,
  onSyncGameHotplug,
}: GameHookSettingsSectionProps) {
  const { t } = useTranslation();
  const [startupMap, setStartupMap] = useState('');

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
    await onLaunchGameInsecure({
      map: trimmedMap || null,
      autoAttachHook: effectiveConfig.enableLiveHotplug,
    });
  };

  return (
    <>
      <section className="l4a-section-card">
        <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
          <div className="l4a-row-wrap" style={{ gap: 8 }}>
            <Gamepad2 size={17} style={{ color: 'var(--md-sys-color-primary)' }} />
            <span className="md-title-medium">{t('game.settings.runtimeTitle')}</span>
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
                <span className="md-body-small" style={{ color: 'var(--md-sys-color-tertiary)' }}>
                  {t('game.settings.lastSyncDeferred')}
                </span>
              )}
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

        {gameStatus.lastError && (
          <div className="l4a-path-chip">
            <AlertCircle
              size={14}
              style={{ color: 'var(--md-sys-color-error)', flexShrink: 0 }}
            />
            <span className="md-body-small selectable">{gameStatus.lastError}</span>
          </div>
        )}

        {gameStatus.state === 'stopped' && (
          <TextField
            label={t('game.settings.launchMapLabel')}
            placeholder={t('game.settings.launchMapPlaceholder')}
            value={startupMap}
            disabled={busy || gameBusy}
            onChange={(e) => setStartupMap(e.target.value)}
          />
        )}

        <div className="l4a-row-wrap">
          {gameStatus.state === 'stopped' && (
            <Button
              variant="filled"
              disabled={busy || gameBusy}
              icon={<Play size={15} />}
              onClick={() => void handleLaunch()}
            >
              {t('game.settings.launchBtn')}
            </Button>
          )}

          {(gameStatus.state === 'running_insecure_unattached' ||
            gameStatus.state === 'error') && (
            <Button
              variant="filled"
              disabled={busy || gameBusy}
              icon={<Plug size={15} />}
              onClick={() => void onAttachGameHook()}
            >
              {t('game.settings.attachBtn')}
            </Button>
          )}

          {gameStatus.state === 'hook_ready' && (
            <>
              <Button
                variant="filled"
                disabled={busy || gameBusy || transitioning}
                icon={<RefreshCw size={15} className={gameBusy ? 'md-spin' : undefined} />}
                onClick={() => void onSyncGameHotplug(true)}
              >
                {t('game.settings.forceReloadBtn')}
              </Button>
              <Button
                variant="outlined"
                disabled={busy || gameBusy || transitioning}
                icon={<Unplug size={15} />}
                onClick={() => void onDetachGameHook()}
              >
                {t('game.settings.detachBtn')}
              </Button>
            </>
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
      </section>

      <section className="l4a-section-card">
        <span className="md-title-medium">{t('game.settings.configTitle')}</span>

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

        <TextField
          label={t('game.settings.exePathLabel')}
          placeholder={
            gameStatus.resolvedExePath || t('game.settings.exePathPlaceholder')
          }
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

        <div className="l4a-divider" />

        <TextField
          label={t('game.settings.launchArgsLabel')}
          placeholder={DEFAULT_GAME_LAUNCH_ARGS}
          value={effectiveConfig.gameLaunchArgs}
          onChange={(e) =>
            onUpdateConfig((curr) => ({
              ...curr,
              gameLaunchArgs: e.target.value,
            }))
          }
          trailing={
            <span
              className="md-pill md-mono"
              data-tone="secondary"
              style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}
            >
              <Lock size={11} />
              <span>{t('game.settings.enforcedFlagBadge')}</span>
            </span>
          }
        />
        <span
          className="md-body-small"
          style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
        >
          {t('game.settings.enforcedFlagNote')}
        </span>
      </section>
    </>
  );
}
