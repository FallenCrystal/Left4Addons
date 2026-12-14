import { useState, type ReactNode } from 'react';
import { dequal } from 'dequal';
import { Save } from 'lucide-react';
import { formatErrorMessage, updateSyncConfig, type CatalogSyncConfigDto } from '../../api';
import {
  Button,
  NumericTextField,
  SettingRow,
  Switch,
} from '../../../src/components/m3/primitives';

const MIN_LISTING_RECHECK_TTL = 60;
const MAX_LISTING_RECHECK_TTL = 604_800;

type SyncBoolKey = 'enableReadThrough' | 'enableIncrementalSync' | 'enableBackfill';
type SyncIntKey =
  | 'itemTtlSecs'
  | 'incrementalIntervalSecs'
  | 'incrementalPagesPerTick'
  | 'backfillIntervalSecs'
  | 'backfillBatchSize';

const SYNC_TOGGLES: ReadonlyArray<{ key: SyncBoolKey; title: string; desc: ReactNode }> = [
  {
    key: 'enableReadThrough',
    title: 'Read-Through 穿透缓存与过期刷新',
    desc: (
      <>
        客户端查询未命中或超过 TTL 时自动向 Steam CM 拉取最新{' '}
        <code className="md-mono">file_url</code>
      </>
    ),
  },
  {
    key: 'enableIncrementalSync',
    title: '定时增量同步 (RankedByLastUpdatedDate)',
    desc: '主动追踪工坊组件更新并即时刷新失效的旧版下载直链',
  },
  {
    key: 'enableBackfill',
    title: '后台全量索引回填 (Cursor Backfill)',
    desc: (
      <>
        使用 <code className="md-mono">QueryFiles</code> 游标逐步归档全量求生之路 2 创意工坊条目
      </>
    ),
  },
];

const SYNC_INT_FIELDS: ReadonlyArray<{
  key: SyncIntKey;
  label: string;
  min: number;
  max?: number;
}> = [
  { key: 'itemTtlSecs', label: '单条缓存 TTL (秒)', min: 30 },
  { key: 'incrementalIntervalSecs', label: '增量轮询间隔 (秒)', min: 30 },
  { key: 'incrementalPagesPerTick', label: '每轮增量页数', min: 1, max: 20 },
  { key: 'backfillIntervalSecs', label: '全量回填间隔 (秒)', min: 2 },
  { key: 'backfillBatchSize', label: '全量单批条数 (1-100)', min: 1, max: 100 },
];

export interface SyncPolicyCardProps {
  config: CatalogSyncConfigDto;
  onRefresh: () => Promise<void>;
  onNotify: (msg: string, tone?: 'default' | 'error') => void;
}

export function SyncPolicyCard({ config, onRefresh, onNotify }: SyncPolicyCardProps) {
  const [draft, setDraft] = useState<CatalogSyncConfigDto | null>(null);
  const [savingSync, setSavingSync] = useState(false);

  const effective = draft ?? config;
  const dirty = draft !== null && !dequal(effective, config);

  const updateDraft = (updater: (curr: CatalogSyncConfigDto) => CatalogSyncConfigDto) => {
    setDraft((prev) => updater(prev ?? config));
  };

  const handleSaveConfig = async () => {
    const savedDraft = draft;
    const payload = savedDraft ?? config;
    setSavingSync(true);
    try {
      await updateSyncConfig(payload);
      await onRefresh();
      setDraft((curr) => (curr === savedDraft ? null : curr));
      onNotify('同步策略已保存并写入 catalog.toml');
    } catch (err) {
      onNotify(formatErrorMessage(err), 'error');
    } finally {
      setSavingSync(false);
    }
  };

  return (
    <section className="l4a-section-card">
      <div className="l4a-row-wrap cat-between">
        <h3 className="md-title-medium">缓存刷新与同步策略 (持久化至 catalog.toml)</h3>
        <Button
          variant="filled"
          size="sm"
          icon={<Save size={13} />}
          disabled={!dirty || savingSync}
          onClick={() => void handleSaveConfig()}
        >
          {savingSync ? '保存中…' : '保存策略'}
        </Button>
      </div>

      <div>
        {SYNC_TOGGLES.map((item) => (
          <SettingRow key={item.key} label={item.title} hint={item.desc}>
            <Switch
              label={item.title}
              checked={effective[item.key]}
              onChange={(checked) => updateDraft((d) => ({ ...d, [item.key]: checked }))}
            />
          </SettingRow>
        ))}
      </div>

      <div className="l4a-filter-param-grid">
        {SYNC_INT_FIELDS.map((spec) => (
          <NumericTextField
            key={spec.key}
            label={spec.label}
            className="md-mono"
            integer
            min={spec.min}
            max={spec.max ?? Number.MAX_SAFE_INTEGER}
            value={effective[spec.key]}
            onCommit={(next) => updateDraft((d) => ({ ...d, [spec.key]: next }))}
          />
        ))}
        <NumericTextField
          id="listing-recheck-ttl"
          label="目录可见性复查周期 (秒)"
          className="md-mono"
          integer
          min={MIN_LISTING_RECHECK_TTL}
          max={MAX_LISTING_RECHECK_TTL}
          value={effective.listingRecheckTtlSecs ?? 86_400}
          onCommit={(next) => updateDraft((d) => ({ ...d, listingRecheckTtlSecs: next }))}
        />
      </div>
    </section>
  );
}
