import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { type DashboardSnapshot } from './api/ipc';
import { previewEngine } from './api/previewStore';
import { App } from './App';
import { emitCoreEvent, getEventHandler, invokeMock, setTauriMode, setupAppTestHooks } from './test/appHarness';

vi.mock('@tauri-apps/api/core', async () => (await import('./test/appHarness')).tauriCoreMock);
vi.mock('@tauri-apps/api/window', async () => (await import('./test/appHarness')).tauriWindowMock);
vi.mock('@tauri-apps/api/event', async () => (await import('./test/appHarness')).tauriEventMock);

describe('Left4Addons v2 — Reconcile, settings & snapshot sync flows', () => {
  setupAppTestHooks();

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
    await waitFor(() => expect(getEventHandler()).not.toBeNull());
    emitCoreEvent({ type: 'snapshot_updated', externalChange: true });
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
    await waitFor(() => expect(getEventHandler()).not.toBeNull());
    act(() => emitCoreEvent({ type: 'snapshot_updated', externalChange: false }));
    expect(finishRefresh).toBeTypeOf('function');

    await act(async () => finishSave(savedConfig));
    expect(await screen.findByRole('button', { name: 'Chernobyl Assets Pack' })).toBeTruthy();
    await act(async () => finishRefresh(refreshed));

    expect(await screen.findByRole('button', { name: refreshedTitle })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Group Parts' }).getAttribute('aria-pressed')).toBe(
      'false',
    );
  });
});
