import { useTranslation } from 'react-i18next';
import { Check } from 'lucide-react';
import type { AppConfig } from '../../../api/ipc';
import { THEME_SEEDS, type ThemeMode, type ThemePreference } from '../../../utils/theme';
import { ContentTagChips } from '../../m3/ContentTagChips';
import { SegmentedButton, Switch } from '../../m3/primitives';
import { SettingRow } from './SettingPrimitives';

const WEAPON_NAMING_PREVIEW_TAGS = [
  'weapon:pump_shotgun',
  'weapon:chrome_shotgun',
  'weapon:auto_shotgun',
  'weapon:combat_shotgun',
  'weapon:smg_silenced',
] as const;

export interface AppearanceSettingsSectionProps {
  effectiveConfig: AppConfig;
  themePref: ThemePreference;
  language: 'zh' | 'en';
  onUpdateDraft: (updater: (curr: AppConfig) => AppConfig) => void;
  onChangeTheme: (pref: ThemePreference) => void;
  onChangeLanguage: (lang: 'zh' | 'en') => void;
}

export function AppearanceSettingsSection({
  effectiveConfig,
  themePref,
  language,
  onUpdateDraft,
  onChangeTheme,
  onChangeLanguage,
}: AppearanceSettingsSectionProps) {
  const { t } = useTranslation();

  return (
    <>
      <section className="l4a-section-card">
        <SettingRow label={t('settings.themeMode')} wrap>
          <SegmentedButton<ThemeMode>
            ariaLabel={t('settings.themeMode')}
            value={themePref.mode}
            onChange={(mode) => onChangeTheme({ ...themePref, mode })}
            options={[
              { value: 'system', label: t('settings.theme.system') },
              { value: 'light', label: t('settings.theme.light') },
              { value: 'dark', label: t('settings.theme.dark') },
            ]}
          />
        </SettingRow>
        <div className="l4a-divider" />
        <SettingRow label={t('settings.seedColor')}>
          <div className="l4a-color-swatches">
            {THEME_SEEDS.map((s) => (
              <button
                key={s.id}
                type="button"
                className="l4a-swatch"
                style={{ backgroundColor: s.swatch }}
                data-selected={themePref.seed === s.id ? 'true' : 'false'}
                aria-label={s.id}
                onClick={() => onChangeTheme({ ...themePref, seed: s.id })}
              >
                {themePref.seed === s.id && <Check size={15} strokeWidth={2.8} />}
              </button>
            ))}
          </div>
        </SettingRow>
        <div className="l4a-divider" />
        <SettingRow label={t('settings.language')}>
          <SegmentedButton<'zh' | 'en'>
            ariaLabel={t('settings.language')}
            value={language}
            onChange={onChangeLanguage}
            options={[
              { value: 'zh', label: '中文' },
              { value: 'en', label: 'English' },
            ]}
          />
        </SettingRow>
      </section>

      <section className="l4a-section-card">
        <SettingRow label={t('settings.addonNamePreference')} wrap>
          <SegmentedButton<'workshop_title' | 'addon_title' | 'file_name'>
            ariaLabel={t('settings.addonNamePreference')}
            value={effectiveConfig.addonNamePreference ?? 'workshop_title'}
            onChange={(v) => onUpdateDraft((d) => ({ ...d, addonNamePreference: v }))}
            options={[
              { value: 'workshop_title', label: t('settings.namePref.workshop_title') },
              { value: 'addon_title', label: t('settings.namePref.addon_title') },
              { value: 'file_name', label: t('settings.namePref.file_name') },
            ]}
          />
        </SettingRow>
        <div className="l4a-divider" />
        <SettingRow label={t('settings.collapseCampaignBundles')}>
          <Switch
            checked={effectiveConfig.collapseCampaignBundles ?? true}
            label={t('settings.collapseCampaignBundles')}
            onChange={(v) =>
              onUpdateDraft((d) => ({ ...d, collapseCampaignBundles: v }))
            }
          />
        </SettingRow>
        <div className="l4a-divider" />
        <div className="l4a-setting-stack">
          <SettingRow
            label={t('settings.useIdiomaticWeaponNames')}
            hint={t('settings.useIdiomaticWeaponNamesHint')}
            alignTop
          >
            <Switch
              checked={effectiveConfig.useIdiomaticWeaponNames ?? true}
              label={t('settings.useIdiomaticWeaponNames')}
              onChange={(v) =>
                onUpdateDraft((d) => ({ ...d, useIdiomaticWeaponNames: v }))
              }
            />
          </SettingRow>
          <ContentTagChips
            tags={WEAPON_NAMING_PREVIEW_TAGS}
            useIdiomaticWeaponNames={effectiveConfig.useIdiomaticWeaponNames ?? true}
            forceLocale="zh"
            className="l4a-setting-preview-tags"
          />
        </div>
      </section>
    </>
  );
}
