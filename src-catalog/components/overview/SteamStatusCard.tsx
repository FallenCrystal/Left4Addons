import { Wifi } from 'lucide-react';
import { formatTimestamp, type CatalogSteamStatus } from '../../api';
import { Button, Callout, KvGrid } from '../../../src/components/m3/primitives';
import { connectionTone } from '../shared/statusTone';

export interface SteamStatusCardProps {
  steam: CatalogSteamStatus;
  onOpenSteamAuth: () => void;
}

export function SteamStatusCard({ steam, onOpenSteamAuth }: SteamStatusCardProps) {
  return (
    <section className="l4a-section-card">
      <div className="l4a-row-wrap cat-between">
        <h3 className="md-title-medium l4a-row-wrap">
          <Wifi size={16} />
          <span>SteamKit CM 上游连接</span>
        </h3>
        <div className="l4a-row-wrap">
          <span className="md-pill" data-tone={connectionTone(steam.connectionState)}>
            {steam.connectionState}
          </span>
          <span className="md-pill" data-tone={steam.mode === 'account' ? 'secondary' : 'surface'}>
            {steam.mode === 'account' ? `账号: ${steam.accountName ?? '已登录'}` : '匿名 CM 会话'}
          </span>
        </div>
      </div>

      <KvGrid
        items={[
          { key: 'steamId', label: 'SteamID64', value: steam.steamId ?? '—', mono: true },
          {
            key: 'cell',
            label: 'CM 节点区域 / Cell',
            value: `${steam.countryCode ?? '—'} / ${steam.cellId ?? '—'}`,
            mono: true,
          },
          {
            key: 'requests',
            label: '累计 CM 请求 / 失败',
            value: `${steam.totalRequests.toLocaleString()} / ${steam.failedRequests.toLocaleString()}`,
            mono: true,
          },
          { key: 'since', label: '建立连接时间', value: formatTimestamp(steam.connectedSince) },
        ]}
      />

      {steam.lastError && (
        <Callout tone="error">
          <span className="md-body-small">最近异常：{steam.lastError}</span>
        </Callout>
      )}

      <div className="l4a-row-wrap">
        <Button variant="tonal" onClick={onOpenSteamAuth}>
          配置 Steam 账号 / 扫码登录
        </Button>
      </div>
    </section>
  );
}
