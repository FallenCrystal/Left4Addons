import { useCallback, useEffect, useRef, useState } from 'react';
import {
  Database,
  Filter,
  Gauge,
  LogOut,
  Moon,
  Plug,
  Radio,
  RefreshCw,
  Server,
  Shield,
  Sun,
} from 'lucide-react';
import {
  ApiError,
  DEFAULT_FILTER_STATUS,
  DEFAULT_MCP_STATUS,
  getAdminSession,
  getOverview,
  logoutAdmin,
  setSessionToken,
  type CatalogFilterStatus,
  type CatalogMcpStatus,
  type CatalogOverviewResponse,
  type CatalogSteamStatus,
} from './api';
import { FilterPanel } from './components/FilterPanel';
import { ItemInspectorDrawer } from './components/ItemInspectorDrawer';
import { LoginScreen } from './components/LoginScreen';
import { McpPanel } from './components/McpPanel';
import { OverviewPanel } from './components/OverviewPanel';
import { SettingsAuditPanel } from './components/SettingsAuditPanel';
import { SteamAuthPanel } from './components/SteamAuthPanel';
import { WorkshopCachePanel } from './components/WorkshopCachePanel';

type NavTab = 'overview' | 'cache' | 'steam' | 'filter' | 'mcp' | 'settings';

export function App() {
  const [theme, setTheme] = useState<'dark' | 'light'>(() => {
    const saved = window.localStorage.getItem('l4a_catalog_theme');
    return saved === 'light' ? 'light' : 'dark';
  });
  const [checkingSession, setCheckingSession] = useState(true);
  const [username, setUsername] = useState<string | null>(null);
  const [loggingOut, setLoggingOut] = useState(false);
  const [activeTab, setActiveTab] = useState<NavTab>('overview');
  const [overview, setOverview] = useState<CatalogOverviewResponse | null>(null);
  const [overviewError, setOverviewError] = useState<string | null>(null);
  const hasOverviewRef = useRef(false);
  const overviewEpochRef = useRef(0);
  const inFlightOverviewEpochRef = useRef<number | null>(null);
  const [inspectId, setInspectId] = useState<string | null>(null);
  const closeInspector = useCallback(() => setInspectId(null), []);
  const [toast, setToast] = useState<{ msg: string; tone: 'default' | 'error' } | null>(null);

  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    window.localStorage.setItem('l4a_catalog_theme', theme);
  }, [theme]);

  const notify = useCallback((msg: string, tone: 'default' | 'error' = 'default') => {
    setToast({ msg, tone });
  }, []);

  useEffect(() => {
    if (!toast) return;
    const t = window.setTimeout(() => setToast(null), 3800);
    return () => window.clearTimeout(t);
  }, [toast]);

  const refreshOverview = useCallback(async () => {
    const reqEpoch = ++overviewEpochRef.current;
    inFlightOverviewEpochRef.current = reqEpoch;
    try {
      const data = await getOverview();
      if (reqEpoch !== overviewEpochRef.current) {
        return;
      }
      hasOverviewRef.current = true;
      setOverview(data);
      setOverviewError(null);
    } catch (err) {
      if (reqEpoch !== overviewEpochRef.current) {
        return;
      }
      if (err instanceof ApiError && (err.status === 401 || err.status === 403)) {
        overviewEpochRef.current += 1;
        hasOverviewRef.current = false;
        setOverview(null);
        setOverviewError(null);
        setUsername(null);
        setSessionToken(null);
        return;
      }
      const message = err instanceof Error ? err.message : String(err);
      setOverviewError(message);
      if (hasOverviewRef.current) {
        notify(message, 'error');
      }
    } finally {
      if (inFlightOverviewEpochRef.current === reqEpoch) {
        inFlightOverviewEpochRef.current = null;
      }
    }
  }, [notify]);

  useEffect(() => {
    void getAdminSession()
      .then((session) => {
        if (session.authenticated) {
          setUsername(session.username ?? 'admin');
          void refreshOverview();
        }
      })
      .catch(() => {
        setUsername(null);
      })
      .finally(() => {
        setCheckingSession(false);
      });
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
    const timer = window.setInterval(pollIfActive, isBootstrapRetrying ? 3000 : 8000);
    document.addEventListener('visibilitychange', onVisibilityChange);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', onVisibilityChange);
    };
  }, [isBootstrapRetrying, refreshOverview, username]);

  const handleLogout = async () => {
    setLoggingOut(true);
    try {
      await logoutAdmin();
      overviewEpochRef.current += 1;
      hasOverviewRef.current = false;
      setUsername(null);
      setOverview(null);
      setOverviewError(null);
      closeInspector();
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      notify(`退出未完成，请重试。 ${message}`, 'error');
    } finally {
      setLoggingOut(false);
    }
  };

  const handleSteamUpdated = useCallback((nextSteam: CatalogSteamStatus) => {
    overviewEpochRef.current += 1;
    setOverview((prev) => (prev ? { ...prev, steam: nextSteam } : prev));
  }, []);

  const handleFilterUpdated = useCallback((nextFilter: CatalogFilterStatus) => {
    overviewEpochRef.current += 1;
    setOverview((prev) => (prev ? { ...prev, filter: nextFilter } : prev));
  }, []);

  const handleMcpUpdated = useCallback((nextMcp: CatalogMcpStatus) => {
    overviewEpochRef.current += 1;
    setOverview((prev) => (prev ? { ...prev, mcp: nextMcp } : prev));
  }, []);

  if (checkingSession) {
    return (
      <div className="cat-login-shell">
        <div style={{ color: 'var(--cat-text-muted)' }}>正在初始化 Catalog 控制台…</div>
      </div>
    );
  }

  if (!username) {
    return (
      <LoginScreen
        theme={theme}
        onToggleTheme={() => setTheme((t) => (t === 'dark' ? 'light' : 'dark'))}
        onLoggedIn={(session) => {
          setUsername(session.username);
          void refreshOverview();
        }}
      />
    );
  }

  return (
    <div className="cat-app">
      <aside className="cat-sidebar">
        <div className="cat-brand">
          <div className="cat-brand-mark">
            <Server size={18} />
          </div>
          <div>
            <h1 className="cat-brand-title">L4A Catalog</h1>
            <p className="cat-brand-sub">SteamKit CM Backend</p>
          </div>
        </div>

        <nav className="cat-nav" aria-label="控制台主导航">
          <button
            type="button"
            className="cat-nav-btn"
            data-active={activeTab === 'overview' ? 'true' : 'false'}
            onClick={() => setActiveTab('overview')}
          >
            <Gauge size={16} />
            <span>总览与同步引擎</span>
          </button>
          <button
            type="button"
            className="cat-nav-btn"
            data-active={activeTab === 'cache' ? 'true' : 'false'}
            onClick={() => setActiveTab('cache')}
          >
            <Database size={16} />
            <span>工坊缓存库</span>
          </button>
          <button
            type="button"
            className="cat-nav-btn"
            data-active={activeTab === 'steam' ? 'true' : 'false'}
            onClick={() => setActiveTab('steam')}
          >
            <Radio size={16} />
            <span>SteamKit 账号会话</span>
          </button>
          <button
            type="button"
            className="cat-nav-btn"
            data-active={activeTab === 'filter' ? 'true' : 'false'}
            onClick={() => setActiveTab('filter')}
          >
            <Filter size={16} />
            <span>内容过滤模型</span>
          </button>
          <button
            type="button"
            className="cat-nav-btn"
            data-active={activeTab === 'mcp' ? 'true' : 'false'}
            onClick={() => setActiveTab('mcp')}
          >
            <Plug size={16} />
            <span>MCP 接入</span>
          </button>
          <button
            type="button"
            className="cat-nav-btn"
            data-active={activeTab === 'settings' ? 'true' : 'false'}
            onClick={() => setActiveTab('settings')}
          >
            <Shield size={16} />
            <span>配置与审计日志</span>
          </button>
        </nav>

        <div className="cat-sidebar-footer">
          {overview && (
            <div className="cat-steam-mini">
              <div className="cat-row" style={{ justifyContent: 'space-between' }}>
                <span style={{ fontWeight: 600 }}>Steam CM</span>
                <span
                  className="cat-badge"
                  data-tone={
                    overview.steam.connectionState === 'connected' ? 'success' : 'warning'
                  }
                >
                  {overview.steam.connectionState}
                </span>
              </div>
              <span className="cat-mono" style={{ color: 'var(--cat-text-muted)', fontSize: 11.5 }}>
                {overview.steam.mode === 'account'
                  ? overview.steam.accountName ?? 'account'
                  : 'anonymous'}
              </span>
            </div>
          )}

          <div className="cat-row" style={{ justifyContent: 'space-between' }}>
            <button
              type="button"
              className="cat-btn cat-btn-sm"
              onClick={() => setTheme((t) => (t === 'dark' ? 'light' : 'dark'))}
              title="切换主题"
            >
              {theme === 'dark' ? <Sun size={14} /> : <Moon size={14} />}
              <span>{theme === 'dark' ? '浅色' : '深色'}</span>
            </button>
            <button
              type="button"
              className="cat-btn cat-btn-sm"
              onClick={() => void handleLogout()}
              disabled={loggingOut}
            >
              <LogOut size={14} />
              <span>退出 ({username})</span>
            </button>
          </div>
        </div>
      </aside>

      <main className="cat-main">
        {activeTab === 'cache' && (
          <WorkshopCachePanel
            onInspectItem={(wid) => setInspectId(wid)}
            onNotify={notify}
          />
        )}
        {!overview ? (
          activeTab !== 'cache' && (
            <div className="cat-card" style={{ padding: 24 }}>
              <div
                className="cat-row"
                style={{ justifyContent: 'space-between', alignItems: 'center', gap: 16 }}
              >
                <div>
                  <div style={{ fontWeight: 600, marginBottom: 6 }}>
                    {overviewError ? '服务状态暂未就绪' : '正在加载服务状态…'}
                  </div>
                  <div style={{ color: 'var(--cat-text-muted)', fontSize: 13 }}>
                    {overviewError ?? '正在读取目录统计、Steam 会话与后台同步状态，请稍候…'}
                  </div>
                </div>
                <button
                  type="button"
                  className="cat-btn cat-btn-sm"
                  onClick={() => void refreshOverview()}
                >
                  <RefreshCw size={14} />
                  <span>立即刷新</span>
                </button>
              </div>
            </div>
          )
        ) : (
          <>
            {activeTab === 'overview' && (
              <OverviewPanel
                overview={overview}
                onRefresh={refreshOverview}
                onInspectItem={(wid) => setInspectId(wid)}
                onOpenSteamAuth={() => setActiveTab('steam')}
                onNotify={notify}
              />
            )}
            {activeTab === 'steam' && (
              <SteamAuthPanel
                steam={overview.steam}
                onSteamUpdated={handleSteamUpdated}
                onNotify={notify}
              />
            )}
            <FilterPanel
              hidden={activeTab !== 'filter'}
              filter={overview.filter ?? DEFAULT_FILTER_STATUS}
              onFilterUpdated={handleFilterUpdated}
              onNotify={notify}
            />
            <McpPanel
              hidden={activeTab !== 'mcp'}
              mcp={overview.mcp ?? DEFAULT_MCP_STATUS}
              onMcpUpdated={handleMcpUpdated}
              onNotify={notify}
            />
            {activeTab === 'settings' && (
              <SettingsAuditPanel
                overview={overview}
                onInspectItem={(wid) => setInspectId(wid)}
                onNotify={notify}
              />
            )}
          </>
        )}
      </main>

      <ItemInspectorDrawer
        key={inspectId}
        workshopId={inspectId}
        onClose={closeInspector}
        onSelectWorkshopId={(nextId) => setInspectId(nextId)}
        onUpdated={() => void refreshOverview()}
        onNotify={notify}
      />

      {toast && (
        <div className="cat-toast" data-tone={toast.tone} role="status">
          {toast.msg}
        </div>
      )}
    </div>
  );
}
