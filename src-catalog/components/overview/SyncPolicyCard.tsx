import { useState, type ReactNode } from 'react';
import { dequal } from 'dequal';
import { Save } from 'lucide-react';
import { formatErrorMessage, updateSyncConfig, type CatalogSyncConfigDto } from '../../api';

const MIN_LISTING_RECHECK_TTL = 60;
const MAX_LISTING_RECHECK_TTL = 604_800;

interface SyncFormState {
  draft: CatalogSyncConfigDto | null;
  recheckInput: string | null;
}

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
        客户端查询未命中或超过 TTL 时自动向 Steam CM 拉取最新 <code className="cat-mono">file_url</code>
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
        使用 <code className="cat-mono">QueryFiles</code> 游标逐步归档全量求生之路 2 创意工坊条目
      </>
    ),
  },
];

const SYNC_INT_FIELDS: ReadonlyArray<{
  key: SyncIntKey;
  label: string;
  min: number;
  max?: number;
  fallback: number;
}> = [
  { key: 'itemTtlSecs', label: '单条缓存 TTL (秒)', min: 30, fallback: 300 },
  { key: 'incrementalIntervalSecs', label: '增量轮询间隔 (秒)', min: 30, fallback: 180 },
  { key: 'incrementalPagesPerTick', label: '每轮增量页数', min: 1, max: 20, fallback: 2 },
  { key: 'backfillIntervalSecs', label: '全量回填间隔 (秒)', min: 2, fallback: 15 },
  { key: 'backfillBatchSize', label: '全量单批条数 (1-100)', min: 1, max: 100, fallback: 50 },
];

function resolveRecheckTtl(input: string | null, fallback: number): number {
  const trimmed = input?.trim() ?? '';
  const parsed = trimmed ? Number(trimmed) : NaN;
  return Number.isFinite(parsed)
    ? Math.min(MAX_LISTING_RECHECK_TTL, Math.max(MIN_LISTING_RECHECK_TTL, Math.trunc(parsed)))
    : fallback;
}

export interface SyncPolicyCardProps {
  config: CatalogSyncConfigDto;
  onRefresh: () => Promise<void>;
  onNotify: (msg: string, tone?: 'default' | 'error') => void;
}

export function SyncPolicyCard({ config, onRefresh, onNotify }: SyncPolicyCardProps) {
  const [syncForm, setSyncForm] = useState<SyncFormState>({ draft: null, recheckInput: null });
  const [savingSync, setSavingSync] = useState(false);

  const effectiveSync = syncForm.draft ?? config;
  const recheckTtl = effectiveSync.listingRecheckTtlSecs ?? 86_400;
  const candidateSync: CatalogSyncConfigDto = {
    ...effectiveSync,
    listingRecheckTtlSecs: resolveRecheckTtl(syncForm.recheckInput, recheckTtl),
  };

  const updateDraft = (updater: (curr: CatalogSyncConfigDto) => CatalogSyncConfigDto) => {
    setSyncForm((prev) => {
      const base = prev.draft ?? config;
      const resolvedTtl = resolveRecheckTtl(prev.recheckInput, base.listingRecheckTtlSecs ?? 86_400);
      return {
        ...prev,
        draft: updater({ ...base, listingRecheckTtlSecs: resolvedTtl }),
      };
    });
  };

  const dirty = !dequal(candidateSync, config);

  const handleSaveConfig = async () => {
    const savedForm = syncForm;
    setSavingSync(true);
    try {
      await updateSyncConfig(candidateSync);
      await onRefresh();
      setSyncForm((curr) =>
        curr === savedForm
          ? { draft: null, recheckInput: null }
          : {
              draft: curr.draft === savedForm.draft ? null : curr.draft,
              recheckInput: curr.recheckInput === savedForm.recheckInput ? null : curr.recheckInput,
            },
      );
      onNotify('同步策略已保存并写入 catalog.toml');
    } catch (err) {
      onNotify(formatErrorMessage(err), 'error');
    } finally {
      setSavingSync(false);
    }
  };

  const renderIntField = (spec: (typeof SYNC_INT_FIELDS)[number]) => (
    <div key={spec.key} className="cat-field">
      <label className="cat-label">{spec.label}</label>
      <input
        type="number"
        min={spec.min}
        max={spec.max}
        className="cat-input cat-mono"
        value={effectiveSync[spec.key]}
        onChange={(e) => {
          const parsed = Number.parseInt(e.target.value || String(spec.fallback), 10) || spec.fallback;
          const clamped =
            spec.max !== undefined
              ? Math.min(spec.max, Math.max(spec.min, parsed))
              : Math.max(spec.min, parsed);
          updateDraft((d) => ({ ...d, [spec.key]: clamped }));
        }}
      />
    </div>
  );

  return (
    <section className="cat-card">
      <div className="cat-card-header">
        <h3 className="cat-card-title">缓存刷新与同步策略 (持久化至 catalog.toml)</h3>
        <button
          type="button"
          className="cat-btn cat-btn-primary cat-btn-sm"
          disabled={!dirty || savingSync}
          onClick={() => void handleSaveConfig()}
        >
          <Save size={13} />
          <span>{savingSync ? '保存中…' : '保存策略'}</span>
        </button>
      </div>

      <div>
        {SYNC_TOGGLES.map((item) => (
          <div key={item.key} className="cat-toggle-row">
            <div>
              <div style={{ fontWeight: 560 }}>{item.title}</div>
              <div style={{ fontSize: 12, color: 'var(--cat-text-muted)' }}>{item.desc}</div>
            </div>
            <input
              type="checkbox"
              checked={effectiveSync[item.key]}
              onChange={(e) => updateDraft((d) => ({ ...d, [item.key]: e.target.checked }))}
            />
          </div>
        ))}
      </div>

      <div className="cat-row">{SYNC_INT_FIELDS.slice(0, 3).map(renderIntField)}</div>

      <div className="cat-row">
        <div className="cat-field">
          <label className="cat-label" htmlFor="listing-recheck-ttl">
            目录可见性复查周期 (秒)
          </label>
          <input
            id="listing-recheck-ttl"
            type="number"
            min={MIN_LISTING_RECHECK_TTL}
            max={MAX_LISTING_RECHECK_TTL}
            className="cat-input cat-mono"
            value={syncForm.recheckInput ?? recheckTtl}
            onChange={(e) => setSyncForm((prev) => ({ ...prev, recheckInput: e.target.value }))}
            onBlur={() => {
              setSyncForm((prev) => {
                const base = prev.draft ?? config;
                const fallback = base.listingRecheckTtlSecs ?? 86_400;
                const resolved = resolveRecheckTtl(prev.recheckInput, fallback);
                return resolved === fallback
                  ? { ...prev, recheckInput: null }
                  : { draft: { ...base, listingRecheckTtlSecs: resolved }, recheckInput: null };
              });
            }}
          />
        </div>
        {SYNC_INT_FIELDS.slice(3).map(renderIntField)}
      </div>
    </section>
  );
}
