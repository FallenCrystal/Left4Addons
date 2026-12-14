import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { type DashboardSnapshot } from './api/ipc';
import { previewEngine } from './api/previewStore';
import { App } from './App';
import {
  emitCoreEvent,
  getEventHandler,
  mockInvokeMap,
  openOrganize,
  openSettingsSection,
  pressEscape,
  renderAndWait,
  setupAppTestHooks,
  setupTauriSnapshot,
} from './test/appHarness';

vi.mock('@tauri-apps/api/core', async () => (await import('./test/appHarness')).tauriCoreMock);
vi.mock('@tauri-apps/api/window', async () => (await import('./test/appHarness')).tauriWindowMock);
vi.mock('@tauri-apps/api/event', async () => (await import('./test/appHarness')).tauriEventMock);

describe('Left4Addons v2 — Reconcile, settings & snapshot sync flows', () => {
  setupAppTestHooks();

  it('supports batch reconcile, help guide dialog, and inline organize inspector', async () => {
    await renderAndWait(<App />);

    expect(screen.getByRole('button', { name: /Manual/ })).toBeTruthy();

    const { treeNav, content } = await openOrganize(/Campaigns/);
    expect(treeNav.queryByRole('button', { name: /Featured Maps/ })).toBeNull();
    expect(await screen.findByText('Chernobyl: Chapter One')).toBeTruthy();
    fireEvent.click(content.getByRole('button', { name: /Featured Maps/ }));
    expect(await screen.findByText('Yama Campaign Remastered')).toBeTruthy();
    expect(treeNav.getByRole('button', { name: /Featured Maps/ })).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: /Reconcile/ }));
    fireEvent.click(await screen.findByRole('button', { name: 'Reconcile & Action Effects Guide' }));
    expect(await screen.findByRole('dialog', { name: 'Reconcile & Action Effects Guide' })).toBeTruthy();
    pressEscape();

    fireEvent.click(screen.getByRole('button', { name: /Apply Recommended/ }));
    const batchDialog = await screen.findByRole('dialog', { name: 'Confirm Batch Reconcile' });
    fireEvent.click(within(batchDialog).getByRole('button', { name: /Confirm/ }));
    await waitFor(() => expect(screen.getByText('All synced')).toBeTruthy());
  });

  it('requires confirmation before executing destructive reconcile actions', async () => {
    await renderAndWait(<App />);

    fireEvent.click(screen.getByRole('button', { name: /Reconcile/ }));
    fireEvent.click(await screen.findByRole('button', { name: 'Delete Local, Keep Workshop' }));

    const dialog = await screen.findByRole('dialog', { name: 'Confirm File Action' });
    expect(within(dialog).getByText('2814104912.vpk')).toBeTruthy();
    fireEvent.click(within(dialog).getByRole('button', { name: 'Delete Local, Keep Workshop' }));
    await waitFor(() => expect(screen.queryByText('Dummy Overwritten')).toBeNull());
  });

  it('defaults to HTTPS-only in Sources & SDK and saves the switch value', async () => {
    await renderAndWait(<App />);
    await openSettingsSection('Sources & SDK');

    const httpsOnly = screen.getByRole('switch', { name: 'Require Secure HTTPS Connections' });
    expect(httpsOnly.getAttribute('aria-checked')).toBe('true');
    fireEvent.click(httpsOnly);
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(async () => {
      expect((await previewEngine.getDashboardSnapshot()).config.httpsOnly).toBe(false);
    });
  });

  it('ignores out-of-order IPC snapshots and displays partial batch failure recovery details', async () => {
    const baseSnapshot = await setupTauriSnapshot();
    const withOneAddon = (id: string, title: string): DashboardSnapshot => ({
      ...baseSnapshot,
      addons: [{ ...baseSnapshot.addons[0], id, title }],
    });
    const staleSnapshot = withOneAddon('ws:stale', 'Stale Old Addon');
    const freshSnapshot = withOneAddon('ws:fresh', 'Fresh Scanned Addon');

    let resolveInitial!: (v: DashboardSnapshot) => void;
    let initialDone = false;
    mockInvokeMap(freshSnapshot, {
      get_dashboard_snapshot: () => {
        if (!initialDone) {
          initialDone = true;
          return new Promise<DashboardSnapshot>((r) => { resolveInitial = r; });
        }
        return freshSnapshot;
      },
      toggle_addons: {
        items: [{ addonId: 'ws:fresh', status: 'failed', error: { code: 'recovery_required', message: 'Backup kept at /tmp/bak' } }],
        refreshError: { code: 'io', message: 'Disk busy' },
      },
    });

    render(<App />);

    await waitFor(() => expect(getEventHandler()).not.toBeNull());
    emitCoreEvent({ type: 'snapshot_updated', externalChange: true });
    expect(await screen.findByText('Fresh Scanned Addon')).toBeTruthy();

    resolveInitial(staleSnapshot);
    await new Promise((r) => setTimeout(r, 20));
    expect(screen.getByText('Fresh Scanned Addon')).toBeTruthy();
    expect(screen.queryByText('Stale Old Addon')).toBeNull();

    fireEvent.click(screen.getByRole('switch', { name: 'Fresh Scanned Addon' }));
    const reportDialog = await screen.findByRole('dialog', { name: 'Batch Result' });
    expect(within(reportDialog).getByText('Manual recovery required')).toBeTruthy();
    expect(within(reportDialog).getByText(/Disk busy/)).toBeTruthy();
  });

  it('keeps refreshed Workshop metadata and saved preferences when a refresh overlaps a save', async () => {
    const initial = await setupTauriSnapshot();
    const savedConfig = { ...initial.config, collapseCampaignBundles: false };
    const refreshedTitle = 'Hydrated Chernobyl Assets';
    const refreshed: DashboardSnapshot = {
      ...initial,
      addons: initial.addons.map((a) =>
        a.title === 'Chernobyl Assets Pack' ? { ...a, title: refreshedTitle, workshopTitle: refreshedTitle } : a,
      ),
    };
    let initialRead = false;
    let finishRefresh!: (snapshot: DashboardSnapshot) => void;
    let finishSave!: (config: DashboardSnapshot['config']) => void;
    mockInvokeMap(initial, {
      get_dashboard_snapshot: () => {
        if (!initialRead) { initialRead = true; return initial; }
        return new Promise<DashboardSnapshot>((r) => { finishRefresh = r; });
      },
      save_config: () => new Promise<DashboardSnapshot['config']>((r) => { finishSave = r; }),
    });

    await act(async () => { render(<App />); });
    fireEvent.click(await screen.findByRole('button', { name: 'Group Parts' }));
    await waitFor(() => expect(getEventHandler()).not.toBeNull());
    act(() => emitCoreEvent({ type: 'snapshot_updated', externalChange: false }));
    expect(finishRefresh).toBeTypeOf('function');

    await act(async () => finishSave(savedConfig));
    expect(await screen.findByRole('button', { name: 'Chernobyl Assets Pack' })).toBeTruthy();
    await act(async () => finishRefresh(refreshed));

    expect(await screen.findByRole('button', { name: refreshedTitle })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Group Parts' }).getAttribute('aria-pressed')).toBe('false');
  });
});
