// @vitest-environment node
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  formatBytes,
  getAdminSession,
  parseWorkshopIdsInput,
  updateSyncConfig,
} from './api';

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('catalog web console helpers', () => {
  it('extracts deduplicated Workshop IDs from mixed text and Steam URLs', () => {
    const raw = `
      https://steamcommunity.com/sharedfiles/filedetails/?id=2814104912
      2814105100, 2814104912; id=3499001245
    `;
    expect(parseWorkshopIdsInput(raw)).toEqual([
      '2814104912',
      '2814105100',
      '3499001245',
    ]);
  });

  it('formats byte sizes cleanly', () => {
    expect(formatBytes(undefined)).toBe('—');
    expect(formatBytes(0)).toBe('0 B');
    expect(formatBytes(1024)).toBe('1.0 KB');
    expect(formatBytes(486_539_264)).toBe('464.0 MB');
  });

  it('sends CSRF token on admin config PATCH requests', async () => {
    const calls: Array<{ path: string; method?: string; csrf: string | null }> = [];
    vi.stubGlobal(
      'fetch',
      vi.fn(async (path: string, init?: RequestInit) => {
        const headers = new Headers(init?.headers);
        calls.push({
          path,
          method: init?.method,
          csrf: headers.get('X-L4A-CSRF'),
        });
        if (path.endsWith('/auth/me')) {
          return Response.json({ authenticated: true, username: 'admin', csrfToken: 'csrf-sync' });
        }
        if (path.endsWith('/admin/config/sync')) {
          return Response.json({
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
          });
        }
        throw new Error(`Unexpected request ${path}`);
      }),
    );

    await getAdminSession();
    await updateSyncConfig({
      enableReadThrough: true,
      itemTtlSecs: 900,
      listingRecheckTtlSecs: 86_400,
      enableIncrementalSync: true,
      incrementalIntervalSecs: 180,
      incrementalPagesPerTick: 2,
      enableBackfill: false,
      backfillIntervalSecs: 15,
      backfillBatchSize: 50,
    });

    expect(calls[1]).toMatchObject({
      path: '/api/v1/admin/config/sync',
      method: 'PATCH',
      csrf: 'csrf-sync',
    });
  });
});
