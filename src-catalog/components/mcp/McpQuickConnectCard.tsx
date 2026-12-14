import { useState } from 'react';
import { Check, Copy, Plug } from 'lucide-react';
import type { CatalogMcpConfigDto } from '../../api';
import { useCopyToClipboard } from '../shared/useCopyToClipboard';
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
  const { copiedKey, copyText } = useCopyToClipboard(onNotify);

  const endpointUrl = deriveEndpoint(config, statusEndpoint);
  const clientJson = buildMcpClientJson(endpointUrl);
  const proxySnippet = buildProxySnippet(endpointUrl);

  return (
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
  );
}
