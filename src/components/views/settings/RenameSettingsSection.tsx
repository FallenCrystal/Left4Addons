import { Fragment, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { RotateCcw } from 'lucide-react';
import {
  MIN_MAX_FILENAME_LENGTH,
  type AppConfig,
  type InvalidCharReplace,
  type RenameRuleConfig,
} from '../../../api/ipc';
import { previewFilenameByRules } from '../../../utils/format';
import { Button, SegmentedButton, Switch, TextField } from '../../m3/primitives';

export type RenameBoolRuleKey =
  | 'enableWorkshopIdPrefix'
  | 'enableGroupPrefix'
  | 'convertFullwidthToHalfwidth'
  | 'replaceDots'
  | 'cleanNonAscii'
  | 'enableRemoveDoubleSpaces';

export const RENAME_BOOL_RULE_OPTIONS: ReadonlyArray<{
  key: RenameBoolRuleKey;
  labelKey: string;
}> = [
  { key: 'enableWorkshopIdPrefix', labelKey: 'settings.workshopIdPrefix' },
  { key: 'enableGroupPrefix', labelKey: 'settings.groupPrefix' },
  { key: 'convertFullwidthToHalfwidth', labelKey: 'settings.convertFullwidthToHalfwidth' },
  { key: 'replaceDots', labelKey: 'settings.replaceDots' },
  { key: 'cleanNonAscii', labelKey: 'settings.cleanNonAscii' },
  { key: 'enableRemoveDoubleSpaces', labelKey: 'settings.removeDoubleSpaces' },
];

const DEFAULT_RENAME_PREVIEW_SAMPLE = {
  workshopId: '2814104912',
  groupName: 'Campaigns',
  title: '  Chernobyl： Chapter  One（v2.4）  ',
};

export interface RenameSettingsSectionProps {
  effectiveConfig: AppConfig;
  effectiveRenameRules: RenameRuleConfig;
  isWindows: boolean;
  maxFilenameLengthError: boolean;
  onUpdateRenameRules: (updater: (curr: RenameRuleConfig) => RenameRuleConfig) => void;
}

export function RenameSettingsSection({
  effectiveConfig,
  effectiveRenameRules,
  isWindows,
  maxFilenameLengthError,
  onUpdateRenameRules,
}: RenameSettingsSectionProps) {
  const { t } = useTranslation();
  const [previewSample, setPreviewSample] = useState(DEFAULT_RENAME_PREVIEW_SAMPLE);

  const previewSampleModified =
    previewSample.title !== DEFAULT_RENAME_PREVIEW_SAMPLE.title ||
    previewSample.workshopId !== DEFAULT_RENAME_PREVIEW_SAMPLE.workshopId ||
    previewSample.groupName !== DEFAULT_RENAME_PREVIEW_SAMPLE.groupName;

  const renameSample = previewFilenameByRules(
    effectiveRenameRules,
    {
      workshopId: previewSample.workshopId.trim() || undefined,
      groupName: previewSample.groupName.trim() || undefined,
      title: previewSample.title,
    },
    { baseDir: effectiveConfig.loadingDir },
  );

  const updateRule = <K extends keyof RenameRuleConfig>(key: K, value: RenameRuleConfig[K]) => {
    onUpdateRenameRules((curr) => ({ ...curr, [key]: value }));
  };

  return (
    <section className="l4a-section-card">
      <div className="md-field">
        <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
          <span className="md-field-label">{t('settings.previewLabel')}</span>
          {previewSampleModified && (
            <Button
              variant="text"
              size="sm"
              icon={<RotateCcw size={13} />}
              onClick={() => setPreviewSample(DEFAULT_RENAME_PREVIEW_SAMPLE)}
            >
              {t('settings.resetPreviewSample')}
            </Button>
          )}
        </div>
        <div className="l4a-preview-box">{renameSample}</div>
      </div>
      <TextField
        label={t('settings.previewSampleTitle')}
        value={previewSample.title}
        onChange={(e) => setPreviewSample((s) => ({ ...s, title: e.target.value }))}
      />
      <div className="l4a-row-wrap" style={{ gap: 12 }}>
        <div style={{ flex: 1, minWidth: 160 }}>
          <TextField
            label={t('settings.previewSampleWorkshopId')}
            value={previewSample.workshopId}
            onChange={(e) => setPreviewSample((s) => ({ ...s, workshopId: e.target.value }))}
          />
        </div>
        <div style={{ flex: 1, minWidth: 160 }}>
          <TextField
            label={t('settings.previewSampleGroup')}
            value={previewSample.groupName}
            onChange={(e) => setPreviewSample((s) => ({ ...s, groupName: e.target.value }))}
          />
        </div>
      </div>

      {RENAME_BOOL_RULE_OPTIONS.map(({ key, labelKey }) => {
        const label = t(labelKey);
        return (
          <Fragment key={key}>
            <div className="l4a-divider" />
            <div className="l4a-setting-row">
              <span className="md-title-small">{label}</span>
              <Switch
                checked={effectiveRenameRules[key]}
                label={label}
                onChange={(v) => updateRule(key, v)}
              />
            </div>
            {key === 'cleanNonAscii' && effectiveRenameRules.cleanNonAscii && (
              <div className="l4a-setting-row">
                <span className="md-title-small">{t('settings.invalidCharReplace')}</span>
                <SegmentedButton<InvalidCharReplace>
                  ariaLabel={t('settings.invalidCharReplace')}
                  value={effectiveRenameRules.invalidCharReplace}
                  onChange={(v) => updateRule('invalidCharReplace', v)}
                  options={[
                    { value: 'underscore', label: t('settings.replace.underscore') },
                    { value: 'space', label: t('settings.replace.space') },
                    { value: 'empty', label: t('settings.replace.empty') },
                  ]}
                />
              </div>
            )}
          </Fragment>
        );
      })}

      <div className="l4a-divider" />
      <div className="l4a-setting-row">
        <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
          <span className="md-title-small">{t('settings.measureUtf8PathLimit')}</span>
          <span
            className="md-body-small"
            style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
          >
            {isWindows
              ? t('settings.measureUtf8PathLimitHintWindows')
              : t('settings.measureUtf8PathLimitHintFixed')}
          </span>
        </div>
        <Switch
          checked={effectiveRenameRules.measureUtf8PathLimit}
          disabled={!isWindows}
          label={t('settings.measureUtf8PathLimit')}
          onChange={(v) => {
            if (isWindows) {
              updateRule('measureUtf8PathLimit', v);
            }
          }}
        />
      </div>

      <div className="l4a-divider" />
      <TextField
        label={t('settings.maxFilenameLength')}
        type="number"
        min={0}
        max={240}
        value={effectiveRenameRules.maxFilenameLength}
        onChange={(e) =>
          updateRule(
            'maxFilenameLength',
            Math.max(0, Math.min(240, Number.parseInt(e.target.value || '0', 10) || 0)),
          )
        }
        trailing={
          <div className="l4a-row-wrap" style={{ gap: 4, flexWrap: 'nowrap' }}>
            <Button
              variant="outlined"
              size="sm"
              disabled={effectiveRenameRules.maxFilenameLength <= 0}
              onClick={() =>
                onUpdateRenameRules((curr) => {
                  const next = curr.maxFilenameLength - 10;
                  return {
                    ...curr,
                    maxFilenameLength: next < MIN_MAX_FILENAME_LENGTH ? 0 : next,
                  };
                })
              }
            >
              −
            </Button>
            <Button
              variant="outlined"
              size="sm"
              disabled={effectiveRenameRules.maxFilenameLength >= 240}
              onClick={() =>
                onUpdateRenameRules((curr) => ({
                  ...curr,
                  maxFilenameLength: Math.min(240, curr.maxFilenameLength + 10),
                }))
              }
            >
              +
            </Button>
          </div>
        }
      />
      {maxFilenameLengthError && (
        <span
          role="alert"
          className="md-body-small"
          style={{ color: 'var(--md-sys-color-error)' }}
        >
          {t('settings.maxFilenameLengthTooSmall', { min: MIN_MAX_FILENAME_LENGTH })}
        </span>
      )}
      <span
        className="md-body-small"
        style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
      >
        {t('settings.pathLimitNote')}
      </span>
    </section>
  );
}
