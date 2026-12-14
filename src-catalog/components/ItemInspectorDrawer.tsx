import { useCallback, useEffect, useState } from 'react';
import { ExternalLink, RefreshCw, Unlock, X } from 'lucide-react';
import {
  clearItemOverride,
  getAdminItemDetail,
  overrideCatalogItem,
  refreshAdminItem,
  type AdminItemDetailResponse,
  type AdminItemOverrideRequest,
} from '../api';
import { ItemMetadataSection } from './inspector/ItemMetadataSection';
import { ItemOverrideForm } from './inspector/ItemOverrideForm';
import { ItemRevisionsTable } from './inspector/ItemRevisionsTable';
import { formatErrorMessage } from './shared/errorMessage';
import { itemStatusTone } from './shared/statusTone';
import { useCopyToClipboard } from './shared/useCopyToClipboard';

export interface ItemInspectorDrawerProps {
  workshopId: string | null;
  onClose: () => void;
  onSelectWorkshopId: (nextId: string) => void;
  onUpdated: () => void;
  onNotify: (msg: string, tone?: 'default' | 'error') => void;
}

export function ItemInspectorDrawer({
  workshopId,
  onClose,
  onSelectWorkshopId,
  onUpdated,
  onNotify,
}: ItemInspectorDrawerProps) {
  const [detail, setDetail] = useState<AdminItemDetailResponse | null>(null);
  const [draftGeneration, setDraftGeneration] = useState(0);
  const [busy, setBusy] = useState(false);
  const { copiedKey, copyText } = useCopyToClipboard(onNotify);

  const loadDraft = useCallback((res: AdminItemDetailResponse) => {
    setDetail(res);
    setDraftGeneration((g) => g + 1);
  }, []);

  useEffect(() => {
    if (!workshopId) return;
    let cancelled = false;
    void getAdminItemDetail(workshopId)
      .then((res) => {
        if (cancelled) return;
        loadDraft(res);
      })
      .catch((err) => {
        if (!cancelled) {
          onNotify(formatErrorMessage(err), 'error');
          onClose();
        }
      });

    return () => {
      cancelled = true;
    };
  }, [loadDraft, onClose, onNotify, workshopId]);

  if (!workshopId) return null;
  const activeDetail = detail?.item.workshopId === workshopId ? detail : null;
  const loading = activeDetail === null;

  const handleForceRefresh = async () => {
    setBusy(true);
    try {
      const next = await refreshAdminItem(workshopId);
      loadDraft(next);
      onUpdated();
      onNotify(`已从 Steam CM 刷新 #${workshopId}`);
    } catch (err) {
      onNotify(formatErrorMessage(err), 'error');
    } finally {
      setBusy(false);
    }
  };

  const handleApplyOverride = async (payload: AdminItemOverrideRequest) => {
    setBusy(true);
    try {
      await overrideCatalogItem(workshopId, payload);
      const refreshed = await getAdminItemDetail(workshopId);
      setDetail(refreshed);
      onUpdated();
      onNotify(`已应用并锁定 #${workshopId} 的管理员覆写`);
    } catch (err) {
      onNotify(formatErrorMessage(err), 'error');
    } finally {
      setBusy(false);
    }
  };

  const handleClearOverride = async () => {
    setBusy(true);
    try {
      const next = await clearItemOverride(workshopId);
      loadDraft(next);
      onUpdated();
      onNotify(`已解除 #${workshopId} 的覆写锁定并恢复自动同步`);
    } catch (err) {
      onNotify(formatErrorMessage(err), 'error');
    } finally {
      setBusy(false);
    }
  };

  const item = activeDetail?.item;

  return (
    <div className="cat-drawer-backdrop" onClick={onClose}>
      <aside
        className="cat-drawer"
        aria-label="工坊条目详情检视器"
        onClick={(e) => e.stopPropagation()}
      >
        <header className="cat-drawer-header">
          <div>
            <div className="cat-row" style={{ gap: 6, marginBottom: 4 }}>
              <span className="cat-mono" style={{ color: 'var(--cat-text-muted)' }}>
                #{workshopId}
              </span>
              {item && (
                <span className="cat-badge" data-tone={itemStatusTone(item.status)}>
                  {item.status}
                </span>
              )}
              {activeDetail?.isAdminOverride && (
                <span className="cat-badge" data-tone="warning">
                  管理员覆写锁定
                </span>
              )}
            </div>
            <h3 style={{ margin: 0, fontSize: 17 }}>
              {loading ? '正在读取详情…' : (item?.title ?? `Workshop #${workshopId}`)}
            </h3>
          </div>
          <div className="cat-row">
            <a
              className="cat-btn cat-btn-sm"
              href={`https://steamcommunity.com/sharedfiles/filedetails/?id=${encodeURIComponent(workshopId)}`}
              target="_blank"
              rel="noreferrer"
            >
              <ExternalLink size={13} />
              <span>Steam 页面</span>
            </a>
            <button type="button" className="cat-btn cat-btn-sm" onClick={onClose}>
              <X size={15} />
            </button>
          </div>
        </header>

        <div className="cat-drawer-body">
          {item && activeDetail && (
            <>
              <div className="cat-row">
                <button
                  type="button"
                  className="cat-btn cat-btn-sm"
                  disabled={busy || activeDetail.isAdminOverride}
                  title={
                    activeDetail.isAdminOverride
                      ? '请先解除管理员覆写锁定后再强制重刷'
                      : '立即向 Steam CM 请求最新元数据与直链'
                  }
                  onClick={() => void handleForceRefresh()}
                >
                  <RefreshCw size={13} className={busy ? 'cat-spin' : undefined} />
                  <span>从 Steam CM 强制重刷</span>
                </button>
                {activeDetail.isAdminOverride && (
                  <button
                    type="button"
                    className="cat-btn cat-btn-sm cat-btn-danger"
                    disabled={busy}
                    onClick={() => void handleClearOverride()}
                  >
                    <Unlock size={13} />
                    <span>解除覆写锁定</span>
                  </button>
                )}
              </div>

              <ItemMetadataSection
                detail={activeDetail}
                copiedFileUrl={copiedKey === 'file-url'}
                onCopyFileUrl={(url) =>
                  void copyText('file-url', url, '下载直链', {
                    successMessage: '下载直链已复制',
                    errorMessage: '复制失败',
                  })
                }
                onSelectWorkshopId={onSelectWorkshopId}
              />

              <ItemOverrideForm
                key={`${item.workshopId}-${draftGeneration}`}
                item={item}
                busy={busy}
                onSubmit={handleApplyOverride}
              />

              <ItemRevisionsTable revisions={activeDetail.revisions} />
            </>
          )}
        </div>
      </aside>
    </div>
  );
}
