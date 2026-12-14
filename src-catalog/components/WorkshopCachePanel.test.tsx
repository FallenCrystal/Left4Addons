import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { WorkshopCachePanel } from './WorkshopCachePanel';

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

it('filters cached items with shared Select, paginates with PaginationBar, and opens inspector on row click', async () => {
  const requests: string[] = [];
  const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    requests.push(url);
    const params = new URL(url, 'http://localhost').searchParams;
    const page = Number(params.get('page') ?? '1');
    return Response.json({
      total: 30,
      page,
      pageSize: 25,
      items: [
        {
          workshopId: page === 1 ? '4201' : '4202',
          fileType: 'addon',
          status: page === 1 ? 'active' : 'removed',
          title: page === 1 ? 'Campaign Alpha' : 'Archived Mod',
          creatorName: 'Mapper',
          fileSize: 1024,
          timeUpdated: 1_700_000_000,
          tags: [],
          dependencies: [],
          collectionChildren: [],
          source: 'steam',
        },
      ],
    });
  });
  vi.stubGlobal('fetch', fetchMock);

  const onInspectItem = vi.fn();
  await act(async () => {
    render(<WorkshopCachePanel onInspectItem={onInspectItem} onNotify={vi.fn()} />);
  });

  expect(screen.getByText('Campaign Alpha')).toBeTruthy();

  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name: '下一页' }));
  });
  expect(screen.getByText('Archived Mod')).toBeTruthy();
  expect(requests.some((u) => u.includes('page=2'))).toBe(true);

  fireEvent.click(screen.getByText('Archived Mod'));
  expect(onInspectItem).toHaveBeenCalledWith('4202');

  await act(async () => {
    fireEvent.click(screen.getByLabelText('状态筛选'));
  });
  await act(async () => {
    fireEvent.click(screen.getByRole('option', { name: 'Removed (下架墓碑)' }));
  });
  expect(requests.some((u) => u.includes('status=removed') && u.includes('page=1'))).toBe(true);

  fireEvent.click(screen.getByText('Campaign Alpha'));
  expect(onInspectItem).toHaveBeenCalledWith('4201');
});
