import { useState } from 'react';
import { dequal } from 'dequal';
import { Save } from 'lucide-react';
import { updateSyncConfig, type CatalogSyncConfigDto } from '../../api';
import { formatErrorMessage } from '../shared/errorMessage';

const MIN_LISTING_RECHECK_TTL = 60;
const MAX_LISTING_RECHECK_TTL = 604_800;

interface SyncFormState {
  draft: CatalogSyncConfigDto | null;
  recheckInput: string | null;
}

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
  const nextRecheckTtl = resolveRecheckTtl(syncForm.recheckInput, recheckTtl);
  const candidateSync: CatalogSyncConfigDto = {
    ...effectiveSync,
    listingRecheckTtlSecs: nextRecheckTtl,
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
      setSyncForm((curr) => {
        if (curr === savedForm) {
          return { draft: null, recheckInput: null };
        }
        const recheckInput =
          curr.recheckInput === savedForm.recheckInput ? null : curr.recheckInput;
        const draft = curr.draft === savedForm.draft ? null : curr.draft;
        return { draft, recheckInput };
      });
      onNotify('同步策略已保存并写入 catalog.toml');
    } catch (err) {
      onNotify(formatErrorMessage(err), 'error');
    } finally {
      setSavingSync(false);
    }
  };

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
        <div className="cat-toggle-row">
          <div>
            <div style={{ fontWeight: 560 }}>Read-Through 穿透缓存与过期刷新</div>
            <div style={{ fontSize: 12, color: 'var(--cat-text-muted)' }}>
              客户端查询未命中或超过 TTL 时自动向 Steam CM 拉取最新 <code className="cat-mono">file_url</code>
            </div>
          </div>
          <input
            type="checkbox"
            checked={effectiveSync.enableReadThrough}
            onChange={(e) =>
              updateDraft((d) => ({ ...d, enableReadThrough: e.target.checked }))
            }
          />
        </div>

        <div className="cat-toggle-row">
          <div>
            <div style={{ fontWeight: 560 }}>定时增量同步 (RankedByLastUpdatedDate)</div>
            <div style={{ fontSize: 12, color: 'var(--cat-text-muted)' }}>
              主动追踪工坊组件更新并即时刷新失效的旧版下载直链
            </div>
          </div>
          <input
            type="checkbox"
            checked={effectiveSync.enableIncrementalSync}
            onChange={(e) =>
              updateDraft((d) => ({ ...d, enableIncrementalSync: e.target.checked }))
            }
          />
        </div>

        <div className="cat-toggle-row">
          <div>
            <div style={{ fontWeight: 560 }}>后台全量索引回填 (Cursor Backfill)</div>
            <div style={{ fontSize: 12, color: 'var(--cat-text-muted)' }}>
              使用 <code className="cat-mono">QueryFiles</code> 游标逐步归档全量求生之路 2 创意工坊条目
            </div>
          </div>
          <input
            type="checkbox"
            checked={effectiveSync.enableBackfill}
            onChange={(e) => updateDraft((d) => ({ ...d, enableBackfill: e.target.checked }))}
          />
        </div>
      </div>

      <div className="cat-row">
        <div className="cat-field">
          <label className="cat-label">单条缓存 TTL (秒)</label>
          <input
            type="number"
            min={30}
            className="cat-input cat-mono"
            value={effectiveSync.itemTtlSecs}
            onChange={(e) =>
              updateDraft((d) => ({
                ...d,
                itemTtlSecs: Math.max(30, Number.parseInt(e.target.value || '300', 10) || 300),
              }))
            }
          />
        </div>
        <div className="cat-field">
          <label className="cat-label">增量轮询间隔 (秒)</label>
          <input
            type="number"
            min={30}
            className="cat-input cat-mono"
            value={effectiveSync.incrementalIntervalSecs}
            onChange={(e) =>
              updateDraft((d) => ({
                ...d,
                incrementalIntervalSecs: Math.max(
                  30,
                  Number.parseInt(e.target.value || '180', 10) || 180,
                ),
              }))
            }
          />
        </div>
        <div className="cat-field">
          <label className="cat-label">每轮增量页数</label>
          <input
            type="number"
            min={1}
            max={20}
            className="cat-input cat-mono"
            value={effectiveSync.incrementalPagesPerTick}
            onChange={(e) =>
              updateDraft((d) => ({
                ...d,
                incrementalPagesPerTick: Math.min(
                  20,
                  Math.max(1, Number.parseInt(e.target.value || '2', 10) || 2),
                ),
              }))
            }
          />
        </div>
      </div>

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
            onChange={(e) => {
              const recheckInput = e.target.value;
              setSyncForm((prev) => ({ ...prev, recheckInput }));
            }}
            onBlur={() => {
              setSyncForm((prev) => {
                const base = prev.draft ?? config;
                const fallback = base.listingRecheckTtlSecs ?? 86_400;
                const resolved = resolveRecheckTtl(prev.recheckInput, fallback);
                if (resolved === fallback) {
                  return { ...prev, recheckInput: null };
                }
                return {
                  draft: { ...base, listingRecheckTtlSecs: resolved },
                  recheckInput: null,
                };
              });
            }}
          />
        </div>
        <div className="cat-field">
          <label className="cat-label">全量回填间隔 (秒)</label>
          <input
            type="number"
            min={2}
            className="cat-input cat-mono"
            value={effectiveSync.backfillIntervalSecs}
            onChange={(e) =>
              updateDraft((d) => ({
                ...d,
                backfillIntervalSecs: Math.max(
                  2,
                  Number.parseInt(e.target.value || '15', 10) || 15,
                ),
              }))
            }
          />
        </div>
        <div className="cat-field">
          <label className="cat-label">全量单批条数 (1-100)</label>
          <input
            type="number"
            min={1}
            max={100}
            className="cat-input cat-mono"
            value={effectiveSync.backfillBatchSize}
            onChange={(e) =>
              updateDraft((d) => ({
                ...d,
                backfillBatchSize: Math.min(
                  100,
                  Math.max(1, Number.parseInt(e.target.value || '50', 10) || 50),
                ),
              }))
            }
          />
        </div>
      </div>
    </section>
  );
}
