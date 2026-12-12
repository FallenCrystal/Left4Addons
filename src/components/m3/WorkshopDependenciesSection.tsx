import { useTranslation } from 'react-i18next';
import { Download, RefreshCw } from 'lucide-react';
import type { AddonNamePreference, AddonSummary } from '../../api/ipc';
import { useContentFilterContext } from '../../state/ContentFilterContext';
import type { LiveDownloadState } from '../../state/useAppController';
import {
  formatRedactedAddonLabel,
  isLinkedWorkshopTitleRedacted,
} from '../../utils/contentFilter';
import { formatAddonDisplayName } from '../../utils/format';
import { Button, IconButton, LoadingIndicator } from './primitives';
import type { WorkshopDependencyCheckController } from './useWorkshopDependencyCheck';

export function WorkshopDependenciesSection({
  label,
  mutedLabel = false,
  controller,
  canManualCheck,
  addonsByWid,
  liveDownloads,
  namePreference = 'workshop_title',
  onDownload,
  onSelectAddon,
}: {
  label: string;
  mutedLabel?: boolean;
  controller: WorkshopDependencyCheckController;
  canManualCheck: boolean;
  addonsByWid: ReadonlyMap<string, AddonSummary>;
  liveDownloads: Record<string, LiveDownloadState>;
  namePreference?: AddonNamePreference;
  onDownload: (workshopId: string, title?: string) => void;
  onSelectAddon?: (addon: AddonSummary) => void;
}) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const { effectiveDependencies, isCheckingDeps, checkedResult, triggerManualCheck } = controller;

  const missingDeps = effectiveDependencies.filter((dep) => {
    const depLocal = addonsByWid.get(dep.workshopId);
    return depLocal?.installState !== 'installed' && !liveDownloads[dep.workshopId];
  });

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
      <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
        <div className="l4a-row-wrap" style={{ gap: 6 }}>
          <span
            className="md-label-medium"
            style={mutedLabel ? { color: 'var(--md-sys-color-on-surface-variant)' } : undefined}
          >
            {label}
          </span>
          {effectiveDependencies.length > 0 && (
            <span className="md-pill" data-tone="secondary">
              {effectiveDependencies.length}
            </span>
          )}
          {isCheckingDeps && (
            <LoadingIndicator size="sm" label={t('detail.checkingDependencies')} />
          )}
        </div>
        <div className="l4a-row-wrap" style={{ gap: 4 }}>
          {missingDeps.length > 1 && (
            <Button
              variant="tonal"
              size="sm"
              icon={<Download size={13} />}
              onClick={() => {
                for (const dep of missingDeps) {
                  const depLocal = addonsByWid.get(dep.workshopId);
                  const rawTitle = dep.title ?? depLocal?.title;
                  const redacted = isLinkedWorkshopTitleRedacted(
                    dep.workshopId,
                    depLocal,
                    rawTitle,
                    filterCtx,
                  );
                  onDownload(dep.workshopId, redacted ? undefined : rawTitle);
                }
              }}
            >
              {t('detail.downloadMissingDeps', { count: missingDeps.length })}
            </Button>
          )}
          {canManualCheck && (
            <IconButton
              size="sm"
              label={t('detail.checkDependencies')}
              disabled={isCheckingDeps}
              onClick={triggerManualCheck}
            >
              <RefreshCw size={15} className={isCheckingDeps ? 'md-spin' : undefined} />
            </IconButton>
          )}
        </div>
      </div>

      {effectiveDependencies.length > 0 ? (
        <div className="l4a-list">
          {effectiveDependencies.map((dep) => {
            const depLocal = addonsByWid.get(dep.workshopId);
            const depInstalled = depLocal?.installState === 'installed';
            const depDl = liveDownloads[dep.workshopId];
            const rawDepTitle =
              dep.title ||
              (depLocal ? formatAddonDisplayName(depLocal, namePreference) : undefined);
            const depRedacted = isLinkedWorkshopTitleRedacted(
              dep.workshopId,
              depLocal,
              rawDepTitle,
              filterCtx,
            );
            const depDisplayTitle = depRedacted
              ? formatRedactedAddonLabel(dep.workshopId, t)
              : rawDepTitle || `#${dep.workshopId}`;
            const safeDepTitle = depRedacted ? undefined : rawDepTitle;

            return (
              <div
                key={dep.workshopId}
                className="l4a-list-row"
                style={{ cursor: 'default' }}
              >
                {depLocal && onSelectAddon ? (
                  <button
                    type="button"
                    className="l4a-card-trigger l4a-list-main"
                    onClick={() => onSelectAddon(depLocal)}
                  >
                    <span className="md-title-small l4a-truncate">{depDisplayTitle}</span>
                    <span
                      className="md-body-small md-mono"
                      style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                    >
                      #{dep.workshopId}
                    </span>
                  </button>
                ) : (
                  <div className="l4a-list-main">
                    <span className="md-title-small l4a-truncate">{depDisplayTitle}</span>
                    <span
                      className="md-body-small md-mono"
                      style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                    >
                      #{dep.workshopId}
                    </span>
                  </div>
                )}

                {depInstalled ? (
                  <Button variant="text" size="sm" disabled icon={<Download size={13} />}>
                    {t('workshop.status.installed')}
                  </Button>
                ) : depDl ? (
                  <Button variant="outlined" size="sm" disabled>
                    {depDl.cancelling ? t('common.cancelling') : `${depDl.percent}%`}
                  </Button>
                ) : (
                  <Button
                    variant="tonal"
                    size="sm"
                    icon={<Download size={13} />}
                    onClick={() => onDownload(dep.workshopId, safeDepTitle)}
                  >
                    {t('common.download')}
                  </Button>
                )}
              </div>
            );
          })}
        </div>
      ) : isCheckingDeps ? (
        <span
          className="md-body-small"
          style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
        >
          {t('detail.checkingDependencies')}
        </span>
      ) : (
        <span
          className="md-body-small"
          style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
        >
          {checkedResult && !checkedResult.authoritative
            ? t('detail.dependenciesUnavailable')
            : t('detail.noDependencies')}
        </span>
      )}
    </div>
  );
}
