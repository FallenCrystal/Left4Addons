import type { CatalogMcpConfigDto, CatalogMcpToolDescriptionsDto } from '../../api';

export function normalizeTextOpt(raw?: string): string | undefined {
  const cleaned = raw?.replace(/\r\n/g, '\n').replace(/\r/g, '\n').trim();
  return cleaned ? cleaned : undefined;
}

export function normalizeToolDescriptions(
  desc?: CatalogMcpToolDescriptionsDto,
): CatalogMcpToolDescriptionsDto {
  return {
    catalogSearch: normalizeTextOpt(desc?.catalogSearch),
    catalogGetItem: normalizeTextOpt(desc?.catalogGetItem),
    catalogGetImage: normalizeTextOpt(desc?.catalogGetImage),
  };
}

export function normalizeConfigForCompare(cfg: CatalogMcpConfigDto): CatalogMcpConfigDto {
  return {
    ...cfg,
    origin: cfg.origin?.trim() || undefined,
    serverName: cfg.serverName?.trim() || undefined,
    instructions: normalizeTextOpt(cfg.instructions),
    toolDescriptions: normalizeToolDescriptions(cfg.toolDescriptions),
  };
}

export function deriveEndpoint(cfg: CatalogMcpConfigDto, statusEndpoint?: string): string {
  const origin = cfg.origin?.trim().replace(/\/+$/, '');
  if (origin && origin.startsWith('https://')) {
    return `${origin}/mcp`;
  }
  return statusEndpoint ?? 'https://catalog.example.com/mcp';
}

export function buildMcpClientJson(endpoint: string): string {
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

export function buildProxySnippet(endpointUrl: string): string {
  const originHost = (() => {
    try {
      return new URL(endpointUrl).host;
    } catch {
      return 'catalog.example.com';
    }
  })();

  return `# Caddy 示例（默认保留 Host，开箱即用）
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
}
