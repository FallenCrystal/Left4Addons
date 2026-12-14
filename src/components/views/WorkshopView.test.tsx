import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  IpcError,
  type SearchQuery,
  type SearchResponse,
  type WorkshopItemRecord,
} from '../../api/ipc';
import i18n, { setAppLanguage } from '../../i18n';
import { WorkshopView, type WorkshopViewProps } from './WorkshopView';

const NOOP = () => {};
const NOOP_ASYNC_NULL = async () => null;

function sampleRecord(id: number, overrides: Partial<WorkshopItemRecord> = {}): WorkshopItemRecord {
  return {
    workshopId: String(id),
    fileType: 'item',
    status: 'active',
    title: `Campaign ${id}`,
    description: 'Sample campaign description',
    tags: ['Campaigns'],
    previews: [],
    dependencies: [],
    collectionChildren: [],
    source: 'catalog_server',
    fetchedAt: '2026-11-24T00:00:00Z',
    ...overrides,
  };
}

function sampleCollection(source: WorkshopItemRecord['source'] = 'catalog_server'): WorkshopItemRecord {
  return sampleRecord(3499001245, {
    fileType: 'collection',
    title: 'Friday Coop Essential Pack',
    description: 'Curated co-op campaigns.',
    collectionChildren: ['2814104912'],
    source,
  });
}

function makeResponse(
  items: WorkshopItemRecord[],
  overrides: Partial<SearchResponse> = {},
): SearchResponse {
  return {
    items,
    total: items.length,
    page: 1,
    pageSize: 24,
    source: 'catalog_server',
    ...overrides,
  };
}

function renderWorkshop(
  onSearch: (query: SearchQuery) => Promise<SearchResponse>,
  overrides: Partial<WorkshopViewProps> = {},
) {
  return render(
    <WorkshopView
      addons={[]}
      collections={[]}
      liveDownloads={{}}
      onSearch={onSearch}
      onImportSubscribed={NOOP_ASYNC_NULL}
      onDownload={NOOP_ASYNC_NULL}
      onUpdate={NOOP_ASYNC_NULL}
      onCancelDownload={NOOP}
      onTrackCollection={NOOP_ASYNC_NULL}
      onOpenSourcesSettings={NOOP}
      onOpenExternal={NOOP}
      onNotify={NOOP}
      {...overrides}
    />,
  );
}

function getGroupButton(groupName: string, label: string): HTMLButtonElement {
  const group = screen.getByRole('group', { name: groupName });
  return Array.from(group.querySelectorAll('button')).find((btn) => btn.textContent === label)!;
}

function submitSearch(value: string) {
  const input = screen.getByPlaceholderText('Search Workshop, ID, or URL');
  fireEvent.change(input, { target: { value } });
  fireEvent.submit(input.closest('form')!);
}

function openSortMenu() {
  fireEvent.click(screen.getByRole('combobox', { name: 'Sort' }));
  return screen.getAllByRole('option');
}

describe('WorkshopView', () => {
  beforeEach(async () => {
    setAppLanguage('en');
    await i18n.changeLanguage('en');
  });

  afterEach(async () => {
    setAppLanguage('en');
    await i18n.changeLanguage('en');
    cleanup();
  });

  it('resets pagination to page 1 when UI language changes', async () => {
    const calls: SearchQuery[] = [];
    const onSearch = vi.fn(async (query: SearchQuery) => {
      calls.push(query);
      return makeResponse([sampleRecord(query.page ?? 1)], { total: 48, page: query.page ?? 1 });
    });

    renderWorkshop(onSearch);
    await waitFor(() => expect(calls.length).toBeGreaterThanOrEqual(1));
    expect(calls[0]).toMatchObject({ page: 1, language: 'en' });

    fireEvent.click(await screen.findByRole('button', { name: 'Next' }));
    await waitFor(() => expect(calls.some((c) => c.page === 2 && c.language === 'en')).toBe(true));

    const countBeforeLangSwitch = calls.length;
    await act(async () => {
      setAppLanguage('zh');
      await i18n.changeLanguage('zh');
    });

    await waitFor(() => {
      expect(
        calls.slice(countBeforeLangSwitch).some((c) => c.language === 'zh' && c.page === 1),
      ).toBe(true);
    });
    expect(
      calls.slice(countBeforeLangSwitch).some((c) => c.page === 2 && c.language === 'zh'),
    ).toBe(false);
  });

  it('keeps Previous pagination accessible on an empty page > 1', async () => {
    const onSearch = vi.fn(async (query: SearchQuery) => {
      const page = query.page ?? 1;
      return makeResponse(page === 1 ? [sampleRecord(101)] : [], { total: 48, page });
    });

    renderWorkshop(onSearch);
    await screen.findByText('Campaign 101');

    fireEvent.click(screen.getByRole('button', { name: 'Next' }));
    await screen.findByText('No matches');

    const prevBtn = screen.getByRole('button', { name: 'Previous' });
    expect(prevBtn.hasAttribute('disabled')).toBe(false);
    fireEvent.click(prevBtn);
    await screen.findByText('Campaign 101');
  });

  it('disables pagination while loading and ignores out-of-order stale responses', async () => {
    const resolvers: Array<(res: SearchResponse) => void> = [];
    const onSearch = vi.fn(
      () => new Promise<SearchResponse>((resolve) => resolvers.push(resolve)),
    );

    renderWorkshop(onSearch);
    await waitFor(() => expect(resolvers.length).toBe(1));
    await act(async () => resolvers[0](makeResponse([sampleRecord(1)], { total: 48 })));
    await screen.findByText('Campaign 1');

    // Start page 2 request (stays pending)
    fireEvent.click(screen.getByRole('button', { name: 'Next' }));
    await waitFor(() => expect(resolvers.length).toBe(2));
    expect(screen.getByRole('button', { name: 'Next' }).hasAttribute('disabled')).toBe(true);
    expect(screen.getByRole('button', { name: 'Previous' }).hasAttribute('disabled')).toBe(true);
    expect(screen.getByText('1 / 2')).toBeTruthy();

    // Submit a new query before page 2 finishes; resolve newer query first, then stale page 2.
    submitSearch('yama');
    await waitFor(() => expect(resolvers.length).toBe(3));

    await act(async () => resolvers[2](makeResponse([sampleRecord(999)])));
    await screen.findByText('Campaign 999');

    await act(async () => resolvers[1](makeResponse([sampleRecord(2)], { total: 48, page: 2 })));
    expect(screen.getByText('Campaign 999')).toBeTruthy();
    expect(screen.queryByText('Campaign 2')).toBeNull();
  });

  it('shows error details with Retry for transient errors and hides Retry for unsupported', async () => {
    let attempt = 0;
    const onSearch = vi.fn(async () => {
      attempt += 1;
      if (attempt === 1) throw new IpcError('network', 'Catalog server returned HTTP 502');
      if (attempt === 2) return makeResponse([sampleRecord(202)]);
      throw new IpcError('unsupported', 'Current source does not support search');
    });

    renderWorkshop(onSearch);
    await screen.findByText('Catalog server returned HTTP 502');
    fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
    await screen.findByText('Campaign 202');

    cleanup();
    renderWorkshop(onSearch);
    await screen.findByText('Search unavailable');
    expect(screen.getByText('You can still enter a Workshop ID or Steam link above')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Retry' })).toBeNull();
  });

  it('lets users switch to collection search and resets pagination to page 1', async () => {
    const calls: SearchQuery[] = [];
    const onTrackCollection = vi.fn(NOOP_ASYNC_NULL);
    const onSearch = vi.fn(async (query: SearchQuery) => {
      calls.push(query);
      if (query.fileType === 'collection') {
        return makeResponse([sampleCollection()], { page: query.page ?? 1 });
      }
      return makeResponse([sampleRecord(query.page ?? 1)], { total: 48, page: query.page ?? 1 });
    });

    renderWorkshop(onSearch, { onTrackCollection });
    await screen.findByText('Campaign 1');
    expect(calls[0].fileType).toBeUndefined();

    // Advance to page 2 on Items, then switch to Collection
    fireEvent.click(screen.getByRole('button', { name: 'Next' }));
    await screen.findByText('Campaign 2');

    fireEvent.click(getGroupButton('Content type', 'Collection'));
    await screen.findByText('Friday Coop Essential Pack');
    expect(calls.at(-1)).toMatchObject({ fileType: 'collection', page: 1 });

    // Switch back to Item and verify fileType omits explicit filter so bare collection IDs still work
    fireEvent.click(getGroupButton('Content type', 'Item'));
    await screen.findByText('Campaign 1');
    expect(calls.at(-1)?.fileType).toBeUndefined();
    expect(calls.at(-1)?.page).toBe(1);
  });

  it('recognizes Workshop IDs and Steam links in the single main search bar and clears stale filters', async () => {
    const calls: SearchQuery[] = [];
    const onSearch = vi.fn(async (query: SearchQuery) => {
      calls.push(query);
      return makeResponse([sampleRecord(2814104912)], { source: 'steam_web_api' });
    });

    renderWorkshop(onSearch);
    await screen.findByText('Campaign 2814104912');

    // Only one search textbox exists in WorkshopView
    expect(screen.getAllByRole('textbox')).toHaveLength(1);

    // Activate Collection tab + Weapons tag, then submit a short keyword number (1911) -> keeps tag
    fireEvent.click(getGroupButton('Content type', 'Collection'));
    fireEvent.click(screen.getByRole('button', { name: 'Weapons' }));

    submitSearch('1911');
    await waitFor(() => {
      expect(calls.at(-1)).toMatchObject({ query: '1911', tag: 'Weapons', fileType: 'collection' });
    });

    // Submitting a schemeless Steam Workshop link normalizes to https:// and clears stale tag/collection filters
    submitSearch('steamcommunity.com/sharedfiles/filedetails/?id=2814104912');
    await waitFor(() => {
      expect(calls.at(-1)).toMatchObject({
        query: 'https://steamcommunity.com/sharedfiles/filedetails/?id=2814104912',
      });
    });
    expect(calls.at(-1)?.tag).toBeUndefined();
    expect(calls.at(-1)?.fileType).toBeUndefined();
  });

  it('checks and displays item dependencies inside the Workshop card detail sheet', async () => {
    const onCheckDependencies = vi.fn(async (workshopId: string) => ({
      workshopId,
      authoritative: true,
      dependencies: [
        { workshopId: '5001', title: 'Base Textures Pack', required: true },
        { workshopId: '5002', title: 'Custom Soundscript Pack', required: true },
      ],
    }));
    const onDownload = vi.fn(NOOP_ASYNC_NULL);
    const onSearch = vi.fn(async () =>
      makeResponse([sampleRecord(5000)], { source: 'steam_web_api' }),
    );

    renderWorkshop(onSearch, { onCheckDependencies, onDownload });

    fireEvent.click(await screen.findByRole('button', { name: 'Campaign 5000' }));
    expect(onCheckDependencies).toHaveBeenCalledWith('5000', { silent: true });
    expect(await screen.findByText('Base Textures Pack')).toBeTruthy();
    expect(screen.getByText('Custom Soundscript Pack')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Download missing (2)' }));
    expect(onDownload).toHaveBeenCalledWith('5001', 'Base Textures Pack');
    expect(onDownload).toHaveBeenCalledWith('5002', 'Custom Soundscript Pack');
  });

  it('reflects Collection on SegmentedButton for untyped direct collection hits and surfaces Invalid Workshop ID on malformed direct inputs when unsupported', async () => {
    const calls: SearchQuery[] = [];
    const onSearch = vi.fn(async (query: SearchQuery) => {
      calls.push(query);
      if (query.query === 'https://steamcommunity.com/sharedfiles/filedetails/?id=3499001245') {
        if (query.fileType === 'item') return makeResponse([], { source: 'steam_web_api' });
        return makeResponse([sampleCollection('steam_web_api')], { source: 'steam_web_api' });
      }
      throw new IpcError('unsupported', 'Current source does not support search');
    });

    renderWorkshop(onSearch);
    await screen.findByText('Search unavailable');

    submitSearch('https://steamcommunity.com/sharedfiles/filedetails/?id=3499001245');
    await screen.findByText('Friday Coop Essential Pack');
    expect(calls.at(-1)?.fileType).toBeUndefined();

    const collectionBtn = getGroupButton('Content type', 'Collection');
    const itemBtn = getGroupButton('Content type', 'Item');
    expect(collectionBtn.getAttribute('aria-pressed')).toBe('true');

    // Clicking Item explicitly filters the direct URL with fileType='item'
    fireEvent.click(itemBtn);
    await screen.findByText('No matches');
    expect(calls.at(-1)?.fileType).toBe('item');

    // Malformed #0 and non-detail Steam URL show Invalid Workshop ID instead of generic Search unavailable
    submitSearch('#0');
    await screen.findByText('Invalid Workshop ID');
    expect(screen.getByText('You can still enter a Workshop ID or Steam link above')).toBeTruthy();

    submitSearch('https://steamcommunity.com/app/550/workshop/');
    await screen.findByText('Invalid Workshop ID');

    // Submitting an untyped direct ID from Collection tab resets SegmentedButton to Item and keeps Collection clickable
    fireEvent.click(collectionBtn);
    onSearch.mockImplementationOnce(async () => makeResponse([], { source: 'steam_web_api' }));
    submitSearch('2814104912');
    await screen.findByText('No matches');
    expect(itemBtn.getAttribute('aria-pressed')).toBe('true');

    onSearch.mockImplementationOnce(async (q) =>
      makeResponse(q.fileType === 'collection' ? [sampleRecord(2814104912)] : []),
    );
    fireEvent.click(collectionBtn);
    await screen.findByText('Campaign 2814104912');
    expect(calls.at(-1)?.fileType).toBe('collection');
  });

  it('lets users switch between Default, Steam, and Catalog search sources and resets incompatible sorts', async () => {
    const calls: SearchQuery[] = [];
    const onSearch = vi.fn(async (query: SearchQuery) => {
      calls.push(query);
      return makeResponse([sampleRecord(query.page ?? 1)], { total: 48, page: query.page ?? 1 });
    });

    renderWorkshop(onSearch);
    await screen.findByText('Campaign 1');
    expect(calls[0]?.searchSource).toBeUndefined();

    const defaultBtn = getGroupButton('Search source', 'Default');
    const steamBtn = getGroupButton('Search source', 'Steam');
    const catalogBtn = getGroupButton('Search source', 'Catalog');
    expect(defaultBtn.getAttribute('aria-pressed')).toBe('true');

    // Go to page 2, select local-only sort 'title', then switch to Steam -> resets page to 1 and sort to relevance
    fireEvent.click(screen.getByRole('button', { name: 'Next' }));
    await waitFor(() => expect(calls.at(-1)?.page).toBe(2));

    openSortMenu();
    fireEvent.click(screen.getByRole('option', { name: 'Title' }));
    await waitFor(() => expect(calls.at(-1)?.sort).toBe('title'));

    fireEvent.click(steamBtn);
    await waitFor(() => {
      expect(calls.at(-1)).toMatchObject({ searchSource: 'steam', page: 1 });
      expect(calls.at(-1)?.sort).toBeUndefined();
    });
    expect(steamBtn.getAttribute('aria-pressed')).toBe('true');

    const steamSortLabels = openSortMenu().map((opt) => opt.textContent?.trim());
    expect(steamSortLabels).toContain('Trending');
    expect(steamSortLabels).toContain('Top Rated');
    expect(steamSortLabels).not.toContain('Title');
    expect(steamSortLabels).not.toContain('Oldest Updated');

    // Choose Steam-only sort 'trend', then switch to Catalog -> resets sort to relevance
    fireEvent.click(screen.getByRole('option', { name: 'Trending' }));
    await waitFor(() => expect(calls.at(-1)?.sort).toBe('trend'));

    fireEvent.click(catalogBtn);
    await waitFor(() => {
      expect(calls.at(-1)).toMatchObject({ searchSource: 'catalog', page: 1 });
      expect(calls.at(-1)?.sort).toBeUndefined();
    });
    const catalogSortLabels = openSortMenu().map((opt) => opt.textContent?.trim());
    expect(catalogSortLabels).toContain('Title');
    expect(catalogSortLabels).toContain('Oldest Updated');
    expect(catalogSortLabels).not.toContain('Trending');
    expect(catalogSortLabels).not.toContain('Top Rated');
    fireEvent.click(screen.getByRole('combobox', { name: 'Sort' }));

    // Switching back to Default omits searchSource so catalog.toml default_source takes over
    fireEvent.click(defaultBtn);
    await waitFor(() => {
      expect(calls.at(-1)?.searchSource).toBeUndefined();
      expect(calls.at(-1)?.page).toBe(1);
    });
  });

  it('offers Switch to Catalog recovery when explicit Steam search fails and resets Steam-only sort', async () => {
    const calls: SearchQuery[] = [];
    const onSearch = vi.fn(async (query: SearchQuery) => {
      calls.push(query);
      if (query.searchSource === 'steam') {
        throw new IpcError('network', 'Steam search is temporarily unavailable');
      }
      return makeResponse([sampleRecord(query.searchSource === 'catalog' ? 777 : 1)]);
    });

    renderWorkshop(onSearch);
    await screen.findByText('Campaign 1');

    fireEvent.click(getGroupButton('Search source', 'Steam'));
    await screen.findByText('Steam search is temporarily unavailable');

    // Select Steam-only sort while in Steam error state to verify Switch to Catalog resets it
    openSortMenu();
    fireEvent.click(screen.getByRole('option', { name: 'Trending' }));
    await waitFor(() => expect(calls.at(-1)?.sort).toBe('trend'));

    fireEvent.click(await screen.findByRole('button', { name: 'Switch to Catalog' }));
    await screen.findByText('Campaign 777');
    expect(calls.at(-1)).toMatchObject({ searchSource: 'catalog', page: 1 });
    expect(calls.at(-1)?.sort).toBeUndefined();
  });
});
