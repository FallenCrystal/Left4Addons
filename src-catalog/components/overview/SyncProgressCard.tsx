import { Activity, Play, RotateCcw } from 'lucide-react';
import {
  formatTimestamp,
  resetBackfillCursor,
  triggerIncrementalSync,
  type CatalogSyncStatus,
} from '../../api';
import { Button, Callout, KvGrid, LinearProgress } from '../../../src/components/m3/primitives';
import { SectionCard } from '../shared/ui';
import { useBusyAction, type NotifyFn } from '../shared/hooks';

export interface SyncProgressCardProps {
  sync: CatalogSyncStatus;
  onRefresh: () => Promise<void>;
  onNotify: NotifyFn;
}

export function SyncProgressCard({ sync, onRefresh, onNotify }: SyncProgressCardProps) {
  const { busy: triggering, run } = useBusyAction(onNotify);

  const backfillPercent =
    sync.remoteWorkshopTotal && sync.remoteWorkshopTotal > 0
      ? Math.min(100, Math.round((sync.backfillSyncedTotal / sync.remoteWorkshopTotal) * 100))
      : 0;

  const triggerAndRefresh = (action: () => Promise<unknown>, toast: string) =>
    run(async () => {
      await action();
      await onRefresh();
    }, toast);

  return (
    <SectionCard
      title="增量更新追踪与全量游标状态"
      icon={<Activity size={16} />}
      actions={
        <>
          <Button
            variant="filled"
            size="sm"
            icon={<Play size={13} />}
            disabled={triggering || sync.incrementalRunning}
            onClick={() => void triggerAndRefresh(triggerIncrementalSync, '已触发增量同步任务')}
          >
            {sync.incrementalRunning ? '增量同步运行中…' : '立即执行增量同步'}
          </Button>
          <Button
            variant="outlined"
            size="sm"
            icon={<RotateCcw size={13} />}
            onClick={() => void triggerAndRefresh(resetBackfillCursor, '全量回填游标已重置为起始位置')}
          >
            重置全量游标
          </Button>
        </>
      }
    >
      <KvGrid
        items={[
          { key: 'lastInc', label: '上次增量同步', value: formatTimestamp(sync.lastIncrementalAt) },
          {
            key: 'upserted',
            label: '上次增量写入条数',
            value: sync.lastIncrementalUpserted,
            mono: true,
          },
          {
            key: 'highWater',
            label: '最新更新水位线',
            value: formatTimestamp(sync.highWaterTimeUpdated),
          },
          { key: 'cursor', label: '全量游标 (Cursor)', value: sync.backfillCursor ?? '*', mono: true },
        ]}
      />

      <div className="cat-stack-sm">
        <div className="l4a-row-wrap cat-between">
          <span className="md-body-small cat-muted">
            全量创意工坊回填进度 {sync.backfillRunning ? '(运行中)' : ''}
          </span>
          <span className="md-body-small md-mono">
            {sync.backfillSyncedTotal.toLocaleString()} /{' '}
            {sync.remoteWorkshopTotal ? sync.remoteWorkshopTotal.toLocaleString() : '未知'} (
            {backfillPercent}%)
          </span>
        </div>
        <LinearProgress value={backfillPercent} label="全量创意工坊回填进度" />
      </div>

      {sync.lastSyncError && (
        <Callout tone="error">
          <span className="md-body-small">同步告警：{sync.lastSyncError}</span>
        </Callout>
      )}
    </SectionCard>
  );
}
