import type { CatalogStats } from '../../api';

export interface OverviewKpiGridProps {
  stats: CatalogStats;
}

export function OverviewKpiGrid({ stats }: OverviewKpiGridProps) {
  const items: { label: string; value: number; color?: string }[] = [
    { label: '总缓存条目', value: stats.totalItems },
    { label: '正常可用 (Active)', value: stats.activeItems, color: 'var(--md-sys-color-primary)' },
    { label: '下架墓碑 (Removed)', value: stats.removedItems, color: 'var(--md-sys-color-error)' },
    { label: '私密/受限', value: stats.privateItems },
    { label: '已缓存合集', value: stats.collectionsCount },
    { label: '管理员覆写锁定', value: stats.overriddenItems },
  ];

  return (
    <section className="cat-kpi-grid" aria-label="缓存核心指标">
      {items.map((item) => (
        <div key={item.label} className="l4a-section-card cat-kpi">
          <span className="md-label-medium cat-muted">{item.label}</span>
          <span
            className="cat-kpi-value md-mono"
            style={item.color ? { color: item.color } : undefined}
          >
            {item.value.toLocaleString()}
          </span>
        </div>
      ))}
    </section>
  );
}
