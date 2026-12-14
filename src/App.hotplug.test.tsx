import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { setAppLanguage } from './i18n';
import { type GameInstanceStatus } from './api/ipc';
import { App } from './App';
import {
  createGameStatus,
  emitAct,
  emitCoreEvent,
  invokeMock,
  mockInvokeMap,
  setupAppTestHooks,
  setupTauriSnapshot,
} from './test/appHarness';

vi.mock('@tauri-apps/api/core', async () => (await import('./test/appHarness')).tauriCoreMock);
vi.mock('@tauri-apps/api/window', async () => (await import('./test/appHarness')).tauriWindowMock);
vi.mock('@tauri-apps/api/event', async () => (await import('./test/appHarness')).tauriEventMock);

function switchByAddonTitle(title: string) {
  const row = screen.getByText(title);
  const card = row.closest('[data-addon-card]') ?? row.closest('article') ?? row.parentElement!;
  return within(card as HTMLElement).getByRole('switch');
}

describe('Left4Addons v2 — Game instance & hotplug flows', () => {
  setupAppTestHooks();

  it('defaults Hotplug master switch to off, launches unhooked with Gamepad icon, blocks disabling startup VPKs, and notifies on enable', async () => {
    const snapshot = await setupTauriSnapshot();
    let gameStatus = createGameStatus();

    mockInvokeMap(snapshot, {
      get_game_instance_status: () => structuredClone(gameStatus),
      launch_game: () => {
        gameStatus = { ...gameStatus, state: 'running_secured', phase: 'main_menu', pid: 24800 };
        emitCoreEvent({ type: 'game_instance_status_changed', status: structuredClone(gameStatus) });
        return structuredClone(gameStatus);
      },
      toggle_addons: (args) => {
        const addonIds = (args.addonIds as string[]) ?? [];
        const enabled = Boolean(args.enabled);
        if (addonIds.includes('ws:3011942811') && !enabled) {
          throw { code: 'conflict', message: 'game.errors.unhookedStartupVpkLocked' };
        }
        for (const id of addonIds) {
          const addon = snapshot.addons.find((a) => a.id === id);
          if (addon) addon.enabled = enabled;
        }
        return { items: addonIds.map((addonId) => ({ addonId, status: 'applied' })) };
      },
    });

    render(<App />);

    const launchBtn = await screen.findByRole('button', { name: 'Launch Game' });
    expect(screen.getByRole('button', { name: 'Game & Hotplug Settings' })).toBeTruthy();
    fireEvent.click(launchBtn);

    expect(await screen.findByRole('button', { name: 'Game Running' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Game & Hotplug Settings' })).toBeTruthy();

    await screen.findByText('Yama Campaign Remastered');
    fireEvent.click(switchByAddonTitle('Yama Campaign Remastered'));
    expect(await screen.findByText(/Cannot disable or modify VPK addons that were already enabled when the game started/)).toBeTruthy();

    await screen.findByText('Tactical M4A1 SOPMOD');
    fireEvent.click(switchByAddonTitle('Tactical M4A1 SOPMOD'));
    expect(await screen.findByText(/changes will take effect after restarting the game/i)).toBeTruthy();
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
      expect((within(dialog).getByRole('button', { name: 'Enable (5s)' }) as HTMLButtonElement).disabled).toBe(true);

      fireEvent.click(within(dialog).getByRole('button', { name: 'Back' }));
      expect(screen.queryByRole('dialog', { name: 'Before You Enable Hotplug' })).toBeNull();
      expect(masterSwitch.getAttribute('aria-checked')).toBe('false');

      fireEvent.click(masterSwitch);
      const reopened = screen.getByRole('dialog', { name: 'Before You Enable Hotplug' });
      expect(within(reopened).getByText(/DXVK/)).toBeTruthy();
      expect(within(reopened).getByText(/L4N, Skeeto/)).toBeTruthy();

      await act(async () => vi.advanceTimersByTime(4000));
      expect((within(reopened).getByRole('button', { name: 'Enable (1s)' }) as HTMLButtonElement).disabled).toBe(true);

      await act(async () => vi.advanceTimersByTime(1000));
      const enableBtn = within(reopened).getByRole('button', { name: 'Enable' });
      expect((enableBtn as HTMLButtonElement).disabled).toBe(false);
      fireEvent.click(enableBtn);
    } finally {
      vi.useRealTimers();
    }

    await waitFor(() => expect(screen.getByRole('switch', { name: 'Enable Hotplug Master Switch' }).getAttribute('aria-checked')).toBe('true'));
    expect(await screen.findByText('Hotplug Runtime Status')).toBeTruthy();
  });

  it('switches Gamepad icon to Plug icon when eligible unhooked, attaches directly, displays Hotplug · Location, and preserves Hotplug toast over appliedCount', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      s.config.enableHotplug = true;
      s.config.enableLiveHotplug = false;
    });
    let gameStatus = createGameStatus({ hookDllStaged: true });

    mockInvokeMap(() => snapshot, {
      get_game_instance_status: () => structuredClone(gameStatus),
      launch_game: () => {
        gameStatus = { ...gameStatus, state: 'running_insecure_unattached', phase: 'main_menu', pid: 24800, insecureMode: true, hookAttached: false, canAttachHook: true };
        emitCoreEvent({ type: 'game_instance_status_changed', status: structuredClone(gameStatus) });
        return structuredClone(gameStatus);
      },
      attach_game_hook: () => {
        gameStatus = { ...gameStatus, state: 'hook_ready', phase: 'main_menu', hookAttached: true, canAttachHook: false, mountedVpkCount: 6, hookProtocolVersion: 9 };
        emitCoreEvent({ type: 'game_instance_status_changed', status: structuredClone(gameStatus) });
        return structuredClone(gameStatus);
      },
      detach_game_hook: () => {
        gameStatus = { ...gameStatus, state: 'running_insecure_unattached', hookAttached: false, canAttachHook: true };
        emitCoreEvent({ type: 'game_instance_status_changed', status: structuredClone(gameStatus) });
        return structuredClone(gameStatus);
      },
      toggle_addons: (args) => {
        const addonIds = (args.addonIds as string[]) ?? [];
        for (const id of addonIds) {
          const addon = snapshot.addons.find((a) => a.id === id);
          if (addon) addon.enabled = Boolean(args.enabled);
        }
        emitCoreEvent({
          type: 'addon_hotplug_applied',
          report: { applied: true, phase: 'main_menu', deferredToMainMenu: false, mountedVpks: ['tactical_m4a1.vpk'], unmountedVpks: [], executedCommands: [], warnings: [] },
        });
        return { items: addonIds.map((addonId) => ({ addonId, status: 'applied' })) };
      },
    });

    render(<App />);

    fireEvent.click(await screen.findByRole('button', { name: 'Launch Game' }));
    expect(await screen.findByRole('button', { name: 'Game Running' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Game & Hotplug Settings' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Attach Hotplug' }));

    const hotplugPill = await screen.findByRole('button', { name: /Hotplug · Main Menu/ });
    expect(hotplugPill.textContent).toContain('Hotplug');
    expect(hotplugPill.textContent).toContain('Main Menu');
    expect(screen.getByRole('button', { name: 'Game & Hotplug Settings' })).toBeTruthy();

    act(() => setAppLanguage('zh'));
    const zhPill = await screen.findByRole('button', { name: /Hotplug · 主菜单/ });
    expect(zhPill.textContent).toContain('Hotplug');
    expect(zhPill.textContent).toContain('主菜单');
    act(() => setAppLanguage('en'));

    snapshot.config.enableLiveHotplug = true;
    emitAct({ type: 'snapshot_updated', externalChange: false });

    await screen.findByText('Tactical M4A1 SOPMOD');
    fireEvent.click(switchByAddonTitle('Tactical M4A1 SOPMOD'));

    expect(await screen.findByText(/Hotplug synced · \+1 \/ -0/)).toBeTruthy();
    expect(screen.queryByText('1 applied')).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: /Hotplug · Main Menu/ }));
    expect(await screen.findByText('Hotplug Runtime Status')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Detach Hotplug' }));
    expect(await screen.findByRole('button', { name: 'Game Running' })).toBeTruthy();
    fireEvent.click(screen.getAllByRole('button', { name: 'Attach Hotplug' })[0]);
    expect(await screen.findByRole('button', { name: /Hotplug · Main Menu/ })).toBeTruthy();
  });

  it('displays Game Running in TitleBar and -insecure requirement note in Settings when a non-insecure game instance is detected', async () => {
    const snapshot = await setupTauriSnapshot((s) => { s.config.enableHotplug = true; });
    mockInvokeMap(snapshot, {
      get_game_instance_status: createGameStatus({
        state: 'running_secured', pid: 9988,
        exePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
        resolvedExePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
        hookDllStaged: true,
      }),
    });

    render(<App />);
    const runningPill = await screen.findByRole('button', { name: 'Game Running' });
    expect(screen.getByRole('button', { name: 'Game & Hotplug Settings' })).toBeTruthy();
    fireEvent.click(runningPill);

    expect(await screen.findByText('Hotplug Runtime Status')).toBeTruthy();
    expect(screen.getByText(/Hotplug requires a game instance launched with -insecure/)).toBeTruthy();
  });

  it('surfaces server RestrictAddons / sv_pure status in TitleBar, Settings, and localized sync warnings', async () => {
    const snapshot = await setupTauriSnapshot((s) => { s.config.enableHotplug = true; });
    mockInvokeMap(snapshot, {
      get_game_instance_status: createGameStatus({
        state: 'hook_ready', phase: 'in_game', pid: 14550,
        exePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
        resolvedExePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
        hookDllStaged: true, insecureMode: true, hookAttached: true, hookProtocolVersion: 4,
        currentMap: 'c1m1_hotel', currentGameMode: 'versus', svPureLevel: 2,
        serverVanillaMode: true, addonsRestrictedByServer: true, pendingMainMenuSync: true,
      }),
      sync_game_hotplug: {
        applied: false, phase: 'in_game', unmountedVpks: [], mountedVpks: [],
        executedCommands: [], deferredToMainMenu: true,
        warnings: ['i18n:game.warnings.serverRestrictedBoth:{"level":2}'],
      },
    });

    render(<App />);
    const restrictedPill = await screen.findByRole('button', { name: /Addons Restricted/ });
    expect(restrictedPill.textContent).toContain('Hotplug');
    expect(restrictedPill.textContent).toContain('c1m1_hotel');
    expect(restrictedPill.getAttribute('data-tone')).toBe('warning');
    fireEvent.click(restrictedPill);

    expect(await screen.findByText('Hotplug Runtime Status')).toBeTruthy();
    expect(screen.getByText('In-Game (c1m1_hotel · versus)')).toBeTruthy();
    expect(screen.getByText('sv_pure 2')).toBeTruthy();
    expect(screen.getByText('Mode Addons Restricted')).toBeTruthy();
    expect(screen.getByText(/The current server restricts third-party addons \(versus RestrictAddons \+ sv_pure 2/)).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Force Reload / Sync In-Game' }));
    expect((await screen.findAllByText(/Server restricts third-party addons \(mode restriction \+ sv_pure 2\); disk changes will sync at the Main Menu\./)).length).toBeGreaterThanOrEqual(2);
  });

  it('shows Loading Map in TitleBar during map transitions and translates backend i18n error keys in TaskCenterSheet', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      s.tasks = [{
        id: 'failed-update-1', kind: 'download', status: 'failed', targetId: '2814104912',
        targetTitle: 'Chernobyl: Chapter One', progressPercent: 0, error: 'game.errors.unhookedStartupVpkLocked',
        createdAt: '2026-12-07T00:00:00Z', updatedAt: '2026-12-07T00:00:05Z',
      }];
    });
    mockInvokeMap(snapshot, {
      get_game_instance_status: createGameStatus({
        state: 'hook_ready', phase: 'loading_map', pid: 14550,
        exePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
        resolvedExePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
        hookDllStaged: true, insecureMode: true, hookAttached: true, hookProtocolVersion: 4,
        currentMap: 'c1m1_hotel', mountedVpkCount: 2, mountedAddonVpks: ['yama.vpk', 'chernobyl.vpk'],
      }),
    });

    render(<App />);
    const loadingPill = await screen.findByRole('button', { name: 'Hotplug · Loading Map' });
    expect(loadingPill.textContent).toContain('Loading Map');
    expect(loadingPill.textContent).not.toContain('c1m1_hotel');

    fireEvent.click(screen.getByRole('button', { name: /Tasks/ }));
    const tasksDialog = within(await screen.findByRole('dialog', { name: 'Tasks' }));
    expect(tasksDialog.getByText(/Cannot disable or modify VPK addons that were already enabled when the game started/)).toBeTruthy();
    expect(tasksDialog.queryByText('game.errors.unhookedStartupVpkLocked')).toBeNull();
  });

  it.each([false, true])('shows safe Hotplug controls for an installation mismatch with hookAttached=%s', async (hookAttached) => {
    const snapshot = await setupTauriSnapshot((s) => { s.config.enableHotplug = true; });
    mockInvokeMap(snapshot, {
      get_game_instance_status: {
        state: 'error', pid: 15550, exePath: 'D:/Games/Left 4 Dead 2/left4dead2.exe',
        resolvedExePath: 'C:/Steam/Left 4 Dead 2/left4dead2.exe', hookDllStaged: true,
        insecureMode: true, canAttachHook: false, hookAttached, lastError: 'game.errors.gameInstallMismatch',
      },
    });

    render(<App />);
    fireEvent.click(await screen.findByRole('button', { name: 'Game & Hotplug Settings' }));
    expect(await screen.findByText('Could not verify that the running game matches the configured installation.')).toBeTruthy();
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
    const snapshot = await setupTauriSnapshot((s) => {
      s.config.enableHotplug = true;
      const addon = {
        ...s.addons.find((entry) => entry.primaryDir === 'loading')!,
        id: 'hash:deferred-skin', title: 'Deferred test skin', addonTitle: 'Deferred test skin',
        enabled: false, workshopId: undefined, workshopTitle: undefined,
      };
      s.addons = [addon];
      s.bundles = [];
    });
    const addon = snapshot.addons[0];

    mockInvokeMap(snapshot, {
      get_game_instance_status: {
        state: 'error', pid: 15550, hookDllStaged: true, insecureMode: true,
        canAttachHook: false, hookAttached: true, lastError: 'game.errors.gameInstallMismatch',
      },
      toggle_addons: { items: [{ addonId: addon.id, status: 'applied' }] },
    });

    render(<App />);
    const toggle = await screen.findByRole('switch', { name: addon.title });
    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith('get_game_instance_status'));
    fireEvent.click(toggle);
    expect(await screen.findByText(/changes will take effect after restarting the game/i)).toBeTruthy();
  });

  it('flushes unsaved game settings draft before attaching Hotplug from SettingsView', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      s.config.enableHotplug = true;
      s.config.enableLiveHotplug = false;
    });
    const unattachedStatus = createGameStatus({
      state: 'running_insecure_unattached', pid: 15550,
      exePath: 'C:/Custom/Left 4 Dead 2/left4dead2.exe',
      resolvedExePath: 'C:/Custom/Left 4 Dead 2/left4dead2.exe',
      hookDllStaged: true, insecureMode: true, canAttachHook: true,
    });
    const callOrder: string[] = [];

    mockInvokeMap(() => snapshot, {
      get_game_instance_status: unattachedStatus,
      save_config: (args) => {
        callOrder.push('save_config');
        snapshot.config = args.config as typeof snapshot.config;
        return snapshot.config;
      },
      attach_game_hook: () => {
        callOrder.push('attach_game_hook');
        return { ...unattachedStatus, state: 'hook_ready', phase: 'main_menu', canAttachHook: false, hookAttached: true, hookProtocolVersion: 4 };
      },
    });

    render(<App />);
    fireEvent.click(await screen.findByRole('button', { name: 'Game Running' }));
    expect(await screen.findByText('Hotplug Runtime Status')).toBeTruthy();

    fireEvent.change(screen.getByLabelText('Game Executable Path (left4dead2.exe, Optional Override)'), {
      target: { value: 'D:/Games/Left 4 Dead 2/left4dead2.exe' },
    });
    const attachButtons = screen.getAllByRole('button', { name: 'Attach Hotplug' });
    fireEvent.click(attachButtons[attachButtons.length - 1]);

    await waitFor(() => expect(callOrder).toEqual(['save_config', 'attach_game_hook']));
    expect(snapshot.config.gameExePath).toBe('D:/Games/Left 4 Dead 2/left4dead2.exe');
  });

  it('automatically updates TitleBar Hotplug status across startup race and live backend events without button clicks', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      s.config.enableHotplug = true;
      s.config.enableLiveHotplug = true;
    });
    const stoppedStatus = createGameStatus({ resolvedExePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe', hookDllStaged: true });
    const waitingEngineStatus: GameInstanceStatus = {
      ...stoppedStatus, state: 'waiting_for_engine', pid: 16550, exePath: stoppedStatus.resolvedExePath, insecureMode: true,
    };
    let statusCallCount = 0;

    mockInvokeMap(snapshot, {
      get_game_instance_status: () => (++statusCallCount === 1 ? stoppedStatus : waitingEngineStatus),
    });

    render(<App />);
    expect(await screen.findByRole('button', { name: /Waiting for Engine/ })).toBeTruthy();

    emitAct({
      type: 'game_instance_status_changed',
      status: { ...waitingEngineStatus, state: 'hook_ready', phase: 'main_menu', hookAttached: true, hookProtocolVersion: 4, mountedVpkCount: 3, mountedAddonVpks: ['a.vpk', 'b.vpk', 'c.vpk'] },
    });
    expect(await screen.findByRole('button', { name: /Hotplug · Main Menu/ })).toBeTruthy();

    emitAct({
      type: 'game_instance_status_changed',
      status: { ...waitingEngineStatus, state: 'hook_ready', phase: 'in_game', hookAttached: true, hookProtocolVersion: 4, currentMap: 'c5m1_waterfront', mountedVpkCount: 3, mountedAddonVpks: ['a.vpk', 'b.vpk', 'c.vpk'] },
    });
    expect(await screen.findByRole('button', { name: /Hotplug · c5m1_waterfront/ })).toBeTruthy();

    emitAct({ type: 'game_instance_status_changed', status: stoppedStatus });
    expect(await screen.findByRole('button', { name: 'Launch Game' })).toBeTruthy();
  });

  it('flushes unsaved game draft from TitleBar Attach button and allows TitleBar Launch while SettingsView has no dirty game draft during scan', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      s.config.enableHotplug = true;
      s.config.enableLiveHotplug = false;
    });
    let currentStatus = createGameStatus({ resolvedExePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe', hookDllStaged: true });
    let releaseScan: (() => void) | null = null;
    const callOrder: string[] = [];

    mockInvokeMap(() => snapshot, {
      get_game_instance_status: () => currentStatus,
      scan_workspace: async () => {
        if (releaseScan) await new Promise<void>((r) => { releaseScan = r; });
        return snapshot;
      },
      launch_game: () => {
        callOrder.push('launch_game');
        currentStatus = { ...currentStatus, state: 'running_insecure_unattached', pid: 17770, exePath: currentStatus.resolvedExePath, insecureMode: true, canAttachHook: true };
        return currentStatus;
      },
      save_config: (args) => {
        callOrder.push('save_config');
        snapshot.config = args.config as typeof snapshot.config;
        return snapshot.config;
      },
      attach_game_hook: () => {
        callOrder.push('attach_game_hook');
        currentStatus = { ...currentStatus, state: 'hook_ready', phase: 'main_menu', canAttachHook: false, hookAttached: true, hookProtocolVersion: 4 };
        return currentStatus;
      },
    });

    render(<App />);
    const scanButton = await screen.findByRole('button', { name: 'Scan' });
    releaseScan = () => {};
    fireEvent.click(scanButton);

    fireEvent.click(screen.getByRole('button', { name: 'Game & Hotplug Settings' }));
    expect(await screen.findByText('Hotplug Runtime Status')).toBeTruthy();
    fireEvent.click(screen.getAllByRole('button', { name: 'Launch Game' })[0]);
    await waitFor(() => expect(callOrder).toEqual(['launch_game']));

    await act(async () => releaseScan?.());

    fireEvent.change(screen.getByLabelText('Game Executable Path (left4dead2.exe, Optional Override)'), {
      target: { value: 'E:/Games/Left 4 Dead 2/left4dead2.exe' },
    });
    fireEvent.click(screen.getAllByRole('button', { name: 'Attach Hotplug' })[0]);
    await waitFor(() => expect(callOrder).toEqual(['launch_game', 'save_config', 'attach_game_hook']));
    expect(snapshot.config.gameExePath).toBe('E:/Games/Left 4 Dead 2/left4dead2.exe');
  });

  it('prevents synchronous double-clicks on Launch button via gameBusyRef guard', async () => {
    const snapshot = await setupTauriSnapshot();
    const stoppedStatus = createGameStatus({ resolvedExePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe', hookDllStaged: true });
    let launchCalls = 0;
    let resolveLaunch: ((status: GameInstanceStatus) => void) | null = null;

    mockInvokeMap(snapshot, {
      get_game_instance_status: stoppedStatus,
      launch_game: () => {
        launchCalls += 1;
        return new Promise<GameInstanceStatus>((r) => { resolveLaunch = r; });
      },
    });

    render(<App />);
    const launchBtn = await screen.findByRole('button', { name: 'Launch Game' });
    fireEvent.click(launchBtn);
    fireEvent.click(launchBtn);
    expect(launchCalls).toBe(1);
    await act(async () => resolveLaunch?.({ ...stoppedStatus, state: 'launching' }));
  });

  it('surfaces error/elevation states, hides attach fallback when hook DLL missing, shows all warnings, and normalizes gameExePath dirty check', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      s.config.enableHotplug = true;
      s.config.enableLiveHotplug = true;
      s.config.gameExePath = undefined;
    });
    let currentStatus = createGameStatus({
      state: 'error', pid: 18880,
      exePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
      resolvedExePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
      insecureMode: true,
    });

    mockInvokeMap(snapshot, {
      get_game_instance_status: () => currentStatus,
      sync_game_hotplug: {
        applied: true, phase: 'in_game', unmountedVpks: [], mountedVpks: ['C:/addons/skin.vpk'],
        executedCommands: [], deferredToMainMenu: true,
        warnings: ['i18n:game.warnings.mapsDeferred', 'i18n:game.warnings.nonAcpPathSkipped'],
      },
    });

    render(<App />);
    const errorPill = await screen.findByRole('button', { name: 'Hotplug Error' });
    expect(errorPill.getAttribute('data-tone')).toBe('error');
    fireEvent.click(errorPill);
    expect(await screen.findByText('Hotplug Runtime Status')).toBeTruthy();

    const exeInput = screen.getByLabelText('Game Executable Path (left4dead2.exe, Optional Override)');
    fireEvent.change(exeInput, { target: { value: 'D:/L4D2/left4dead2.exe' } });
    expect(screen.getByRole('region', { name: 'Unsaved changes' }).getAttribute('data-state')).toBe('open');
    fireEvent.change(exeInput, { target: { value: '' } });
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Unsaved changes' })).toBeNull());

    currentStatus = { ...currentStatus, state: 'running_insecure_unattached', hookDllStaged: false, canAttachHook: false };
    fireEvent.click(screen.getByRole('button', { name: 'Refresh Status' }));
    await waitFor(() => expect(screen.getByText('Hook DLL Missing')).toBeTruthy());
    expect(screen.queryByRole('button', { name: 'Attach Hotplug' })).toBeNull();

    currentStatus = { ...currentStatus, state: 'hook_ready', phase: 'in_game', currentMap: 'c2m1_highway', hookDllStaged: true, hookAttached: true };
    fireEvent.click(screen.getByRole('button', { name: 'Refresh Status' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Force Reload / Sync In-Game' }));
    expect(await screen.findByText(/Match in progress: map-bearing addons will complete full search-path sync upon returning to the Main Menu\..*8\.3 short path/)).toBeTruthy();
    expect(screen.getAllByText(/8\.3 short path/).length).toBeGreaterThanOrEqual(2);

    currentStatus = { ...currentStatus, state: 'elevation_required', hookAttached: false };
    fireEvent.click(screen.getByRole('button', { name: 'Refresh Status' }));
    const elevPill = await screen.findByRole('button', { name: 'Elevation Required' });
    expect(elevPill.getAttribute('data-tone')).toBe('warning');
  });
});
