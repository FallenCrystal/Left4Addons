import { Check, Copy } from 'lucide-react';
import {
  formatBytes,
  formatIsoTime,
  formatUnixSeconds,
  type AdminItemDetailResponse,
} from '../../api';

export interface ItemMetadataSectionProps {
  detail: AdminItemDetailResponse;
  copiedFileUrl: boolean;
  onCopyFileUrl: (fileUrl: string) => void;
  onSelectWorkshopId: (nextId: string) => void;
}

export function ItemMetadataSection({
  detail,
  copiedFileUrl,
  onCopyFileUrl,
  onSelectWorkshopId,
}: ItemMetadataSectionProps) {
  const { item } = detail;
  const galleryUrls = [
    ...(item.previewUrl ? [item.previewUrl] : []),
    ...(item.previews ?? []).map((p) => p.url).filter((u): u is string => Boolean(u)),
  ];
  const uniqueGallery = Array.from(new Set(galleryUrls));

  return (
    <>
      {uniqueGallery.length > 0 && (
        <div className="cat-gallery-strip">
          {uniqueGallery.slice(0, 8).map((url) => (
            <img
              key={url}
              src={url}
              alt={item.title}
              className="cat-gallery-thumb"
              loading="lazy"
            />
          ))}
        </div>
      )}

      <div className="cat-kv-list">
        <div className="cat-kv">
          <span className="cat-kv-k">创作者</span>
          <span className="cat-kv-v">
            {item.creatorName ?? '—'} {item.creatorSteamId ? `(${item.creatorSteamId})` : ''}
          </span>
        </div>
        <div className="cat-kv">
          <span className="cat-kv-k">文件体积 / 订阅数</span>
          <span className="cat-kv-v cat-mono">
            {formatBytes(item.fileSize)} · {(item.subscriptions ?? 0).toLocaleString()} 订阅
          </span>
        </div>
        <div className="cat-kv">
          <span className="cat-kv-k">远端更新时间</span>
          <span className="cat-kv-v">{formatUnixSeconds(item.timeUpdated)}</span>
        </div>
        <div className="cat-kv">
          <span className="cat-kv-k">最近上游核验</span>
          <span className="cat-kv-v">{formatIsoTime(detail.lastVerifiedAt)}</span>
        </div>
        {detail.removedAt && (
          <div className="cat-kv">
            <span className="cat-kv-k">下架墓碑记录于</span>
            <span className="cat-kv-v" style={{ color: 'var(--cat-danger)' }}>
              {formatIsoTime(detail.removedAt)}
            </span>
          </div>
        )}
      </div>

      <div className="cat-kv">
        <span className="cat-kv-k">VPK 下载直链 (file_url)</span>
        {item.fileUrl ? (
          <div className="cat-row" style={{ marginTop: 4 }}>
            <code
              className="cat-mono"
              style={{
                flex: 1,
                fontSize: 11.5,
                background: 'var(--cat-surface-1)',
                padding: '6px 9px',
                borderRadius: 7,
                wordBreak: 'break-all',
              }}
            >
              {item.fileUrl}
            </code>
            <button
              type="button"
              className="cat-btn cat-btn-sm"
              onClick={() => onCopyFileUrl(item.fileUrl!)}
            >
              {copiedFileUrl ? <Check size={12} /> : <Copy size={12} />}
              <span>复制</span>
            </button>
          </div>
        ) : (
          <span className="cat-kv-v" style={{ color: 'var(--cat-text-dim)' }}>
            当前无可用直链（合集条目或已下架清理）
          </span>
        )}
      </div>

      {item.tags.length > 0 && (
        <div className="cat-row" style={{ gap: 6 }}>
          {item.tags.map((t) => (
            <span key={t} className="cat-badge">
              {t}
            </span>
          ))}
        </div>
      )}

      {item.dependencies.length > 0 && (
        <div>
          <div className="cat-label" style={{ marginBottom: 6 }}>
            前置依赖 ({item.dependencies.length})
          </div>
          <div className="cat-row" style={{ gap: 6 }}>
            {item.dependencies.map((dep) => (
              <button
                key={dep.workshopId}
                type="button"
                className="cat-btn cat-btn-sm cat-mono"
                onClick={() => onSelectWorkshopId(dep.workshopId)}
              >
                #{dep.workshopId} {dep.title ?? ''}
              </button>
            ))}
          </div>
        </div>
      )}

      {item.collectionChildren.length > 0 && (
        <div>
          <div className="cat-label" style={{ marginBottom: 6 }}>
            合集子条目 ({item.collectionChildren.length})
          </div>
          <div className="cat-row" style={{ gap: 6 }}>
            {item.collectionChildren.map((cid) => (
              <button
                key={cid}
                type="button"
                className="cat-btn cat-btn-sm cat-mono"
                onClick={() => onSelectWorkshopId(cid)}
              >
                #{cid}
              </button>
            ))}
          </div>
        </div>
      )}
    </>
  );
}
