import { useState } from 'react';
import { DownloadCloud } from 'lucide-react';
import {
  fetchUpstreamItems,
  parseWorkshopIdsInput,
  type AdminFetchUpstreamResponse,
} from '../../api';
import { formatErrorMessage } from '../shared/errorMessage';

export interface OnDemandFetchCardProps {
  onRefresh: () => Promise<void>;
  onInspectItem: (workshopId: string) => void;
  onNotify: (msg: string, tone?: 'default' | 'error') => void;
}

export function OnDemandFetchCard({
  onRefresh,
  onInspectItem,
  onNotify,
}: OnDemandFetchCardProps) {
  const [fetchInput, setFetchInput] = useState('');
  const [fetchingIds, setFetchingIds] = useState(false);
  const [lastFetchResult, setLastFetchResult] = useState<AdminFetchUpstreamResponse | null>(null);

  const handleFetchIds = async () => {
    const ids = parseWorkshopIdsInput(fetchInput);
    if (ids.length === 0) {
      onNotify('请输入至少一个有效的 Workshop ID 或工坊链接', 'error');
      return;
    }
    setFetchingIds(true);
    try {
      const res = await fetchUpstreamItems(ids);
      setLastFetchResult(res);
      await onRefresh();
      onNotify(
        `上游拉取完成：缓存 ${res.items.length} 项，下架 ${res.removedIds.length} 项，不可用 ${res.unavailableIds.length} 项`,
      );
    } catch (err) {
      onNotify(formatErrorMessage(err), 'error');
    } finally {
      setFetchingIds(false);
    }
  };

  return (
    <section className="cat-card">
      <div className="cat-card-header">
        <h3 className="cat-card-title">
          <DownloadCloud size={16} />
          <span>按需预热与指定 ID 抓取</span>
        </h3>
      </div>
      <p style={{ margin: 0, fontSize: 12.5, color: 'var(--cat-text-muted)' }}>
        输入一个或多个 Workshop ID 或 Steam 创意工坊链接，立即向 Steam CM 请求最新元数据与 <code className="cat-mono">file_url</code> 直链（若为合集也会自动拉取子条目）。
      </p>
      <div className="cat-row">
        <input
          className="cat-input cat-mono"
          placeholder="例如 2814104912, https://steamcommunity.com/sharedfiles/filedetails/?id=..."
          value={fetchInput}
          onChange={(e) => setFetchInput(e.target.value)}
        />
        <button
          type="button"
          className="cat-btn cat-btn-primary"
          disabled={fetchingIds || !fetchInput.trim()}
          onClick={() => void handleFetchIds()}
        >
          <DownloadCloud size={14} />
          <span>{fetchingIds ? '拉取中…' : '立即拉取'}</span>
        </button>
      </div>

      {lastFetchResult && (
        <div className="cat-banner" style={{ flexDirection: 'column', gap: 6 }}>
          <div>
            已缓存 <strong>{lastFetchResult.items.length}</strong> 项
            {lastFetchResult.removedIds.length > 0 &&
              ` · 下架 ${lastFetchResult.removedIds.join(', ')}`}
            {lastFetchResult.unavailableIds.length > 0 &&
              ` · 不可用 ${lastFetchResult.unavailableIds.join(', ')}`}
          </div>
          {lastFetchResult.items.length > 0 && (
            <div className="cat-row">
              {lastFetchResult.items.slice(0, 6).map((item) => (
                <button
                  key={item.workshopId}
                  type="button"
                  className="cat-btn cat-btn-sm"
                  onClick={() => onInspectItem(item.workshopId)}
                >
                  #{item.workshopId} {item.title}
                </button>
              ))}
            </div>
          )}
        </div>
      )}
    </section>
  );
}
