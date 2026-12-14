import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { setAppLanguage } from './i18n';
import { previewEngine } from './api/previewStore';
import { App } from './App';
import { invokeMock, setTauriMode, setupAppTestHooks } from './test/appHarness';

vi.mock('@tauri-apps/api/core', async () => (await import('./test/appHarness')).tauriCoreMock);
vi.mock('@tauri-apps/api/window', async () => (await import('./test/appHarness')).tauriWindowMock);
vi.mock('@tauri-apps/api/event', async () => (await import('./test/appHarness')).tauriEventMock);

describe('Left4Addons v2 — Library & detail flows', () => {
  setupAppTestHooks();

  it('renders library items, searches directly by map ID without a Map toggle, and navigates across all 5 M3 rail destinations', async () => {
    render(<App />);

    const workspace = within(screen.getByRole('main'));
    const rail = within(screen.getByRole('navigation', { name: 'Primary' }));
    expect(await workspace.findByText('Chernobyl: Chapter One')).toBeTruthy();
    expect(workspace.queryByRole('button', { name: 'Map' })).toBeNull();

    const libSearch = workspace.getByPlaceholderText('Title, author, ID, map ID, filename');
    fireEvent.change(libSearch, { target: { value: 'l4d2_chernobyl_01.bsp' } });
    expect(workspace.getByText('Chernobyl: Chapter One')).toBeTruthy();
    expect(workspace.queryByText('Yama Campaign Remastered')).toBeNull();
    fireEvent.change(libSearch, { target: { value: '' } });

    fireEvent.click(rail.getByRole('button', { name: 'Organize' }));
    const treeNav = within(
      await workspace.findByRole('navigation', { name: 'Folder tree navigation' }),
    );
    expect(treeNav.getByRole('button', { name: /All Addons/ })).toBeTruthy();
    expect(treeNav.getByRole('button', { name: /Unorganized/ })).toBeTruthy();
    expect(treeNav.getByRole('button', { name: /Bundles/ })).toBeTruthy();
    expect(treeNav.getByRole('button', { name: /Campaigns/ })).toBeTruthy();
    expect(treeNav.getByRole('button', { name: /Profiles/ })).toBeTruthy();
    expect(treeNav.getByRole('button', { name: /Collections/ })).toBeTruthy();

    fireEvent.click(rail.getByRole('button', { name: /Reconcile/ }));
    expect((await workspace.findAllByText('Dummy Overwritten')).length).toBeGreaterThan(0);

    fireEvent.click(rail.getByRole('button', { name: 'Workshop' }));
    expect(await workspace.findByPlaceholderText('Search Workshop, ID, or URL')).toBeTruthy();
    expect(workspace.queryByPlaceholderText('Workshop ID or URL')).toBeNull();

    fireEvent.click(rail.getByRole('button', { name: 'Settings' }));
    expect(await workspace.findByText('Manual Addons Directory (addons)')).toBeTruthy();
  });

  it('collapses campaign bundles in Library and drills down into member AddonInfo URLs', async () => {
    render(<App />);
    // Chernobyl Assets Pack is collapsed under the Chernobyl: Chapter One campaign bundle card by default
    const trigger = await screen.findByRole('button', { name: 'Chernobyl: Chapter One' });
    expect(screen.queryByRole('button', { name: 'Chernobyl Assets Pack' })).toBeNull();
    fireEvent.click(trigger);

    const bundleSheet = await screen.findByRole('dialog', { name: 'Chernobyl: Chapter One' });
    expect(within(bundleSheet).getByRole('tab', { name: /Members/ })).toBeTruthy();
    expect(within(bundleSheet).getByRole('tab', { name: /Maps/ })).toBeTruthy();

    // Drill down from bundle member #1 into the full AddonDetailSheet
    fireEvent.click(within(bundleSheet).getByText('Chernobyl Assets Pack'));
    const assetSheet = await screen.findByRole('dialog', { name: 'Chernobyl Assets Pack' });
    // Non-map asset pack must NOT render a "Maps 0" tab
    expect(within(assetSheet).queryByRole('tab', { name: /Maps/ })).toBeNull();
    fireEvent.keyDown(window, { key: 'Escape' });

    // Toggle Group Parts off to expand individual parts in Library, then open Chapter One detail sheet
    fireEvent.click(screen.getByRole('button', { name: 'Group Parts' }));
    expect(await screen.findByRole('button', { name: 'Chernobyl Assets Pack' })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Chernobyl: Chapter One' }));

    const detailSheet = await screen.findByRole('dialog', { name: 'Chernobyl: Chapter One' });
    expect(within(detailSheet).getByRole('button', { name: 'Show in Explorer' })).toBeTruthy();
    expect(
      within(detailSheet).getByRole('button', {
        name: 'https://steamcommunity.com/sharedfiles/filedetails/?id=2814104912',
      }),
    ).toBeTruthy();
  });

  it.each(['grid', 'list'])('limits the %s bundle switch to visible manual parts', async (layout) => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    const bundle = snapshot.bundles[0];
    const [chapter, assets] = snapshot.addons;
    chapter.primaryDir = 'workshop';
    assets.primaryDir = 'workshop';
    const [visiblePart, hiddenPart] = [
      { ...assets, id: 'hash:visible', title: 'Local chapters', enabled: true },
      { ...assets, id: 'hash:hidden', title: 'Local textures', enabled: false },
    ].map((part) => ({
      ...part,
      primaryDir: 'loading' as const,
      workshopId: undefined,
      workshopTitle: undefined,
      addonTitle: part.title,
    }));
    bundle.memberAddonIds.push(visiblePart.id, hiddenPart.id);
    snapshot.addons = [chapter, assets, visiblePart, hiddenPart];
    invokeMock.mockImplementation(async (cmd: string) =>
      cmd === 'toggle_addons' ? { items: [] } : snapshot,
    );
    render(<App />);
    await screen.findByText(bundle.name);
    if (layout === 'list') {
      fireEvent.click(screen.getByRole('button', { name: 'List' }));
    }

    const scope = screen.getByRole('group', { name: 'Scope' });
    expect(screen.getByRole('switch', { name: bundle.name }).getAttribute('aria-checked')).toBe(
      'false',
    );
    fireEvent.click(within(scope).getByRole('button', { name: /^Workshop/ }));
    expect(screen.getByText(bundle.name)).toBeTruthy();
    expect(screen.queryByRole('switch', { name: bundle.name })).toBeNull();
    fireEvent.click(screen.getByText(bundle.name));
    const inspector = screen.getByRole('dialog', { name: bundle.name });
    expect(within(inspector).getByRole('switch', { name: 'Disabled' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape' });

    fireEvent.click(within(scope).getByRole('button', { name: /^All/ }));
    fireEvent.change(screen.getByPlaceholderText('Title, author, ID, map ID, filename'), {
      target: { value: visiblePart.title },
    });
    const bundleSwitch = screen.getByRole('switch', { name: bundle.name });
    expect(bundleSwitch.getAttribute('aria-checked')).toBe('true');
    await act(async () => {
      fireEvent.click(bundleSwitch);
    });
    expect(invokeMock).toHaveBeenCalledWith('toggle_addons', {
      addonIds: [visiblePart.id],
      enabled: false,
      allowWorkshopDir: false,
    });
  });

  it('keeps non-campaign manual and locked dependency bundle members visible', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    const members = snapshot.addons.slice(3, 7);
    snapshot.addons = members;
    snapshot.bundles = [
      {
        id: 'manual',
        name: 'Manual bundle',
        kind: 'manual',
        locked: false,
        memberAddonIds: members.slice(0, 2).map((member) => member.id),
        maps: [],
      },
      {
        id: 'legacy',
        name: 'Legacy bundle',
        kind: 'dependency_graph',
        locked: true,
        memberAddonIds: members.slice(2).map((member) => member.id),
        maps: [],
      },
    ];
    invokeMock.mockResolvedValue(snapshot);
    render(<App />);

    for (const member of members) {
      expect(await screen.findByRole('button', { name: member.title })).toBeTruthy();
    }
    expect(screen.queryByRole('button', { name: 'Group Parts' })).toBeNull();
  });

  it('filters by M3 category dropdown, switches component naming preference, hides Maps 0, and copies raw map code without map prefix', async () => {
    const writeTextMock = vi.fn().mockResolvedValue(undefined);
    Object.assign(navigator, { clipboard: { writeText: writeTextMock } });

    render(<App />);
    await screen.findByText('Yama Campaign Remastered');

    // Category filter is an M3 Select combobox instead of a sprawling chip bar
    const categorySelect = screen.getByRole('combobox', { name: 'Category' });
    expect(categorySelect.textContent).toContain('All categories');
    fireEvent.click(categorySelect);
    const categoryMenu = screen.getByRole('listbox', { name: 'Category' });
    fireEvent.click(within(categoryMenu).getByRole('option', { name: /Weapon/ }));
    expect(screen.getByText('Tactical M4A1 SOPMOD')).toBeTruthy();
    expect(screen.queryByText('Yama Campaign Remastered')).toBeNull();

    // Weapon addon has 0 maps -> right-side sheet must NOT show "Maps 0" tab
    fireEvent.click(screen.getByRole('button', { name: 'Tactical M4A1 SOPMOD' }));
    const weaponSheet = await screen.findByRole('dialog', { name: 'Tactical M4A1 SOPMOD' });
    expect(within(weaponSheet).queryByRole('tab')).toBeNull();
    fireEvent.keyDown(window, { key: 'Escape' });

    // Selecting Map category keeps multi-part Chernobyl bundle collapsed as 2 parts (even though Part 2 is Textures/Models)
    fireEvent.click(categorySelect);
    fireEvent.click(
      within(screen.getByRole('listbox', { name: 'Category' })).getByRole('option', {
        name: /Map/,
      }),
    );
    expect(screen.getByRole('button', { name: 'Chernobyl: Chapter One' })).toBeTruthy();
    expect(screen.getByText('2 parts')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Chernobyl Assets Pack' })).toBeNull();

    // Reset category back to All categories
    fireEvent.click(categorySelect);
    fireEvent.click(
      within(screen.getByRole('listbox', { name: 'Category' })).getByRole('option', {
        name: /All categories/,
      }),
    );

    // Campaign addon with maps copies raw map ID without "map " prefix
    fireEvent.click(await screen.findByRole('button', { name: 'Yama Campaign Remastered' }));
    const yamaSheet = await screen.findByRole('dialog', { name: 'Yama Campaign Remastered' });
    fireEvent.click(within(yamaSheet).getByRole('tab', { name: /Maps/ }));
    const copyMapBtn = within(yamaSheet).getByRole('button', { name: 'Copy map ID l4d_yama_1' });
    expect(copyMapBtn.textContent).not.toContain('map l4d_yama_1');
    fireEvent.click(copyMapBtn);
    await waitFor(() => {
      expect(writeTextMock).toHaveBeenCalledWith('l4d_yama_1');
    });
    fireEvent.keyDown(window, { key: 'Escape' });

    // Switch Component Name preference to Addon Info, then Filename in Settings -> Appearance
    fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
    let nameGroup = screen.getByRole('group', { name: 'Component Name' });
    expect(
      within(nameGroup)
        .getByRole('button', { name: 'Workshop' })
        .getAttribute('aria-pressed'),
    ).toBe('true');
    fireEvent.click(within(nameGroup).getByRole('button', { name: 'Addon Info' }));
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    fireEvent.click(screen.getByRole('button', { name: 'Library' }));
    expect(await screen.findByRole('button', { name: 'Yama' })).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    fireEvent.click(screen.getByRole('button', { name: 'Appearance' }));
    nameGroup = screen.getByRole('group', { name: 'Component Name' });
    fireEvent.click(within(nameGroup).getByRole('button', { name: 'Filename' }));
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    fireEvent.click(screen.getByRole('button', { name: 'Library' }));
    expect(await screen.findByText('[3011942811] Yama_Campaign_Remastered')).toBeTruthy();
    expect(screen.getByText('local_custom_soundboard')).toBeTruthy();
  });

  it('loads desktop remote covers through the app protocol and falls back to localCoverImage on error', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    const coverUrl = 'http://catalog.example.com/cover.jpg?size=64&v=2';
    snapshot.addons[2].coverImage = coverUrl;
    snapshot.addons[2].localCoverImage = 'abcd1234_cover.jpg';
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'read_cached_image') return [0xff, 0xd8, 0xff];
      return snapshot;
    });
    render(<App />);

    const img = await screen.findByAltText(snapshot.addons[2].title);
    const src = new URL(img.getAttribute('src')!);
    expect(src.protocol).toBe('l4a-cover:');
    expect(src.searchParams.get('url')).toBe(coverUrl);

    // When the remote Workshop cover fails (e.g. offline), AddonCover falls back to the cached local VPK cover
    fireEvent.error(img);
    await waitFor(() => {
      const fallbackImg = screen.getByAltText(snapshot.addons[2].title);
      expect(fallbackImg.getAttribute('src')).toMatch(/^blob:/);
    });
    expect(invokeMock).toHaveBeenCalledWith('read_cached_image', {
      cacheKey: 'abcd1234_cover.jpg',
    });
  });

  it('settles on placeholder without IPC ping-pong when both primary and fallback cache keys are missing', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.addons[2].coverImage = 'missing_primary.jpg';
    snapshot.addons[2].localCoverImage = 'missing_fallback.jpg';
    let cacheReads = 0;
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'read_cached_image') {
        cacheReads += 1;
        throw new Error('not found');
      }
      return snapshot;
    });
    render(<App />);
    await screen.findByText(snapshot.addons[2].title);

    await waitFor(() => {
      expect(cacheReads).toBe(2);
    });
    // Allow microtasks/effects to flush and ensure no infinite re-request loop occurs
    await act(async () => {
      await new Promise((r) => setTimeout(r, 30));
    });
    expect(cacheReads).toBe(2);
    expect(screen.queryByAltText(snapshot.addons[2].title)).toBeNull();
  });

  it('excludes hidden filtered-out addons and non-matching bundle siblings from batch actions', async () => {
    render(<App />);
    await screen.findByText('Yama Campaign Remastered');

    // Selecting standalone addon selects 1 item; selecting 2-part collapsed bundle adds 2 items
    fireEvent.click(screen.getByRole('checkbox', { name: 'Yama Campaign Remastered' }));
    expect(screen.getByText('1 selected')).toBeTruthy();

    fireEvent.click(screen.getByRole('checkbox', { name: 'Chernobyl: Chapter One' }));
    expect(screen.getByText('3 selected')).toBeTruthy();

    // Searching for one bundle member's exact Workshop ID keeps the bundle card visible,
    // but excludes the non-matching sibling (Chernobyl Assets Pack) from batch actions!
    const searchInput = screen.getByPlaceholderText('Title, author, ID, map ID, filename');
    fireEvent.change(searchInput, { target: { value: '2814104912' } });
    expect(screen.getByRole('button', { name: 'Chernobyl: Chapter One' })).toBeTruthy();
    expect(screen.getByText('1 selected')).toBeTruthy();
    expect(screen.getByText('2 hidden')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Delete' }));
    const deleteDialog = await screen.findByRole('dialog', { name: 'Delete Addons' });
    expect(within(deleteDialog).getByText('Chernobyl: Chapter One')).toBeTruthy();
    expect(within(deleteDialog).queryByText('Chernobyl Assets Pack')).toBeNull();
    fireEvent.keyDown(window, { key: 'Escape' });

    fireEvent.change(searchInput, { target: { value: 'zzzz-no-match' } });

    expect(screen.getByText('0 selected')).toBeTruthy();
    expect(screen.getByText('3 hidden')).toBeTruthy();
    const deleteBtn = screen.getByRole('button', { name: 'Delete' }) as HTMLButtonElement;
    expect(deleteBtn.disabled).toBe(true);
  });

  it('closes only the topmost overlay when Escape is pressed on stacked modals', async () => {
    render(<App />);
    const trigger = await screen.findByRole('button', { name: 'Chernobyl: Chapter One' });
    fireEvent.click(trigger);

    const sheet = await screen.findByRole('dialog', { name: 'Chernobyl: Chapter One' });
    fireEvent.click(within(sheet).getByRole('button', { name: 'Delete' }));

    expect(await screen.findByRole('dialog', { name: 'Delete Addons' })).toBeTruthy();

    fireEvent.keyDown(window, { key: 'Escape' });
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: 'Delete Addons' })).toBeNull();
    });
    // Underlying detail side sheet remains open.
    expect(screen.getByRole('dialog', { name: 'Chernobyl: Chapter One' })).toBeTruthy();
  });

  it('uses custom M3 select menu and M3 tooltip attributes instead of native browser popups', async () => {
    const { container } = render(<App />);
    await screen.findByText('Chernobyl: Chapter One');

    expect(container.querySelectorAll('select').length).toBe(0);
    expect(container.querySelectorAll('[title]').length).toBe(0);

    const sortTrigger = screen.getByRole('combobox', { name: 'Sort' });
    expect(sortTrigger.getAttribute('aria-expanded')).toBe('false');

    fireEvent.click(sortTrigger);
    expect(sortTrigger.getAttribute('aria-expanded')).toBe('true');

    const listbox = screen.getByRole('listbox', { name: 'Sort' });
    const sizeOption = within(listbox).getByRole('option', { name: 'Size' });
    fireEvent.click(sizeOption);

    expect(sortTrigger.getAttribute('aria-expanded')).toBe('false');
    expect(sortTrigger.textContent).toContain('Size');
  });

  it('checks and displays addon dependencies inside the component card detail sheet', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    const yama = snapshot.addons.find((a) => a.workshopId === '3011942811')!;
    const downloadedCalls: Array<{ workshopId: string; titleHint?: string }> = [];

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_dashboard_snapshot') return snapshot;
      if (cmd === 'get_steam_capabilities') return { sdkAvailable: true };
      if (cmd === 'get_local_filter_status') return previewEngine.getLocalFilterStatus();
      if (cmd === 'check_workshop_dependencies') {
        return {
          workshopId: String(args?.workshopId),
          authoritative: true,
          dependencies: [
            { workshopId: '2814105100', title: 'Chernobyl Assets Pack', required: true },
            { workshopId: '3011990001', title: 'Yama Custom Music Pack', required: true },
            { workshopId: '3011990002', title: 'Yama Skybox Assets', required: true },
          ],
        };
      }
      if (cmd === 'download_workshop_item') {
        downloadedCalls.push({
          workshopId: String(args?.workshopId),
          titleHint: args?.titleHint as string | undefined,
        });
        return yama;
      }
      return snapshot;
    });

    render(<App />);
    fireEvent.click(await screen.findByRole('button', { name: 'Yama Campaign Remastered' }));

    const detail = within(
      await screen.findByRole('dialog', { name: 'Yama Campaign Remastered' }),
    );
    expect(await detail.findByText('Yama Custom Music Pack')).toBeTruthy();
    expect(detail.getByText('Yama Skybox Assets')).toBeTruthy();
    // 2814105100 is already installed locally -> marked Installed; only 2 missing
    const chernobylRow = detail.getByText('Chernobyl Assets Pack').closest('.l4a-list-row')!;
    expect(within(chernobylRow as HTMLElement).getByRole('button', { name: 'Installed' })).toBeTruthy();

    const dlMissingBtn = detail.getByRole('button', { name: 'Download missing (2)' });
    fireEvent.click(dlMissingBtn);

    await waitFor(() => {
      expect(downloadedCalls).toEqual([
        { workshopId: '3011990001', titleHint: 'Yama Custom Music Pack' },
        { workshopId: '3011990002', titleHint: 'Yama Skybox Assets' },
      ]);
    });

    // Opening a pure local non-Workshop addon (addon.workshopId === undefined) must render cleanly without crashing
    fireEvent.keyDown(window, { key: 'Escape' });
    fireEvent.click(await screen.findByRole('button', { name: 'Local Custom Soundboard' }));
    const localDetail = within(
      await screen.findByRole('dialog', { name: 'Local Custom Soundboard' }),
    );
    expect(localDetail.queryByText('Dependencies')).toBeNull();
  });

  it('omits ID sort, splits status sort into Enabled and Disabled, hides Uninstalled and zero-count scope filters', async () => {
    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');

    // 1. Library scope segmented button has no Uninstalled option, and Workshop is visible while count > 0
    const scopeGroup = within(screen.getByRole('group', { name: 'Scope' }));
    expect(scopeGroup.queryByRole('button', { name: /Uninstalled/ })).toBeNull();
    expect(scopeGroup.getByRole('button', { name: /Workshop/ })).toBeTruthy();

    // Move the only Workshop addon (Minimalist HUD v3) to Manual -> Workshop count becomes 0 and disappears
    fireEvent.click(screen.getByRole('button', { name: 'Minimalist HUD v3' }));
    const hudSheet = await screen.findByRole('dialog', { name: 'Minimalist HUD v3' });
    fireEvent.click(within(hudSheet).getByRole('button', { name: 'Move to Manual' }));
    await waitFor(() => {
      expect(scopeGroup.queryByRole('button', { name: /Workshop/ })).toBeNull();
    });
    fireEvent.keyDown(window, { key: 'Escape' });

    // 2. Library sort dropdown omits ID and offers Enabled & Disabled
    const libSortBtn = screen.getByRole('combobox', { name: 'Sort' });
    fireEvent.click(libSortBtn);
    const libSortMenu = await screen.findByRole('listbox', { name: 'Sort' });
    expect(within(libSortMenu).queryByRole('option', { name: 'ID' })).toBeNull();
    expect(within(libSortMenu).queryByRole('option', { name: 'Status' })).toBeNull();
    expect(within(libSortMenu).getByRole('option', { name: 'Enabled' })).toBeTruthy();
    expect(within(libSortMenu).getByRole('option', { name: 'Disabled' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape' });

    // 3. Organize sort dropdown omits ID and splits status into Enabled / Disabled with proper ordering
    fireEvent.click(screen.getByRole('button', { name: 'Organize' }));
    const contentEl = document.querySelector('.l4a-organize-content') as HTMLElement;
    const content = within(contentEl);
    await content.findByText('Legacy Rain Overhaul');

    const orgSortBtn = content.getByRole('combobox', { name: 'Sort' });
    fireEvent.click(orgSortBtn);
    const orgSortMenu = await screen.findByRole('listbox', { name: 'Sort' });
    expect(within(orgSortMenu).queryByRole('option', { name: 'ID' })).toBeNull();
    expect(within(orgSortMenu).queryByRole('option', { name: 'Status' })).toBeNull();
    fireEvent.click(within(orgSortMenu).getByRole('option', { name: 'Disabled' }));

    const disabledFirstRows = Array.from(contentEl.querySelectorAll('.l4a-list-row'));
    const firstDisabledRowText = disabledFirstRows[0]?.textContent ?? '';
    expect(firstDisabledRowText).toContain('Local Custom Soundboard');

    fireEvent.click(content.getByRole('combobox', { name: 'Sort' }));
    const orgSortMenu2 = await screen.findByRole('listbox', { name: 'Sort' });
    fireEvent.click(within(orgSortMenu2).getByRole('option', { name: 'Enabled' }));

    const enabledFirstRows = Array.from(contentEl.querySelectorAll('.l4a-list-row'));
    const firstEnabledRowText = enabledFirstRows[0]?.textContent ?? '';
    expect(firstEnabledRowText).not.toContain('Local Custom Soundboard');
  });

  it('displays VPK content tags, filters by tag/search alias, and toggles idiomatic Chinese weapon names in Settings', async () => {
    setAppLanguage('zh');
    render(<App />);

    const workspace = within(screen.getByRole('main'));
    expect(await workspace.findByText('Tactical M4A1 SOPMOD')).toBeTruthy();

    // Survivors & Special Infected remain English in Chinese UI, while content types localize
    expect(workspace.getByRole('button', { name: '按标签筛选：Rochelle' })).toBeTruthy();
    expect(workspace.getByRole('button', { name: '按标签筛选：Tank' })).toBeTruthy();
    expect(
      workspace.getAllByRole('button', { name: '按标签筛选：声音包' }).length,
    ).toBeGreaterThan(0);

    // Chinese weapon tags use idiomatic nicknames by default (木喷, 微冲)
    const pumpChip = workspace.getByRole('button', { name: '按标签筛选：木喷' });
    expect(pumpChip).toBeTruthy();
    expect(workspace.getByRole('button', { name: '按标签筛选：微冲' })).toBeTruthy();

    // Clicking a content tag chip filters the Library list to matching addons
    fireEvent.click(pumpChip);
    expect(workspace.getByText('Tactical M4A1 SOPMOD')).toBeTruthy();
    expect(workspace.queryByText('Local Custom Soundboard')).toBeNull();
    // Clicking the active chip again clears the tag filter
    fireEvent.click(workspace.getByRole('button', { name: '按标签筛选：木喷' }));
    expect(workspace.getByText('Local Custom Soundboard')).toBeTruthy();

    // Searching by idiomatic nickname or literal translation both match
    const searchInput = workspace.getByPlaceholderText('名称、作者、ID、地图 ID、文件名');
    fireEvent.change(searchInput, { target: { value: '微冲' } });
    expect(workspace.getByText('Tactical M4A1 SOPMOD')).toBeTruthy();
    expect(workspace.queryByText('Local Custom Soundboard')).toBeNull();
    fireEvent.change(searchInput, { target: { value: '' } });

    // Opening AddonDetailSheet displays all detected VPK content tags and allows jump-filtering
    fireEvent.click(workspace.getByRole('button', { name: 'Tactical M4A1 SOPMOD' }));
    const sheet = await screen.findByRole('dialog', { name: 'Tactical M4A1 SOPMOD' });
    expect(within(sheet).getByText('包内检测内容')).toBeTruthy();
    expect(within(sheet).getByRole('button', { name: '按标签筛选：木喷' })).toBeTruthy();
    expect(within(sheet).getByRole('button', { name: '按标签筛选：微冲' })).toBeTruthy();
    expect(within(sheet).getByRole('button', { name: '按标签筛选：模型' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape' });

    // Toggle Idiomatic Chinese Weapon Names OFF in Settings -> Appearance
    const rail = within(screen.getByRole('navigation', { name: '主导航' }));
    fireEvent.click(rail.getByRole('button', { name: '设置' }));
    fireEvent.click(await workspace.findByRole('button', { name: '外观与语言' }));

    // Live preview shows idiomatic names before toggling
    expect(workspace.getByText('木喷')).toBeTruthy();
    expect(workspace.getByText('铁喷')).toBeTruthy();
    expect(workspace.getByText('一代连喷')).toBeTruthy();
    expect(workspace.getByText('二代连喷')).toBeTruthy();
    expect(workspace.getByText('微冲')).toBeTruthy();

    const idiomaticSwitch = workspace.getByRole('switch', { name: '武器标签使用地道简称' });
    fireEvent.click(idiomaticSwitch);

    // Live preview updates immediately to literal Chinese names
    expect(workspace.getByText('泵式霰弹枪')).toBeTruthy();
    expect(workspace.getByText('铬式霰弹枪')).toBeTruthy();
    expect(workspace.getByText('自动霰弹枪')).toBeTruthy();
    expect(workspace.getByText('多功能霰弹枪')).toBeTruthy();
    expect(workspace.getByText('消音冲锋枪')).toBeTruthy();

    fireEvent.click(await screen.findByRole('button', { name: '保存' }));
    await waitFor(() => expect(screen.queryByRole('button', { name: '保存' })).toBeNull());

    // Return to Library and verify weapon tags switched to literal names while Rochelle stays English
    fireEvent.click(rail.getByRole('button', { name: '组件库' }));
    expect(await workspace.findByRole('button', { name: '按标签筛选：泵式霰弹枪' })).toBeTruthy();
    expect(workspace.getByRole('button', { name: '按标签筛选：消音冲锋枪' })).toBeTruthy();
    expect(workspace.getByRole('button', { name: '按标签筛选：Rochelle' })).toBeTruthy();

    // Switch to List View and ensure tags also render cleanly there
    fireEvent.click(workspace.getByRole('button', { name: '列表' }));
    expect(workspace.getByRole('button', { name: '按标签筛选：泵式霰弹枪' })).toBeTruthy();
    expect(workspace.getByRole('button', { name: '按标签筛选：Rochelle' })).toBeTruthy();

    // Clicking a tag from AddonDetailSheet, clicking Library in NavRail, clearing filter,
    // and clicking a tag from AddonDetailSheet a second time must work (no nonce collision).
    fireEvent.click(workspace.getByRole('button', { name: /Tactical M4A1 SOPMOD/ }));
    const sheet2 = await screen.findByRole('dialog', { name: 'Tactical M4A1 SOPMOD' });
    fireEvent.click(within(sheet2).getByRole('button', { name: '按标签筛选：泵式霰弹枪' }));
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Tactical M4A1 SOPMOD' })).toBeNull());
    expect(workspace.queryByText('Local Custom Soundboard')).toBeNull();

    fireEvent.click(rail.getByRole('button', { name: '组件库' }));
    fireEvent.click(workspace.getByRole('button', { name: '按标签筛选：泵式霰弹枪' }));
    expect(workspace.getByText('Local Custom Soundboard')).toBeTruthy();

    fireEvent.click(workspace.getByRole('button', { name: /Tactical M4A1 SOPMOD/ }));
    const sheet3 = await screen.findByRole('dialog', { name: 'Tactical M4A1 SOPMOD' });
    fireEvent.click(within(sheet3).getByRole('button', { name: '按标签筛选：消音冲锋枪' }));
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Tactical M4A1 SOPMOD' })).toBeNull());
    expect(workspace.getByText('Tactical M4A1 SOPMOD')).toBeTruthy();
    expect(workspace.queryByText('Local Custom Soundboard')).toBeNull();
  });

  it('clears stale content tag filter when navigating to Organize via folder badge and opening another bundle in Library', async () => {
    setAppLanguage('en');
    render(<App />);

    const workspace = within(screen.getByRole('main'));
    expect(await workspace.findByText('Local Custom Soundboard')).toBeTruthy();
    expect(workspace.getByText('Chernobyl: Chapter One')).toBeTruthy();

    // Open Local Custom Soundboard detail sheet and trigger content tag filter (`survivor:rochelle`).
    fireEvent.click(workspace.getByRole('button', { name: 'Local Custom Soundboard' }));
    const detailSheet = await screen.findByRole('dialog', { name: 'Local Custom Soundboard' });
    fireEvent.click(within(detailSheet).getByRole('button', { name: 'Filter by tag: Rochelle' }));

    await waitFor(() => expect(workspace.queryByText('Chernobyl: Chapter One')).toBeNull());
    expect(workspace.getByText('Local Custom Soundboard')).toBeTruthy();

    // Leave Library via the card's folder badge (non-NavRail navigation to Organize).
    fireEvent.click(workspace.getByRole('button', { name: /Audio & Atmosphere/i }));

    // Open Bundles view in Organize and click "Open in Library" on Chernobyl: Chapter One.
    fireEvent.click(await workspace.findByRole('button', { name: /^Bundles/i }));
    const openInLibraryBtns = await workspace.findAllByRole('button', { name: 'Open in Library' });
    fireEvent.click(openInLibraryBtns[0]);

    // Stale Rochelle tag request must be cleared so Chernobyl bundle parts render instead of empty.
    expect(await workspace.findByText('Chernobyl Assets Pack')).toBeTruthy();
    const titles = Array.from(document.querySelectorAll('.l4a-addon-title')).map(
      (el) => el.textContent,
    );
    expect(titles).toContain('Chernobyl: Chapter One');
  });
});
