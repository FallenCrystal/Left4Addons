import { useState } from 'react';
import { Plug } from 'lucide-react';
import type { CatalogMcpConfigDto } from '../../api';
import { SegmentedButton } from '../../../src/components/m3/primitives';
import { useCopyToClipboard } from '../../../src/shared/useCopyToClipboard';
import { CopyButton, SectionCard } from '../shared/ui';
import type { NotifyFn } from '../shared/hooks';
import { buildMcpClientJson, buildProxySnippet, deriveEndpoint } from './mcpConfigUtils';

type GuideTab = 'connect' | 'proxy';

export interface McpQuickConnectCardProps {
  config: CatalogMcpConfigDto;
  statusEndpoint?: string;
  onNotify: NotifyFn;
}

export function McpQuickConnectCard({
  config,
  statusEndpoint,
  onNotify,
}: McpQuickConnectCardProps) {
  const [guideTab, setGuideTab] = useState<GuideTab>('connect');
  const { copiedKey, copyText } = useCopyToClipboard(onNotify, {
    errorMessage: '复制失败，请手动选中文本复制',
  });

  const endpointUrl = deriveEndpoint(config, statusEndpoint);
  const snippet =
    guideTab === 'connect' ? buildMcpClientJson(endpointUrl) : buildProxySnippet(endpointUrl);
  const snippetCopy =
    guideTab === 'connect'
      ? { key: 'client-json', label: '复制 JSON', successMessage: 'MCP JSON 配置已复制到剪贴板' }
      : {
          key: 'proxy-snippet',
          label: '复制反代示例',
          successMessage: '反代配置参考已复制到剪贴板',
        };

  return (
    <SectionCard
      title="快速接入指南"
      icon={<Plug size={16} />}
      actions={
        <SegmentedButton<GuideTab>
          ariaLabel="客户端接入方式"
          value={guideTab}
          options={[
            { value: 'connect', label: '客户端接入' },
            { value: 'proxy', label: '反代配置参考' },
          ]}
          onChange={setGuideTab}
        />
      }
    >
      <div className="l4a-row-wrap cat-between">
        <div className="cat-stack-sm" style={{ gap: 2 }}>
          <span className="md-label-small cat-muted">
            MCP 端点地址（填入客户端的 Server URL）
          </span>
          <code className="md-mono md-body-medium selectable">{endpointUrl}</code>
        </div>
        <CopyButton
          copied={copiedKey === 'endpoint'}
          label="复制端点地址"
          onClick={() =>
            void copyText(endpointUrl, {
              key: 'endpoint',
              successMessage: 'MCP 端点地址已复制到剪贴板',
            })
          }
        />
      </div>

      <div className="cat-stack">
        {guideTab === 'connect' && (
          <div className="md-body-small cat-muted">
            Gemini / Claude / Cursor / VS Code 等客户端仅需填入上述{' '}
            <code className="md-mono">/mcp</code>{' '}
            地址即可连接，无需填写 Token 或密钥；若客户端触发 OAuth 发现流程，服务端会自动动态响应并直接重定向完成授权，不弹出授权确认页。
          </div>
        )}
        <pre className="cat-code-block md-mono selectable">{snippet}</pre>
        <div className="l4a-row-wrap">
          <CopyButton
            copied={copiedKey === snippetCopy.key}
            label={snippetCopy.label}
            onClick={() =>
              void copyText(snippet, {
                key: snippetCopy.key,
                successMessage: snippetCopy.successMessage,
              })
            }
          />
        </div>
      </div>
    </SectionCard>
  );
}
