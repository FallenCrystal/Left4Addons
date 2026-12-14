import { useState } from 'react';
import { DownloadCloud } from 'lucide-react';
import {
  fetchUpstreamItems,
  formatErrorMessage,
  parseWorkshopIdsInput,
  type AdminFetchUpstreamResponse,
} from '../../api';
import { Button, Callout, TextField } from '../../../src/components/m3/primitives';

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
    <section className="l4a-section-card">
      <h3 className="md-title-medium l4a-row-wrap">
        <DownloadCloud size={16} />
        <span>按需预热与指定 ID 抓取</span>
      </h3>
      <p className="md-body-small cat-muted">
        输入一个或多个 Workshop ID 或 Steam 创意工坊链接，立即向 Steam CM 请求最新元数据与{' '}
        <code className="md-mono">file_url</code> 直链（若为合集也会自动拉取子条目）。
      </p>
      <div className="l4a-row-wrap" style={{ alignItems: 'flex-end' }}>
        <div style={{ flex: 1, minWidth: 220 }}>
          <TextField
            label="Workshop ID 或工坊链接"
            className="md-mono"
            placeholder="例如 2814104912, https://steamcommunity.com/sharedfiles/filedetails/?id=..."
            value={fetchInput}
            onChange={(e) => setFetchInput(e.target.value)}
          />
        </div>
        <Button
          variant="filled"
          icon={<DownloadCloud size={14} />}
          disabled={fetchingIds || !fetchInput.trim()}
          onClick={() => void handleFetchIds()}
        >
          {fetchingIds ? '拉取中…' : '立即拉取'}
        </Button>
      </div>

      {lastFetchResult && (
        <Callout>
          <div className="cat-stack-sm" style={{ width: '100%' }}>
            <div className="md-body-small">
              已缓存 <strong>{lastFetchResult.items.length}</strong> 项
              {lastFetchResult.removedIds.length > 0 &&
                ` · 下架 ${lastFetchResult.removedIds.join(', ')}`}
              {lastFetchResult.unavailableIds.length > 0 &&
                ` · 不可用 ${lastFetchResult.unavailableIds.join(', ')}`}
            </div>
            {lastFetchResult.items.length > 0 && (
              <div className="l4a-row-wrap">
                {lastFetchResult.items.slice(0, 6).map((item) => (
                  <Button
                    key={item.workshopId}
                    variant="outlined"
                    size="sm"
                    onClick={() => onInspectItem(item.workshopId)}
                  >
                    #{item.workshopId} {item.title}
                  </Button>
                ))}
              </div>
            )}
          </div>
        </Callout>
      )}
    </section>
  );
}
