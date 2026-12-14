import { useEffect, useState } from 'react';
import { Link2, RefreshCw, Search } from 'lucide-react';
import type { FormEvent, MouseEvent } from 'react';
import {
  formatBytes,
  formatErrorMessage,
  formatTimestamp,
  refreshAdminItem,
  searchCatalogItems,
  type SearchResponse,
  type WorkshopItemStatus,
} from '../api';
import { Button, PaginationBar, Select, TextField } from '../../src/components/m3/primitives';
import { CatalogPageHeader } from './shared/CatalogPageHeader';
import { itemStatusTone } from './shared/statusTone';

export interface WorkshopCachePanelProps {
  onInspectItem: (workshopId: string) => void;
  onNotify: (msg: string, tone?: 'default' | 'error') => void;
}

const STATUS_OPTIONS: { value: WorkshopItemStatus | ''; label: string }[] = [
  { value: '', label: '全部状态' },
  { value: 'active', label: 'Active (正常)' },
  { value: 'removed', label: 'Removed (下架墓碑)' },
  { value: 'private_or_unavailable', label: 'Private (私密/不可用)' },
];

const SORT_OPTIONS: { value: string; label: string }[] = [
  { value: 'updated', label: '最近更新' },
  { value: 'subscriptions', label: '最高订阅' },
  { value: 'newest', label: '最新发布' },
  { value: 'title', label: '标题排序' },
  { value: 'relevance', label: '搜索相关度' },
];

export function WorkshopCachePanel({ onInspectItem, onNotify }: WorkshopCachePanelProps) {
  const [q, setQ] = useState('');
  const [tag, setTag] = useState('');
  const [status, setStatus] = useState<WorkshopItemStatus | ''>('');
  const [sort, setSort] = useState('updated');
  const [page, setPage] = useState(1);
  const [loading, setLoading] = useState(true);
  const [refreshingId, setRefreshingId] = useState<string | null>(null);
  const [data, setData] = useState<SearchResponse | null>(null);
  const [reloadTick, setReloadTick] = useState(0);

  const pageSize = 25;

  const reloadPage = () => {
    setLoading(true);
    setReloadTick((n) => n + 1);
  };

  useEffect(() => {
    let cancelled = false;
    void searchCatalogItems({ q, tag, status, sort, page, pageSize })
      .then((res) => {
        if (!cancelled) setData(res);
      })
      .catch((err) => {
        if (!cancelled) onNotify(formatErrorMessage(err), 'error');
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [onNotify, page, q, reloadTick, sort, status, tag]);

  const handleSearchSubmit = (e: FormEvent) => {
    e.preventDefault();
    if (page === 1) reloadPage();
    else setPage(1);
  };

  const handleQuickRefresh = async (e: MouseEvent, workshopId: string) => {
    e.stopPropagation();
    setRefreshingId(workshopId);
    try {
      await refreshAdminItem(workshopId);
      reloadPage();
      onNotify(`已从 Steam CM 强制刷新 #${workshopId}`);
    } catch (err) {
      onNotify(formatErrorMessage(err), 'error');
    } finally {
      setRefreshingId(null);
    }
  };

  const totalPages = data ? Math.max(1, Math.ceil(data.total / pageSize)) : 1;

  return (
    <>
      <CatalogPageHeader
        title="工坊缓存库与墓碑检视"
        description={
          <>
            浏览本地 SQLite 已归档的模组与合集、检查 <code className="md-mono">file_url</code>{' '}
            直链新鲜度、强制重刷或执行管理员覆写。
          </>
        }
        actions={
          <Button
            variant="tonal"
            icon={<RefreshCw size={14} className={loading ? 'md-spin' : undefined} />}
            onClick={reloadPage}
          >
            刷新列表
          </Button>
        }
      />

      <form className="l4a-section-card" onSubmit={handleSearchSubmit}>
        <div className="l4a-row-wrap" style={{ alignItems: 'flex-end' }}>
          <div style={{ flex: 2, minWidth: 200 }}>
            <TextField
              label="关键词 / Workshop ID"
              placeholder="搜索标题、简介或 Workshop ID…"
              value={q}
              onChange={(e) => setQ(e.target.value)}
            />
          </div>
          <div style={{ flex: 1, minWidth: 160 }}>
            <TextField
              label="标签 (Tag)"
              placeholder="如 Campaigns, Weapons"
              value={tag}
              onChange={(e) => setTag(e.target.value)}
            />
          </div>
          <Select<WorkshopItemStatus | ''>
            label="状态筛选"
            value={status}
            options={STATUS_OPTIONS}
            onChange={(next) => {
              setStatus(next);
              setPage(1);
            }}
          />
          <Select<string>
            label="排序方式"
            value={sort}
            options={SORT_OPTIONS}
            onChange={(next) => {
              setSort(next);
              setPage(1);
            }}
          />
          <Button type="submit" variant="filled" icon={<Search size={14} />}>
            查询
          </Button>
        </div>
      </form>

      <div className="cat-table-wrap">
        <table className="cat-table">
          <thead>
            <tr>
              <th>Workshop ID</th>
              <th>类型</th>
              <th>标题 / 作者</th>
              <th>状态 / 来源</th>
              <th>直链 / 体积</th>
              <th>依赖 / 子项</th>
              <th>最后更新</th>
              <th>操作</th>
            </tr>
          </thead>
          <tbody>
            {!data || data.items.length === 0 ? (
              <tr>
                <td colSpan={8} className="cat-table-empty">
                  {loading ? '正在检索缓存数据库…' : '当前筛选条件下暂无缓存记录'}
                </td>
              </tr>
            ) : (
              data.items.map((item) => (
                <tr
                  key={item.workshopId}
                  className="cat-clickable-row"
                  onClick={() => onInspectItem(item.workshopId)}
                >
                  <td className="md-mono">#{item.workshopId}</td>
                  <td>
                    <span
                      className="md-pill"
                      data-tone={item.fileType === 'collection' ? 'secondary' : 'surface'}
                    >
                      {item.fileType === 'collection' ? '合集' : '组件'}
                    </span>
                  </td>
                  <td>
                    <div className="md-label-large">{item.title}</div>
                    <div className="md-body-small cat-muted">
                      {item.creatorName ?? item.creatorSteamId ?? '—'}
                    </div>
                  </td>
                  <td>
                    <div className="l4a-row-wrap" style={{ gap: 6 }}>
                      <span className="md-pill" data-tone={itemStatusTone(item.status)}>
                        {item.status}
                      </span>
                      {item.source === 'admin_override' && (
                        <span className="md-pill" data-tone="tertiary">
                          覆写锁定
                        </span>
                      )}
                    </div>
                  </td>
                  <td>
                    {item.fileUrl ? (
                      <span className="md-pill" data-tone="primary">
                        <Link2 size={11} />
                        <span>{formatBytes(item.fileSize)}</span>
                      </span>
                    ) : (
                      <span className="md-body-small cat-muted">无直链</span>
                    )}
                  </td>
                  <td className="md-mono md-body-small">
                    {item.fileType === 'collection'
                      ? `${item.collectionChildren.length} 子项`
                      : `${item.dependencies.length} 依赖`}
                  </td>
                  <td className="md-body-small cat-muted">
                    {formatTimestamp(item.timeUpdated)}
                  </td>
                  <td>
                    <Button
                      variant="outlined"
                      size="sm"
                      title="强制从 Steam CM 重新拉取"
                      disabled={refreshingId === item.workshopId}
                      icon={
                        <RefreshCw
                          size={12}
                          className={refreshingId === item.workshopId ? 'md-spin' : undefined}
                        />
                      }
                      onClick={(e) => void handleQuickRefresh(e, item.workshopId)}
                    >
                      重刷
                    </Button>
                  </td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </div>

      {data && (
        <PaginationBar
          page={data.page}
          totalPages={totalPages}
          disabled={loading}
          prevLabel="上一页"
          nextLabel="下一页"
          label={
            <span className="md-mono md-body-small">
              {data.page} / {totalPages}
            </span>
          }
          summary={
            <span className="md-body-small cat-muted">
              共 <strong className="md-mono">{data.total.toLocaleString()}</strong> 条缓存记录
            </span>
          }
          onPageChange={setPage}
        />
      )}
    </>
  );
}
