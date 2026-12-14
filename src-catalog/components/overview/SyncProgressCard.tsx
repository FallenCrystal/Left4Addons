import { useState } from 'react';
import { Activity, Play, RotateCcw } from 'lucide-react';
import {
  formatIsoTime,
  formatUnixSeconds,
  resetBackfillCursor,
  triggerIncrementalSync,
  type CatalogSyncStatus,
} from '../../api';
import { formatErrorMessage } from '../shared/errorMessage';

export interface SyncProgressCardProps {
  sync: CatalogSyncStatus;
  onRefresh: () => Promise<void>;
  onNotify: (msg: string, tone?: 'default' | 'error') => void;
}

export function SyncProgressCard({ sync, onRefresh, onNotify }: SyncProgressCardProps) {
  const [triggering, setTriggering] = useState(false);

  const backfillPercent =
    sync.remoteWorkshopTotal && sync.remoteWorkshopTotal > 0
      ? Math.min(100, Math.round((sync.backfillSyncedTotal / sync.remoteWorkshopTotal) * 100))
      : 0;

  const handleTriggerIncremental = async () => {
    setTriggering(true);
    try {
      await triggerIncrementalSync();
      await onRefresh();
      onNotify('已触发增量同步任务');
    } catch (err) {
      onNotify(formatErrorMessage(err), 'error');
    } finally {
      setTriggering(false);
    }
  };

  const handleResetCursor = async () => {
    try {
      await resetBackfillCursor();
      await onRefresh();
      onNotify('全量回填游标已重置为起始位置');
    } catch (err) {
      onNotify(formatErrorMessage(err), 'error');
    }
  };

  return (
    <section className="cat-card">
      <div className="cat-card-header">
        <h3 className="cat-card-title">
          <Activity size={16} />
          <span>增量更新追踪与全量游标状态</span>
        </h3>
        <div className="cat-row">
          <button
            type="button"
            className="cat-btn cat-btn-primary cat-btn-sm"
            disabled={triggering || sync.incrementalRunning}
            onClick={() => void handleTriggerIncremental()}
          >
            <Play size={13} />
            <span>{sync.incrementalRunning ? '增量同步运行中…' : '立即执行增量同步'}</span>
          </button>
          <button
            type="button"
            className="cat-btn cat-btn-sm"
            onClick={() => void handleResetCursor()}
          >
            <RotateCcw size={13} />
            <span>重置全量游标</span>
          </button>
        </div>
      </div>

      <div className="cat-kv-list">
        <div className="cat-kv">
          <span className="cat-kv-k">上次增量同步</span>
          <span className="cat-kv-v">{formatIsoTime(sync.lastIncrementalAt)}</span>
        </div>
        <div className="cat-kv">
          <span className="cat-kv-k">上次增量写入条数</span>
          <span className="cat-kv-v cat-mono">{sync.lastIncrementalUpserted}</span>
        </div>
        <div className="cat-kv">
          <span className="cat-kv-k">最新更新水位线</span>
          <span className="cat-kv-v">{formatUnixSeconds(sync.highWaterTimeUpdated)}</span>
        </div>
        <div className="cat-kv">
          <span className="cat-kv-k">全量游标 (Cursor)</span>
          <span className="cat-kv-v cat-mono">{sync.backfillCursor ?? '*'}</span>
        </div>
      </div>

      <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
        <div className="cat-row" style={{ justifyContent: 'space-between', fontSize: 12 }}>
          <span style={{ color: 'var(--cat-text-muted)' }}>
            全量创意工坊回填进度 {sync.backfillRunning ? '(运行中)' : ''}
          </span>
          <span className="cat-mono">
            {sync.backfillSyncedTotal.toLocaleString()} /{' '}
            {sync.remoteWorkshopTotal ? sync.remoteWorkshopTotal.toLocaleString() : '未知'} (
            {backfillPercent}%)
          </span>
        </div>
        <div className="cat-progress-track">
          <div className="cat-progress-fill" style={{ width: `${backfillPercent}%` }} />
        </div>
      </div>

      {sync.lastSyncError && (
        <div className="cat-banner" data-tone="error">
          <span>同步告警：{sync.lastSyncError}</span>
        </div>
      )}
    </section>
  );
}
