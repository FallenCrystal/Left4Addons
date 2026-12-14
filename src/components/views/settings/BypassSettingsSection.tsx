import { useTranslation } from 'react-i18next';
import type { AppConfig, GameUpdateDummyPolicy } from '../../../api/ipc';
import { SegmentedButton, Switch } from '../../m3/primitives';
import { SettingRow } from './SettingPrimitives';

export interface BypassSettingsSectionProps {
  effectiveConfig: AppConfig;
  onUpdateDraft: (updater: (curr: AppConfig) => AppConfig) => void;
}

export function BypassSettingsSection({
  effectiveConfig,
  onUpdateDraft,
}: BypassSettingsSectionProps) {
  const { t } = useTranslation();

  return (
    <section className="l4a-section-card">
      <SettingRow label={t('settings.enableDummyBypass')}>
        <Switch
          checked={effectiveConfig.enableDummyBypass}
          label={t('settings.enableDummyBypass')}
          onChange={(v) =>
            onUpdateDraft((d) => ({
              ...d,
              enableDummyBypass: v,
              gameUpdateDummyPolicy: !v ? 'ask' : d.gameUpdateDummyPolicy,
            }))
          }
        />
      </SettingRow>
      <div className="l4a-divider" />
      <SettingRow label={t('settings.autoAdoptNew')}>
        <Switch
          checked={effectiveConfig.autoAdoptNewWorkshopDownloads}
          disabled={!effectiveConfig.enableDummyBypass}
          label={t('settings.autoAdoptNew')}
          onChange={(v) =>
            onUpdateDraft((d) => ({ ...d, autoAdoptNewWorkshopDownloads: v }))
          }
        />
      </SettingRow>
      <div className="l4a-divider" />
      <SettingRow label={t('settings.updatePolicy')} wrap>
        <SegmentedButton<GameUpdateDummyPolicy>
          ariaLabel={t('settings.updatePolicy')}
          value={effectiveConfig.gameUpdateDummyPolicy}
          onChange={(v) => onUpdateDraft((d) => ({ ...d, gameUpdateDummyPolicy: v }))}
          options={[
            { value: 'ask', label: t('settings.policy.ask') },
            {
              value: 'auto_adopt_keep_customizations',
              label: t('settings.policy.auto_adopt_keep_customizations'),
              disabled: !effectiveConfig.enableDummyBypass,
            },
            {
              value: 'auto_keep_local_regenerate_dummy',
              label: t('settings.policy.auto_keep_local_regenerate_dummy'),
              disabled: !effectiveConfig.enableDummyBypass,
            },
          ]}
        />
      </SettingRow>
    </section>
  );
}
