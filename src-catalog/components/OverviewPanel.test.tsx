import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { DEFAULT_FILTER_STATUS, type CatalogOverviewResponse } from '../api';
import { OverviewPanel } from './OverviewPanel';

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

it('keeps the recheck TTL editable and normalizes it on blur and save', async () => {
  const overview: CatalogOverviewResponse = {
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
      },
      incrementalRunning: false,
      lastIncrementalUpserted: 0,
      backfillRunning: false,
      backfillSyncedTotal: 0,
    },
    filter: DEFAULT_FILTER_STATUS,
    configPath: null,
    bindAddr: '127.0.0.1:8787',
    dbPath: ':memory:',
  };
  const fetchMock = vi.fn(async () => Response.json(overview.sync));
  vi.stubGlobal('fetch', fetchMock);
  render(
    <OverviewPanel
      overview={overview}
      onRefresh={vi.fn(async () => {})}
      onInspectItem={vi.fn()}
      onOpenSteamAuth={vi.fn()}
      onNotify={vi.fn()}
    />,
  );

  const input = screen.getByRole<HTMLInputElement>('spinbutton', {
    name: '目录可见性复查周期 (秒)',
  });
  for (const value of ['', '3', '36', '360', '3600']) {
    fireEvent.change(input, { target: { value } });
    expect(input.value).toBe(value);
  }

  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: '保存策略' }));
  });
  expect(fetchMock).toHaveBeenCalledWith('/api/v1/admin/config/sync', expect.objectContaining({
    method: 'PATCH',
    body: JSON.stringify({ ...overview.sync.config, listingRecheckTtlSecs: 3600 }),
  }));

  fireEvent.change(input, { target: { value: '3' } });
  expect(input.value).toBe('3');
  fireEvent.blur(input);
  expect(input.value).toBe('60');
});
