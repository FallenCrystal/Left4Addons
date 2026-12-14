import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { AlertTriangle, ArrowUpCircle, CloudOff, Download, RefreshCw, Trash2 } from 'lucide-react';
import type { AddonSummary, SyncReport } from '../../../api/ipc';
import type { LiveDownloadState } from '../../../state/useAppController';
import { formatTimestamp } from '../../../utils/format';
import { Button, EmptyState, IconButton } from '../../m3/primitives';

function SyncReportSection({
  title,
  count,
  pillTone,
  gap = 8,
  listWrapped = true,
  children,
}: {
  title: string;
  count: number;
  pillTone: 'tertiary' | 'error' | 'secondary' | 'surface';
  gap?: number;
  listWrapped?: boolean;
  children: ReactNode;
}) {
  if (count === 0) return null;
  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap }}>
      <div className="l4a-row-wrap">
        <span className="md-label-medium">{title}</span>
        <span className="md-pill" data-tone={pillTone}>
          {count}
        </span>
      </div>
      {listWrapped ? <div className="l4a-list">{children}</div> : children}
    </div>
  );
}

export interface SyncReportTabProps {
  syncReport: SyncReport | null;
  syncing: boolean;
  busy: boolean;
  addonsByWid: ReadonlyMap<string, AddonSummary>;
  liveDownloads: Record<string, LiveDownloadState>;
  resolveSafeWidTitle: (
    wid: string,
    rawFallback?: string | null,
    addonId?: string,
  ) => string | undefined;
  addonLabel: (wid: string) => string | undefined;
  safeTitleHint: (wid: string, rawHint?: string | null) => string | undefined;
  onSync: () => void;
  onDownloadItem: (workshopId: string, title?: string) => void;
  onUpdateItem: (workshopId: string, title?: string) => void;
  onSafeDeleteObsolete: (workshopId: string) => void;
}

export function SyncReportTab({
  syncReport,
  syncing,
  busy,
  addonsByWid,
  liveDownloads,
  resolveSafeWidTitle,
  addonLabel,
  safeTitleHint,
  onSync,
  onDownloadItem,
  onUpdateItem,
  onSafeDeleteObsolete,
}: SyncReportTabProps) {
  const { t } = useTranslation();

  if (!syncReport) {
    return (
      <EmptyState
        icon={<RefreshCw size={24} />}
        title={t('tasks.emptySync')}
        action={
          <Button variant="filled" disabled={syncing} onClick={onSync}>
            {t('nav.sync')}
          </Button>
        }
      />
    );
  }

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
      <div className="md-chip-row">
        <span className="md-pill" data-tone="secondary">
          {t('tasks.checked', { count: syncReport.checkedItems })}
        </span>
      </div>

      <SyncReportSection
        title={t('tasks.updates')}
        count={syncReport.updatesAvailable.length}
        pillTone="tertiary"
      >
        {syncReport.updatesAvailable.map((item) => {
          const current = addonsByWid.get(item.workshopId);
          const stillNeedsUpdate = !current || current.updateAvailable;
          const downloading = Boolean(liveDownloads[item.workshopId]);
          const displayTitle =
            resolveSafeWidTitle(item.workshopId, item.title, item.addonId) ?? `#${item.workshopId}`;
          return (
            <div key={item.addonId} className="l4a-list-row" style={{ cursor: 'default' }}>
              <ArrowUpCircle
                size={18}
                style={{ color: 'var(--md-sys-color-tertiary)', flexShrink: 0 }}
              />
              <div className="l4a-list-main">
                <span className="md-title-small l4a-truncate">{displayTitle}</span>
                <span
                  className="md-body-small md-mono"
                  style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                >
                  #{item.workshopId} · {formatTimestamp(item.remoteTimeUpdated)}
                </span>
              </div>
              {stillNeedsUpdate && (
                <IconButton
                  size="sm"
                  variant="tonal"
                  disabled={downloading}
                  label={t('common.update')}
                  onClick={() =>
                    onUpdateItem(item.workshopId, safeTitleHint(item.workshopId, item.title))
                  }
                >
                  <ArrowUpCircle size={15} />
                </IconButton>
              )}
            </div>
          );
        })}
      </SyncReportSection>

      <SyncReportSection
        title={t('tasks.removed')}
        count={syncReport.removedUpstream.length}
        pillTone="error"
      >
        {syncReport.removedUpstream.map((item) => {
          const displayTitle =
            resolveSafeWidTitle(item.workshopId, item.title, item.addonId) ?? `#${item.workshopId}`;
          return (
            <div key={item.addonId} className="l4a-list-row" style={{ cursor: 'default' }}>
              <CloudOff size={18} style={{ color: 'var(--md-sys-color-error)', flexShrink: 0 }} />
              <div className="l4a-list-main">
                <span className="md-title-small l4a-truncate">{displayTitle}</span>
                <span
                  className="md-body-small md-mono"
                  style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                >
                  #{item.workshopId}
                </span>
              </div>
              {item.localFilePreserved && (
                <span className="md-pill" data-tone="surface">
                  {t('tasks.localPreserved')}
                </span>
              )}
            </div>
          );
        })}
      </SyncReportSection>

      <SyncReportSection
        title={t('tasks.obsoleteDeps')}
        count={syncReport.obsoleteDependencies.length}
        pillTone="secondary"
      >
        {syncReport.obsoleteDependencies.map((dep) => {
          const currentAddon = addonsByWid.get(dep.dependencyWorkshopId);
          const currentlyInstalled = currentAddon?.installState === 'installed';
          const depLabel =
            resolveSafeWidTitle(dep.dependencyWorkshopId, dep.dependencyTitle) ??
            `#${dep.dependencyWorkshopId}`;
          const parentLabels = dep.remainingActiveParents
            .map((wid) => addonLabel(wid) ?? `#${wid}`)
            .join(', ');
          return (
            <div
              key={dep.dependencyWorkshopId}
              className="l4a-list-row"
              style={{ cursor: 'default' }}
            >
              <div className="l4a-list-main">
                <span className="md-title-small l4a-truncate">{depLabel}</span>
                <span
                  className="md-body-small"
                  style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                >
                  {dep.canSafelyRemove
                    ? t('tasks.safeRemove')
                    : t('tasks.stillUsed', { parents: parentLabels })}
                </span>
              </div>
              {dep.canSafelyRemove && currentlyInstalled && (
                <IconButton
                  size="sm"
                  disabled={busy}
                  label={t('common.delete')}
                  onClick={() => onSafeDeleteObsolete(dep.dependencyWorkshopId)}
                >
                  <Trash2 size={15} />
                </IconButton>
              )}
            </div>
          );
        })}
      </SyncReportSection>

      <SyncReportSection
        title={t('tasks.depDiffs')}
        count={syncReport.dependencyDiffs.length}
        pillTone="surface"
      >
        {syncReport.dependencyDiffs.map((diff) => {
          const parentLabel =
            resolveSafeWidTitle(diff.parentWorkshopId, diff.parentTitle) ??
            `#${diff.parentWorkshopId}`;
          return (
            <div
              key={diff.parentWorkshopId}
              className="l4a-list-row"
              style={{ cursor: 'default' }}
            >
              <div className="l4a-list-main">
                <span className="md-title-small l4a-truncate">{parentLabel}</span>
                <div className="l4a-row-wrap">
                  {diff.addedDependencies.map((id) => {
                    const installed = addonsByWid.get(id)?.installState === 'installed';
                    return (
                      <Button
                        key={id}
                        variant={installed ? 'text' : 'tonal'}
                        size="sm"
                        disabled={installed || Boolean(liveDownloads[id])}
                        icon={<Download size={12} />}
                        onClick={() =>
                          onDownloadItem(id, safeTitleHint(id, addonsByWid.get(id)?.title))
                        }
                      >
                        +{id}
                      </Button>
                    );
                  })}
                  {diff.removedDependencies.map((id) => (
                    <span key={id} className="md-pill md-mono" data-tone="surface">
                      -{id}
                    </span>
                  ))}
                </div>
              </div>
            </div>
          );
        })}
      </SyncReportSection>

      <SyncReportSection
        title={t('tasks.collectionDiffs')}
        count={syncReport.collectionDiffs.length}
        pillTone="surface"
      >
        {syncReport.collectionDiffs.map((diff) => (
          <div key={diff.collectionId} className="l4a-list-row" style={{ cursor: 'default' }}>
            <div className="l4a-list-main">
              <span className="md-title-small l4a-truncate">{diff.title}</span>
              <div className="l4a-row-wrap">
                {diff.addedItems.map((id) => {
                  const installed = addonsByWid.get(id)?.installState === 'installed';
                  return (
                    <Button
                      key={`add-${id}`}
                      variant={installed ? 'text' : 'tonal'}
                      size="sm"
                      disabled={installed || Boolean(liveDownloads[id])}
                      icon={<Download size={12} />}
                      onClick={() =>
                        onDownloadItem(id, safeTitleHint(id, addonsByWid.get(id)?.title))
                      }
                    >
                      +{addonLabel(id) ?? id}
                    </Button>
                  );
                })}
                {diff.removedItems.map((id) => (
                  <span key={`rem-${id}`} className="md-pill md-mono" data-tone="error">
                    -{addonLabel(id) ?? id}
                  </span>
                ))}
              </div>
            </div>
          </div>
        ))}
      </SyncReportSection>

      <SyncReportSection
        title={t('tasks.warnings')}
        count={syncReport.warnings.length}
        pillTone="error"
        gap={6}
        listWrapped={false}
      >
        {syncReport.warnings.map((w, idx) => (
          <div
            key={`${idx}-${w}`}
            className="l4a-path-chip"
            style={{
              backgroundColor: 'var(--md-sys-color-error-container)',
              color: 'var(--md-sys-color-on-error-container)',
            }}
          >
            <AlertTriangle size={14} style={{ flexShrink: 0 }} />
            <span>{w}</span>
          </div>
        ))}
      </SyncReportSection>
    </div>
  );
}
