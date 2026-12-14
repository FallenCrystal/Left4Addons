import { act, fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { App } from './App';
import {
  BASE_MCP_SNAPSHOT,
  actAdvanceTimers,
  actClick,
  createItemFixture,
  deferred,
  mockAdminFetch,
  setupCatalogTestAfterEach,
} from './testHelpers';

vi.mock('./components/OverviewPanel', () => ({
  OverviewPanel: ({ onInspectItem }: { onInspectItem: (id: string) => void }) => (
    <button onClick={() => onInspectItem('4201')}>Inspect item</button>
  ),
}));

setupCatalogTestAfterEach();

async function renderApp() {
  await act(async () => {
    render(<App />);
  });
}

it('keeps the override draft and audit reason when the overview polls', async () => {
  vi.useFakeTimers();
  const detail = { item: createItemFixture(), revisions: [] };
  const fetchMock = mockAdminFetch({
    extra: (path) => (path.endsWith('/items/4201') ? Response.json(detail) : undefined),
  });

  await renderApp();
  await actClick(screen.getByRole('button', { name: 'Inspect item' }));

  const reason = screen.getByPlaceholderText<HTMLInputElement>('如：上游误删，锁定历史元数据与依赖边');
  fireEvent.change(reason, { target: { value: 'Draft audit reason' } });
  fireEvent.change(screen.getByDisplayValue('Saved title'), { target: { value: 'Draft title' } });

  await actAdvanceTimers(8000);

  expect(reason.value).toBe('Draft audit reason');
  expect(screen.getByDisplayValue('Draft title')).toBeTruthy();
  const count = (suffix: string) =>
    fetchMock.mock.calls.filter(([path]) => path.endsWith(suffix)).length;
  expect(count('/overview')).toBe(2);
  expect(count('/items/4201')).toBe(1);
});

it('keeps the console open on a failed logout and lets the admin retry', async () => {
  let logoutAttempts = 0;
  mockAdminFetch({
    csrfToken: 'fixture-csrf',
    extra: (path, init) => {
      if (!path.endsWith('/auth/logout')) return undefined;
      expect(new Headers(init?.headers).get('X-L4A-CSRF')).toBe('fixture-csrf');
      if (++logoutAttempts === 1) throw new Error('Offline');
      return Response.json({ ok: true });
    },
  });

  await renderApp();
  const logout = screen.getByRole('button', { name: '退出 (admin)' });
  await actClick(logout);
  expect(screen.getByRole('status').textContent).toContain('退出未完成，请重试');
  expect(screen.getByRole('button', { name: '退出 (admin)' })).toBeTruthy();

  await actClick(logout);
  expect(logoutAttempts).toBe(2);
  expect(screen.queryByRole('button', { name: '退出 (admin)' })).toBeNull();
});

it('reloads overrides on unlock and can explicitly clear a cached download URL', async () => {
  const oldUrl = 'https://example.test/old.vpk';
  const newUrl = 'https://example.test/new.vpk';
  const locked = {
    item: createItemFixture({
      title: 'Override',
      dependencies: [{ workshopId: '4202', required: true }],
      fileUrl: oldUrl,
    }),
    isAdminOverride: true,
    revisions: [],
  };
  const unlocked = {
    ...locked,
    isAdminOverride: false,
    item: {
      ...locked.item,
      title: 'Fresh title',
      fileUrl: newUrl,
      dependencies: [{ workshopId: '4203', required: true }],
    },
  };
  let overridePayload: unknown;
  mockAdminFetch({
    extra: (path, init) => {
      if (path.endsWith('/items/4201/override')) {
        if (init?.method === 'DELETE') return Response.json(unlocked);
        if (typeof init?.body === 'string') {
          overridePayload = JSON.parse(init.body);
          return Response.json(unlocked.item);
        }
      }
      if (path.endsWith('/items/4201')) return Response.json(locked);
      return undefined;
    },
  });

  await renderApp();
  await actClick(screen.getByRole('button', { name: 'Inspect item' }));
  expect(screen.getByDisplayValue(oldUrl)).toBeTruthy();
  await actClick(screen.getByRole('button', { name: '解除覆写锁定' }));

  expect(screen.getByDisplayValue('Fresh title')).toBeTruthy();
  fireEvent.change(screen.getByDisplayValue(newUrl), { target: { value: '' } });
  await actClick(screen.getByRole('button', { name: '保存并锁定覆写' }));
  expect(overridePayload).toMatchObject({
    fileUrl: '',
    dependencies: [{ workshopId: '4203', required: true }],
  });
});

it('pauses overview polling while hidden, refreshes on visibility restore, and skips overlapping timer ticks', async () => {
  vi.useFakeTimers();
  let visibility: DocumentVisibilityState = 'visible';
  Object.defineProperty(document, 'visibilityState', {
    configurable: true,
    get: () => visibility,
  });

  let overviewCalls = 0;
  const slowOverview = deferred<Response>();
  mockAdminFetch({
    overview: () => {
      overviewCalls += 1;
      if (overviewCalls === 2) return slowOverview.promise;
      return Response.json({ steam: { connectionState: 'connected', mode: 'anonymous' } });
    },
  });

  try {
    await renderApp();
    expect(overviewCalls).toBe(1);

    // Hide the tab: multiple 8s intervals must not trigger background /overview fetches.
    visibility = 'hidden';
    document.dispatchEvent(new Event('visibilitychange'));
    await actAdvanceTimers(24000);
    expect(overviewCalls).toBe(1);

    // Becoming visible immediately starts an overview refresh (#2, held pending).
    visibility = 'visible';
    await act(async () => {
      document.dispatchEvent(new Event('visibilitychange'));
    });
    expect(overviewCalls).toBe(2);

    // While poll #2 is still in flight, subsequent 8s ticks must NOT stack duplicate polls.
    await actAdvanceTimers(16000);
    expect(overviewCalls).toBe(2);

    // Once poll #2 settles, the next 8s interval polls normally again (#3).
    await act(async () => {
      slowOverview.resolve(
        Response.json({ steam: { connectionState: 'connected', mode: 'anonymous' } }),
      );
    });
    await actAdvanceTimers(8000);
    expect(overviewCalls).toBe(3);
  } finally {
    Object.defineProperty(document, 'visibilityState', {
      configurable: true,
      get: () => 'visible',
    });
  }
});

it('resumes overview polling after a stalled request reaches its deadline', async () => {
  vi.useFakeTimers();
  let overviewCalls = 0;
  let stalledSignal: AbortSignal | null | undefined;
  mockAdminFetch({
    overview: (_path, init) => {
      if (++overviewCalls === 2) {
        stalledSignal = init?.signal;
        return new Promise<Response>((_, reject) => {
          stalledSignal?.addEventListener('abort', () => reject(stalledSignal?.reason), {
            once: true,
          });
        });
      }
      return Response.json({ steam: { connectionState: 'connected', mode: 'anonymous' } });
    },
  });

  await renderApp();
  await actAdvanceTimers(24_000);
  expect(overviewCalls).toBe(2);
  expect(stalledSignal?.aborted).toBe(false);

  await actAdvanceTimers(8_000);
  expect(stalledSignal?.aborted).toBe(true);
  expect(overviewCalls).toBe(3);
});

it('starts a fresh overview poll when an in-flight poll is superseded by a config update', async () => {
  vi.useFakeTimers();
  let overviewCalls = 0;
  const staleOverview = deferred<Response>();

  mockAdminFetch({
    csrfToken: 'csrf-tok',
    overview: () => {
      overviewCalls += 1;
      if (overviewCalls === 2) return staleOverview.promise;
      return Response.json({
        steam: { connectionState: 'connected', mode: 'anonymous' },
        mcp: BASE_MCP_SNAPSHOT,
      });
    },
    extra: (path, init) => {
      if (path.endsWith('/admin/config/mcp') && init?.method === 'PATCH') {
        return Response.json({ ...BASE_MCP_SNAPSHOT, config: JSON.parse(String(init.body)) });
      }
      return undefined;
    },
  });

  await renderApp();
  expect(overviewCalls).toBe(1);

  // Start poll #2 at t = 8s (remains pending).
  await actAdvanceTimers(8_000);
  expect(overviewCalls).toBe(2);

  // Supersede poll #2 via McpPanel config save (`handleMcpUpdated` advances overviewEpochRef).
  await actClick(screen.getByRole('button', { name: 'MCP 接入' }));
  fireEvent.change(screen.getByLabelText('MCP 服务显示名称（可选）'), {
    target: { value: 'Catalog MCP' },
  });
  await actClick(screen.getByRole('button', { name: '保存并热生效' }));

  // Next 8s tick must NOT wait on superseded poll #2.
  await actAdvanceTimers(8_000);
  expect(overviewCalls).toBe(3);

  await act(async () => {
    staleOverview.resolve(
      Response.json({
        steam: { connectionState: 'disconnected', mode: 'anonymous' },
        mcp: BASE_MCP_SNAPSHOT,
      }),
    );
  });
});

it('opens the console shell immediately during startup migration and recovers automatically when overview becomes ready', async () => {
  vi.useFakeTimers();
  let overviewCalls = 0;
  const migrationResp = (error: string) =>
    Response.json({ starting: true, error }, { status: 503 });

  mockAdminFetch({
    overview: () => {
      overviewCalls += 1;
      if (overviewCalls === 1) return migrationResp('数据库正在执行启动迁移：正在校验全文检索索引…');
      if (overviewCalls === 2) return migrationResp('数据库正在执行启动迁移：正在预热目录统计缓存…');
      return Response.json({ steam: { connectionState: 'connected', mode: 'anonymous' } });
    },
  });

  await renderApp();

  // Console navigation and logout button render immediately without hanging on session init.
  expect(screen.getByRole('button', { name: '退出 (admin)' })).toBeTruthy();
  expect(screen.getByRole('button', { name: '立即刷新' })).toBeTruthy();
  expect(screen.getByText('服务状态暂未就绪')).toBeTruthy();
  expect(screen.getByText('数据库正在执行启动迁移：正在校验全文检索索引…')).toBeTruthy();
  expect(screen.queryByRole('status')).toBeNull();

  // 3s bootstrap retry updates the live migration phase.
  await actAdvanceTimers(3_000);
  expect(overviewCalls).toBe(2);
  expect(screen.getByText('数据库正在执行启动迁移：正在预热目录统计缓存…')).toBeTruthy();

  // Next 3s bootstrap retry transitions seamlessly into OverviewPanel.
  await actAdvanceTimers(3_000);
  expect(overviewCalls).toBe(3);
  expect(screen.getByRole('button', { name: 'Inspect item' })).toBeTruthy();
});

it('switches to MCP tab and preserves unsaved MCP draft across overview polls', async () => {
  vi.useFakeTimers();
  mockAdminFetch({
    overview: {
      steam: { connectionState: 'connected', mode: 'anonymous' },
      mcp: BASE_MCP_SNAPSHOT,
    },
  });

  await renderApp();
  await actClick(screen.getByRole('button', { name: 'MCP 接入' }));

  const nameInput = screen.getByLabelText<HTMLInputElement>('MCP 服务显示名称（可选）');
  fireEvent.change(nameInput, { target: { value: '自定义工坊 MCP' } });

  await actAdvanceTimers(8_000);

  expect(nameInput.value).toBe('自定义工坊 MCP');
  expect(screen.getByText('有未保存修改')).toBeTruthy();
});
