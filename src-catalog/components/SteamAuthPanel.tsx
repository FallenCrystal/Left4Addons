import { useEffect, useState } from 'react';
import { RefreshCw, UserCheck, UserX } from 'lucide-react';
import {
  formatErrorMessage,
  getSteamStatus,
  reconnectSteam,
  setSteamRefreshToken,
  startCredentialsAuth,
  startQrAuth,
  submitSteamGuardCode,
  switchSteamAnonymous,
  type CatalogSteamStatus,
} from '../api';
import { Button, Callout, KvGrid, Tabs } from '../../src/components/m3/primitives';
import { CatalogPageHeader } from './shared/CatalogPageHeader';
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

  const runSteamAction = async (
    action: () => Promise<CatalogSteamStatus | unknown>,
    options?: { refreshStatus?: boolean; toast?: string },
  ) => {
    setBusy(true);
    try {
      const result = await action();
      const next = options?.refreshStatus
        ? await getSteamStatus()
        : (result as CatalogSteamStatus);
      onSteamUpdated(next);
      if (options?.toast) onNotify(options.toast);
    } catch (err) {
      onNotify(formatErrorMessage(err), 'error');
    } finally {
      setBusy(false);
    }
  };

  const handleStartQr = () => runSteamAction(() => startQrAuth(), { refreshStatus: true });
  const handleStartCredentials = (accountName: string, password: string) =>
    runSteamAction(() => startCredentialsAuth(accountName, password), { refreshStatus: true });
  const handleSubmitGuard = (flowId: string, code: string) =>
    runSteamAction(() => submitSteamGuardCode(flowId, code), { refreshStatus: true });
  const handleSaveToken = (accountName: string, refreshToken: string) =>
    runSteamAction(() => setSteamRefreshToken(accountName, refreshToken), {
      toast: 'Refresh Token 已验证并写入 catalog.toml',
    });
  const handleAnonymous = () =>
    runSteamAction(() => switchSteamAnonymous(), { toast: '已切换回匿名 SteamKit CM 会话' });
  const handleReconnect = () =>
    runSteamAction(() => reconnectSteam(), { toast: '已重新建立 Steam CM 会话' });

  return (
    <>
      <CatalogPageHeader
        title="SteamKit CM 会话与账号登录"
        description={
          <>
            匿名 CM 会话默认即可获取模组详情、前置依赖、合集与{' '}
            <code className="md-mono">file_url</code> 直链；登录普通 Steam
            账号后可额外解析创作者昵称并提升受限工坊条目访问配额。
          </>
        }
        actions={
          <>
            <Button
              variant="tonal"
              icon={<RefreshCw size={14} />}
              disabled={busy}
              onClick={() => void handleReconnect()}
            >
              重连 CM
            </Button>
            {steam.mode === 'account' && (
              <Button
                variant="tonal"
                tone="error"
                icon={<UserX size={14} />}
                disabled={busy}
                onClick={() => void handleAnonymous()}
              >
                退出账号并切回匿名
              </Button>
            )}
          </>
        }
      />

      <section className="l4a-section-card">
        <div className="l4a-row-wrap cat-between">
          <h3 className="md-title-medium l4a-row-wrap">
            <UserCheck size={16} />
            <span>当前连接身份</span>
          </h3>
          <span className="md-pill" data-tone={connectionTone(steam.connectionState)}>
            {steam.connectionState}
          </span>
        </div>
        <KvGrid
          items={[
            {
              key: 'mode',
              label: '身份模式',
              value:
                steam.mode === 'account'
                  ? '已登录 Steam 账号 (持久化 Refresh Token)'
                  : '匿名客户端 (Anonymous CM)',
            },
            {
              key: 'account',
              label: '账号名',
              value: steam.accountName ?? 'anonymous',
              mono: true,
            },
            { key: 'steamId', label: 'SteamID64', value: steam.steamId ?? '—', mono: true },
            { key: 'provider', label: '协议后端', value: steam.providerName, mono: true },
          ]}
        />
      </section>

      <section className="l4a-section-card">
        <Tabs<AuthTab>
          compact
          value={tab}
          tabs={[
            { value: 'qr', label: '手机令牌扫码登录' },
            { value: 'credentials', label: '账号密码 + Steam Guard' },
            { value: 'token', label: '直接导入 Refresh Token' },
          ]}
          onChange={setTab}
        />

        {flow?.state === 'failed' && flow.error && (
          <Callout tone="error">
            <span className="md-body-small">认证失败：{flow.error}</span>
          </Callout>
        )}
        {flow?.state === 'succeeded' && (
          <Callout tone="success">
            <span className="md-body-small">
              已成功登录账号 <strong className="md-mono">{flow.accountName}</strong>，Refresh Token
              已自动写入 <code className="md-mono">catalog.toml</code>。
            </span>
          </Callout>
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
