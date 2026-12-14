import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { setAppLanguage } from './i18n';
import { App } from './App';
import {
  invokeMock,
  mockInvokeMap,
  openOrganize,
  openSettingsSection,
  pressEscape,
  renderAndWait,
  selectOption,
  setupAppTestHooks,
  setupTauriSnapshot,
} from './test/appHarness';

vi.mock('@tauri-apps/api/core', async () => (await import('./test/appHarness')).tauriCoreMock);
vi.mock('@tauri-apps/api/window', async () => (await import('./test/appHarness')).tauriWindowMock);
vi.mock('@tauri-apps/api/event', async () => (await import('./test/appHarness')).tauriEventMock);

describe('Left4Addons v2 — Library & detail flows', () => {
  setupAppTestHooks();

  it('renders library items, searches directly by map ID without a Map toggle, and navigates across all 5 M3 rail destinations', async () => {
    await renderAndWait(<App />);

    const workspace = within(screen.getByRole('main'));
    const rail = within(screen.getByRole('navigation', { name: 'Primary' }));
    expect(workspace.queryByRole('button', { name: 'Map' })).toBeNull();

    const libSearch = workspace.getByPlaceholderText('Title, author, ID, map ID, filename');
    fireEvent.change(libSearch, { target: { value: 'l4d2_chernobyl_01.bsp' } });
    expect(workspace.getByText('Chernobyl: Chapter One')).toBeTruthy();
    expect(workspace.queryByText('Yama Campaign Remastered')).toBeNull();
    fireEvent.change(libSearch, { target: { value: '' } });

    fireEvent.click(rail.getByRole('button', { name: 'Organize' }));
    const treeNav = within(await workspace.findByRole('navigation', { name: 'Folder tree navigation' }));
    for (const label of [/All Addons/, /Unorganized/, /Bundles/, /Campaigns/, /Profiles/, /Collections/]) {
      expect(treeNav.getByRole('button', { name: label })).toBeTruthy();
    }

    fireEvent.click(rail.getByRole('button', { name: /Reconcile/ }));
    expect((await workspace.findAllByText('Dummy Overwritten')).length).toBeGreaterThan(0);

    fireEvent.click(rail.getByRole('button', { name: 'Workshop' }));
    expect(await workspace.findByPlaceholderText('Search Workshop, ID, or URL')).toBeTruthy();
    expect(workspace.queryByPlaceholderText('Workshop ID or URL')).toBeNull();

    fireEvent.click(rail.getByRole('button', { name: 'Settings' }));
    expect(await workspace.findByText('Manual Addons Directory (addons)')).toBeTruthy();
  });

  it('collapses campaign bundles in Library and drills down into member AddonInfo URLs', async () => {
    await renderAndWait(<App />);
    const trigger = screen.getByRole('button', { name: 'Chernobyl: Chapter One' });
    expect(screen.queryByRole('button', { name: 'Chernobyl Assets Pack' })).toBeNull();
    fireEvent.click(trigger);

    const bundleSheet = await screen.findByRole('dialog', { name: 'Chernobyl: Chapter One' });
    expect(within(bundleSheet).getByRole('tab', { name: /Members/ })).toBeTruthy();
    expect(within(bundleSheet).getByRole('tab', { name: /Maps/ })).toBeTruthy();

    fireEvent.click(within(bundleSheet).getByText('Chernobyl Assets Pack'));
    const assetSheet = await screen.findByRole('dialog', { name: 'Chernobyl Assets Pack' });
    expect(within(assetSheet).queryByRole('tab', { name: /Maps/ })).toBeNull();
    pressEscape();

    fireEvent.click(screen.getByRole('button', { name: 'Group Parts' }));
    expect(await screen.findByRole('button', { name: 'Chernobyl Assets Pack' })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Chernobyl: Chapter One' }));

    const detailSheet = await screen.findByRole('dialog', { name: 'Chernobyl: Chapter One' });
    expect(within(detailSheet).getByRole('button', { name: 'Show in Explorer' })).toBeTruthy();
    expect(within(detailSheet).getByRole('button', { name: 'https://steamcommunity.com/sharedfiles/filedetails/?id=2814104912' })).toBeTruthy();
  });

  it.each(['grid', 'list'])('limits the %s bundle switch to visible manual parts', async (layout) => {
    const snapshot = await setupTauriSnapshot((s) => {
      const bundle = s.bundles[0];
      const [chapter, assets] = s.addons;
      chapter.primaryDir = 'workshop';
      assets.primaryDir = 'workshop';
      const [visiblePart, hiddenPart] = [
        { ...assets, id: 'hash:visible', title: 'Local chapters', enabled: true },
        { ...assets, id: 'hash:hidden', title: 'Local textures', enabled: false },
      ].map((part) => ({
        ...part, primaryDir: 'loading' as const, workshopId: undefined, workshopTitle: undefined, addonTitle: part.title,
      }));
      bundle.memberAddonIds.push(visiblePart.id, hiddenPart.id);
      s.addons = [chapter, assets, visiblePart, hiddenPart];
    });
    const bundle = snapshot.bundles[0];
    const visiblePart = snapshot.addons[2];
    mockInvokeMap(snapshot, { toggle_addons: { items: [] } });

    await renderAndWait(<App />, bundle.name);
    if (layout === 'list') fireEvent.click(screen.getByRole('button', { name: 'List' }));

    const scope = screen.getByRole('group', { name: 'Scope' });
    expect(screen.getByRole('switch', { name: bundle.name }).getAttribute('aria-checked')).toBe('false');
    fireEvent.click(within(scope).getByRole('button', { name: /^Workshop/ }));
    expect(screen.getByText(bundle.name)).toBeTruthy();
    expect(screen.queryByRole('switch', { name: bundle.name })).toBeNull();
    fireEvent.click(screen.getByText(bundle.name));
    const inspector = screen.getByRole('dialog', { name: bundle.name });
    expect(within(inspector).getByRole('switch', { name: 'Disabled' })).toBeTruthy();
    pressEscape();

    fireEvent.click(within(scope).getByRole('button', { name: /^All/ }));
    fireEvent.change(screen.getByPlaceholderText('Title, author, ID, map ID, filename'), { target: { value: visiblePart.title } });
    const bundleSwitch = screen.getByRole('switch', { name: bundle.name });
    expect(bundleSwitch.getAttribute('aria-checked')).toBe('true');
    await act(async () => { fireEvent.click(bundleSwitch); });
    expect(invokeMock).toHaveBeenCalledWith('toggle_addons', { addonIds: [visiblePart.id], enabled: false, allowWorkshopDir: false });
  });

  it('keeps non-campaign manual and locked dependency bundle members visible', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      const members = s.addons.slice(3, 7);
      s.addons = members;
      s.bundles = [
        { id: 'manual', name: 'Manual bundle', kind: 'manual', locked: false, memberAddonIds: members.slice(0, 2).map((m) => m.id), maps: [] },
        { id: 'legacy', name: 'Legacy bundle', kind: 'dependency_graph', locked: true, memberAddonIds: members.slice(2).map((m) => m.id), maps: [] },
      ];
    });
    mockInvokeMap(snapshot);
    render(<App />);

    for (const member of snapshot.addons) {
      expect(await screen.findByRole('button', { name: member.title })).toBeTruthy();
    }
    expect(screen.queryByRole('button', { name: 'Group Parts' })).toBeNull();
  });

  it('filters by M3 category dropdown, switches component naming preference, hides Maps 0, and copies raw map code without map prefix', async () => {
    const writeTextMock = vi.fn().mockResolvedValue(undefined);
    Object.assign(navigator, { clipboard: { writeText: writeTextMock } });

    await renderAndWait(<App />, 'Yama Campaign Remastered');

    const categorySelect = screen.getByRole('combobox', { name: 'Category' });
    expect(categorySelect.textContent).toContain('All categories');
    selectOption('Category', /Weapon/);
    expect(screen.getByText('Tactical M4A1 SOPMOD')).toBeTruthy();
    expect(screen.queryByText('Yama Campaign Remastered')).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Tactical M4A1 SOPMOD' }));
    const weaponSheet = await screen.findByRole('dialog', { name: 'Tactical M4A1 SOPMOD' });
    expect(within(weaponSheet).queryByRole('tab')).toBeNull();
    pressEscape();

    selectOption('Category', /Map/);
    expect(screen.getByRole('button', { name: 'Chernobyl: Chapter One' })).toBeTruthy();
    expect(screen.getByText('2 parts')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Chernobyl Assets Pack' })).toBeNull();

    selectOption('Category', /All categories/);

    fireEvent.click(await screen.findByRole('button', { name: 'Yama Campaign Remastered' }));
    const yamaSheet = await screen.findByRole('dialog', { name: 'Yama Campaign Remastered' });
    fireEvent.click(within(yamaSheet).getByRole('tab', { name: /Maps/ }));
    const copyMapBtn = within(yamaSheet).getByRole('button', { name: 'Copy map ID l4d_yama_1' });
    expect(copyMapBtn.textContent).not.toContain('map l4d_yama_1');
    fireEvent.click(copyMapBtn);
    await waitFor(() => expect(writeTextMock).toHaveBeenCalledWith('l4d_yama_1'));
    pressEscape();

    await openSettingsSection('Appearance');
    const nameGroup = screen.getByRole('group', { name: 'Component Name' });
    expect(within(nameGroup).getByRole('button', { name: 'Workshop' }).getAttribute('aria-pressed')).toBe('true');
    fireEvent.click(within(nameGroup).getByRole('button', { name: 'Addon Info' }));
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    fireEvent.click(screen.getByRole('button', { name: 'Library' }));
    expect(await screen.findByRole('button', { name: 'Yama' })).toBeTruthy();

    await openSettingsSection('Appearance');
    fireEvent.click(within(screen.getByRole('group', { name: 'Component Name' })).getByRole('button', { name: 'Filename' }));
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    fireEvent.click(screen.getByRole('button', { name: 'Library' }));
    expect(await screen.findByText('[3011942811] Yama_Campaign_Remastered')).toBeTruthy();
    expect(screen.getByText('local_custom_soundboard')).toBeTruthy();
  });

  it('loads desktop remote covers through the app protocol and falls back to localCoverImage on error', async () => {
    const coverUrl = 'http://catalog.example.com/cover.jpg?size=64&v=2';
    const snapshot = await setupTauriSnapshot((s) => {
      s.addons[2].coverImage = coverUrl;
      s.addons[2].localCoverImage = 'abcd1234_cover.jpg';
    });
    mockInvokeMap(snapshot, { read_cached_image: [0xff, 0xd8, 0xff] });
    render(<App />);

    const img = await screen.findByAltText(snapshot.addons[2].title);
    const src = new URL(img.getAttribute('src')!);
    expect(src.protocol).toBe('l4a-cover:');
    expect(src.searchParams.get('url')).toBe(coverUrl);

    fireEvent.error(img);
    await waitFor(() => expect(screen.getByAltText(snapshot.addons[2].title).getAttribute('src')).toMatch(/^blob:/));
    expect(invokeMock).toHaveBeenCalledWith('read_cached_image', { cacheKey: 'abcd1234_cover.jpg' });
  });

  it('settles on placeholder without IPC ping-pong when both primary and fallback cache keys are missing', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      s.addons[2].coverImage = 'missing_primary.jpg';
      s.addons[2].localCoverImage = 'missing_fallback.jpg';
    });
    let cacheReads = 0;
    mockInvokeMap(snapshot, {
      read_cached_image: () => { cacheReads += 1; throw new Error('not found'); },
    });
    await renderAndWait(<App />, snapshot.addons[2].title);

    await waitFor(() => expect(cacheReads).toBe(2));
    await act(async () => { await new Promise((r) => setTimeout(r, 30)); });
    expect(cacheReads).toBe(2);
    expect(screen.queryByAltText(snapshot.addons[2].title)).toBeNull();
  });

  it('excludes hidden filtered-out addons and non-matching bundle siblings from batch actions', async () => {
    await renderAndWait(<App />, 'Yama Campaign Remastered');

    fireEvent.click(screen.getByRole('checkbox', { name: 'Yama Campaign Remastered' }));
    expect(screen.getByText('1 selected')).toBeTruthy();

    fireEvent.click(screen.getByRole('checkbox', { name: 'Chernobyl: Chapter One' }));
    expect(screen.getByText('3 selected')).toBeTruthy();

    const searchInput = screen.getByPlaceholderText('Title, author, ID, map ID, filename');
    fireEvent.change(searchInput, { target: { value: '2814104912' } });
    expect(screen.getByRole('button', { name: 'Chernobyl: Chapter One' })).toBeTruthy();
    expect(screen.getByText('1 selected')).toBeTruthy();
    expect(screen.getByText('2 hidden')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Delete' }));
    const deleteDialog = await screen.findByRole('dialog', { name: 'Delete Addons' });
    expect(within(deleteDialog).getByText('Chernobyl: Chapter One')).toBeTruthy();
    expect(within(deleteDialog).queryByText('Chernobyl Assets Pack')).toBeNull();
    pressEscape();

    fireEvent.change(searchInput, { target: { value: 'zzzz-no-match' } });
    expect(screen.getByText('0 selected')).toBeTruthy();
    expect(screen.getByText('3 hidden')).toBeTruthy();
    expect((screen.getByRole('button', { name: 'Delete' }) as HTMLButtonElement).disabled).toBe(true);
  });

  it('closes only the topmost overlay when Escape is pressed on stacked modals', async () => {
    await renderAndWait(<App />);
    fireEvent.click(screen.getByRole('button', { name: 'Chernobyl: Chapter One' }));

    const sheet = await screen.findByRole('dialog', { name: 'Chernobyl: Chapter One' });
    fireEvent.click(within(sheet).getByRole('button', { name: 'Delete' }));
    expect(await screen.findByRole('dialog', { name: 'Delete Addons' })).toBeTruthy();

    pressEscape();
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Delete Addons' })).toBeNull());
    expect(screen.getByRole('dialog', { name: 'Chernobyl: Chapter One' })).toBeTruthy();
  });

  it('uses custom M3 select menu and M3 tooltip attributes instead of native browser popups', async () => {
    const { container } = await renderAndWait(<App />);
    expect(container.querySelectorAll('select').length).toBe(0);
    expect(container.querySelectorAll('[title]').length).toBe(0);

    const sortTrigger = screen.getByRole('combobox', { name: 'Sort' });
    expect(sortTrigger.getAttribute('aria-expanded')).toBe('false');

    fireEvent.click(sortTrigger);
    expect(sortTrigger.getAttribute('aria-expanded')).toBe('true');
    fireEvent.click(within(screen.getByRole('listbox', { name: 'Sort' })).getByRole('option', { name: 'Size' }));
    expect(sortTrigger.getAttribute('aria-expanded')).toBe('false');
    expect(sortTrigger.textContent).toContain('Size');
  });

  it('checks and displays addon dependencies inside the component card detail sheet', async () => {
    const snapshot = await setupTauriSnapshot();
    const yama = snapshot.addons.find((a) => a.workshopId === '3011942811')!;
    const downloadedCalls: Array<{ workshopId: string; titleHint?: string }> = [];

    mockInvokeMap(snapshot, {
      check_workshop_dependencies: (args) => ({
        workshopId: String(args.workshopId),
        authoritative: true,
        dependencies: [
          { workshopId: '2814105100', title: 'Chernobyl Assets Pack', required: true },
          { workshopId: '3011990001', title: 'Yama Custom Music Pack', required: true },
          { workshopId: '3011990002', title: 'Yama Skybox Assets', required: true },
        ],
      }),
      download_workshop_item: (args) => {
        downloadedCalls.push({ workshopId: String(args.workshopId), titleHint: args.titleHint as string | undefined });
        return yama;
      },
    });

    await renderAndWait(<App />);
    fireEvent.click(screen.getByRole('button', { name: 'Yama Campaign Remastered' }));

    const detail = within(await screen.findByRole('dialog', { name: 'Yama Campaign Remastered' }));
    expect(await detail.findByText('Yama Custom Music Pack')).toBeTruthy();
    expect(detail.getByText('Yama Skybox Assets')).toBeTruthy();
    const chernobylRow = detail.getByText('Chernobyl Assets Pack').closest('.l4a-list-row')!;
    expect(within(chernobylRow as HTMLElement).getByRole('button', { name: 'Installed' })).toBeTruthy();

    fireEvent.click(detail.getByRole('button', { name: 'Download missing (2)' }));
    await waitFor(() => expect(downloadedCalls).toEqual([
      { workshopId: '3011990001', titleHint: 'Yama Custom Music Pack' },
      { workshopId: '3011990002', titleHint: 'Yama Skybox Assets' },
    ]));

    pressEscape();
    fireEvent.click(await screen.findByRole('button', { name: 'Local Custom Soundboard' }));
    const localDetail = within(await screen.findByRole('dialog', { name: 'Local Custom Soundboard' }));
    expect(localDetail.queryByText('Dependencies')).toBeNull();
  });

  it('omits ID sort, splits status sort into Enabled and Disabled, hides Uninstalled and zero-count scope filters', async () => {
    await renderAndWait(<App />);

    const scopeGroup = within(screen.getByRole('group', { name: 'Scope' }));
    expect(scopeGroup.queryByRole('button', { name: /Uninstalled/ })).toBeNull();
    expect(scopeGroup.getByRole('button', { name: /Workshop/ })).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Minimalist HUD v3' }));
    const hudSheet = await screen.findByRole('dialog', { name: 'Minimalist HUD v3' });
    fireEvent.click(within(hudSheet).getByRole('button', { name: 'Move to Manual' }));
    await waitFor(() => expect(scopeGroup.queryByRole('button', { name: /Workshop/ })).toBeNull());
    pressEscape();

    fireEvent.click(screen.getByRole('combobox', { name: 'Sort' }));
    const libSortMenu = within(await screen.findByRole('listbox', { name: 'Sort' }));
    expect(libSortMenu.queryByRole('option', { name: 'ID' })).toBeNull();
    expect(libSortMenu.queryByRole('option', { name: 'Status' })).toBeNull();
    expect(libSortMenu.getByRole('option', { name: 'Enabled' })).toBeTruthy();
    expect(libSortMenu.getByRole('option', { name: 'Disabled' })).toBeTruthy();
    pressEscape();

    const { content, contentEl } = await openOrganize();
    await content.findByText('Legacy Rain Overhaul');

    fireEvent.click(content.getByRole('combobox', { name: 'Sort' }));
    const orgSortMenu = within(await screen.findByRole('listbox', { name: 'Sort' }));
    expect(orgSortMenu.queryByRole('option', { name: 'ID' })).toBeNull();
    expect(orgSortMenu.queryByRole('option', { name: 'Status' })).toBeNull();
    fireEvent.click(orgSortMenu.getByRole('option', { name: 'Disabled' }));
    expect(contentEl.querySelectorAll('.l4a-list-row')[0]?.textContent ?? '').toContain('Local Custom Soundboard');

    selectOption('Sort', 'Enabled', contentEl);
    expect(contentEl.querySelectorAll('.l4a-list-row')[0]?.textContent ?? '').not.toContain('Local Custom Soundboard');
  });

  it('displays VPK content tags, filters by tag/search alias, and toggles idiomatic Chinese weapon names in Settings', async () => {
    setAppLanguage('zh');
    await renderAndWait(<App />, 'Tactical M4A1 SOPMOD');

    const workspace = within(screen.getByRole('main'));
    expect(workspace.getByRole('button', { name: '按标签筛选：Rochelle' })).toBeTruthy();
    expect(workspace.getByRole('button', { name: '按标签筛选：Tank' })).toBeTruthy();
    expect(workspace.getAllByRole('button', { name: '按标签筛选：声音包' }).length).toBeGreaterThan(0);

    const pumpChip = workspace.getByRole('button', { name: '按标签筛选：木喷' });
    expect(pumpChip).toBeTruthy();
    expect(workspace.getByRole('button', { name: '按标签筛选：微冲' })).toBeTruthy();

    fireEvent.click(pumpChip);
    expect(workspace.getByText('Tactical M4A1 SOPMOD')).toBeTruthy();
    expect(workspace.queryByText('Local Custom Soundboard')).toBeNull();
    fireEvent.click(workspace.getByRole('button', { name: '按标签筛选：木喷' }));
    expect(workspace.getByText('Local Custom Soundboard')).toBeTruthy();

    const searchInput = workspace.getByPlaceholderText('名称、作者、ID、地图 ID、文件名');
    fireEvent.change(searchInput, { target: { value: '微冲' } });
    expect(workspace.getByText('Tactical M4A1 SOPMOD')).toBeTruthy();
    expect(workspace.queryByText('Local Custom Soundboard')).toBeNull();
    fireEvent.change(searchInput, { target: { value: '' } });

    fireEvent.click(workspace.getByRole('button', { name: 'Tactical M4A1 SOPMOD' }));
    const sheet = await screen.findByRole('dialog', { name: 'Tactical M4A1 SOPMOD' });
    expect(within(sheet).getByText('包内检测内容')).toBeTruthy();
    for (const label of ['按标签筛选：木喷', '按标签筛选：微冲', '按标签筛选：模型']) {
      expect(within(sheet).getByRole('button', { name: label })).toBeTruthy();
    }
    pressEscape();

    const rail = within(screen.getByRole('navigation', { name: '主导航' }));
    fireEvent.click(rail.getByRole('button', { name: '设置' }));
    fireEvent.click(await workspace.findByRole('button', { name: '外观与语言' }));

    for (const name of ['木喷', '铁喷', '一代连喷', '二代连喷', '微冲']) expect(workspace.getByText(name)).toBeTruthy();
    fireEvent.click(workspace.getByRole('switch', { name: '武器标签使用地道简称' }));
    for (const name of ['泵式霰弹枪', '铬式霰弹枪', '自动霰弹枪', '多功能霰弹枪', '消音冲锋枪']) expect(workspace.getByText(name)).toBeTruthy();

    fireEvent.click(await screen.findByRole('button', { name: '保存' }));
    await waitFor(() => expect(screen.queryByRole('button', { name: '保存' })).toBeNull());

    fireEvent.click(rail.getByRole('button', { name: '组件库' }));
    expect(await workspace.findByRole('button', { name: '按标签筛选：泵式霰弹枪' })).toBeTruthy();
    expect(workspace.getByRole('button', { name: '按标签筛选：消音冲锋枪' })).toBeTruthy();
    expect(workspace.getByRole('button', { name: '按标签筛选：Rochelle' })).toBeTruthy();

    fireEvent.click(workspace.getByRole('button', { name: '列表' }));
    expect(workspace.getByRole('button', { name: '按标签筛选：泵式霰弹枪' })).toBeTruthy();
    expect(workspace.getByRole('button', { name: '按标签筛选：Rochelle' })).toBeTruthy();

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
    await renderAndWait(<App />, 'Local Custom Soundboard');

    const workspace = within(screen.getByRole('main'));
    expect(workspace.getByText('Chernobyl: Chapter One')).toBeTruthy();

    fireEvent.click(workspace.getByRole('button', { name: 'Local Custom Soundboard' }));
    const detailSheet = await screen.findByRole('dialog', { name: 'Local Custom Soundboard' });
    fireEvent.click(within(detailSheet).getByRole('button', { name: 'Filter by tag: Rochelle' }));

    await waitFor(() => expect(workspace.queryByText('Chernobyl: Chapter One')).toBeNull());
    expect(workspace.getByText('Local Custom Soundboard')).toBeTruthy();

    fireEvent.click(workspace.getByRole('button', { name: /Audio & Atmosphere/i }));
    fireEvent.click(await workspace.findByRole('button', { name: /^Bundles/i }));
    fireEvent.click((await workspace.findAllByRole('button', { name: 'Open in Library' }))[0]);

    expect(await workspace.findByText('Chernobyl Assets Pack')).toBeTruthy();
    const titles = Array.from(document.querySelectorAll('.l4a-addon-title')).map((el) => el.textContent);
    expect(titles).toContain('Chernobyl: Chapter One');
  });
});
