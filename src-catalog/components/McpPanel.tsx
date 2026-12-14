import { useEffect, useRef, useState, type ChangeEvent, type CSSProperties } from 'react';
import {
  Check,
  Copy,
  Plug,
  RefreshCw,
  RotateCcw,
  Save,
  ShieldAlert,
  ShieldCheck,
  SlidersHorizontal,
} from 'lucide-react';
import {
  ApiError,
  getMcpStatus,
  updateMcpConfig,
  type CatalogMcpConfigDto,
  type CatalogMcpStatus,
  type CatalogMcpToolDescriptionsDto,
} from '../api';

export interface McpPanelProps {
  mcp: CatalogMcpStatus;
  hidden?: boolean;
  onMcpUpdated: (next: CatalogMcpStatus) => void;
  onNotify: (msg: string, tone?: 'default' | 'error') => void;
}

type GuideTab = 'connect' | 'proxy';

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
  };
}

function deriveEndpoint(cfg: CatalogMcpConfigDto, statusEndpoint?: string): string {
  const origin = cfg.origin?.trim().replace(/\/+$/, '');
  if (origin && origin.startsWith('https://')) {
    return `${origin}/mcp`;
  }
  return statusEndpoint ?? 'https://catalog.example.com/mcp';
}

function buildMcpClientJson(endpoint: string): string {
  return JSON.stringify(
    {
      mcpServers: {
        'left4addons-catalog': {
          url: endpoint,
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

export function McpPanel({ mcp, hidden = false, onMcpUpdated, onNotify }: McpPanelProps) {
  const [draft, setDraft] = useState<{
    config: CatalogMcpConfigDto;
    revision: string;
  } | null>(null);
  const [saving, setSaving] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [guideTab, setGuideTab] = useState<GuideTab>('connect');
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  const refreshSeqRef = useRef(0);
  const pendingMutationsRef = useRef(0);
  const needsStatusRefreshRef = useRef(false);
  const mutationEpochRef = useRef(0);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(
    () => () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    },
    [],
  );

  const effective = draft?.config ?? mcp.config;
  const staleDraft = draft !== null && draft.revision !== mcp.configRevision;
  const dirty =
    draft !== null &&
    JSON.stringify(normalizeConfigForCompare(draft.config)) !==
      JSON.stringify(normalizeConfigForCompare(mcp.config));

  const endpointUrl = deriveEndpoint(effective, mcp.endpointUrl);
  const clientJson = buildMcpClientJson(endpointUrl);
  const originHost = (() => {
    try {
      return new URL(endpointUrl).host;
    } catch {
      return 'catalog.example.com';
    }
  })();
  const proxySnippet = `# Caddy 示例（默认保留 Host，开箱即用）
${originHost} {
    encode gzip zstd
    reverse_proxy 127.0.0.1:8787
}

# Nginx 关键代理项（透传含端口的 $http_host，关闭缓冲/缓存）
location ~ ^/(mcp(/|$)|\\.well-known/) {
    proxy_pass http://127.0.0.1:8787;
    proxy_http_version 1.1;
    proxy_set_header Host $http_host;
    proxy_buffering off;
    proxy_cache off;
}`;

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
        onMcpUpdated(next);
      }
    } catch (err) {
      onNotify(err instanceof Error ? err.message : String(err), 'error');
    } finally {
      if (seq === refreshSeqRef.current) setRefreshing(false);
    }
  };

  const handleSaveConfig = async () => {
    if (!draft || staleDraft) return;
    if (pendingMutationsRef.current > 0) {
      needsStatusRefreshRef.current = true;
    }
    pendingMutationsRef.current += 1;
    mutationEpochRef.current += 1;
    const savedDraft = draft;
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
      if (!needsStatusRefreshRef.current) {
        onMcpUpdated(next);
      }
      onNotify(
        next.active ? 'MCP 配置已保存并立即热生效' : 'MCP 配置已保存至 catalog.toml',
      );
    } catch (err) {
      if (!(err instanceof ApiError) || err.status === 408 || err.status === 412 || err.status >= 500) {
        needsStatusRefreshRef.current = true;
      }
      onNotify(err instanceof Error ? err.message : String(err), 'error');
    } finally {
      pendingMutationsRef.current -= 1;
      mutationEpochRef.current += 1;
      if (pendingMutationsRef.current === 0 && needsStatusRefreshRef.current) {
        void handleRefresh();
      }
      setSaving(false);
    }
  };

  const needsOriginWarning = effective.enabled && !effective.origin?.trim();

  if (hidden) {
    return null;
  }

  return (
    <>
      <div className="cat-page-header">
        <div>
          <h2 className="cat-page-title">MCP 服务与指令配置</h2>
          <p className="cat-page-desc">
            将公开工坊查询封装为只读 MCP 工具（无鉴权直连，并兼容 OAuth 客户端自动短路接入），保存即热生效。
          </p>
        </div>
        <div className="cat-row">
          <button
            type="button"
            className="cat-btn cat-btn-sm"
            onClick={() => void handleRefresh()}
            disabled={refreshing || saving}
          >
            <RefreshCw size={14} className={refreshing ? 'cat-spin' : undefined} />
            <span>刷新状态</span>
          </button>
          {(dirty || staleDraft) && (
            <button
              type="button"
              className="cat-btn cat-btn-sm"
              onClick={() => setDraft(null)}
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
          <span className="cat-kpi-label">开放工具能力</span>
          <div className="cat-row" style={{ marginTop: 2 }}>
            <span className="cat-badge" data-tone={effective.allowHybrid ? 'info' : undefined}>
              {effective.allowHybrid ? 'Steam 混合检索' : '仅本地索引'}
            </span>
            <span className="cat-badge" data-tone={effective.allowImages ? 'success' : undefined}>
              {effective.allowImages ? '已暴露看图工具' : '未暴露看图工具'}
            </span>
          </div>
        </div>
        <div className="cat-kpi">
          <span className="cat-kpi-label">分页与图片上限</span>
          <span className="cat-kpi-value cat-mono" style={{ fontSize: 18 }}>
            {effective.maxResults} / {effective.maxPage} 页
          </span>
          <span style={{ fontSize: 11.5, color: 'var(--cat-text-muted)' }}>
            单图上限 {effective.imageMaxBytes.toLocaleString()} B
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

      {needsOriginWarning && (
        <div className="cat-banner" data-tone="warning">
          <ShieldAlert size={16} style={{ flexShrink: 0, marginTop: 2 }} />
          <div>请填写公开 HTTPS 源地址（例如 https://catalog.example.com），否则无法保存启用。</div>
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
              aria-selected={guideTab === 'connect'}
              className="cat-tab"
              data-active={guideTab === 'connect' ? 'true' : 'false'}
              onClick={() => setGuideTab('connect')}
            >
              客户端接入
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

        {guideTab === 'connect' && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            <div style={{ fontSize: 12.5, color: 'var(--cat-text-muted)' }}>
              Gemini / Claude / Cursor / VS Code 等客户端仅需填入上述 <code className="cat-mono">/mcp</code>{' '}
              地址即可连接，无需填写 Token 或密钥；若客户端触发 OAuth 发现流程，服务端会自动动态响应并直接重定向完成授权，不弹出授权确认页。
            </div>
            <pre className="cat-code-block cat-mono">{clientJson}</pre>
            <div className="cat-row">
              <button
                type="button"
                className="cat-btn cat-btn-sm"
                onClick={() => void copyText('client-json', clientJson, 'MCP JSON 配置')}
              >
                {copiedKey === 'client-json' ? <Check size={13} /> : <Copy size={13} />}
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

      {/* Main Config Card */}
      <section className="cat-card">
        <div className="cat-card-header">
          <h3 className="cat-card-title">
            <ShieldCheck size={16} />
            <span>基础与能力设置</span>
          </h3>
        </div>

        <div className="cat-toggle-row">
          <div>
            <div style={{ fontWeight: 560 }}>启用 MCP 服务</div>
            <div style={{ fontSize: 12, color: 'var(--cat-text-muted)' }}>
              对外开放 <code className="cat-mono">/mcp</code> 与无鉴权 OAuth 兼容入口
            </div>
          </div>
          <input
            aria-label="启用 MCP 服务"
            type="checkbox"
            checked={effective.enabled}
            onChange={(e) => updateDraft((curr) => ({ ...curr, enabled: e.target.checked }))}
          />
        </div>

        <div className="cat-grid-2">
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
              显示在 MCP 握手信息标题中。
            </span>
          </div>
        </div>

        <div className="cat-toggle-row">
          <div>
            <div style={{ fontWeight: 560 }}>允许 Steam 实时混合检索</div>
            <div style={{ fontSize: 12, color: 'var(--cat-text-muted)' }}>
              需同时启用全局 <code className="cat-mono">[search].enable_hybrid_search</code>；关闭则 MCP 仅查询本地 SQLite 缓存。
            </div>
          </div>
          <input
            aria-label="允许 Steam 实时混合检索"
            type="checkbox"
            checked={effective.allowHybrid}
            onChange={(e) =>
              updateDraft((curr) => ({ ...curr, allowHybrid: e.target.checked }))
            }
          />
        </div>

        <div className="cat-toggle-row">
          <div>
            <div style={{ fontWeight: 560 }}>暴露预览图抓取工具 (catalog_get_image)</div>
            <div style={{ fontSize: 12, color: 'var(--cat-text-muted)' }}>
              开启后允许客户端通过 MCP 代理拉取受信任 Steam CDN 预览图；关闭则隐藏看图工具（详情中仍返回图片链接）。
            </div>
          </div>
          <input
            aria-label="暴露预览图抓取工具"
            type="checkbox"
            checked={effective.allowImages}
            onChange={(e) =>
              updateDraft((curr) => ({ ...curr, allowImages: e.target.checked }))
            }
          />
        </div>

        <div className="cat-row">
          <div className="cat-field">
            <label className="cat-label" htmlFor="mcp-max-results">
              单页最多条数 (1–100)
            </label>
            <BoundedIntInput
              id="mcp-max-results"
              min={1}
              max={100}
              value={effective.maxResults}
              onChange={(maxResults) => updateDraft((curr) => ({ ...curr, maxResults }))}
            />
          </div>
          <div className="cat-field">
            <label className="cat-label" htmlFor="mcp-max-page">
              最大翻页页码
            </label>
            <BoundedIntInput
              id="mcp-max-page"
              min={1}
              max={10000}
              value={effective.maxPage}
              onChange={(maxPage) => updateDraft((curr) => ({ ...curr, maxPage }))}
            />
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
          </div>
        </div>
      </section>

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
    </>
  );
}
