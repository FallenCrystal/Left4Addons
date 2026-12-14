import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { type DashboardSnapshot } from './api/ipc';
import { previewEngine } from './api/previewStore';
import { App } from './App';
import { emitCoreEvent, getEventHandler, invokeMock, setTauriMode, setupAppTestHooks } from './test/appHarness';

vi.mock('@tauri-apps/api/core', async () => (await import('./test/appHarness')).tauriCoreMock);
vi.mock('@tauri-apps/api/window', async () => (await import('./test/appHarness')).tauriWindowMock);
vi.mock('@tauri-apps/api/event', async () => (await import('./test/appHarness')).tauriEventMock);

describe('Left4Addons v2 — Downloads & tasks flows', () => {
  setupAppTestHooks();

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
    await waitFor(() => expect(getEventHandler()).not.toBeNull());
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
    act(() => emitCoreEvent({ type: 'snapshot_updated', externalChange: false }));
    expect(await sheet.findByText('Queued')).toBeTruthy();
    expect(sheet.getByText(item.title)).toBeTruthy();
    expect(sheet.queryByText('0 B/s')).toBeNull();

    snapshot = { ...snapshot, tasks: [{ ...task, status: 'running' }] };
    act(() => emitCoreEvent({ type: 'snapshot_updated', externalChange: false }));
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
    await waitFor(() => expect(getEventHandler()).not.toBeNull());

    fireEvent.click(screen.getByRole('button', { name: 'Tasks' }));
    const sheet = await screen.findByRole('dialog', { name: 'Tasks' });
    expect(within(sheet).getByText('Dead Air Redux')).toBeTruthy();
    expect(within(sheet).getByText(/#99887766/)).toBeTruthy();

    vi.useFakeTimers();
    try {
      // Simulate rapid chunks (<50ms apart) without backend speedBps — speed should still refresh every 1s.
      act(() => {
        emitCoreEvent({
            type: 'download_progress',
            taskId: 'dl-1',
            workshopId: '55443322',
            title: 'Cold Stream Overhaul',
            downloaded: 0,
            total: 10 * 1024 * 1024,
            percent: 0,
          });
      });

      expect(within(sheet).getByText('Cold Stream Overhaul')).toBeTruthy();
      expect(within(sheet).getByText('#55443322')).toBeTruthy();
      expect(within(sheet).getByText('0 B/s')).toBeTruthy();

      for (let i = 1; i <= 4; i += 1) {
        act(() => {
          vi.advanceTimersByTime(10);
          emitCoreEvent({
              type: 'download_progress',
              taskId: 'dl-1',
              workshopId: '55443322',
              title: 'Cold Stream Overhaul',
              downloaded: i * 512 * 1024,
              total: 10 * 1024 * 1024,
              percent: i * 5,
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
        emitCoreEvent({
            type: 'download_progress',
            taskId: 'dl-1',
            workshopId: '55443322',
            title: 'Cold Stream Overhaul',
            downloaded: 6 * 1024 * 1024,
            total: 10 * 1024 * 1024,
            percent: 60,
            speedBps: 4 * 1024 * 1024,
          });
      });
      expect(within(sheet).getByText('4.0 MB/s')).toBeTruthy();

      act(() => {
        vi.advanceTimersByTime(2000);
      });
      expect(within(sheet).getByText('0 B/s')).toBeTruthy();

      act(() => {
        emitCoreEvent({
            type: 'download_progress',
            taskId: 'dl-1',
            workshopId: '55443322',
            downloaded: 12 * 1024 * 1024,
            total: null,
            percent: 0,
          });
      });
      expect(within(sheet).getByText('12.0 MB')).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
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
    await waitFor(() => expect(getEventHandler()).not.toBeNull());

    // Emit an active download so we verify Clear all preserves active downloads
    act(() => {
      emitCoreEvent({
          type: 'download_progress',
          taskId: 'task-live-1',
          workshopId: '990099',
          title: 'Active Campaign Omega',
          downloaded: 5 * 1024 * 1024,
          total: 10 * 1024 * 1024,
          percent: 50,
          speedBps: 1024 * 1024,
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
      emitCoreEvent({
          type: 'download_progress',
          taskId: 'task-live-1',
          workshopId: '990099',
          title: 'Active Campaign Omega',
          downloaded: 10 * 1024 * 1024,
          total: 10 * 1024 * 1024,
          percent: 100,
        });
      emitCoreEvent({ type: 'snapshot_updated', externalChange: false });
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
          emitCoreEvent({
              type: 'download_progress',
              taskId: 'task-770001',
              workshopId: '770001',
              title: 'Silent Hill: Otherside',
              downloaded: 0,
              total: 10485760,
              percent: 0,
            });
          emitCoreEvent({
              type: 'missing_dependencies_detected',
              parentWorkshopId: '770001',
              parentTitle: 'Silent Hill: Otherside',
              dependencies: [
                { workshopId: '770002', title: 'Silent Hill Textures', required: true },
                { workshopId: '770003', title: 'Silent Hill Audio', required: true },
                { workshopId: '770004', title: 'Silent Hill Models', required: true },
              ],
            });
          await new Promise<void>((resolve) => {
            releaseParentDownload = resolve;
          });
        } else if (wid === '779999') {
          emitCoreEvent({
              type: 'missing_dependencies_detected',
              parentWorkshopId: '779999',
              parentTitle: 'Aborted Campaign',
              dependencies: [{ workshopId: '779998', title: 'Aborted Assets', required: true }],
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
      emitCoreEvent({
          type: 'missing_dependencies_detected',
          parentWorkshopId: '880001',
          parentTitle: 'Another Campaign',
          dependencies: [{ workshopId: '880002', title: 'Optional Sound Pack', required: true }],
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
      emitCoreEvent({
          type: 'missing_dependencies_detected',
          parentWorkshopId: '660001',
          parentTitle: 'Secret Sensitive Parent',
          dependencies: [{ workshopId: '660002', title: 'Secret Sensitive Dep', required: true }],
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
});
