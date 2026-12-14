import { RefreshCw } from 'lucide-react';
import type { CatalogOverviewResponse } from '../api';
import { Button } from '../../src/components/m3/primitives';
import { CatalogPageHeader } from './shared/CatalogPageHeader';
import { OnDemandFetchCard } from './overview/OnDemandFetchCard';
import { OverviewKpiGrid } from './overview/OverviewKpiGrid';
import { SteamStatusCard } from './overview/SteamStatusCard';
import { SyncPolicyCard } from './overview/SyncPolicyCard';
import { SyncProgressCard } from './overview/SyncProgressCard';

export interface OverviewPanelProps {
  overview: CatalogOverviewResponse;
  onRefresh: () => Promise<void>;
  onInspectItem: (workshopId: string) => void;
  onOpenSteamAuth: () => void;
  onNotify: (msg: string, tone?: 'default' | 'error') => void;
}

export function OverviewPanel({
  overview,
  onRefresh,
  onInspectItem,
  onOpenSteamAuth,
  onNotify,
}: OverviewPanelProps) {
  const { stats, steam, sync } = overview;

  return (
    <>
      <CatalogPageHeader
        title="运行总览与缓存同步引擎"
        description={
          <>
            服务端通过纯协议层 SteamKit CM 直接拉取创意工坊元数据、依赖树与 VPK
            下载直链，替代客户端侧受 VAC 限制的 Steamworks SDK。
          </>
        }
        actions={
          <Button variant="tonal" icon={<RefreshCw size={14} />} onClick={() => void onRefresh()}>
            刷新状态
          </Button>
        }
      />

      <OverviewKpiGrid stats={stats} />

      <div className="cat-grid-2">
        <SteamStatusCard steam={steam} onOpenSteamAuth={onOpenSteamAuth} />
        <OnDemandFetchCard
          onRefresh={onRefresh}
          onInspectItem={onInspectItem}
          onNotify={onNotify}
        />
      </div>

      <div className="cat-grid-2">
        <SyncProgressCard sync={sync} onRefresh={onRefresh} onNotify={onNotify} />
        <SyncPolicyCard config={sync.config} onRefresh={onRefresh} onNotify={onNotify} />
      </div>
    </>
  );
}
