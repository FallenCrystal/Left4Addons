import { act, fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import type { CatalogOverviewResponse } from '../api';
import {
  actClick,
  createOverviewFixture,
  deferred,
  setupCatalogTestAfterEach,
} from '../testHelpers';
import { OverviewPanel } from './OverviewPanel';

setupCatalogTestAfterEach();

const overviewNode = (overview: CatalogOverviewResponse, onRefresh = vi.fn(async () => {})) => (
  <OverviewPanel
    overview={overview}
    onRefresh={onRefresh}
    onInspectItem={vi.fn()}
    onOpenSteamAuth={vi.fn()}
    onNotify={vi.fn()}
  />
);

it('keeps the recheck TTL editable and normalizes it on blur and save', async () => {
  const overview = createOverviewFixture();
  const fetchMock = vi.fn(async () => Response.json(overview.sync));
  vi.stubGlobal('fetch', fetchMock);
  render(overviewNode(overview));

  const input = screen.getByRole<HTMLInputElement>('textbox', {
    name: '目录可见性复查周期 (秒)',
  });
  for (const value of ['', '3', '36', '360', '3600']) {
    fireEvent.change(input, { target: { value } });
    expect(input.value).toBe(value);
  }

  await actClick(screen.getByRole('button', { name: '保存策略' }));
  expect(fetchMock).toHaveBeenCalledWith(
    '/api/v1/admin/config/sync',
    expect.objectContaining({
      method: 'PATCH',
      body: JSON.stringify({ ...overview.sync.config, listingRecheckTtlSecs: 3600 }),
    }),
  );

  fireEvent.change(input, { target: { value: '3' } });
  expect(input.value).toBe('3');
  fireEvent.blur(input);
  expect(input.value).toBe('60');

  // Whitespace-only input falls back to current TTL instead of clamping `Number('   ') === 0` to 60.
  const saveBtn = screen.getByRole<HTMLButtonElement>('button', { name: '保存策略' });
  fireEvent.change(input, { target: { value: '86400' } });
  expect(saveBtn.disabled).toBe(true);
  fireEvent.blur(input);
  expect(input.value).toBe('86400');

  fireEvent.change(input, { target: { value: '   ' } });
  expect(saveBtn.disabled).toBe(true);
  fireEvent.blur(input);
  expect(input.value).toBe('86400');
});

it.each([false, true])(
  'preserves concurrent TTL edits while saving with blur set to %s',
  async (blurred) => {
    const overview = createOverviewFixture();
    const save = deferred<Response>();
    const fetchMock = vi.fn(() => save.promise);
    vi.stubGlobal('fetch', fetchMock);

    render(overviewNode(overview));

    const input = screen.getByRole<HTMLInputElement>('textbox', {
      name: '目录可见性复查周期 (秒)',
    });
    fireEvent.change(input, { target: { value: '3600' } });
    if (blurred) fireEvent.blur(input);
    fireEvent.click(screen.getByRole('button', { name: '保存策略' }));
    expect(fetchMock).toHaveBeenCalledTimes(1);

    // Edit again while the first PATCH request is still pending.
    fireEvent.change(input, { target: { value: '7200' } });
    if (blurred) fireEvent.blur(input);
    expect(input.value).toBe('7200');

    await act(async () => {
      save.resolve(Response.json(overview.sync));
    });
    expect(input.value).toBe('7200');
  },
);

it('preserves committed listingRecheckTtlSecs when another sync field is edited while save is in flight', async () => {
  const initialOverview = createOverviewFixture();
  const firstSave = deferred<Response>();
  const savedPayloads: unknown[] = [];
  vi.stubGlobal(
    'fetch',
    vi.fn((_url: string, init?: RequestInit) => {
      savedPayloads.push(JSON.parse(String(init?.body)));
      return savedPayloads.length === 1
        ? firstSave.promise
        : Promise.resolve(Response.json(initialOverview.sync));
    }),
  );

  const onRefresh = vi.fn(async () => {});
  const { rerender } = render(overviewNode(initialOverview, onRefresh));

  const recheckInput = screen.getByRole<HTMLInputElement>('textbox', {
    name: '目录可见性复查周期 (秒)',
  });
  fireEvent.change(recheckInput, { target: { value: '3600' } });
  fireEvent.click(screen.getByRole('button', { name: '保存策略' }));

  // While saving listingRecheckTtlSecs=3600, concurrently toggle Read-Through before onRefresh returns.
  const readThroughToggle = screen.getByRole('switch', {
    name: 'Read-Through 穿透缓存与过期刷新',
  });
  fireEvent.click(readThroughToggle);
  expect(readThroughToggle.getAttribute('aria-checked')).toBe('false');

  const updatedOverview = createOverviewFixture({ syncConfig: { listingRecheckTtlSecs: 3600 } });
  await act(async () => {
    firstSave.resolve(Response.json(updatedOverview.sync));
    rerender(overviewNode(updatedOverview, onRefresh));
  });

  expect(recheckInput.value).toBe('3600');
  expect(readThroughToggle.getAttribute('aria-checked')).toBe('false');

  await actClick(screen.getByRole('button', { name: '保存策略' }));
  expect(savedPayloads[1]).toMatchObject({
    enableReadThrough: false,
    listingRecheckTtlSecs: 3600,
  });
});
