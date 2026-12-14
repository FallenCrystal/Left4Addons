import { Wifi } from 'lucide-react';
import { formatIsoTime, type CatalogSteamStatus } from '../../api';
import { connectionTone } from '../shared/statusTone';

export interface SteamStatusCardProps {
  steam: CatalogSteamStatus;
  onOpenSteamAuth: () => void;
}

export function SteamStatusCard({ steam, onOpenSteamAuth }: SteamStatusCardProps) {
  return (
    <section className="cat-card">
      <div className="cat-card-header">
        <h3 className="cat-card-title">
          <Wifi size={16} />
          <span>SteamKit CM 上游连接</span>
        </h3>
        <div className="cat-row">
          <span className="cat-badge" data-tone={connectionTone(steam.connectionState)}>
            {steam.connectionState}
          </span>
          <span className="cat-badge" data-tone={steam.mode === 'account' ? 'info' : undefined}>
            {steam.mode === 'account' ? `账号: ${steam.accountName ?? '已登录'}` : '匿名 CM 会话'}
          </span>
        </div>
      </div>

      <div className="cat-kv-list">
        <div className="cat-kv">
          <span className="cat-kv-k">SteamID64</span>
          <span className="cat-kv-v cat-mono">{steam.steamId ?? '—'}</span>
        </div>
        <div className="cat-kv">
          <span className="cat-kv-k">CM 节点区域 / Cell</span>
          <span className="cat-kv-v cat-mono">
            {steam.countryCode ?? '—'} / {steam.cellId ?? '—'}
          </span>
        </div>
        <div className="cat-kv">
          <span className="cat-kv-k">累计 CM 请求 / 失败</span>
          <span className="cat-kv-v cat-mono">
            {steam.totalRequests.toLocaleString()} / {steam.failedRequests.toLocaleString()}
          </span>
        </div>
        <div className="cat-kv">
          <span className="cat-kv-k">建立连接时间</span>
          <span className="cat-kv-v">{formatIsoTime(steam.connectedSince)}</span>
        </div>
      </div>

      {steam.lastError && (
        <div className="cat-banner" data-tone="error">
          <span>最近异常：{steam.lastError}</span>
        </div>
      )}

      <div className="cat-row">
        <button type="button" className="cat-btn" onClick={onOpenSteamAuth}>
          配置 Steam 账号 / 扫码登录
        </button>
      </div>
    </section>
  );
}
