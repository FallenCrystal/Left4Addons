import { useTranslation } from 'react-i18next';
import {
  AlertCircle,
  AlertTriangle,
  Plug,
  RefreshCw,
  Shield,
  ShieldAlert,
  Unplug,
} from 'lucide-react';
import {
  formatServerRestrictionReason,
  type GameInstanceStatus,
  type HotplugSyncReport,
} from '../../../api/ipc';
import { translateBackendMessage } from '../../../utils/format';
import { Button, Callout, KvGrid } from '../../m3/primitives';

export interface HotplugRuntimeCardProps {
  busy: boolean;
  gameBusy: boolean;
  gameStatus: GameInstanceStatus;
  lastHotplugReport: HotplugSyncReport | null;
  transitioning: boolean;
  hookReady: boolean;
  onAttach: () => void;
  onDetach: () => void;
  onSyncHotplug: (forceFullReload?: boolean) => void;
}

export function HotplugRuntimeCard({
  busy,
  gameBusy,
  gameStatus,
  lastHotplugReport,
  transitioning,
  hookReady,
  onAttach,
  onDetach,
  onSyncHotplug,
}: HotplugRuntimeCardProps) {
  const { t } = useTranslation();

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
  const translatedLastError = gameStatus.lastError
    ? translateBackendMessage(gameStatus.lastError, t)
    : null;

  return (
    <>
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
        <KvGrid
          items={[
            { key: 'phase', label: t('game.settings.phaseLabel'), value: phaseText },
            {
              key: 'pid',
              label: t('game.settings.pidLabel'),
              value: gameStatus.pid ?? '—',
              mono: true,
            },
            {
              key: 'mountedVpks',
              label: t('game.settings.mountedVpksLabel'),
              value: t('game.settings.mountedVpksCount', { count: gameStatus.mountedVpkCount }),
            },
            {
              key: 'exeResolved',
              label: t('game.settings.exeResolvedLabel'),
              value: gameStatus.exePath ?? gameStatus.resolvedExePath ?? '—',
              mono: true,
              selectable: true,
            },
          ]}
        />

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
        <Callout icon={<ShieldAlert size={16} style={{ flexShrink: 0, marginTop: 2 }} />}>
          <span className="md-body-small">
            {t('game.settings.serverRestrictedNote', { reason: restrictionReason })}
          </span>
        </Callout>
      )}

      {gameStatus.state === 'running_secured' && (
        <Callout icon={<Shield size={16} style={{ flexShrink: 0, marginTop: 2 }} />}>
          <span className="md-body-small">{t('game.settings.securedSafetyNote')}</span>
        </Callout>
      )}

      {gameStatus.state === 'elevation_required' && (
        <Callout icon={<ShieldAlert size={16} style={{ flexShrink: 0, marginTop: 2 }} />}>
          <span className="md-body-small">{t('game.settings.elevationNote')}</span>
        </Callout>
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
              onClick={onAttach}
            >
              {t('game.settings.attachBtn')}
            </Button>
          )}

        {hookReady && (
          <Button
            variant="filled"
            disabled={busy || gameBusy || transitioning}
            icon={<RefreshCw size={15} className={gameBusy ? 'md-spin' : undefined} />}
            onClick={() => onSyncHotplug(true)}
          >
            {t('game.settings.forceReloadBtn')}
          </Button>
        )}
        {gameStatus.hookAttached && (
          <Button
            variant="outlined"
            disabled={busy || gameBusy || (hookReady && transitioning)}
            icon={<Unplug size={15} />}
            onClick={onDetach}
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
  );
}
