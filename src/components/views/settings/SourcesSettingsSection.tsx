import { useTranslation } from 'react-i18next';
import { AlertCircle, ArrowDown, ArrowUp, RefreshCw } from 'lucide-react';
import type { AppConfig, SteamCapabilities } from '../../../api/ipc';
import { Button, IconButton, Switch, TextField } from '../../m3/primitives';
import { SettingRow } from './SettingPrimitives';

export interface SourcesSettingsSectionProps {
  effectiveConfig: AppConfig;
  steamCaps: SteamCapabilities | null;
  checkingSteamCaps: boolean;
  onUpdateDraft: (updater: (curr: AppConfig) => AppConfig) => void;
  onRefreshSteamCaps: () => void;
}

export function SourcesSettingsSection({
  effectiveConfig,
  steamCaps,
  checkingSteamCaps,
  onUpdateDraft,
  onRefreshSteamCaps,
}: SourcesSettingsSectionProps) {
  const { t } = useTranslation();

  const moveProvider = (idx: number, delta: -1 | 1) => {
    const nextIdx = idx + delta;
    if (nextIdx < 0 || nextIdx >= effectiveConfig.sourceOrder.length) return;
    onUpdateDraft((prev) => {
      const list = [...prev.sourceOrder];
      const [item] = list.splice(idx, 1);
      list.splice(nextIdx, 0, item);
      return { ...prev, sourceOrder: list };
    });
  };

  return (
    <>
      <section className="l4a-section-card">
        <span
          className="md-label-medium"
          style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
        >
          {t('settings.sourceOrder')}
        </span>
        <div className="l4a-list">
          {effectiveConfig.sourceOrder.map((src, idx) => (
            <div
              key={src}
              className="l4a-list-row"
              style={{ minHeight: 50, cursor: 'default' }}
            >
              <span className="md-pill md-mono" data-tone="secondary">
                {idx + 1}
              </span>
              <span className="md-title-small" style={{ flex: 1 }}>
                {t(`settings.provider.${src}`, { defaultValue: src })}
              </span>
              <IconButton
                size="sm"
                label={t('common.moveUp')}
                disabled={idx === 0}
                onClick={() => moveProvider(idx, -1)}
              >
                <ArrowUp size={15} />
              </IconButton>
              <IconButton
                size="sm"
                label={t('common.moveDown')}
                disabled={idx === effectiveConfig.sourceOrder.length - 1}
                onClick={() => moveProvider(idx, 1)}
              >
                <ArrowDown size={15} />
              </IconButton>
            </div>
          ))}
        </div>
      </section>

      <section className="l4a-section-card">
        <SettingRow label={t('settings.httpsOnly')}>
          <Switch
            checked={effectiveConfig.httpsOnly}
            label={t('settings.httpsOnly')}
            onChange={(v) => onUpdateDraft((d) => ({ ...d, httpsOnly: v }))}
          />
        </SettingRow>
        <TextField
          label={t('settings.catalogUrl')}
          placeholder={
            effectiveConfig.httpsOnly ? 'https://catalog.example.com' : 'http://127.0.0.1:8787'
          }
          value={effectiveConfig.catalogServerUrl ?? ''}
          onChange={(e) =>
            onUpdateDraft((d) => ({
              ...d,
              catalogServerUrl: e.target.value || null,
            }))
          }
        />
      </section>

      <section className="l4a-section-card">
        <SettingRow
          label={
            <div className="l4a-row-wrap">
              <span className="md-title-small">{t('settings.sdkStatus')}</span>
              <span
                className="md-pill"
                data-tone={
                  checkingSteamCaps
                    ? 'tertiary'
                    : steamCaps?.bridgeInitialized
                      ? 'primary'
                      : 'surface'
                }
              >
                {checkingSteamCaps
                  ? t('settings.sdkChecking')
                  : steamCaps?.bridgeInitialized
                    ? t('settings.sdkReady')
                    : t('settings.sdkUnavailable')}
              </span>
              {steamCaps?.bridgeVersion && (
                <span
                  className="md-body-small md-mono"
                  style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                >
                  v{steamCaps.bridgeVersion}
                </span>
              )}
              {steamCaps?.currentUserSteamId && (
                <span
                  className="md-body-small md-mono"
                  style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                >
                  {steamCaps.currentUserSteamId}
                </span>
              )}
            </div>
          }
        >
          <Button
            variant="tonal"
            size="sm"
            disabled={checkingSteamCaps}
            icon={<RefreshCw size={13} className={checkingSteamCaps ? 'md-spin' : undefined} />}
            onClick={onRefreshSteamCaps}
          >
            {t('settings.refreshSdk')}
          </Button>
        </SettingRow>
        {steamCaps?.lastError && !steamCaps.bridgeInitialized && (
          <div className="l4a-path-chip">
            <AlertCircle
              size={14}
              style={{ color: 'var(--md-sys-color-error)', flexShrink: 0 }}
            />
            <span className="md-body-small selectable">{steamCaps.lastError}</span>
          </div>
        )}
        <div className="l4a-divider" />
        <SettingRow label={t('settings.disableSdk')}>
          <Switch
            checked={effectiveConfig.disableSteamworksSdk}
            label={t('settings.disableSdk')}
            onChange={(v) => onUpdateDraft((d) => ({ ...d, disableSteamworksSdk: v }))}
          />
        </SettingRow>
        <div className="l4a-divider" />
        <SettingRow label={t('settings.forceSdkDownload')}>
          <Switch
            checked={effectiveConfig.forceSteamworksSdkDownload}
            disabled={effectiveConfig.disableSteamworksSdk}
            label={t('settings.forceSdkDownload')}
            onChange={(v) =>
              onUpdateDraft((d) => ({ ...d, forceSteamworksSdkDownload: v }))
            }
          />
        </SettingRow>
      </section>
    </>
  );
}
