import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { type GameInstanceStatus } from './api/ipc';
import { previewEngine } from './api/previewStore';
import { App } from './App';
import {
  createGameStatus,
  emitCoreEvent,
  mockInvokeMap,
  openOrganize,
  pressEscape,
  renderAndWait,
  setupAppTestHooks,
  setupTauriSnapshot,
} from './test/appHarness';

vi.mock('@tauri-apps/api/core', async () => (await import('./test/appHarness')).tauriCoreMock);
vi.mock('@tauri-apps/api/window', async () => (await import('./test/appHarness')).tauriWindowMock);
vi.mock('@tauri-apps/api/event', async () => (await import('./test/appHarness')).tauriEventMock);

describe('Left4Addons v2 — Organize folders & load priority flows', () => {
  setupAppTestHooks();

  it('supports tree folder creation, random single-select roll, collection import, safe delete policy, and hides Library folder dropdown', async () => {
    await renderAndWait(<App />);

    expect(screen.queryByRole('combobox', { name: 'Folder' })).toBeNull();

    const { treeNav, content } = await openOrganize(/Audio & Atmosphere/);
    fireEvent.click(await content.findByRole('button', { name: 'Roll Random' }));
    await waitFor(() => expect(screen.getByText(/Enabled \d+ · Disabled \d+|No changes/)).toBeTruthy());

    fireEvent.contextMenu(treeNav.getByRole('button', { name: /Campaigns/ }));
    fireEvent.click(within(await screen.findByRole('menu', { name: 'Campaigns' })).getByRole('menuitem', { name: 'New Subfolder' }));
    const folderDialog = await screen.findByRole('dialog', { name: 'New Folder' });
    expect(within(folderDialog).getByRole('button', { name: '#2D6A4F' }).getAttribute('data-selected')).toBe('true');
    fireEvent.change(within(folderDialog).getByLabelText('Folder Name'), { target: { value: 'Night Campaigns' } });
    fireEvent.click(within(folderDialog).getByRole('button', { name: /Lockstep/ }));
    fireEvent.click(within(folderDialog).getByRole('button', { name: 'Save' }));

    await waitFor(() => expect(treeNav.getByRole('button', { name: /Night Campaigns/ })).toBeTruthy());

    fireEvent.click(treeNav.getByRole('button', { name: 'New Folder' }));
    const rootDialog = await screen.findByRole('dialog', { name: 'New Folder' });
    const selectedRootSwatch = rootDialog.querySelector('.l4a-swatch[data-selected="true"]');
    expect(selectedRootSwatch).toBeTruthy();
    expect(['#006399', '#964422']).not.toContain(selectedRootSwatch?.getAttribute('aria-label'));
    pressEscape();

    fireEvent.contextMenu(treeNav.getByRole('button', { name: /Night Campaigns/ }));
    fireEvent.click(within(await screen.findByRole('menu', { name: 'Night Campaigns' })).getByRole('menuitem', { name: 'Delete Folder' }));
    const delDialog = await screen.findByRole('dialog', { name: /Delete folder "Night Campaigns"/ });
    expect(within(delDialog).getByText(/No VPK files on disk will be deleted/)).toBeTruthy();
    fireEvent.click(within(delDialog).getByRole('button', { name: 'Delete' }));
    await waitFor(() => expect(treeNav.queryByRole('button', { name: /Night Campaigns/ })).toBeNull());

    fireEvent.click(treeNav.getByRole('button', { name: /Friday Coop Essential Pack/ }));
    fireEvent.click(await content.findByRole('button', { name: 'Organize as Folder' }));
    await waitFor(() => expect(treeNav.getAllByRole('button', { name: /Friday Coop Essential Pack/ }).length).toBeGreaterThanOrEqual(2));
  });

  it('moves addons and un-nests subfolders via M3 pointer drag-and-drop and labels Workshop-only folders accurately', async () => {
    await renderAndWait(<App />);

    const { treeNav, content } = await openOrganize(/QoL & Visuals/);
    expect(await content.findByText('Minimalist HUD v3')).toBeTruthy();
    expect(content.getAllByText('Workshop').length).toBeGreaterThanOrEqual(1);
    expect(content.queryByText('Empty')).toBeNull();

    fireEvent.click(treeNav.getByRole('button', { name: /Unorganized/ }));
    const m4Row = (await content.findByRole('button', { name: /Tactical M4A1 SOPMOD/ })).closest('.l4a-draggable-item') as HTMLElement;
    const qolDropRow = treeNav.getByRole('button', { name: /QoL & Visuals/ }).closest('[data-organize-drop-zone]') as HTMLElement;

    fireEvent.pointerDown(m4Row, { button: 0, pointerId: 1, clientX: 480, clientY: 320 });
    fireEvent.pointerMove(qolDropRow, { pointerId: 1, clientX: 120, clientY: 260 });
    expect(document.querySelector('.l4a-drag-ghost')).toBeTruthy();
    fireEvent.pointerUp(qolDropRow, { pointerId: 1, clientX: 120, clientY: 260 });

    await waitFor(() => expect(content.queryByText('Tactical M4A1 SOPMOD')).toBeNull());
    expect(screen.getByText(/Moved 1 to folder/)).toBeTruthy();

    expect(treeNav.queryByRole('button', { name: /Featured Maps/ })).toBeNull();
    fireEvent.click(treeNav.getByRole('button', { name: 'Expand subfolder' }));
    const featuredRow = (await treeNav.findByRole('button', { name: /Featured Maps/ })).closest('.l4a-tree-row') as HTMLElement;
    fireEvent.pointerDown(featuredRow, { button: 0, pointerId: 2, clientX: 120, clientY: 220 });
    fireEvent.pointerMove(featuredRow, { pointerId: 2, clientX: 120, clientY: 190 });

    const rootDropZone = (await screen.findByText('Drop here to move to top level')).closest('[data-organize-drop-zone]') as HTMLElement;
    fireEvent.pointerMove(rootDropZone, { pointerId: 2, clientX: 120, clientY: 175 });
    fireEvent.pointerUp(rootDropZone, { pointerId: 2, clientX: 120, clientY: 175 });

    await waitFor(async () => {
      const snap = await previewEngine.getDashboardSnapshot();
      expect(snap.folders.find((f) => f.name === 'Featured Maps')?.parentId).toBeNull();
    });
  });

  it('shows clickable folder badges in Library that jump to Organize, prevents bundle leaks in Organize, removes redundant folder switches, uses radio buttons for single-select folders, and groups bundles in Add Addons picker', async () => {
    await renderAndWait(<App />);

    const featuredFolderBtn = screen.getByRole('button', { name: 'Open folder: Campaigns / Featured Maps' });
    expect(featuredFolderBtn).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Open folder: Campaigns' })).toBeTruthy();

    fireEvent.click(featuredFolderBtn);
    const jumpedTreeNav = within(await screen.findByRole('navigation', { name: 'Folder tree navigation' }));
    const jumpedContent = within(document.querySelector('.l4a-organize-content') as HTMLElement);
    expect(await jumpedContent.findByPlaceholderText('Search in Featured Maps')).toBeTruthy();
    expect(await jumpedContent.findByText('Yama Campaign Remastered')).toBeTruthy();
    expect(jumpedTreeNav.getByRole('button', { name: /Featured Maps/ }).getAttribute('aria-current')).toBe('page');

    fireEvent.click(screen.getByRole('button', { name: 'Library' }));
    await screen.findByText('Chernobyl: Chapter One');

    fireEvent.click(screen.getByRole('button', { name: 'Chernobyl: Chapter One' }));
    const bundleSheet = await screen.findByRole('dialog', { name: 'Chernobyl: Chapter One' });
    expect(within(bundleSheet).getByText('Folder')).toBeTruthy();
    expect(within(bundleSheet).getByText('Campaigns')).toBeTruthy();
    pressEscape();

    const { treeNav, content, contentEl } = await openOrganize();
    const headerEl = document.querySelector('.l4a-organize-header') as HTMLElement;
    expect(headerEl.querySelector('input')).toBeNull();
    expect(content.getByPlaceholderText('Search current page')).toBeTruthy();
    expect(contentEl.querySelectorAll('.l4a-folder-tile').length).toBe(0);

    fireEvent.click(treeNav.getByRole('button', { name: /Campaigns/ }));
    expect(await content.findByPlaceholderText('Search in Campaigns')).toBeTruthy();
    const subfolderTiles = Array.from(contentEl.querySelectorAll('.l4a-folder-tile'));
    expect(subfolderTiles.length).toBe(1);
    expect(subfolderTiles[0].querySelector('[role="switch"]')).toBeNull();
    const tileChevron = subfolderTiles[0].querySelector('.l4a-folder-tile-chevron') as HTMLElement;
    expect(tileChevron).toBeTruthy();
    fireEvent.click(tileChevron);
    expect(await content.findByText('Yama Campaign Remastered')).toBeTruthy();

    fireEvent.click(treeNav.getByRole('button', { name: /Unorganized/ }));
    expect(await content.findByText('Tactical M4A1 SOPMOD')).toBeTruthy();
    expect(content.queryByText('Chernobyl: Chapter One')).toBeNull();

    fireEvent.click(treeNav.getByRole('button', { name: /QoL & Visuals/ }));
    expect(await content.findByText('Minimalist HUD v3')).toBeTruthy();
    expect(content.queryByText('Chernobyl: Chapter One')).toBeNull();

    fireEvent.click(treeNav.getByRole('button', { name: /Audio & Atmosphere/ }));
    await content.findByText('Legacy Rain Overhaul');
    expect(content.queryByText('Chernobyl: Chapter One')).toBeNull();
    expect(contentEl.querySelectorAll('[role="switch"]').length).toBe(0);
    for (const label of ['Add Addons', 'New Subfolder', 'Edit', 'Delete']) {
      expect(content.queryByRole('button', { name: label })).toBeNull();
    }

    expect(content.getAllByRole('radio').length).toBe(2);
    fireEvent.click(content.getByRole('radio', { name: 'Local Custom Soundboard' }));
    await waitFor(() => {
      expect(content.getByRole('radio', { name: 'Local Custom Soundboard' }).getAttribute('aria-checked')).toBe('true');
      expect(content.getByRole('radio', { name: 'Legacy Rain Overhaul' }).getAttribute('aria-checked')).toBe('false');
    });

    const rainRow = content.getByRole('button', { name: /Legacy Rain Overhaul/ }).closest('.l4a-list-row') as HTMLElement;
    fireEvent.contextMenu(rainRow);
    const itemMenu = within(await screen.findByRole('menu', { name: 'Legacy Rain Overhaul' }));
    expect(itemMenu.getByRole('menuitem', { name: 'Move to Folder' })).toBeTruthy();
    expect(itemMenu.getByRole('menuitem', { name: 'Remove from folder' })).toBeTruthy();
    pressEscape();

    fireEvent.contextMenu(treeNav.getByRole('button', { name: /Audio & Atmosphere/ }));
    fireEvent.click(within(await screen.findByRole('menu', { name: /Audio & Atmosphere/ })).getByRole('menuitem', { name: 'Add Addons' }));
    const addDialog = within(await screen.findByRole('dialog', { name: /Add Addons/ }));
    expect(addDialog.getByText('Chernobyl: Chapter One')).toBeTruthy();
    expect(addDialog.queryByText('Chernobyl Assets Pack')).toBeNull();
    fireEvent.click(addDialog.getByRole('button', { name: /Unorganized/ }));
    expect(addDialog.getByText('Tactical M4A1 SOPMOD')).toBeTruthy();
    expect(addDialog.queryByText('Chernobyl: Chapter One')).toBeNull();
    pressEscape();
    expect(screen.queryByRole('dialog', { name: /Add Addons/ })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'New Folder' }));
    const newFolderDialog = await screen.findByRole('dialog', { name: 'New Folder' });
    fireEvent.click(within(newFolderDialog).getByRole('combobox', { name: 'Parent Folder' }));
    expect(screen.getByRole('listbox', { name: 'Parent Folder' })).toBeTruthy();
    pressEscape();
    expect(screen.queryByRole('listbox', { name: 'Parent Folder' })).toBeNull();
    expect(screen.getByRole('dialog', { name: 'New Folder' })).toBeTruthy();
    pressEscape();
    expect(screen.queryByRole('dialog', { name: 'New Folder' })).toBeNull();
  });

  it('manages addon load priority from Detail Sheet, Organize LoadPriorityPane, and Library priority sort', async () => {
    await renderAndWait(<App />);

    fireEvent.click(await screen.findByRole('button', { name: 'Yama Campaign Remastered' }));
    const detailDialog = await screen.findByRole('dialog', { name: 'Yama Campaign Remastered' });
    expect(within(detailDialog).getByText('Load Priority')).toBeTruthy();
    fireEvent.click(within(detailDialog).getByRole('button', { name: 'Manage Order' }));

    expect(await screen.findByRole('heading', { name: 'Addon Load Priority' })).toBeTruthy();
    expect(screen.getByText('Default Order')).toBeTruthy();

    const priorityList = screen.getByRole('list', { name: 'Addon Load Priority' });
    const initialRows = within(priorityList).getAllByRole('listitem');
    expect(initialRows.length).toBeGreaterThanOrEqual(3);

    const lastRow = initialRows[initialRows.length - 1];
    const lastRowTitle = lastRow.querySelector('.md-title-small')?.textContent ?? '';
    expect(lastRowTitle.length).toBeGreaterThan(0);
    fireEvent.click(within(lastRow).getByRole('button', { name: 'Move to top' }));

    fireEvent.click(await screen.findByRole('button', { name: 'Save & Apply' }));
    await waitFor(() => {
      expect(screen.getByText('Custom Order')).toBeTruthy();
      expect(screen.queryByRole('button', { name: 'Save & Apply' })).toBeNull();
    });
    const savedRows = within(screen.getByRole('list', { name: 'Addon Load Priority' })).getAllByRole('listitem');
    expect(savedRows[0].textContent).toContain(lastRowTitle);

    fireEvent.click(within(savedRows[0]).getByRole('button', { name: 'Priority rank #1' }));
    const rankInput = within(screen.getByRole('list', { name: 'Addon Load Priority' })).getByRole('textbox', { name: 'Jump to priority rank' });
    fireEvent.change(rankInput, { target: { value: '3' } });
    fireEvent.keyDown(rankInput, { key: 'Enter' });

    fireEvent.click(await screen.findByRole('button', { name: 'Discard' }));
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Save & Apply' })).toBeNull());

    fireEvent.click(screen.getByRole('button', { name: 'Library' }));
    await screen.findByText('Chernobyl: Chapter One');
    fireEvent.click(screen.getByRole('combobox', { name: 'Sort' }));
    fireEvent.click(screen.getByRole('option', { name: 'Load Priority' }));
    expect(await screen.findByText('#1')).toBeTruthy();

    const { treeNav } = await openOrganize();
    expect(screen.queryByRole('list', { name: 'Addon Load Priority' })).toBeNull();
    fireEvent.click(treeNav.getByRole('button', { name: /Load Priority/ }));
    fireEvent.click(await screen.findByRole('button', { name: 'Reset to Default' }));
    await waitFor(() => expect(screen.getByText('Default Order')).toBeTruthy());
  });

  it('handles addonlistOutOfSync recovery and preserves Hotplug toast when saving load priority live', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      const installedEnabled = s.addons.filter((a) => a.installState === 'installed' && a.enabled).map((a) => a.id);
      s.config.enableHotplug = true;
      s.config.enableLiveHotplug = true;
      s.loadPriority = { customOrderActive: true, orderedAddonIds: installedEnabled, addonlistFound: true, addonlistOutOfSync: true, addonlistDisabledAddonIds: [] };
    });
    const gameStatus = createGameStatus({
      state: 'hook_ready', pid: 4242, hookAttached: true, hookDllStaged: true, insecureMode: true,
      phase: 'in_game', currentMap: 'c1m1_hotel',
    });

    mockInvokeMap(() => snapshot, {
      get_game_instance_status: () => structuredClone(gameStatus),
      get_steam_capabilities: { steamRunning: false, sdkLoaded: false, subscribedCount: 0, subscribedIds: [], message: 'offline' },
      set_addon_load_order: (args) => {
        const addonIds = (args.addonIds as string[]) ?? [];
        snapshot.loadPriority = { ...snapshot.loadPriority!, customOrderActive: addonIds.length > 0, orderedAddonIds: addonIds, addonlistOutOfSync: false };
        emitCoreEvent({
          type: 'addon_hotplug_applied',
          report: { applied: true, phase: 'in_game', deferredToMainMenu: true, mountedVpks: ['mod_a.vpk'], unmountedVpks: [], executedCommands: [], warnings: [] },
        });
        return { orderedCount: addonIds.length, addonlistSynced: true, appliedLive: true, requiresRestart: false, warnings: [] };
      },
    });

    await renderAndWait(<App />);
    await openOrganize(/Load Priority/);

    expect(await screen.findByText('Out of Sync')).toBeTruthy();
    expect(document.querySelector('.l4a-priority-pane .l4a-callout')).toBeNull();
    expect(document.querySelector('.l4a-priority-pane .md-segmented')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Import from addonlist.txt' })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Reapply Saved Order' }));
    await waitFor(() => expect(screen.queryByText('Out of Sync')).toBeNull());
    expect(screen.queryByText('Load priority saved and applied live via Hotplug')).toBeNull();
  });

  it('supports scope checkbox, filtered context-menu move, and prompts to reload addons when Hotplug connects after an unhooked order change', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      const installedIds = s.addons.filter((a) => a.installState === 'installed').map((a) => a.id);
      s.config.enableHotplug = true;
      s.config.enableLiveHotplug = true;
      s.loadPriority = { customOrderActive: false, orderedAddonIds: installedIds, addonlistFound: true, addonlistOutOfSync: false, addonlistDisabledAddonIds: [] };
    });

    let currentGameStatus: GameInstanceStatus = createGameStatus({
      state: 'running_insecure_unattached', pid: 7777, hookAttached: false,
      hookDllStaged: true, insecureMode: true, canAttachHook: true, phase: 'main_menu',
    });
    const syncCalls: Array<{ forceFullReload: boolean }> = [];

    mockInvokeMap(() => snapshot, {
      get_game_instance_status: () => structuredClone(currentGameStatus),
      get_steam_capabilities: { steamRunning: false, sdkLoaded: false, subscribedCount: 0, subscribedIds: [], message: 'offline' },
      set_addon_load_order: (args) => {
        const addonIds = (args.addonIds as string[]) ?? [];
        snapshot.loadPriority = { ...snapshot.loadPriority!, customOrderActive: addonIds.length > 0, orderedAddonIds: addonIds, addonlistOutOfSync: false };
        return { orderedCount: addonIds.length, addonlistSynced: true, appliedLive: false, requiresRestart: true, warnings: [] };
      },
      attach_game_hook: () => {
        currentGameStatus = { ...currentGameStatus, state: 'hook_ready', hookAttached: true, canAttachHook: false, mountedVpkCount: 4 };
        return structuredClone(currentGameStatus);
      },
      sync_game_hotplug: (args) => {
        syncCalls.push({ forceFullReload: Boolean(args.forceFullReload) });
        return { applied: true, phase: 'main_menu', unmountedVpks: [], mountedVpks: ['mod_a.vpk'], executedCommands: [], deferredToMainMenu: false, warnings: [] };
      },
    });

    await renderAndWait(<App />);
    await openOrganize(/Load Priority/);
    expect(await screen.findByRole('heading', { name: 'Addon Load Priority' })).toBeTruthy();

    expect(document.querySelector('.l4a-priority-pane .l4a-callout')).toBeNull();
    expect(document.querySelector('.l4a-priority-pane .md-segmented')).toBeNull();
    const showDisabledBox = screen.getByRole('checkbox', { name: 'Show disabled' });
    expect(showDisabledBox.getAttribute('aria-checked')).toBe('false');

    const getListRows = () => within(screen.getByRole('list', { name: 'Addon Load Priority' })).getAllByRole('listitem');
    const initialEnabledCount = getListRows().length;
    fireEvent.click(showDisabledBox);
    expect(showDisabledBox.getAttribute('aria-checked')).toBe('true');
    expect(getListRows().length).toBeGreaterThan(initialEnabledCount);

    fireEvent.change(screen.getByPlaceholderText('Search addons to locate or reorder…'), { target: { value: 'a' } });
    const filteredRows = getListRows();
    expect(filteredRows.length).toBeGreaterThanOrEqual(2);
    expect((within(filteredRows[1]).getByRole('button', { name: 'Drag to reorder load priority' }) as HTMLButtonElement).disabled).toBe(false);

    const firstTitleBefore = filteredRows[0].querySelector('.md-title-small')?.textContent ?? '';
    const secondTitleBefore = filteredRows[1].querySelector('.md-title-small')?.textContent ?? '';
    fireEvent.contextMenu(filteredRows[1]);
    const moveAboveBtn = await screen.findByRole('menuitem', { name: 'Move above previous addon' });
    expect(screen.getByRole('menuitem', { name: 'Move below next addon' })).toBeTruthy();
    fireEvent.click(moveAboveBtn);

    const filteredRowsAfter = getListRows();
    expect(filteredRowsAfter[0].querySelector('.md-title-small')?.textContent).toBe(secondTitleBefore);
    expect(filteredRowsAfter[1].querySelector('.md-title-small')?.textContent).toBe(firstTitleBefore);

    fireEvent.click(await screen.findByRole('button', { name: 'Save & Apply' }));
    expect(await screen.findByText('Please restart the game or connect Hotplug for the new order to take effect')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: /Attach Hotplug/i }));
    expect(await screen.findByText('Hotplug connected. Reload addons now to apply the new load order?')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Reload Addons' }));
    await waitFor(() => expect(syncCalls).toEqual([{ forceFullReload: true }]));
    expect(screen.queryByText('Hotplug connected. Reload addons now to apply the new load order?')).toBeNull();
  });
});
