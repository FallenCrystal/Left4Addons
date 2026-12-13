// @vitest-environment node
import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
  applyProfile,
  applyRenames,
  attachGameHook,
  cancelDownload,
  checkWorkshopDependencies,
  clearFilterCache,
  clearFinishedTasks,
  clearTask,
  createManualBundle,
  deleteAddons,
  deleteBundle,
  deleteFilterExclusion,
  deleteFolder,
  deleteProfile,
  detachGameHook,
  detectGameAddonsPath,
  downloadWorkshopItem,
  evaluateFilterItems,
  fetchWorkshopItem,
  getDashboardSnapshot,
  getGameInstanceStatus,
  getLocalFilterStatus,
  getSteamCapabilities,
  getSubscribedWorkshopIds,
  importCollectionToFolder,
  importLoadOrderFromAddonlist,
  IpcError,
  isTauriRuntime,
  launchGame,
  moveAddons,
  moveAddonsToFolder,
  moveFolder,
  openExternalUrl,
  openInFileManager,
  previewRename,
  readCachedImage,
  rebuildBundles,
  resetAddonLoadOrder,
  resolveReconcileIssue,
  resolveReconcileIssuesBatch,
  rollRandomFolder,
  safeDeleteObsoleteDependency,
  saveConfig,
  saveFolder,
  saveProfile,
  scanWorkspace,
  searchByMapCode,
  searchWorkshop,
  setAddonLoadOrder,
  setBundleLocked,
  setFolderAddons,
  startLocalFilterService,
  stopLocalFilterService,
  subscribeCoreEvents,
  syncGameHotplug,
  syncWorkshop,
  testLocalFilterCommand,
  toggleAddons,
  toggleAddonsInFolder,
  toggleFolder,
  trackCollection,
  untrackCollection,
  updateWorkshopItem,
  upsertFilterExclusion,
  type CoreEvent,
} from './ipc';
import { createDefaultFilterConfig } from '../utils/contentFilter';

const invokeMock = vi.fn();
let listenCallback: ((event: { payload: CoreEvent }) => void) | null = null;
const listenMock = vi.fn(async (_event: string, cb: (event: { payload: CoreEvent }) => void) => {
  listenCallback = cb;
  return () => {
    listenCallback = null;
  };
});

vi.mock('@tauri-apps/api/core', () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
}));

vi.mock('@tauri-apps/api/event', () => ({
  listen: (...args: unknown[]) =>
    listenMock(...(args as [string, (event: { payload: CoreEvent }) => void])),
}));

describe('v2 IPC client wrapper', () => {
  beforeEach(() => {
    invokeMock.mockReset();
    listenMock.mockClear();
    listenCallback = null;
  });

  it('detects non-tauri browser preview safely', () => {
    expect(isTauriRuntime()).toBe(false);
  });

  it('forwards core v2 commands with exact snake/camel payload mapping', async () => {
    invokeMock.mockResolvedValue({});

    await getDashboardSnapshot();
    expect(invokeMock).toHaveBeenCalledWith('get_dashboard_snapshot');

    await scanWorkspace();
    expect(invokeMock).toHaveBeenCalledWith('scan_workspace');

    await detectGameAddonsPath();
    expect(invokeMock).toHaveBeenCalledWith('detect_game_addons_path');

    await getSteamCapabilities();
    expect(invokeMock).toHaveBeenCalledWith('get_steam_capabilities');

    await syncWorkshop();
    expect(invokeMock).toHaveBeenCalledWith('sync_workshop');

    await resolveReconcileIssue('overwritten_888', 'adopt_workshop_update');
    expect(invokeMock).toHaveBeenCalledWith('resolve_reconcile_issue', {
      issueId: 'overwritten_888',
      action: 'adopt_workshop_update',
    });

    await resolveReconcileIssuesBatch([
      { issueId: 'overwritten_888', action: 'adopt_workshop_update' },
    ]);
    expect(invokeMock).toHaveBeenCalledWith('resolve_reconcile_issues_batch', {
      items: [{ issueId: 'overwritten_888', action: 'adopt_workshop_update' }],
    });

    await searchWorkshop({ query: 'yama', tag: 'Campaigns', page: 2, pageSize: 24 });
    expect(invokeMock).toHaveBeenCalledWith('search_workshop', {
      query: { query: 'yama', tag: 'Campaigns', page: 2, pageSize: 24 },
    });

    await fetchWorkshopItem('2814104912');
    expect(invokeMock).toHaveBeenCalledWith('fetch_workshop_item', {
      workshopId: '2814104912',
    });

    await checkWorkshopDependencies('2814104912');
    expect(invokeMock).toHaveBeenCalledWith('check_workshop_dependencies', {
      workshopId: '2814104912',
    });

    await getSubscribedWorkshopIds();
    expect(invokeMock).toHaveBeenCalledWith('get_subscribed_workshop_ids');

    await downloadWorkshopItem('2814104912');
    expect(invokeMock).toHaveBeenCalledWith('download_workshop_item', {
      workshopId: '2814104912',
    });

    await downloadWorkshopItem('2814104912', 'Chernobyl: Chapter One');
    expect(invokeMock).toHaveBeenLastCalledWith('download_workshop_item', {
      workshopId: '2814104912',
      titleHint: 'Chernobyl: Chapter One',
    });

    await updateWorkshopItem('2814104912', 'Chernobyl: Chapter One');
    expect(invokeMock).toHaveBeenCalledWith('update_workshop_item', {
      workshopId: '2814104912',
      titleHint: 'Chernobyl: Chapter One',
    });

    await cancelDownload('2814104912');
    expect(invokeMock).toHaveBeenCalledWith('cancel_download', {
      workshopId: '2814104912',
    });

    await clearTask('task-dl-1');
    expect(invokeMock).toHaveBeenCalledWith('clear_task', {
      taskId: 'task-dl-1',
    });

    await clearFinishedTasks();
    expect(invokeMock).toHaveBeenCalledWith('clear_finished_tasks');

    await searchByMapCode('c1m1');
    expect(invokeMock).toHaveBeenCalledWith('search_by_map_code', { query: 'c1m1' });

    await readCachedImage('abc123_cover.jpg');
    expect(invokeMock).toHaveBeenCalledWith('read_cached_image', {
      cacheKey: 'abc123_cover.jpg',
    });

    await openExternalUrl('https://steamcommunity.com/sharedfiles/filedetails/?id=42');
    expect(invokeMock).toHaveBeenCalledWith('open_external_url', {
      url: 'https://steamcommunity.com/sharedfiles/filedetails/?id=42',
    });

    await openInFileManager('/addons/test.vpk');
    expect(invokeMock).toHaveBeenCalledWith('open_in_file_manager', {
      path: '/addons/test.vpk',
    });
  });

  it('forwards organize, safe uninstall, and config commands accurately', async () => {
    invokeMock.mockResolvedValue({});

    await rebuildBundles();
    expect(invokeMock).toHaveBeenCalledWith('rebuild_bundles');

    await createManualBundle('Pack A', ['ws:1', 'ws:2']);
    expect(invokeMock).toHaveBeenCalledWith('create_manual_bundle', {
      name: 'Pack A',
      memberAddonIds: ['ws:1', 'ws:2'],
    });

    await deleteBundle('bundle-1');
    expect(invokeMock).toHaveBeenCalledWith('delete_bundle', {
      bundleId: 'bundle-1',
    });

    await setBundleLocked('bundle-1', true);
    expect(invokeMock).toHaveBeenCalledWith('set_bundle_locked', {
      bundleId: 'bundle-1',
      locked: true,
    });

    await trackCollection('3499001245', true);
    expect(invokeMock).toHaveBeenCalledWith('track_collection', {
      collectionId: '3499001245',
      autoSync: true,
    });

    await untrackCollection('3499001245');
    expect(invokeMock).toHaveBeenCalledWith('untrack_collection', {
      collectionId: '3499001245',
    });

    const folderReq = {
      id: null,
      parentId: null,
      name: 'Campaigns',
      mode: 'single' as const,
      color: '#246A4D',
      note: 'One at a time',
      sortOrder: 0,
    };
    await saveFolder(folderReq);
    expect(invokeMock).toHaveBeenCalledWith('save_folder', { request: folderReq });

    await moveFolder('f1', 'f-parent', 2);
    expect(invokeMock).toHaveBeenCalledWith('move_folder', {
      folderId: 'f1',
      parentId: 'f-parent',
      sortOrder: 2,
    });

    await deleteFolder('f1', 'ungroup_subtree');
    expect(invokeMock).toHaveBeenCalledWith('delete_folder', {
      folderId: 'f1',
      policy: 'ungroup_subtree',
    });

    await moveAddonsToFolder(['ws:1', 'ws:2'], 'f1');
    expect(invokeMock).toHaveBeenCalledWith('move_addons_to_folder', {
      addonIds: ['ws:1', 'ws:2'],
      folderId: 'f1',
    });

    await setFolderAddons('f1', ['ws:1']);
    expect(invokeMock).toHaveBeenCalledWith('set_folder_addons', {
      folderId: 'f1',
      addonIds: ['ws:1'],
    });

    await toggleFolder('f1', true);
    expect(invokeMock).toHaveBeenCalledWith('toggle_folder', {
      folderId: 'f1',
      enabled: true,
    });

    await toggleAddonsInFolder('f1', ['ws:1'], true);
    expect(invokeMock).toHaveBeenCalledWith('toggle_addons_in_folder', {
      folderId: 'f1',
      addonIds: ['ws:1'],
      enabled: true,
    });

    await rollRandomFolder('f1');
    expect(invokeMock).toHaveBeenCalledWith('roll_random_folder', {
      folderId: 'f1',
    });

    await importCollectionToFolder('3499001245', 'f-root');
    expect(invokeMock).toHaveBeenCalledWith('import_collection_to_folder', {
      collectionId: '3499001245',
      parentId: 'f-root',
    });

    const profile = { id: 'p1', name: 'Friday', description: '', enabledAddonIds: ['ws:1'] };
    await saveProfile(profile);
    expect(invokeMock).toHaveBeenCalledWith('save_profile', { profile });

    await deleteProfile('p1');
    expect(invokeMock).toHaveBeenCalledWith('delete_profile', { profileId: 'p1' });

    await setAddonLoadOrder(['ws:2', 'ws:1']);
    expect(invokeMock).toHaveBeenCalledWith('set_addon_load_order', {
      addonIds: ['ws:2', 'ws:1'],
    });

    await resetAddonLoadOrder();
    expect(invokeMock).toHaveBeenCalledWith('reset_addon_load_order');

    await importLoadOrderFromAddonlist();
    expect(invokeMock).toHaveBeenCalledWith('import_load_order_from_addonlist');

    await safeDeleteObsoleteDependency('2814105100', true, false);
    expect(invokeMock).toHaveBeenCalledWith('safe_delete_obsolete_dependency', {
      workshopId: '2814105100',
      deleteDiskFile: true,
      purgeKnownRecord: false,
    });

    const rules = {
      enableWorkshopIdPrefix: true,
      enableGroupPrefix: true,
      convertFullwidthToHalfwidth: true,
      replaceDots: true,
      cleanNonAscii: false,
      invalidCharReplace: 'underscore' as const,
      maxFilenameLength: 0,
      enableRemoveDoubleSpaces: true,
      measureUtf8PathLimit: true,
    };
    await previewRename(rules, ['ws:1']);
    expect(invokeMock).toHaveBeenCalledWith('preview_rename', { rules, addonIds: ['ws:1'] });

    const config = {
      loadingDir: '/addons',
      workshopDir: '/addons/workshop',
      gameExePath: null,
      gameLaunchArgs: '',
      inheritSteamLaunchArgs: true,
      enableHotplug: false,
      enableLiveHotplug: true,
      downloadConcurrency: 2,
      maxDownloadRetries: 3,
      enableDummyBypass: true,
      autoAdoptNewWorkshopDownloads: false,
      gameUpdateDummyPolicy: 'ask' as const,
      disableSteamworksSdk: false,
      forceSteamworksSdkDownload: false,
      httpsOnly: true,
      sourceOrder: ['catalog-server'],
      renameRules: rules,
      filter: createDefaultFilterConfig(),
    };
    await saveConfig(config);
    expect(invokeMock).toHaveBeenCalledWith('save_config', { config });
  });

  it('forwards all 5 game instance and hotplug IPC commands with exact payload shapes', async () => {
    invokeMock.mockResolvedValue({});

    await getGameInstanceStatus();
    expect(invokeMock).toHaveBeenCalledWith('get_game_instance_status');

    await launchGame();
    expect(invokeMock).toHaveBeenCalledWith('launch_game', { request: {} });

    await launchGame({
      extraArgs: '-dev +sv_lan 1',
      map: 'c1m1_hotel',
    });
    expect(invokeMock).toHaveBeenCalledWith('launch_game', {
      request: {
        extraArgs: '-dev +sv_lan 1',
        map: 'c1m1_hotel',
      },
    });

    await attachGameHook();
    expect(invokeMock).toHaveBeenCalledWith('attach_game_hook');

    await detachGameHook();
    expect(invokeMock).toHaveBeenCalledWith('detach_game_hook');

    await syncGameHotplug();
    expect(invokeMock).toHaveBeenCalledWith('sync_game_hotplug', {
      forceFullReload: false,
    });

    await syncGameHotplug(true);
    expect(invokeMock).toHaveBeenCalledWith('sync_game_hotplug', {
      forceFullReload: true,
    });
  });

  it('forwards all 8 content filter, command ping, evaluation, and exclusion IPC commands', async () => {
    invokeMock.mockResolvedValue({});

    await getLocalFilterStatus();
    expect(invokeMock).toHaveBeenCalledWith('get_local_filter_status');

    await testLocalFilterCommand('python l4filter.py --stdio', '/opt/Left4Filters/deploy');
    expect(invokeMock).toHaveBeenCalledWith('test_local_filter_command', {
      command: 'python l4filter.py --stdio',
      workingDir: '/opt/Left4Filters/deploy',
    });

    await startLocalFilterService();
    expect(invokeMock).toHaveBeenCalledWith('start_local_filter_service');

    await stopLocalFilterService();
    expect(invokeMock).toHaveBeenCalledWith('stop_local_filter_service');

    const targets = [
      {
        targetKey: 'addon:ws:2814104912',
        addonId: 'ws:2814104912',
        workshopId: '2814104912',
        title: 'Sample Addon',
        tags: ['Campaign'],
        imageSources: ['https://example.com/cover.jpg'],
        revisionHint: 'rev-1',
        bypassCache: true,
      },
      {
        targetKey: 'ws:999999999',
        workshopId: '999999999',
        title: 'Broken Endpoint Target',
        tags: [],
        imageSources: [],
      },
    ];
    const batchResponse = {
      policySignature: 'pol_0123456789abcdef0123456789abcdef',
      items: [
        {
          targetKey: 'addon:ws:2814104912',
          status: 'completed' as const,
          complete: false,
          verdict: {
            targetKey: 'addon:ws:2814104912',
            revisionHint: 'rev-1',
            flagged: false,
            decisionSource: 'model_safe' as const,
            evaluatedScore: 0.02,
            probabilities: {
              prob: 0.02,
              goreProb: 0.01,
              nsfwProb: 0.01,
              scoringRevision: 'cat_r1',
            },
            textSensitive: false,
            titleSensitive: false,
            descriptionSensitive: false,
            imageSensitive: false,
            evaluatedImageIndices: [],
            sensitiveImageIndices: [],
            complete: false,
            evaluatedAt: '2026-11-25T00:00:00Z',
          },
        },
        {
          targetKey: 'ws:999999999',
          status: 'failed' as const,
          error: 'Inference upstream timeout',
        },
      ],
    };
    invokeMock.mockResolvedValueOnce(batchResponse);
    expect(await evaluateFilterItems(targets)).toEqual(batchResponse);
    expect(invokeMock).toHaveBeenCalledWith('evaluate_filter_items', { targets });

    const cacheClear = { count: 2, cacheGeneration: 1 };
    invokeMock.mockResolvedValueOnce(cacheClear);
    expect(await clearFilterCache()).toEqual(cacheClear);
    expect(invokeMock).toHaveBeenCalledWith('clear_filter_cache');

    const exclusionReq = {
      addonId: 'ws:2814104912',
      displayLevel: 'lazy_load' as const,
      bindFingerprint: true,
    };
    await upsertFilterExclusion(exclusionReq);
    expect(invokeMock).toHaveBeenCalledWith('upsert_filter_exclusion', {
      request: exclusionReq,
    });

    await deleteFilterExclusion('ws:2814104912');
    expect(invokeMock).toHaveBeenCalledWith('delete_filter_exclusion', {
      addonId: 'ws:2814104912',
    });
  });

  it('normalizes serialized CoreEvent payloads including nullable optional fields', async () => {
    const received: CoreEvent[] = [];
    const unlisten = await subscribeCoreEvents((ev) => received.push(ev));

    expect(listenMock).toHaveBeenCalledWith('l4a-core-event', expect.any(Function));
    listenCallback?.({
      payload: {
        type: 'download_progress',
        taskId: 't-1',
        workshopId: '2814104912',
        title: null,
        downloaded: 1024,
        total: null,
        percent: 42,
        speedBps: null,
      },
    });
    listenCallback?.({
      payload: {
        type: 'download_progress',
        taskId: 't-2',
        workshopId: '3011942811',
        title: 'Yama Campaign Remastered',
        downloaded: 2048,
        total: 4096,
        percent: 50,
        speedBps: 1048576,
      },
    });
    listenCallback?.({
      payload: {
        type: 'filter_verdicts_updated',
        policySignature: null,
        verdicts: [
          {
            targetKey: 'ws:3410887766',
            revisionHint: '1763900000:Crimson:imgs=1:https://example.com/0.jpg',
            flagged: true,
            decisionSource: 'model_direct_flag',
            evaluatedScore: 0.88,
            probabilities: { prob: 0.88, goreProb: 0.87, nsfwProb: 0.01 },
            textSensitive: true,
            titleSensitive: true,
            descriptionSensitive: false,
            imageSensitive: true,
            evaluatedImageIndices: [0],
            sensitiveImageIndices: [0],
            complete: true,
            evaluatedAt: '2026-11-25T00:00:00Z',
          },
        ],
      },
    });
    listenCallback?.({
      payload: {
        type: 'filter_verdicts_updated',
        policySignature: 'pol_abcdef0123456789abcdef0123456789',
        verdicts: [],
      },
    });
    listenCallback?.({
      payload: {
        type: 'missing_dependencies_detected',
        parentWorkshopId: '2814104912',
        parentTitle: null as unknown as string | undefined,
        dependencies: [
          {
            workshopId: '2814105100',
            title: null as unknown as string | undefined,
            required: true,
          },
          { workshopId: '2814105200', title: 'Chernobyl Music Pack', required: true },
        ],
      },
    });
    expect(received).toHaveLength(5);
    expect(received[0]).toEqual({
      type: 'download_progress',
      taskId: 't-1',
      workshopId: '2814104912',
      title: undefined,
      downloaded: 1024,
      total: undefined,
      percent: 42,
      speedBps: undefined,
    });
    expect(received[1]).toEqual({
      type: 'download_progress',
      taskId: 't-2',
      workshopId: '3011942811',
      title: 'Yama Campaign Remastered',
      downloaded: 2048,
      total: 4096,
      percent: 50,
      speedBps: 1048576,
    });
    expect(received[2]).toMatchObject({
      type: 'filter_verdicts_updated',
      policySignature: undefined,
      verdicts: [{ targetKey: 'ws:3410887766', flagged: true, complete: true }],
    });
    expect(received[3]).toEqual({
      type: 'filter_verdicts_updated',
      policySignature: 'pol_abcdef0123456789abcdef0123456789',
      verdicts: [],
    });
    expect(received[4]).toEqual({
      type: 'missing_dependencies_detected',
      parentWorkshopId: '2814104912',
      parentTitle: undefined,
      dependencies: [
        { workshopId: '2814105100', title: undefined, required: true },
        { workshopId: '2814105200', title: 'Chernobyl Music Pack', required: true },
      ],
    });
    listenCallback?.({
      payload: {
        type: 'game_instance_status_changed',
        status: {
          state: 'hook_ready',
          phase: 'main_menu',
          pid: 14550,
          exePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
          resolvedExePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
          hookDllStaged: true,
          insecureMode: true,
          canAttachHook: false,
          hookAttached: true,
          hookProtocolVersion: 1,
          currentMap: null,
          mountedVpkCount: 2,
          mountedAddonVpks: ['a.vpk', 'workshop/123.vpk'],
          pendingMainMenuSync: false,
          lastError: null,
        },
      },
    });
    listenCallback?.({
      payload: {
        type: 'addon_hotplug_applied',
        report: {
          applied: true,
          phase: 'main_menu',
          unmountedVpks: ['old.vpk'],
          mountedVpks: ['new.vpk'],
          executedCommands: ['update_addon_paths'],
          deferredToMainMenu: false,
          warnings: [],
        },
      },
    });
    expect(received).toHaveLength(7);
    expect(received[5]).toMatchObject({
      type: 'game_instance_status_changed',
      status: { state: 'hook_ready', hookAttached: true, mountedVpkCount: 2 },
    });
    expect(received[6]).toMatchObject({
      type: 'addon_hotplug_applied',
      report: { applied: true, mountedVpks: ['new.vpk'], unmountedVpks: ['old.vpk'] },
    });
    unlisten();
  });

  it('preserves results from a partially completed batch', async () => {
    const report = {
      items: [
        { addonId: 'first', status: 'applied' },
        {
          addonId: 'second',
          status: 'failed',
          error: { code: 'conflict', message: '目标文件已存在' },
        },
        { addonId: 'third', status: 'not_attempted' },
      ],
    };
    invokeMock.mockResolvedValue(report);
    const addonIds = ['first', 'second', 'third'];

    expect(await moveAddons(addonIds, 'loading')).toEqual(report);
    expect(invokeMock).toHaveBeenLastCalledWith('move_addons', {
      addonIds,
      targetDirType: 'loading',
    });

    await toggleAddons(addonIds, false);
    expect(invokeMock).toHaveBeenLastCalledWith('toggle_addons', {
      addonIds,
      enabled: false,
      allowWorkshopDir: false,
    });

    await applyRenames([['first', 'New name.vpk']]);
    expect(invokeMock).toHaveBeenLastCalledWith('apply_renames', {
      renames: [['first', 'New name.vpk']],
    });

    await deleteAddons(addonIds, true, false);
    expect(invokeMock).toHaveBeenLastCalledWith('delete_addons', {
      addonIds,
      deleteDiskFile: true,
      purgeKnownRecord: false,
    });

    await applyProfile('profile');
    expect(invokeMock).toHaveBeenLastCalledWith('apply_profile', { profileId: 'profile' });
  });

  it.each([
    [{ code: 'conflict', message: '对账问题已变化' }, 'conflict', '对账问题已变化'],
    ['invalid invoke arguments', 'ipc', 'invalid invoke arguments'],
  ])('exposes an IPC error code and message', async (rejection, code, message) => {
    invokeMock.mockRejectedValue(rejection);
    const result = scanWorkspace();
    await expect(result).rejects.toBeInstanceOf(IpcError);
    await expect(result).rejects.toMatchObject({ code, message });
  });
});

describe('browser preview store behaviors', () => {
  it('resolves workshop links/#IDs, honors sort, reinstalls uninstalled items, keeps uninstalled records, and applies reconcile actions', async () => {
    const { previewEngine } = await import('./previewStore');
    previewEngine.reset();

    const byUrl = await previewEngine.searchWorkshop({
      query: 'https://steamcommunity.com/sharedfiles/filedetails/?id=3499001245',
    });
    expect(byUrl.items.map((item) => item.workshopId)).toEqual(['3499001245']);

    const byHashId = await previewEngine.searchWorkshop({ query: '#2814104912' });
    expect(byHashId.items.map((item) => item.workshopId)).toEqual(['2814104912']);

    const byTitle = await previewEngine.searchWorkshop({ sort: 'title', pageSize: 20 });
    const titles = byTitle.items.map((item) => item.title);
    expect(titles).toEqual([...titles].sort((a, b) => a.localeCompare(b)));

    const byNewest = await previewEngine.searchWorkshop({ sort: 'newest', pageSize: 20 });
    const created = byNewest.items.map((item) => item.timeCreated ?? 0);
    expect(created).toEqual([...created].sort((a, b) => b - a));

    const reinstalled = await previewEngine.downloadWorkshopItem('3350912881');
    expect(reinstalled.installState).toBe('installed');
    expect(reinstalled.primaryDir).toBe('loading');

    const uninstallOnly = await previewEngine.deleteAddons(['ws:2814105100'], true, false);
    expect(uninstallOnly.items[0]?.status).toBe('applied');
    const afterUninstall = await previewEngine.getDashboardSnapshot();
    expect(afterUninstall.addons.find((a) => a.id === 'ws:2814105100')?.installState).toBe(
      'uninstalled_known',
    );

    const conflictPurge = await previewEngine.deleteAddons(['ws:2814104912'], false, true);
    expect(conflictPurge.items[0]?.status).toBe('failed');

    const afterSingle = await previewEngine.resolveReconcileIssue(
      'overwritten_2814104912@preview1',
      'adopt_workshop_update',
    );
    expect(afterSingle.addons.find((a) => a.id === 'ws:2814104912')?.updateAvailable).toBe(false);
    expect(afterSingle.openIssues.some((i) => i.id === 'overwritten_2814104912@preview1')).toBe(
      false,
    );

    const batchReport = await previewEngine.resolveReconcileIssuesBatch([
      {
        issueId: 'new_ws_3209812304@preview2',
        action: 'import_to_loading_and_create_dummy',
      },
    ]);
    const imported = batchReport.snapshot.addons.find((a) => a.id === 'ws:3209812304');
    expect(imported?.primaryDir).toBe('loading');
    expect(imported?.hasDummyBypass).toBe(true);
  });

  it('supports virtual folder tree CRUD, single-select mutual exclusion, random roll, and safe delete policies in preview mode', async () => {
    const { previewEngine } = await import('./previewStore');
    previewEngine.reset();

    const created = await previewEngine.saveFolder({
      id: null,
      parentId: 'fld-campaigns',
      name: 'Solo Skins',
      mode: 'single',
      color: '#6750A4',
      note: 'Only one active',
      sortOrder: null,
    });
    expect(created.parentId).toBe('fld-campaigns');

    // Move two loading addons into Solo Skins and verify Single mutual exclusion
    await previewEngine.moveAddonsToFolder(['ws:3011942811', 'ws:3120481120'], created.id);
    const report = await previewEngine.toggleAddonsInFolder(created.id, ['ws:3120481120'], true);
    expect(report.selectedAddonIds).toEqual(['ws:3120481120']);
    const snap1 = await previewEngine.getDashboardSnapshot();
    expect(snap1.addons.find((a) => a.id === 'ws:3120481120')?.enabled).toBe(true);
    expect(snap1.addons.find((a) => a.id === 'ws:3011942811')?.enabled).toBe(false);

    // Promote-children delete moves addons up to parent folder without deleting files
    await previewEngine.deleteFolder(created.id, 'promote_children');
    const snap2 = await previewEngine.getDashboardSnapshot();
    expect(snap2.folders.some((f) => f.id === created.id)).toBe(false);
    const parent = snap2.folders.find((f) => f.id === 'fld-campaigns');
    expect(parent?.addonIds).toContain('ws:3120481120');
    expect(snap2.addons.some((a) => a.id === 'ws:3120481120')).toBe(true);

    // Tracked collection 1-click import into a folder
    const importedFolder = await previewEngine.importCollectionToFolder('3499001245');
    expect(importedFolder.name).toBe('Friday Coop Essential Pack');
    expect(importedFolder.addonIds).toContain('ws:2814104912');
    expect(importedFolder.addonIds).toContain('ws:2814105100');

    // setFolderAddons cohesively removes a multi-part bundle when 1 part is unchecked, and cohesively expands when 1 part is added
    const removedCohesively = await previewEngine.setFolderAddons(importedFolder.id, [
      'ws:2814104912',
    ]);
    expect(removedCohesively.addonIds).not.toContain('ws:2814104912');
    expect(removedCohesively.addonIds).not.toContain('ws:2814105100');

    const addedCohesively = await previewEngine.setFolderAddons(importedFolder.id, [
      'ws:2814104912',
    ]);
    expect(addedCohesively.addonIds).toContain('ws:2814104912');
    expect(addedCohesively.addonIds).toContain('ws:2814105100');

    // toggleAddons refuses workshop-dir files when allowWorkshopDir is false
    const wsBlocked = await previewEngine.toggleAddons(['ws:3209812304'], false, false);
    expect(wsBlocked.items[0]).toMatchObject({
      status: 'failed',
      error: { code: 'conflict' },
    });

    // Disabling an active child subfolder updates its Single parent's remembered branch
    const singleRoot = await previewEngine.saveFolder({
      id: null,
      parentId: null,
      name: 'Single Root',
      mode: 'single',
      color: '#006399',
      note: '',
      sortOrder: null,
    });
    const childA = await previewEngine.saveFolder({
      id: null,
      parentId: singleRoot.id,
      name: 'Branch A',
      mode: 'lockstep',
      color: '#006399',
      note: '',
      sortOrder: null,
    });
    const childB = await previewEngine.saveFolder({
      id: null,
      parentId: singleRoot.id,
      name: 'Branch B',
      mode: 'lockstep',
      color: '#006399',
      note: '',
      sortOrder: null,
    });
    await previewEngine.moveAddonsToFolder(['ws:3011942811'], childA.id);
    await previewEngine.moveAddonsToFolder(['ws:3120481120'], childB.id);
    await previewEngine.toggleFolder(childB.id, true);
    await previewEngine.toggleFolder(childB.id, false);
    await previewEngine.toggleFolder(singleRoot.id, true);
    const snapRemembered = await previewEngine.getDashboardSnapshot();
    expect(snapRemembered.addons.find((a) => a.id === 'ws:3120481120')?.enabled).toBe(true);
    expect(snapRemembered.addons.find((a) => a.id === 'ws:3011942811')?.enabled).toBe(false);
  });
});
