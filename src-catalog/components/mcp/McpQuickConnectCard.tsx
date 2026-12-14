import { useState } from 'react';
import { Check, Copy, Plug } from 'lucide-react';
import type { CatalogMcpConfigDto } from '../../api';
import { Button, SegmentedButton } from '../../../src/components/m3/primitives';
import { useCopyToClipboard } from '../../../src/shared/useCopyToClipboard';
import { buildMcpClientJson, buildProxySnippet, deriveEndpoint } from './mcpConfigUtils';

type GuideTab = 'connect' | 'proxy';

export interface McpQuickConnectCardProps {
  config: CatalogMcpConfigDto;
  statusEndpoint?: string;
  onNotify: (msg: string, tone?: 'default' | 'error') => void;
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
  const clientJson = buildMcpClientJson(endpointUrl);
  const proxySnippet = buildProxySnippet(endpointUrl);

  return (
    <section className="l4a-section-card">
      <div className="l4a-row-wrap cat-between">
        <h3 className="md-title-medium l4a-row-wrap">
          <Plug size={16} />
          <span>快速接入指南</span>
        </h3>
        <SegmentedButton<GuideTab>
          ariaLabel="客户端接入方式"
          value={guideTab}
          options={[
            { value: 'connect', label: '客户端接入' },
            { value: 'proxy', label: '反代配置参考' },
          ]}
          onChange={setGuideTab}
        />
      </div>

      <div className="l4a-row-wrap cat-between">
        <div className="cat-stack-sm" style={{ gap: 2 }}>
          <span className="md-label-small cat-muted">
            MCP 端点地址（填入客户端的 Server URL）
          </span>
          <code className="md-mono md-body-medium selectable">{endpointUrl}</code>
        </div>
        <Button
          variant="outlined"
          size="sm"
          icon={copiedKey === 'endpoint' ? <Check size={13} /> : <Copy size={13} />}
          onClick={() =>
            void copyText(endpointUrl, {
              key: 'endpoint',
              successMessage: 'MCP 端点地址已复制到剪贴板',
            })
          }
        >
          复制端点地址
        </Button>
      </div>

      {guideTab === 'connect' && (
        <div className="cat-stack">
          <div className="md-body-small cat-muted">
            Gemini / Claude / Cursor / VS Code 等客户端仅需填入上述{' '}
            <code className="md-mono">/mcp</code>{' '}
            地址即可连接，无需填写 Token 或密钥；若客户端触发 OAuth 发现流程，服务端会自动动态响应并直接重定向完成授权，不弹出授权确认页。
          </div>
          <pre className="cat-code-block md-mono selectable">{clientJson}</pre>
          <div className="l4a-row-wrap">
            <Button
              variant="outlined"
              size="sm"
              icon={copiedKey === 'client-json' ? <Check size={13} /> : <Copy size={13} />}
              onClick={() =>
                void copyText(clientJson, {
                  key: 'client-json',
                  successMessage: 'MCP JSON 配置已复制到剪贴板',
                })
              }
            >
              复制 JSON
            </Button>
          </div>
        </div>
      )}

      {guideTab === 'proxy' && (
        <div className="cat-stack">
          <pre className="cat-code-block md-mono selectable">{proxySnippet}</pre>
          <div className="l4a-row-wrap">
            <Button
              variant="outlined"
              size="sm"
              icon={copiedKey === 'proxy-snippet' ? <Check size={13} /> : <Copy size={13} />}
              onClick={() =>
                void copyText(proxySnippet, {
                  key: 'proxy-snippet',
                  successMessage: '反代配置参考已复制到剪贴板',
                })
              }
            >
              复制反代示例
            </Button>
          </div>
        </div>
      )}
    </section>
  );
}
