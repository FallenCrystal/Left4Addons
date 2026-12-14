import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  Activity,
  AlertCircle,
  Check,
  ExternalLink,
  Play,
  RefreshCw,
  Square,
  Terminal,
} from 'lucide-react';
import {
  LEFT4FILTERS_DOCS_URL,
  type AppConfig,
  type ClientFilterConfig,
  type LocalFilterStatus,
} from '../../../api/ipc';
import { Button, Callout, Switch, TextField } from '../../m3/primitives';
import { SettingRow } from './SettingPrimitives';

function formatWorkerModelSummary(status: LocalFilterStatus): string | null {
  const parts = [status.modelName, status.modelVersion, status.visionProvider].filter(Boolean);
  return parts.length > 0 ? parts.join(' · ') : null;
}

export interface FilterWorkerCardProps {
  filter: ClientFilterConfig;
  dirty: boolean;
  busy: boolean;
  filterStatusBusy: boolean;
  localStatus: LocalFilterStatus | null;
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
}

export function FilterWorkerCard({
  filter,
  dirty,
  busy,
  filterStatusBusy,
  localStatus,
  onUpdateFilter,
  onSaveDraftFirst,
  onRefreshLocalStatus,
  onTestLocalCommand,
  onOpenExternalUrl,
  onStartLocalService,
  onStopLocalService,
}: FilterWorkerCardProps) {
  const { t } = useTranslation();
  const [lastPing, setLastPing] = useState<{
    command: string;
    workingDir: string;
    status: LocalFilterStatus;
  } | null>(null);

  const serviceRunning = localStatus?.serviceState === 'running';
  const serviceTransitioning = localStatus?.serviceState === 'starting';
  const hasLocalCommand = filter.localCommand.trim().length > 0;
  const activePingSummary =
    lastPing &&
    lastPing.command === filter.localCommand.trim() &&
    lastPing.workingDir === (filter.localWorkingDir?.trim() ?? '')
      ? (formatWorkerModelSummary(lastPing.status) ?? 'OK')
      : null;
  const statusModelSummary = localStatus ? formatWorkerModelSummary(localStatus) : null;

  const handleTestCommand = async () => {
    const command = filter.localCommand.trim();
    if (!command) return;
    const workingDir = filter.localWorkingDir?.trim() || null;
    setLastPing(null);
    const result = await onTestLocalCommand(command, workingDir);
    if (result) {
      setLastPing({
        command,
        workingDir: workingDir ?? '',
        status: result,
      });
    }
  };

  const handleStartLocalService = async () => {
    if (!hasLocalCommand) return;
    if (dirty) {
      const saved = await onSaveDraftFirst();
      if (!saved) return;
    }
    await onStartLocalService();
  };

  const handleOpenDocs = () => {
    if (onOpenExternalUrl) {
      void onOpenExternalUrl(LEFT4FILTERS_DOCS_URL);
      return;
    }
    window.open(LEFT4FILTERS_DOCS_URL, '_blank', 'noopener,noreferrer');
  };

  return (
    <section className="l4a-section-card">
      <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
        <div className="l4a-row-wrap" style={{ gap: 8 }}>
          <Terminal size={17} style={{ color: 'var(--md-sys-color-primary)' }} />
          <span className="md-title-medium">{t('filter.settings.localCommandTitle')}</span>
        </div>
        <Button
          variant="text"
          size="sm"
          disabled={filterStatusBusy}
          icon={<RefreshCw size={14} className={filterStatusBusy ? 'md-spin' : undefined} />}
          onClick={() => void onRefreshLocalStatus()}
        >
          {t('filter.settings.refreshStatusBtn')}
        </Button>
      </div>

      <span
        className="md-body-small"
        style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
      >
        {t('filter.settings.localCommandHint')}
      </span>

      {localStatus && (
        <div className="l4a-filter-box">
          <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
            <div className="l4a-row-wrap" style={{ gap: 8 }}>
              <span className="md-label-medium">{t('filter.settings.serviceStateLabel')}</span>
              <span
                className="md-pill"
                data-tone={
                  localStatus.serviceState === 'running'
                    ? 'primary'
                    : localStatus.serviceState === 'error'
                      ? 'error'
                      : serviceTransitioning
                        ? 'tertiary'
                        : 'surface'
                }
              >
                {t(`filter.settings.serviceState.${localStatus.serviceState}`)}
              </span>
              {!localStatus.configured && (
                <span className="md-pill" data-tone="surface">
                  {t('filter.settings.notConfigured')}
                </span>
              )}
              {statusModelSummary && (
                <span className="md-pill md-mono" data-tone="secondary">
                  {statusModelSummary}
                </span>
              )}
            </div>
            {localStatus.runningPid && (
              <span
                className="md-body-small md-mono"
                style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
              >
                PID {localStatus.runningPid}
              </span>
            )}
          </div>

          {localStatus.stageMessage && (
            <span
              className="md-body-small"
              style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
            >
              {localStatus.stageMessage}
            </span>
          )}

          {localStatus.lastError && (
            <Callout
              tone="error"
              icon={<AlertCircle size={14} style={{ flexShrink: 0, marginTop: 2 }} />}
            >
              <span className="md-body-small selectable">{localStatus.lastError}</span>
            </Callout>
          )}
        </div>
      )}

      <TextField
        label={t('filter.settings.localCommandInput')}
        placeholder={t('filter.settings.localCommandPlaceholder')}
        value={filter.localCommand}
        onChange={(e) => onUpdateFilter((curr) => ({ ...curr, localCommand: e.target.value }))}
      />

      <TextField
        label={t('filter.settings.localWorkingDirInput')}
        placeholder={t('filter.settings.localWorkingDirPlaceholder')}
        value={filter.localWorkingDir ?? ''}
        onChange={(e) =>
          onUpdateFilter((curr) => ({
            ...curr,
            localWorkingDir: e.target.value || null,
          }))
        }
      />

      <span
        className="md-body-small"
        style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
      >
        {t('filter.settings.localFlagsTip')}
      </span>

      <SettingRow label={t('filter.settings.autoStartService')}>
        <Switch
          checked={filter.autoStartLocalService}
          label={t('filter.settings.autoStartService')}
          onChange={(next) =>
            onUpdateFilter((curr) => ({ ...curr, autoStartLocalService: next }))
          }
        />
      </SettingRow>

      {activePingSummary && (
        <Callout
          icon={
            <Check
              size={14}
              style={{ color: 'var(--md-sys-color-primary)', flexShrink: 0, marginTop: 2 }}
            />
          }
        >
          <span className="md-body-small md-mono selectable">
            {t('filter.settings.lastPingOk', { model: activePingSummary })}
          </span>
        </Callout>
      )}

      <div className="l4a-row-wrap">
        <Button
          variant="filled"
          size="sm"
          disabled={busy || filterStatusBusy || serviceTransitioning || !hasLocalCommand}
          icon={<Activity size={14} />}
          onClick={() => void handleTestCommand()}
        >
          {t('filter.settings.pingCommandBtn')}
        </Button>

        {serviceRunning ? (
          <Button
            variant="outlined"
            tone="error"
            size="sm"
            disabled={busy || filterStatusBusy || serviceTransitioning}
            icon={<Square size={13} />}
            onClick={() => void onStopLocalService()}
          >
            {t('filter.settings.stopServiceBtn')}
          </Button>
        ) : (
          <Button
            variant="tonal"
            size="sm"
            disabled={busy || filterStatusBusy || serviceTransitioning || !hasLocalCommand}
            icon={<Play size={14} />}
            onClick={() => void handleStartLocalService()}
          >
            {t('filter.settings.startServiceBtn')}
          </Button>
        )}

        <Button
          variant="outlined"
          size="sm"
          icon={<ExternalLink size={14} />}
          onClick={handleOpenDocs}
        >
          {t('filter.settings.setupDocsBtn')}
        </Button>
      </div>
    </section>
  );
}
