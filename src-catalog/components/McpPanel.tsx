import { useEffect, useRef, useState, type ChangeEvent, type CSSProperties } from 'react';
import {
  Check,
  Copy,
  Globe,
  KeyRound,
  Plug,
  Plus,
  RefreshCw,
  RotateCcw,
  Save,
  ShieldAlert,
  ShieldCheck,
  SlidersHorizontal,
  Trash2,
} from 'lucide-react';
import {
  ApiError,
  createMcpToken,
  deleteMcpToken,
  getMcpDynamicClients,
  getMcpStatus,
  revokeMcpSessions,
  rotateMcpToken,
  updateMcpConfig,
  updateMcpToken,
  type CatalogMcpClientDto,
  type CatalogMcpConfigDto,
  type CatalogMcpDynamicClientPage,
  type CatalogMcpQuotaDto,
  type CatalogMcpStatus,
  type CatalogMcpTokenDto,
  type CatalogMcpToolDescriptionsDto,
} from '../api';

export interface McpPanelProps {
  mcp: CatalogMcpStatus;
  hidden?: boolean;
  onMcpUpdated: (next: CatalogMcpStatus) => void;
  onNotify: (msg: string, tone?: 'default' | 'error') => void;
}

type GuideTab = 'oauth' | 'bearer' | 'proxy';

interface QuotaPreset {
  label: string;
  quotas: CatalogMcpQuotaDto[];
}

const PUBLIC_QUOTA_PRESETS: QuotaPreset[] = [
  {
    label: '保守 (10/分 · 30/5分)',
    quotas: [
      { windowSecs: 60, limit: 10 },
      { windowSecs: 300, limit: 30 },
    ],
  },
  {
    label: '标准 (20/分 · 60/5分)',
    quotas: [
      { windowSecs: 60, limit: 20 },
      { windowSecs: 300, limit: 60 },
    ],
  },
  {
    label: '宽松 (40/分 · 120/5分)',
    quotas: [
      { windowSecs: 60, limit: 40 },
      { windowSecs: 300, limit: 120 },
    ],
  },
];

const TOKEN_QUOTA_PRESETS: QuotaPreset[] = [
  {
    label: '标准 (30/分 · 100/5分)',
    quotas: [
      { windowSecs: 60, limit: 30 },
      { windowSecs: 300, limit: 100 },
    ],
  },
  {
    label: '高配额 (60/分 · 240/5分)',
    quotas: [
      { windowSecs: 60, limit: 60 },
      { windowSecs: 300, limit: 240 },
    ],
  },
  {
    label: '自用高频 (120/分 · 500/5分)',
    quotas: [
      { windowSecs: 60, limit: 120 },
      { windowSecs: 300, limit: 500 },
    ],
  },
];

function formatWindow(secs: number): string {
  if (secs === 60) return '每分钟';
  if (secs === 3600) return '每小时';
  if (secs % 3600 === 0) return `每 ${secs / 3600} 小时`;
  if (secs % 60 === 0) return `每 ${secs / 60} 分钟`;
  return `每 ${secs} 秒`;
}

function formatQuotasSummary(quotas: CatalogMcpQuotaDto[]): string {
  return [...quotas]
    .sort((a, b) => a.windowSecs - b.windowSecs)
    .map((q) => `${formatWindow(q.windowSecs)} ${q.limit} 次`)
    .join(' / ');
}

function normalizeTextOpt(raw?: string): string | undefined {
  const cleaned = raw?.replace(/\r\n/g, '\n').replace(/\r/g, '\n').trim();
  return cleaned ? cleaned : undefined;
}

function normalizeToolDescriptions(
  desc?: CatalogMcpToolDescriptionsDto,
): CatalogMcpToolDescriptionsDto {
  return {
    catalogSearch: normalizeTextOpt(desc?.catalogSearch),
    catalogGetItem: normalizeTextOpt(desc?.catalogGetItem),
    catalogGetImage: normalizeTextOpt(desc?.catalogGetImage),
  };
}

function normalizeConfigForCompare(cfg: CatalogMcpConfigDto): CatalogMcpConfigDto {
  return {
    ...cfg,
    origin: cfg.origin?.trim() || undefined,
    serverName: cfg.serverName?.trim() || undefined,
    instructions: normalizeTextOpt(cfg.instructions),
    toolDescriptions: normalizeToolDescriptions(cfg.toolDescriptions),
    trustedProxyIps: cfg.trustedProxyIps.map((ip) => ip.trim()).filter(Boolean),
    clients: cfg.clients.map((c) => ({
      id: c.id,
      name: c.name?.trim() || undefined,
      redirectUris: c.redirectUris.map((u) => u.trim()).filter(Boolean),
    })),
  };
}

function parseListInput(raw: string): string[] {
  return raw
    .split(/[\n,]+/)
    .map((item) => item.trim())
    .filter(Boolean);
}

function deriveEndpoint(cfg: CatalogMcpConfigDto, statusEndpoint?: string): string {
  const origin = cfg.origin?.trim().replace(/\/+$/, '');
  if (origin && origin.startsWith('https://')) {
    return `${origin}/mcp`;
  }
  return statusEndpoint ?? 'https://catalog.example.com/mcp';
}

function buildBearerJson(endpoint: string, tokenPlaceholder: string): string {
  return JSON.stringify(
    {
      mcpServers: {
        'left4addons-catalog': {
          url: endpoint,
          headers: {
            Authorization: `Bearer ${tokenPlaceholder}`,
          },
        },
      },
    },
    null,
    2,
  );
}

interface BoundedIntInputProps {
  id?: string;
  ariaLabel?: string;
  value: number;
  min: number;
  max: number;
  style?: CSSProperties;
  onChange: (next: number) => void;
}

function BoundedIntInput({
  id,
  ariaLabel,
  value,
  min,
  max,
  style,
  onChange,
}: BoundedIntInputProps) {
  const [edit, setEdit] = useState<{ raw: string; base: number } | null>(null);
  const displayed = edit !== null && edit.base === value ? edit.raw : String(value);

  const handleChange = (e: ChangeEvent<HTMLInputElement>) => {
    const raw = e.target.value;
    if (/^\d+$/.test(raw.trim())) {
      const parsed = Number.parseInt(raw.trim(), 10);
      if (Number.isFinite(parsed) && parsed >= min && parsed <= max) {
        setEdit({ raw, base: parsed });
        if (parsed !== value) onChange(parsed);
        return;
      }
    }
    setEdit({ raw, base: value });
  };
  const handleBlur = () => {
    if (edit !== null && edit.base === value) {
      const trimmed = edit.raw.trim();
      if (/^\d+$/.test(trimmed)) {
        const clamped = Math.min(max, Math.max(min, Number.parseInt(trimmed, 10)));
        if (clamped !== value) onChange(clamped);
      }
    }
    setEdit(null);
  };

  return (
    <input
      id={id}
      aria-label={ariaLabel}
      type="text"
      inputMode="numeric"
      className="cat-input cat-mono"
      style={style}
      value={displayed}
      onChange={handleChange}
      onBlur={handleBlur}
    />
  );
}

function nextStaticClientId(clients: CatalogMcpClientDto[]): string {
  const existing = new Set(clients.map((c) => c.id.trim()));
  let n = clients.length + 1;
  while (existing.has(`client-${n}`)) {
    n += 1;
  }
  return `client-${n}`;
}

interface TokenEditDraft {
  id: string;
  policyRevision: string;
  allowHybrid: boolean;
  allowImages: boolean;
  allowDirectBearer: boolean;
  maxResults: number;
  maxPage: number;
  quotas: CatalogMcpQuotaDto[];
}

type PendingConfirmation =
  | { action: 'rotate' | 'delete'; tokenId: string; revision: string }
  | { action: 'revoke:sessions' | 'revoke:all' };

interface IssuedTokenBanner {
  tokenId: string;
  plaintextToken: string;
  rotated: boolean;
  tokenSha256Prefix?: string;
}

function DynamicClientsTable({ refreshKey }: { refreshKey: number }) {
  const [page, setPage] = useState(1);
  const [dynamicClients, setDynamicClients] = useState<CatalogMcpDynamicClientPage | null>(null);
  const [dynamicClientsError, setDynamicClientsError] = useState<string | null>(null);

  useEffect(() => {
    let stopped = false;
    let activeRequest: AbortController | undefined;
    let timer: number | undefined;
    const loadPage = async () => {
      const controller = new AbortController();
      activeRequest = controller;
      const deadline = window.setTimeout(() => {
        controller.abort(new Error('读取动态客户端超时'));
      }, 20_000);
      try {
        const result = await getMcpDynamicClients(page, controller.signal);
        if (!stopped) {
          setDynamicClients(result);
          setDynamicClientsError(null);
          setPage(result.page);
        }
      } catch (err) {
        if (!stopped) {
          setDynamicClientsError(err instanceof Error ? err.message : String(err));
        }
      } finally {
        window.clearTimeout(deadline);
        activeRequest = undefined;
        if (!stopped) {
          timer = window.setTimeout(() => void loadPage(), 8_000);
        }
      }
    };

    void loadPage();
    return () => {
      stopped = true;
      activeRequest?.abort();
      window.clearTimeout(timer);
    };
  }, [page, refreshKey]);

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
      <div className="cat-label">当前已动态注册的客户端（内存态，最多保留 7 天）</div>
      {dynamicClientsError && <p role="alert">{dynamicClientsError}</p>}
      {!dynamicClients && !dynamicClientsError && <p role="status">正在加载动态客户端…</p>}
      <div className="cat-table-wrap">
        <table className="cat-table">
          <thead>
            <tr>
              <th>名称 / Client ID</th>
              <th>回调地址</th>
              <th>活跃会话</th>
            </tr>
          </thead>
          <tbody>
            {dynamicClients?.clients.map((dc) => (
              <tr key={dc.clientId}>
                <td>
                  {dc.clientName && <div style={{ fontWeight: 600 }}>{dc.clientName}</div>}
                  <div
                    className="cat-mono"
                    style={{ fontSize: 11.5, color: 'var(--cat-text-muted)' }}
                    title={dc.clientId}
                  >
                    {dc.clientId.slice(0, 20)}…
                  </div>
                </td>
                <td className="cat-mono" style={{ fontSize: 12 }}>
                  {dc.redirectUris.join(', ')}
                </td>
                <td className="cat-mono">{dc.activeGrants}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {dynamicClients && dynamicClients.total > dynamicClients.pageSize && (
        <div className="cat-row">
          <button
            type="button"
            className="cat-btn cat-btn-sm"
            disabled={dynamicClients.page <= 1}
            onClick={() => setPage(dynamicClients.page - 1)}
          >
            上一页
          </button>
          <span>
            第 {dynamicClients.page} / {Math.ceil(dynamicClients.total / dynamicClients.pageSize)} 页
          </span>
          <button
            type="button"
            className="cat-btn cat-btn-sm"
            disabled={dynamicClients.page * dynamicClients.pageSize >= dynamicClients.total}
            onClick={() => setPage(dynamicClients.page + 1)}
          >
            下一页
          </button>
        </div>
      )}
    </div>
  );
}

export function McpPanel({ mcp, hidden = false, onMcpUpdated, onNotify }: McpPanelProps) {
  const [draft, setDraft] = useState<{
    config: CatalogMcpConfigDto;
    revision: string;
  } | null>(null);
  const [trustedProxyText, setTrustedProxyText] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [dynamicRefreshKey, setDynamicRefreshKey] = useState(0);
  const [statusUncertain, setStatusUncertain] = useState(false);
  const [revoking, setRevoking] = useState(false);
  const [guideTab, setGuideTab] = useState<GuideTab>('oauth');
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  // One-time plaintext token banners after create / rotate (retained per token until dismissed)
  const [issuedTokens, setIssuedTokens] = useState<IssuedTokenBanner[]>([]);

  // Create token inline form
  const [showCreateToken, setShowCreateToken] = useState(false);
  const [newTokenId, setNewTokenId] = useState('');
  const [newTokenHybrid, setNewTokenHybrid] = useState(false);
  const [newTokenImages, setNewTokenImages] = useState(false);
  const [newTokenDirectBearer, setNewTokenDirectBearer] = useState(false);
  const [newTokenMaxResults, setNewTokenMaxResults] = useState(20);
  const [newTokenMaxPage, setNewTokenMaxPage] = useState(20);
  const [newTokenQuotas, setNewTokenQuotas] = useState<CatalogMcpQuotaDto[]>(
    TOKEN_QUOTA_PRESETS[0].quotas,
  );
  const [creatingToken, setCreatingToken] = useState(false);

  // Edit / rotate / delete token states & two-step confirmation for destructive actions
  const [editingToken, setEditingToken] = useState<TokenEditDraft | null>(null);
  const [busyTokenIds, setBusyTokenIds] = useState<Set<string>>(() => new Set());
  const [pendingConfirm, setPendingConfirm] = useState<PendingConfirmation | null>(null);

  const refreshSeqRef = useRef(0);
  const pendingMutationsRef = useRef(0);
  const needsStatusRefreshRef = useRef(false);
  const mutationEpochRef = useRef(0);
  const copyTimerRef = useRef<number | null>(null);
  const issuedBannerRef = useRef<HTMLDivElement | null>(null);

  useEffect(
    () => () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    },
    [],
  );

  const latestIssuedPlaintext = issuedTokens.at(-1)?.plaintextToken;

  useEffect(() => {
    if (latestIssuedPlaintext) {
      issuedBannerRef.current?.scrollIntoView?.({ behavior: 'smooth', block: 'nearest' });
    }
  }, [latestIssuedPlaintext]);

  const recordIssuedToken = (entry: IssuedTokenBanner) => {
    setIssuedTokens((prev) => [
      ...prev.filter((item) => item.tokenId !== entry.tokenId),
      entry,
    ]);
  };

  const setTokenBusy = (tokenId: string, busy: boolean) => {
    setBusyTokenIds((prev) => {
      const next = new Set(prev);
      if (busy) next.add(tokenId);
      else next.delete(tokenId);
      return next;
    });
  };

  const effective = draft?.config ?? mcp.config;
  const staleDraft = draft !== null && draft.revision !== mcp.configRevision;
  const displayedProxies =
    trustedProxyText !== null ? trustedProxyText : effective.trustedProxyIps.join(', ');
  const dirty =
    draft !== null &&
    JSON.stringify(normalizeConfigForCompare(draft.config)) !==
      JSON.stringify(normalizeConfigForCompare(mcp.config));

  const endpointUrl = deriveEndpoint(effective, mcp.endpointUrl);
  const hasPendingMutation = saving || creatingToken || revoking || busyTokenIds.size > 0;
  const canUseActiveEndpoint = !hasPendingMutation && !statusUncertain;
  const activeEndpointUrl = canUseActiveEndpoint && mcp.active ? mcp.endpointUrl : null;
  const currentEditedToken = mcp.tokens.find((token) => token.id === editingToken?.id);
  const editingTokenBusy = editingToken !== null && busyTokenIds.has(editingToken.id);
  const staleTokenDraft = editingToken !== null &&
    editingToken.policyRevision !== currentEditedToken?.policyRevision;
  const currentBrowserHttpsOrigin =
    typeof window !== 'undefined' && window.location.protocol === 'https:'
      ? window.location.origin
      : null;

  const updateDraft = (updater: (curr: CatalogMcpConfigDto) => CatalogMcpConfigDto) => {
    setDraft((prev) => ({
      config: updater(prev?.config ?? mcp.config),
      revision: prev?.revision ?? mcp.configRevision,
    }));
  };

  const copyText = async (key: string, text: string, label: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedKey(key);
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
      copyTimerRef.current = window.setTimeout(() => {
        setCopiedKey((curr) => (curr === key ? null : curr));
        copyTimerRef.current = null;
      }, 1800);
      onNotify(`已复制${label}`);
    } catch {
      onNotify(`复制失败，请手动复制${label}`, 'error');
    }
  };

  const handleRefresh = async () => {
    if (pendingMutationsRef.current > 0) {
      return;
    }
    const seq = ++refreshSeqRef.current;
    const epochAtStart = mutationEpochRef.current;
    setRefreshing(true);
    try {
      const next = await getMcpStatus();
      if (
        seq === refreshSeqRef.current &&
        pendingMutationsRef.current === 0 &&
        epochAtStart === mutationEpochRef.current
      ) {
        needsStatusRefreshRef.current = false;
        setStatusUncertain(false);
        setDynamicRefreshKey((key) => key + 1);
        onMcpUpdated(next);
      }
    } catch (err) {
      onNotify(err instanceof Error ? err.message : String(err), 'error');
    } finally {
      if (seq === refreshSeqRef.current) setRefreshing(false);
    }
  };

  const beginMutation = () => {
    if (pendingMutationsRef.current > 0) {
      needsStatusRefreshRef.current = true;
      setStatusUncertain(true);
    }
    pendingMutationsRef.current += 1;
    mutationEpochRef.current += 1;
  };

  const applyMutationStatus = (next: CatalogMcpStatus) => {
    if (!needsStatusRefreshRef.current) onMcpUpdated(next);
  };

  const endMutation = () => {
    pendingMutationsRef.current -= 1;
    mutationEpochRef.current += 1;
    if (pendingMutationsRef.current === 0 && needsStatusRefreshRef.current) {
      void handleRefresh();
    }
  };

  const reportMutationError = (err: unknown) => {
    // A lost response or a server error can occur after the write has committed.
    if (!(err instanceof ApiError) || err.status === 408 || err.status === 412 || err.status >= 500) {
      needsStatusRefreshRef.current = true;
      setStatusUncertain(true);
    }
    onNotify(err instanceof Error ? err.message : String(err), 'error');
  };

  const handleSaveConfig = async () => {
    if (!draft || staleDraft) return;
    beginMutation();
    const savedDraft = draft;
    const savedProxyText = trustedProxyText;
    setSaving(true);
    try {
      const payload = normalizeConfigForCompare(savedDraft.config);
      const next = await updateMcpConfig(payload, savedDraft.revision);
      setDraft((curr) => {
        if (curr === savedDraft) return null;
        return curr && curr.revision === savedDraft.revision
          ? { ...curr, revision: next.configRevision }
          : curr;
      });
      setTrustedProxyText((curr) => (curr === savedProxyText ? null : curr));
      applyMutationStatus(next);
      onNotify(
        next.active
          ? 'MCP 配置已保存并立即热生效'
          : 'MCP 配置已保存至 catalog.toml',
      );
    } catch (err) {
      reportMutationError(err);
    } finally {
      endMutation();
      setSaving(false);
    }
  };

  const handleCreateToken = async () => {
    const id = newTokenId.trim();
    if (!id) {
      onNotify('请先输入专用 Token 标识（例如 self、gemini）', 'error');
      return;
    }
    beginMutation();
    setCreatingToken(true);
    try {
      const res = await createMcpToken({
        id,
        allowHybrid: newTokenHybrid,
        allowImages: newTokenImages,
        allowDirectBearer: newTokenDirectBearer,
        maxResults: newTokenMaxResults,
        maxPage: newTokenMaxPage,
        quotas: newTokenQuotas,
      });
      applyMutationStatus(res.status);
      const createdMeta = res.status.tokens.find((t) => t.id === res.tokenId);
      recordIssuedToken({
        tokenId: res.tokenId,
        plaintextToken: res.plaintextToken,
        rotated: false,
        tokenSha256Prefix: createdMeta?.tokenSha256Prefix,
      });
      setNewTokenId('');
      setNewTokenHybrid(false);
      setNewTokenImages(false);
      setNewTokenDirectBearer(false);
      setNewTokenMaxResults(20);
      setNewTokenMaxPage(20);
      setNewTokenQuotas(TOKEN_QUOTA_PRESETS[0].quotas);
      setShowCreateToken(false);
      onNotify(`已生成专用 Token「${res.tokenId}」并热生效`);
    } catch (err) {
      reportMutationError(err);
    } finally {
      endMutation();
      setCreatingToken(false);
    }
  };

  const handleSaveTokenEdit = async () => {
    if (!editingToken || staleTokenDraft || editingTokenBusy) return;
    beginMutation();
    const { id: targetId, policyRevision, ...policy } = editingToken;
    setTokenBusy(targetId, true);
    try {
      const next = await updateMcpToken(targetId, policy, policyRevision);
      applyMutationStatus(next);
      setEditingToken((curr) => (curr === editingToken ? null : curr));
      onNotify(`专用 Token「${targetId}」策略已更新并热生效`);
    } catch (err) {
      reportMutationError(err);
    } finally {
      endMutation();
      setTokenBusy(targetId, false);
    }
  };

  const handleRotateToken = async (tokenId: string, revision: string) => {
    beginMutation();
    setPendingConfirm(null);
    setTokenBusy(tokenId, true);
    try {
      const res = await rotateMcpToken(tokenId, revision);
      applyMutationStatus(res.status);
      const rotatedMeta = res.status.tokens.find((t) => t.id === res.tokenId);
      recordIssuedToken({
        tokenId: res.tokenId,
        plaintextToken: res.plaintextToken,
        rotated: true,
        tokenSha256Prefix: rotatedMeta?.tokenSha256Prefix,
      });
      onNotify(`已轮换「${tokenId}」密钥，旧会话已立即吊销`);
    } catch (err) {
      reportMutationError(err);
    } finally {
      endMutation();
      setTokenBusy(tokenId, false);
    }
  };

  const handleDeleteToken = async (tokenId: string, revision: string) => {
    beginMutation();
    setPendingConfirm(null);
    setTokenBusy(tokenId, true);
    try {
      const next = await deleteMcpToken(tokenId, revision);
      applyMutationStatus(next);
      setEditingToken((prev) => (prev?.id === tokenId ? null : prev));
      setIssuedTokens((prev) => prev.filter((item) => item.tokenId !== tokenId));
      onNotify(`已删除专用 Token「${tokenId}」并吊销对应会话`);
    } catch (err) {
      reportMutationError(err);
    } finally {
      endMutation();
      setTokenBusy(tokenId, false);
    }
  };

  const handleRevokeSessions = async (revokeDynamicClients: boolean) => {
    beginMutation();
    setPendingConfirm(null);
    setRevoking(true);
    try {
      const next = await revokeMcpSessions(revokeDynamicClients);
      applyMutationStatus(next);
      onNotify(
        revokeDynamicClients
          ? '已吊销全部活跃 MCP 会话并清空动态注册客户端'
          : '已吊销全部活跃 MCP 会话',
      );
    } catch (err) {
      reportMutationError(err);
    } finally {
      endMutation();
      setRevoking(false);
    }
  };

  const updateStaticClient = (
    index: number,
    updater: (curr: CatalogMcpClientDto) => CatalogMcpClientDto,
  ) => {
    updateDraft((curr) => ({
      ...curr,
      clients: curr.clients.map((item, idx) => (idx === index ? updater(item) : item)),
    }));
  };

  const addStaticClient = () => {
    updateDraft((curr) => ({
      ...curr,
      clients: [
        ...curr.clients,
        {
          id: nextStaticClientId(curr.clients),
          name: '',
          redirectUris: ['http://127.0.0.1/callback'],
        },
      ],
    }));
  };

  const removeStaticClient = (index: number) => {
    updateDraft((curr) => ({
      ...curr,
      clients: curr.clients.filter((_, idx) => idx !== index),
    }));
  };

  const currentIssuedToken = (issued: IssuedTokenBanner) =>
    mcp.tokens.find(
      (token) => token.id === issued.tokenId && token.tokenSha256Prefix === issued.tokenSha256Prefix,
    );
  const latestDirectBearerIssued = [...issuedTokens]
    .reverse()
    .find((item) => currentIssuedToken(item)?.allowDirectBearer);
  const canEmbedIssuedBearerToken = Boolean(
    latestDirectBearerIssued && activeEndpointUrl,
  );
  const bearerSampleToken =
    canEmbedIssuedBearerToken && latestDirectBearerIssued
      ? latestDirectBearerIssued.plaintextToken
      : '<替换为已启用静态直连的专用 Token>';
  const bearerJson = buildBearerJson(
    canEmbedIssuedBearerToken && activeEndpointUrl ? activeEndpointUrl : endpointUrl,
    bearerSampleToken,
  );
  const originHost = (() => {
    try {
      return new URL(endpointUrl).host;
    } catch {
      return 'catalog.example.com';
    }
  })();
  const proxySnippet = `# Caddy 示例（默认保留 Host 与 X-Forwarded-For，开箱即用）
${originHost} {
    encode gzip zstd
    reverse_proxy 127.0.0.1:8787
}

# Nginx 关键代理项（透传含端口的 $http_host 与真实客户端 IP，关闭缓冲/缓存）
location ~ ^/(mcp(/|$)|\\.well-known/) {
    proxy_pass http://127.0.0.1:8787;
    proxy_http_version 1.1;
    proxy_set_header Host $http_host;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_buffering off;
    proxy_cache off;
}`;

  const needsAuthWarning =
    effective.enabled && !effective.public.enabled && mcp.tokens.length === 0;
  const needsOriginWarning = effective.enabled && !effective.origin?.trim();
  const hasOAuthClients =
    effective.allowDynamicClientRegistration || effective.clients.length > 0;
  const hasDirectBearerTokens = mcp.tokens.some((t) => t.allowDirectBearer);
  const needsOAuthClientsForPublic =
    effective.enabled && effective.public.enabled && !hasOAuthClients;
  const needsAnyClientWarning =
    effective.enabled && !hasOAuthClients && !hasDirectBearerTokens;

  if (hidden) {
    return null;
  }

  return (
    <>
      <div className="cat-page-header">
        <div>
          <h2 className="cat-page-title">MCP 接入与 OAuth 授权</h2>
          <p className="cat-page-desc">
            为 AI 客户端提供只读工坊检索与看图工具。支持 OAuth 动态客户端注册（DCR，客户端只需填地址即可自动授权）与静态 Bearer 直连，保存即热生效。
          </p>
        </div>
        <div className="cat-row">
          <button
            type="button"
            className="cat-btn cat-btn-sm"
            onClick={() => void handleRefresh()}
            disabled={refreshing || hasPendingMutation}
          >
            <RefreshCw size={14} className={refreshing ? 'cat-spin' : undefined} />
            <span>刷新状态</span>
          </button>
          {(dirty || staleDraft) && (
            <button
              type="button"
              className="cat-btn cat-btn-sm"
              onClick={() => {
                setDraft(null);
                setTrustedProxyText(null);
              }}
              disabled={saving}
            >
              <RotateCcw size={14} />
              <span>放弃修改</span>
            </button>
          )}
          <button
            type="button"
            className="cat-btn cat-btn-primary"
            onClick={() => void handleSaveConfig()}
            disabled={!dirty || staleDraft || saving}
          >
            <Save size={14} />
            <span>{saving ? '保存中…' : '保存并热生效'}</span>
          </button>
        </div>
      </div>

      {staleDraft && (
        <div className="cat-banner" data-tone="warning" role="status">
          MCP 配置已变更。请放弃此草稿，再根据最新配置重新编辑。
        </div>
      )}

      {/* KPI Strip */}
      <div className="cat-kpi-grid">
        <div className="cat-kpi">
          <span className="cat-kpi-label">MCP 服务状态</span>
          <div className="cat-row" style={{ marginTop: 2 }}>
            <span
              className="cat-badge"
              data-tone={mcp.active ? 'success' : mcp.lastError ? 'danger' : 'warning'}
            >
              {mcp.active ? '运行中' : mcp.lastError ? '配置异常' : '未启用'}
            </span>
            {dirty && (
              <span className="cat-badge" data-tone="info">
                有未保存修改
              </span>
            )}
          </div>
        </div>
        <div className="cat-kpi">
          <span className="cat-kpi-label">客户端接入方式</span>
          <div className="cat-row" style={{ marginTop: 2 }}>
            <span
              className="cat-badge"
              data-tone={effective.allowDynamicClientRegistration ? 'success' : 'info'}
            >
              {effective.allowDynamicClientRegistration ? 'DCR 自动注册' : '静态白名单'}
            </span>
            <span style={{ fontSize: 12, color: 'var(--cat-text-muted)' }}>
              {mcp.config.clients.length} 静态 · {mcp.dynamicClientCount} 动态
            </span>
          </div>
        </div>
        <div className="cat-kpi">
          <span className="cat-kpi-label">活跃 OAuth 会话</span>
          <span className="cat-kpi-value cat-mono">
            {mcp.activePublicGrants + mcp.activeDedicatedGrants}
          </span>
          <span style={{ fontSize: 11.5, color: 'var(--cat-text-muted)' }}>
            Public {mcp.activePublicGrants} · 专用 {mcp.activeDedicatedGrants} · 待确认{' '}
            {mcp.pendingAuthorizations}
          </span>
        </div>
        <div className="cat-kpi">
          <span className="cat-kpi-label">专用 Token</span>
          <span className="cat-kpi-value cat-mono">{mcp.tokens.length}</span>
          <span style={{ fontSize: 11.5, color: 'var(--cat-text-muted)' }}>
            其中 {mcp.tokens.filter((t) => t.allowDirectBearer).length} 个支持静态 Bearer 直连
          </span>
        </div>
      </div>

      {mcp.lastError && (
        <div className="cat-banner" data-tone="error" role="alert">
          <ShieldAlert size={16} style={{ flexShrink: 0, marginTop: 2 }} />
          <div>
            <strong>MCP 当前未启动：</strong>
            {mcp.lastError}
          </div>
        </div>
      )}

      {(needsOriginWarning ||
        needsAuthWarning ||
        needsOAuthClientsForPublic ||
        needsAnyClientWarning) && (
        <div className="cat-banner" data-tone="warning">
          <ShieldAlert size={16} style={{ flexShrink: 0, marginTop: 2 }} />
          <div>
            {needsOriginWarning && (
              <div>请填写公开 HTTPS 源地址（例如 https://catalog.example.com），否则无法保存启用。</div>
            )}
            {needsAuthWarning && (
              <div>
                请至少开启「Public 公开授权」或在下方创建一个「专用 Token」，否则无人能接入 MCP。
              </div>
            )}
            {needsOAuthClientsForPublic && (
              <div>
                Public 公开授权需要开启 DCR 动态注册，或在下方至少登记一个静态 OAuth 客户端。
              </div>
            )}
            {needsAnyClientWarning && !needsOAuthClientsForPublic && (
              <div>
                当前已关闭 DCR 且无静态客户端或支持静态直连的专用 Token，客户端将无法接入。
              </div>
            )}
          </div>
        </div>
      )}

      {/* Quick Connect Guide Card */}
      <section className="cat-card">
        <div className="cat-card-header">
          <h3 className="cat-card-title">
            <Plug size={16} />
            <span>快速接入指南</span>
          </h3>
          <div className="cat-tabs" role="tablist" aria-label="客户端接入方式">
            <button
              type="button"
              role="tab"
              aria-selected={guideTab === 'oauth'}
              className="cat-tab"
              data-active={guideTab === 'oauth' ? 'true' : 'false'}
              onClick={() => setGuideTab('oauth')}
            >
              OAuth 授权（推荐）
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={guideTab === 'bearer'}
              className="cat-tab"
              data-active={guideTab === 'bearer' ? 'true' : 'false'}
              onClick={() => setGuideTab('bearer')}
            >
              静态 Bearer 直连
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={guideTab === 'proxy'}
              className="cat-tab"
              data-active={guideTab === 'proxy' ? 'true' : 'false'}
              onClick={() => setGuideTab('proxy')}
            >
              反代配置参考
            </button>
          </div>
        </div>

        <div className="cat-row" style={{ justifyContent: 'space-between' }}>
          <div style={{ display: 'flex', flexDirection: 'column', gap: 2 }}>
            <span className="cat-label">MCP 端点地址（填入客户端的 Server URL）</span>
            <code className="cat-mono" style={{ fontSize: 13.5 }}>
              {endpointUrl}
            </code>
          </div>
          <button
            type="button"
            className="cat-btn cat-btn-sm"
            onClick={() => void copyText('endpoint', endpointUrl, 'MCP 端点地址')}
          >
            {copiedKey === 'endpoint' ? <Check size={13} /> : <Copy size={13} />}
            <span>复制端点地址</span>
          </button>
        </div>

        {guideTab === 'oauth' && (
          <div className="cat-subcard">
            {effective.allowDynamicClientRegistration ? (
              <>
                <div style={{ fontWeight: 600 }}>
                  已开启 OAuth 动态注册（DCR）—— Gemini / Claude / Cursor / VS Code 零配置直连
                </div>
                <ol style={{ margin: 0, paddingLeft: 18, color: 'var(--cat-text-muted)', fontSize: 13 }}>
                  <li>
                    在客户端添加远程 MCP，服务器地址填入 <code className="cat-mono">{endpointUrl}</code>
                  </li>
                  <li>
                    <strong>OAuth Client ID 与 Client Secret 全部留空</strong>（客户端会自动向服务端注册，不会出现回调不匹配）
                  </li>
                  <li>
                    浏览器弹出授权页后，点击「以 Public 身份授权」或输入下方生成的「专用 Token」即可完成连接
                  </li>
                </ol>
              </>
            ) : (
              <>
                <div style={{ fontWeight: 600 }}>
                  当前为静态客户端白名单模式（已关闭 DCR）
                </div>
                <ol style={{ margin: 0, paddingLeft: 18, color: 'var(--cat-text-muted)', fontSize: 13 }}>
                  <li>
                    客户端填写地址 <code className="cat-mono">{endpointUrl}</code>
                  </li>
                  <li>
                    <strong>OAuth Client ID</strong> 填写下方已登记的客户端 ID；<strong>Client Secret 留空</strong>（PKCE 公开客户端无密钥）
                  </li>
                  <li>确保客户端回调地址已列入对应客户端的回调白名单</li>
                </ol>
              </>
            )}
          </div>
        )}

        {guideTab === 'bearer' && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            <div style={{ fontSize: 12.5, color: 'var(--cat-text-muted)' }}>
              适合自用、CLI 工具或不支持 OAuth 弹窗的客户端：在下方创建一个勾选了「允许静态 Bearer 直连」的专用 Token，填入以下配置即可（重启服务端也无需重新授权）。
            </div>
            <pre className="cat-code-block cat-mono">{bearerJson}</pre>
            <div className="cat-row">
              <button
                type="button"
                className="cat-btn cat-btn-sm"
                onClick={() => void copyText('bearer-json', bearerJson, 'Bearer JSON 配置')}
              >
                {copiedKey === 'bearer-json' ? <Check size={13} /> : <Copy size={13} />}
                <span>复制 JSON</span>
              </button>
            </div>
          </div>
        )}

        {guideTab === 'proxy' && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            <pre className="cat-code-block cat-mono">{proxySnippet}</pre>
            <div className="cat-row">
              <button
                type="button"
                className="cat-btn cat-btn-sm"
                onClick={() => void copyText('proxy-snippet', proxySnippet, '反代配置参考')}
              >
                {copiedKey === 'proxy-snippet' ? <Check size={13} /> : <Copy size={13} />}
                <span>复制反代示例</span>
              </button>
            </div>
          </div>
        )}
      </section>

      {/* Main Config Grid */}
      <div className="cat-grid-2">
        {/* Basic & Security Config */}
        <section className="cat-card">
          <div className="cat-card-header">
            <h3 className="cat-card-title">
              <ShieldCheck size={16} />
              <span>基础与安全设置</span>
            </h3>
          </div>

          <div className="cat-toggle-row">
            <div>
              <div style={{ fontWeight: 560 }}>启用 MCP 服务</div>
              <div style={{ fontSize: 12, color: 'var(--cat-text-muted)' }}>
                对外开放 <code className="cat-mono">/mcp</code> 与 OAuth 授权入口
              </div>
            </div>
            <input
              aria-label="启用 MCP 服务"
              type="checkbox"
              checked={effective.enabled}
              onChange={(e) => updateDraft((curr) => ({ ...curr, enabled: e.target.checked }))}
            />
          </div>

          <div className="cat-field">
            <div className="cat-row" style={{ justifyContent: 'space-between' }}>
              <label className="cat-label" htmlFor="mcp-origin-input">
                公开 HTTPS 源地址（必填，不含路径）
              </label>
              {currentBrowserHttpsOrigin && effective.origin !== currentBrowserHttpsOrigin && (
                <button
                  type="button"
                  className="cat-btn cat-btn-sm"
                  onClick={() =>
                    updateDraft((curr) => ({ ...curr, origin: currentBrowserHttpsOrigin }))
                  }
                >
                  使用当前域名
                </button>
              )}
            </div>
            <input
              id="mcp-origin-input"
              type="url"
              className="cat-input cat-mono"
              placeholder="https://catalog.example.com"
              value={effective.origin ?? ''}
              onChange={(e) =>
                updateDraft((curr) => ({
                  ...curr,
                  origin: e.target.value,
                }))
              }
            />
          </div>

          <div className="cat-field">
            <label className="cat-label" htmlFor="mcp-server-name-input">
              MCP 服务显示名称（可选）
            </label>
            <input
              id="mcp-server-name-input"
              type="text"
              className="cat-input"
              placeholder="Left4Addons Catalog"
              maxLength={80}
              value={effective.serverName ?? ''}
              onChange={(e) =>
                updateDraft((curr) => ({
                  ...curr,
                  serverName: e.target.value,
                }))
              }
            />
            <span style={{ fontSize: 11.5, color: 'var(--cat-text-muted)' }}>
              显示在 OAuth 授权页顶部品牌栏以及 MCP 握手信息标题中。
            </span>
          </div>

          <div className="cat-toggle-row">
            <div>
              <div style={{ fontWeight: 560 }}>允许 OAuth 动态客户端注册（DCR）</div>
              <div style={{ fontSize: 12, color: 'var(--cat-text-muted)' }}>
                推荐开启：兼容 Gemini、Claude、Cursor 等自动生成随机回调地址的客户端（带 IP 频控与池上限）。
              </div>
            </div>
            <input
              aria-label="允许 OAuth 动态客户端注册"
              type="checkbox"
              checked={effective.allowDynamicClientRegistration}
              onChange={(e) =>
                updateDraft((curr) => ({
                  ...curr,
                  allowDynamicClientRegistration: e.target.checked,
                }))
              }
            />
          </div>

          <div className="cat-field">
            <div className="cat-row" style={{ justifyContent: 'space-between' }}>
              <label className="cat-label" htmlFor="mcp-trusted-proxies">
                受信任反代 IP（逗号或换行分隔）
              </label>
              {!effective.trustedProxyIps.includes('127.0.0.1') && (
                <button
                  type="button"
                  className="cat-btn cat-btn-sm"
                  onClick={() => {
                    const nextIps = [...effective.trustedProxyIps, '127.0.0.1'];
                    setTrustedProxyText(nextIps.join(', '));
                    updateDraft((curr) => ({ ...curr, trustedProxyIps: nextIps }));
                  }}
                >
                  填入 127.0.0.1
                </button>
              )}
            </div>
            <input
              id="mcp-trusted-proxies"
              type="text"
              className="cat-input cat-mono"
              placeholder="127.0.0.1"
              value={displayedProxies}
              onChange={(e) => {
                const raw = e.target.value;
                setTrustedProxyText(raw);
                updateDraft((curr) => ({ ...curr, trustedProxyIps: parseListInput(raw) }));
              }}
            />
            <span style={{ fontSize: 11.5, color: 'var(--cat-text-muted)' }}>
              反代（Caddy/Nginx）与 Catalog 同机部署时填 <code className="cat-mono">127.0.0.1</code>，用于准确统计来源 IP 限流。
            </span>
          </div>

          <div className="cat-field">
            <label className="cat-label" htmlFor="mcp-image-limit">
              单张预览图大小上限（字节）
            </label>
            <BoundedIntInput
              id="mcp-image-limit"
              min={1}
              max={16 * 1024 * 1024}
              value={effective.imageMaxBytes}
              onChange={(imageMaxBytes) => updateDraft((curr) => ({ ...curr, imageMaxBytes }))}
            />
            <span style={{ fontSize: 11.5, color: 'var(--cat-text-muted)' }}>
              最大 16,777,216 字节（16 MiB）
            </span>
          </div>
        </section>

        {/* Public Access Policy */}
        <section className="cat-card">
          <div className="cat-card-header">
            <h3 className="cat-card-title">
              <Globe size={16} />
              <span>Public 公开只读授权</span>
            </h3>
          </div>

          <div className="cat-toggle-row">
            <div>
              <div style={{ fontWeight: 560 }}>允许访客免密获取 Public 授权</div>
              <div style={{ fontSize: 12, color: 'var(--cat-text-muted)' }}>
                访客在 OAuth 授权页点击确认即可检索公开目录，不可调用看图工具。
              </div>
            </div>
            <input
              aria-label="允许访客免密获取 Public 授权"
              type="checkbox"
              checked={effective.public.enabled}
              onChange={(e) =>
                updateDraft((curr) => ({
                  ...curr,
                  public: { ...curr.public, enabled: e.target.checked },
                }))
              }
            />
          </div>

          <div className="cat-toggle-row">
            <div>
              <div style={{ fontWeight: 560 }}>Public 允许 Steam 实时混合检索</div>
              <div style={{ fontSize: 12, color: 'var(--cat-text-muted)' }}>
                默认关闭（仅查本地 SQLite 公开缓存），公网开放时建议保持关闭以保护 Steam 限额。
              </div>
            </div>
            <input
              aria-label="Public 允许 Steam 实时混合检索"
              type="checkbox"
              checked={effective.public.allowHybrid}
              onChange={(e) =>
                updateDraft((curr) => ({
                  ...curr,
                  public: { ...curr.public, allowHybrid: e.target.checked },
                }))
              }
            />
          </div>

          <div className="cat-row">
            <div className="cat-field">
              <label className="cat-label" htmlFor="mcp-public-max-results">
                单页最多条数 (1–100)
              </label>
              <BoundedIntInput
                id="mcp-public-max-results"
                min={1}
                max={100}
                value={effective.public.maxResults}
                onChange={(val) =>
                  updateDraft((curr) => ({
                    ...curr,
                    public: { ...curr.public, maxResults: val },
                  }))
                }
              />
            </div>
            <div className="cat-field">
              <label className="cat-label" htmlFor="mcp-public-max-page">
                最大翻页页码
              </label>
              <BoundedIntInput
                id="mcp-public-max-page"
                min={1}
                max={10000}
                value={effective.public.maxPage}
                onChange={(val) =>
                  updateDraft((curr) => ({
                    ...curr,
                    public: { ...curr.public, maxPage: val },
                  }))
                }
              />
            </div>
          </div>

          <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
            <span className="cat-label">滚动限流窗口预设</span>
            <div className="cat-row">
              {PUBLIC_QUOTA_PRESETS.map((preset) => (
                <button
                  key={preset.label}
                  type="button"
                  className="cat-btn cat-btn-sm"
                  onClick={() =>
                    updateDraft((curr) => ({
                      ...curr,
                      public: { ...curr.public, quotas: preset.quotas.map((q) => ({ ...q })) },
                    }))
                  }
                >
                  {preset.label}
                </button>
              ))}
            </div>
            {effective.public.quotas.map((quota, idx) => (
              <div className="cat-row" key={`public-quota-${idx}`}>
                <BoundedIntInput
                  ariaLabel={`Public 窗口 ${idx + 1} 秒数`}
                  min={1}
                  max={86400}
                  style={{ width: 110 }}
                  value={quota.windowSecs}
                  onChange={(secs) =>
                    updateDraft((curr) => ({
                      ...curr,
                      public: {
                        ...curr.public,
                        quotas: curr.public.quotas.map((q, i) =>
                          i === idx ? { ...q, windowSecs: secs } : q,
                        ),
                      },
                    }))
                  }
                />
                <span style={{ fontSize: 12.5, color: 'var(--cat-text-muted)' }}>秒内最多</span>
                <BoundedIntInput
                  ariaLabel={`Public 窗口 ${idx + 1} 次数`}
                  min={1}
                  max={100000}
                  style={{ width: 100 }}
                  value={quota.limit}
                  onChange={(limit) =>
                    updateDraft((curr) => ({
                      ...curr,
                      public: {
                        ...curr.public,
                        quotas: curr.public.quotas.map((q, i) =>
                          i === idx ? { ...q, limit } : q,
                        ),
                      },
                    }))
                  }
                />
                <span style={{ fontSize: 12.5, color: 'var(--cat-text-muted)' }}>次</span>
                {effective.public.quotas.length > 1 && (
                  <button
                    type="button"
                    className="cat-btn cat-btn-sm"
                    onClick={() =>
                      updateDraft((curr) => ({
                        ...curr,
                        public: {
                          ...curr.public,
                          quotas: curr.public.quotas.filter((_, i) => i !== idx),
                        },
                      }))
                    }
                  >
                    <Trash2 size={13} />
                  </button>
                )}
              </div>
            ))}
            <div>
              <button
                type="button"
                className="cat-btn cat-btn-sm"
                onClick={() =>
                  updateDraft((curr) => {
                    const maxWin = Math.max(
                      60,
                      ...curr.public.quotas.map((q) => q.windowSecs),
                    );
                    return {
                      ...curr,
                      public: {
                        ...curr.public,
                        quotas: [
                          ...curr.public.quotas,
                          { windowSecs: maxWin * 2, limit: 100 },
                        ],
                      },
                    };
                  })
                }
              >
                <Plus size={13} />
                <span>添加限流窗口</span>
              </button>
            </div>
          </div>
        </section>
      </div>

      {/* AI Instructions & ToolSpec Customization Card */}
      <section className="cat-card">
        <div className="cat-card-header">
          <div>
            <h3 className="cat-card-title">
              <SlidersHorizontal size={16} />
              <span>AI 引导与 ToolSpec 自定义</span>
            </h3>
            <div style={{ fontSize: 12, color: 'var(--cat-text-muted)', marginTop: 2 }}>
              自定义 MCP 全局使用指引（<code className="cat-mono">instructions</code>）与工具描述，指导 AI 推荐模组时先构思具体关键词/合集再核验，避开老图分包刷屏与工坊烂标签。留空自动使用内置默认文案；保存后立即热生效（部分客户端需新建对话或刷新连接器）。
            </div>
          </div>
        </div>

        <div className="cat-field">
          <div className="cat-row" style={{ justifyContent: 'space-between' }}>
            <div className="cat-row" style={{ gap: 8 }}>
              <label className="cat-label" htmlFor="mcp-instructions-input">
                全局使用指引（MCP instructions，最多 4000 字符）
              </label>
              <span
                className="cat-badge"
                data-tone={effective.instructions?.trim() ? 'info' : undefined}
              >
                {effective.instructions?.trim() ? '已自定义' : '使用内置默认'}
              </span>
            </div>
            <div className="cat-row" style={{ gap: 6 }}>
              {mcp.defaultInstructions && (
                <button
                  type="button"
                  className="cat-btn cat-btn-sm"
                  onClick={() =>
                    updateDraft((curr) => ({
                      ...curr,
                      instructions: mcp.defaultInstructions,
                    }))
                  }
                >
                  填入默认模板以微调
                </button>
              )}
              {effective.instructions?.trim() && (
                <button
                  type="button"
                  className="cat-btn cat-btn-sm"
                  onClick={() =>
                    updateDraft((curr) => ({
                      ...curr,
                      instructions: undefined,
                    }))
                  }
                >
                  <RotateCcw size={12} />
                  <span>恢复默认</span>
                </button>
              )}
            </div>
          </div>
          <textarea
            id="mcp-instructions-input"
            className="cat-textarea"
            style={{ minHeight: 132 }}
            maxLength={4000}
            placeholder="留空使用内置 L4D2 最佳实践指引（禁止空搜照搬热门榜第 1 页、合并多卷分包、警惕乱打标签等）。也可点击「填入默认模板以微调」后补充你的个人偏好。"
            value={effective.instructions ?? ''}
            onChange={(e) =>
              updateDraft((curr) => ({
                ...curr,
                instructions: e.target.value,
              }))
            }
          />
          <span style={{ fontSize: 11.5, color: 'var(--cat-text-dim)' }} className="cat-mono">
            {(effective.instructions ?? '').length} / 4000
          </span>
        </div>

        <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          {(
            [
              {
                key: 'catalogSearch',
                toolName: 'catalog_search',
                label: 'catalog_search 描述（搜索与核验工具）',
                defaultText: mcp.defaultToolDescriptions?.catalogSearch,
              },
              {
                key: 'catalogGetItem',
                toolName: 'catalog_get_item',
                label: 'catalog_get_item 描述（条目与合集详情工具）',
                defaultText: mcp.defaultToolDescriptions?.catalogGetItem,
              },
              {
                key: 'catalogGetImage',
                toolName: 'catalog_get_image',
                label: 'catalog_get_image 描述（预览图读取工具）',
                defaultText: mcp.defaultToolDescriptions?.catalogGetImage,
              },
            ] as const
          ).map((item) => {
            const currentVal = effective.toolDescriptions?.[item.key] ?? '';
            const isCustom = Boolean(currentVal.trim());
            return (
              <div className="cat-subcard" key={item.key}>
                <div className="cat-row" style={{ justifyContent: 'space-between' }}>
                  <div className="cat-row" style={{ gap: 8 }}>
                    <label className="cat-label" htmlFor={`mcp-tool-desc-${item.toolName}`}>
                      {item.label}
                    </label>
                    <span className="cat-badge" data-tone={isCustom ? 'info' : undefined}>
                      {isCustom ? '已自定义' : '内置默认'}
                    </span>
                  </div>
                  <div className="cat-row" style={{ gap: 6 }}>
                    {item.defaultText && (
                      <button
                        type="button"
                        className="cat-btn cat-btn-sm"
                        onClick={() =>
                          updateDraft((curr) => ({
                            ...curr,
                            toolDescriptions: {
                              ...(curr.toolDescriptions ?? {}),
                              [item.key]: item.defaultText,
                            },
                          }))
                        }
                      >
                        填入默认模板
                      </button>
                    )}
                    {isCustom && (
                      <button
                        type="button"
                        className="cat-btn cat-btn-sm"
                        onClick={() =>
                          updateDraft((curr) => ({
                            ...curr,
                            toolDescriptions: {
                              ...(curr.toolDescriptions ?? {}),
                              [item.key]: undefined,
                            },
                          }))
                        }
                      >
                        <RotateCcw size={12} />
                        <span>恢复默认</span>
                      </button>
                    )}
                  </div>
                </div>
                <textarea
                  id={`mcp-tool-desc-${item.toolName}`}
                  className="cat-textarea"
                  style={{ minHeight: 74 }}
                  maxLength={2000}
                  placeholder={item.defaultText || '留空使用内置默认工具描述'}
                  value={currentVal}
                  onChange={(e) =>
                    updateDraft((curr) => ({
                      ...curr,
                      toolDescriptions: {
                        ...(curr.toolDescriptions ?? {}),
                        [item.key]: e.target.value,
                      },
                    }))
                  }
                />
                <span style={{ fontSize: 11.5, color: 'var(--cat-text-dim)' }} className="cat-mono">
                  {currentVal.length} / 2000
                </span>
              </div>
            );
          })}
        </div>
      </section>

      {/* Dedicated Tokens Card */}
      <section className="cat-card" aria-label="专用 Token 管理">
        <div className="cat-card-header">
          <div>
            <h3 className="cat-card-title">
              <KeyRound size={16} />
              <span>专用 Token 管理</span>
            </h3>
            <div style={{ fontSize: 12, color: 'var(--cat-text-muted)', marginTop: 2 }}>
              服务端仅保存 SHA-256 摘要，点击即可自动生成高熵 Token 并立即热生效，告别手敲 openssl / sha256sum。
            </div>
          </div>
          <button
            type="button"
            className="cat-btn cat-btn-primary cat-btn-sm"
            onClick={() => setShowCreateToken((v) => !v)}
          >
            <Plus size={14} />
            <span>{showCreateToken ? '收起表单' : '新建专用 Token'}</span>
          </button>
        </div>

        {/* One-time Plaintext Token Banners — retained per token until explicitly dismissed */}
        {issuedTokens.map((issued, idx) => {
          const currentToken = currentIssuedToken(issued);
          const plainCopyKey = `issued-plain:${issued.tokenId}`;
          const jsonCopyKey = `issued-json:${issued.tokenId}`;
          return (
            <div
              key={issued.tokenId}
              ref={idx === issuedTokens.length - 1 ? issuedBannerRef : undefined}
              className="cat-banner"
              data-tone="success"
              role="status"
            >
              <KeyRound size={18} style={{ flexShrink: 0, marginTop: 2 }} />
              <div style={{ flex: 1, display: 'flex', flexDirection: 'column', gap: 8 }}>
                <div className="cat-row" style={{ justifyContent: 'space-between' }}>
                  <strong>
                    专用 Token「{issued.tokenId}」已{issued.rotated ? '轮换' : '生成'}
                    （明文仅展示这一次）
                  </strong>
                  <button
                    type="button"
                    className="cat-btn cat-btn-sm"
                    onClick={() =>
                      setIssuedTokens((prev) =>
                        prev.filter((item) => item.tokenId !== issued.tokenId),
                      )
                    }
                  >
                    关闭提示
                  </button>
                </div>
                <pre className="cat-code-block cat-mono" data-testid="issued-mcp-token">
                  {issued.plaintextToken}
                </pre>
                <div className="cat-row">
                  <button
                    type="button"
                    className="cat-btn cat-btn-sm cat-btn-primary"
                    disabled={!canUseActiveEndpoint || !currentToken}
                    onClick={() =>
                      void copyText(plainCopyKey, issued.plaintextToken, '明文 Token')
                    }
                  >
                    {copiedKey === plainCopyKey ? <Check size={13} /> : <Copy size={13} />}
                    <span>复制明文 Token</span>
                  </button>
                  {currentToken?.allowDirectBearer ? (
                    activeEndpointUrl ? (
                      <button
                        type="button"
                        className="cat-btn cat-btn-sm"
                        onClick={() =>
                          void copyText(
                            jsonCopyKey,
                            buildBearerJson(activeEndpointUrl, issued.plaintextToken),
                            'Bearer 直连 JSON',
                          )
                        }
                      >
                        {copiedKey === jsonCopyKey ? <Check size={13} /> : <Copy size={13} />}
                        <span>复制 Bearer 直连 JSON</span>
                      </button>
                    ) : (
                      <span style={{ fontSize: 12, color: 'var(--cat-text-muted)' }}>
                        {canUseActiveEndpoint
                          ? '请先复制保存明文 Token，待启用 MCP 服务并保存源地址后再生成直连 JSON。'
                          : '正在确认当前连接设置。'}
                      </span>
                    )
                  ) : (
                    <span style={{ fontSize: 12, color: 'var(--cat-text-muted)' }}>
                      {currentToken
                        ? '该 Token 当前仅用于 OAuth 授权页输入。可在「编辑策略」中启用静态 Bearer 直连。'
                        : canUseActiveEndpoint
                          ? '当前服务状态中没有匹配的密钥。'
                          : '正在确认当前密钥状态。'}
                    </span>
                  )}
                </div>
              </div>
            </div>
          );
        })}

        {showCreateToken && (
          <div className="cat-subcard">
            <div style={{ fontWeight: 600 }}>签发新专用 Token（生成后立即生效）</div>
            <div className="cat-row">
              <div className="cat-field">
                <label className="cat-label" htmlFor="mcp-new-token-id">
                  Token 标识名（如 self、gemini-me、team）
                </label>
                <input
                  id="mcp-new-token-id"
                  type="text"
                  className="cat-input cat-mono"
                  placeholder="self"
                  value={newTokenId}
                  onChange={(e) => setNewTokenId(e.target.value)}
                />
              </div>
              <div className="cat-field" style={{ maxWidth: 160 }}>
                <label className="cat-label" htmlFor="mcp-new-token-results">
                  单页最多条数
                </label>
                <BoundedIntInput
                  id="mcp-new-token-results"
                  min={1}
                  max={100}
                  value={newTokenMaxResults}
                  onChange={setNewTokenMaxResults}
                />
              </div>
              <div className="cat-field" style={{ maxWidth: 140 }}>
                <label className="cat-label" htmlFor="mcp-new-token-page">
                  最大页码
                </label>
                <BoundedIntInput
                  id="mcp-new-token-page"
                  min={1}
                  max={10000}
                  value={newTokenMaxPage}
                  onChange={setNewTokenMaxPage}
                />
              </div>
            </div>

            <div className="cat-row" style={{ gap: 18 }}>
              <label className="cat-checkbox-row">
                <input
                  type="checkbox"
                  checked={newTokenHybrid}
                  onChange={(e) => setNewTokenHybrid(e.target.checked)}
                />
                <span>允许 Steam 混合检索</span>
              </label>
              <label className="cat-checkbox-row">
                <input
                  type="checkbox"
                  checked={newTokenImages}
                  onChange={(e) => setNewTokenImages(e.target.checked)}
                />
                <span>允许读取预览图</span>
              </label>
              <label className="cat-checkbox-row">
                <input
                  type="checkbox"
                  checked={newTokenDirectBearer}
                  onChange={(e) => setNewTokenDirectBearer(e.target.checked)}
                />
                <span>允许静态 Bearer 直连（无需 OAuth 弹窗）</span>
              </label>
            </div>

            <div className="cat-row">
              <span className="cat-label">配额档位：</span>
              {TOKEN_QUOTA_PRESETS.map((preset) => (
                <button
                  key={preset.label}
                  type="button"
                  className="cat-btn cat-btn-sm"
                  onClick={() => setNewTokenQuotas(preset.quotas.map((q) => ({ ...q })))}
                >
                  {preset.label}
                </button>
              ))}
              <span style={{ fontSize: 12, color: 'var(--cat-text-muted)' }}>
                当前：{formatQuotasSummary(newTokenQuotas)}
              </span>
            </div>

            <div className="cat-row">
              <button
                type="button"
                className="cat-btn cat-btn-primary cat-btn-sm"
                onClick={() => void handleCreateToken()}
                disabled={creatingToken}
              >
                <KeyRound size={13} />
                <span>{creatingToken ? '正在签发…' : '生成并保存 Token'}</span>
              </button>
              <button
                type="button"
                className="cat-btn cat-btn-sm"
                onClick={() => setShowCreateToken(false)}
                disabled={creatingToken}
              >
                取消
              </button>
            </div>
          </div>
        )}

        {mcp.tokens.length === 0 ? (
          <div style={{ fontSize: 13, color: 'var(--cat-text-muted)', padding: '6px 0' }}>
            尚未创建任何专用 Token。如需看图权限、更高配额或静态 Bearer 直连，请点击右上角「新建专用 Token」。
          </div>
        ) : (
          <div className="cat-table-wrap">
            <table className="cat-table">
              <thead>
                <tr>
                  <th>标识与指纹</th>
                  <th>已启用能力</th>
                  <th>配额与分页</th>
                  <th>活跃会话</th>
                  <th>操作</th>
                </tr>
              </thead>
              <tbody>
                {mcp.tokens.map((token: CatalogMcpTokenDto) => {
                  const busy = busyTokenIds.has(token.id);
                  const isEditing = editingToken?.id === token.id;
                  const confirmation = pendingConfirm && 'tokenId' in pendingConfirm &&
                    pendingConfirm.tokenId === token.id ? pendingConfirm : null;
                  return (
                    <tr key={token.id}>
                      <td>
                        <div style={{ fontWeight: 600 }} className="cat-mono">
                          {token.id}
                        </div>
                        <div style={{ fontSize: 11.5, color: 'var(--cat-text-dim)' }} className="cat-mono">
                          sha256:{token.tokenSha256Prefix}…
                        </div>
                      </td>
                      <td>
                        <div className="cat-row" style={{ gap: 6 }}>
                          {token.allowHybrid && (
                            <span className="cat-badge" data-tone="info">
                              Steam 混合
                            </span>
                          )}
                          {token.allowImages && (
                            <span className="cat-badge" data-tone="success">
                              预览图
                            </span>
                          )}
                          {token.allowDirectBearer && (
                            <span className="cat-badge" data-tone="warning">
                              Bearer 直连
                            </span>
                          )}
                          {!token.allowHybrid && !token.allowImages && !token.allowDirectBearer && (
                            <span className="cat-badge">基础只读</span>
                          )}
                        </div>
                      </td>
                      <td>
                        <div style={{ fontSize: 12.5 }}>{formatQuotasSummary(token.quotas)}</div>
                        <div style={{ fontSize: 11.5, color: 'var(--cat-text-muted)' }}>
                          每页 {token.maxResults} 条 · 最多 {token.maxPage} 页
                        </div>
                      </td>
                      <td className="cat-mono">{token.activeGrants}</td>
                      <td>
                        <div className="cat-row" style={{ gap: 6 }}>
                          <button
                            type="button"
                            className="cat-btn cat-btn-sm"
                            disabled={busy}
                            onClick={() =>
                              setEditingToken(
                                isEditing
                                  ? null
                                  : {
                                      id: token.id,
                                      policyRevision: token.policyRevision,
                                      allowHybrid: token.allowHybrid,
                                      allowImages: token.allowImages,
                                      allowDirectBearer: token.allowDirectBearer,
                                      maxResults: token.maxResults,
                                      maxPage: token.maxPage,
                                      quotas: token.quotas.map((q) => ({ ...q })),
                                    },
                              )
                            }
                          >
                            {isEditing ? '收起' : '编辑策略'}
                          </button>
                          {confirmation?.action === 'rotate' ? (
                            <>
                              <button
                                type="button"
                                className="cat-btn cat-btn-sm cat-btn-primary"
                                disabled={busy}
                                onClick={() => void handleRotateToken(token.id, confirmation.revision)}
                              >
                                确认轮换
                              </button>
                              <button
                                type="button"
                                className="cat-btn cat-btn-sm"
                                disabled={busy}
                                onClick={() => setPendingConfirm(null)}
                              >
                                取消
                              </button>
                            </>
                          ) : (
                            <button
                              type="button"
                              className="cat-btn cat-btn-sm"
                              disabled={busy}
                              onClick={() =>
                                setPendingConfirm({
                                  action: 'rotate',
                                  tokenId: token.id,
                                  revision: token.policyRevision,
                                })
                              }
                            >
                              <RefreshCw size={12} />
                              <span>轮换密钥</span>
                            </button>
                          )}
                          {confirmation?.action === 'delete' ? (
                            <>
                              <button
                                type="button"
                                className="cat-btn cat-btn-sm cat-btn-danger"
                                disabled={busy}
                                onClick={() => void handleDeleteToken(token.id, confirmation.revision)}
                              >
                                确认删除
                              </button>
                              <button
                                type="button"
                                className="cat-btn cat-btn-sm"
                                disabled={busy}
                                onClick={() => setPendingConfirm(null)}
                              >
                                取消
                              </button>
                            </>
                          ) : (
                            <button
                              type="button"
                              className="cat-btn cat-btn-sm cat-btn-danger"
                              disabled={busy}
                              onClick={() =>
                                setPendingConfirm({
                                  action: 'delete',
                                  tokenId: token.id,
                                  revision: token.policyRevision,
                                })
                              }
                            >
                              <Trash2 size={12} />
                              <span>删除</span>
                            </button>
                          )}
                        </div>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}

        {editingToken && (
          <fieldset
            className="cat-subcard"
            aria-labelledby="mcp-edit-token-heading"
            disabled={editingTokenBusy}
            style={{ margin: 0, minWidth: 0 }}
          >
            <div id="mcp-edit-token-heading" style={{ fontWeight: 600 }}>
              编辑专用 Token「<span className="cat-mono">{editingToken.id}</span>」策略（不影响现有密钥）
            </div>
            {staleTokenDraft && (
              <div className="cat-banner" data-tone="warning" role="status">
                此 Token 已变更。请关闭策略编辑，再打开最新策略。
              </div>
            )}
            <div className="cat-row" style={{ gap: 18 }}>
              <label className="cat-checkbox-row">
                <input
                  type="checkbox"
                  checked={editingToken.allowHybrid}
                  onChange={(e) =>
                    setEditingToken({ ...editingToken, allowHybrid: e.target.checked })
                  }
                />
                <span>允许 Steam 混合检索</span>
              </label>
              <label className="cat-checkbox-row">
                <input
                  type="checkbox"
                  checked={editingToken.allowImages}
                  onChange={(e) =>
                    setEditingToken({ ...editingToken, allowImages: e.target.checked })
                  }
                />
                <span>允许读取预览图</span>
              </label>
              <label className="cat-checkbox-row">
                <input
                  type="checkbox"
                  checked={editingToken.allowDirectBearer}
                  onChange={(e) =>
                    setEditingToken({ ...editingToken, allowDirectBearer: e.target.checked })
                  }
                />
                <span>允许静态 Bearer 直连</span>
              </label>
            </div>
            <div className="cat-row">
              <div className="cat-field" style={{ maxWidth: 160 }}>
                <label className="cat-label" htmlFor="mcp-edit-token-results">
                  单页最多条数
                </label>
                <BoundedIntInput
                  id="mcp-edit-token-results"
                  min={1}
                  max={100}
                  value={editingToken.maxResults}
                  onChange={(maxResults) => setEditingToken({ ...editingToken, maxResults })}
                />
              </div>
              <div className="cat-field" style={{ maxWidth: 140 }}>
                <label className="cat-label" htmlFor="mcp-edit-token-page">
                  最大页码
                </label>
                <BoundedIntInput
                  id="mcp-edit-token-page"
                  min={1}
                  max={10000}
                  value={editingToken.maxPage}
                  onChange={(maxPage) => setEditingToken({ ...editingToken, maxPage })}
                />
              </div>
              <div className="cat-field">
                <span className="cat-label">
                  快速套用配额（当前：{formatQuotasSummary(editingToken.quotas)}）
                </span>
                <div className="cat-row">
                  {TOKEN_QUOTA_PRESETS.map((preset) => (
                    <button
                      key={preset.label}
                      type="button"
                      className="cat-btn cat-btn-sm"
                      onClick={() =>
                        setEditingToken({
                          ...editingToken,
                          quotas: preset.quotas.map((q) => ({ ...q })),
                        })
                      }
                    >
                      {preset.label}
                    </button>
                  ))}
                </div>
              </div>
            </div>
            <div className="cat-row">
              <button
                type="button"
                className="cat-btn cat-btn-primary cat-btn-sm"
                disabled={staleTokenDraft}
                onClick={() => void handleSaveTokenEdit()}
              >
                <Save size={13} />
                <span>保存 Token 策略</span>
              </button>
              <button
                type="button"
                className="cat-btn cat-btn-sm"
                onClick={() => setEditingToken(null)}
              >
                取消
              </button>
            </div>
          </fieldset>
        )}
      </section>

      {/* Static Clients & Runtime Dynamic Clients */}
      <section className="cat-card">
        <div className="cat-card-header">
          <div>
            <h3 className="cat-card-title">OAuth 客户端与活跃会话</h3>
            <div style={{ fontSize: 12, color: 'var(--cat-text-muted)', marginTop: 2 }}>
              {effective.allowDynamicClientRegistration
                ? '已开启 DCR 动态注册，通常无需手动添加静态客户端；如需固定 Client ID 或自定义显示名称，可在下方登记（记得点击顶部「保存并热生效」）。'
                : '当前已关闭 DCR，必须在此登记客户端 ID 与回调地址才能通过 OAuth 授权。'}
            </div>
          </div>
          <button type="button" className="cat-btn cat-btn-sm" onClick={addStaticClient}>
            <Plus size={14} />
            <span>添加静态客户端</span>
          </button>
        </div>

        {effective.clients.length > 0 && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
            {effective.clients.map((client, idx) => (
              <div className="cat-subcard" key={idx}>
                <div className="cat-row">
                  <div className="cat-field">
                    <label className="cat-label" htmlFor={`mcp-client-id-${idx}`}>
                      Client ID（客户端填入的标识）
                    </label>
                    <input
                      id={`mcp-client-id-${idx}`}
                      type="text"
                      className="cat-input cat-mono"
                      placeholder="desktop"
                      value={client.id}
                      onChange={(e) =>
                        updateStaticClient(idx, (c) => ({ ...c, id: e.target.value }))
                      }
                    />
                  </div>
                  <div className="cat-field">
                    <label className="cat-label" htmlFor={`mcp-client-name-${idx}`}>
                      显示名称（可选，展示在授权页）
                    </label>
                    <input
                      id={`mcp-client-name-${idx}`}
                      type="text"
                      className="cat-input"
                      placeholder="例如：我的 Gemini / Claude 桌面端"
                      value={client.name ?? ''}
                      onChange={(e) =>
                        updateStaticClient(idx, (c) => ({ ...c, name: e.target.value }))
                      }
                    />
                  </div>
                  <button
                    type="button"
                    className="cat-btn cat-btn-sm cat-btn-danger"
                    style={{ alignSelf: 'flex-end' }}
                    onClick={() => removeStaticClient(idx)}
                  >
                    <Trash2 size={13} />
                    <span>移除</span>
                  </button>
                </div>
                <div className="cat-field">
                  <label className="cat-label" htmlFor={`mcp-client-uris-${idx}`}>
                    允许的回调地址（每行一个，支持 https://、http://127.0.0.1、http://localhost、http://[::1]）
                  </label>
                  <textarea
                    id={`mcp-client-uris-${idx}`}
                    className="cat-textarea cat-mono"
                    value={client.redirectUris.join('\n')}
                    onChange={(e) =>
                      updateStaticClient(idx, (c) => ({
                        ...c,
                        redirectUris: e.target.value.split('\n'),
                      }))
                    }
                  />
                </div>
              </div>
            ))}
          </div>
        )}

        {mcp.dynamicClientCount > 0 && <DynamicClientsTable refreshKey={dynamicRefreshKey} />}

        <div
          className="cat-row"
          style={{
            justifyContent: 'space-between',
            paddingTop: 8,
            borderTop: '1px solid var(--cat-border)',
          }}
        >
          <span style={{ fontSize: 12, color: 'var(--cat-text-muted)' }}>
            需要强制下线已连接的客户端时，可立即吊销内存中的全部 OAuth 访问与刷新令牌。
          </span>
          <div className="cat-row">
            {pendingConfirm?.action === 'revoke:sessions' ? (
              <>
                <button
                  type="button"
                  className="cat-btn cat-btn-sm cat-btn-danger"
                  disabled={revoking || !mcp.active}
                  onClick={() => void handleRevokeSessions(false)}
                >
                  确认吊销全部会话
                </button>
                <button
                  type="button"
                  className="cat-btn cat-btn-sm"
                  disabled={revoking}
                  onClick={() => setPendingConfirm(null)}
                >
                  取消
                </button>
              </>
            ) : (
              <button
                type="button"
                className="cat-btn cat-btn-sm cat-btn-danger"
                disabled={revoking || !mcp.active}
                onClick={() => setPendingConfirm({ action: 'revoke:sessions' })}
              >
                吊销全部活跃会话
              </button>
            )}
            {pendingConfirm?.action === 'revoke:all' ? (
              <>
                <button
                  type="button"
                  className="cat-btn cat-btn-sm cat-btn-danger"
                  disabled={revoking || !mcp.active}
                  onClick={() => void handleRevokeSessions(true)}
                >
                  确认吊销并清空 DCR
                </button>
                <button
                  type="button"
                  className="cat-btn cat-btn-sm"
                  disabled={revoking}
                  onClick={() => setPendingConfirm(null)}
                >
                  取消
                </button>
              </>
            ) : (
              <button
                type="button"
                className="cat-btn cat-btn-sm cat-btn-danger"
                disabled={revoking || !mcp.active}
                onClick={() => setPendingConfirm({ action: 'revoke:all' })}
              >
                吊销会话并清空 DCR 客户端
              </button>
            )}
          </div>
        </div>
      </section>
    </>
  );
}
