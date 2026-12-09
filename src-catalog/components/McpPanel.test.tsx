import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { DEFAULT_MCP_STATUS, type CatalogMcpStatus } from '../api';
import { McpPanel } from './McpPanel';

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it('saves MCP configuration and issues a one-time plaintext dedicated token', async () => {
  let latestMcp: CatalogMcpStatus = {
    ...DEFAULT_MCP_STATUS,
    defaultInstructions: 'Default L4D2 MCP guidance',
    defaultToolDescriptions: {
      catalogSearch: 'Default search description',
      catalogGetItem: 'Default detail description',
      catalogGetImage: 'Default image description',
    },
    config: {
      ...DEFAULT_MCP_STATUS.config,
      origin: 'https://catalog.example.com',
      public: { ...DEFAULT_MCP_STATUS.config.public, enabled: true },
    },
  };
  let savedBody: unknown = null;
  let createdTokenBody: unknown = null;

  const fetchMock = vi.fn(async (path: string, init?: RequestInit) => {
    if (path.endsWith('/api/v1/admin/config/mcp') && init?.method === 'PATCH') {
      savedBody = JSON.parse(String(init.body));
      latestMcp = {
        ...latestMcp,
        active: true,
        endpointUrl: 'https://catalog.example.com/mcp',
        config: {
          ...latestMcp.config,
          ...(savedBody as CatalogMcpStatus['config']),
        },
      };
      return Response.json(latestMcp);
    }
    if (path.endsWith('/api/v1/admin/mcp/tokens') && init?.method === 'POST') {
      const body = JSON.parse(String(init.body)) as {
        id: string;
        allowHybrid: boolean;
        allowImages: boolean;
        allowDirectBearer: boolean;
      };
      createdTokenBody = body;
      latestMcp = {
        ...latestMcp,
        tokens: [
          ...latestMcp.tokens,
          {
            id: body.id,
            tokenSha256Prefix: 'abcdef123456',
            policyRevision: '"abcdef123456"',
            allowHybrid: body.allowHybrid,
            allowImages: body.allowImages,
            allowDirectBearer: body.allowDirectBearer,
            maxResults: 20,
            maxPage: 20,
            quotas: [
              { windowSecs: 60, limit: 30 },
              { windowSecs: 300, limit: 100 },
            ],
            activeGrants: 0,
          },
        ],
      };
      return Response.json({
        tokenId: body.id,
        plaintextToken: `l4amcp_fixture_secret_${body.id}`,
        status: latestMcp,
      });
    }
    throw new Error(`Unexpected request ${path}`);
  });
  vi.stubGlobal('fetch', fetchMock);

  const onMcpUpdated = vi.fn((next: CatalogMcpStatus) => {
    latestMcp = next;
  });
  const onNotify = vi.fn();

  const { rerender } = render(
    <McpPanel mcp={latestMcp} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />,
  );

  fireEvent.click(screen.getByLabelText('启用 MCP 服务'));
  fireEvent.change(screen.getByLabelText('MCP 服务显示名称（可选）'), {
    target: { value: '我的求生工坊' },
  });
  fireEvent.click(screen.getByRole('button', { name: '填入默认模板以微调' }));
  fireEvent.change(screen.getByLabelText('全局使用指引（MCP instructions，最多 4000 字符）'), {
    target: { value: '优先推荐 2022 年后的新战役，避开常见老图' },
  });
  fireEvent.change(screen.getByLabelText('catalog_search 描述（搜索与核验工具）'), {
    target: { value: '用于核验具体模组名称或搜索玩家合集' },
  });

  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: '保存并热生效' }));
  });

  expect(savedBody).toMatchObject({
    enabled: true,
    origin: 'https://catalog.example.com',
    serverName: '我的求生工坊',
    instructions: '优先推荐 2022 年后的新战役，避开常见老图',
    toolDescriptions: {
      catalogSearch: '用于核验具体模组名称或搜索玩家合集',
    },
    allowDynamicClientRegistration: true,
  });

  rerender(<McpPanel mcp={latestMcp} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />);

  // Default console toggles issue a local-only reader token without images or direct Bearer.
  fireEvent.click(screen.getByRole('button', { name: '新建专用 Token' }));
  fireEvent.change(screen.getByLabelText('Token 标识名（如 self、gemini-me、team）'), {
    target: { value: 'basic-reader' },
  });
  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: '生成并保存 Token' }));
  });
  expect(createdTokenBody).toMatchObject({
    id: 'basic-reader',
    allowHybrid: false,
    allowImages: false,
    allowDirectBearer: false,
  });

  rerender(<McpPanel mcp={latestMcp} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />);

  // Explicit opt-in enables hybrid search, image access, and direct Bearer.
  fireEvent.click(screen.getByRole('button', { name: '新建专用 Token' }));
  fireEvent.change(screen.getByLabelText('Token 标识名（如 self、gemini-me、team）'), {
    target: { value: 'gemini-self' },
  });
  fireEvent.click(screen.getByLabelText('允许 Steam 混合检索'));
  fireEvent.click(screen.getByLabelText('允许读取预览图'));
  fireEvent.click(screen.getByLabelText('允许静态 Bearer 直连（无需 OAuth 弹窗）'));

  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: '生成并保存 Token' }));
  });

  expect(createdTokenBody).toMatchObject({
    id: 'gemini-self',
    allowHybrid: true,
    allowImages: true,
    allowDirectBearer: true,
  });
  const tokenBanners = screen.getAllByTestId('issued-mcp-token');
  expect(tokenBanners.map((el) => el.textContent)).toEqual([
    'l4amcp_fixture_secret_basic-reader',
    'l4amcp_fixture_secret_gemini-self',
  ]);
  const tokenSection = screen.getByRole('region', { name: '专用 Token 管理' });
  expect(tokenSection.contains(tokenBanners[1])).toBe(true);

  rerender(<McpPanel mcp={latestMcp} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />);
  expect(screen.getByText('gemini-self')).toBeTruthy();
  expect(screen.getByText('Bearer 直连')).toBeTruthy();
});

it('hides direct-Bearer JSON when allowDirectBearer is false, guards stale refresh races, and confirms token deletion', async () => {
  let resolveStaleRefresh: ((res: Response) => void) | null = null;
  let currentMcp: CatalogMcpStatus = {
    ...DEFAULT_MCP_STATUS,
    active: true,
    endpointUrl: 'https://catalog.example.com/mcp',
    config: {
      ...DEFAULT_MCP_STATUS.config,
      enabled: true,
      origin: 'https://catalog.example.com',
      public: { ...DEFAULT_MCP_STATUS.config.public, enabled: true },
    },
  };

  const tokenAfterCreate = {
    id: 'oauth-only',
    tokenSha256Prefix: '112233445566',
    policyRevision: '"112233445566"',
    allowHybrid: true,
    allowImages: true,
    allowDirectBearer: false,
    maxResults: 20,
    maxPage: 20,
    quotas: [
      { windowSecs: 60, limit: 30 },
      { windowSecs: 300, limit: 100 },
    ],
    activeGrants: 0,
  };

  const fetchMock = vi.fn((path: string, init?: RequestInit) => {
    if (path.endsWith('/api/v1/admin/mcp/status')) {
      return new Promise<Response>((resolve) => {
        resolveStaleRefresh = resolve;
      });
    }
    if (path.endsWith('/api/v1/admin/mcp/tokens') && init?.method === 'POST') {
      currentMcp = { ...currentMcp, tokens: [tokenAfterCreate] };
      return Promise.resolve(
        Response.json({
          tokenId: 'oauth-only',
          plaintextToken: 'l4amcp_oauth_only_secret',
          status: currentMcp,
        }),
      );
    }
    if (path.endsWith('/api/v1/admin/mcp/token?id=oauth-only') && init?.method === 'DELETE') {
      currentMcp = { ...currentMcp, tokens: [] };
      return Promise.resolve(Response.json(currentMcp));
    }
    throw new Error(`Unexpected request ${path}`);
  });
  vi.stubGlobal('fetch', fetchMock);

  const onMcpUpdated = vi.fn((next: CatalogMcpStatus) => {
    currentMcp = next;
  });
  const onNotify = vi.fn();

  const { rerender } = render(
    <McpPanel mcp={currentMcp} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />,
  );

  // Start a manual refresh that stays in flight while a token is created.
  fireEvent.click(screen.getByRole('button', { name: '刷新状态' }));
  expect(resolveStaleRefresh).not.toBeNull();

  fireEvent.click(screen.getByRole('button', { name: '新建专用 Token' }));
  fireEvent.change(screen.getByLabelText('Token 标识名（如 self、gemini-me、team）'), {
    target: { value: 'oauth-only' },
  });
  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: '生成并保存 Token' }));
  });

  // Banner hides direct-Bearer JSON because allowDirectBearer is false by default.
  expect(screen.getByTestId('issued-mcp-token').textContent).toBe('l4amcp_oauth_only_secret');
  expect(screen.queryByRole('button', { name: '复制 Bearer 直连 JSON' })).toBeNull();
  expect(onMcpUpdated).toHaveBeenCalledTimes(1);

  // Late refresh response must NOT overwrite the newer token-creation status.
  await act(async () => {
    resolveStaleRefresh?.(Response.json(DEFAULT_MCP_STATUS));
  });
  expect(onMcpUpdated).toHaveBeenCalledTimes(1);

  // Deleting requires two-step confirmation.
  rerender(<McpPanel mcp={currentMcp} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />);
  fireEvent.click(screen.getByRole('button', { name: '删除' }));
  expect(fetchMock).not.toHaveBeenCalledWith(
    expect.stringContaining('id=oauth-only'),
    expect.objectContaining({ method: 'DELETE' }),
  );
  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: '确认删除' }));
  });
  expect(currentMcp.tokens).toHaveLength(0);
});

it('binds copied Bearer credentials to the active endpoint, serializes refresh with config saves, and keeps quota inputs mounted', async () => {
  const writeText = vi.fn(async (_text: string) => undefined);
  Object.defineProperty(navigator, 'clipboard', {
    value: { writeText },
    configurable: true,
  });

  let resolveRefresh: ((res: Response) => void) | null = null;
  let resolveSave: ((res: Response) => void) | null = null;
  let currentMcp: CatalogMcpStatus = {
    ...DEFAULT_MCP_STATUS,
    active: true,
    endpointUrl: 'https://active-catalog.example.com/mcp',
    config: {
      ...DEFAULT_MCP_STATUS.config,
      enabled: true,
      origin: 'https://active-catalog.example.com',
      serverName: 'Initial Name',
      public: { ...DEFAULT_MCP_STATUS.config.public, enabled: true },
    },
  };

  const fetchMock = vi.fn((path: string, init?: RequestInit) => {
    if (path.endsWith('/api/v1/admin/mcp/tokens') && init?.method === 'POST') {
      currentMcp = {
        ...currentMcp,
        tokens: [
          {
            id: 'direct-tok',
            tokenSha256Prefix: '998877665544',
            policyRevision: '"998877665544"',
            allowHybrid: false,
            allowImages: false,
            allowDirectBearer: true,
            maxResults: 20,
            maxPage: 20,
            quotas: [{ windowSecs: 60, limit: 30 }],
            activeGrants: 0,
          },
        ],
      };
      return Promise.resolve(
        Response.json({
          tokenId: 'direct-tok',
          plaintextToken: 'l4amcp_live_bearer_secret',
          status: currentMcp,
        }),
      );
    }
    if (path.endsWith('/api/v1/admin/mcp/status')) {
      return new Promise<Response>((resolve) => {
        resolveRefresh = resolve;
      });
    }
    if (path.endsWith('/api/v1/admin/config/mcp') && init?.method === 'PATCH') {
      const patch = JSON.parse(String(init.body)) as CatalogMcpStatus['config'];
      return new Promise<Response>((resolve) => {
        resolveSave = (res) => resolve(res);
        void patch;
      });
    }
    throw new Error(`Unexpected request ${path}`);
  });
  vi.stubGlobal('fetch', fetchMock);

  const onMcpUpdated = vi.fn((next: CatalogMcpStatus) => {
    currentMcp = next;
  });
  const onNotify = vi.fn();

  const { rerender } = render(
    <McpPanel mcp={currentMcp} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />,
  );

  // 1. Keep public quota window input mounted and focused across multi-digit edits.
  const windowInput = screen.getByLabelText('Public 窗口 1 秒数') as HTMLInputElement;
  windowInput.focus();
  fireEvent.focus(windowInput);
  expect(document.activeElement).toBe(windowInput);
  fireEvent.change(windowInput, { target: { value: '1' } });
  expect(screen.getByLabelText('Public 窗口 1 秒数')).toBe(windowInput);
  expect(document.activeElement).toBe(windowInput);
  fireEvent.change(windowInput, { target: { value: '18' } });
  fireEvent.change(windowInput, { target: { value: '180' } });
  expect(screen.getByLabelText('Public 窗口 1 秒数')).toBe(windowInput);
  expect(document.activeElement).toBe(windowInput);
  expect(windowInput.value).toBe('180');
  fireEvent.blur(windowInput);

  // 2. Issue a direct-Bearer token, then edit origin draft without saving:
  // both copied Bearer JSON snippets must still bind the live credential to the active endpoint.
  fireEvent.click(screen.getByRole('button', { name: '新建专用 Token' }));
  fireEvent.change(screen.getByLabelText('Token 标识名（如 self、gemini-me、team）'), {
    target: { value: 'direct-tok' },
  });
  fireEvent.click(screen.getByLabelText('允许静态 Bearer 直连（无需 OAuth 弹窗）'));
  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: '生成并保存 Token' }));
  });
  rerender(<McpPanel mcp={currentMcp} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />);

  fireEvent.change(screen.getByLabelText('公开 HTTPS 源地址（必填，不含路径）'), {
    target: { value: 'https://unsaved-other-host.example.com' },
  });

  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: '复制 Bearer 直连 JSON' }));
  });
  const bannerCopied = JSON.parse(writeText.mock.calls.at(-1)?.[0] ?? '{}');
  expect(bannerCopied.mcpServers['left4addons-catalog'].url).toBe(
    'https://active-catalog.example.com/mcp',
  );
  expect(bannerCopied.mcpServers['left4addons-catalog'].headers.Authorization).toBe(
    'Bearer l4amcp_live_bearer_secret',
  );

  fireEvent.click(screen.getByRole('tab', { name: '静态 Bearer 直连' }));
  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: '复制 JSON' }));
  });
  const guideCopied = JSON.parse(writeText.mock.calls.at(-1)?.[0] ?? '{}');
  expect(guideCopied.mcpServers['left4addons-catalog'].url).toBe(
    'https://active-catalog.example.com/mcp',
  );
  expect(guideCopied.mcpServers['left4addons-catalog'].headers.Authorization).toBe(
    'Bearer l4amcp_live_bearer_secret',
  );

  // 3. Refresh started right before Save resolves with stale snapshot while Save is in flight;
  // Refresh button is disabled during Save, stale GET is ignored, and Save response is preserved.
  const staleSnapshot = currentMcp;
  fireEvent.change(screen.getByLabelText('公开 HTTPS 源地址（必填，不含路径）'), {
    target: { value: 'https://active-catalog.example.com' },
  });
  fireEvent.change(screen.getByLabelText('MCP 服务显示名称（可选）'), {
    target: { value: 'Saved Catalog Name' },
  });

  fireEvent.click(screen.getByRole('button', { name: '刷新状态' }));
  expect(resolveRefresh).not.toBeNull();

  fireEvent.click(screen.getByRole('button', { name: '保存并热生效' }));
  expect(resolveSave).not.toBeNull();
  const refreshBtn = screen.getByRole('button', { name: '刷新状态' }) as HTMLButtonElement;
  expect(refreshBtn.disabled).toBe(true);

  const updatesBeforeSave = onMcpUpdated.mock.calls.length;
  await act(async () => {
    resolveRefresh?.(Response.json(staleSnapshot));
  });
  expect(onMcpUpdated.mock.calls.length).toBe(updatesBeforeSave);

  const committedSnapshot: CatalogMcpStatus = {
    ...currentMcp,
    config: {
      ...currentMcp.config,
      serverName: 'Saved Catalog Name',
      public: {
        ...currentMcp.config.public,
        quotas: [
          { windowSecs: 180, limit: 10 },
          { windowSecs: 300, limit: 30 },
        ],
      },
    },
  };
  await act(async () => {
    resolveSave?.(Response.json(committedSnapshot));
  });
  expect(onMcpUpdated.mock.calls.length).toBe(updatesBeforeSave + 1);
  expect(currentMcp.config.serverName).toBe('Saved Catalog Name');

  rerender(<McpPanel mcp={currentMcp} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />);
  expect(
    (screen.getByLabelText('MCP 服务显示名称（可选）') as HTMLInputElement).value,
  ).toBe('Saved Catalog Name');
  expect(refreshBtn.disabled).toBe(false);

  const issued = currentMcp.tokens[0];
  for (const tokens of [
    [{ ...issued, allowDirectBearer: false }],
    [{ ...issued, tokenSha256Prefix: '000011112222' }],
    [],
  ]) {
    rerender(
      <McpPanel mcp={{ ...currentMcp, tokens }} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />,
    );
    expect(screen.queryByRole('button', { name: '复制 Bearer 直连 JSON' })).toBeNull();
    expect(screen.getByTestId('issued-mcp-token').textContent).toBe('l4amcp_live_bearer_secret');
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: '复制 JSON' }));
    });
    expect(writeText.mock.calls.at(-1)?.[0]).not.toContain('l4amcp_live_bearer_secret');
  }

});

it('retains each concurrently rotated token banner until dismissed and manages dot-only legacy token IDs safely', async () => {
  let resolveRotateDot: ((res: Response) => void) | null = null;
  let resolveRotateSecond: ((res: Response) => void) | null = null;
  const observedRequests: Array<{ method: string; pathname: string; id: string | null }> = [];

  let currentMcp: CatalogMcpStatus = {
    ...DEFAULT_MCP_STATUS,
    active: true,
    endpointUrl: 'https://catalog.example.com/mcp',
    config: {
      ...DEFAULT_MCP_STATUS.config,
      enabled: true,
      origin: 'https://catalog.example.com',
      public: { ...DEFAULT_MCP_STATUS.config.public, enabled: true },
    },
    tokens: [
      {
        id: '.',
        tokenSha256Prefix: 'aaaaaaaaaaaa',
        policyRevision: '"aaaaaaaaaaaa"',
        allowHybrid: false,
        allowImages: false,
        allowDirectBearer: false,
        maxResults: 20,
        maxPage: 20,
        quotas: [{ windowSecs: 60, limit: 30 }],
        activeGrants: 0,
      },
      {
        id: '..',
        tokenSha256Prefix: 'bbbbbbbbbbbb',
        policyRevision: '"bbbbbbbbbbbb"',
        allowHybrid: false,
        allowImages: false,
        allowDirectBearer: true,
        maxResults: 20,
        maxPage: 20,
        quotas: [{ windowSecs: 60, limit: 30 }],
        activeGrants: 0,
      },
    ],
  };

  const fetchMock = vi.fn((path: string, init?: RequestInit) => {
    const parsed = new URL(path, 'https://catalog.example.com');
    const method = init?.method ?? 'GET';
    const id = parsed.searchParams.get('id');
    observedRequests.push({ method, pathname: parsed.pathname, id });

    if (parsed.pathname === '/api/v1/admin/mcp/status' && method === 'GET') {
      return Promise.resolve(Response.json(currentMcp));
    }
    if (parsed.pathname === '/api/v1/admin/mcp/token' && method === 'PATCH' && id === '.') {
      const body = JSON.parse(String(init?.body)) as { allowDirectBearer: boolean };
      currentMcp = {
        ...currentMcp,
        tokens: currentMcp.tokens.map((t) =>
          t.id === '.' ? { ...t, allowDirectBearer: body.allowDirectBearer } : t,
        ),
      };
      return Promise.resolve(Response.json(currentMcp));
    }
    if (parsed.pathname === '/api/v1/admin/mcp/token/rotate' && method === 'POST' && id === '.') {
      return new Promise<Response>((resolve) => {
        resolveRotateDot = resolve;
      });
    }
    if (parsed.pathname === '/api/v1/admin/mcp/token/rotate' && method === 'POST' && id === '..') {
      return new Promise<Response>((resolve) => {
        resolveRotateSecond = resolve;
      });
    }
    if (parsed.pathname === '/api/v1/admin/mcp/token' && method === 'DELETE' && id === '..') {
      currentMcp = {
        ...currentMcp,
        tokens: currentMcp.tokens.filter((t) => t.id !== '..'),
      };
      return Promise.resolve(Response.json(currentMcp));
    }
    throw new Error(`Unexpected request ${method} ${parsed.pathname}${parsed.search}`);
  });
  vi.stubGlobal('fetch', fetchMock);

  const onMcpUpdated = vi.fn((next: CatalogMcpStatus) => {
    currentMcp = next;
  });
  const onNotify = vi.fn();

  const { rerender } = render(
    <McpPanel mcp={currentMcp} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />,
  );

  // 1. Edit policy on "." legacy token (verifies WHATWG URL normalization preserves id=.).
  fireEvent.click(screen.getAllByRole('button', { name: '编辑策略' })[0]);
  fireEvent.click(screen.getByLabelText('允许静态 Bearer 直连'));
  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: '保存 Token 策略' }));
  });
  rerender(<McpPanel mcp={currentMcp} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />);

  // 2. Start rotating "." AND ".." before either rotation request resolves.
  fireEvent.click(screen.getAllByRole('button', { name: '轮换密钥' })[0]);
  fireEvent.click(screen.getByRole('button', { name: '确认轮换' }));
  expect(resolveRotateDot).not.toBeNull();

  fireEvent.click(screen.getAllByRole('button', { name: '轮换密钥' })[1]);
  fireEvent.click(screen.getByRole('button', { name: '确认轮换' }));
  expect(resolveRotateSecond).not.toBeNull();

  await act(async () => {
    resolveRotateDot?.(
      Response.json({
        tokenId: '.',
        plaintextToken: 'l4amcp_rotated_dot_secret',
        status: currentMcp,
      }),
    );
  });
  await act(async () => {
    resolveRotateSecond?.(
      Response.json({
        tokenId: '..',
        plaintextToken: 'l4amcp_rotated_dotdot_secret',
        status: currentMcp,
      }),
    );
  });

  // Both issued plaintext tokens remain visible simultaneously until individually dismissed.
  expect(screen.getAllByTestId('issued-mcp-token').map((el) => el.textContent)).toEqual([
    'l4amcp_rotated_dot_secret',
    'l4amcp_rotated_dotdot_secret',
  ]);

  // Dismiss only the first banner -> second banner remains visible.
  fireEvent.click(screen.getAllByRole('button', { name: '关闭提示' })[0]);
  expect(screen.getAllByTestId('issued-mcp-token').map((el) => el.textContent)).toEqual([
    'l4amcp_rotated_dotdot_secret',
  ]);

  // 3. Delete ".." legacy token -> succeeds without path collapsing and clears its banner.
  fireEvent.click(screen.getAllByRole('button', { name: '删除' })[1]);
  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: '确认删除' }));
  });
  expect(screen.queryAllByTestId('issued-mcp-token')).toHaveLength(0);
  expect(observedRequests).toEqual([
    { method: 'PATCH', pathname: '/api/v1/admin/mcp/token', id: '.' },
    { method: 'POST', pathname: '/api/v1/admin/mcp/token/rotate', id: '.' },
    { method: 'POST', pathname: '/api/v1/admin/mcp/token/rotate', id: '..' },
    { method: 'GET', pathname: '/api/v1/admin/mcp/status', id: null },
    { method: 'DELETE', pathname: '/api/v1/admin/mcp/token', id: '..' },
  ]);
});

it('preserves legacy client IDs and untouched long quota windows on unrelated saves', async () => {
  const mcp: CatalogMcpStatus = {
    ...DEFAULT_MCP_STATUS,
    config: {
      ...DEFAULT_MCP_STATUS.config,
      public: {
        ...DEFAULT_MCP_STATUS.config.public,
        quotas: [{ windowSecs: 604800, limit: 20 }],
      },
      clients: [
        { id: ' legacy client ', redirectUris: ['http://127.0.0.1/callback'] },
        { id: 'legacy client', redirectUris: ['http://localhost/callback'] },
      ],
    },
  };
  let savedConfig: unknown;
  vi.stubGlobal('fetch', vi.fn(async (_path: string, init?: RequestInit) => {
    savedConfig = JSON.parse(String(init?.body));
    return Response.json(mcp);
  }));
  render(<McpPanel mcp={mcp} onMcpUpdated={vi.fn()} onNotify={vi.fn()} />);

  const quotaWindow = screen.getByLabelText<HTMLInputElement>('Public 窗口 1 秒数');
  fireEvent.focus(quotaWindow);
  fireEvent.blur(quotaWindow);
  expect(quotaWindow.value).toBe('604800');

  fireEvent.change(screen.getByLabelText('MCP 服务显示名称（可选）'), {
    target: { value: 'New server name' },
  });
  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: '保存并热生效' }));
  });
  expect(savedConfig).toMatchObject({
    serverName: 'New server name',
    clients: mcp.config.clients,
    public: { quotas: [{ windowSecs: 604800, limit: 20 }] },
  });

  fireEvent.focus(quotaWindow);
  fireEvent.change(quotaWindow, { target: { value: '100000' } });
  fireEvent.blur(quotaWindow);
  expect(quotaWindow.value).toBe('86400');
});

it.each(['fails', 'changes the origin'])('reconciles token creation when a concurrent save %s', async (outcome) => {
  const initial: CatalogMcpStatus = {
    ...DEFAULT_MCP_STATUS,
    active: true,
    endpointUrl: 'https://catalog.example.com/mcp',
    config: { ...DEFAULT_MCP_STATUS.config, enabled: true, origin: 'https://catalog.example.com' },
  };
  const nextOrigin = 'https://new-catalog.example.com';
  const created: CatalogMcpStatus = {
    ...initial,
    tokens: [
      {
        id: 'new-reader',
        tokenSha256Prefix: 'abcdef123456',
        policyRevision: '"abcdef123456"',
        allowHybrid: false,
        allowImages: false,
        allowDirectBearer: true,
        maxResults: 20,
        maxPage: 20,
        quotas: [],
        activeGrants: 0,
      },
    ],
  };
  const authoritative = outcome === 'fails'
    ? created
    : {
        ...created,
        endpointUrl: `${nextOrigin}/mcp`,
        config: { ...created.config, origin: nextOrigin },
      };
  let resolveRefresh!: (response: Response) => void;
  const refreshResponse = new Promise<Response>((resolve) => { resolveRefresh = resolve; });
  let resolveCreate!: (response: Response) => void;
  let resolveSave!: (response: Response) => void;
  const createResponse = new Promise<Response>((resolve) => { resolveCreate = resolve; });
  const saveResponse = new Promise<Response>((resolve) => { resolveSave = resolve; });
  const fetchMock = vi.fn((path: string, init?: RequestInit) => {
    if (path === '/api/v1/admin/mcp/tokens' && init?.method === 'POST') return createResponse;
    if (path === '/api/v1/admin/config/mcp' && init?.method === 'PATCH') return saveResponse;
    if (path === '/api/v1/admin/mcp/status') return refreshResponse;
    throw new Error(`Unexpected request ${path}`);
  });
  vi.stubGlobal('fetch', fetchMock);
  const onMcpUpdated = vi.fn();
  const onNotify = vi.fn();
  const writeText = vi.fn(async (_content: string) => {});
  vi.stubGlobal('navigator', { clipboard: { writeText } });
  const { rerender } = render(<McpPanel mcp={initial} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />);

  fireEvent.click(screen.getByRole('button', { name: '新建专用 Token' }));
  fireEvent.change(screen.getByLabelText('Token 标识名（如 self、gemini-me、team）'), {
    target: { value: 'new-reader' },
  });
  fireEvent.click(screen.getByLabelText('允许静态 Bearer 直连（无需 OAuth 弹窗）'));
  fireEvent.click(screen.getByRole('button', { name: '生成并保存 Token' }));
  fireEvent.change(screen.getByLabelText('公开 HTTPS 源地址（必填，不含路径）'), {
    target: { value: nextOrigin },
  });
  fireEvent.change(screen.getByLabelText('MCP 服务显示名称（可选）'), {
    target: { value: 'Draft survives the failed save' },
  });
  fireEvent.click(screen.getByRole('button', { name: '保存并热生效' }));

  await act(async () => {
    resolveCreate(Response.json({
      tokenId: 'new-reader',
      plaintextToken: 'l4amcp_new_reader_secret',
      status: created,
    }));
  });
  expect(screen.getByTestId('issued-mcp-token').textContent).toBe('l4amcp_new_reader_secret');
  expect(onMcpUpdated).not.toHaveBeenCalled();
  expect(fetchMock).toHaveBeenCalledTimes(2);

  await act(async () => {
    resolveSave(outcome === 'fails'
      ? Response.json({ error: 'Config save failed' }, { status: 400 })
      : Response.json(authoritative));
  });
  expect(screen.queryByRole('button', { name: '复制 Bearer 直连 JSON' })).toBeNull();
  expect(onMcpUpdated).not.toHaveBeenCalled();
  if (outcome === 'fails') {
    expect(onNotify).toHaveBeenCalledWith('Config save failed', 'error');
    expect((screen.getByLabelText('MCP 服务显示名称（可选）') as HTMLInputElement).value)
      .toBe('Draft survives the failed save');
  }
  expect(fetchMock.mock.calls.map(([path]) => path)).toEqual([
    '/api/v1/admin/mcp/tokens',
    '/api/v1/admin/config/mcp',
    '/api/v1/admin/mcp/status',
  ]);
  await act(async () => {
    resolveRefresh(Response.json(authoritative));
  });
  expect(onMcpUpdated).toHaveBeenCalledExactlyOnceWith(authoritative);
  rerender(<McpPanel mcp={authoritative} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />);
  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: '复制 Bearer 直连 JSON' }));
  });
  const copied = JSON.parse(writeText.mock.calls[0][0]);
  expect(copied.mcpServers['left4addons-catalog']).toMatchObject({
    url: authoritative.endpointUrl,
    headers: { Authorization: 'Bearer l4amcp_new_reader_secret' },
  });
});


it.each(['lost rotation response', 'origin save timeout'])('verifies credentials after a %s', async (failure) => {
  const origin = 'https://catalog.example.com';
  const nextOrigin = 'https://new-catalog.example.com';
  const before: CatalogMcpStatus = {
    ...DEFAULT_MCP_STATUS,
    active: true,
    endpointUrl: `${origin}/mcp`,
    config: { ...DEFAULT_MCP_STATUS.config, enabled: true, origin },
    tokens: [{
      id: 'reader',
      tokenSha256Prefix: '111111111111',
      policyRevision: '"original"',
      allowHybrid: false,
      allowImages: false,
      allowDirectBearer: true,
      maxResults: 20,
      maxPage: 20,
      quotas: [],
      activeGrants: 0,
    }],
  };
  const rotating = failure === 'lost rotation response';
  const after: CatalogMcpStatus = rotating
    ? { ...before, tokens: [{ ...before.tokens[0], tokenSha256Prefix: '222222222222' }] }
    : { ...before, endpointUrl: `${nextOrigin}/mcp`, config: { ...before.config, origin: nextOrigin } };
  const plaintextToken = 'l4amcp_original_reader';
  let refreshes = 0;
  vi.stubGlobal('fetch', vi.fn(async (path: string) => {
    switch (path) {
      case '/api/v1/admin/mcp/tokens':
        return Response.json({ tokenId: 'reader', plaintextToken, status: before });
      case '/api/v1/admin/mcp/token/rotate?id=reader':
        throw new TypeError('Connection lost after rotation');
      case '/api/v1/admin/config/mcp':
        return new Response(null, { status: 504 });
      case '/api/v1/admin/mcp/status':
        refreshes += 1;
        return refreshes === 1 ? new Response(null, { status: 503 }) : Response.json(after);
      default:
        throw new Error(`Unexpected request ${path}`);
    }
  }));
  const onMcpUpdated = vi.fn();
  const onNotify = vi.fn();
  const writeText = vi.fn(async (_content: string) => {});
  vi.stubGlobal('navigator', { clipboard: { writeText } });
  const panel = (mcp: CatalogMcpStatus) => (
    <McpPanel mcp={mcp} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />
  );
  const { rerender } = render(panel({ ...before, tokens: [] }));

  fireEvent.click(screen.getByRole('button', { name: '新建专用 Token' }));
  fireEvent.change(screen.getByLabelText('Token 标识名（如 self、gemini-me、team）'), {
    target: { value: 'reader' },
  });
  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: '生成并保存 Token' }));
  });
  rerender(panel(before));
  expect(screen.getByRole('button', { name: '复制 Bearer 直连 JSON' })).toBeTruthy();
  onMcpUpdated.mockClear();
  fireEvent.click(screen.getByRole('tab', { name: '静态 Bearer 直连' }));

  if (rotating) {
    fireEvent.click(screen.getByRole('button', { name: '轮换密钥' }));
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: '确认轮换' }));
    });
  } else {
    fireEvent.change(screen.getByLabelText('公开 HTTPS 源地址（必填，不含路径）'), {
      target: { value: nextOrigin },
    });
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: '保存并热生效' }));
    });
  }

  const plaintextCopy = screen.getByRole<HTMLButtonElement>('button', { name: '复制明文 Token' });
  const guideCopy = screen.getByRole('button', { name: '复制 JSON' });
  expect(refreshes).toBe(1);
  expect(onMcpUpdated).not.toHaveBeenCalled();
  expect(plaintextCopy.disabled).toBe(true);
  expect(screen.queryByRole('button', { name: '复制 Bearer 直连 JSON' })).toBeNull();
  await act(async () => { fireEvent.click(guideCopy); });
  expect(writeText.mock.calls.at(-1)?.[0]).not.toContain(plaintextToken);

  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: '刷新状态' }));
  });
  expect(onMcpUpdated).toHaveBeenCalledExactlyOnceWith(after);
  rerender(panel(after));
  expect(plaintextCopy.disabled).toBe(rotating);
  if (rotating) {
    expect(screen.queryByRole('button', { name: '复制 Bearer 直连 JSON' })).toBeNull();
  } else {
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: '复制 Bearer 直连 JSON' }));
    });
    expect(JSON.parse(writeText.mock.calls.at(-1)![0]).mcpServers['left4addons-catalog'])
      .toMatchObject({ url: after.endpointUrl, headers: { Authorization: `Bearer ${plaintextToken}` } });
  }
});

it('sends the draft revision and requires a fresh draft after a stale save', async () => {
  const before: CatalogMcpStatus = {
    ...DEFAULT_MCP_STATUS,
    configRevision: '"before"',
    config: {
      ...DEFAULT_MCP_STATUS.config,
      public: { ...DEFAULT_MCP_STATUS.config.public, enabled: true },
    },
  };
  const current: CatalogMcpStatus = {
    ...DEFAULT_MCP_STATUS,
    configRevision: '"current"',
  };
  const saves: Array<{ revision: string | null; publicEnabled: boolean }> = [];
  const fetchMock = vi.fn(async (path: string, init?: RequestInit) => {
    if (path === '/api/v1/admin/mcp/status') return Response.json(current);
    expect(path).toBe('/api/v1/admin/config/mcp');
    const config = JSON.parse(String(init?.body)) as CatalogMcpStatus['config'];
    const revision = new Headers(init?.headers).get('If-Match');
    saves.push({ revision, publicEnabled: config.public.enabled });
    if (revision === before.configRevision) {
      return Response.json({ error: 'Stale settings' }, { status: 412 });
    }
    return Response.json({ ...current, config, configRevision: '"saved"' });
  });
  vi.stubGlobal('fetch', fetchMock);
  const onMcpUpdated = vi.fn();
  const onNotify = vi.fn();
  const { rerender } = render(
    <McpPanel mcp={before} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />,
  );

  const name = screen.getByLabelText<HTMLInputElement>('MCP 服务显示名称（可选）');
  const save = screen.getByRole<HTMLButtonElement>('button', { name: '保存并热生效' });
  fireEvent.change(name, { target: { value: 'Old draft' } });
  await act(async () => {
    fireEvent.click(save);
  });
  expect(onNotify).toHaveBeenCalledWith('Stale settings', 'error');
  expect(onMcpUpdated).toHaveBeenCalledExactlyOnceWith(current);
  rerender(<McpPanel mcp={current} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />);
  expect(name.value).toBe('Old draft');
  expect(save.disabled).toBe(true);

  fireEvent.click(screen.getByRole('button', { name: '放弃修改' }));
  fireEvent.change(name, { target: { value: 'Updated draft' } });
  await act(async () => {
    fireEvent.click(save);
  });
  expect(saves).toEqual([
    { revision: before.configRevision, publicEnabled: true },
    { revision: current.configRevision, publicEnabled: false },
  ]);
});

it('locks the token policy being saved while keeping other token drafts editable', async () => {
  const mcp: CatalogMcpStatus = {
    ...DEFAULT_MCP_STATUS,
    tokens: ['first-reader', 'second-reader'].map((id) => ({
      id,
      tokenSha256Prefix: 'abcdef123456',
      policyRevision: '"abcdef123456"',
      allowHybrid: false,
      allowImages: false,
      allowDirectBearer: false,
      maxResults: 20,
      maxPage: 20,
      quotas: [],
      activeGrants: 0,
    })),
  };
  let resolveSave!: (response: Response) => void;
  const response = new Promise<Response>((resolve) => { resolveSave = resolve; });
  const fetchMock = vi.fn((_path: string, _init?: RequestInit) => response);
  vi.stubGlobal('fetch', fetchMock);
  render(<McpPanel mcp={mcp} onMcpUpdated={vi.fn()} onNotify={vi.fn()} />);

  fireEvent.click(screen.getAllByRole('button', { name: '编辑策略' })[0]);
  fireEvent.click(screen.getByRole('button', { name: '保存 Token 策略' }));
  expect(new Headers(fetchMock.mock.calls[0][1]?.headers).get('If-Match'))
    .toBe(mcp.tokens[0].policyRevision);
  for (const control of [
    screen.getByLabelText('允许 Steam 混合检索'),
    screen.getByLabelText('允许读取预览图'),
    screen.getByLabelText('允许静态 Bearer 直连'),
    screen.getByLabelText('单页最多条数'),
    screen.getByLabelText('最大页码'),
    screen.getByRole('button', { name: '高配额 (60/分 · 240/5分)' }),
  ]) {
    expect(control.matches(':disabled')).toBe(true);
  }
  fireEvent.click(screen.getByRole('button', { name: '编辑策略' }));
  const bearerPermission = screen.getByLabelText<HTMLInputElement>('允许静态 Bearer 直连');
  expect(bearerPermission.matches(':disabled')).toBe(false);
  fireEvent.click(bearerPermission);

  await act(async () => {
    resolveSave(Response.json(mcp));
  });

  expect(screen.getByLabelText<HTMLInputElement>('允许静态 Bearer 直连').checked).toBe(true);
  expect(screen.getByRole('button', { name: '保存 Token 策略' }).matches(':disabled')).toBe(false);
});


it('loads and paginates dynamic client details only while the MCP panel is visible', async () => {
  const mcp: CatalogMcpStatus = { ...DEFAULT_MCP_STATUS, dynamicClientCount: 2 };
  const onMcpUpdated = vi.fn();
  const onNotify = vi.fn();
  let releaseFirstPage!: () => void;
  const firstPage = new Promise<void>((resolve) => { releaseFirstPage = resolve; });
  const fetchMock = vi.fn(async (path: string, _init?: RequestInit) => {
    const parsed = new URL(path, 'https://catalog.example');
    expect(parsed.pathname).toBe('/api/v1/admin/mcp/dynamic-clients');
    const page = Number(parsed.searchParams.get('page'));
    if (page === 1) await firstPage;
    return Response.json({
      clients: [{
        clientId: `dcr_client_${page}`,
        clientName: `Dynamic client ${page}`,
        redirectUris: [`https://client-${page}.example/callback`],
        activeGrants: 0,
      }],
      page,
      pageSize: 1,
      total: 2,
    });
  });
  vi.stubGlobal('fetch', fetchMock);
  const panel = (hidden: boolean, status = mcp) => (
    <McpPanel mcp={status} hidden={hidden} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />
  );
  const { rerender } = render(panel(true));
  expect(fetchMock).not.toHaveBeenCalled();

  rerender(panel(false));
  const signal = fetchMock.mock.calls[0][1]?.signal;
  expect(signal?.aborted).toBe(false);

  // A normal overview poll replaces the status object while the page is still loading.
  rerender(panel(false, { ...mcp }));
  expect(fetchMock).toHaveBeenCalledTimes(1);
  expect(signal?.aborted).toBe(false);
  await act(async () => {
    releaseFirstPage();
  });
  expect(screen.getByText('https://client-1.example/callback')).toBeTruthy();
  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: '下一页' }));
  });
  expect(screen.getByText('https://client-2.example/callback')).toBeTruthy();
  expect(screen.queryByText('https://client-1.example/callback')).toBeNull();

  rerender(panel(true, { ...mcp }));
  expect(fetchMock.mock.calls.map(([path]) => path)).toEqual([
    '/api/v1/admin/mcp/dynamic-clients?page=1',
    '/api/v1/admin/mcp/dynamic-clients?page=2',
  ]);
});


it('times out a stalled dynamic client poll and recovers on the next request', async () => {
  vi.useFakeTimers();
  const mcp: CatalogMcpStatus = { ...DEFAULT_MCP_STATUS, dynamicClientCount: 1 };
  const fetchMock = vi.fn((_path: string, init?: RequestInit) => {
    if (fetchMock.mock.calls.length === 2) {
      return Promise.resolve(Response.json({
        clients: [{
          clientId: 'dcr_client',
          clientName: 'Recovered client',
          redirectUris: ['https://client.example/callback'],
          activeGrants: 0,
        }],
        page: 1,
        pageSize: 25,
        total: 1,
      }));
    }
    return new Promise<Response>((_resolve, reject) => {
      const signal = init?.signal;
      signal?.addEventListener('abort', () => reject(signal.reason), { once: true });
    });
  });
  vi.stubGlobal('fetch', fetchMock);
  const panel = (hidden = false) => (
    <McpPanel mcp={mcp} hidden={hidden} onMcpUpdated={vi.fn()} onNotify={vi.fn()} />
  );
  const { rerender } = render(panel());
  expect(screen.getByText('正在加载动态客户端…')).toBeTruthy();

  await act(async () => { await vi.advanceTimersByTimeAsync(20_000); });
  expect(fetchMock.mock.calls[0][1]?.signal?.aborted).toBe(true);
  expect(screen.getByRole('alert').textContent).toBe('读取动态客户端超时');
  await act(async () => { await vi.advanceTimersByTimeAsync(8_000); });
  expect(fetchMock.mock.calls[1][1]?.signal?.aborted).toBe(false);
  expect(screen.getByText('Recovered client')).toBeTruthy();
  expect(screen.queryByRole('alert')).toBeNull();

  await act(async () => { await vi.advanceTimersByTimeAsync(8_000); });
  const pendingSignal = fetchMock.mock.calls[2][1]?.signal;
  rerender(panel(true));
  expect(pendingSignal?.aborted).toBe(true);
  await act(async () => { await vi.advanceTimersByTimeAsync(28_000); });
  expect(fetchMock).toHaveBeenCalledTimes(3);
});

it.each([
  { open: '轮换密钥', confirm: '确认轮换', path: '/api/v1/admin/mcp/token/rotate?id=reader', method: 'POST' },
  { open: '删除', confirm: '确认删除', path: '/api/v1/admin/mcp/token?id=reader', method: 'DELETE' },
])('keeps the original token revision through $confirm', async ({ open, confirm, path, method }) => {
  const before: CatalogMcpStatus = {
    ...DEFAULT_MCP_STATUS,
    tokens: [{
      id: 'reader',
      policyRevision: '"original"',
      tokenSha256Prefix: '111111111111',
      allowHybrid: false,
      allowImages: false,
      allowDirectBearer: true,
      maxResults: 20,
      maxPage: 20,
      quotas: [],
      activeGrants: 0,
    }],
  };
  const after = {
    ...before,
    tokens: [{
      ...before.tokens[0],
      policyRevision: '"replacement"',
      tokenSha256Prefix: '222222222222',
    }],
  };
  const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
    if (url === '/api/v1/admin/mcp/status') return Response.json(after);
    expect(url).toBe(path);
    expect(init?.method).toBe(method);
    expect(new Headers(init?.headers).get('If-Match')).toBe(before.tokens[0].policyRevision);
    return Response.json({ error: 'Token changed' }, { status: 412 });
  });
  vi.stubGlobal('fetch', fetchMock);
  const onMcpUpdated = vi.fn();
  const onNotify = vi.fn();
  const { rerender } = render(
    <McpPanel mcp={before} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />,
  );

  fireEvent.click(screen.getByRole('button', { name: open }));
  rerender(<McpPanel mcp={after} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />);
  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: confirm }));
  });

  expect(fetchMock.mock.calls.map(([url]) => url)).toEqual([path, '/api/v1/admin/mcp/status']);
  expect(onMcpUpdated).toHaveBeenCalledExactlyOnceWith(after);
  expect(onNotify).toHaveBeenCalledWith('Token changed', 'error');
  expect(screen.getByText('sha256:222222222222…')).toBeTruthy();
  expect(screen.queryByRole('button', { name: confirm })).toBeNull();
});


it('shows and saves the exact preview image size limit in bytes', async () => {
  const mcp: CatalogMcpStatus = {
    ...DEFAULT_MCP_STATUS,
    configRevision: '"initial"',
    config: { ...DEFAULT_MCP_STATUS.config, imageMaxBytes: 1_572_864 },
  };
  let savedLimit: number | undefined;
  vi.stubGlobal('fetch', vi.fn(async (path: string, init?: RequestInit) => {
    expect(path).toBe('/api/v1/admin/config/mcp');
    const config = JSON.parse(String(init?.body)) as CatalogMcpStatus['config'];
    savedLimit = config.imageMaxBytes;
    return Response.json({ ...mcp, config, configRevision: '"updated"' });
  }));
  render(<McpPanel mcp={mcp} onMcpUpdated={vi.fn()} onNotify={vi.fn()} />);

  const limit = screen.getByLabelText<HTMLInputElement>('单张预览图大小上限（字节）');
  expect(limit.value).toBe('1572864');
  fireEvent.change(limit, { target: { value: '2097152' } });
  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: '保存并热生效' }));
  });
  expect(savedLimit).toBe(2_097_152);
});
