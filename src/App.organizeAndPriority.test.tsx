import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { createDefaultGameInstanceStatus, type GameInstanceStatus } from './api/ipc';
import { previewEngine } from './api/previewStore';
import { App } from './App';
import { emitCoreEvent, invokeMock, setTauriMode, setupAppTestHooks } from './test/appHarness';

vi.mock('@tauri-apps/api/core', async () => (await import('./test/appHarness')).tauriCoreMock);
vi.mock('@tauri-apps/api/window', async () => (await import('./test/appHarness')).tauriWindowMock);
vi.mock('@tauri-apps/api/event', async () => (await import('./test/appHarness')).tauriEventMock);

describe('Left4Addons v2 — Organize folders & load priority flows', () => {
  setupAppTestHooks();

  it('supports tree folder creation, random single-select roll, collection import, safe delete policy, and hides Library folder dropdown', async () => {
    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');

    // 1. Library toolbar omits the Folder dropdown filter
    expect(screen.queryByRole('combobox', { name: 'Folder' })).toBeNull();

    // 2. Navigate to Organize and inspect SingleRandom folder + Roll Random
    fireEvent.click(screen.getByRole('button', { name: 'Organize' }));
    const treeNav = within(
      await screen.findByRole('navigation', { name: 'Folder tree navigation' }),
    );
    const content = within(document.querySelector('.l4a-organize-content') as HTMLElement);
    fireEvent.click(treeNav.getByRole('button', { name: /Audio & Atmosphere/ }));
    const rollBtn = await content.findByRole('button', { name: 'Roll Random' });
    fireEvent.click(rollBtn);
    await waitFor(() => {
      expect(screen.getByText(/Enabled \d+ · Disabled \d+|No changes/)).toBeTruthy();
    });

    // 3. Create a nested subfolder under Campaigns via right-click context menu & verify parent color inheritance
    fireEvent.contextMenu(treeNav.getByRole('button', { name: /Campaigns/ }));
    const campaignsMenu = await screen.findByRole('menu', { name: 'Campaigns' });
    fireEvent.click(within(campaignsMenu).getByRole('menuitem', { name: 'New Subfolder' }));
    const folderDialog = await screen.findByRole('dialog', { name: 'New Folder' });
    // Campaigns has color #2D6A4F -> new subfolder inherits it by default
    expect(
      within(folderDialog).getByRole('button', { name: '#2D6A4F' }).getAttribute('data-selected'),
    ).toBe('true');
    const nameInput = within(folderDialog).getByLabelText('Folder Name');
    fireEvent.change(nameInput, { target: { value: 'Night Campaigns' } });
    fireEvent.click(within(folderDialog).getByRole('button', { name: /Lockstep/ }));
    fireEvent.click(within(folderDialog).getByRole('button', { name: 'Save' }));

    await waitFor(() => {
      expect(treeNav.getByRole('button', { name: /Night Campaigns/ })).toBeTruthy();
    });

    // Top-level new folder picks randomly from least-used palette colors (not already used by root folders)
    fireEvent.click(treeNav.getByRole('button', { name: 'New Folder' }));
    const rootDialog = await screen.findByRole('dialog', { name: 'New Folder' });
    const selectedRootSwatch = rootDialog.querySelector('.l4a-swatch[data-selected="true"]');
    expect(selectedRootSwatch).toBeTruthy();
    expect(['#006399', '#964422']).not.toContain(
      selectedRootSwatch?.getAttribute('aria-label'),
    );
    fireEvent.keyDown(window, { key: 'Escape' });

    // 4. Delete the newly created subfolder via right-click context menu -> DeleteFolderDialog
    fireEvent.contextMenu(treeNav.getByRole('button', { name: /Night Campaigns/ }));
    const nightMenu = await screen.findByRole('menu', { name: 'Night Campaigns' });
    fireEvent.click(within(nightMenu).getByRole('menuitem', { name: 'Delete Folder' }));
    const delDialog = await screen.findByRole('dialog', {
      name: /Delete folder "Night Campaigns"/,
    });
    expect(within(delDialog).getByText(/No VPK files on disk will be deleted/)).toBeTruthy();
    fireEvent.click(within(delDialog).getByRole('button', { name: 'Delete' }));
    await waitFor(() => {
      expect(treeNav.queryByRole('button', { name: /Night Campaigns/ })).toBeNull();
    });

    // 5. Tracked Collection 1-click "Organize as Folder" creates & navigates to folder
    fireEvent.click(treeNav.getByRole('button', { name: /Friday Coop Essential Pack/ }));
    const importBtn = await content.findByRole('button', { name: 'Organize as Folder' });
    fireEvent.click(importBtn);
    await waitFor(() => {
      expect(
        treeNav.getAllByRole('button', { name: /Friday Coop Essential Pack/ }).length,
      ).toBeGreaterThanOrEqual(2);
    });
  });

  it('moves addons and un-nests subfolders via M3 pointer drag-and-drop and labels Workshop-only folders accurately', async () => {
    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');

    fireEvent.click(screen.getByRole('button', { name: 'Organize' }));
    const treeNav = within(
      await screen.findByRole('navigation', { name: 'Folder tree navigation' }),
    );
    const content = within(document.querySelector('.l4a-organize-content') as HTMLElement);

    // QoL & Visuals contains a Workshop-directory addon (Minimalist HUD v3): must show "Workshop", never "Empty"!
    fireEvent.click(treeNav.getByRole('button', { name: /QoL & Visuals/ }));
    expect(await content.findByText('Minimalist HUD v3')).toBeTruthy();
    expect(content.getAllByText('Workshop').length).toBeGreaterThanOrEqual(1);
    expect(content.queryByText('Empty')).toBeNull();

    // Navigate to Unorganized and pointer-drag Tactical M4A1 SOPMOD onto QoL & Visuals in the sidebar
    fireEvent.click(treeNav.getByRole('button', { name: /Unorganized/ }));
    const m4Button = await content.findByRole('button', { name: /Tactical M4A1 SOPMOD/ });
    const m4Row = m4Button.closest('.l4a-draggable-item') as HTMLElement;
    const qolDropRow = treeNav
      .getByRole('button', { name: /QoL & Visuals/ })
      .closest('[data-organize-drop-zone]') as HTMLElement;

    fireEvent.pointerDown(m4Row, { button: 0, pointerId: 1, clientX: 480, clientY: 320 });
    fireEvent.pointerMove(qolDropRow, { pointerId: 1, clientX: 120, clientY: 260 });
    expect(document.querySelector('.l4a-drag-ghost')).toBeTruthy();
    fireEvent.pointerUp(qolDropRow, { pointerId: 1, clientX: 120, clientY: 260 });

    await waitFor(() => {
      expect(content.queryByText('Tactical M4A1 SOPMOD')).toBeNull();
    });
    expect(screen.getByText(/Moved 1 to folder/)).toBeTruthy();

    // Expand Campaigns via its sidebar chevron (tree starts collapsed by default), then un-nest Featured Maps
    expect(treeNav.queryByRole('button', { name: /Featured Maps/ })).toBeNull();
    const expandBtn = treeNav.getByRole('button', { name: 'Expand subfolder' });
    fireEvent.click(expandBtn);
    const featuredBtn = await treeNav.findByRole('button', { name: /Featured Maps/ });
    const featuredRow = featuredBtn.closest('.l4a-tree-row') as HTMLElement;
    fireEvent.pointerDown(featuredRow, { button: 0, pointerId: 2, clientX: 120, clientY: 220 });
    fireEvent.pointerMove(featuredRow, { pointerId: 2, clientX: 120, clientY: 190 });

    const rootDropBanner = await screen.findByText('Drop here to move to top level');
    const rootDropZone = rootDropBanner.closest('[data-organize-drop-zone]') as HTMLElement;
    fireEvent.pointerMove(rootDropZone, { pointerId: 2, clientX: 120, clientY: 175 });
    fireEvent.pointerUp(rootDropZone, { pointerId: 2, clientX: 120, clientY: 175 });

    await waitFor(async () => {
      const snap = await previewEngine.getDashboardSnapshot();
      const featured = snap.folders.find((f) => f.name === 'Featured Maps');
      expect(featured?.parentId).toBeNull();
    });
  });

  it('shows clickable folder badges in Library that jump to Organize, prevents bundle leaks in Organize, removes redundant folder switches, uses radio buttons for single-select folders, and groups bundles in Add Addons picker', async () => {
    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');

    // 1. Library Grid displays clickable folder badges on both bundles and standalone addons
    const featuredFolderBtn = screen.getByRole('button', {
      name: 'Open folder: Campaigns / Featured Maps',
    });
    expect(featuredFolderBtn).toBeTruthy();
    expect(
      screen.getByRole('button', { name: 'Open folder: Campaigns' }),
    ).toBeTruthy();

    // Clicking a card's nested folder badge jumps directly to that folder in Organize and expands its parent
    fireEvent.click(featuredFolderBtn);
    const jumpedTreeNav = within(
      await screen.findByRole('navigation', { name: 'Folder tree navigation' }),
    );
    const jumpedContent = within(document.querySelector('.l4a-organize-content') as HTMLElement);
    expect(await jumpedContent.findByPlaceholderText('Search in Featured Maps')).toBeTruthy();
    expect(await jumpedContent.findByText('Yama Campaign Remastered')).toBeTruthy();
    expect(
      jumpedTreeNav
        .getByRole('button', { name: /Featured Maps/ })
        .getAttribute('aria-current'),
    ).toBe('page');

    // Return to Library for BundleDetailSheet check
    fireEvent.click(screen.getByRole('button', { name: 'Library' }));
    await screen.findByText('Chernobyl: Chapter One');

    // 2. BundleDetailSheet displays the bundle's folder membership
    fireEvent.click(screen.getByRole('button', { name: 'Chernobyl: Chapter One' }));
    const bundleSheet = await screen.findByRole('dialog', { name: 'Chernobyl: Chapter One' });
    expect(within(bundleSheet).getByText('Folder')).toBeTruthy();
    expect(within(bundleSheet).getByText('Campaigns')).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape' });

    // 3. Navigate to Organize -> All Addons hides folder tiles, and search bar lives in right content pane
    fireEvent.click(screen.getByRole('button', { name: 'Organize' }));
    const treeNav = within(
      await screen.findByRole('navigation', { name: 'Folder tree navigation' }),
    );
    const headerEl = document.querySelector('.l4a-organize-header') as HTMLElement;
    const contentEl = document.querySelector('.l4a-organize-content') as HTMLElement;
    const content = within(contentEl);

    expect(headerEl.querySelector('input')).toBeNull();
    expect(content.getByPlaceholderText('Search current page')).toBeTruthy();
    expect(contentEl.querySelectorAll('.l4a-folder-tile').length).toBe(0);

    // Clicking Campaigns shows Featured Maps subfolder tile (without switch) and clicking its `>` chevron opens it
    fireEvent.click(treeNav.getByRole('button', { name: /Campaigns/ }));
    expect(await content.findByPlaceholderText('Search in Campaigns')).toBeTruthy();
    const subfolderTiles = Array.from(contentEl.querySelectorAll('.l4a-folder-tile'));
    expect(subfolderTiles.length).toBe(1);
    expect(subfolderTiles[0].querySelector('[role="switch"]')).toBeNull();
    const tileChevron = subfolderTiles[0].querySelector('.l4a-folder-tile-chevron') as HTMLElement;
    expect(tileChevron).toBeTruthy();
    fireEvent.click(tileChevron);
    expect(await content.findByText('Yama Campaign Remastered')).toBeTruthy();

    // 4. Unorganized and QoL & Visuals must NOT leak Chernobyl bundle from Campaigns
    fireEvent.click(treeNav.getByRole('button', { name: /Unorganized/ }));
    expect(await content.findByText('Tactical M4A1 SOPMOD')).toBeTruthy();
    expect(content.queryByText('Chernobyl: Chapter One')).toBeNull();

    fireEvent.click(treeNav.getByRole('button', { name: /QoL & Visuals/ }));
    expect(await content.findByText('Minimalist HUD v3')).toBeTruthy();
    expect(content.queryByText('Chernobyl: Chapter One')).toBeNull();

    // 5. SingleRandom folder uses M3 Radio controls, omits inline CRUD buttons, and exposes Add Addons via right-click
    fireEvent.click(treeNav.getByRole('button', { name: /Audio & Atmosphere/ }));
    await content.findByText('Legacy Rain Overhaul');
    expect(content.queryByText('Chernobyl: Chapter One')).toBeNull();
    expect(contentEl.querySelectorAll('[role="switch"]').length).toBe(0);
    expect(content.queryByRole('button', { name: 'Add Addons' })).toBeNull();
    expect(content.queryByRole('button', { name: 'New Subfolder' })).toBeNull();
    expect(content.queryByRole('button', { name: 'Edit' })).toBeNull();
    expect(content.queryByRole('button', { name: 'Delete' })).toBeNull();

    const radios = content.getAllByRole('radio');
    expect(radios.length).toBe(2);
    // Select Local Custom Soundboard -> turns off Legacy Rain Overhaul atomically
    const soundboardRadio = content.getByRole('radio', { name: 'Local Custom Soundboard' });
    fireEvent.click(soundboardRadio);
    await waitFor(() => {
      expect(
        content.getByRole('radio', { name: 'Local Custom Soundboard' }).getAttribute('aria-checked'),
      ).toBe('true');
      expect(
        content.getByRole('radio', { name: 'Legacy Rain Overhaul' }).getAttribute('aria-checked'),
      ).toBe('false');
    });

    // Right-clicking an addon row opens its item context menu
    const rainRow = content
      .getByRole('button', { name: /Legacy Rain Overhaul/ })
      .closest('.l4a-list-row') as HTMLElement;
    fireEvent.contextMenu(rainRow);
    const itemMenu = await screen.findByRole('menu', { name: 'Legacy Rain Overhaul' });
    expect(within(itemMenu).getByRole('menuitem', { name: 'Move to Folder' })).toBeTruthy();
    expect(within(itemMenu).getByRole('menuitem', { name: 'Remove from folder' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape' });

    // 6. Add Addons dialog (opened via right-click on folder) groups multi-part bundles as 1 row and offers Unorganized filter
    fireEvent.contextMenu(treeNav.getByRole('button', { name: /Audio & Atmosphere/ }));
    const audioMenu = await screen.findByRole('menu', { name: /Audio & Atmosphere/ });
    fireEvent.click(within(audioMenu).getByRole('menuitem', { name: 'Add Addons' }));
    const addDialog = await screen.findByRole('dialog', { name: /Add Addons/ });
    expect(within(addDialog).getByText('Chernobyl: Chapter One')).toBeTruthy();
    expect(within(addDialog).queryByText('Chernobyl Assets Pack')).toBeNull();
    fireEvent.click(within(addDialog).getByRole('button', { name: /Unorganized/ }));
    expect(within(addDialog).getByText('Tactical M4A1 SOPMOD')).toBeTruthy();
    expect(within(addDialog).queryByText('Chernobyl: Chapter One')).toBeNull();
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(screen.queryByRole('dialog', { name: /Add Addons/ })).toBeNull();

    // 7. Escape inside an open Select dropdown closes only the dropdown, keeping FolderDialog open
    fireEvent.click(screen.getByRole('button', { name: 'New Folder' }));
    const newFolderDialog = await screen.findByRole('dialog', { name: 'New Folder' });
    fireEvent.click(within(newFolderDialog).getByRole('combobox', { name: 'Parent Folder' }));
    expect(screen.getByRole('listbox', { name: 'Parent Folder' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(screen.queryByRole('listbox', { name: 'Parent Folder' })).toBeNull();
    expect(screen.getByRole('dialog', { name: 'New Folder' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(screen.queryByRole('dialog', { name: 'New Folder' })).toBeNull();
  });

  it('manages addon load priority from Detail Sheet, Organize LoadPriorityPane, and Library priority sort', async () => {
    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');

    // 1. Open AddonDetailSheet for Yama -> inspect priority badge and jump directly to Organize -> Load Priority
    fireEvent.click(await screen.findByRole('button', { name: 'Yama Campaign Remastered' }));
    const detailDialog = await screen.findByRole('dialog', { name: 'Yama Campaign Remastered' });
    expect(within(detailDialog).getByText('Load Priority')).toBeTruthy();
    fireEvent.click(within(detailDialog).getByRole('button', { name: 'Manage Order' }));

    // 2. LoadPriorityPane opens with Default Order and enabled rows
    expect(await screen.findByRole('heading', { name: 'Addon Load Priority' })).toBeTruthy();
    expect(screen.getByText('Default Order')).toBeTruthy();

    const priorityList = screen.getByRole('list', { name: 'Addon Load Priority' });
    const initialRows = within(priorityList).getAllByRole('listitem');
    expect(initialRows.length).toBeGreaterThanOrEqual(3);

    // Move last enabled row to top -> draft save bar appears with Save & Apply
    const lastRow = initialRows[initialRows.length - 1];
    const lastRowTitle = lastRow.querySelector('.md-title-small')?.textContent ?? '';
    expect(lastRowTitle.length).toBeGreaterThan(0);
    fireEvent.click(within(lastRow).getByRole('button', { name: 'Move to top' }));

    const saveBtn = await screen.findByRole('button', { name: 'Save & Apply' });
    fireEvent.click(saveBtn);

    await waitFor(() => {
      expect(screen.getByText('Custom Order')).toBeTruthy();
      expect(screen.queryByRole('button', { name: 'Save & Apply' })).toBeNull();
    });
    const savedRows = within(screen.getByRole('list', { name: 'Addon Load Priority' })).getAllByRole(
      'listitem',
    );
    expect(savedRows[0].textContent).toContain(lastRowTitle);

    // 3. Click #1 rank button -> type "3" and press Enter -> Discard restores saved order
    fireEvent.click(within(savedRows[0]).getByRole('button', { name: 'Priority rank #1' }));
    const rankInput = within(
      screen.getByRole('list', { name: 'Addon Load Priority' }),
    ).getByRole('textbox', { name: 'Jump to priority rank' });
    fireEvent.change(rankInput, { target: { value: '3' } });
    fireEvent.keyDown(rankInput, { key: 'Enter' });

    const discardBtn = await screen.findByRole('button', { name: 'Discard' });
    fireEvent.click(discardBtn);
    await waitFor(() => {
      expect(screen.queryByRole('button', { name: 'Save & Apply' })).toBeNull();
    });

    // 4. Switch to Library -> sort by Load Priority -> shows #1 rank pill on top item
    fireEvent.click(screen.getByRole('button', { name: 'Library' }));
    await screen.findByText('Chernobyl: Chapter One');
    fireEvent.click(screen.getByRole('combobox', { name: 'Sort' }));
    fireEvent.click(screen.getByRole('option', { name: 'Load Priority' }));
    expect(await screen.findByText('#1')).toBeTruthy();

    // 5. Return to Organize via nav rail -> resets back to default view (not stuck on Load Priority)
    fireEvent.click(screen.getByRole('button', { name: 'Organize' }));
    const treeNav = within(await screen.findByRole('navigation', { name: 'Folder tree navigation' }));
    expect(screen.queryByRole('list', { name: 'Addon Load Priority' })).toBeNull();
    fireEvent.click(treeNav.getByRole('button', { name: /Load Priority/ }));
    fireEvent.click(await screen.findByRole('button', { name: 'Reset to Default' }));
    await waitFor(() => {
      expect(screen.getByText('Default Order')).toBeTruthy();
    });
  });

  it('handles addonlistOutOfSync recovery and preserves Hotplug toast when saving load priority live', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    const installedEnabled = snapshot.addons
      .filter((a) => a.installState === 'installed' && a.enabled)
      .map((a) => a.id);
    snapshot.config.enableHotplug = true;
    snapshot.config.enableLiveHotplug = true;
    let loadPriorityState = {
      customOrderActive: true,
      orderedAddonIds: installedEnabled,
      addonlistFound: true,
      addonlistOutOfSync: true,
      addonlistDisabledAddonIds: [] as string[],
    };
    snapshot.loadPriority = loadPriorityState;
    const gameStatus: GameInstanceStatus = {
      ...createDefaultGameInstanceStatus(),
      state: 'hook_ready',
      pid: 4242,
      hookAttached: true,
      hookDllStaged: true,
      insecureMode: true,
      phase: 'in_game',
      currentMap: 'c1m1_hotel',
    };

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_dashboard_snapshot') return structuredClone(snapshot);
      if (cmd === 'get_game_instance_status') return structuredClone(gameStatus);
      if (cmd === 'get_steam_capabilities') {
        return {
          steamRunning: false,
          sdkLoaded: false,
          subscribedCount: 0,
          subscribedIds: [],
          message: 'offline',
        };
      }
      if (cmd === 'set_addon_load_order') {
        const addonIds = (args?.addonIds as string[]) ?? [];
        loadPriorityState = {
          ...loadPriorityState,
          customOrderActive: addonIds.length > 0,
          orderedAddonIds: addonIds,
          addonlistOutOfSync: false,
        };
        snapshot.loadPriority = loadPriorityState;
        emitCoreEvent({
            type: 'addon_hotplug_applied',
            report: {
              applied: true,
              phase: 'in_game',
              deferredToMainMenu: true,
              mountedVpks: ['mod_a.vpk'],
              unmountedVpks: [],
              executedCommands: [],
              warnings: [],
            },
          });
        return {
          orderedCount: addonIds.length,
          addonlistSynced: true,
          appliedLive: true,
          requiresRestart: false,
          warnings: [],
        };
      }
      return structuredClone(snapshot);
    });

    render(<App />);
    fireEvent.click(await screen.findByRole('button', { name: 'Organize' }));
    const treeNav = within(await screen.findByRole('navigation', { name: 'Folder tree navigation' }));
    fireEvent.click(treeNav.getByRole('button', { name: /Load Priority/ }));

    expect(await screen.findByText('Out of Sync')).toBeTruthy();
    expect(document.querySelector('.l4a-priority-pane .l4a-callout')).toBeNull();
    expect(document.querySelector('.l4a-priority-pane .md-segmented')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Import from addonlist.txt' })).toBeNull();

    // Clicking Reapply Saved Order emits an in-game deferred Hotplug toast; setAddonLoadOrder
    // must NOT overwrite it with a duplicate "Load priority saved and applied live via Hotplug" toast.
    fireEvent.click(screen.getByRole('button', { name: 'Reapply Saved Order' }));
    await waitFor(() => {
      expect(screen.queryByText('Out of Sync')).toBeNull();
    });
    expect(
      screen.queryByText('Load priority saved and applied live via Hotplug'),
    ).toBeNull();
  });

  it('supports scope checkbox, filtered context-menu move, and prompts to reload addons when Hotplug connects after an unhooked order change', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    const installedIds = snapshot.addons
      .filter((a) => a.installState === 'installed')
      .map((a) => a.id);
    snapshot.config.enableHotplug = true;
    snapshot.config.enableLiveHotplug = true;
    let loadPriorityState = {
      customOrderActive: false,
      orderedAddonIds: installedIds,
      addonlistFound: true,
      addonlistOutOfSync: false,
      addonlistDisabledAddonIds: [] as string[],
    };
    snapshot.loadPriority = loadPriorityState;

    let currentGameStatus: GameInstanceStatus = {
      ...createDefaultGameInstanceStatus(),
      state: 'running_insecure_unattached',
      pid: 7777,
      hookAttached: false,
      hookDllStaged: true,
      insecureMode: true,
      canAttachHook: true,
      phase: 'main_menu',
    };

    const syncCalls: Array<{ forceFullReload: boolean }> = [];

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_dashboard_snapshot') return structuredClone(snapshot);
      if (cmd === 'get_game_instance_status') return structuredClone(currentGameStatus);
      if (cmd === 'get_steam_capabilities') {
        return {
          steamRunning: false,
          sdkLoaded: false,
          subscribedCount: 0,
          subscribedIds: [],
          message: 'offline',
        };
      }
      if (cmd === 'set_addon_load_order') {
        const addonIds = (args?.addonIds as string[]) ?? [];
        loadPriorityState = {
          ...loadPriorityState,
          customOrderActive: addonIds.length > 0,
          orderedAddonIds: addonIds,
          addonlistOutOfSync: false,
        };
        snapshot.loadPriority = loadPriorityState;
        return {
          orderedCount: addonIds.length,
          addonlistSynced: true,
          appliedLive: false,
          requiresRestart: true,
          warnings: [],
        };
      }
      if (cmd === 'attach_game_hook') {
        currentGameStatus = {
          ...currentGameStatus,
          state: 'hook_ready',
          hookAttached: true,
          canAttachHook: false,
          mountedVpkCount: 4,
        };
        return structuredClone(currentGameStatus);
      }
      if (cmd === 'sync_game_hotplug') {
        syncCalls.push({ forceFullReload: Boolean(args?.forceFullReload) });
        return {
          applied: true,
          phase: 'main_menu',
          unmountedVpks: [],
          mountedVpks: ['mod_a.vpk'],
          executedCommands: [],
          deferredToMainMenu: false,
          warnings: [],
        };
      }
      return structuredClone(snapshot);
    });

    render(<App />);
    fireEvent.click(await screen.findByRole('button', { name: 'Organize' }));
    const treeNav = within(await screen.findByRole('navigation', { name: 'Folder tree navigation' }));
    fireEvent.click(treeNav.getByRole('button', { name: /Load Priority/ }));

    expect(await screen.findByRole('heading', { name: 'Addon Load Priority' })).toBeTruthy();

    // No top callout and no segmented control; uses Show disabled checkbox instead.
    expect(document.querySelector('.l4a-priority-pane .l4a-callout')).toBeNull();
    expect(document.querySelector('.l4a-priority-pane .md-segmented')).toBeNull();
    const showDisabledBox = screen.getByRole('checkbox', { name: 'Show disabled' });
    expect(showDisabledBox.getAttribute('aria-checked')).toBe('false');

    const initialEnabledCount = within(
      screen.getByRole('list', { name: 'Addon Load Priority' }),
    ).getAllByRole('listitem').length;
    fireEvent.click(showDisabledBox);
    expect(showDisabledBox.getAttribute('aria-checked')).toBe('true');
    const allInstalledCount = within(
      screen.getByRole('list', { name: 'Addon Load Priority' }),
    ).getAllByRole('listitem').length;
    expect(allInstalledCount).toBeGreaterThan(initialEnabledCount);

    // Filter with search query 'e' so multiple rows remain visible while others are filtered out.
    const searchInput = screen.getByPlaceholderText('Search addons to locate or reorder…');
    fireEvent.change(searchInput, { target: { value: 'a' } });

    const filteredRows = within(
      screen.getByRole('list', { name: 'Addon Load Priority' }),
    ).getAllByRole('listitem');
    expect(filteredRows.length).toBeGreaterThanOrEqual(2);

    // Drag handle remains enabled while filtering.
    const secondDragHandle = within(filteredRows[1]).getByRole('button', {
      name: 'Drag to reorder load priority',
    }) as HTMLButtonElement;
    expect(secondDragHandle.disabled).toBe(false);

    // Right-click second visible row -> move above previous addon swaps visible order.
    const firstTitleBefore = filteredRows[0].querySelector('.md-title-small')?.textContent ?? '';
    const secondTitleBefore = filteredRows[1].querySelector('.md-title-small')?.textContent ?? '';
    fireEvent.contextMenu(filteredRows[1]);
    const moveAboveBtn = await screen.findByRole('menuitem', {
      name: 'Move above previous addon',
    });
    expect(screen.getByRole('menuitem', { name: 'Move below next addon' })).toBeTruthy();
    fireEvent.click(moveAboveBtn);

    const filteredRowsAfter = within(
      screen.getByRole('list', { name: 'Addon Load Priority' }),
    ).getAllByRole('listitem');
    expect(filteredRowsAfter[0].querySelector('.md-title-small')?.textContent).toBe(
      secondTitleBefore,
    );
    expect(filteredRowsAfter[1].querySelector('.md-title-small')?.textContent).toBe(
      firstTitleBefore,
    );

    // Save while game is running without Hotplug -> restart-or-Hotplug toast appears.
    fireEvent.click(await screen.findByRole('button', { name: 'Save & Apply' }));
    expect(
      await screen.findByText(
        'Please restart the game or connect Hotplug for the new order to take effect',
      ),
    ).toBeTruthy();

    // Subsequently connect Hotplug -> reload addons prompt toast pops up.
    fireEvent.click(screen.getByRole('button', { name: /Attach Hotplug/i }));
    expect(
      await screen.findByText(
        'Hotplug connected. Reload addons now to apply the new load order?',
      ),
    ).toBeTruthy();

    // Clicking Reload Addons triggers force full reload sync and dismisses the prompt.
    fireEvent.click(screen.getByRole('button', { name: 'Reload Addons' }));
    await waitFor(() => {
      expect(syncCalls).toEqual([{ forceFullReload: true }]);
    });
    expect(
      screen.queryByText('Hotplug connected. Reload addons now to apply the new load order?'),
    ).toBeNull();
  });
});
