import { useEffect, useState } from 'react';
import { RefreshCw, UserCheck, UserX } from 'lucide-react';
import {
  getSteamStatus,
  reconnectSteam,
  setSteamRefreshToken,
  startCredentialsAuth,
  startQrAuth,
  submitSteamGuardCode,
  switchSteamAnonymous,
  type CatalogSteamStatus,
} from '../api';
import { formatErrorMessage } from './shared/errorMessage';
import { connectionTone } from './shared/statusTone';
import { CredentialsAuthTab } from './steam/CredentialsAuthTab';
import { QrAuthTab } from './steam/QrAuthTab';
import { RefreshTokenTab } from './steam/RefreshTokenTab';

export interface SteamAuthPanelProps {
  steam: CatalogSteamStatus;
  onSteamUpdated: (next: CatalogSteamStatus) => void;
  onNotify: (msg: string, tone?: 'default' | 'error') => void;
}

type AuthTab = 'qr' | 'credentials' | 'token';

export function SteamAuthPanel({ steam, onSteamUpdated, onNotify }: SteamAuthPanelProps) {
  const [tab, setTab] = useState<AuthTab>('qr');
  const [busy, setBusy] = useState(false);

  const flow = steam.activeAuthFlow;
  const flowActive = Boolean(
    flow &&
      (flow.state === 'waiting_for_scan' ||
        flow.state === 'waiting_for_code' ||
        flow.state === 'authenticating'),
  );

  useEffect(() => {
    if (!flowActive) return;
    let cancelled = false;
    let inFlight = false;
    const timer = window.setInterval(() => {
      if (inFlight || cancelled) return;
      inFlight = true;
      void getSteamStatus()
        .then((next) => {
          if (cancelled) return;
          onSteamUpdated(next);
          if (
            next.activeAuthFlow?.state === 'succeeded' &&
            flow?.state !== 'succeeded'
          ) {
            onNotify(`Steam 账号 ${next.accountName ?? ''} 已成功登录并保存 Refresh Token`);
          }
        })
        .catch(() => {
          // ignore transient poll failure
        })
        .finally(() => {
          inFlight = false;
        });
    }, 2000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [flow?.state, flowActive, onNotify, onSteamUpdated]);

  const runAction = async (action: () => Promise<void>) => {
    setBusy(true);
    try {
      await action();
    } catch (err) {
      onNotify(formatErrorMessage(err), 'error');
    } finally {
      setBusy(false);
    }
  };

  const handleStartQr = () =>
    runAction(async () => {
      await startQrAuth();
      onSteamUpdated(await getSteamStatus());
    });

  const handleStartCredentials = (accountName: string, password: string) =>
    runAction(async () => {
      await startCredentialsAuth(accountName, password);
      onSteamUpdated(await getSteamStatus());
    });

  const handleSubmitGuard = (flowId: string, code: string) =>
    runAction(async () => {
      await submitSteamGuardCode(flowId, code);
      onSteamUpdated(await getSteamStatus());
    });

  const handleSaveToken = (accountName: string, refreshToken: string) =>
    runAction(async () => {
      const next = await setSteamRefreshToken(accountName, refreshToken);
      onSteamUpdated(next);
      onNotify('Refresh Token 已验证并写入 catalog.toml');
    });

  const handleAnonymous = () =>
    runAction(async () => {
      const next = await switchSteamAnonymous();
      onSteamUpdated(next);
      onNotify('已切换回匿名 SteamKit CM 会话');
    });

  const handleReconnect = () =>
    runAction(async () => {
      const next = await reconnectSteam();
      onSteamUpdated(next);
      onNotify('已重新建立 Steam CM 会话');
    });

  return (
    <>
      <div className="cat-page-header">
        <div>
          <h2 className="cat-page-title">SteamKit CM 会话与账号登录</h2>
          <p className="cat-page-desc">
            匿名 CM 会话默认即可获取模组详情、前置依赖、合集与 <code className="cat-mono">file_url</code> 直链；登录普通 Steam 账号后可额外解析创作者昵称并提升受限工坊条目访问配额。
          </p>
        </div>
        <div className="cat-row">
          <button
            type="button"
            className="cat-btn"
            disabled={busy}
            onClick={() => void handleReconnect()}
          >
            <RefreshCw size={14} />
            <span>重连 CM</span>
          </button>
          {steam.mode === 'account' && (
            <button
              type="button"
              className="cat-btn cat-btn-danger"
              disabled={busy}
              onClick={() => void handleAnonymous()}
            >
              <UserX size={14} />
              <span>退出账号并切回匿名</span>
            </button>
          )}
        </div>
      </div>

      <section className="cat-card">
        <div className="cat-card-header">
          <h3 className="cat-card-title">
            <UserCheck size={16} />
            <span>当前连接身份</span>
          </h3>
          <span className="cat-badge" data-tone={connectionTone(steam.connectionState)}>
            {steam.connectionState}
          </span>
        </div>
        <div className="cat-kv-list">
          <div className="cat-kv">
            <span className="cat-kv-k">身份模式</span>
            <span className="cat-kv-v">
              {steam.mode === 'account' ? '已登录 Steam 账号 (持久化 Refresh Token)' : '匿名客户端 (Anonymous CM)'}
            </span>
          </div>
          <div className="cat-kv">
            <span className="cat-kv-k">账号名</span>
            <span className="cat-kv-v cat-mono">{steam.accountName ?? 'anonymous'}</span>
          </div>
          <div className="cat-kv">
            <span className="cat-kv-k">SteamID64</span>
            <span className="cat-kv-v cat-mono">{steam.steamId ?? '—'}</span>
          </div>
          <div className="cat-kv">
            <span className="cat-kv-k">协议后端</span>
            <span className="cat-kv-v cat-mono">{steam.providerName}</span>
          </div>
        </div>
      </section>

      <section className="cat-card">
        <div className="cat-card-header">
          <div className="cat-tabs" role="tablist" aria-label="Steam 登录方式">
            <button
              type="button"
              role="tab"
              aria-selected={tab === 'qr'}
              className="cat-tab"
              data-active={tab === 'qr' ? 'true' : 'false'}
              onClick={() => setTab('qr')}
            >
              手机令牌扫码登录
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={tab === 'credentials'}
              className="cat-tab"
              data-active={tab === 'credentials' ? 'true' : 'false'}
              onClick={() => setTab('credentials')}
            >
              账号密码 + Steam Guard
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={tab === 'token'}
              className="cat-tab"
              data-active={tab === 'token' ? 'true' : 'false'}
              onClick={() => setTab('token')}
            >
              导入 Refresh Token
            </button>
          </div>
        </div>

        {flow?.error && (
          <div className="cat-banner" data-tone="error">
            <span>认证失败：{flow.error}</span>
          </div>
        )}
        {flow?.state === 'succeeded' && (
          <div className="cat-banner" data-tone="success">
            <span>
              已成功登录账号 <strong className="cat-mono">{flow.accountName}</strong>，Refresh Token 已自动写入 <code className="cat-mono">catalog.toml</code>。
            </span>
          </div>
        )}

        {tab === 'qr' && (
          <QrAuthTab
            flow={flow}
            flowActive={flowActive}
            busy={busy}
            onStartQr={handleStartQr}
          />
        )}

        {tab === 'credentials' && (
          <CredentialsAuthTab
            flow={flow}
            busy={busy}
            onStartCredentials={handleStartCredentials}
            onSubmitGuard={handleSubmitGuard}
          />
        )}

        {tab === 'token' && (
          <RefreshTokenTab busy={busy} onSaveToken={handleSaveToken} />
        )}
      </section>
    </>
  );
}
