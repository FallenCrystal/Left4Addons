import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { setAppLanguage } from './i18n';
import { createDefaultGameInstanceStatus, type GameInstanceStatus } from './api/ipc';
import { previewEngine } from './api/previewStore';
import { App } from './App';
import { emitCoreEvent, invokeMock, setTauriMode, setupAppTestHooks } from './test/appHarness';

vi.mock('@tauri-apps/api/core', async () => (await import('./test/appHarness')).tauriCoreMock);
vi.mock('@tauri-apps/api/window', async () => (await import('./test/appHarness')).tauriWindowMock);
vi.mock('@tauri-apps/api/event', async () => (await import('./test/appHarness')).tauriEventMock);

describe('Left4Addons v2 — Game instance & hotplug flows', () => {
  setupAppTestHooks();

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
        emitCoreEvent({ type: 'game_instance_status_changed', status: structuredClone(gameStatus) });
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
        emitCoreEvent({ type: 'game_instance_status_changed', status: structuredClone(gameStatus) });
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
        emitCoreEvent({ type: 'game_instance_status_changed', status: structuredClone(gameStatus) });
        return structuredClone(gameStatus);
      }
      if (cmd === 'detach_game_hook') {
        gameStatus = {
          ...gameStatus,
          state: 'running_insecure_unattached',
          hookAttached: false,
          canAttachHook: true,
        };
        emitCoreEvent({ type: 'game_instance_status_changed', status: structuredClone(gameStatus) });
        return structuredClone(gameStatus);
      }
      if (cmd === 'toggle_addons') {
        const addonIds = (args?.addonIds as string[]) ?? [];
        for (const id of addonIds) {
          const addon = snapshot.addons.find((a) => a.id === id);
          if (addon) addon.enabled = Boolean(args?.enabled);
        }
        emitCoreEvent({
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
      emitCoreEvent({ type: 'snapshot_updated', externalChange: false });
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
      emitCoreEvent({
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
        });
    });
    expect(await screen.findByRole('button', { name: /Hotplug · Main Menu/ })).toBeTruthy();

    // Live monitor event transitions to In-Game map
    act(() => {
      emitCoreEvent({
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
        });
    });
    expect(await screen.findByRole('button', { name: /Hotplug · c5m1_waterfront/ })).toBeTruthy();

    // Live monitor event transitions back to Launch Game on exit
    act(() => {
      emitCoreEvent({
          type: 'game_instance_status_changed',
          status: stoppedStatus,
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
});
