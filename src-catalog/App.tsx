import { useCallback, useEffect, useRef, useState } from 'react';
import {
  Activity,
  Cable,
  Database,
  LogOut,
  Moon,
  RefreshCw,
  Server,
  Shield,
  Sliders,
  Sun,
} from 'lucide-react';
import {
  ApiError,
  formatErrorMessage,
  getAdminSession,
  getOverview,
  logoutAdmin,
  setSessionToken,
  type AdminLoginResponse,
  type CatalogMcpStatus,
  type CatalogOverviewResponse,
  type CatalogSteamStatus,
} from './api';
import {
  Button,
  Callout,
  EmptyState,
  IconButton,
  LoadingIndicator,
  Snackbar,
  TooltipHost,
} from '../src/components/m3/primitives';
import { useThemePreference } from '../src/hooks/useThemePreference';
import { useSnackbar } from '../src/shared/useSnackbar';
import { connectionTone } from './components/shared/statusTone';
import { LoginScreen } from './components/LoginScreen';
import { OverviewPanel } from './components/OverviewPanel';
import { WorkshopCachePanel } from './components/WorkshopCachePanel';
import { SteamAuthPanel } from './components/SteamAuthPanel';
import { McpPanel } from './components/McpPanel';
import { SettingsAuditPanel } from './components/SettingsAuditPanel';
import { ItemInspectorDrawer } from './components/ItemInspectorDrawer';

type NavTab = 'overview' | 'items' | 'steam' | 'mcp' | 'settings';

const NAV_ITEMS: { id: NavTab; label: string; icon: typeof Activity }[] = [
  { id: 'overview', label: '概览与同步', icon: Activity },
  { id: 'items', label: '缓存条目', icon: Database },
  { id: 'steam', label: 'Steam 会话', icon: Shield },
  { id: 'mcp', label: 'MCP 接入', icon: Cable },
  { id: 'settings', label: '账号与审计', icon: Sliders },
];

export function App() {
  const { resolvedTheme, toggleTheme } = useThemePreference({
    storageKey: 'l4a_catalog_theme',
    defaultMode: 'dark',
  });
  const { snackbar, notify: showSnackbar, dismissSnackbar } = useSnackbar(3800);

  const [checking, setChecking] = useState(true);
  const [username, setUsername] = useState<string | null>(null);
  const [tab, setTab] = useState<NavTab>('overview');
  const [overview, setOverview] = useState<CatalogOverviewResponse | null>(null);
  const [overviewError, setOverviewError] = useState<string | null>(null);
  const [inspectedId, setInspectedId] = useState<string | null>(null);

  const mountedRef = useRef(true);
  const overviewEpochRef = useRef(0);
  const inFlightOverviewEpochRef = useRef<number | null>(null);
  const hasOverviewRef = useRef(false);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const notify = useCallback(
    (message: string, tone: 'default' | 'error' = 'default') => {
      showSnackbar(message, { tone });
    },
    [showSnackbar],
  );

  const resetSession = useCallback(() => {
    overviewEpochRef.current += 1;
    inFlightOverviewEpochRef.current = null;
    hasOverviewRef.current = false;
    setSessionToken(null);
    setUsername(null);
    setOverview(null);
    setOverviewError(null);
    setInspectedId(null);
  }, []);

  const refreshOverview = useCallback(async () => {
    const reqEpoch = ++overviewEpochRef.current;
    inFlightOverviewEpochRef.current = reqEpoch;
    try {
      const data = await getOverview();
      if (!mountedRef.current || reqEpoch !== overviewEpochRef.current) return;
      hasOverviewRef.current = true;
      setOverview(data);
      setOverviewError(null);
    } catch (err) {
      if (!mountedRef.current || reqEpoch !== overviewEpochRef.current) return;
      if (err instanceof ApiError && (err.status === 401 || err.status === 403)) {
        resetSession();
        return;
      }
      const message = formatErrorMessage(err);
      setOverviewError(message);
      if (hasOverviewRef.current) {
        notify(message, 'error');
      }
    } finally {
      if (inFlightOverviewEpochRef.current === reqEpoch) {
        inFlightOverviewEpochRef.current = null;
      }
    }
  }, [notify, resetSession]);

  useEffect(() => {
    let cancelled = false;
    getAdminSession()
      .then((res) => {
        if (cancelled) return;
        if (res.authenticated && res.username) {
          setUsername(res.username);
          void refreshOverview();
        }
      })
      .catch(() => {
        // Ignore session check failures and fall back to LoginScreen.
      })
      .finally(() => {
        if (!cancelled) setChecking(false);
      });
    return () => {
      cancelled = true;
    };
  }, [refreshOverview]);

  const isBootstrapRetrying = overview === null && overviewError !== null;
  useEffect(() => {
    if (!username) return;
    const pollIfActive = () => {
      const currentInFlight =
        inFlightOverviewEpochRef.current !== null &&
        inFlightOverviewEpochRef.current === overviewEpochRef.current;
      if (document.visibilityState === 'hidden' || currentInFlight) {
        return;
      }
      void refreshOverview();
    };
    const onVisibilityChange = () => {
      if (document.visibilityState === 'visible') {
        pollIfActive();
      }
    };
    const intervalMs = isBootstrapRetrying ? 3000 : 8000;
    const pollTimer = window.setInterval(pollIfActive, intervalMs);
    document.addEventListener('visibilitychange', onVisibilityChange);
    return () => {
      window.clearInterval(pollTimer);
      document.removeEventListener('visibilitychange', onVisibilityChange);
    };
  }, [username, isBootstrapRetrying, refreshOverview]);

  const handleLoggedIn = (session: AdminLoginResponse) => {
    setSessionToken(session.token);
    setUsername(session.username);
    setTab('overview');
    void refreshOverview();
  };

  const handleLogout = async () => {
    try {
      await logoutAdmin();
      resetSession();
    } catch (err) {
      notify(`退出未完成，请重试。 ${formatErrorMessage(err)}`, 'error');
    }
  };

  const closeInspector = useCallback(() => setInspectedId(null), []);
  const handleInspectorUpdated = useCallback(() => {
    void refreshOverview();
  }, [refreshOverview]);
  const handleSteamUpdated = useCallback((nextSteam: CatalogSteamStatus) => {
    overviewEpochRef.current += 1;
    setOverview((prev) => (prev ? { ...prev, steam: nextSteam } : prev));
  }, []);
  const handleMcpUpdated = useCallback((nextMcp: CatalogMcpStatus) => {
    overviewEpochRef.current += 1;
    setOverview((prev) => (prev ? { ...prev, mcp: nextMcp } : prev));
  }, []);

  if (checking) {
    return (
      <div className="cat-login-shell">
        <TooltipHost />
        <div className="l4a-loading-center">
          <LoadingIndicator size="lg" contained label="正在检查管理会话…" />
          <span className="md-body-medium">正在检查管理会话…</span>
        </div>
      </div>
    );
  }

  if (!username) {
    return (
      <>
        <TooltipHost />
        <LoginScreen
          theme={resolvedTheme}
          onToggleTheme={toggleTheme}
          onLoggedIn={handleLoggedIn}
        />
        <Snackbar item={snackbar} onClose={dismissSnackbar} dismissLabel="关闭" />
      </>
    );
  }

  return (
    <div className="cat-app">
      <TooltipHost />
      <aside className="cat-sidebar">
        <div className="l4a-row-wrap cat-between">
          <div className="cat-brand">
            <div className="cat-brand-mark">
              <Server size={18} />
            </div>
            <div>
              <div className="md-title-medium">Left4Addons</div>
              <div className="md-body-small cat-muted">Catalog Console</div>
            </div>
          </div>
          <IconButton
            variant="standard"
            size="sm"
            label="切换深浅色主题"
            onClick={toggleTheme}
          >
            {resolvedTheme === 'dark' ? <Sun size={16} /> : <Moon size={16} />}
          </IconButton>
        </div>

        <nav className="l4a-settings-nav" style={{ width: '100%' }} aria-label="主导航">
          {NAV_ITEMS.map((item) => {
            const Icon = item.icon;
            return (
              <button
                key={item.id}
                type="button"
                className="l4a-settings-nav-item"
                data-active={tab === item.id}
                onClick={() => setTab(item.id)}
              >
                <Icon size={16} />
                <span>{item.label}</span>
              </button>
            );
          })}
        </nav>

        <div className="cat-sidebar-footer">
          {overview && (
            <div className="cat-steam-mini">
              <div className="l4a-row-wrap cat-between">
                <span className="md-label-medium">Steam CM</span>
                <span className="md-pill" data-tone={connectionTone(overview.steam.connectionState)}>
                  {overview.steam.connectionState}
                </span>
              </div>
              <span className="md-body-small md-mono cat-muted">
                {overview.steam.mode === 'account'
                  ? overview.steam.accountName ?? '已登录账号'
                  : '匿名 CM 会话'}
              </span>
            </div>
          )}

          <Button
            variant="outlined"
            size="sm"
            icon={<LogOut size={14} />}
            onClick={() => void handleLogout()}
          >
            退出 ({username})
          </Button>
        </div>
      </aside>

      <main className="cat-main">
        {tab === 'items' && (
          <WorkshopCachePanel
            onInspectItem={setInspectedId}
            onNotify={notify}
          />
        )}

        {overview ? (
          <>
            {tab === 'overview' && (
              <OverviewPanel
                overview={overview}
                onRefresh={refreshOverview}
                onInspectItem={setInspectedId}
                onOpenSteamAuth={() => setTab('steam')}
                onNotify={notify}
              />
            )}

            {tab === 'steam' && (
              <SteamAuthPanel
                steam={overview.steam}
                onSteamUpdated={handleSteamUpdated}
                onNotify={notify}
              />
            )}

            {overview.mcp ? (
              <McpPanel
                mcp={overview.mcp}
                hidden={tab !== 'mcp'}
                onMcpUpdated={handleMcpUpdated}
                onNotify={notify}
              />
            ) : (
              tab === 'mcp' && (
                <Callout tone="warning">
                  <span className="md-body-small">当前服务端未返回 MCP 配置状态。</span>
                </Callout>
              )
            )}

            {tab === 'settings' && (
              <SettingsAuditPanel
                overview={overview}
                onInspectItem={setInspectedId}
                onNotify={notify}
              />
            )}
          </>
        ) : (
          tab !== 'items' && (
            <section className="l4a-section-card">
              <EmptyState
                icon={
                  overviewError ? (
                    <RefreshCw size={26} />
                  ) : (
                    <LoadingIndicator size="lg" contained label="正在加载服务状态…" />
                  )
                }
                title={overviewError ? '服务状态暂未就绪' : '正在加载服务状态…'}
                description={
                  overviewError ??
                  '服务正在完成初始化与索引校验，几秒后将自动接入控制台。'
                }
                action={
                  overviewError ? (
                    <Button
                      variant="tonal"
                      icon={<RefreshCw size={14} />}
                      onClick={() => void refreshOverview()}
                    >
                      立即刷新
                    </Button>
                  ) : undefined
                }
              />
            </section>
          )
        )}
      </main>

      <ItemInspectorDrawer
        workshopId={inspectedId}
        onClose={closeInspector}
        onSelectWorkshopId={setInspectedId}
        onUpdated={handleInspectorUpdated}
        onNotify={notify}
      />

      <Snackbar item={snackbar} onClose={dismissSnackbar} dismissLabel="关闭" />
    </div>
  );
}
