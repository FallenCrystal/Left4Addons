import type { CatalogStats } from '../../api';

export interface OverviewKpiGridProps {
  stats: CatalogStats;
}

export function OverviewKpiGrid({ stats }: OverviewKpiGridProps) {
  return (
    <section className="cat-kpi-grid" aria-label="缓存核心指标">
      <div className="cat-kpi">
        <span className="cat-kpi-label">总缓存条目</span>
        <span className="cat-kpi-value cat-mono">{stats.totalItems.toLocaleString()}</span>
      </div>
      <div className="cat-kpi">
        <span className="cat-kpi-label">正常可用 (Active)</span>
        <span className="cat-kpi-value cat-mono" style={{ color: 'var(--cat-accent)' }}>
          {stats.activeItems.toLocaleString()}
        </span>
      </div>
      <div className="cat-kpi">
        <span className="cat-kpi-label">下架墓碑 (Removed)</span>
        <span className="cat-kpi-value cat-mono" style={{ color: 'var(--cat-warning)' }}>
          {stats.removedItems.toLocaleString()}
        </span>
      </div>
      <div className="cat-kpi">
        <span className="cat-kpi-label">私密/受限</span>
        <span className="cat-kpi-value cat-mono">{stats.privateItems.toLocaleString()}</span>
      </div>
      <div className="cat-kpi">
        <span className="cat-kpi-label">已缓存合集</span>
        <span className="cat-kpi-value cat-mono">{stats.collectionsCount.toLocaleString()}</span>
      </div>
      <div className="cat-kpi">
        <span className="cat-kpi-label">管理员覆写锁定</span>
        <span className="cat-kpi-value cat-mono">{stats.overriddenItems.toLocaleString()}</span>
      </div>
    </section>
  );
}
