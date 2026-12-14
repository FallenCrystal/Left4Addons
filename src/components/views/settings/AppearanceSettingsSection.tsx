import { useTranslation } from 'react-i18next';
import { Check } from 'lucide-react';
import type { AppConfig } from '../../../api/ipc';
import { THEME_SEEDS, type ThemeMode, type ThemePreference } from '../../../utils/theme';
import { ContentTagChips } from '../../m3/ContentTagChips';
import { SegmentedButton } from '../../m3/primitives';
import { SettingRow, SettingSwitchRow } from './SettingPrimitives';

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
            options={(['system', 'light', 'dark'] as const).map((value) => ({
              value,
              label: t(`settings.theme.${value}`),
            }))}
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
            onChange={(addonNamePreference) => onUpdateDraft((d) => ({ ...d, addonNamePreference }))}
            options={(['workshop_title', 'addon_title', 'file_name'] as const).map((value) => ({
              value,
              label: t(`settings.namePref.${value}`),
            }))}
          />
        </SettingRow>
        <div className="l4a-divider" />
        <SettingSwitchRow
          label={t('settings.collapseCampaignBundles')}
          checked={effectiveConfig.collapseCampaignBundles ?? true}
          onChange={(collapseCampaignBundles) => onUpdateDraft((d) => ({ ...d, collapseCampaignBundles }))}
        />
        <div className="l4a-divider" />
        <div className="l4a-setting-stack">
          <SettingSwitchRow
            label={t('settings.useIdiomaticWeaponNames')}
            hint={t('settings.useIdiomaticWeaponNamesHint')}
            alignTop
            checked={effectiveConfig.useIdiomaticWeaponNames ?? true}
            onChange={(useIdiomaticWeaponNames) => onUpdateDraft((d) => ({ ...d, useIdiomaticWeaponNames }))}
          />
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
