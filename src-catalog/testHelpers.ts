import { act, cleanup, fireEvent } from '@testing-library/react';
import { afterEach, vi } from 'vitest';
import {
  DEFAULT_MCP_STATUS,
  type CatalogMcpStatus,
  type CatalogOverviewResponse,
  type WorkshopItemRecord,
} from './api';

export function setupCatalogTestAfterEach() {
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });
}

export function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

export async function actClick(target: Element) {
  await act(async () => {
    fireEvent.click(target);
  });
}

export async function actAdvanceTimers(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

export function createOverviewFixture(
  overrides: {
    syncConfig?: Partial<CatalogOverviewResponse['sync']['config']>;
    sync?: Partial<Omit<CatalogOverviewResponse['sync'], 'config'>>;
    steam?: Partial<CatalogOverviewResponse['steam']>;
  } = {},
): CatalogOverviewResponse {
  return {
    stats: {
      totalItems: 0,
      activeItems: 0,
      removedItems: 0,
      privateItems: 0,
      collectionsCount: 0,
      overriddenItems: 0,
      revisionsCount: 0,
      auditLogsCount: 0,
    },
    steam: {
      providerName: 'fixture',
      mode: 'anonymous',
      connectionState: 'connected',
      totalRequests: 0,
      failedRequests: 0,
      ...overrides.steam,
    },
    sync: {
      config: {
        enableReadThrough: true,
        itemTtlSecs: 900,
        listingRecheckTtlSecs: 86_400,
        enableIncrementalSync: true,
        incrementalIntervalSecs: 180,
        incrementalPagesPerTick: 2,
        enableBackfill: false,
        backfillIntervalSecs: 15,
        backfillBatchSize: 50,
        ...overrides.syncConfig,
      },
      incrementalRunning: false,
      lastIncrementalUpserted: 0,
      backfillRunning: false,
      backfillSyncedTotal: 0,
      ...overrides.sync,
    },
    configPath: null,
    bindAddr: '127.0.0.1:8787',
    dbPath: ':memory:',
  };
}

export function createMcpFixture(
  overrides: Partial<Omit<CatalogMcpStatus, 'config'>> & {
    config?: Partial<CatalogMcpStatus['config']>;
  } = {},
): CatalogMcpStatus {
  const { config, ...rest } = overrides;
  return {
    ...DEFAULT_MCP_STATUS,
    ...rest,
    config: {
      ...DEFAULT_MCP_STATUS.config,
      ...config,
    },
  };
}

export function createItemFixture(
  overrides: Partial<WorkshopItemRecord> = {},
): WorkshopItemRecord {
  return {
    workshopId: '4201',
    fileType: 'item',
    status: 'active',
    title: 'Saved title',
    tags: [],
    dependencies: [],
    collectionChildren: [],
    source: 'steam_kit',
    fetchedAt: '2026-01-01T00:00:00Z',
    ...overrides,
  };
}

export const BASE_MCP_SNAPSHOT = {
  configRevision: 'rev-1',
  config: {
    enabled: false,
    origin: 'https://catalog.example.com',
    toolDescriptions: {},
    allowImages: false,
    maxResults: 20,
    maxPage: 20,
    imageMaxBytes: 2097152,
  },
  active: false,
};

type FetchHandler = (path: string, init?: RequestInit) => Response | Promise<Response>;

export function mockAdminFetch(options: {
  csrfToken?: string;
  overview?: Record<string, unknown> | FetchHandler;
  extra?: (path: string, init?: RequestInit) => Response | Promise<Response> | undefined;
} = {}) {
  const fetchMock = vi.fn(async (path: string, init?: RequestInit) => {
    if (path.endsWith('/auth/me')) {
      return Response.json({
        authenticated: true,
        username: 'admin',
        ...(options.csrfToken ? { csrfToken: options.csrfToken } : {}),
      });
    }
    if (path.endsWith('/overview')) {
      if (typeof options.overview === 'function') {
        return (options.overview as FetchHandler)(path, init);
      }
      return Response.json(
        options.overview ?? { steam: { connectionState: 'connected', mode: 'anonymous' } },
      );
    }
    const handled = options.extra?.(path, init);
    if (handled !== undefined) return handled;
    throw new Error(`Unexpected request ${path}`);
  });
  vi.stubGlobal('fetch', fetchMock);
  return fetchMock;
}
