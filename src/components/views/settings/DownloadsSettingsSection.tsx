import { useTranslation } from 'react-i18next';
import type { AppConfig } from '../../../api/ipc';
import { NumberStepper, SettingRow } from './SettingPrimitives';

export interface DownloadsSettingsSectionProps {
  effectiveConfig: AppConfig;
  onUpdateDraft: (updater: (curr: AppConfig) => AppConfig) => void;
}

export function DownloadsSettingsSection({
  effectiveConfig,
  onUpdateDraft,
}: DownloadsSettingsSectionProps) {
  const { t } = useTranslation();

  return (
    <section className="l4a-section-card">
      <SettingRow label={t('settings.concurrency')}>
        <NumberStepper
          value={effectiveConfig.downloadConcurrency}
          min={1}
          max={8}
          onChange={(downloadConcurrency) =>
            onUpdateDraft((d) => ({ ...d, downloadConcurrency }))
          }
        />
      </SettingRow>
      <div className="l4a-divider" />
      <SettingRow label={t('settings.retries')}>
        <NumberStepper
          value={effectiveConfig.maxDownloadRetries}
          min={0}
          max={10}
          onChange={(maxDownloadRetries) =>
            onUpdateDraft((d) => ({ ...d, maxDownloadRetries }))
          }
        />
      </SettingRow>
    </section>
  );
}
