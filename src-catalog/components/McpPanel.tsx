import { RefreshCw, RotateCcw, Save, ShieldAlert, ShieldCheck } from 'lucide-react';
import type { CatalogMcpStatus } from '../api';
import {
  Button,
  Callout,
  NumericTextField,
  SettingRow,
  Switch,
  TextField,
} from '../../src/components/m3/primitives';
import { CatalogPageHeader, SectionCard, StatusPill } from './shared/ui';
import type { NotifyFn } from './shared/hooks';
import { McpQuickConnectCard } from './mcp/McpQuickConnectCard';
import { McpToolSpecCard } from './mcp/McpToolSpecCard';
import { useMcpDraft } from './mcp/useMcpDraft';

export interface McpPanelProps {
  mcp: CatalogMcpStatus;
  hidden?: boolean;
  onMcpUpdated: (next: CatalogMcpStatus) => void;
  onNotify: NotifyFn;
}

const MCP_INT_FIELDS = [
  { key: 'maxResults', id: 'mcp-max-results', label: '单页最多条数 (1–100)', min: 1, max: 100 },
  { key: 'maxPage', id: 'mcp-max-page', label: '最大翻页页码', min: 1, max: 10000 },
  {
    key: 'imageMaxBytes',
    id: 'mcp-image-limit',
    label: '单张预览图大小上限（字节）',
    min: 1,
    max: 16 * 1024 * 1024,
  },
] as const;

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
      <CatalogPageHeader
        title="MCP 服务与指令配置"
        description="将公开工坊查询封装为只读 MCP 工具（无鉴权直连，并兼容 OAuth 客户端自动短路接入），保存即热生效。"
        actions={
          <>
            <Button
              variant="tonal"
              size="sm"
              icon={<RefreshCw size={14} className={refreshing ? 'md-spin' : undefined} />}
              onClick={() => void handleRefresh()}
              disabled={refreshing || saving}
            >
              刷新状态
            </Button>
            {(dirty || staleDraft) && (
              <Button
                variant="outlined"
                size="sm"
                icon={<RotateCcw size={14} />}
                onClick={discardDraft}
                disabled={saving}
              >
                放弃修改
              </Button>
            )}
            <Button
              variant="filled"
              icon={<Save size={14} />}
              onClick={() => void handleSaveConfig()}
              disabled={!dirty || staleDraft || saving}
            >
              {saving ? '保存中…' : '保存并热生效'}
            </Button>
          </>
        }
      />

      {staleDraft && (
        <Callout tone="warning" role="status">
          <span className="md-body-small">
            MCP 配置已变更。请放弃此草稿，再根据最新配置重新编辑。
          </span>
        </Callout>
      )}

      <div className="cat-kpi-grid">
        <div className="l4a-section-card cat-kpi">
          <span className="md-label-medium cat-muted">MCP 服务状态</span>
          <div className="l4a-row-wrap">
            <StatusPill tone={mcp.active ? 'primary' : mcp.lastError ? 'error' : 'tertiary'}>
              {mcp.active ? '运行中' : mcp.lastError ? '配置异常' : '未启用'}
            </StatusPill>
            {dirty && <StatusPill tone="secondary">有未保存修改</StatusPill>}
          </div>
        </div>
        <div className="l4a-section-card cat-kpi">
          <span className="md-label-medium cat-muted">开放工具能力</span>
          <div className="l4a-row-wrap">
            <StatusPill tone={effective.allowImages ? 'primary' : 'surface'}>
              {effective.allowImages ? '已暴露看图工具' : '未暴露看图工具'}
            </StatusPill>
          </div>
        </div>
        <div className="l4a-section-card cat-kpi">
          <span className="md-label-medium cat-muted">分页与图片上限</span>
          <span className="md-title-large md-mono">
            {effective.maxResults} / {effective.maxPage} 页
          </span>
          <span className="md-body-small cat-muted">
            单图上限 {effective.imageMaxBytes.toLocaleString()} B
          </span>
        </div>
      </div>

      {mcp.lastError && (
        <Callout
          tone="error"
          role="alert"
          icon={<ShieldAlert size={16} style={{ flexShrink: 0, marginTop: 2 }} />}
        >
          <span className="md-body-small">
            <strong>MCP 当前未启动：</strong>
            {mcp.lastError}
          </span>
        </Callout>
      )}

      {needsOriginWarning && (
        <Callout
          tone="warning"
          icon={<ShieldAlert size={16} style={{ flexShrink: 0, marginTop: 2 }} />}
        >
          <span className="md-body-small">
            请填写公开 HTTPS 源地址（例如 https://catalog.example.com），否则无法保存启用。
          </span>
        </Callout>
      )}

      <McpQuickConnectCard
        config={effective}
        statusEndpoint={mcp.endpointUrl}
        onNotify={onNotify}
      />

      <SectionCard title="基础与能力设置" icon={<ShieldCheck size={16} />}>
        <SettingRow
          label="启用 MCP 服务"
          hint={
            <>
              对外开放 <code className="md-mono">/mcp</code> 与无鉴权 OAuth 兼容入口
            </>
          }
        >
          <Switch
            label="启用 MCP 服务"
            checked={effective.enabled}
            onChange={(enabled) => updateDraft((curr) => ({ ...curr, enabled }))}
          />
        </SettingRow>

        <div className="cat-grid-2">
          <TextField
            id="mcp-origin-input"
            label="公开 HTTPS 源地址（必填，不含路径）"
            labelTrailing={
              currentBrowserHttpsOrigin && effective.origin !== currentBrowserHttpsOrigin ? (
                <Button
                  variant="outlined"
                  size="sm"
                  onClick={() =>
                    updateDraft((curr) => ({ ...curr, origin: currentBrowserHttpsOrigin }))
                  }
                >
                  使用当前域名
                </Button>
              ) : undefined
            }
            type="url"
            className="md-mono"
            placeholder="https://catalog.example.com"
            value={effective.origin ?? ''}
            onChange={(e) => updateDraft((curr) => ({ ...curr, origin: e.target.value }))}
          />

          <TextField
            id="mcp-server-name-input"
            label="MCP 服务显示名称（可选）"
            type="text"
            placeholder="Left4Addons Catalog"
            maxLength={80}
            hint="显示在 MCP 握手信息标题中。"
            value={effective.serverName ?? ''}
            onChange={(e) => updateDraft((curr) => ({ ...curr, serverName: e.target.value }))}
          />
        </div>

        <SettingRow
          label="暴露预览图抓取工具 (catalog_get_image)"
          hint="开启后允许客户端通过 MCP 代理拉取受信任 Steam CDN 预览图；关闭则隐藏看图工具（详情中仍返回图片链接）。"
        >
          <Switch
            label="暴露预览图抓取工具"
            checked={effective.allowImages}
            onChange={(allowImages) => updateDraft((curr) => ({ ...curr, allowImages }))}
          />
        </SettingRow>

        <div className="l4a-filter-param-grid">
          {MCP_INT_FIELDS.map((spec) => (
            <NumericTextField
              key={spec.key}
              id={spec.id}
              label={spec.label}
              className="md-mono"
              integer
              min={spec.min}
              max={spec.max}
              value={effective[spec.key]}
              onCommit={(val) => updateDraft((curr) => ({ ...curr, [spec.key]: val }))}
            />
          ))}
        </div>
      </SectionCard>

      <McpToolSpecCard
        effective={effective}
        defaultInstructions={mcp.defaultInstructions}
        defaultToolDescriptions={mcp.defaultToolDescriptions}
        onUpdateDraft={updateDraft}
      />
    </>
  );
}
