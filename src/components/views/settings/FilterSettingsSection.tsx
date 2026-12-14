import { useEffect } from 'react';
import { useTranslation } from 'react-i18next';
import { AlertTriangle, Trash2 } from 'lucide-react';
import type {
  AddonId,
  AddonNamePreference,
  AddonSummary,
  AppConfig,
  ClientFilterConfig,
  FilterEvaluationTarget,
  FilterExclusionRecord,
  FilterFailureDisplay,
  FilterItemVerdict,
  FilterScoreTarget,
  FlaggedItemAction,
  LocalFilterStatus,
  UpsertFilterExclusionRequest,
} from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import type { FilterEvaluationLogEntry } from '../../../state/controller/useContentFilter';
import { isAutomaticFilterTargetEnabled } from '../../../utils/contentFilter';
import { formatTimestamp } from '../../../utils/format';
import { Button, Callout, Select, Switch } from '../../m3/primitives';
import { FilterExclusionsList } from './FilterExclusionsList';
import { FilterSandboxBox } from './FilterSandboxBox';
import { FilterWorkerCard } from './FilterWorkerCard';
import { NumericTextField, SettingRow } from './SettingPrimitives';

export interface FilterSettingsSectionProps {
  effectiveConfig: AppConfig;
  dirty: boolean;
  busy: boolean;
  filterStatusBusy: boolean;
  localStatus: LocalFilterStatus | null;
  evaluationLog: readonly FilterEvaluationLogEntry[];
  addons: AddonSummary[];
  namePreference: AddonNamePreference;
  exclusions: FilterExclusionRecord[];
  onUpdateFilter: (updater: (curr: ClientFilterConfig) => ClientFilterConfig) => void;
  onSaveDraftFirst: () => Promise<AppConfig | null>;
  onRefreshLocalStatus: () => Promise<LocalFilterStatus | null>;
  onTestLocalCommand: (
    command: string,
    workingDir?: string | null,
  ) => Promise<LocalFilterStatus | null>;
  onOpenExternalUrl?: (url: string) => unknown;
  onStartLocalService: () => Promise<LocalFilterStatus | null>;
  onStopLocalService: () => Promise<LocalFilterStatus | null>;
  onClearFilterCache: () => Promise<number | null>;
  onRetryFailedEvaluations: () => void;
  onEvaluateSandbox: (target: FilterEvaluationTarget) => Promise<FilterItemVerdict | null>;
  onUpsertExclusion: (request: UpsertFilterExclusionRequest) => Promise<boolean>;
  onDeleteExclusion: (addonId: AddonId) => Promise<boolean>;
  onSelectAddon?: (addon: AddonSummary) => void;
}

const SCORE_TARGET_OPTIONS: FilterScoreTarget[] = [
  'overall',
  'nsfw',
  'gore',
  'max_category',
];

const FLAGGED_ACTION_OPTIONS: FlaggedItemAction[] = [
  'mark_only',
  'hide_image',
  'blur_card',
  'hide_card',
];

export function FilterSettingsSection({
  effectiveConfig,
  dirty,
  busy,
  filterStatusBusy,
  localStatus,
  evaluationLog,
  addons,
  namePreference,
  exclusions,
  onUpdateFilter,
  onSaveDraftFirst,
  onRefreshLocalStatus,
  onTestLocalCommand,
  onOpenExternalUrl,
  onStartLocalService,
  onStopLocalService,
  onClearFilterCache,
  onRetryFailedEvaluations,
  onEvaluateSandbox,
  onUpsertExclusion,
  onDeleteExclusion,
  onSelectAddon,
}: FilterSettingsSectionProps) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();

  const filter = effectiveConfig.filter;
  const hasFailedTargets = Array.from(filterCtx.failedTargetKeys).some((targetKey) =>
    isAutomaticFilterTargetEnabled(targetKey, filterCtx.filterConfig),
  );

  useEffect(() => {
    void onRefreshLocalStatus();
  }, [onRefreshLocalStatus]);

  return (
    <>
      {/* 1. Master Switch, Scope & Source */}
      <section className="l4a-section-card">
        <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
          <span className="md-title-medium">{t('filter.settings.scopeTitle')}</span>
          <Switch
            checked={filter.enabled}
            label={t('filter.settings.enabled')}
            onChange={(next) => onUpdateFilter((curr) => ({ ...curr, enabled: next }))}
          />
        </div>

        <div className="l4a-divider" />

        <SettingRow label={t('filter.settings.applyToWorkshop')}>
          <Switch
            checked={filter.applyToWorkshop}
            label={t('filter.settings.applyToWorkshop')}
            onChange={(next) =>
              onUpdateFilter((curr) => ({ ...curr, applyToWorkshop: next }))
            }
          />
        </SettingRow>

        <div className="l4a-divider" />

        <SettingRow label={t('filter.settings.applyToLibrary')}>
          <Switch
            checked={filter.applyToLibrary}
            label={t('filter.settings.applyToLibrary')}
            onChange={(next) =>
              onUpdateFilter((curr) => ({ ...curr, applyToLibrary: next }))
            }
          />
        </SettingRow>

        <div className="l4a-divider" />

        <details className="l4a-filter-log">
          <summary className="md-title-small">{t('filter.settings.logsTitle')}</summary>
          <div className="l4a-filter-log-body">
            {evaluationLog.length > 0 ? (
              <ul className="l4a-filter-log-entries">
                {evaluationLog.map((entry) => (
                  <li key={entry.id} className="md-body-small selectable">
                    <div className="l4a-row-wrap md-mono">
                      <time dateTime={entry.at}>{formatTimestamp(entry.at)}</time>
                      <span>{entry.targetKey}</span>
                    </div>
                    {entry.status === 'incomplete'
                      ? t('filter.evalIncompleteDetail')
                      : entry.error || t('filter.evalFailed')}
                  </li>
                ))}
              </ul>
            ) : (
              <span className="md-body-small">{t('filter.settings.logsEmpty')}</span>
            )}
            {hasFailedTargets && (
              <Button
                variant="text"
                size="sm"
                disabled={busy || filterStatusBusy}
                onClick={onRetryFailedEvaluations}
              >
                {t('filter.settings.recheckFailed')}
              </Button>
            )}
          </div>
        </details>
      </section>

      {/* 2. Local CLI Worker (Left4Filters stdio) */}
      <FilterWorkerCard
        filter={filter}
        dirty={dirty}
        busy={busy}
        filterStatusBusy={filterStatusBusy}
        localStatus={localStatus}
        onUpdateFilter={onUpdateFilter}
        onSaveDraftFirst={onSaveDraftFirst}
        onRefreshLocalStatus={onRefreshLocalStatus}
        onTestLocalCommand={onTestLocalCommand}
        onOpenExternalUrl={onOpenExternalUrl}
        onStartLocalService={onStartLocalService}
        onStopLocalService={onStopLocalService}
      />

      {/* 3. Score Target, Flagging Threshold & Image Budget */}
      <section className="l4a-section-card">
        <span className="md-title-medium">{t('filter.settings.routingTitle')}</span>

        <SettingRow label={t('filter.settings.scoreTarget')} wrap>
          <Select<FilterScoreTarget>
            ariaLabel={t('filter.settings.scoreTarget')}
            value={filter.scoreTarget}
            onChange={(next) => onUpdateFilter((curr) => ({ ...curr, scoreTarget: next }))}
            options={SCORE_TARGET_OPTIONS.map((st) => ({
              value: st,
              label: t(`filter.settings.scoreTargets.${st}`),
            }))}
          />
        </SettingRow>

        <div className="l4a-filter-box">
          <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
            <span className="md-title-small">{t('filter.settings.enableDirectFlag')}</span>
            <Switch
              compact
              checked={filter.enableDirectFlag}
              label={t('filter.settings.enableDirectFlag')}
              onChange={(next) =>
                onUpdateFilter((curr) => ({ ...curr, enableDirectFlag: next }))
              }
            />
          </div>
          <div className="l4a-filter-param-grid">
            <NumericTextField
              label={t('filter.settings.flagThreshold')}
              min={0.01}
              max={1}
              disabled={!filter.enableDirectFlag}
              value={filter.flagThreshold}
              onCommit={(flagThreshold) =>
                onUpdateFilter((curr) => ({ ...curr, flagThreshold }))
              }
            />
            <NumericTextField
              label={t('filter.settings.maxImages')}
              min={1}
              max={8}
              integer
              value={filter.maxImages}
              onCommit={(maxImages) =>
                onUpdateFilter((curr) => ({ ...curr, maxImages }))
              }
            />
          </div>
        </div>

        <span
          className="md-body-small"
          style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
        >
          {t('filter.settings.routingHint')}
        </span>

        {!filter.enableDirectFlag && (
          <Callout
            icon={
              <AlertTriangle
                size={15}
                style={{ color: 'var(--md-sys-color-tertiary)', flexShrink: 0, marginTop: 2 }}
              />
            }
          >
            <span className="md-body-small">
              {t('filter.settings.routingDisabledWarning')}
            </span>
          </Callout>
        )}
      </section>

      {/* 5. Flagged Actions, Modality Subdivision, Sandbox & Exclusions Overview */}
      <section className="l4a-section-card">
        <span className="md-title-medium">{t('filter.settings.actionsTitle')}</span>

        <SettingRow label={t('filter.settings.flaggedAction')} wrap>
          <Select<FlaggedItemAction>
            ariaLabel={t('filter.settings.flaggedAction')}
            value={filter.flaggedAction}
            onChange={(next) => onUpdateFilter((curr) => ({ ...curr, flaggedAction: next }))}
            options={FLAGGED_ACTION_OPTIONS.map((act) => ({
              value: act,
              label: t(`filter.settings.actions.${act}`),
            }))}
          />
        </SettingRow>

        <span
          className="md-body-small"
          style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
        >
          {t('filter.settings.detailAlwaysBlurNote')}
        </span>

        <div className="l4a-divider" />

        <SettingRow label={t('filter.settings.failureDisplay')} wrap>
          <Select<FilterFailureDisplay>
            ariaLabel={t('filter.settings.failureDisplay')}
            value={filter.failureDisplay ?? 'notice'}
            onChange={(next) => onUpdateFilter((curr) => ({ ...curr, failureDisplay: next }))}
            options={[
              { value: 'notice', label: t('filter.settings.failureOptions.notice') },
              { value: 'as_flagged', label: t('filter.settings.failureOptions.as_flagged') },
            ]}
          />
        </SettingRow>

        <div className="l4a-divider" />

        <SettingRow label={t('filter.settings.subdivideModalities')}>
          <Switch
            checked={filter.subdivideModalities}
            label={t('filter.settings.subdivideModalities')}
            onChange={(next) =>
              onUpdateFilter((curr) => ({ ...curr, subdivideModalities: next }))
            }
          />
        </SettingRow>

        <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
          <div style={{ flex: '1 1 220px', maxWidth: 280 }}>
            <NumericTextField
              label={t('filter.settings.modalityThreshold')}
              min={0.01}
              max={1}
              disabled={!filter.subdivideModalities}
              value={filter.modalityThreshold}
              onCommit={(modalityThreshold) =>
                onUpdateFilter((curr) => ({ ...curr, modalityThreshold }))
              }
            />
          </div>
          <Button
            variant="outlined"
            size="sm"
            disabled={busy || filterStatusBusy}
            icon={<Trash2 size={14} />}
            onClick={() => void onClearFilterCache()}
          >
            {t('filter.settings.clearCacheBtn')}
          </Button>
        </div>

        <div className="l4a-divider" />

        {/* Quick Test Sandbox */}
        <FilterSandboxBox
          dirty={dirty}
          busy={busy}
          filterStatusBusy={filterStatusBusy}
          onSaveDraftFirst={onSaveDraftFirst}
          onEvaluateSandbox={onEvaluateSandbox}
        />

        <div className="l4a-divider" />

        {/* Library Exclusions Overview */}
        <FilterExclusionsList
          addons={addons}
          exclusions={exclusions}
          namePreference={namePreference}
          busy={busy}
          onUpsertExclusion={onUpsertExclusion}
          onDeleteExclusion={onDeleteExclusion}
          onSelectAddon={onSelectAddon}
        />
      </section>
    </>
  );
}
