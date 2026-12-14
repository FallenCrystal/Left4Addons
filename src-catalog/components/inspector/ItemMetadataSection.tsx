import { formatBytes, formatTimestamp, type AdminItemDetailResponse } from '../../api';
import { Button, KvGrid } from '../../../src/components/m3/primitives';
import { collectWorkshopImageUrls } from '../../../src/shared/format';
import { CopyButton, StatusPill } from '../shared/ui';

export interface ItemMetadataSectionProps {
  detail: AdminItemDetailResponse;
  copiedFileUrl: boolean;
  onCopyFileUrl: (fileUrl: string) => void;
  onSelectWorkshopId: (nextId: string) => void;
}

function RelatedWorkshopList({
  label,
  items,
  onSelect,
}: {
  label: string;
  items: { id: string; title?: string }[];
  onSelect: (id: string) => void;
}) {
  if (items.length === 0) return null;
  return (
    <div>
      <div className="md-label-medium cat-muted" style={{ marginBottom: 6 }}>
        {label} ({items.length})
      </div>
      <div className="l4a-row-wrap" style={{ gap: 6 }}>
        {items.map((entry) => (
          <Button
            key={entry.id}
            variant="outlined"
            size="sm"
            className="md-mono"
            onClick={() => onSelect(entry.id)}
          >
            {entry.title ? `#${entry.id} ${entry.title}` : `#${entry.id}`}
          </Button>
        ))}
      </div>
    </div>
  );
}

export function ItemMetadataSection({
  detail,
  copiedFileUrl,
  onCopyFileUrl,
  onSelectWorkshopId,
}: ItemMetadataSectionProps) {
  const { item } = detail;
  const galleryUrls = collectWorkshopImageUrls(item);

  return (
    <>
      {galleryUrls.length > 0 && (
        <div className="l4a-gallery-grid">
          {galleryUrls.slice(0, 8).map((url) => (
            <div key={url} className="l4a-gallery-item">
              <img src={url} alt={item.title} loading="lazy" />
            </div>
          ))}
        </div>
      )}

      <KvGrid
        items={[
          {
            key: 'creator',
            label: '创作者',
            value: `${item.creatorName ?? '—'} ${item.creatorSteamId ? `(${item.creatorSteamId})` : ''}`.trim(),
          },
          {
            key: 'sizeAndSubs',
            label: '文件体积 / 订阅数',
            value: `${formatBytes(item.fileSize)} · ${(item.subscriptions ?? 0).toLocaleString()} 订阅`,
            mono: true,
          },
          { key: 'updated', label: '远端更新时间', value: formatTimestamp(item.timeUpdated) },
          { key: 'verified', label: '最近上游核验', value: formatTimestamp(detail.lastVerifiedAt) },
          ...(detail.removedAt
            ? [
                {
                  key: 'removedAt',
                  label: '下架墓碑记录于',
                  value: formatTimestamp(detail.removedAt),
                  valueStyle: { color: 'var(--md-sys-color-error)' },
                },
              ]
            : []),
        ]}
      />

      <div className="cat-stack-sm">
        <span className="md-label-medium cat-muted">VPK 下载直链 (file_url)</span>
        {item.fileUrl ? (
          <div className="l4a-row-wrap">
            <code className="cat-code-block md-mono selectable" style={{ flex: 1 }}>
              {item.fileUrl}
            </code>
            <CopyButton
              copied={copiedFileUrl}
              label="复制"
              iconSize={12}
              onClick={() => onCopyFileUrl(item.fileUrl!)}
            />
          </div>
        ) : (
          <span className="md-body-small cat-muted">
            当前无可用直链（合集条目或已下架清理）
          </span>
        )}
      </div>

      {item.tags.length > 0 && (
        <div className="l4a-row-wrap" style={{ gap: 6 }}>
          {item.tags.map((t) => (
            <StatusPill key={t} tone="surface">
              {t}
            </StatusPill>
          ))}
        </div>
      )}

      <RelatedWorkshopList
        label="前置依赖"
        items={item.dependencies.map((d) => ({ id: d.workshopId, title: d.title }))}
        onSelect={onSelectWorkshopId}
      />

      <RelatedWorkshopList
        label="合集子条目"
        items={item.collectionChildren.map((id) => ({ id }))}
        onSelect={onSelectWorkshopId}
      />
    </>
  );
}
