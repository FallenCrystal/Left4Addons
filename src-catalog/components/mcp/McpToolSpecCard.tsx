import { RotateCcw, SlidersHorizontal } from 'lucide-react';
import type { CatalogMcpConfigDto, CatalogMcpStatus } from '../../api';

interface DefaultableTextareaProps {
  id: string;
  label: string;
  value: string;
  defaultValue?: string;
  defaultBadgeLabel: string;
  fillButtonLabel: string;
  placeholder: string;
  maxLength: number;
  minHeight: number;
  containerClassName: string;
  onChange: (value: string) => void;
  onFillDefault: (defaultValue: string) => void;
  onReset: () => void;
}

function DefaultableTextarea({
  id,
  label,
  value,
  defaultValue,
  defaultBadgeLabel,
  fillButtonLabel,
  placeholder,
  maxLength,
  minHeight,
  containerClassName,
  onChange,
  onFillDefault,
  onReset,
}: DefaultableTextareaProps) {
  const isCustom = Boolean(value.trim());

  return (
    <div className={containerClassName}>
      <div className="cat-row" style={{ justifyContent: 'space-between' }}>
        <div className="cat-row" style={{ gap: 8 }}>
          <label className="cat-label" htmlFor={id}>
            {label}
          </label>
          <span className="cat-badge" data-tone={isCustom ? 'info' : undefined}>
            {isCustom ? '已自定义' : defaultBadgeLabel}
          </span>
        </div>
        <div className="cat-row" style={{ gap: 6 }}>
          {defaultValue && (
            <button
              type="button"
              className="cat-btn cat-btn-sm"
              onClick={() => onFillDefault(defaultValue)}
            >
              {fillButtonLabel}
            </button>
          )}
          {isCustom && (
            <button type="button" className="cat-btn cat-btn-sm" onClick={onReset}>
              <RotateCcw size={12} />
              <span>恢复默认</span>
            </button>
          )}
        </div>
      </div>
      <textarea
        id={id}
        className="cat-textarea"
        style={{ minHeight }}
        maxLength={maxLength}
        placeholder={placeholder}
        value={value}
        onChange={(e) => onChange(e.target.value)}
      />
      <span style={{ fontSize: 11.5, color: 'var(--cat-text-dim)' }} className="cat-mono">
        {value.length} / {maxLength}
      </span>
    </div>
  );
}

export interface McpToolSpecCardProps {
  effective: CatalogMcpConfigDto;
  defaultInstructions?: string;
  defaultToolDescriptions?: CatalogMcpStatus['defaultToolDescriptions'];
  onUpdateDraft: (updater: (curr: CatalogMcpConfigDto) => CatalogMcpConfigDto) => void;
}

export function McpToolSpecCard({
  effective,
  defaultInstructions,
  defaultToolDescriptions,
  onUpdateDraft,
}: McpToolSpecCardProps) {
  const toolSpecs = [
    {
      key: 'catalogSearch',
      toolName: 'catalog_search',
      label: 'catalog_search 描述（搜索与核验工具）',
      defaultText: defaultToolDescriptions?.catalogSearch,
    },
    {
      key: 'catalogGetItem',
      toolName: 'catalog_get_item',
      label: 'catalog_get_item 描述（条目与合集详情工具）',
      defaultText: defaultToolDescriptions?.catalogGetItem,
    },
    {
      key: 'catalogGetImage',
      toolName: 'catalog_get_image',
      label: 'catalog_get_image 描述（预览图读取工具）',
      defaultText: defaultToolDescriptions?.catalogGetImage,
    },
  ] as const;

  return (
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

      <DefaultableTextarea
        id="mcp-instructions-input"
        label="全局使用指引（MCP instructions，最多 4000 字符）"
        value={effective.instructions ?? ''}
        defaultValue={defaultInstructions}
        defaultBadgeLabel="使用内置默认"
        fillButtonLabel="填入默认模板以微调"
        placeholder="留空使用内置 L4D2 最佳实践指引（禁止空搜照搬热门榜第 1 页、合并多卷分包、警惕乱打标签等）。也可点击「填入默认模板以微调」后补充你的个人偏好。"
        maxLength={4000}
        minHeight={132}
        containerClassName="cat-field"
        onChange={(instructions) => onUpdateDraft((curr) => ({ ...curr, instructions }))}
        onFillDefault={(instructions) => onUpdateDraft((curr) => ({ ...curr, instructions }))}
        onReset={() => onUpdateDraft((curr) => ({ ...curr, instructions: undefined }))}
      />

      <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
        {toolSpecs.map((item) => (
          <DefaultableTextarea
            key={item.key}
            id={`mcp-tool-desc-${item.toolName}`}
            label={item.label}
            value={effective.toolDescriptions?.[item.key] ?? ''}
            defaultValue={item.defaultText}
            defaultBadgeLabel="内置默认"
            fillButtonLabel="填入默认模板"
            placeholder={item.defaultText || '留空使用内置默认工具描述'}
            maxLength={2000}
            minHeight={74}
            containerClassName="cat-subcard"
            onChange={(value) =>
              onUpdateDraft((curr) => ({
                ...curr,
                toolDescriptions: {
                  ...(curr.toolDescriptions ?? {}),
                  [item.key]: value,
                },
              }))
            }
            onFillDefault={(defaultText) =>
              onUpdateDraft((curr) => ({
                ...curr,
                toolDescriptions: {
                  ...(curr.toolDescriptions ?? {}),
                  [item.key]: defaultText,
                },
              }))
            }
            onReset={() =>
              onUpdateDraft((curr) => ({
                ...curr,
                toolDescriptions: {
                  ...(curr.toolDescriptions ?? {}),
                  [item.key]: undefined,
                },
              }))
            }
          />
        ))}
      </div>
    </section>
  );
}
