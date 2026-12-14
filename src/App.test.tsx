import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import './i18n';
import { setAppLanguage } from './i18n';
import { en } from './i18n/en';
import { zh } from './i18n/zh';
import {
  createDefaultGameInstanceStatus,
  type AppConfig,
  type CoreEvent,
  type DashboardSnapshot,
  type FilterEvaluationTarget,
  type GameInstanceStatus,
  type UpsertFilterExclusionRequest,
} from './api/ipc';
import { previewEngine } from './api/previewStore';
import { App } from './App';
import { buildAddonRevisionHint, computeFilterPolicySignature } from './utils/contentFilter';

const invokeMock = vi.fn();
let eventHandler: ((ev: { payload: CoreEvent }) => void) | null = null;

vi.mock('@tauri-apps/api/core', () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
  convertFileSrc: (path: string, protocol: string) => `${protocol}://localhost/${path}`,
}));

vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: () => ({
    minimize: vi.fn(async () => {}),
    toggleMaximize: vi.fn(async () => {}),
    isMaximized: vi.fn(async () => false),
    close: vi.fn(async () => {}),
    startDragging: vi.fn(async () => {}),
    onResized: vi.fn(async () => () => {}),
  }),
}));

vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(async (_name: string, cb: (ev: { payload: CoreEvent }) => void) => {
    eventHandler = cb;
    return () => {
      eventHandler = null;
    };
  }),
}));

function setTauriMode(enabled: boolean) {
  const win = window as unknown as Record<string, unknown>;
  if (enabled) {
    win.__TAURI_INTERNALS__ = {};
  } else {
    delete win.__TAURI_INTERNALS__;
  }
}

describe('Left4Addons v2 Material 3 frontend', () => {
  beforeEach(() => {
    setTauriMode(false);
    invokeMock.mockReset();
    eventHandler = null;
    previewEngine.reset();
    setAppLanguage('en');
  });

  afterEach(() => {
    vi.useRealTimers();
    setTauriMode(false);
    cleanup();
  });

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

  it('tests local stdio command connectivity and starts/stops the local worker in Settings', async () => {
    render(<App />);
    fireEvent.click(await screen.findByRole('button', { name: 'Settings' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Content Filter' }));

    const cmdInput = (await screen.findByLabelText('Launch Command (stdio)')) as HTMLInputElement;
    expect(cmdInput.value).toContain('--stdio');

    // Typing into Working Directory and clearing it back must not leave the Save Bar stuck dirty.
    const cwdInput = screen.getByLabelText('Working Directory (optional)') as HTMLInputElement;
    fireEvent.change(cwdInput, { target: { value: '/tmp/deploy' } });
    expect(await screen.findByRole('button', { name: 'Save' })).toBeTruthy();
    fireEvent.change(cwdInput, { target: { value: '' } });
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Save' })).toBeNull());

    fireEvent.change(cmdInput, {
      target: { value: 'python /opt/Left4Filters/deploy/l4filter.py --stdio --vision-provider cuda' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Test Command (Ping)' }));
    expect(await screen.findByText(/Last ping OK/)).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Stop Local Worker' }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Start Local Worker' })).toBeTruthy());
    expect((await previewEngine.getLocalFilterStatus()).serviceState).toBe('stopped');

    fireEvent.click(screen.getByRole('button', { name: 'Start Local Worker' }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Stop Local Worker' })).toBeTruthy());
    expect((await previewEngine.getLocalFilterStatus()).serviceState).toBe('running');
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

  it('supports batch reconcile, help guide dialog, and inline organize inspector', async () => {
    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');

    // Manual scope label replaces misleading Loading tag
    expect(screen.getByRole('button', { name: /Manual/ })).toBeTruthy();

    // Organize folder tree starts collapsed by default; drilling down via subfolder tile reveals the branch
    fireEvent.click(screen.getByRole('button', { name: 'Organize' }));
    const treeNav = within(
      await screen.findByRole('navigation', { name: 'Folder tree navigation' }),
    );
    expect(treeNav.queryByRole('button', { name: /Featured Maps/ })).toBeNull();
    fireEvent.click(treeNav.getByRole('button', { name: /Campaigns/ }));
    expect(await screen.findByText('Chernobyl: Chapter One')).toBeTruthy();
    const organizeContent = within(document.querySelector('.l4a-organize-content') as HTMLElement);
    fireEvent.click(organizeContent.getByRole('button', { name: /Featured Maps/ }));
    expect(await screen.findByText('Yama Campaign Remastered')).toBeTruthy();
    expect(treeNav.getByRole('button', { name: /Featured Maps/ })).toBeTruthy();

    // Reconcile help dialog and batch recommended action
    fireEvent.click(screen.getByRole('button', { name: /Reconcile/ }));
    fireEvent.click(await screen.findByRole('button', { name: 'Reconcile & Action Effects Guide' }));
    expect(await screen.findByRole('dialog', { name: 'Reconcile & Action Effects Guide' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape' });

    fireEvent.click(screen.getByRole('button', { name: /Apply Recommended/ }));
    const batchDialog = await screen.findByRole('dialog', { name: 'Confirm Batch Reconcile' });
    fireEvent.click(within(batchDialog).getByRole('button', { name: /Confirm/ }));

    await waitFor(() => {
      expect(screen.getByText('All synced')).toBeTruthy();
    });
  });

  it('requires confirmation before executing destructive reconcile actions', async () => {
    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');

    fireEvent.click(screen.getByRole('button', { name: /Reconcile/ }));
    const deleteLocalBtn = await screen.findByRole('button', {
      name: 'Delete Local, Keep Workshop',
    });
    fireEvent.click(deleteLocalBtn);

    const dialog = await screen.findByRole('dialog', { name: 'Confirm File Action' });
    expect(within(dialog).getByText('2814104912.vpk')).toBeTruthy();
    fireEvent.click(within(dialog).getByRole('button', { name: 'Delete Local, Keep Workshop' }));

    await waitFor(() => {
      expect(screen.queryByText('Dummy Overwritten')).toBeNull();
    });
  });

  it('defaults to HTTPS-only in Sources & SDK and saves the switch value', async () => {
    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');
    fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    fireEvent.click(screen.getByRole('button', { name: 'Sources & SDK' }));

    const httpsOnly = screen.getByRole('switch', { name: 'Require Secure HTTPS Connections' });
    expect(httpsOnly.getAttribute('aria-checked')).toBe('true');
    fireEvent.click(httpsOnly);
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(async () => {
      expect((await previewEngine.getDashboardSnapshot()).config.httpsOnly).toBe(false);
    });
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

  it('ignores out-of-order IPC snapshots and displays partial batch failure recovery details', async () => {
    setTauriMode(true);
    const baseSnapshot = await previewEngine.getDashboardSnapshot();
    const staleSnapshot: DashboardSnapshot = {
      ...baseSnapshot,
      addons: [
        {
          ...baseSnapshot.addons[0],
          id: 'ws:stale',
          title: 'Stale Old Addon',
        },
      ],
    };
    const freshSnapshot: DashboardSnapshot = {
      ...baseSnapshot,
      addons: [
        {
          ...baseSnapshot.addons[0],
          id: 'ws:fresh',
          title: 'Fresh Scanned Addon',
        },
      ],
    };

    let resolveInitial!: (v: DashboardSnapshot) => void;
    let initialDone = false;
    invokeMock.mockImplementation((cmd: string) => {
      if (cmd === 'get_dashboard_snapshot') {
        if (!initialDone) {
          initialDone = true;
          return new Promise<DashboardSnapshot>((r) => {
            resolveInitial = r;
          });
        }
        return Promise.resolve(freshSnapshot);
      }
      if (cmd === 'scan_workspace') {
        return Promise.resolve(freshSnapshot);
      }
      if (cmd === 'toggle_addons') {
        return Promise.resolve({
          items: [
            {
              addonId: 'ws:fresh',
              status: 'failed',
              error: { code: 'recovery_required', message: 'Backup kept at /tmp/bak' },
            },
          ],
          refreshError: { code: 'io', message: 'Disk busy' },
        });
      }
      return Promise.resolve(freshSnapshot);
    });

    render(<App />);

    // Event-driven refresh arrives BEFORE delayed initial snapshot resolves.
    await waitFor(() => expect(eventHandler).not.toBeNull());
    eventHandler?.({ payload: { type: 'snapshot_updated', externalChange: true } });
    expect(await screen.findByText('Fresh Scanned Addon')).toBeTruthy();

    // Delayed initial snapshot must NOT overwrite fresh state.
    resolveInitial(staleSnapshot);
    await new Promise((r) => setTimeout(r, 20));
    expect(screen.getByText('Fresh Scanned Addon')).toBeTruthy();
    expect(screen.queryByText('Stale Old Addon')).toBeNull();

    // Toggle triggers batch report dialog with recovery_required and refreshError.
    fireEvent.click(screen.getByRole('switch', { name: 'Fresh Scanned Addon' }));
    const reportDialog = await screen.findByRole('dialog', { name: 'Batch Result' });
    expect(within(reportDialog).getByText('Manual recovery required')).toBeTruthy();
    expect(within(reportDialog).getByText(/Disk busy/)).toBeTruthy();
  });

  it('keeps refreshed Workshop metadata and saved preferences when a refresh overlaps a save', async () => {
    setTauriMode(true);
    const initial = await previewEngine.getDashboardSnapshot();
    const savedConfig = { ...initial.config, collapseCampaignBundles: false };
    const refreshedTitle = 'Hydrated Chernobyl Assets';
    const refreshed: DashboardSnapshot = {
      ...initial,
      addons: initial.addons.map((addon) =>
        addon.title === 'Chernobyl Assets Pack'
          ? { ...addon, title: refreshedTitle, workshopTitle: refreshedTitle }
          : addon,
      ),
    };
    let initialRead = false;
    let finishRefresh!: (snapshot: DashboardSnapshot) => void;
    let finishSave!: (config: DashboardSnapshot['config']) => void;
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'get_dashboard_snapshot') {
        if (!initialRead) {
          initialRead = true;
          return initial;
        }
        return new Promise<DashboardSnapshot>((resolve) => {
          finishRefresh = resolve;
        });
      }
      if (command === 'save_config') {
        return new Promise<DashboardSnapshot['config']>((resolve) => {
          finishSave = resolve;
        });
      }
      return initial;
    });

    await act(async () => {
      render(<App />);
    });
    fireEvent.click(await screen.findByRole('button', { name: 'Group Parts' }));
    await waitFor(() => expect(eventHandler).not.toBeNull());
    act(() => eventHandler?.({ payload: { type: 'snapshot_updated', externalChange: false } }));
    expect(finishRefresh).toBeTypeOf('function');

    await act(async () => finishSave(savedConfig));
    expect(await screen.findByRole('button', { name: 'Chernobyl Assets Pack' })).toBeTruthy();
    await act(async () => finishRefresh(refreshed));

    expect(await screen.findByRole('button', { name: refreshedTitle })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Group Parts' }).getAttribute('aria-pressed')).toBe(
      'false',
    );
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

  it('shows queued Workshop downloads without a speed and keeps failure details readable', async () => {
    setTauriMode(true);
    let snapshot: DashboardSnapshot = { ...(await previewEngine.getDashboardSnapshot()), tasks: [] };
    const item = {
      ...(await previewEngine.fetchWorkshopItem('3350912881')),
      workshopId: '55443321',
      title: 'Uncached Workshop addon',
    };
    const task = {
      id: 'queued-workshop-download',
      kind: 'download' as const,
      status: 'queued' as const,
      targetId: item.workshopId,
      targetTitle: item.title,
      progressPercent: 0,
      createdAt: '2026-11-22T10:00:00Z',
      updatedAt: '2026-11-22T10:00:00Z',
    };
    let rejectDownload!: (reason: { code: string; message: string }) => void;
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'search_workshop') {
        return { items: [item], total: 1, page: 1, pageSize: 24, source: item.source };
      }
      if (command === 'download_workshop_item') {
        return new Promise((_resolve, reject) => {
          rejectDownload = reject;
        });
      }
      return snapshot;
    });

    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');
    await waitFor(() => expect(eventHandler).not.toBeNull());
    fireEvent.click(screen.getByRole('button', { name: 'Workshop' }));
    const card = (await screen.findByText(item.title)).closest('article')!;
    fireEvent.click(within(card).getByRole('button', { name: 'Download' }));
    expect(invokeMock).toHaveBeenCalledWith('download_workshop_item', {
      workshopId: item.workshopId,
      titleHint: item.title,
    });

    fireEvent.click(screen.getByRole('button', { name: 'Tasks' }));
    const sheet = within(await screen.findByRole('dialog', { name: 'Tasks' }));
    snapshot = { ...snapshot, tasks: [task] };
    act(() => eventHandler?.({ payload: { type: 'snapshot_updated', externalChange: false } }));
    expect(await sheet.findByText('Queued')).toBeTruthy();
    expect(sheet.getByText(item.title)).toBeTruthy();
    expect(sheet.queryByText('0 B/s')).toBeNull();

    snapshot = { ...snapshot, tasks: [{ ...task, status: 'running' }] };
    act(() => eventHandler?.({ payload: { type: 'snapshot_updated', externalChange: false } }));
    expect(await sheet.findByText('0%')).toBeTruthy();
    expect(sheet.queryByText('Queued')).toBeNull();

    const error = 'Remote download returned HTTP status 403: Request rejected by the mirror.';
    snapshot = { ...snapshot, tasks: [{ ...task, status: 'failed', error }] };
    act(() => rejectDownload({ code: 'network', message: error }));
    expect(await sheet.findByText('Failed')).toBeTruthy();
    expect(sheet.getByText(item.title)).toBeTruthy();
    expect(sheet.getByText(error).style.overflowWrap).toBe('anywhere');
  });

  it('displays addon titles in the task queue and refreshes download speed every second', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.tasks = [
      {
        id: 'task-dl-history',
        kind: 'download',
        status: 'completed',
        targetId: '99887766',
        targetTitle: 'Dead Air Redux',
        progressPercent: 100,
        message: 'Done',
        createdAt: '2026-11-22T10:00:00Z',
        updatedAt: '2026-11-22T10:01:00Z',
      },
    ];
    invokeMock.mockResolvedValue(snapshot);

    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');
    await waitFor(() => expect(eventHandler).not.toBeNull());

    fireEvent.click(screen.getByRole('button', { name: 'Tasks' }));
    const sheet = await screen.findByRole('dialog', { name: 'Tasks' });
    expect(within(sheet).getByText('Dead Air Redux')).toBeTruthy();
    expect(within(sheet).getByText(/#99887766/)).toBeTruthy();

    vi.useFakeTimers();
    try {
      // Simulate rapid chunks (<50ms apart) without backend speedBps — speed should still refresh every 1s.
      act(() => {
        eventHandler?.({
          payload: {
            type: 'download_progress',
            taskId: 'dl-1',
            workshopId: '55443322',
            title: 'Cold Stream Overhaul',
            downloaded: 0,
            total: 10 * 1024 * 1024,
            percent: 0,
          },
        });
      });

      expect(within(sheet).getByText('Cold Stream Overhaul')).toBeTruthy();
      expect(within(sheet).getByText('#55443322')).toBeTruthy();
      expect(within(sheet).getByText('0 B/s')).toBeTruthy();

      for (let i = 1; i <= 4; i += 1) {
        act(() => {
          vi.advanceTimersByTime(10);
          eventHandler?.({
            payload: {
              type: 'download_progress',
              taskId: 'dl-1',
              workshopId: '55443322',
              title: 'Cold Stream Overhaul',
              downloaded: i * 512 * 1024,
              total: 10 * 1024 * 1024,
              percent: i * 5,
            },
          });
        });
      }

      // Before the 1-second tick, speed has not flickered yet.
      expect(within(sheet).getByText('0 B/s')).toBeTruthy();

      // Advance to the 1-second speed refresh tick (2 MB downloaded in 1s -> 2.0 MB/s).
      act(() => {
        vi.advanceTimersByTime(960);
      });
      expect(within(sheet).getByText('2.0 MB/s')).toBeTruthy();

      // Stall for 1 second with no new bytes -> speed refreshes back to 0 B/s.
      act(() => {
        vi.advanceTimersByTime(1000);
      });
      expect(within(sheet).getByText('0 B/s')).toBeTruthy();

      // Backend-authoritative speedBps updates cleanly and drops to 0 B/s if events stop > 1.5s.
      act(() => {
        eventHandler?.({
          payload: {
            type: 'download_progress',
            taskId: 'dl-1',
            workshopId: '55443322',
            title: 'Cold Stream Overhaul',
            downloaded: 6 * 1024 * 1024,
            total: 10 * 1024 * 1024,
            percent: 60,
            speedBps: 4 * 1024 * 1024,
          },
        });
      });
      expect(within(sheet).getByText('4.0 MB/s')).toBeTruthy();

      act(() => {
        vi.advanceTimersByTime(2000);
      });
      expect(within(sheet).getByText('0 B/s')).toBeTruthy();

      act(() => {
        eventHandler?.({
          payload: {
            type: 'download_progress',
            taskId: 'dl-1',
            workshopId: '55443322',
            downloaded: 12 * 1024 * 1024,
            total: null,
            percent: 0,
          },
        });
      });
      expect(within(sheet).getByText('12.0 MB')).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });

  it('skips read_cached_image IPC for hide_image and deferred lazy_load exclusions until Load preview is clicked', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.filter.enabled = true;
    snapshot.config.filter.applyToLibrary = true;
    snapshot.addons[2].localCoverImage = 'yama_lazy_cover.jpg';
    snapshot.addons[3].localCoverImage = 'm4a1_hidden_cover.jpg';
    const nowIso = '2026-11-25T00:00:00Z';
    snapshot.filterExclusions = [
      {
        addonId: snapshot.addons[2].id,
        displayLevel: 'lazy_load',
        bindFingerprint: true,
        boundFingerprint: snapshot.addons[2].contentHash,
        currentFingerprint: snapshot.addons[2].contentHash,
        fingerprintValid: true,
        createdAt: nowIso,
        updatedAt: nowIso,
      },
      {
        addonId: snapshot.addons[3].id,
        displayLevel: 'hide_image',
        bindFingerprint: true,
        boundFingerprint: snapshot.addons[3].contentHash,
        currentFingerprint: snapshot.addons[3].contentHash,
        fingerprintValid: true,
        createdAt: nowIso,
        updatedAt: nowIso,
      },
    ];

    const requestedCacheKeys: string[] = [];
    invokeMock.mockImplementation(
      async (
        cmd: string,
        args?: { cacheKey?: string; targets?: FilterEvaluationTarget[] },
      ) => {
        if (cmd === 'read_cached_image') {
          if (args?.cacheKey) requestedCacheKeys.push(args.cacheKey);
          return [0xff, 0xd8, 0xff];
        }
        if (cmd === 'evaluate_filter_items') {
          return {
            policySignature: snapshot.filterPolicySignature ?? '',
            items: (args?.targets ?? []).map((t) => ({
              targetKey: t.targetKey,
              status: 'completed' as const,
              complete: true,
              verdict: {
                targetKey: t.targetKey,
                revisionHint: t.revisionHint,
                flagged: false,
                decisionSource: 'model_safe' as const,
                evaluatedScore: 0.01,
                probabilities: { prob: 0.01, goreProb: 0.005, nsfwProb: 0.005 },
                textSensitive: false,
                titleSensitive: false,
                descriptionSensitive: false,
                imageSensitive: false,
                evaluatedImageIndices: [],
                sensitiveImageIndices: [],
                complete: true,
                evaluatedAt: nowIso,
              },
            })),
          };
        }
        return snapshot;
      },
    );

    render(<App />);
    const yamaBtn = await screen.findByRole('button', { name: 'Yama Campaign Remastered' });
    const m4Btn = screen.getByRole('button', { name: 'Tactical M4A1 SOPMOD' });

    const yamaCard = yamaBtn.closest('article')!;
    const m4Card = m4Btn.closest('article')!;

    // Neither hide_image nor unclicked lazy_load renders <img> or invokes read_cached_image!
    expect(yamaCard.querySelector('img')).toBeNull();
    expect(m4Card.querySelector('img')).toBeNull();
    expect(requestedCacheKeys).toEqual([]);

    // Clicking Load preview on lazy_load loads ONLY that cover without opening the detail sheet!
    const loadPreviewBtn = within(yamaCard).getByRole('button', { name: 'Load preview' });
    fireEvent.click(loadPreviewBtn);

    await waitFor(() => {
      expect(requestedCacheKeys).toEqual(['yama_lazy_cover.jpg']);
      expect(yamaCard.querySelector('img')).not.toBeNull();
    });
    expect(m4Card.querySelector('img')).toBeNull();
    expect(screen.queryByRole('dialog', { name: 'Yama Campaign Remastered' })).toBeNull();
  });

  it('supports blur_card click-once text reveal while keeping image hidden, and subdivides Workshop detail gallery screenshots', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.filter = {
      ...snapshot.config.filter,
      enabled: true,
      applyToWorkshop: true,
      flaggedAction: 'blur_card',
      subdivideModalities: true,
      maxImages: 4,
    };
    const policySig = computeFilterPolicySignature(snapshot.config.filter);
    snapshot.filterPolicySignature = policySig;

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_dashboard_snapshot') return structuredClone(snapshot);
      if (cmd === 'get_local_filter_status') return previewEngine.getLocalFilterStatus();
      if (cmd === 'search_workshop') {
        return previewEngine.searchWorkshop((args?.query as Parameters<typeof previewEngine.searchWorkshop>[0]) ?? {});
      }
      if (cmd === 'evaluate_filter_items') {
        const targets = (args?.targets as FilterEvaluationTarget[]) ?? [];
        return {
          policySignature: policySig,
          cacheGeneration: 0,
          items: targets.map((t) => {
            if (t.targetKey === 'ws:3410887766') {
              return {
                targetKey: t.targetKey,
                status: 'completed' as const,
                complete: true,
                verdict: {
                  targetKey: t.targetKey,
                  revisionHint: t.revisionHint,
                  flagged: true,
                  decisionSource: 'model_direct_flag' as const,
                  evaluatedScore: 0.88,
                  probabilities: {
                    prob: 0.88,
                    goreProb: 0.88,
                    nsfwProb: 0.01,
                    textProb: 0.87,
                    titleProb: 0.87,
                    descriptionProb: 0.87,
                    imageProb: 0.88,
                    perImageProbs: [0.02, 0.88, 0.02],
                  },
                  textSensitive: true,
                  titleSensitive: true,
                  descriptionSensitive: true,
                  imageSensitive: true,
                  evaluatedImageIndices: [0, 1, 2],
                  sensitiveImageIndices: [1],
                  complete: true,
                  evaluatedAt: '2026-11-26T00:00:00Z',
                },
              };
            }
            return {
              targetKey: t.targetKey,
              status: 'completed' as const,
              complete: true,
              verdict: {
                targetKey: t.targetKey,
                revisionHint: t.revisionHint,
                flagged: false,
                decisionSource: 'model_safe' as const,
                evaluatedScore: 0.01,
                probabilities: { prob: 0.01, goreProb: 0.005, nsfwProb: 0.005 },
                textSensitive: false,
                titleSensitive: false,
                descriptionSensitive: false,
                imageSensitive: false,
                evaluatedImageIndices: t.imageSources.map((_, idx) => idx),
                sensitiveImageIndices: [],
                complete: true,
                evaluatedAt: '2026-11-26T00:00:00Z',
              },
            };
          }),
        };
      }
      return structuredClone(snapshot);
    });

    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');

    fireEvent.click(screen.getByRole('button', { name: 'Workshop' }));
    const crimsonTitle = await screen.findByText('Crimson Gore Dissolve FX');
    const card = crimsonTitle.closest('article')!;

    // Zero-flash: card is already blurred with hidden cover and inert inner wrapper even while pending, then settles into reveal button
    expect(card.getAttribute('data-blur-card')).toBe('true');
    expect(card.querySelector('img')).toBeNull();
    expect(card.querySelector('.l4a-blur-card-inner')?.hasAttribute('inert')).toBe(true);

    // First click on settled blurred card overlay: unblurs text & shows description, while STILL keeping image hidden!
    const revealBtn = await within(card).findByRole('button', {
      name: /Sensitive · Click to show text/,
    });
    fireEvent.click(revealBtn);

    expect(card.getAttribute('data-blur-card')).toBe('false');
    expect(
      within(card).getByText(
        'Extreme visceral dismemberment and gore shaders for infected closeups.',
      ),
    ).toBeTruthy();
    expect(card.querySelector('img')).toBeNull();

    // Second click (Inspect) opens Workshop SideSheet: text is readable, safe cover (0) & shot (2) unblurred, gore shot (1) blurred!
    fireEvent.click(within(card).getByRole('button', { name: 'Inspect' }));
    const sheet = await screen.findByRole('dialog', { name: 'Crimson Gore Dissolve FX' });

    expect(
      within(sheet).getByText(
        'Extreme visceral dismemberment and gore shaders for infected closeups.',
      ),
    ).toBeTruthy();

    // Cover image (index 0: #safe_cover) is NOT wrapped in blur container
    const coverImg = within(sheet).getByAltText('Crimson Gore Dissolve FX');
    expect(coverImg.closest('[data-filter-mode="blur"]')).toBeNull();

    // Gallery screenshot #2 (index 1: #gore_viscera_closeup) IS blurred, with working Show image / Blur image peek button
    const goreShotImg = within(sheet).getByAltText('Crimson Gore Dissolve FX #2');
    const goreBlurWrap = goreShotImg.closest('[data-filter-mode="blur"]')!;
    expect(goreBlurWrap).not.toBeNull();
    expect(goreBlurWrap.getAttribute('data-blurred')).toBe('true');

    fireEvent.click(within(sheet).getByRole('button', { name: 'Show image' }));
    expect(goreBlurWrap.getAttribute('data-blurred')).toBe('false');
    fireEvent.click(within(sheet).getByRole('button', { name: 'Blur image' }));
    expect(goreBlurWrap.getAttribute('data-blurred')).toBe('true');

    // Gallery screenshot #3 (index 2: #safe_comparison) remains unblurred
    const safeShotImg = within(sheet).getByAltText('Crimson Gore Dissolve FX #3');
    expect(safeShotImg.closest('[data-filter-mode="blur"]')).toBeNull();
  });

  it('manages fingerprint-bound exclusions across updates, hide_text masking, and sandbox testing', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.collapseCampaignBundles = false;
    snapshot.config.filter = {
      ...snapshot.config.filter,
      enabled: true,
      applyToLibrary: true,
    };
    const policySig = computeFilterPolicySignature(snapshot.config.filter);
    snapshot.filterPolicySignature = policySig;

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_dashboard_snapshot') return structuredClone(snapshot);
      if (cmd === 'get_local_filter_status') return previewEngine.getLocalFilterStatus();
      if (cmd === 'upsert_filter_exclusion') {
        const req = args?.request as UpsertFilterExclusionRequest;
        const addon = snapshot.addons.find((a) => a.id === req.addonId)!;
        const existingIdx = snapshot.filterExclusions.findIndex((e) => e.addonId === req.addonId);
        const existing = snapshot.filterExclusions[existingIdx];
        const bindFingerprint = req.bindFingerprint ?? existing?.bindFingerprint ?? false;
        const boundFingerprint =
          req.bindFingerprint === undefined
            ? existing?.boundFingerprint
            : req.bindFingerprint
              ? addon.contentHash
              : undefined;
        const now = '2026-11-26T00:00:00Z';
        const next = {
          addonId: req.addonId,
          displayLevel: req.displayLevel,
          bindFingerprint,
          boundFingerprint,
          currentFingerprint: addon.contentHash,
          fingerprintValid: !bindFingerprint || boundFingerprint === addon.contentHash,
          createdAt: existing?.createdAt ?? now,
          updatedAt: now,
        };
        if (existingIdx >= 0) snapshot.filterExclusions[existingIdx] = next;
        else snapshot.filterExclusions.unshift(next);
        return structuredClone(snapshot);
      }
      if (cmd === 'resolve_reconcile_issue') {
        const issueId = String(args?.issueId);
        snapshot.openIssues = snapshot.openIssues.filter((i) => i.id !== issueId);
        snapshot.addons[0].contentHash = 'adopted_workshop_hash_9999';
        for (const excl of snapshot.filterExclusions) {
          if (excl.addonId === snapshot.addons[0].id) {
            excl.currentFingerprint = snapshot.addons[0].contentHash;
            excl.fingerprintValid =
              !excl.bindFingerprint || excl.boundFingerprint === excl.currentFingerprint;
          }
        }
        return structuredClone(snapshot);
      }
      if (cmd === 'evaluate_filter_items') {
        const targets = (args?.targets as FilterEvaluationTarget[]) ?? [];
        return {
          policySignature: policySig,
          cacheGeneration: 0,
          items: targets.map((t) => {
            const isSandbox = t.targetKey.startsWith('sandbox:');
            return {
              targetKey: t.targetKey,
              status: 'completed' as const,
              complete: true,
              verdict: {
                targetKey: t.targetKey,
                revisionHint: t.revisionHint,
                flagged: isSandbox,
                decisionSource: isSandbox ? ('model_direct_flag' as const) : ('model_safe' as const),
                evaluatedScore: isSandbox ? 0.89 : 0.01,
                probabilities: isSandbox
                  ? { prob: 0.89, goreProb: 0.01, nsfwProb: 0.89 }
                  : { prob: 0.01, goreProb: 0.005, nsfwProb: 0.005 },
                textSensitive: isSandbox,
                titleSensitive: isSandbox,
                descriptionSensitive: false,
                imageSensitive: false,
                evaluatedImageIndices: t.imageSources.map((_, idx) => idx),
                sensitiveImageIndices: [],
                complete: true,
                evaluatedAt: '2026-11-26T00:00:00Z',
              },
            };
          }),
        };
      }
      return structuredClone(snapshot);
    });

    const { container } = render(<App />);
    await screen.findByText('Chernobyl: Chapter One');
    await waitFor(() => {
      expect(container.querySelector('[data-pending-eval="true"]')).toBeNull();
    });
    fireEvent.click(screen.getByRole('button', { name: 'Chernobyl: Chapter One' }));
    const detailSheet = await screen.findByRole('dialog', { name: 'Chernobyl: Chapter One' });

    // Select Hide Images & Text and add fingerprint-bound exclusion
    const levelSelect = within(detailSheet).getByRole('combobox', {
      name: 'Display Level When Excluded',
    });
    fireEvent.click(levelSelect);
    fireEvent.click(
      within(screen.getByRole('listbox', { name: 'Display Level When Excluded' })).getByRole(
        'option',
        { name: 'Hide Images & Text' },
      ),
    );
    fireEvent.click(within(detailSheet).getByRole('button', { name: 'Add Exclusion' }));

    // Title & raw metadata are now masked by Hide Images & Text on both card and detail sheet!
    expect(
      (await screen.findAllByText('Sensitive title hidden · #2814104912')).length,
    ).toBeGreaterThanOrEqual(2);
    expect(
      within(detailSheet).getByText('Raw metadata masked by Hide Text exclusion level'),
    ).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape' });

    // Adopting Workshop update in Reconcile changes contentHash -> invalidates bound exclusion!
    fireEvent.click(screen.getByRole('button', { name: /Reconcile/ }));
    fireEvent.click(await screen.findByRole('button', { name: 'Overwrite with Workshop' }));
    const reconcileConfirm = await screen.findByRole('dialog', { name: 'Confirm File Action' });
    fireEvent.click(
      within(reconcileConfirm).getByRole('button', { name: 'Overwrite with Workshop' }),
    );
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: 'Confirm File Action' })).toBeNull();
    });

    fireEvent.click(screen.getByRole('button', { name: 'Library' }));
    expect(await screen.findByText('Exclusion hash expired')).toBeTruthy();
    await waitFor(() => {
      expect(container.querySelector('[data-pending-eval="true"]')).toBeNull();
    });

    // Open detail sheet and click Rebind Current Fingerprint -> restores valid exclusion!
    fireEvent.click(screen.getByRole('button', { name: 'Chernobyl: Chapter One' }));
    const invalidatedSheet = await screen.findByRole('dialog', { name: 'Chernobyl: Chapter One' });
    expect(
      within(invalidatedSheet).getByText(
        'Addon fingerprint changed — this exclusion is invalidated',
      ),
    ).toBeTruthy();
    fireEvent.click(
      within(invalidatedSheet).getByRole('button', { name: 'Rebind Current Fingerprint' }),
    );
    expect(
      (await screen.findAllByText('Sensitive title hidden · #2814104912')).length,
    ).toBeGreaterThanOrEqual(2);
    fireEvent.keyDown(window, { key: 'Escape' });

    // Navigate to Settings -> Content Filter: check M3 Select/no-[title] compliance and run sandbox
    fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Content Filter' }));

    await screen.findByText('Local Command Runner (Left4Filters stdio)');
    expect(container.querySelectorAll('select').length).toBe(0);
    expect(container.querySelectorAll('[title]').length).toBe(0);

    // Run Quick Test Sandbox
    fireEvent.change(screen.getByLabelText('Sample Title'), {
      target: { value: 'Explicit R18 Bikini Mod' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Run Test' }));

    expect(await screen.findByText('Verdict: Flagged')).toBeTruthy();
  });

  it('enforces Library exclusions with filter disabled, filters collapsed bundle.coverImage, and preserves decimal/negative typing in FilterSettingsSection', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.filter.enabled = false;
    snapshot.config.filter.applyToLibrary = false;
    snapshot.config.collapseCampaignBundles = true;
    // Populate explicit bundle.coverImage owned by member addons[0] (which has hide_image exclusion)
    const explicitCoverSvg =
      'data:image/svg+xml;utf8,<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180"><rect width="100%25" height="100%25" fill="%23991111"/></svg>';
    snapshot.addons[0].coverImage = explicitCoverSvg;
    snapshot.bundles[0].coverImage = explicitCoverSvg;
    const nowIso = '2026-11-25T00:00:00Z';
    snapshot.filterExclusions = [
      {
        addonId: 'ws:2814104912',
        displayLevel: 'hide_image',
        bindFingerprint: true,
        boundFingerprint: snapshot.addons[0].contentHash,
        currentFingerprint: snapshot.addons[0].contentHash,
        fingerprintValid: true,
        createdAt: nowIso,
        updatedAt: nowIso,
      },
      {
        addonId: 'ws:3120481120',
        displayLevel: 'hide_text',
        bindFingerprint: true,
        boundFingerprint: snapshot.addons[3].contentHash,
        currentFingerprint: snapshot.addons[3].contentHash,
        fingerprintValid: true,
        createdAt: nowIso,
        updatedAt: nowIso,
      },
    ];

    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'evaluate_filter_items') {
        return { policySignature: snapshot.filterPolicySignature ?? '', items: [] };
      }
      if (cmd === 'get_local_filter_status') {
        return {
          configured: false,
          serviceState: 'stopped',
          runningPid: null,
          modelName: null,
          modelVersion: null,
          visionProvider: null,
          stageMessage: null,
          lastError: null,
          cacheGeneration: 0,
        };
      }
      return snapshot;
    });

    render(<App />);

    // 1. Collapsed bundle with explicit bundle.coverImage still respects member hide_image exclusion (even with filter.enabled === false)!
    const bundleHeading = await screen.findByText('Chernobyl: Chapter One');
    const bundleCard = bundleHeading.closest('article')!;
    expect(bundleCard.querySelector('img')).toBeNull();

    // 2. hide_text exclusion masks Tactical M4A1 SOPMOD even when filter.enabled === false, and prevents raw title search leaks!
    expect(screen.queryByText('Tactical M4A1 SOPMOD')).toBeNull();
    expect(screen.getByText('Sensitive title hidden · #3120481120')).toBeTruthy();

    const searchInput = screen.getByPlaceholderText('Title, author, ID, map ID, filename');
    fireEvent.change(searchInput, { target: { value: 'SOPMOD' } });
    expect(screen.queryByText('Sensitive title hidden · #3120481120')).toBeNull();

    fireEvent.change(searchInput, { target: { value: '3120481120' } });
    expect(screen.getByText('Sensitive title hidden · #3120481120')).toBeTruthy();

    // 3. FilterSettingsSection NumericTextField preserves intermediate '', '0.', '0.5' while focused and clamps on blur!
    fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Content Filter' }));

    const flagThresholdInput = (await screen.findByLabelText(
      'Direct Flag Threshold (0–1)',
    )) as HTMLInputElement;
    fireEvent.focus(flagThresholdInput);
    fireEvent.change(flagThresholdInput, { target: { value: '' } });
    expect(flagThresholdInput.value).toBe('');
    fireEvent.change(flagThresholdInput, { target: { value: '0.' } });
    expect(flagThresholdInput.value).toBe('0.');
    fireEvent.change(flagThresholdInput, { target: { value: '0.5' } });
    expect(flagThresholdInput.value).toBe('0.5');
    fireEvent.change(flagThresholdInput, { target: { value: '9.5' } });
    expect(flagThresholdInput.value).toBe('9.5');
    fireEvent.blur(flagThresholdInput);
    expect(flagThresholdInput.value).toBe('1');

    const maxImagesInput = screen.getByLabelText('Max Images per Item (1–8)') as HTMLInputElement;
    fireEvent.focus(maxImagesInput);
    fireEvent.change(maxImagesInput, { target: { value: '99' } });
    fireEvent.blur(maxImagesInput);
    expect(maxImagesInput.value).toBe('8');

    // 4. Clearing the launch command disables Test Command (Ping) and Start Local Worker until filled.
    const cmdInput = screen.getByLabelText('Launch Command (stdio)') as HTMLInputElement;
    const localSection = within(cmdInput.closest('section')!);
    fireEvent.change(cmdInput, { target: { value: '   ' } });
    const pingBtn = localSection.getByRole('button', {
      name: 'Test Command (Ping)',
    }) as HTMLButtonElement;
    const startBtn = localSection.getByRole('button', {
      name: 'Start Local Worker',
    }) as HTMLButtonElement;
    expect(pingBtn.disabled).toBe(true);
    expect(startBtn.disabled).toBe(true);

    fireEvent.change(cmdInput, { target: { value: 'python l4filter.py --stdio' } });
    await waitFor(() => {
      expect(pingBtn.disabled).toBe(false);
      expect(startBtn.disabled).toBe(false);
    });
  });

  it('shows evaluation progress, logs failed and incomplete checks, and rechecks them from settings', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.collapseCampaignBundles = false;
    snapshot.config.filter.enabled = true;
    snapshot.config.filter.applyToLibrary = true;
    snapshot.config.filter.flaggedAction = 'blur_card';
    const canonicalSig = computeFilterPolicySignature(snapshot.config.filter);
    expect(canonicalSig).toMatch(/^pol_[0-9a-f]{32}$/);
    snapshot.filterPolicySignature = canonicalSig;

    // Add extra addons so total uncached items > 4 (verifies bounded per-card concurrent evaluation)
    const templateAddon = snapshot.addons[3];
    for (let idx = 0; idx < 5; idx += 1) {
      const wid = `990000${idx}`;
      snapshot.addons.push({
        ...structuredClone(templateAddon),
        id: `ws:${wid}`,
        workshopId: wid,
        title: `Extra Safe Addon ${idx}`,
        addonTitle: `Extra Safe Addon ${idx}`,
        workshopTitle: `Extra Safe Addon ${idx}`,
        contentHash: `hash_extra_${idx}`,
      });
    }

    const nowIso = '2026-11-26T00:00:00Z';
    const validAddon1Rev = buildAddonRevisionHint(snapshot.addons[1]);
    snapshot.cachedFilterVerdicts = [
      {
        // Stale revisionHint for addons[0] (ws:2814104912) -> MUST be ignored and re-evaluated!
        targetKey: 'addon:ws:2814104912',
        revisionHint: 'stale_outdated_revision_000',
        flagged: false,
        decisionSource: 'model_safe',
        evaluatedScore: 0.01,
        probabilities: { prob: 0.01, goreProb: 0.005, nsfwProb: 0.005 },
        textSensitive: false,
        titleSensitive: false,
        descriptionSensitive: false,
        imageSensitive: false,
        evaluatedImageIndices: [],
        sensitiveImageIndices: [],
        complete: true,
        evaluatedAt: nowIso,
      },
      {
        // Matching current revisionHint for addons[1] (ws:2814105100) -> hydrated without re-evaluation!
        targetKey: 'addon:ws:2814105100',
        revisionHint: validAddon1Rev,
        flagged: false,
        decisionSource: 'model_safe',
        evaluatedScore: 0.01,
        probabilities: { prob: 0.01, goreProb: 0.005, nsfwProb: 0.005 },
        textSensitive: false,
        titleSensitive: false,
        descriptionSensitive: false,
        imageSensitive: false,
        evaluatedImageIndices: [],
        sensitiveImageIndices: [],
        complete: true,
        evaluatedAt: nowIso,
      },
    ];

    let inFlightEvalCount = 0;
    let maxObservedConcurrency = 0;
    let evalRound = 0;
    const evaluatedTargetBatches: string[][] = [];
    let releaseSlowCard: (() => void) | null = null;
    const expectedFirstPassCount = snapshot.addons.length - 1;

    invokeMock.mockImplementation(
      async (cmd: string, args?: { targets?: FilterEvaluationTarget[]; config?: AppConfig }) => {
        if (cmd === 'save_config' && args?.config) {
          snapshot.config = structuredClone(args.config);
          return snapshot.config;
        }
        if (cmd === 'get_local_filter_status') {
          return {
            env: { gitAvailable: true, pythonAvailable: true, venvAvailable: true },
            deployed: false,
            serviceState: 'stopped',
            updateAvailable: false,
            recentCommits: [],
          };
        }
        if (cmd === 'evaluate_filter_items') {
          const targets = args?.targets ?? [];
          evaluatedTargetBatches.push(targets.map((t) => t.targetKey));
          inFlightEvalCount += 1;
          maxObservedConcurrency = Math.max(maxObservedConcurrency, inFlightEvalCount);

          if (evalRound === 0 && targets.some((t) => t.targetKey === 'addon:ws:2814104912')) {
            await new Promise<void>((resolve) => {
              releaseSlowCard = resolve;
            });
          }

          inFlightEvalCount -= 1;
          return {
            policySignature: canonicalSig,
            items: targets.map((t) => {
              if (evalRound === 0 && t.targetKey === 'addon:ws:2814104912') {
                return {
                  targetKey: t.targetKey,
                  status: 'completed' as const,
                  complete: false,
                  verdict: {
                    targetKey: t.targetKey,
                    revisionHint: t.revisionHint,
                    flagged: true,
                    decisionSource: 'model_direct_flag' as const,
                    evaluatedScore: 0.93,
                    probabilities: { prob: 0.93, goreProb: 0.01, nsfwProb: 0.92 },
                    textSensitive: false,
                    titleSensitive: false,
                    descriptionSensitive: false,
                    imageSensitive: false,
                    evaluatedImageIndices: [],
                    sensitiveImageIndices: [],
                    complete: false,
                    evaluatedAt: nowIso,
                  },
                };
              }
              if (evalRound === 0 && t.targetKey === 'addon:ws:3011942811') {
                return {
                  targetKey: t.targetKey,
                  status: 'failed' as const,
                  error: 'Preview image fetch failed',
                };
              }
              return {
                targetKey: t.targetKey,
                status: 'completed' as const,
                complete: true,
                verdict: {
                  targetKey: t.targetKey,
                  revisionHint: t.revisionHint,
                  flagged: false,
                  decisionSource: 'model_safe' as const,
                  evaluatedScore: 0.01,
                  probabilities: { prob: 0.01, goreProb: 0.005, nsfwProb: 0.005 },
                  textSensitive: false,
                  titleSensitive: false,
                  descriptionSensitive: false,
                  imageSensitive: false,
                  evaluatedImageIndices: [],
                  sensitiveImageIndices: [],
                  complete: true,
                  evaluatedAt: nowIso,
                },
              };
            }),
          };
        }
        return snapshot;
      },
    );

    render(<App />);

    // Fast cards finish and update immediately while the slow card (Chernobyl: Chapter One) stays pending!
    await waitFor(() => {
      expect(releaseSlowCard).not.toBeNull();
      expect(evaluatedTargetBatches.length).toBe(expectedFirstPassCount);
    });
    expect(evaluatedTargetBatches.every((batch) => batch.length === 1)).toBe(true);
    expect(maxObservedConcurrency).toBeLessThanOrEqual(4);
    const pendingCard = screen.getByText('Chernobyl: Chapter One').closest('article')!;
    expect(
      within(pendingCard).getByRole('progressbar', { name: 'Evaluating content safety…' }),
    ).toBeTruthy();
    expect(within(pendingCard).queryByText('Evaluating content safety…')).toBeNull();
    // Already-finished safe cards are unblurred before the slow card finishes!
    const fastSettledCard = screen.getByText('Tactical M4A1 SOPMOD').closest('article')!;
    expect(fastSettledCard.getAttribute('data-blur-card')).toBe('false');

    // Release slow card -> settles into failure state
    await act(async () => {
      releaseSlowCard?.();
    });
    await waitFor(() => {
      const chernobylCard = screen.getByText('Chernobyl: Chapter One').closest('article')!;
      expect(
        within(chernobylCard).getByRole('button', { name: 'Content check failed · Show text' }),
      ).toBeTruthy();
    });

    const allFirstPassTargets = evaluatedTargetBatches.flat();
    // Stale cached addon:ws:2814104912 WAS re-evaluated; valid cached addon:ws:2814105100 was NOT!
    expect(allFirstPassTargets).toContain('addon:ws:2814104912');
    expect(allFirstPassTargets).not.toContain('addon:ws:2814105100');

    const chernobylCard = screen.getByText('Chernobyl: Chapter One').closest('article')!;
    const yamaCard = screen.getByText('Yama Campaign Remastered').closest('article')!;
    for (const card of [chernobylCard, yamaCard]) {
      expect(
        within(card).getByRole('button', { name: 'Content check failed · Show text' }),
      ).toBeTruthy();
      expect(within(card).queryByRole('button', { name: /Sensitive/ })).toBeNull();
      expect(card.querySelector('img')).toBeNull();
    }
    expect(screen.queryByRole('button', { name: /Retry|Recheck failed items/ })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Content Filter' }));
    const displaySelect = screen.getByRole('combobox', { name: 'Display After a Failed Check' });
    expect(displaySelect.textContent).toBe('Show Failure Notice');
    fireEvent.click(displaySelect);
    fireEvent.click(screen.getByRole('option', { name: 'Use Sensitive Content Display' }));
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(snapshot.config.filter.failureDisplay).toBe('as_flagged'));

    fireEvent.click(screen.getByRole('button', { name: 'Library' }));
    const sensitiveDisplayCard = screen.getByText('Yama Campaign Remastered').closest('article')!;
    expect(
      within(sensitiveDisplayCard).getByRole('button', { name: 'Sensitive · Click to show text' }),
    ).toBeTruthy();
    expect(evaluatedTargetBatches).toHaveLength(expectedFirstPassCount);

    fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    fireEvent.click(screen.getByText('Filter Logs'));
    expect(screen.getByText('Preview image fetch failed')).toBeTruthy();
    expect(screen.getByText('Some preview images could not be loaded for safety evaluation')).toBeTruthy();
    evalRound = 1;
    fireEvent.click(screen.getByRole('button', { name: 'Recheck failed items' }));

    await waitFor(() => {
      expect(evaluatedTargetBatches.length).toBe(expectedFirstPassCount + 2);
      expect(screen.queryByRole('button', { name: 'Recheck failed items' })).toBeNull();
    });
    expect(
      evaluatedTargetBatches.slice(expectedFirstPassCount).flat().sort(),
    ).toEqual([
      'addon:ws:2814104912',
      'addon:ws:3011942811',
    ]);
    expect(screen.getByText('Preview image fetch failed')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Library' }));
    await waitFor(() => {
      for (const title of ['Chernobyl: Chapter One', 'Yama Campaign Remastered']) {
        expect(screen.getByText(title).closest('article')?.getAttribute('data-blur-card')).toBe('false');
      }
    });

    // Native CoreEvent filter_verdicts_updated with canonical pol_... policySignature is accepted!
    await act(async () => {
      eventHandler?.({
        payload: {
          type: 'filter_verdicts_updated',
          policySignature: canonicalSig,
          verdicts: [
            {
              targetKey: 'addon:ws:3120481120',
              revisionHint: buildAddonRevisionHint(snapshot.addons[3]),
              flagged: true,
              decisionSource: 'model_direct_flag',
              evaluatedScore: 0.93,
              probabilities: { prob: 0.93, goreProb: 0.92, nsfwProb: 0.01 },
              textSensitive: true,
              titleSensitive: true,
              descriptionSensitive: false,
              imageSensitive: true,
              evaluatedImageIndices: [],
              sensitiveImageIndices: [],
              complete: true,
              evaluatedAt: '2026-11-26T00:01:00Z',
            },
          ],
        },
      });
    });

    const m4Card = screen.getByText('Tactical M4A1 SOPMOD').closest('article')!;
    expect(m4Card.getAttribute('data-blur-card')).toBe('true');
  });

  it('preserves newly saved enabled state and thresholds when deploying local filter from dirty settings', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.filter.enabled = false;
    snapshot.config.filter.flagThreshold = 0.72;
    const savedConfigs: AppConfig[] = [];

    invokeMock.mockImplementation(
      async (cmd: string, args?: { config?: AppConfig; targets?: FilterEvaluationTarget[] }) => {
        if (cmd === 'save_config' && args?.config) {
          const cloned = structuredClone(args.config);
          savedConfigs.push(cloned);
          snapshot.config = cloned;
          return cloned;
        }
        if (cmd === 'start_local_filter_service') {
          return {
            configured: true,
            serviceState: 'running',
            runningPid: 12345,
            modelName: 'Left4FiltersModel',
            modelVersion: '1.1.0',
            visionProvider: 'CPUExecutionProvider',
            stageMessage: 'Local filter worker running',
            lastError: null,
            cacheGeneration: 0,
          };
        }
        if (cmd === 'get_local_filter_status') {
          return {
            configured: true,
            serviceState: 'stopped',
            runningPid: null,
            modelName: null,
            modelVersion: null,
            visionProvider: null,
            stageMessage: null,
            lastError: null,
            cacheGeneration: 0,
          };
        }
        if (cmd === 'evaluate_filter_items') {
          return {
            policySignature: computeFilterPolicySignature(snapshot.config.filter),
            items: (args?.targets ?? []).map((t) => ({
              targetKey: t.targetKey,
              status: 'completed' as const,
              complete: true,
              verdict: {
                targetKey: t.targetKey,
                revisionHint: t.revisionHint,
                flagged: false,
                decisionSource: 'model_safe' as const,
                evaluatedScore: 0.01,
                probabilities: { prob: 0.01, goreProb: 0.005, nsfwProb: 0.005 },
                textSensitive: false,
                titleSensitive: false,
                descriptionSensitive: false,
                imageSensitive: false,
                evaluatedImageIndices: [],
                sensitiveImageIndices: [],
                complete: true,
                evaluatedAt: '2026-11-26T00:00:00Z',
              },
            })),
          };
        }
        return snapshot;
      },
    );

    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');

    fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Content Filter' }));

    const enableSwitch = await screen.findByRole('switch', {
      name: 'Enable Sensitive Content Filter',
    });
    expect(enableSwitch.getAttribute('aria-checked')).toBe('false');

    // Dirty edits: enable filter + set Direct Flag Threshold to 0.55, then immediately click Start Local Worker!
    fireEvent.click(enableSwitch);
    const flagInput = screen.getByLabelText('Direct Flag Threshold (0–1)') as HTMLInputElement;
    fireEvent.focus(flagInput);
    fireEvent.change(flagInput, { target: { value: '0.55' } });
    fireEvent.blur(flagInput);

    const startBtn = await screen.findByRole('button', { name: 'Start Local Worker' });
    fireEvent.click(startBtn);

    await screen.findByText('Local filter worker running');
    expect(savedConfigs.length).toBeGreaterThanOrEqual(1);
    expect(savedConfigs[0].filter.enabled).toBe(true);
    expect(savedConfigs[0].filter.flagThreshold).toBe(0.55);

    // After worker starts, newly saved enabled=true and flagThreshold=0.55 MUST remain intact!
    expect(
      screen
        .getByRole('switch', { name: 'Enable Sensitive Content Filter' })
        .getAttribute('aria-checked'),
    ).toBe('true');
    expect((screen.getByLabelText('Direct Flag Threshold (0–1)') as HTMLInputElement).value).toBe(
      '0.55',
    );
  });

  it('omits hidden-member bundle.coverImage on UI cards and includes hiddenCard addon changes in PresetDetailPane and BundleInspectorSheet with redacted names', async () => {
    const initial = await previewEngine.getDashboardSnapshot();
    // Make addons[1] (ws:2814105100, in Chernobyl bundle) an explicit NSFW item that will become hiddenCard under hide_card!
    const hiddenMemberCover =
      'data:image/svg+xml;utf8,<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180"><rect width="100%25" height="100%25" fill="%23ff00aa"/></svg>';
    initial.addons[0].coverImage = undefined;
    initial.addons[0].localCoverImage = undefined;
    initial.addons[1].title = 'Explicit R18 Bikini Assets Pack';
    initial.addons[1].addonTitle = 'Explicit R18 Bikini Assets Pack';
    initial.addons[1].workshopTitle = 'Explicit R18 Bikini Assets Pack';
    initial.addons[1].enabled = false;
    initial.addons[1].coverImage = hiddenMemberCover;
    // Bundle cover points to the hidden member's image!
    initial.bundles[0].coverImage = hiddenMemberCover;

    // Profile enables ONLY already-enabled addons PLUS the disabled hidden addon (ws:2814105100), so ONLY the hidden addon is in toEnable!
    const currentlyEnabledLoadingIds = initial.addons
      .filter((a) => a.installState === 'installed' && a.primaryDir === 'loading' && a.enabled)
      .map((a) => a.id);
    await previewEngine.saveProfile({
      id: 'prof-hidden-diff',
      name: 'Hidden Diff Loadout',
      description: 'Toggles a hidden addon on disk',
      enabledAddonIds: ['ws:2814105100', ...currentlyEnabledLoadingIds],
    });

    // Mutate previewEngine state via saveConfig + updating addons/bundles through previewEngine reset/snapshot
    // Wait: previewEngine.getDashboardSnapshot() clones state, so let's run in Tauri mock mode with full snapshot control!
    setTauriMode(true);
    initial.profiles = [
      {
        id: 'prof-hidden-diff',
        name: 'Hidden Diff Loadout',
        description: 'Toggles a hidden addon on disk',
        enabledAddonIds: ['ws:2814105100', ...currentlyEnabledLoadingIds],
      },
    ];
    initial.config.collapseCampaignBundles = true;
    initial.config.filter.enabled = true;
    initial.config.filter.applyToLibrary = true;
    initial.config.filter.flaggedAction = 'hide_card';
    const sig = computeFilterPolicySignature(initial.config.filter);
    initial.filterPolicySignature = sig;

    invokeMock.mockImplementation(
      async (cmd: string, args?: { targets?: FilterEvaluationTarget[] }) => {
        if (cmd === 'evaluate_filter_items') {
          return {
            policySignature: sig,
            items: (args?.targets ?? []).map((t) => {
              const isFlagged = t.targetKey === 'addon:ws:2814105100';
              return {
                targetKey: t.targetKey,
                status: 'completed' as const,
                complete: true,
                verdict: {
                  targetKey: t.targetKey,
                  revisionHint: t.revisionHint,
                  flagged: isFlagged,
                  decisionSource: isFlagged
                    ? ('model_direct_flag' as const)
                    : ('model_safe' as const),
                  evaluatedScore: isFlagged ? 0.94 : 0.01,
                  probabilities: {
                    prob: isFlagged ? 0.94 : 0.01,
                    goreProb: 0.01,
                    nsfwProb: isFlagged ? 0.94 : 0.005,
                  },
                  textSensitive: isFlagged,
                  titleSensitive: isFlagged,
                  descriptionSensitive: false,
                  imageSensitive: isFlagged,
                  evaluatedImageIndices: isFlagged ? [0] : [],
                  sensitiveImageIndices: isFlagged ? [0] : [],
                  complete: true,
                  evaluatedAt: '2026-11-26T00:00:00Z',
                },
              };
            }),
          };
        }
        return initial;
      },
    );

    const { container } = render(<App />);
    const bundleTitle = await screen.findByText('Chernobyl: Chapter One');
    await waitFor(() => {
      expect(container.querySelector('[data-pending-eval="true"]')).toBeNull();
    });

    // 1. Collapsed bundle in Library MUST NOT display the hidden member's cover image!
    const libBundleCard = bundleTitle.closest('article')!;
    expect(libBundleCard.querySelector('img')).toBeNull();

    // 2. Organize -> Bundles view also omits the hidden member's cover image!
    fireEvent.click(screen.getByRole('button', { name: 'Organize' }));
    const treeNav = within(
      await screen.findByRole('navigation', { name: 'Folder tree navigation' }),
    );
    fireEvent.click(treeNav.getByRole('button', { name: /Bundles/ }));
    const orgBundleMatches = await screen.findAllByText('Chernobyl: Chapter One');
    const orgBundleCard = orgBundleMatches[0].closest('article')!;
    expect(orgBundleCard.querySelector('img')).toBeNull();

    // 3. Organize -> Profiles sidebar item opens inline PresetDetailPane showing Enable +1 (NOT 'No changes'!) and redacted names!
    fireEvent.click(treeNav.getByRole('button', { name: /Hidden Diff Loadout/ }));
    const contentEl = document.querySelector('.l4a-organize-content') as HTMLElement;
    const content = within(contentEl);
    expect(await content.findByText('Hidden Diff Loadout')).toBeTruthy();
    expect(content.queryByText('Already matches current state')).toBeNull();
    expect(content.getAllByText('Enable +1').length).toBeGreaterThanOrEqual(1);
    expect(
      content.getAllByText('Sensitive title hidden · #2814105100').length,
    ).toBeGreaterThanOrEqual(1);
    expect(content.queryByText('Explicit R18 Bikini Assets Pack')).toBeNull();
  });

  it('preserves invalidated exclusion bindings on display-level change, and redacts download/update task titles and toasts', async () => {
    setTauriMode(true);
    const initial = await previewEngine.getDashboardSnapshot();
    const targetAddon = {
      ...initial.addons[0],
      id: 'ws:2814199999',
      workshopId: '2814199999',
      title: 'Top Secret Sensitive Addon',
      workshopTitle: 'Top Secret Sensitive Addon',
      addonTitle: 'Top Secret Sensitive Addon',
      installState: 'installed' as const,
      updateAvailable: true,
      contentHash: 'hash-v2-changed',
    };
    initial.addons = [targetAddon];
    initial.bundles = [];
    initial.filterExclusions = [
      {
        addonId: targetAddon.id,
        displayLevel: 'hide_text',
        bindFingerprint: true,
        boundFingerprint: 'hash-v1-original',
        fingerprintValid: false,
        createdAt: '2026-11-26T00:00:00Z',
        updatedAt: '2026-11-26T00:00:00Z',
      },
    ];
    initial.config = {
      ...initial.config,
      filter: {
        ...initial.config.filter,
        enabled: true,
        applyToLibrary: true,
        flaggedAction: 'blur_card',
      },
    };
    // Mark addon flagged with titleSensitive so even with invalidated exclusion it stays title-redacted
    initial.cachedFilterVerdicts = [
      {
        targetKey: `addon:${targetAddon.id}`,
        revisionHint: undefined,
        flagged: true,
        decisionSource: 'model_direct_flag',
        evaluatedScore: 0.95,
        probabilities: { prob: 0.95, goreProb: 0.01, nsfwProb: 0.95 },
        textSensitive: true,
        titleSensitive: true,
        descriptionSensitive: false,
        imageSensitive: true,
        evaluatedImageIndices: [0],
        sensitiveImageIndices: [0],
        complete: true,
        evaluatedAt: '2026-11-26T00:00:00Z',
      },
    ];

    const upsertCalls: Array<Record<string, unknown>> = [];
    const updateCalls: Array<Record<string, unknown>> = [];

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_dashboard_snapshot' || cmd === 'scan_workspace') {
        return initial;
      }
      if (cmd === 'get_local_filter_status') {
        return {
          deployed: false,
          serviceState: 'not_deployed',
          env: { gitAvailable: true, pythonAvailable: true, venvAvailable: true },
          updateAvailable: false,
          recentCommits: [],
        };
      }
      if (cmd === 'evaluate_filter_items') {
        const targets = (args?.targets as Array<{ targetKey: string; revisionHint?: string }>) ?? [];
        return {
          policySignature: initial.filterPolicySignature ?? 'pol_test',
          cacheGeneration: 0,
          items: targets.map((t) => ({
            targetKey: t.targetKey,
            status: 'completed',
            complete: true,
            verdict: {
              ...initial.cachedFilterVerdicts![0],
              targetKey: t.targetKey,
              revisionHint: t.revisionHint,
            },
          })),
        };
      }
      if (cmd === 'upsert_filter_exclusion') {
        const req = (args?.request as Record<string, unknown>) ?? {};
        upsertCalls.push(req);
        return initial;
      }
      if (cmd === 'update_workshop_item') {
        updateCalls.push(args ?? {});
        return targetAddon;
      }
      return initial;
    });

    render(<App />);

    // 1. Go to Settings -> Content Filter
    fireEvent.click(await screen.findByRole('button', { name: 'Settings' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Content Filter' }));

    const levelSelect = await screen.findByRole('combobox', { name: 'Display Level When Excluded' });
    fireEvent.click(levelSelect);
    fireEvent.click(
      within(screen.getByRole('listbox', { name: 'Display Level When Excluded' })).getByRole(
        'option',
        { name: /Blur/ },
      ),
    );
    await waitFor(() => expect(upsertCalls.length).toBe(1));
    expect(upsertCalls[0]).toEqual({
      addonId: targetAddon.id,
      displayLevel: 'blur_image',
      note: undefined,
    });
    expect('bindFingerprint' in upsertCalls[0]).toBe(false);

    // 2. Open the excluded addon detail sheet and click Update:
    //    both update_workshop_item titleHint and the completion toast must NOT leak the raw title!
    fireEvent.click(screen.getByRole('button', { name: /#2814199999/ }));
    const sheet = await screen.findByRole('dialog');
    fireEvent.click(within(sheet).getByRole('button', { name: 'Update' }));

    await waitFor(() => expect(updateCalls.length).toBe(1));
    expect(updateCalls[0].titleHint).toBeUndefined();
    await waitFor(() => {
      expect(screen.getByText('Updated · Sensitive title hidden · #2814199999')).toBeTruthy();
    });
    expect(screen.queryByText(/Updated · Top Secret Sensitive Addon/)).toBeNull();
  });

  it('saves only filter config on Start Local Worker without flushing unsaved path edits and shields pending Direct Inspect text in WorkshopView', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.filter.enabled = true;
    snapshot.config.filter.applyToWorkshop = true;
    snapshot.config.filter.flaggedAction = 'blur_card';

    const saveCalls: Array<{ config: AppConfig; forceRescan?: boolean }> = [];
    let scanCalls = 0;

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_dashboard_snapshot') {
        return snapshot;
      }
      if (cmd === 'scan_workspace') {
        scanCalls += 1;
        return snapshot;
      }
      if (cmd === 'save_config') {
        const nextCfg = args?.config as AppConfig;
        saveCalls.push({ config: structuredClone(nextCfg) });
        snapshot.config = structuredClone(nextCfg);
        return snapshot.config;
      }
      if (cmd === 'start_local_filter_service') {
        return {
          configured: true,
          serviceState: 'running',
          runningPid: 4242,
          modelName: 'Left4FiltersModel',
          modelVersion: '1.1.0',
          visionProvider: 'CPUExecutionProvider',
          stageMessage: 'Running',
          lastError: null,
          cacheGeneration: 5,
        };
      }
      if (cmd === 'get_local_filter_status') {
        return {
          configured: true,
          serviceState: 'stopped',
          runningPid: null,
          modelName: null,
          modelVersion: null,
          visionProvider: null,
          stageMessage: null,
          lastError: null,
          cacheGeneration: 0,
        };
      }
      if (cmd === 'search_workshop') {
        const searchQuery = args?.query as { query?: string } | undefined;
        if (searchQuery?.query === '99887766') {
          return {
            items: [
              {
                workshopId: '99887766',
                fileType: 'item',
                status: 'active',
                title: 'Unverified Explicit Mod Title',
                description: 'Unverified Explicit Description Body',
                creatorName: 'SecretAuthorName',
                tags: ['Survivors'],
                dependencies: [],
                collectionChildren: [],
                source: 'catalog_server',
                fetchedAt: '2026-11-26T00:00:00Z',
              },
            ],
            total: 1,
            page: 1,
            pageSize: 24,
            source: 'catalog_server',
          };
        }
        return { items: [], total: 0, page: 1, pageSize: 24, source: 'catalog_server' };
      }
      if (cmd === 'evaluate_filter_items') {
        const targets = (args?.targets as Array<{ targetKey: string; revisionHint?: string }>) ?? [];
        if (targets.some((t) => t.targetKey === 'ws:99887766')) {
          // Keep evaluation pending so card renders while unverified!
          return new Promise(() => {});
        }
        return {
          policySignature: snapshot.filterPolicySignature ?? 'pol_test',
          cacheGeneration: 0,
          items: targets.map((t) => ({
            targetKey: t.targetKey,
            status: 'completed',
            complete: true,
            verdict: {
              targetKey: t.targetKey,
              revisionHint: t.revisionHint,
              flagged: false,
              decisionSource: 'model_safe',
              evaluatedScore: 0.01,
              probabilities: { prob: 0.01, goreProb: 0.005, nsfwProb: 0.005 },
              textSensitive: false,
              titleSensitive: false,
              descriptionSensitive: false,
              imageSensitive: false,
              evaluatedImageIndices: [],
              sensitiveImageIndices: [],
              complete: true,
              evaluatedAt: '2026-11-26T00:00:00Z',
            },
          })),
        };
      }
      return snapshot;
    });

    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');

    // 1. Edit Loading Dir on Paths tab (unsaved), then edit a Filter setting and click Start Local Worker
    fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    const loadingInput = (await screen.findByLabelText(
      'Manual Addons Directory (addons)',
    )) as HTMLInputElement;
    const originalLoadingDir = loadingInput.value;
    fireEvent.change(loadingInput, { target: { value: '/tmp/unsaved-custom-loading-dir' } });

    fireEvent.click(screen.getByRole('button', { name: 'Content Filter' }));
    const flagInput = (await screen.findByLabelText('Direct Flag Threshold (0–1)')) as HTMLInputElement;
    fireEvent.focus(flagInput);
    fireEvent.change(flagInput, { target: { value: '0.61' } });
    fireEvent.blur(flagInput);

    const scanCallsBeforeStart = scanCalls;
    fireEvent.click(await screen.findByRole('button', { name: 'Start Local Worker' }));
    await waitFor(() => expect(saveCalls.length).toBe(1));
    expect(saveCalls[0].config.filter.flagThreshold).toBe(0.61);
    expect(saveCalls[0].config.loadingDir).toBe(originalLoadingDir);
    expect(scanCalls).toBe(scanCallsBeforeStart);

    // Switching back to Paths tab still preserves the unsaved loadingDir edit
    fireEvent.click(screen.getByRole('button', { name: 'Paths' }));
    expect(
      ((await screen.findByLabelText('Manual Addons Directory (addons)')) as HTMLInputElement)
        .value,
    ).toBe('/tmp/unsaved-custom-loading-dir');

    // 2. Navigate to Workshop and search Workshop ID 99887766 under blur_card while pending
    fireEvent.click(screen.getByRole('button', { name: 'Workshop' }));
    const wsSearchInput = await screen.findByPlaceholderText('Search Workshop, ID, or URL');
    fireEvent.change(wsSearchInput, { target: { value: '99887766' } });
    fireEvent.submit(wsSearchInput.closest('form')!);

    const pendingTitleEl = await screen.findByText('Unverified Explicit Mod Title');
    const card = pendingTitleEl.closest('article')!;
    expect(card.getAttribute('data-blur-card')).toBe('true');
    expect(card.getAttribute('data-pending-eval')).toBe('true');
    expect(card.querySelector('.l4a-blur-card-inner')?.hasAttribute('inert')).toBe(true);
    expect(card.querySelector('.l4a-blur-card-inner')?.getAttribute('aria-hidden')).toBe('true');
    expect(screen.queryByRole('button', { name: 'Unverified Explicit Mod Title' })).toBeNull();
    expect(within(card).queryByText('Unverified Explicit Description Body')).toBeNull();
    expect(within(card).queryByRole('button', { name: /show text/i })).toBeNull();
  });

  it.each([
    ['notice', 'Content check failed · Show text'],
    ['as_flagged', 'Sensitive · Click to show text'],
  ] as const)('reveals Workshop ID search result text after a partial check (%s)', async (
    failureDisplay,
    revealLabel,
  ) => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.filter = {
      ...snapshot.config.filter,
      enabled: true,
      applyToLibrary: false,
      applyToWorkshop: true,
      flaggedAction: 'blur_card',
      failureDisplay,
    };
    const policySig = computeFilterPolicySignature(snapshot.config.filter);
    snapshot.filterPolicySignature = policySig;
    const workshopId = '66778899';
    const title = 'Direct Inspect Preview';
    const description = 'Description for the directly inspected item';

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_dashboard_snapshot') return structuredClone(snapshot);
      if (cmd === 'get_local_filter_status') return previewEngine.getLocalFilterStatus();
      if (cmd === 'search_workshop') {
        const query = (args?.query as { query?: string } | undefined)?.query;
        if (query === workshopId) {
          return {
            items: [
              {
                workshopId,
                fileType: 'item',
                status: 'active',
                title,
                description,
                previewUrl: 'https://example.test/gore-cover.jpg',
                previews: [{ previewType: 0, url: 'error://gallery-unavailable' }],
                tags: [],
                dependencies: [],
                collectionChildren: [],
                source: 'catalog_server',
                fetchedAt: '2026-11-26T00:00:00Z',
              },
            ],
            total: 1,
            page: 1,
            pageSize: 24,
            source: 'catalog_server',
          };
        }
        return { items: [], total: 0, page: 1, pageSize: 24, source: 'catalog_server' };
      }
      if (cmd === 'evaluate_filter_items') {
        const targets = (args?.targets as FilterEvaluationTarget[]) ?? [];
        return {
          policySignature: policySig,
          cacheGeneration: 0,
          items: targets.map((t) => ({
            targetKey: t.targetKey,
            status: 'completed' as const,
            complete: false,
            verdict: {
              targetKey: t.targetKey,
              revisionHint: t.revisionHint,
              flagged: true,
              decisionSource: 'model_direct_flag' as const,
              evaluatedScore: 0.87,
              probabilities: { prob: 0.87, goreProb: 0.87, nsfwProb: 0.01 },
              textSensitive: false,
              titleSensitive: false,
              descriptionSensitive: false,
              imageSensitive: true,
              evaluatedImageIndices: [0],
              sensitiveImageIndices: [0],
              complete: false,
              evaluatedAt: '2026-11-26T00:00:00Z',
            },
          })),
        };
      }
      return structuredClone(snapshot);
    });

    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');
    fireEvent.click(screen.getByRole('button', { name: 'Workshop' }));
    const wsSearchInput = await screen.findByPlaceholderText('Search Workshop, ID, or URL');
    fireEvent.change(wsSearchInput, { target: { value: workshopId } });
    fireEvent.submit(wsSearchInput.closest('form')!);

    const reveal = await screen.findByRole('button', { name: revealLabel });
    const card = reveal.closest('article')!;
    expect(card.getAttribute('data-blur-card')).toBe('true');
    expect(card.querySelector('.l4a-blur-card-inner')?.hasAttribute('inert')).toBe(true);
    expect(screen.queryByRole('button', { name: title })).toBeNull();
    expect(screen.queryByText(description)).toBeNull();

    fireEvent.click(reveal);
    expect(card.getAttribute('data-blur-card')).toBe('false');
    expect(screen.getByRole('button', { name: title })).toBeTruthy();
    expect(screen.getByText(description)).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Inspect' }));
    const sheet = within(await screen.findByRole('dialog'));
    expect(sheet.getByRole('heading', { name: title })).toBeTruthy();
    expect(sheet.getByText(description)).toBeTruthy();
    expect(sheet.getByAltText(title).closest('[data-blurred="true"]')).toBeTruthy();
  });

  it('shields flagged Workshop URL search text until explicitly revealed and redacts AddonPicker author under blur_card', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.collapseCampaignBundles = false;
    snapshot.config.filter.enabled = true;
    snapshot.config.filter.applyToLibrary = true;
    snapshot.config.filter.applyToWorkshop = true;
    snapshot.config.filter.flaggedAction = 'blur_card';
    snapshot.addons[3].author = 'HiddenPickerAuthor';
    const sig = computeFilterPolicySignature(snapshot.config.filter);
    snapshot.filterPolicySignature = sig;

    invokeMock.mockImplementation(
      async (
        cmd: string,
        args?: { targets?: FilterEvaluationTarget[]; query?: { query?: string } },
      ) => {
        if (cmd === 'search_workshop') {
          if (args?.query?.query?.includes('66778899')) {
            return {
              items: [
                {
                  workshopId: '66778899',
                  fileType: 'item',
                  status: 'active',
                  title: 'Explicit Flagged Direct Mod',
                  description: 'Explicit Flagged Direct Description',
                  creatorName: 'ExplicitCreator',
                  tags: ['ExplicitTag'],
                  dependencies: [],
                  collectionChildren: [],
                  source: 'catalog_server',
                  fetchedAt: '2026-11-26T00:00:00Z',
                },
              ],
              total: 1,
              page: 1,
              pageSize: 24,
              source: 'catalog_server',
            };
          }
          return { items: [], total: 0, page: 1, pageSize: 24, source: 'catalog_server' };
        }
        if (cmd === 'evaluate_filter_items') {
          const targets = args?.targets ?? [];
          return {
            policySignature: sig,
            cacheGeneration: 0,
            items: targets.map((t) => {
              const isFlagged =
                t.targetKey === 'ws:66778899' || t.targetKey === `addon:${snapshot.addons[3].id}`;
              return {
                targetKey: t.targetKey,
                status: 'completed' as const,
                complete: true,
                verdict: {
                  targetKey: t.targetKey,
                  revisionHint: t.revisionHint,
                  flagged: isFlagged,
                  decisionSource: isFlagged
                    ? ('model_direct_flag' as const)
                    : ('model_safe' as const),
                  evaluatedScore: isFlagged ? 0.96 : 0.01,
                  probabilities: { prob: isFlagged ? 0.96 : 0.01, goreProb: 0.01, nsfwProb: isFlagged ? 0.96 : 0.01 },
                  textSensitive: isFlagged,
                  titleSensitive: isFlagged,
                  descriptionSensitive: isFlagged,
                  imageSensitive: isFlagged,
                  evaluatedImageIndices: [],
                  sensitiveImageIndices: [],
                  complete: true,
                  evaluatedAt: '2026-11-26T00:00:00Z',
                },
              };
            }),
          };
        }
        return snapshot;
      },
    );

    const { container } = render(<App />);
    await screen.findByText('Chernobyl: Chapter One');
    await waitFor(() => {
      expect(container.querySelector('[data-pending-eval="true"]')).toBeNull();
    });

    // 1. Organize -> Campaigns (right-click -> Add Addons) must redact author of unrevealed blur_card flagged addon
    fireEvent.click(screen.getByRole('button', { name: 'Organize' }));
    const treeNav = within(
      await screen.findByRole('navigation', { name: 'Folder tree navigation' }),
    );
    const campaignsBtn = treeNav.getByRole('button', { name: /Campaigns/ });
    fireEvent.contextMenu(campaignsBtn);
    const menu = await screen.findByRole('menu', { name: 'Campaigns' });
    fireEvent.click(within(menu).getByRole('menuitem', { name: 'Add Addons' }));
    const membersDialog = await screen.findByRole('dialog', {
      name: /Campaigns · Add Addons/,
    });
    expect(within(membersDialog).queryByText('HiddenPickerAuthor')).toBeNull();
    fireEvent.keyDown(window, { key: 'Escape' });

    // 2. Workshop URL search of a flagged mod shields sensitive text until user clicks reveal button
    fireEvent.click(screen.getByRole('button', { name: 'Workshop' }));
    const wsSearchInput = await screen.findByPlaceholderText('Search Workshop, ID, or URL');
    fireEvent.change(wsSearchInput, {
      target: { value: 'https://steamcommunity.com/sharedfiles/filedetails/?id=66778899' },
    });
    fireEvent.submit(wsSearchInput.closest('form')!);

    const revealBtn = await screen.findByRole('button', {
      name: /Sensitive · Click to show text/,
    });
    const flaggedCard = revealBtn.closest('article')!;
    expect(flaggedCard.getAttribute('data-blur-card')).toBe('true');
    expect(flaggedCard.querySelector('.l4a-blur-card-inner')?.hasAttribute('inert')).toBe(true);
    expect(screen.queryByRole('button', { name: 'Explicit Flagged Direct Mod' })).toBeNull();
    expect(screen.queryByText('Explicit Flagged Direct Description')).toBeNull();

    // Clicking the reveal button exposes the text cleanly and allows inspecting details
    fireEvent.click(revealBtn);
    expect(flaggedCard.getAttribute('data-blur-card')).toBe('false');
    expect(screen.getByRole('button', { name: 'Explicit Flagged Direct Mod' })).toBeTruthy();
    expect(screen.getByText('ExplicitCreator')).toBeTruthy();
    expect(screen.getByText('Explicit Flagged Direct Description')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Inspect' }));
    const sheet = await screen.findByRole('dialog');
    expect(within(sheet).getByText('Explicit Flagged Direct Mod')).toBeTruthy();
    expect(within(sheet).getByText('ExplicitCreator')).toBeTruthy();
    expect(within(sheet).getByText('Explicit Flagged Direct Description')).toBeTruthy();
  });

  it('clears individual finished tasks and clears all task history while keeping active downloads intact', async () => {
    setTauriMode(true);
    let snapshot: DashboardSnapshot = {
      ...(await previewEngine.getDashboardSnapshot()),
      tasks: [
        {
          id: 'task-done-1',
          kind: 'download',
          status: 'completed',
          targetId: '100001',
          targetTitle: 'Finished Campaign Alpha',
          progressPercent: 100,
          message: 'Downloaded',
          createdAt: '2026-11-22T10:00:00Z',
          updatedAt: '2026-11-22T10:01:00Z',
        },
        {
          id: 'task-fail-1',
          kind: 'download',
          status: 'failed',
          targetId: '100002',
          targetTitle: 'Failed Weapon Beta',
          progressPercent: 0,
          error: 'Mirror timeout',
          createdAt: '2026-11-22T09:58:00Z',
          updatedAt: '2026-11-22T09:59:00Z',
        },
        {
          id: 'task-cancel-1',
          kind: 'sync',
          status: 'cancelled',
          targetId: 'workshop-sync',
          progressPercent: 0,
          createdAt: '2026-11-22T09:55:00Z',
          updatedAt: '2026-11-22T09:56:00Z',
        },
      ],
    };

    invokeMock.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === 'clear_task') {
        const id = args?.taskId as string;
        const before = snapshot.tasks.length;
        snapshot = {
          ...snapshot,
          tasks: snapshot.tasks.filter((t) => t.id !== id),
        };
        return snapshot.tasks.length < before;
      }
      if (command === 'clear_finished_tasks') {
        const active = snapshot.tasks.filter(
          (t) => t.status === 'running' || t.status === 'queued',
        );
        const removed = snapshot.tasks.length - active.length;
        snapshot = { ...snapshot, tasks: active };
        return removed;
      }
      return snapshot;
    });

    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');
    await waitFor(() => expect(eventHandler).not.toBeNull());

    // Emit an active download so we verify Clear all preserves active downloads
    act(() => {
      eventHandler?.({
        payload: {
          type: 'download_progress',
          taskId: 'task-live-1',
          workshopId: '990099',
          title: 'Active Campaign Omega',
          downloaded: 5 * 1024 * 1024,
          total: 10 * 1024 * 1024,
          percent: 50,
          speedBps: 1024 * 1024,
        },
      });
    });

    fireEvent.click(screen.getByRole('button', { name: 'Tasks' }));
    const sheet = within(await screen.findByRole('dialog', { name: 'Tasks' }));
    expect(sheet.getByText('Active Campaign Omega')).toBeTruthy();
    expect(sheet.getByText('Finished Campaign Alpha')).toBeTruthy();
    expect(sheet.getByText('Failed Weapon Beta')).toBeTruthy();
    expect(sheet.getByText('workshop-sync')).toBeTruthy();

    // Clear a single completed task
    const alphaRow = sheet.getByText('Finished Campaign Alpha').closest('.l4a-list-row') as HTMLElement;
    fireEvent.click(within(alphaRow).getByRole('button', { name: 'Clear task' }));

    await waitFor(() => {
      expect(invokeMock).toHaveBeenCalledWith('clear_task', { taskId: 'task-done-1' });
      expect(sheet.queryByText('Finished Campaign Alpha')).toBeNull();
    });
    expect(sheet.getByText('Failed Weapon Beta')).toBeTruthy();
    expect(sheet.getByText('workshop-sync')).toBeTruthy();
    expect(sheet.getByText('Active Campaign Omega')).toBeTruthy();

    // Clear all remaining finished tasks while keeping the active download intact
    fireEvent.click(sheet.getByRole('button', { name: 'Clear all' }));

    await waitFor(() => {
      expect(invokeMock).toHaveBeenCalledWith('clear_finished_tasks');
      expect(sheet.queryByText('Failed Weapon Beta')).toBeNull();
      expect(sheet.queryByText('workshop-sync')).toBeNull();
    });
    expect(sheet.queryByRole('button', { name: 'Clear all' })).toBeNull();
    expect(sheet.getByText('Active Campaign Omega')).toBeTruthy();
    expect(await screen.findByText('Cleared 2 tasks')).toBeTruthy();

    // Once active download completes (100%) and backend emits SnapshotUpdated, it moves to History and can be cleared
    snapshot = {
      ...snapshot,
      tasks: [
        {
          id: 'task-live-1',
          kind: 'download',
          status: 'completed',
          targetId: '990099',
          targetTitle: 'Active Campaign Omega',
          progressPercent: 100,
          message: 'Downloaded',
          createdAt: '2026-11-22T10:02:00Z',
          updatedAt: '2026-11-22T10:03:00Z',
        },
      ],
    };
    act(() => {
      eventHandler?.({
        payload: {
          type: 'download_progress',
          taskId: 'task-live-1',
          workshopId: '990099',
          title: 'Active Campaign Omega',
          downloaded: 10 * 1024 * 1024,
          total: 10 * 1024 * 1024,
          percent: 100,
        },
      });
      eventHandler?.({ payload: { type: 'snapshot_updated', externalChange: false } });
    });
    const omegaHistoryRow = (await sheet.findByText('Active Campaign Omega')).closest(
      '.l4a-list-row',
    ) as HTMLElement;
    fireEvent.click(within(omegaHistoryRow).getByRole('button', { name: 'Clear task' }));
    expect(await sheet.findByText('No tasks')).toBeTruthy();
  });

  it('supports clearing single and all finished tasks in browser preview mode', async () => {
    await expect(previewEngine.clearTask('   ')).rejects.toMatchObject({ code: 'invalid_input' });
    await previewEngine.syncWorkshop();
    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');

    fireEvent.click(screen.getByRole('button', { name: 'Tasks' }));
    const sheet = within(await screen.findByRole('dialog', { name: 'Tasks' }));

    const clearSingleButtons = sheet.getAllByRole('button', { name: 'Clear task' });
    expect(clearSingleButtons.length).toBe(2);

    fireEvent.click(clearSingleButtons[0]);
    await waitFor(() => {
      expect(sheet.getAllByRole('button', { name: 'Clear task' }).length).toBe(1);
    });

    fireEvent.click(sheet.getByRole('button', { name: 'Clear all' }));
    expect(await sheet.findByText('No tasks')).toBeTruthy();
    expect(await previewEngine.clearFinishedTasks()).toBe(0);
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

  it('pops a non-auto-dismissing Toast and lists missing dependencies in Tasks when downloading in L4A', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    const downloadedWids: string[] = [];
    let releaseParentDownload: (() => void) | null = null;
    let rejectCancelledDownload: ((err: unknown) => void) | null = null;

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_dashboard_snapshot') return snapshot;
      if (cmd === 'get_steam_capabilities') return { sdkAvailable: true };
      if (cmd === 'get_local_filter_status') return previewEngine.getLocalFilterStatus();
      if (cmd === 'search_workshop') {
        return {
          items: [
            {
              workshopId: '770001',
              fileType: 'item',
              status: 'active',
              title: 'Silent Hill: Otherside',
              description: 'Multi-part horror campaign.',
              tags: ['Campaigns'],
              previews: [],
              dependencies: [
                { workshopId: '770002', title: 'Silent Hill Textures', required: true },
                { workshopId: '770003', title: 'Silent Hill Audio', required: true },
                { workshopId: '770004', title: 'Silent Hill Models', required: true },
              ],
              collectionChildren: [],
              source: 'catalog_server',
              fetchedAt: '2026-12-05T00:00:00Z',
            },
            {
              workshopId: '779999',
              fileType: 'item',
              status: 'active',
              title: 'Aborted Campaign',
              description: 'Will be cancelled.',
              tags: ['Campaigns'],
              previews: [],
              dependencies: [{ workshopId: '779998', title: 'Aborted Assets', required: true }],
              collectionChildren: [],
              source: 'catalog_server',
              fetchedAt: '2026-12-05T00:00:00Z',
            },
          ],
          total: 2,
          page: 1,
          pageSize: 24,
          source: 'catalog_server',
        };
      }
      if (cmd === 'download_workshop_item') {
        const wid = String(args?.workshopId);
        downloadedWids.push(wid);
        if (wid === '770001') {
          eventHandler?.({
            payload: {
              type: 'download_progress',
              taskId: 'task-770001',
              workshopId: '770001',
              title: 'Silent Hill: Otherside',
              downloaded: 0,
              total: 10485760,
              percent: 0,
            },
          });
          eventHandler?.({
            payload: {
              type: 'missing_dependencies_detected',
              parentWorkshopId: '770001',
              parentTitle: 'Silent Hill: Otherside',
              dependencies: [
                { workshopId: '770002', title: 'Silent Hill Textures', required: true },
                { workshopId: '770003', title: 'Silent Hill Audio', required: true },
                { workshopId: '770004', title: 'Silent Hill Models', required: true },
              ],
            },
          });
          await new Promise<void>((resolve) => {
            releaseParentDownload = resolve;
          });
        } else if (wid === '779999') {
          eventHandler?.({
            payload: {
              type: 'missing_dependencies_detected',
              parentWorkshopId: '779999',
              parentTitle: 'Aborted Campaign',
              dependencies: [{ workshopId: '779998', title: 'Aborted Assets', required: true }],
            },
          });
          await new Promise<void>((_resolve, reject) => {
            rejectCancelledDownload = reject;
          });
        }
        return {
          ...snapshot.addons[0],
          id: `ws:${wid}`,
          workshopId: wid,
          title: (args?.titleHint as string | undefined) ?? `Addon ${wid}`,
        };
      }
      return snapshot;
    });

    render(<App />);
    await screen.findByText('Chernobyl: Chapter One');

    fireEvent.click(screen.getByRole('button', { name: 'Workshop' }));
    const card = (await screen.findByText('Silent Hill: Otherside')).closest('article')!;

    // Start downloading 770001 directly in L4A
    fireEvent.click(within(card).getByRole('button', { name: 'Download' }));

    // PersistentToast pops immediately while download is still in progress
    const alertToast = await screen.findByRole('alert');
    expect(alertToast.textContent).toContain(
      '3 missing dependencies for Silent Hill: Otherside',
    );

    // Finish parent download so transient Snackbar ("Downloaded · ...") also appears, then advance 10s
    vi.useFakeTimers();
    try {
      await act(async () => {
        releaseParentDownload?.();
        await Promise.resolve();
      });
      expect(screen.getByRole('status')).toBeTruthy();

      await act(async () => {
        vi.advanceTimersByTime(10_000);
      });
      await act(async () => {
        vi.advanceTimersByTime(300);
      });
      // Transient snackbar auto-dismisses after 4.5s (+200ms exit), whereas PersistentToast MUST NOT auto-dismiss!
      expect(screen.queryByRole('status')).toBeNull();
      expect(screen.getByRole('alert')).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }

    // Open Tasks via "Select in Tasks" action on the PersistentToast
    fireEvent.click(within(screen.getByRole('alert')).getByRole('button', { name: 'Select in Tasks' }));
    expect(screen.queryByRole('alert')).toBeNull();

    const tasksSheet = within(await screen.findByRole('dialog', { name: 'Tasks' }));
    expect(tasksSheet.getByText('Missing Dependencies')).toBeTruthy();
    expect(tasksSheet.getByText('Silent Hill Textures')).toBeTruthy();
    expect(tasksSheet.getByText('Silent Hill Audio')).toBeTruthy();
    expect(tasksSheet.getByText('Silent Hill Models')).toBeTruthy();
    const texturesRow = tasksSheet.getByText('Silent Hill Textures').closest('.l4a-list-row')!;
    expect(texturesRow.closest('.l4a-list')).toBeTruthy();
    expect(texturesRow.closest('.l4a-section-card')).toBeNull();

    // Uncheck two dependencies so only Silent Hill Textures remains selected -> click "Download selected (1)"
    fireEvent.click(tasksSheet.getByRole('checkbox', { name: 'Silent Hill Audio' }));
    fireEvent.click(tasksSheet.getByRole('checkbox', { name: 'Silent Hill Models' }));
    fireEvent.click(tasksSheet.getByRole('button', { name: 'Download selected (1)' }));

    await waitFor(() => {
      expect(downloadedWids).toContain('770002');
    });
    expect(downloadedWids).not.toContain('770003');
    expect(downloadedWids).not.toContain('770004');
    expect(tasksSheet.queryByText('Silent Hill Textures')).toBeNull();

    // Ignore single item 770003, then Download all remaining (770004)
    const audioRow = tasksSheet.getByText('Silent Hill Audio').closest('.l4a-list-row')!;
    fireEvent.click(within(audioRow as HTMLElement).getByRole('button', { name: 'Ignore item' }));
    expect(tasksSheet.queryByText('Silent Hill Audio')).toBeNull();

    fireEvent.click(tasksSheet.getByRole('button', { name: 'Download all (1)' }));
    await waitFor(() => {
      expect(downloadedWids).toContain('770004');
    });
    expect(tasksSheet.queryByText('Missing Dependencies')).toBeNull();

    // Also verify "Ignore" button on PersistentToast clears prompts directly
    act(() => {
      eventHandler?.({
        payload: {
          type: 'missing_dependencies_detected',
          parentWorkshopId: '880001',
          parentTitle: 'Another Campaign',
          dependencies: [{ workshopId: '880002', title: 'Optional Sound Pack', required: true }],
        },
      });
    });
    const secondToast = await screen.findByRole('alert');
    fireEvent.click(within(secondToast).getByRole('button', { name: 'Ignore' }));
    expect(screen.queryByRole('alert')).toBeNull();
    expect(tasksSheet.queryByText('Optional Sound Pack')).toBeNull();

    // Verify cancelling/failing a parent download removes its orphaned prompt & toast automatically
    fireEvent.keyDown(window, { key: 'Escape' });
    const abortedCard = screen.getByText('Aborted Campaign').closest('article')!;
    fireEvent.click(within(abortedCard).getByRole('button', { name: 'Download' }));
    expect(await screen.findByRole('alert')).toBeTruthy();

    await act(async () => {
      rejectCancelledDownload?.({ code: 'cancelled', message: 'Cancelled' });
    });
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('redacts sensitive parent and dependency titles in PersistentToast, Tasks, and Download all hints', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config = {
      ...snapshot.config,
      filter: {
        ...snapshot.config.filter,
        enabled: true,
        applyToWorkshop: true,
        applyToLibrary: true,
        flaggedAction: 'blur_card',
      },
    };
    const downloadArgs: Array<{ workshopId: string; titleHint?: string }> = [];

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_dashboard_snapshot') return snapshot;
      if (cmd === 'get_steam_capabilities') return { sdkAvailable: true };
      if (cmd === 'get_local_filter_status') return previewEngine.getLocalFilterStatus();
      if (cmd === 'evaluate_filter_items') {
        // Keep evaluation pending so unverified Workshop titles must fail-closed (redacted)
        return new Promise(() => {});
      }
      if (cmd === 'download_workshop_item') {
        downloadArgs.push({
          workshopId: String(args?.workshopId),
          titleHint: args?.titleHint as string | undefined,
        });
        return {
          ...snapshot.addons[0],
          id: `ws:${String(args?.workshopId)}`,
          workshopId: String(args?.workshopId),
          title: 'Safe Installed',
        };
      }
      return snapshot;
    });

    render(<App />);
    await screen.findByRole('button', { name: 'Tasks' });

    act(() => {
      eventHandler?.({
        payload: {
          type: 'missing_dependencies_detected',
          parentWorkshopId: '660001',
          parentTitle: 'Secret Sensitive Parent',
          dependencies: [{ workshopId: '660002', title: 'Secret Sensitive Dep', required: true }],
        },
      });
    });

    const alertToast = await screen.findByRole('alert');
    expect(alertToast.textContent).not.toContain('Secret Sensitive Parent');
    expect(alertToast.textContent).toContain('#660001');

    fireEvent.click(within(alertToast).getByRole('button', { name: 'Select in Tasks' }));
    const tasksSheet = within(await screen.findByRole('dialog', { name: 'Tasks' }));
    expect(tasksSheet.queryByText(/Secret Sensitive/)).toBeNull();
    expect(tasksSheet.getAllByText(/#660002/).length).toBeGreaterThan(0);

    fireEvent.click(tasksSheet.getByRole('button', { name: 'Download all (1)' }));
    await waitFor(() => {
      expect(downloadArgs).toEqual([{ workshopId: '660002', titleHint: undefined }]);
    });
  });

  it('defaults Hotplug master switch to off, launches unhooked with Gamepad icon, blocks disabling startup VPKs, and notifies on enable', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    let gameStatus: GameInstanceStatus = createDefaultGameInstanceStatus();

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_dashboard_snapshot') return structuredClone(snapshot);
      if (cmd === 'get_local_filter_status') return previewEngine.getLocalFilterStatus();
      if (cmd === 'get_game_instance_status') return structuredClone(gameStatus);
      if (cmd === 'launch_game') {
        gameStatus = {
          ...gameStatus,
          state: 'running_secured',
          phase: 'main_menu',
          pid: 24800,
        };
        eventHandler?.({ payload: { type: 'game_instance_status_changed', status: structuredClone(gameStatus) } });
        return structuredClone(gameStatus);
      }
      if (cmd === 'toggle_addons') {
        const addonIds = (args?.addonIds as string[]) ?? [];
        const enabled = Boolean(args?.enabled);
        if (addonIds.includes('ws:3011942811') && !enabled) {
          throw { code: 'conflict', message: 'game.errors.unhookedStartupVpkLocked' };
        }
        for (const id of addonIds) {
          const addon = snapshot.addons.find((a) => a.id === id);
          if (addon) addon.enabled = enabled;
        }
        return { items: addonIds.map((addonId) => ({ addonId, status: 'applied' })) };
      }
      return structuredClone(snapshot);
    });

    render(<App />);

    // TitleBar Launch button does not emphasize -insecure and retains Gamepad settings icon
    const launchBtn = await screen.findByRole('button', { name: 'Launch Game' });
    expect(screen.getByRole('button', { name: 'Game & Hotplug Settings' })).toBeTruthy();
    fireEvent.click(launchBtn);

    // Unhooked game displays unified "Game Running" pill + Gamepad icon
    expect(await screen.findByRole('button', { name: 'Game Running' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Game & Hotplug Settings' })).toBeTruthy();

    // Disabling a startup-enabled VPK (Yama Campaign Remastered) is blocked with localized error
    const yamaRow = await screen.findByText('Yama Campaign Remastered');
    const yamaCard = yamaRow.closest('[data-addon-card]') ?? yamaRow.closest('article') ?? yamaRow.parentElement!;
    const yamaSwitch = within(yamaCard as HTMLElement).getByRole('switch');
    fireEvent.click(yamaSwitch);

    expect(
      await screen.findByText(/Cannot disable or modify VPK addons that were already enabled when the game started/),
    ).toBeTruthy();

    // Enabling a previously disabled VPK (Tactical M4A1 SOPMOD) succeeds and displays unhooked notification
    const m4Row = await screen.findByText('Tactical M4A1 SOPMOD');
    const m4Card = m4Row.closest('[data-addon-card]') ?? m4Row.closest('article') ?? m4Row.parentElement!;
    const m4Switch = within(m4Card as HTMLElement).getByRole('switch');
    fireEvent.click(m4Switch);

    expect(
      await screen.findByText(/changes will take effect after restarting the game/i),
    ).toBeTruthy();
  });

  it('enforces 5-second before-use notice countdown with immediate Back when enabling Hotplug master switch', async () => {
    render(<App />);

    fireEvent.click(await screen.findByRole('button', { name: 'Game & Hotplug Settings' }));
    expect(await screen.findByText('Hotplug (Experimental)')).toBeTruthy();

    const masterSwitch = screen.getByRole('switch', { name: 'Enable Hotplug Master Switch' });
    expect(masterSwitch.getAttribute('aria-checked')).toBe('false');

    vi.useFakeTimers();
    try {
      fireEvent.click(masterSwitch);

      const dialog = screen.getByRole('dialog', { name: 'Before You Enable Hotplug' });
      const countdownBtn = within(dialog).getByRole('button', { name: 'Enable (5s)' });
      expect((countdownBtn as HTMLButtonElement).disabled).toBe(true);

      // Back button can be clicked immediately without waiting 5 seconds
      fireEvent.click(within(dialog).getByRole('button', { name: 'Back' }));
      expect(screen.queryByRole('dialog', { name: 'Before You Enable Hotplug' })).toBeNull();
      expect(masterSwitch.getAttribute('aria-checked')).toBe('false');

      // Open again and wait full 5 seconds
      fireEvent.click(masterSwitch);
      const reopened = screen.getByRole('dialog', { name: 'Before You Enable Hotplug' });
      expect(within(reopened).getByText(/DXVK/)).toBeTruthy();
      expect(within(reopened).getByText(/L4N, Skeeto/)).toBeTruthy();

      await act(async () => {
        vi.advanceTimersByTime(4000);
      });
      expect(
        (within(reopened).getByRole('button', { name: 'Enable (1s)' }) as HTMLButtonElement)
          .disabled,
      ).toBe(true);

      await act(async () => {
        vi.advanceTimersByTime(1000);
      });
      const enableBtn = within(reopened).getByRole('button', { name: 'Enable' });
      expect((enableBtn as HTMLButtonElement).disabled).toBe(false);
      fireEvent.click(enableBtn);
    } finally {
      vi.useRealTimers();
    }

    await waitFor(() => {
      expect(
        screen.getByRole('switch', { name: 'Enable Hotplug Master Switch' }).getAttribute('aria-checked'),
      ).toBe('true');
    });
    expect(await screen.findByText('Hotplug Runtime Status')).toBeTruthy();
  });

  it('switches Gamepad icon to Plug icon when eligible unhooked, attaches directly, displays Hotplug · Location, and preserves Hotplug toast over appliedCount', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.enableHotplug = true;
    snapshot.config.enableLiveHotplug = false;
    let gameStatus: GameInstanceStatus = {
      ...createDefaultGameInstanceStatus(),
      hookDllStaged: true,
    };

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_dashboard_snapshot') return structuredClone(snapshot);
      if (cmd === 'get_local_filter_status') return previewEngine.getLocalFilterStatus();
      if (cmd === 'get_game_instance_status') return structuredClone(gameStatus);
      if (cmd === 'launch_game') {
        gameStatus = {
          ...gameStatus,
          state: 'running_insecure_unattached',
          phase: 'main_menu',
          pid: 24800,
          insecureMode: true,
          hookAttached: false,
          canAttachHook: true,
        };
        eventHandler?.({ payload: { type: 'game_instance_status_changed', status: structuredClone(gameStatus) } });
        return structuredClone(gameStatus);
      }
      if (cmd === 'attach_game_hook') {
        gameStatus = {
          ...gameStatus,
          state: 'hook_ready',
          phase: 'main_menu',
          hookAttached: true,
          canAttachHook: false,
          mountedVpkCount: 6,
          hookProtocolVersion: 9,
        };
        eventHandler?.({ payload: { type: 'game_instance_status_changed', status: structuredClone(gameStatus) } });
        return structuredClone(gameStatus);
      }
      if (cmd === 'detach_game_hook') {
        gameStatus = {
          ...gameStatus,
          state: 'running_insecure_unattached',
          hookAttached: false,
          canAttachHook: true,
        };
        eventHandler?.({ payload: { type: 'game_instance_status_changed', status: structuredClone(gameStatus) } });
        return structuredClone(gameStatus);
      }
      if (cmd === 'toggle_addons') {
        const addonIds = (args?.addonIds as string[]) ?? [];
        for (const id of addonIds) {
          const addon = snapshot.addons.find((a) => a.id === id);
          if (addon) addon.enabled = Boolean(args?.enabled);
        }
        eventHandler?.({
          payload: {
            type: 'addon_hotplug_applied',
            report: {
              applied: true,
              phase: 'main_menu',
              deferredToMainMenu: false,
              mountedVpks: ['tactical_m4a1.vpk'],
              unmountedVpks: [],
              executedCommands: [],
              warnings: [],
            },
          },
        });
        return { items: addonIds.map((addonId) => ({ addonId, status: 'applied' })) };
      }
      return structuredClone(snapshot);
    });

    render(<App />);

    const launchBtn = await screen.findByRole('button', { name: 'Launch Game' });
    fireEvent.click(launchBtn);

    // Game meets Hook conditions (-insecure + enableHotplug) without auto-Hook:
    // TitleBar shows "Game Running" and replaces Gamepad icon with Plug icon ("Attach Hotplug")
    expect(await screen.findByRole('button', { name: 'Game Running' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Game & Hotplug Settings' })).toBeNull();
    const plugBtn = screen.getByRole('button', { name: 'Attach Hotplug' });
    fireEvent.click(plugBtn);

    // Now hooked: TitleBar displays "Hotplug · Main Menu" (and "Hotplug · 主菜单" in Chinese)
    const hotplugPill = await screen.findByRole('button', { name: /Hotplug · Main Menu/ });
    expect(hotplugPill.textContent).toContain('Hotplug');
    expect(hotplugPill.textContent).toContain('Main Menu');
    expect(screen.getByRole('button', { name: 'Game & Hotplug Settings' })).toBeTruthy();

    act(() => {
      setAppLanguage('zh');
    });
    const zhPill = await screen.findByRole('button', { name: /Hotplug · 主菜单/ });
    expect(zhPill.textContent).toContain('Hotplug');
    expect(zhPill.textContent).toContain('主菜单');
    act(() => {
      setAppLanguage('en');
    });

    // Enable live sync so toggling an addon triggers Hotplug sync; verify "1 applied" does NOT overwrite Hotplug toast!
    snapshot.config.enableLiveHotplug = true;
    await act(async () => {
      eventHandler?.({ payload: { type: 'snapshot_updated', externalChange: false } });
    });

    const m4Row = await screen.findByText('Tactical M4A1 SOPMOD');
    const m4Card = m4Row.closest('[data-addon-card]') ?? m4Row.closest('article') ?? m4Row.parentElement!;
    fireEvent.click(within(m4Card as HTMLElement).getByRole('switch'));

    expect(await screen.findByText(/Hotplug synced · \+1 \/ -0/)).toBeTruthy();
    expect(screen.queryByText('1 applied')).toBeNull();

    // Detaching turns trailing icon back into Plug icon for one-click re-attach
    fireEvent.click(screen.getByRole('button', { name: /Hotplug · Main Menu/ }));
    expect(await screen.findByText('Hotplug Runtime Status')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Detach Hotplug' }));
    expect(await screen.findByRole('button', { name: 'Game Running' })).toBeTruthy();
    const titlebarAttachBtns = screen.getAllByRole('button', { name: 'Attach Hotplug' });
    fireEvent.click(titlebarAttachBtns[0]);
    expect(await screen.findByRole('button', { name: /Hotplug · Main Menu/ })).toBeTruthy();
  });

  it('displays Game Running in TitleBar and -insecure requirement note in Settings when a non-insecure game instance is detected', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.enableHotplug = true;
    const securedStatus: GameInstanceStatus = {
      state: 'running_secured',
      phase: 'unknown',
      pid: 9988,
      exePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
      resolvedExePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
      hookDllStaged: true,
      insecureMode: false,
      canAttachHook: false,
      hookAttached: false,
      hookProtocolVersion: null,
      currentMap: null,
      mountedVpkCount: 0,
      mountedAddonVpks: [],
      pendingMainMenuSync: false,
      lastError: null,
    };

    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_game_instance_status') return securedStatus;
      return snapshot;
    });

    render(<App />);
    const runningPill = await screen.findByRole('button', {
      name: 'Game Running',
    });
    expect(screen.getByRole('button', { name: 'Game & Hotplug Settings' })).toBeTruthy();
    fireEvent.click(runningPill);

    expect(await screen.findByText('Hotplug Runtime Status')).toBeTruthy();
    expect(
      screen.getByText(/Hotplug requires a game instance launched with -insecure/),
    ).toBeTruthy();
  });

  it('surfaces server RestrictAddons / sv_pure status in TitleBar, Settings, and localized sync warnings', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.enableHotplug = true;
    const restrictedStatus: GameInstanceStatus = {
      state: 'hook_ready',
      phase: 'in_game',
      pid: 14550,
      exePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
      resolvedExePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
      hookDllStaged: true,
      insecureMode: true,
      canAttachHook: false,
      hookAttached: true,
      hookProtocolVersion: 4,
      currentMap: 'c1m1_hotel',
      currentGameMode: 'versus',
      svPureLevel: 2,
      serverVanillaMode: true,
      addonsRestrictedByServer: true,
      mountedVpkCount: 0,
      mountedAddonVpks: [],
      pendingMainMenuSync: true,
      lastError: null,
    };

    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_game_instance_status') return restrictedStatus;
      if (cmd === 'sync_game_hotplug') {
        return {
          applied: false,
          phase: 'in_game',
          unmountedVpks: [],
          mountedVpks: [],
          executedCommands: [],
          deferredToMainMenu: true,
          warnings: ['i18n:game.warnings.serverRestrictedBoth:{"level":2}'],
        };
      }
      return snapshot;
    });

    render(<App />);
    const restrictedPill = await screen.findByRole('button', {
      name: /Addons Restricted/,
    });
    expect(restrictedPill.textContent).toContain('Hotplug');
    expect(restrictedPill.textContent).toContain('c1m1_hotel');
    expect(restrictedPill.getAttribute('data-tone')).toBe('warning');
    fireEvent.click(restrictedPill);

    expect(await screen.findByText('Hotplug Runtime Status')).toBeTruthy();
    expect(screen.getByText('In-Game (c1m1_hotel · versus)')).toBeTruthy();
    expect(screen.getByText('sv_pure 2')).toBeTruthy();
    expect(screen.getByText('Mode Addons Restricted')).toBeTruthy();
    expect(
      screen.getByText(/The current server restricts third-party addons \(versus RestrictAddons \+ sv_pure 2/),
    ).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Force Reload / Sync In-Game' }));
    expect(
      (
        await screen.findAllByText(
          /Server restricts third-party addons \(mode restriction \+ sv_pure 2\); disk changes will sync at the Main Menu\./,
        )
      ).length,
    ).toBeGreaterThanOrEqual(2);
  });

  it('keeps zh and en localization key trees strictly synchronized', () => {
    function collectKeys(obj: Record<string, unknown>, prefix = ''): string[] {
      const keys: string[] = [];
      for (const [k, v] of Object.entries(obj)) {
        const next = prefix ? `${prefix}.${k}` : k;
        if (v && typeof v === 'object' && !Array.isArray(v)) {
          keys.push(...collectKeys(v as Record<string, unknown>, next));
        } else {
          keys.push(next);
        }
      }
      return keys.sort();
    }

    expect(collectKeys(zh)).toEqual(collectKeys(en));
  });

  it('shows Loading Map in TitleBar during map transitions and translates backend i18n error keys in TaskCenterSheet', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.tasks = [
      {
        id: 'failed-update-1',
        kind: 'download',
        status: 'failed',
        targetId: '2814104912',
        targetTitle: 'Chernobyl: Chapter One',
        progressPercent: 0,
        error: 'game.errors.unhookedStartupVpkLocked',
        createdAt: '2026-12-07T00:00:00Z',
        updatedAt: '2026-12-07T00:00:05Z',
      },
    ];
    const loadingMapStatus: GameInstanceStatus = {
      state: 'hook_ready',
      phase: 'loading_map',
      pid: 14550,
      exePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
      resolvedExePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
      hookDllStaged: true,
      insecureMode: true,
      canAttachHook: false,
      hookAttached: true,
      hookProtocolVersion: 4,
      currentMap: 'c1m1_hotel',
      mountedVpkCount: 2,
      mountedAddonVpks: ['yama.vpk', 'chernobyl.vpk'],
      pendingMainMenuSync: false,
      lastError: null,
    };

    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_game_instance_status') return loadingMapStatus;
      return snapshot;
    });

    render(<App />);
    const loadingPill = await screen.findByRole('button', {
      name: 'Hotplug · Loading Map',
    });
    expect(loadingPill.textContent).toContain('Loading Map');
    expect(loadingPill.textContent).not.toContain('c1m1_hotel');

    fireEvent.click(screen.getByRole('button', { name: /Tasks/ }));
    const tasksDialog = await screen.findByRole('dialog', { name: 'Tasks' });
    expect(
      within(tasksDialog).getByText(
        /Cannot disable or modify VPK addons that were already enabled when the game started/,
      ),
    ).toBeTruthy();
    expect(within(tasksDialog).queryByText('game.errors.unhookedStartupVpkLocked')).toBeNull();
  });

  it('prevents collapsed campaign bundle search from leaking a redacted member bundle.name while still matching map IDs', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.collapseCampaignBundles = true;
    const nowIso = '2026-11-25T00:00:00Z';
    // Redact text on member addons[0] ("Chernobyl: Chapter One"), leaving sibling addons[1] ("Chernobyl Assets Pack") clean
    snapshot.filterExclusions = [
      {
        addonId: 'ws:2814104912',
        displayLevel: 'hide_text',
        bindFingerprint: true,
        boundFingerprint: snapshot.addons[0].contentHash,
        currentFingerprint: snapshot.addons[0].contentHash,
        fingerprintValid: true,
        createdAt: nowIso,
        updatedAt: nowIso,
      },
    ];
    invokeMock.mockResolvedValue(snapshot);

    render(<App />);
    // Collapsed bundle card uses redacted fallback label instead of raw bundle.name
    await screen.findByText('Sensitive title hidden · #2814104912');
    expect(screen.queryByText('Chernobyl: Chapter One')).toBeNull();

    const searchInput = screen.getByPlaceholderText('Title, author, ID, map ID, filename');
    // Searching the redacted part ("Chapter One") must NOT match via raw bundle.name
    fireEvent.change(searchInput, { target: { value: 'Chapter One' } });
    expect(screen.queryByText('Sensitive title hidden · #2814104912')).toBeNull();

    // Searching by map code ("l4d2_chernobyl_01") still finds the collapsed bundle card
    fireEvent.change(searchInput, { target: { value: 'l4d2_chernobyl_01' } });
    expect(screen.getByText('Sensitive title hidden · #2814104912')).toBeTruthy();
  });

  it.each([false, true])('shows safe Hotplug controls for an installation mismatch with hookAttached=%s', async (hookAttached) => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.enableHotplug = true;

    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_game_instance_status') {
        return {
          state: 'error',
          pid: 15550,
          exePath: 'D:/Games/Left 4 Dead 2/left4dead2.exe',
          resolvedExePath: 'C:/Steam/Left 4 Dead 2/left4dead2.exe',
          hookDllStaged: true,
          insecureMode: true,
          canAttachHook: false,
          hookAttached,
          lastError: 'game.errors.gameInstallMismatch',
        };
      }
      return snapshot;
    });

    render(<App />);
    fireEvent.click(await screen.findByRole('button', { name: 'Game & Hotplug Settings' }));
    expect(
      await screen.findByText(
        'Could not verify that the running game matches the configured installation.',
      ),
    ).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Attach Hotplug' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Force Reload / Sync In-Game' })).toBeNull();
    if (hookAttached) {
      fireEvent.click(screen.getByRole('button', { name: 'Detach Hotplug' }));
      expect(invokeMock).toHaveBeenCalledWith('detach_game_hook');
    } else {
      expect(screen.queryByRole('button', { name: 'Detach Hotplug' })).toBeNull();
    }
  });

  it('shows deferred activation when a mismatched hook is still loaded', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.enableHotplug = true;
    const addon = {
      ...snapshot.addons.find((entry) => entry.primaryDir === 'loading')!,
      id: 'hash:deferred-skin',
      title: 'Deferred test skin',
      addonTitle: 'Deferred test skin',
      enabled: false,
      workshopId: undefined,
      workshopTitle: undefined,
    };
    snapshot.addons = [addon];
    snapshot.bundles = [];

    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_game_instance_status') {
        return {
          state: 'error',
          pid: 15550,
          hookDllStaged: true,
          insecureMode: true,
          canAttachHook: false,
          hookAttached: true,
          lastError: 'game.errors.gameInstallMismatch',
        };
      }
      if (cmd === 'toggle_addons') {
        return { items: [{ addonId: addon.id, status: 'applied' }] };
      }
      return snapshot;
    });

    render(<App />);
    const toggle = await screen.findByRole('switch', { name: addon.title });
    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith('get_game_instance_status'));
    fireEvent.click(toggle);
    expect(await screen.findByText(/changes will take effect after restarting the game/i)).toBeTruthy();
  });

  it('flushes unsaved game settings draft before attaching Hotplug from SettingsView', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.enableHotplug = true;
    snapshot.config.enableLiveHotplug = false;

    const unattachedStatus: GameInstanceStatus = {
      state: 'running_insecure_unattached',
      phase: 'unknown',
      pid: 15550,
      exePath: 'C:/Custom/Left 4 Dead 2/left4dead2.exe',
      resolvedExePath: 'C:/Custom/Left 4 Dead 2/left4dead2.exe',
      hookDllStaged: true,
      insecureMode: true,
      canAttachHook: true,
      hookAttached: false,
      hookProtocolVersion: null,
      currentMap: null,
      mountedVpkCount: 0,
      mountedAddonVpks: [],
      pendingMainMenuSync: false,
      lastError: null,
    };

    const callOrder: string[] = [];
    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_game_instance_status') return unattachedStatus;
      if (cmd === 'save_config') {
        callOrder.push('save_config');
        const nextConfig = args?.config as typeof snapshot.config;
        snapshot.config = nextConfig;
        return nextConfig;
      }
      if (cmd === 'attach_game_hook') {
        callOrder.push('attach_game_hook');
        return {
          ...unattachedStatus,
          state: 'hook_ready',
          phase: 'main_menu',
          canAttachHook: false,
          hookAttached: true,
          hookProtocolVersion: 4,
        };
      }
      return snapshot;
    });

    render(<App />);
    fireEvent.click(await screen.findByRole('button', { name: 'Game Running' }));
    expect(await screen.findByText('Hotplug Runtime Status')).toBeTruthy();

    const exeInput = screen.getByLabelText(
      'Game Executable Path (left4dead2.exe, Optional Override)',
    );
    fireEvent.change(exeInput, {
      target: { value: 'D:/Games/Left 4 Dead 2/left4dead2.exe' },
    });

    // Click the in-card Attach Hotplug button without manually clicking Save first
    const attachButtons = screen.getAllByRole('button', { name: 'Attach Hotplug' });
    fireEvent.click(attachButtons[attachButtons.length - 1]);

    await waitFor(() => {
      expect(callOrder).toEqual(['save_config', 'attach_game_hook']);
    });
    expect(snapshot.config.gameExePath).toBe('D:/Games/Left 4 Dead 2/left4dead2.exe');
  });

  it('automatically updates TitleBar Hotplug status across startup race and live backend events without button clicks', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.enableHotplug = true;
    snapshot.config.enableLiveHotplug = true;

    const stoppedStatus: GameInstanceStatus = {
      state: 'stopped',
      phase: 'unknown',
      pid: null,
      exePath: null,
      resolvedExePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
      hookDllStaged: true,
      insecureMode: false,
      canAttachHook: false,
      hookAttached: false,
      hookProtocolVersion: null,
      currentMap: null,
      mountedVpkCount: 0,
      mountedAddonVpks: [],
      pendingMainMenuSync: false,
      lastError: null,
    };
    const waitingEngineStatus: GameInstanceStatus = {
      ...stoppedStatus,
      state: 'waiting_for_engine',
      pid: 16550,
      exePath: stoppedStatus.resolvedExePath,
      insecureMode: true,
    };

    let statusCallCount = 0;
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_game_instance_status') {
        statusCallCount += 1;
        // Simulate status changing between initial mount probe (#1) and event-listener-ready probe (#2)
        return statusCallCount === 1 ? stoppedStatus : waitingEngineStatus;
      }
      return snapshot;
    });

    render(<App />);

    // Without clicking any button, post-subscription sync picks up Waiting for Engine
    expect(await screen.findByRole('button', { name: /Waiting for Engine/ })).toBeTruthy();

    // Live monitor event transitions to HookReady at Main Menu
    act(() => {
      eventHandler?.({
        payload: {
          type: 'game_instance_status_changed',
          status: {
            ...waitingEngineStatus,
            state: 'hook_ready',
            phase: 'main_menu',
            hookAttached: true,
            hookProtocolVersion: 4,
            mountedVpkCount: 3,
            mountedAddonVpks: ['a.vpk', 'b.vpk', 'c.vpk'],
          },
        },
      });
    });
    expect(await screen.findByRole('button', { name: /Hotplug · Main Menu/ })).toBeTruthy();

    // Live monitor event transitions to In-Game map
    act(() => {
      eventHandler?.({
        payload: {
          type: 'game_instance_status_changed',
          status: {
            ...waitingEngineStatus,
            state: 'hook_ready',
            phase: 'in_game',
            hookAttached: true,
            hookProtocolVersion: 4,
            currentMap: 'c5m1_waterfront',
            mountedVpkCount: 3,
            mountedAddonVpks: ['a.vpk', 'b.vpk', 'c.vpk'],
          },
        },
      });
    });
    expect(await screen.findByRole('button', { name: /Hotplug · c5m1_waterfront/ })).toBeTruthy();

    // Live monitor event transitions back to Launch Game on exit
    act(() => {
      eventHandler?.({
        payload: {
          type: 'game_instance_status_changed',
          status: stoppedStatus,
        },
      });
    });
    expect(await screen.findByRole('button', { name: 'Launch Game' })).toBeTruthy();
  });

  it('flushes unsaved game draft from TitleBar Attach button and allows TitleBar Launch while SettingsView has no dirty game draft during scan', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.enableHotplug = true;
    snapshot.config.enableLiveHotplug = false;

    let currentStatus: GameInstanceStatus = {
      state: 'stopped',
      phase: 'unknown',
      pid: null,
      exePath: null,
      resolvedExePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
      hookDllStaged: true,
      insecureMode: false,
      canAttachHook: false,
      hookAttached: false,
      hookProtocolVersion: null,
      currentMap: null,
      mountedVpkCount: 0,
      mountedAddonVpks: [],
      pendingMainMenuSync: false,
      lastError: null,
    };

    let releaseScan: (() => void) | null = null;
    const callOrder: string[] = [];

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_game_instance_status') return currentStatus;
      if (cmd === 'scan_workspace') {
        if (releaseScan) {
          await new Promise<void>((resolve) => {
            releaseScan = resolve;
          });
        }
        return snapshot;
      }
      if (cmd === 'launch_game') {
        callOrder.push('launch_game');
        currentStatus = {
          ...currentStatus,
          state: 'running_insecure_unattached',
          pid: 17770,
          exePath: currentStatus.resolvedExePath,
          insecureMode: true,
          canAttachHook: true,
        };
        return currentStatus;
      }
      if (cmd === 'save_config') {
        callOrder.push('save_config');
        const nextConfig = args?.config as typeof snapshot.config;
        snapshot.config = nextConfig;
        return nextConfig;
      }
      if (cmd === 'attach_game_hook') {
        callOrder.push('attach_game_hook');
        currentStatus = {
          ...currentStatus,
          state: 'hook_ready',
          phase: 'main_menu',
          canAttachHook: false,
          hookAttached: true,
          hookProtocolVersion: 4,
        };
        return currentStatus;
      }
      return snapshot;
    });

    render(<App />);

    // 1. Trigger a background scan from Library so `busy === true`, then open Settings -> Game & Hotplug
    //    with zero unsaved draft: clicking TitleBar "Launch Game" must NOT be blocked by flushGameDraft!
    const scanButton = await screen.findByRole('button', { name: 'Scan' });
    releaseScan = () => {};
    fireEvent.click(scanButton);

    fireEvent.click(screen.getByRole('button', { name: 'Game & Hotplug Settings' }));
    expect(await screen.findByText('Hotplug Runtime Status')).toBeTruthy();

    const titlebarLaunchBtns = screen.getAllByRole('button', { name: 'Launch Game' });
    fireEvent.click(titlebarLaunchBtns[0]);

    await waitFor(() => {
      expect(callOrder).toEqual(['launch_game']);
    });

    await act(async () => {
      releaseScan?.();
    });

    // 2. Edit game executable path without saving, then click the TitleBar Plug ("Attach Hotplug") button:
    //    must flush `save_config` BEFORE `attach_game_hook`!
    const exeInput = screen.getByLabelText(
      'Game Executable Path (left4dead2.exe, Optional Override)',
    );
    fireEvent.change(exeInput, {
      target: { value: 'E:/Games/Left 4 Dead 2/left4dead2.exe' },
    });

    const titlebarAttachBtns = screen.getAllByRole('button', { name: 'Attach Hotplug' });
    fireEvent.click(titlebarAttachBtns[0]);

    await waitFor(() => {
      expect(callOrder).toEqual(['launch_game', 'save_config', 'attach_game_hook']);
    });
    expect(snapshot.config.gameExePath).toBe('E:/Games/Left 4 Dead 2/left4dead2.exe');
  });

  it('prevents synchronous double-clicks on Launch button via gameBusyRef guard', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    const stoppedStatus: GameInstanceStatus = {
      state: 'stopped',
      phase: 'unknown',
      pid: null,
      exePath: null,
      resolvedExePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
      hookDllStaged: true,
      insecureMode: false,
      canAttachHook: false,
      hookAttached: false,
      hookProtocolVersion: null,
      currentMap: null,
      mountedVpkCount: 0,
      mountedAddonVpks: [],
      pendingMainMenuSync: false,
      lastError: null,
    };

    let launchCalls = 0;
    let resolveLaunch: ((status: GameInstanceStatus) => void) | null = null;
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_game_instance_status') return stoppedStatus;
      if (cmd === 'launch_game') {
        launchCalls += 1;
        return new Promise<GameInstanceStatus>((resolve) => {
          resolveLaunch = resolve;
        });
      }
      return snapshot;
    });

    render(<App />);
    const launchBtn = await screen.findByRole('button', { name: 'Launch Game' });
    fireEvent.click(launchBtn);
    fireEvent.click(launchBtn);
    expect(launchCalls).toBe(1);

    await act(async () => {
      resolveLaunch?.({ ...stoppedStatus, state: 'launching' });
    });
  });

  it('surfaces error/elevation states, hides attach fallback when hook DLL missing, shows all warnings, and normalizes gameExePath dirty check', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    snapshot.config.enableHotplug = true;
    snapshot.config.enableLiveHotplug = true;
    snapshot.config.gameExePath = undefined;

    let currentStatus: GameInstanceStatus = {
      state: 'error',
      phase: 'unknown',
      pid: 18880,
      exePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
      resolvedExePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
      hookDllStaged: false,
      insecureMode: true,
      canAttachHook: false,
      hookAttached: false,
      hookProtocolVersion: null,
      currentMap: null,
      mountedVpkCount: 0,
      mountedAddonVpks: [],
      pendingMainMenuSync: false,
      lastError: null,
    };

    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_game_instance_status') return currentStatus;
      if (cmd === 'sync_game_hotplug') {
        return {
          applied: true,
          phase: 'in_game',
          unmountedVpks: [],
          mountedVpks: ['C:/addons/skin.vpk'],
          executedCommands: [],
          deferredToMainMenu: true,
          warnings: ['i18n:game.warnings.mapsDeferred', 'i18n:game.warnings.nonAcpPathSkipped'],
        };
      }
      return snapshot;
    });

    render(<App />);

    // 1. `state === 'error'` with `lastError === null` renders an explicit Error pill in TitleBar.
    const errorPill = await screen.findByRole('button', { name: 'Hotplug Error' });
    expect(errorPill.getAttribute('data-tone')).toBe('error');
    fireEvent.click(errorPill);
    expect(await screen.findByText('Hotplug Runtime Status')).toBeTruthy();

    // 2. Typing and clearing `gameExePath` back to empty/null when config had `undefined` clears the Save bar (`dirty === false`).
    const exeInput = screen.getByLabelText(
      'Game Executable Path (left4dead2.exe, Optional Override)',
    );
    fireEvent.change(exeInput, { target: { value: 'D:/L4D2/left4dead2.exe' } });
    expect(
      screen.getByRole('region', { name: 'Unsaved changes' }).getAttribute('data-state'),
    ).toBe('open');
    fireEvent.change(exeInput, { target: { value: '' } });
    await waitFor(() => {
      expect(screen.queryByRole('region', { name: 'Unsaved changes' })).toBeNull();
    });

    // 3. Running `-insecure` unattached with `hookDllStaged: false` must NOT show Attach Hotplug fallback button.
    currentStatus = {
      ...currentStatus,
      state: 'running_insecure_unattached',
      hookDllStaged: false,
      canAttachHook: false,
    };
    fireEvent.click(screen.getByRole('button', { name: 'Refresh Status' }));
    await waitFor(() => {
      expect(screen.getByText('Hook DLL Missing')).toBeTruthy();
    });
    expect(screen.queryByRole('button', { name: 'Attach Hotplug' })).toBeNull();

    // 4. `hook_ready` + manual sync with multiple warnings displays ALL warnings in snackbar AND settings panel.
    currentStatus = {
      ...currentStatus,
      state: 'hook_ready',
      phase: 'in_game',
      currentMap: 'c2m1_highway',
      hookDllStaged: true,
      hookAttached: true,
    };
    fireEvent.click(screen.getByRole('button', { name: 'Refresh Status' }));
    const forceSyncBtn = await screen.findByRole('button', { name: 'Force Reload / Sync In-Game' });
    fireEvent.click(forceSyncBtn);
    expect(
      await screen.findByText(
        /Match in progress: map-bearing addons will complete full search-path sync upon returning to the Main Menu\..*8\.3 short path/,
      ),
    ).toBeTruthy();
    expect(screen.getAllByText(/8\.3 short path/).length).toBeGreaterThanOrEqual(2);

    // 5. `elevation_required` renders explicit Elevation Required warning pill in TitleBar.
    currentStatus = {
      ...currentStatus,
      state: 'elevation_required',
      hookAttached: false,
    };
    fireEvent.click(screen.getByRole('button', { name: 'Refresh Status' }));
    const elevPill = await screen.findByRole('button', { name: 'Elevation Required' });
    expect(elevPill.getAttribute('data-tone')).toBe('warning');
  });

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
        eventHandler?.({
          payload: {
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

  it('redacts contentTags on hidden cards and keeps revealed hidden card tags searchable and filterable', async () => {
    setTauriMode(true);
    const snapshot = await previewEngine.getDashboardSnapshot();
    const target = snapshot.addons.find((a) => a.title === 'Tactical M4A1 SOPMOD')!;
    snapshot.config.filter = {
      ...snapshot.config.filter,
      enabled: true,
      applyToLibrary: true,
      flaggedAction: 'hide_card',
      subdivideModalities: true,
    };
    const policySignature = computeFilterPolicySignature(snapshot.config.filter);
    snapshot.filterPolicySignature = policySignature;
    const evaluatedAt = new Date().toISOString();

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'evaluate_filter_items') {
        const targets = (args?.targets as FilterEvaluationTarget[]) ?? [];
        return {
          policySignature,
          cacheGeneration: 0,
          items: targets.map(({ targetKey, revisionHint }) => {
            const flagged = targetKey === `addon:${target.id}`;
            const score = flagged ? 0.94 : 0.01;
            return {
              targetKey,
              status: 'completed' as const,
              complete: true,
              verdict: {
                targetKey,
                revisionHint,
                flagged,
                decisionSource: flagged ? ('model_direct_flag' as const) : ('model_safe' as const),
                evaluatedScore: score,
                probabilities: { prob: score, goreProb: 0.01, nsfwProb: flagged ? 0.94 : 0.005 },
                textSensitive: false,
                titleSensitive: false,
                descriptionSensitive: false,
                imageSensitive: flagged,
                sensitiveImageIndices: flagged ? [0] : [],
                evaluatedImageIndices: flagged ? [0] : [],
                complete: true,
                evaluatedAt,
              },
            };
          }),
        };
      }
      if (cmd === 'get_game_instance_status') return createDefaultGameInstanceStatus();
      return structuredClone(snapshot);
    });

    render(<App />);
    const workspace = within(screen.getByRole('main'));
    expect(await workspace.findByText('Local Custom Soundboard')).toBeTruthy();

    await waitFor(() => expect(workspace.queryByText('Tactical M4A1 SOPMOD')).toBeNull());
    fireEvent.click(workspace.getByRole('combobox', { name: 'Content' }));
    const listbox = await screen.findByRole('listbox');
    expect(within(listbox).queryByText('Pump Shotgun')).toBeNull();
    expect(within(listbox).queryByText('Silenced SMG')).toBeNull();
    expect(within(listbox).getByText('Rochelle')).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape' });

    // Searching by the hidden addon's tag alias must NOT match it or leak via filteredOutCount
    const searchInput = workspace.getByPlaceholderText('Title, author, ID, map ID, filename');
    fireEvent.change(searchInput, { target: { value: '木喷' } });
    expect(workspace.queryByText('Tactical M4A1 SOPMOD')).toBeNull();
    expect(workspace.queryByText(/filtered/i)).toBeNull();
    fireEvent.change(searchInput, { target: { value: '' } });

    // Show filtered cards and reveal the blurred card: its tags become searchable and clickable without hiding it
    fireEvent.click(await workspace.findByRole('button', { name: /1 filtered/i }));
    fireEvent.click(await workspace.findByRole('button', { name: /click to show text/i }));
    expect(await workspace.findByText('Tactical M4A1 SOPMOD')).toBeTruthy();

    fireEvent.change(searchInput, { target: { value: '木喷' } });
    expect(workspace.getByText('Tactical M4A1 SOPMOD')).toBeTruthy();
    fireEvent.change(searchInput, { target: { value: '' } });

    fireEvent.click(workspace.getByRole('button', { name: 'Filter by tag: Pump Shotgun' }));
    expect(workspace.getByText('Tactical M4A1 SOPMOD')).toBeTruthy();
    expect(workspace.queryByText('Local Custom Soundboard')).toBeNull();

    // Detail sheet renders tags read-only when the addon is hidden in default Library browse
    fireEvent.click(workspace.getByRole('button', { name: 'Tactical M4A1 SOPMOD' }));
    const detailSheet = await screen.findByRole('dialog', { name: 'Tactical M4A1 SOPMOD' });
    expect(within(detailSheet).getByText('Pump Shotgun')).toBeTruthy();
    expect(
      within(detailSheet).queryByRole('button', { name: 'Filter by tag: Pump Shotgun' }),
    ).toBeNull();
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
