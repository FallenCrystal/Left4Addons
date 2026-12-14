import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { previewEngine } from './api/previewStore';
import { App } from './App';
import {
  emitAct,
  emitCoreEvent,
  getEventHandler,
  invokeMock,
  makeSearchResponse,
  makeTask,
  makeWorkshopSearchItem,
  mockInvokeMap,
  pressEscape,
  renderAndWait,
  setupAppTestHooks,
  setupTauriSnapshot,
} from './test/appHarness';

vi.mock('@tauri-apps/api/core', async () => (await import('./test/appHarness')).tauriCoreMock);
vi.mock('@tauri-apps/api/window', async () => (await import('./test/appHarness')).tauriWindowMock);
vi.mock('@tauri-apps/api/event', async () => (await import('./test/appHarness')).tauriEventMock);

describe('Left4Addons v2 — Downloads & tasks flows', () => {
  setupAppTestHooks();

  it('shows queued Workshop downloads without a speed and keeps failure details readable', async () => {
    let snapshot = await setupTauriSnapshot((s) => { s.tasks = []; });
    const item = { ...(await previewEngine.fetchWorkshopItem('3350912881')), workshopId: '55443321', title: 'Uncached Workshop addon' };
    const task = makeTask({ id: 'queued-workshop-download', status: 'queued', targetId: item.workshopId, targetTitle: item.title, progressPercent: 0 });
    let rejectDownload!: (reason: { code: string; message: string }) => void;

    mockInvokeMap(() => snapshot, {
      search_workshop: makeSearchResponse([item]),
      download_workshop_item: () => new Promise((_r, reject) => { rejectDownload = reject; }),
    });

    await renderAndWait(<App />);
    await waitFor(() => expect(getEventHandler()).not.toBeNull());
    fireEvent.click(screen.getByRole('button', { name: 'Workshop' }));
    const card = (await screen.findByText(item.title)).closest('article')!;
    fireEvent.click(within(card).getByRole('button', { name: 'Download' }));
    expect(invokeMock).toHaveBeenCalledWith('download_workshop_item', { workshopId: item.workshopId, titleHint: item.title });

    fireEvent.click(screen.getByRole('button', { name: 'Tasks' }));
    const sheet = within(await screen.findByRole('dialog', { name: 'Tasks' }));
    snapshot = { ...snapshot, tasks: [task] };
    emitAct({ type: 'snapshot_updated', externalChange: false });
    expect(await sheet.findByText('Queued')).toBeTruthy();
    expect(sheet.getByText(item.title)).toBeTruthy();
    expect(sheet.queryByText('0 B/s')).toBeNull();

    snapshot = { ...snapshot, tasks: [{ ...task, status: 'running' }] };
    emitAct({ type: 'snapshot_updated', externalChange: false });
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
    const snapshot = await setupTauriSnapshot((s) => {
      s.tasks = [makeTask({ id: 'task-dl-history', targetId: '99887766', targetTitle: 'Dead Air Redux', message: 'Done' })];
    });
    mockInvokeMap(snapshot);

    await renderAndWait(<App />);
    await waitFor(() => expect(getEventHandler()).not.toBeNull());

    fireEvent.click(screen.getByRole('button', { name: 'Tasks' }));
    const sheet = within(await screen.findByRole('dialog', { name: 'Tasks' }));
    expect(sheet.getByText('Dead Air Redux')).toBeTruthy();
    expect(sheet.getByText(/#99887766/)).toBeTruthy();

    const mb = 1024 * 1024;
    vi.useFakeTimers();
    try {
      emitAct({ type: 'download_progress', taskId: 'dl-1', workshopId: '55443322', title: 'Cold Stream Overhaul', downloaded: 0, total: 10 * mb, percent: 0 });
      expect(sheet.getByText('Cold Stream Overhaul')).toBeTruthy();
      expect(sheet.getByText('#55443322')).toBeTruthy();
      expect(sheet.getByText('0 B/s')).toBeTruthy();

      for (let i = 1; i <= 4; i += 1) {
        act(() => {
          vi.advanceTimersByTime(10);
          emitCoreEvent({ type: 'download_progress', taskId: 'dl-1', workshopId: '55443322', title: 'Cold Stream Overhaul', downloaded: i * 512 * 1024, total: 10 * mb, percent: i * 5 });
        });
      }
      expect(sheet.getByText('0 B/s')).toBeTruthy();

      act(() => vi.advanceTimersByTime(960));
      expect(sheet.getByText('2.0 MB/s')).toBeTruthy();

      act(() => vi.advanceTimersByTime(1000));
      expect(sheet.getByText('0 B/s')).toBeTruthy();

      emitAct({ type: 'download_progress', taskId: 'dl-1', workshopId: '55443322', title: 'Cold Stream Overhaul', downloaded: 6 * mb, total: 10 * mb, percent: 60, speedBps: 4 * mb });
      expect(sheet.getByText('4.0 MB/s')).toBeTruthy();

      act(() => vi.advanceTimersByTime(2000));
      expect(sheet.getByText('0 B/s')).toBeTruthy();

      emitAct({ type: 'download_progress', taskId: 'dl-1', workshopId: '55443322', downloaded: 12 * mb, total: null, percent: 0 });
      expect(sheet.getByText('12.0 MB')).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });

  it('clears individual finished tasks and clears all task history while keeping active downloads intact', async () => {
    let snapshot = await setupTauriSnapshot((s) => {
      s.tasks = [
        makeTask({ id: 'task-done-1', targetId: '100001', targetTitle: 'Finished Campaign Alpha', message: 'Downloaded' }),
        makeTask({ id: 'task-fail-1', status: 'failed', targetId: '100002', targetTitle: 'Failed Weapon Beta', progressPercent: 0, error: 'Mirror timeout' }),
        makeTask({ id: 'task-cancel-1', kind: 'sync', status: 'cancelled', targetId: 'workshop-sync', progressPercent: 0 }),
      ];
    });

    mockInvokeMap(() => snapshot, {
      clear_task: (args) => {
        const before = snapshot.tasks.length;
        snapshot = { ...snapshot, tasks: snapshot.tasks.filter((t) => t.id !== args.taskId) };
        return snapshot.tasks.length < before;
      },
      clear_finished_tasks: () => {
        const active = snapshot.tasks.filter((t) => t.status === 'running' || t.status === 'queued');
        const removed = snapshot.tasks.length - active.length;
        snapshot = { ...snapshot, tasks: active };
        return removed;
      },
    });

    await renderAndWait(<App />);
    await waitFor(() => expect(getEventHandler()).not.toBeNull());

    const mb = 1024 * 1024;
    emitAct({ type: 'download_progress', taskId: 'task-live-1', workshopId: '990099', title: 'Active Campaign Omega', downloaded: 5 * mb, total: 10 * mb, percent: 50, speedBps: mb });

    fireEvent.click(screen.getByRole('button', { name: 'Tasks' }));
    const sheet = within(await screen.findByRole('dialog', { name: 'Tasks' }));
    for (const label of ['Active Campaign Omega', 'Finished Campaign Alpha', 'Failed Weapon Beta', 'workshop-sync']) {
      expect(sheet.getByText(label)).toBeTruthy();
    }

    fireEvent.click(within(sheet.getByText('Finished Campaign Alpha').closest('.l4a-list-row') as HTMLElement).getByRole('button', { name: 'Clear task' }));
    await waitFor(() => {
      expect(invokeMock).toHaveBeenCalledWith('clear_task', { taskId: 'task-done-1' });
      expect(sheet.queryByText('Finished Campaign Alpha')).toBeNull();
    });
    expect(sheet.getByText('Failed Weapon Beta')).toBeTruthy();
    expect(sheet.getByText('workshop-sync')).toBeTruthy();
    expect(sheet.getByText('Active Campaign Omega')).toBeTruthy();

    fireEvent.click(sheet.getByRole('button', { name: 'Clear all' }));
    await waitFor(() => {
      expect(invokeMock).toHaveBeenCalledWith('clear_finished_tasks');
      expect(sheet.queryByText('Failed Weapon Beta')).toBeNull();
      expect(sheet.queryByText('workshop-sync')).toBeNull();
    });
    expect(sheet.queryByRole('button', { name: 'Clear all' })).toBeNull();
    expect(sheet.getByText('Active Campaign Omega')).toBeTruthy();
    expect(await screen.findByText('Cleared 2 tasks')).toBeTruthy();

    snapshot = { ...snapshot, tasks: [makeTask({ id: 'task-live-1', targetId: '990099', targetTitle: 'Active Campaign Omega', message: 'Downloaded' })] };
    act(() => {
      emitCoreEvent({ type: 'download_progress', taskId: 'task-live-1', workshopId: '990099', title: 'Active Campaign Omega', downloaded: 10 * mb, total: 10 * mb, percent: 100 });
      emitCoreEvent({ type: 'snapshot_updated', externalChange: false });
    });
    const omegaHistoryRow = (await sheet.findByText('Active Campaign Omega')).closest('.l4a-list-row') as HTMLElement;
    fireEvent.click(within(omegaHistoryRow).getByRole('button', { name: 'Clear task' }));
    expect(await sheet.findByText('No tasks')).toBeTruthy();
  });

  it('supports clearing single and all finished tasks in browser preview mode', async () => {
    await expect(previewEngine.clearTask('   ')).rejects.toMatchObject({ code: 'invalid_input' });
    await previewEngine.syncWorkshop();
    await renderAndWait(<App />);

    fireEvent.click(screen.getByRole('button', { name: 'Tasks' }));
    const sheet = within(await screen.findByRole('dialog', { name: 'Tasks' }));
    const clearButtons = sheet.getAllByRole('button', { name: 'Clear task' });
    expect(clearButtons.length).toBe(2);

    fireEvent.click(clearButtons[0]);
    await waitFor(() => expect(sheet.getAllByRole('button', { name: 'Clear task' }).length).toBe(1));

    fireEvent.click(sheet.getByRole('button', { name: 'Clear all' }));
    expect(await sheet.findByText('No tasks')).toBeTruthy();
    expect(await previewEngine.clearFinishedTasks()).toBe(0);
  });

  it('pops a non-auto-dismissing Toast and lists missing dependencies in Tasks when downloading in L4A', async () => {
    const snapshot = await setupTauriSnapshot();
    const downloadedWids: string[] = [];
    let releaseParentDownload: (() => void) | null = null;
    let rejectCancelledDownload: ((err: unknown) => void) | null = null;

    const silentHillDeps = [
      { workshopId: '770002', title: 'Silent Hill Textures', required: true },
      { workshopId: '770003', title: 'Silent Hill Audio', required: true },
      { workshopId: '770004', title: 'Silent Hill Models', required: true },
    ];
    const abortedDeps = [{ workshopId: '779998', title: 'Aborted Assets', required: true }];

    mockInvokeMap(snapshot, {
      search_workshop: makeSearchResponse([
        makeWorkshopSearchItem({ workshopId: '770001', title: 'Silent Hill: Otherside', description: 'Multi-part horror campaign.', tags: ['Campaigns'], dependencies: silentHillDeps }),
        makeWorkshopSearchItem({ workshopId: '779999', title: 'Aborted Campaign', description: 'Will be cancelled.', tags: ['Campaigns'], dependencies: abortedDeps }),
      ]),
      download_workshop_item: async (args) => {
        const wid = String(args.workshopId);
        downloadedWids.push(wid);
        if (wid === '770001') {
          emitCoreEvent({ type: 'download_progress', taskId: 'task-770001', workshopId: '770001', title: 'Silent Hill: Otherside', downloaded: 0, total: 10485760, percent: 0 });
          emitCoreEvent({ type: 'missing_dependencies_detected', parentWorkshopId: '770001', parentTitle: 'Silent Hill: Otherside', dependencies: silentHillDeps });
          await new Promise<void>((r) => { releaseParentDownload = r; });
        } else if (wid === '779999') {
          emitCoreEvent({ type: 'missing_dependencies_detected', parentWorkshopId: '779999', parentTitle: 'Aborted Campaign', dependencies: abortedDeps });
          await new Promise<void>((_r, reject) => { rejectCancelledDownload = reject; });
        }
        return { ...snapshot.addons[0], id: `ws:${wid}`, workshopId: wid, title: (args.titleHint as string | undefined) ?? `Addon ${wid}` };
      },
    });

    await renderAndWait(<App />);

    fireEvent.click(screen.getByRole('button', { name: 'Workshop' }));
    const card = (await screen.findByText('Silent Hill: Otherside')).closest('article')!;
    fireEvent.click(within(card).getByRole('button', { name: 'Download' }));

    const alertToast = await screen.findByRole('alert');
    expect(alertToast.textContent).toContain('3 missing dependencies for Silent Hill: Otherside');

    vi.useFakeTimers();
    try {
      await act(async () => { releaseParentDownload?.(); await Promise.resolve(); });
      expect(screen.getByRole('status')).toBeTruthy();

      await act(async () => vi.advanceTimersByTime(10_000));
      await act(async () => vi.advanceTimersByTime(300));
      expect(screen.queryByRole('status')).toBeNull();
      expect(screen.getByRole('alert')).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }

    fireEvent.click(within(screen.getByRole('alert')).getByRole('button', { name: 'Select in Tasks' }));
    expect(screen.queryByRole('alert')).toBeNull();

    const tasksSheet = within(await screen.findByRole('dialog', { name: 'Tasks' }));
    expect(tasksSheet.getByText('Missing Dependencies')).toBeTruthy();
    for (const title of ['Silent Hill Textures', 'Silent Hill Audio', 'Silent Hill Models']) {
      expect(tasksSheet.getByText(title)).toBeTruthy();
    }
    const texturesRow = tasksSheet.getByText('Silent Hill Textures').closest('.l4a-list-row')!;
    expect(texturesRow.closest('.l4a-list')).toBeTruthy();
    expect(texturesRow.closest('.l4a-section-card')).toBeNull();

    fireEvent.click(tasksSheet.getByRole('checkbox', { name: 'Silent Hill Audio' }));
    fireEvent.click(tasksSheet.getByRole('checkbox', { name: 'Silent Hill Models' }));
    fireEvent.click(tasksSheet.getByRole('button', { name: 'Download selected (1)' }));

    await waitFor(() => expect(downloadedWids).toContain('770002'));
    expect(downloadedWids).not.toContain('770003');
    expect(downloadedWids).not.toContain('770004');
    expect(tasksSheet.queryByText('Silent Hill Textures')).toBeNull();

    const audioRow = tasksSheet.getByText('Silent Hill Audio').closest('.l4a-list-row')!;
    fireEvent.click(within(audioRow as HTMLElement).getByRole('button', { name: 'Ignore item' }));
    expect(tasksSheet.queryByText('Silent Hill Audio')).toBeNull();

    fireEvent.click(tasksSheet.getByRole('button', { name: 'Download all (1)' }));
    await waitFor(() => expect(downloadedWids).toContain('770004'));
    expect(tasksSheet.queryByText('Missing Dependencies')).toBeNull();

    emitAct({
      type: 'missing_dependencies_detected',
      parentWorkshopId: '880001',
      parentTitle: 'Another Campaign',
      dependencies: [{ workshopId: '880002', title: 'Optional Sound Pack', required: true }],
    });
    const secondToast = await screen.findByRole('alert');
    fireEvent.click(within(secondToast).getByRole('button', { name: 'Ignore' }));
    expect(screen.queryByRole('alert')).toBeNull();
    expect(tasksSheet.queryByText('Optional Sound Pack')).toBeNull();

    pressEscape();
    const abortedCard = screen.getByText('Aborted Campaign').closest('article')!;
    fireEvent.click(within(abortedCard).getByRole('button', { name: 'Download' }));
    expect(await screen.findByRole('alert')).toBeTruthy();

    await act(async () => rejectCancelledDownload?.({ code: 'cancelled', message: 'Cancelled' }));
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('redacts sensitive parent and dependency titles in PersistentToast, Tasks, and Download all hints', async () => {
    const snapshot = await setupTauriSnapshot((s) => {
      s.config.filter = { ...s.config.filter, enabled: true, applyToWorkshop: true, applyToLibrary: true, flaggedAction: 'blur_card' };
    });
    const downloadArgs: Array<{ workshopId: string; titleHint?: string }> = [];

    mockInvokeMap(snapshot, {
      evaluate_filter_items: () => new Promise(() => {}),
      download_workshop_item: (args) => {
        downloadArgs.push({ workshopId: String(args.workshopId), titleHint: args.titleHint as string | undefined });
        return { ...snapshot.addons[0], id: `ws:${String(args.workshopId)}`, workshopId: String(args.workshopId), title: 'Safe Installed' };
      },
    });

    render(<App />);
    await screen.findByRole('button', { name: 'Tasks' });

    emitAct({
      type: 'missing_dependencies_detected',
      parentWorkshopId: '660001',
      parentTitle: 'Secret Sensitive Parent',
      dependencies: [{ workshopId: '660002', title: 'Secret Sensitive Dep', required: true }],
    });

    const alertToast = await screen.findByRole('alert');
    expect(alertToast.textContent).not.toContain('Secret Sensitive Parent');
    expect(alertToast.textContent).toContain('#660001');

    fireEvent.click(within(alertToast).getByRole('button', { name: 'Select in Tasks' }));
    const tasksSheet = within(await screen.findByRole('dialog', { name: 'Tasks' }));
    expect(tasksSheet.queryByText(/Secret Sensitive/)).toBeNull();
    expect(tasksSheet.getAllByText(/#660002/).length).toBeGreaterThan(0);

    fireEvent.click(tasksSheet.getByRole('button', { name: 'Download all (1)' }));
    await waitFor(() => expect(downloadArgs).toEqual([{ workshopId: '660002', titleHint: undefined }]));
  });
});
