// @vitest-environment node
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  formatBytes,
  getAdminSession,
  parseWorkshopIdsInput,
  updateSyncConfig,
} from './api';
import { createOverviewFixture, mockAdminFetch } from './testHelpers';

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
    const sync = createOverviewFixture().sync;
    const calls: Array<{ path: string; method?: string; csrf: string | null }> = [];
    mockAdminFetch({
      csrfToken: 'csrf-sync',
      extra: (path, init) => {
        calls.push({
          path,
          method: init?.method,
          csrf: new Headers(init?.headers).get('X-L4A-CSRF'),
        });
        if (path.endsWith('/admin/config/sync')) return Response.json(sync);
        return undefined;
      },
    });

    await getAdminSession();
    await updateSyncConfig(sync.config);

    expect(calls[0]).toMatchObject({
      path: '/api/v1/admin/config/sync',
      method: 'PATCH',
      csrf: 'csrf-sync',
    });
  });
});
