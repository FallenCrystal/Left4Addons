import { useCallback, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Trash2, X } from 'lucide-react';
import type { TaskRecord } from '../../../api/ipc';
import type { LiveDownloadState } from '../../../state/useAppController';
import {
  formatBytes,
  formatSpeed,
  formatTimestamp,
  translateBackendMessage,
} from '../../../utils/format';
import { Button, IconButton, LinearProgress } from '../../m3/primitives';

export interface TaskQueueSectionsProps {
  activeList: LiveDownloadState[];
  activeTasksByWid: ReadonlyMap<string, TaskRecord>;
  historyTasks: TaskRecord[];
  resolveSafeWidTitle: (
    wid: string,
    rawFallback?: string | null,
    addonId?: string,
  ) => string | undefined;
  onCancelDownload: (workshopId: string) => void;
  onClearTask: (taskId: string) => Promise<boolean> | void;
  onClearFinishedTasks: () => Promise<number> | void;
}

export function TaskQueueSections({
  activeList,
  activeTasksByWid,
  historyTasks,
  resolveSafeWidTitle,
  onCancelDownload,
  onClearTask,
  onClearFinishedTasks,
}: TaskQueueSectionsProps) {
  const { t } = useTranslation();
  const [clearingAll, setClearingAll] = useState(false);
  const [clearingIds, setClearingIds] = useState<Set<string>>(() => new Set());

  const handleClearTask = useCallback(
    async (taskId: string) => {
      setClearingIds((prev) => {
        if (prev.has(taskId)) return prev;
        const next = new Set(prev);
        next.add(taskId);
        return next;
      });
      try {
        await onClearTask(taskId);
      } finally {
        setClearingIds((prev) => {
          if (!prev.has(taskId)) return prev;
          const next = new Set(prev);
          next.delete(taskId);
          return next;
        });
      }
    },
    [onClearTask],
  );

  const handleClearFinishedTasks = useCallback(async () => {
    setClearingAll(true);
    try {
      await onClearFinishedTasks();
    } finally {
      setClearingAll(false);
    }
  }, [onClearFinishedTasks]);

  const hasClearableTasks = useMemo(
    () => historyTasks.some((task) => task.status !== 'running' && task.status !== 'queued'),
    [historyTasks],
  );

  return (
    <>
      {activeList.length > 0 && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          <span className="md-label-medium" style={{ color: 'var(--md-sys-color-primary)' }}>
            {t('tasks.active')}
          </span>
          {activeList.map((dl) => {
            const taskRecord = activeTasksByWid.get(dl.workshopId);
            const resolvedTitle = resolveSafeWidTitle(
              dl.workshopId,
              dl.title?.trim() || taskRecord?.targetTitle?.trim(),
            );
            const isQueued = !dl.hasProgress && !dl.cancelling && taskRecord?.status === 'queued';
            const statusLabel = dl.cancelling
              ? t('common.cancelling')
              : isQueued
                ? t('tasks.status.queued')
                : `${dl.percent}%`;
            const progressLabel = resolvedTitle ?? `#${dl.workshopId}`;

            return (
              <div key={dl.workshopId} className="l4a-section-card" style={{ padding: 14, gap: 8 }}>
                <div
                  className="l4a-row-wrap"
                  style={{
                    justifyContent: 'space-between',
                    flexWrap: 'nowrap',
                    alignItems: 'flex-start',
                  }}
                >
                  <div className="l4a-list-main" style={{ gap: 2 }}>
                    {resolvedTitle ? (
                      <>
                        <span className="md-title-small l4a-truncate">{resolvedTitle}</span>
                        <span
                          className="md-body-small md-mono"
                          style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                        >
                          #{dl.workshopId}
                        </span>
                      </>
                    ) : (
                      <span className="md-title-small md-mono">#{dl.workshopId}</span>
                    )}
                  </div>
                  <div className="l4a-row-wrap" style={{ flexShrink: 0, flexWrap: 'nowrap' }}>
                    <span className="md-label-medium">{statusLabel}</span>
                    <IconButton
                      size="sm"
                      disabled={dl.cancelling}
                      label={t('common.cancel')}
                      onClick={() => onCancelDownload(dl.workshopId)}
                    >
                      <X size={15} />
                    </IconButton>
                  </div>
                </div>
                <LinearProgress
                  value={dl.percent}
                  indeterminate={dl.cancelling || isQueued || dl.percent === 0}
                  label={progressLabel}
                />
                <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
                  <span
                    className="md-body-small"
                    style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                  >
                    {dl.total
                      ? `${formatBytes(dl.downloaded)} / ${formatBytes(dl.total)}`
                      : formatBytes(dl.downloaded)}
                  </span>
                  <span
                    className="md-body-small md-mono"
                    style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                  >
                    {dl.hasProgress && !isQueued ? formatSpeed(dl.speedBps) : ''}
                  </span>
                </div>
              </div>
            );
          })}
        </div>
      )}

      {historyTasks.length > 0 && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
          <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
            <span
              className="md-label-medium"
              style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
            >
              {t('tasks.history')}
            </span>
            {hasClearableTasks && (
              <Button
                variant="text"
                size="sm"
                disabled={clearingAll || clearingIds.size > 0}
                icon={<Trash2 size={14} />}
                onClick={() => void handleClearFinishedTasks()}
              >
                {t('tasks.clearAll')}
              </Button>
            )}
          </div>
          <div className="l4a-list">
            {historyTasks.slice(0, 40).map((task) => {
              const tone =
                task.status === 'completed'
                  ? 'primary'
                  : task.status === 'failed'
                    ? 'error'
                    : task.status === 'running' || task.status === 'queued'
                      ? 'tertiary'
                      : 'surface';
              const canClear = task.status !== 'running' && task.status !== 'queued';
              const resolvedTitle =
                task.kind === 'download'
                  ? resolveSafeWidTitle(task.targetId, task.targetTitle)
                  : undefined;
              const translatedError = task.error
                ? translateBackendMessage(task.error, t)
                : undefined;
              const detailText = translatedError || task.message || formatTimestamp(task.updatedAt);
              return (
                <div
                  key={task.id}
                  className="l4a-list-row"
                  style={{ minHeight: 56, cursor: 'default' }}
                >
                  <div className="l4a-list-main">
                    {resolvedTitle && (
                      <span className="md-title-small l4a-truncate">{resolvedTitle}</span>
                    )}
                    <div className="l4a-row-wrap">
                      <span className={resolvedTitle ? 'md-body-small' : 'md-title-small'}>
                        {t(`tasks.kind.${task.kind}`)}
                      </span>
                      <span
                        className="md-body-small md-mono"
                        style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                      >
                        {task.kind === 'download' ? `#${task.targetId}` : task.targetId}
                      </span>
                    </div>
                    <span
                      className={task.error ? 'md-body-small' : 'md-body-small l4a-truncate'}
                      style={{
                        color: 'var(--md-sys-color-on-surface-variant)',
                        overflowWrap: task.error ? 'anywhere' : undefined,
                      }}
                    >
                      {detailText}
                    </span>
                  </div>
                  <div className="l4a-list-trailing">
                    <span className="md-pill" data-tone={tone}>
                      {t(`tasks.status.${task.status}`)}
                    </span>
                    {canClear && (
                      <IconButton
                        size="sm"
                        disabled={clearingAll || clearingIds.has(task.id)}
                        label={t('tasks.clearSingle')}
                        onClick={() => void handleClearTask(task.id)}
                      >
                        <X size={15} />
                      </IconButton>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      )}
    </>
  );
}
