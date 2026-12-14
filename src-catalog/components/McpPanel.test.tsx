import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { DEFAULT_MCP_STATUS, type CatalogMcpStatus } from '../api';
import { McpPanel } from './McpPanel';

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it('saves MCP configuration including image toggle, instructions, and tool descriptions', async () => {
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
    },
  };
  let savedBody: unknown = null;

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
    throw new Error(`Unexpected request ${path}`);
  });
  vi.stubGlobal('fetch', fetchMock);

  const onMcpUpdated = vi.fn((next: CatalogMcpStatus) => {
    latestMcp = next;
  });
  const onNotify = vi.fn();

  render(<McpPanel mcp={latestMcp} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />);

  fireEvent.click(screen.getByLabelText('启用 MCP 服务'));
  fireEvent.click(screen.getByLabelText('暴露预览图抓取工具'));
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
    allowHybrid: true,
    allowImages: true,
    maxResults: 20,
    maxPage: 20,
  });
  expect(onMcpUpdated).toHaveBeenCalledTimes(1);
});

it('copies authless MCP JSON config, guards stale refresh races, and keeps numeric inputs mounted', async () => {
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
    },
  };

  const fetchMock = vi.fn((path: string, init?: RequestInit) => {
    if (path.endsWith('/api/v1/admin/mcp/status')) {
      return new Promise<Response>((resolve) => {
        resolveRefresh = resolve;
      });
    }
    if (path.endsWith('/api/v1/admin/config/mcp') && init?.method === 'PATCH') {
      return new Promise<Response>((resolve) => {
        resolveSave = resolve;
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

  // Copy MCP JSON snippet without Authorization headers.
  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: '复制 JSON' }));
  });
  const copied = JSON.parse(writeText.mock.calls.at(-1)?.[0] ?? '{}');
  expect(copied).toEqual({
    mcpServers: {
      'left4addons-catalog': {
        url: 'https://active-catalog.example.com/mcp',
      },
    },
  });

  // Keep BoundedIntInput mounted across multi-digit edits.
  const resultsInput = screen.getByLabelText<HTMLInputElement>('单页最多条数 (1–100)');
  resultsInput.focus();
  fireEvent.focus(resultsInput);
  fireEvent.change(resultsInput, { target: { value: '5' } });
  expect(screen.getByLabelText('单页最多条数 (1–100)')).toBe(resultsInput);
  fireEvent.change(resultsInput, { target: { value: '50' } });
  expect(resultsInput.value).toBe('50');
  fireEvent.blur(resultsInput);

  // Start a manual refresh that resolves while Save is in flight; stale GET must not overwrite Save.
  const staleSnapshot = currentMcp;
  fireEvent.change(screen.getByLabelText('MCP 服务显示名称（可选）'), {
    target: { value: 'Saved Catalog Name' },
  });

  fireEvent.click(screen.getByRole('button', { name: '刷新状态' }));
  expect(resolveRefresh).not.toBeNull();

  fireEvent.click(screen.getByRole('button', { name: '保存并热生效' }));
  expect(resolveSave).not.toBeNull();
  const refreshBtn = screen.getByRole<HTMLButtonElement>('button', { name: '刷新状态' });
  expect(refreshBtn.disabled).toBe(true);

  await act(async () => {
    resolveRefresh?.(Response.json(staleSnapshot));
  });
  expect(onMcpUpdated).not.toHaveBeenCalled();

  const committedSnapshot: CatalogMcpStatus = {
    ...currentMcp,
    config: {
      ...currentMcp.config,
      serverName: 'Saved Catalog Name',
      maxResults: 50,
    },
  };
  await act(async () => {
    resolveSave?.(Response.json(committedSnapshot));
  });
  expect(onMcpUpdated).toHaveBeenCalledExactlyOnceWith(committedSnapshot);
  rerender(<McpPanel mcp={currentMcp} onMcpUpdated={onMcpUpdated} onNotify={onNotify} />);
  expect(
    screen.getByLabelText<HTMLInputElement>('MCP 服务显示名称（可选）').value,
  ).toBe('Saved Catalog Name');
  expect(refreshBtn.disabled).toBe(false);
});

it('sends the draft revision and requires a fresh draft after a stale save', async () => {
  const before: CatalogMcpStatus = {
    ...DEFAULT_MCP_STATUS,
    configRevision: '"before"',
    config: {
      ...DEFAULT_MCP_STATUS.config,
      allowImages: true,
    },
  };
  const current: CatalogMcpStatus = {
    ...DEFAULT_MCP_STATUS,
    configRevision: '"current"',
  };
  const saves: Array<{ revision: string | null; allowImages: boolean }> = [];
  const fetchMock = vi.fn(async (path: string, init?: RequestInit) => {
    if (path === '/api/v1/admin/mcp/status') return Response.json(current);
    expect(path).toBe('/api/v1/admin/config/mcp');
    const config = JSON.parse(String(init?.body)) as CatalogMcpStatus['config'];
    const revision = new Headers(init?.headers).get('If-Match');
    saves.push({ revision, allowImages: config.allowImages });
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
    { revision: before.configRevision, allowImages: true },
    { revision: current.configRevision, allowImages: false },
  ]);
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
