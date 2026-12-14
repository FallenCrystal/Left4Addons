import { useCallback, useEffect, useRef, useState } from 'react';
import { ExternalLink, RefreshCw, Unlock } from 'lucide-react';
import {
  buildWorkshopUrl,
  clearItemOverride,
  formatErrorMessage,
  getAdminItemDetail,
  overrideCatalogItem,
  refreshAdminItem,
  type AdminItemDetailResponse,
  type AdminItemOverrideRequest,
} from '../api';
import { Button, LoadingIndicator, SideSheet } from '../../src/components/m3/primitives';
import { useCopyToClipboard } from '../../src/shared/useCopyToClipboard';
import { ItemMetadataSection } from './inspector/ItemMetadataSection';
import { ItemOverrideForm } from './inspector/ItemOverrideForm';
import { ItemRevisionsTable } from './inspector/ItemRevisionsTable';
import { itemStatusTone } from './shared/statusTone';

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
  const { copiedKey, copyText } = useCopyToClipboard(onNotify, {
    successMessage: '已复制到剪贴板',
    errorMessage: '复制失败，请手动选中文本复制',
  });

  const loadDraft = useCallback((res: AdminItemDetailResponse) => {
    setDetail(res);
    setDraftGeneration((g) => g + 1);
  }, []);

  const onCloseRef = useRef(onClose);
  const onNotifyRef = useRef(onNotify);
  useEffect(() => {
    onCloseRef.current = onClose;
    onNotifyRef.current = onNotify;
  }, [onClose, onNotify]);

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
          onNotifyRef.current(formatErrorMessage(err), 'error');
          onCloseRef.current();
        }
      });

    return () => {
      cancelled = true;
    };
  }, [loadDraft, workshopId]);

  const activeDetail = workshopId && detail?.item.workshopId === workshopId ? detail : null;
  const loading = Boolean(workshopId) && activeDetail === null;
  const item = activeDetail?.item;

  const handleForceRefresh = async () => {
    if (!workshopId) return;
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
    if (!workshopId) return;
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
    if (!workshopId) return;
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

  return (
    <SideSheet
      open={Boolean(workshopId)}
      onClose={onClose}
      closeLabel="关闭"
      className="cat-inspector-sheet"
      title={loading ? '正在读取详情…' : (item?.title ?? `Workshop #${workshopId ?? ''}`)}
      headerTrailing={
        workshopId ? (
          <a
            className="md-btn"
            data-variant="outlined"
            data-size="sm"
            href={buildWorkshopUrl(workshopId)}
            target="_blank"
            rel="noreferrer"
          >
            <ExternalLink size={13} />
            <span>Steam 页面</span>
          </a>
        ) : undefined
      }
    >
      <div className="md-sheet-body cat-stack" style={{ gap: 16 }}>
        {workshopId && (
          <div className="l4a-row-wrap" style={{ gap: 8 }}>
            <span className="md-body-small md-mono cat-muted">#{workshopId}</span>
            {item && (
              <span className="md-pill" data-tone={itemStatusTone(item.status)}>
                {item.status}
              </span>
            )}
            {activeDetail?.isAdminOverride && (
              <span className="md-pill" data-tone="tertiary">
                管理员覆写锁定
              </span>
            )}
          </div>
        )}

        {loading && (
          <div className="l4a-loading-center">
            <LoadingIndicator label="正在读取详情…" />
          </div>
        )}

        {item && activeDetail && (
          <>
            <div className="l4a-row-wrap">
              <Button
                variant="outlined"
                size="sm"
                disabled={busy || activeDetail.isAdminOverride}
                title={
                  activeDetail.isAdminOverride
                    ? '请先解除管理员覆写锁定后再强制重刷'
                    : '立即向 Steam CM 请求最新元数据与直链'
                }
                icon={<RefreshCw size={13} className={busy ? 'md-spin' : undefined} />}
                onClick={() => void handleForceRefresh()}
              >
                从 Steam CM 强制重刷
              </Button>
              {activeDetail.isAdminOverride && (
                <Button
                  variant="tonal"
                  tone="error"
                  size="sm"
                  disabled={busy}
                  icon={<Unlock size={13} />}
                  onClick={() => void handleClearOverride()}
                >
                  解除覆写锁定
                </Button>
              )}
            </div>

            <ItemMetadataSection
              detail={activeDetail}
              copiedFileUrl={copiedKey === 'file-url'}
              onCopyFileUrl={(url) =>
                void copyText(url, {
                  key: 'file-url',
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
    </SideSheet>
  );
}
