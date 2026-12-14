import { RefreshCw, RotateCcw, Save, ShieldAlert, ShieldCheck } from 'lucide-react';
import { type CatalogMcpStatus } from '../api';
import { McpQuickConnectCard } from './mcp/McpQuickConnectCard';
import { McpToolSpecCard } from './mcp/McpToolSpecCard';
import { useMcpDraft } from './mcp/useMcpDraft';
import { BoundedIntInput } from './shared/BoundedIntInput';

export interface McpPanelProps {
  mcp: CatalogMcpStatus;
  hidden?: boolean;
  onMcpUpdated: (next: CatalogMcpStatus) => void;
  onNotify: (msg: string, tone?: 'default' | 'error') => void;
}

export function McpPanel({ mcp, hidden = false, onMcpUpdated, onNotify }: McpPanelProps) {
  const {
    effective,
    staleDraft,
    dirty,
    saving,
    refreshing,
    updateDraft,
    discardDraft,
    handleRefresh,
    handleSaveConfig,
  } = useMcpDraft(mcp, onMcpUpdated, onNotify);

  const currentBrowserHttpsOrigin =
    typeof window !== 'undefined' && window.location.protocol === 'https:'
      ? window.location.origin
      : null;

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
              onClick={discardDraft}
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

      <McpQuickConnectCard
        config={effective}
        statusEndpoint={mcp.endpointUrl}
        onNotify={onNotify}
      />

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
              onChange={(e) => updateDraft((curr) => ({ ...curr, origin: e.target.value }))}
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
              onChange={(e) => updateDraft((curr) => ({ ...curr, serverName: e.target.value }))}
            />
            <span style={{ fontSize: 11.5, color: 'var(--cat-text-muted)' }}>
              显示在 MCP 握手信息标题中。
            </span>
          </div>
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
            onChange={(e) => updateDraft((curr) => ({ ...curr, allowImages: e.target.checked }))}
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

      <McpToolSpecCard
        effective={effective}
        defaultInstructions={mcp.defaultInstructions}
        defaultToolDescriptions={mcp.defaultToolDescriptions}
        onUpdateDraft={updateDraft}
      />
    </>
  );
}
