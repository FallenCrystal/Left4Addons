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
  createDefaultGameInstanceStatus,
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

const sampleRenameRules = {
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

const sampleConfig = {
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
  renameRules: sampleRenameRules,
  filter: createDefaultFilterConfig(),
};

const sampleFolderReq = {
  id: null,
  parentId: null,
  name: 'Campaigns',
  mode: 'single' as const,
  color: '#246A4D',
  note: 'One at a time',
  sortOrder: 0,
};

const sampleProfile = { id: 'p1', name: 'Friday', description: '', enabledAddonIds: ['ws:1'] };

const sampleFilterTargets = [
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

const sampleExclusionReq = {
  addonId: 'ws:2814104912',
  displayLevel: 'lazy_load' as const,
  bindFingerprint: true,
};

const sampleSearchQuery = {
  query: 'yama',
  tag: 'Campaigns',
  page: 2,
  pageSize: 24,
  searchSource: 'catalog' as const,
};

const IPC_FORWARD_CASES: ReadonlyArray<
  readonly [string, () => Promise<unknown>, Record<string, unknown>?]
> = [
  ['get_dashboard_snapshot', () => getDashboardSnapshot()],
  ['scan_workspace', () => scanWorkspace()],
  ['detect_game_addons_path', () => detectGameAddonsPath()],
  ['get_steam_capabilities', () => getSteamCapabilities()],
  ['sync_workshop', () => syncWorkshop()],
  [
    'resolve_reconcile_issue',
    () => resolveReconcileIssue('overwritten_888', 'adopt_workshop_update'),
    { issueId: 'overwritten_888', action: 'adopt_workshop_update' },
  ],
  [
    'resolve_reconcile_issues_batch',
    () => resolveReconcileIssuesBatch([{ issueId: 'overwritten_888', action: 'adopt_workshop_update' }]),
    { items: [{ issueId: 'overwritten_888', action: 'adopt_workshop_update' }] },
  ],
  ['search_workshop', () => searchWorkshop(sampleSearchQuery), { query: sampleSearchQuery }],
  ['fetch_workshop_item', () => fetchWorkshopItem('2814104912'), { workshopId: '2814104912' }],
  [
    'check_workshop_dependencies',
    () => checkWorkshopDependencies('2814104912'),
    { workshopId: '2814104912' },
  ],
  ['get_subscribed_workshop_ids', () => getSubscribedWorkshopIds()],
  ['download_workshop_item', () => downloadWorkshopItem('2814104912'), { workshopId: '2814104912' }],
  [
    'download_workshop_item',
    () => downloadWorkshopItem('2814104912', 'Chernobyl: Chapter One'),
    { workshopId: '2814104912', titleHint: 'Chernobyl: Chapter One' },
  ],
  [
    'update_workshop_item',
    () => updateWorkshopItem('2814104912', 'Chernobyl: Chapter One'),
    { workshopId: '2814104912', titleHint: 'Chernobyl: Chapter One' },
  ],
  ['cancel_download', () => cancelDownload('2814104912'), { workshopId: '2814104912' }],
  ['clear_task', () => clearTask('task-dl-1'), { taskId: 'task-dl-1' }],
  ['clear_finished_tasks', () => clearFinishedTasks()],
  ['search_by_map_code', () => searchByMapCode('c1m1'), { query: 'c1m1' }],
  ['read_cached_image', () => readCachedImage('abc123_cover.jpg'), { cacheKey: 'abc123_cover.jpg' }],
  [
    'open_external_url',
    () => openExternalUrl('https://steamcommunity.com/sharedfiles/filedetails/?id=42'),
    { url: 'https://steamcommunity.com/sharedfiles/filedetails/?id=42' },
  ],
  ['open_in_file_manager', () => openInFileManager('/addons/test.vpk'), { path: '/addons/test.vpk' }],
  ['rebuild_bundles', () => rebuildBundles()],
  [
    'create_manual_bundle',
    () => createManualBundle('Pack A', ['ws:1', 'ws:2']),
    { name: 'Pack A', memberAddonIds: ['ws:1', 'ws:2'] },
  ],
  ['delete_bundle', () => deleteBundle('bundle-1'), { bundleId: 'bundle-1' }],
  [
    'set_bundle_locked',
    () => setBundleLocked('bundle-1', true),
    { bundleId: 'bundle-1', locked: true },
  ],
  [
    'track_collection',
    () => trackCollection('3499001245', true),
    { collectionId: '3499001245', autoSync: true },
  ],
  ['untrack_collection', () => untrackCollection('3499001245'), { collectionId: '3499001245' }],
  ['save_folder', () => saveFolder(sampleFolderReq), { request: sampleFolderReq }],
  [
    'move_folder',
    () => moveFolder('f1', 'f-parent', 2),
    { folderId: 'f1', parentId: 'f-parent', sortOrder: 2 },
  ],
  [
    'delete_folder',
    () => deleteFolder('f1', 'ungroup_subtree'),
    { folderId: 'f1', policy: 'ungroup_subtree' },
  ],
  [
    'move_addons_to_folder',
    () => moveAddonsToFolder(['ws:1', 'ws:2'], 'f1'),
    { addonIds: ['ws:1', 'ws:2'], folderId: 'f1' },
  ],
  ['set_folder_addons', () => setFolderAddons('f1', ['ws:1']), { folderId: 'f1', addonIds: ['ws:1'] }],
  ['toggle_folder', () => toggleFolder('f1', true), { folderId: 'f1', enabled: true }],
  [
    'toggle_addons_in_folder',
    () => toggleAddonsInFolder('f1', ['ws:1'], true),
    { folderId: 'f1', addonIds: ['ws:1'], enabled: true },
  ],
  ['roll_random_folder', () => rollRandomFolder('f1'), { folderId: 'f1' }],
  [
    'import_collection_to_folder',
    () => importCollectionToFolder('3499001245', 'f-root'),
    { collectionId: '3499001245', parentId: 'f-root' },
  ],
  ['save_profile', () => saveProfile(sampleProfile), { profile: sampleProfile }],
  ['delete_profile', () => deleteProfile('p1'), { profileId: 'p1' }],
  [
    'set_addon_load_order',
    () => setAddonLoadOrder(['ws:2', 'ws:1']),
    { addonIds: ['ws:2', 'ws:1'] },
  ],
  ['reset_addon_load_order', () => resetAddonLoadOrder()],
  [
    'safe_delete_obsolete_dependency',
    () => safeDeleteObsoleteDependency('2814105100', true, false),
    { workshopId: '2814105100', deleteDiskFile: true, purgeKnownRecord: false },
  ],
  [
    'preview_rename',
    () => previewRename(sampleRenameRules, ['ws:1']),
    { rules: sampleRenameRules, addonIds: ['ws:1'] },
  ],
  ['save_config', () => saveConfig(sampleConfig), { config: sampleConfig }],
  ['get_game_instance_status', () => getGameInstanceStatus()],
  ['launch_game', () => launchGame(), { request: {} }],
  [
    'launch_game',
    () => launchGame({ extraArgs: '-dev +sv_lan 1', map: 'c1m1_hotel' }),
    { request: { extraArgs: '-dev +sv_lan 1', map: 'c1m1_hotel' } },
  ],
  ['attach_game_hook', () => attachGameHook()],
  ['detach_game_hook', () => detachGameHook()],
  ['sync_game_hotplug', () => syncGameHotplug(), { forceFullReload: false }],
  ['sync_game_hotplug', () => syncGameHotplug(true), { forceFullReload: true }],
  ['get_local_filter_status', () => getLocalFilterStatus()],
  [
    'test_local_filter_command',
    () => testLocalFilterCommand('python l4filter.py --stdio', '/opt/Left4Filters/deploy'),
    { command: 'python l4filter.py --stdio', workingDir: '/opt/Left4Filters/deploy' },
  ],
  ['start_local_filter_service', () => startLocalFilterService()],
  ['stop_local_filter_service', () => stopLocalFilterService()],
  [
    'evaluate_filter_items',
    () => evaluateFilterItems(sampleFilterTargets),
    { targets: sampleFilterTargets },
  ],
  ['clear_filter_cache', () => clearFilterCache()],
  [
    'upsert_filter_exclusion',
    () => upsertFilterExclusion(sampleExclusionReq),
    { request: sampleExclusionReq },
  ],
  ['delete_filter_exclusion', () => deleteFilterExclusion('ws:2814104912'), { addonId: 'ws:2814104912' }],
];

describe('v2 IPC client wrapper', () => {
  beforeEach(() => {
    invokeMock.mockReset();
    listenMock.mockClear();
    listenCallback = null;
  });

  it('detects non-tauri browser preview safely', () => {
    expect(isTauriRuntime()).toBe(false);
  });

  it.each(IPC_FORWARD_CASES.map(([cmd, call, payload]) => ({ cmd, call, payload })))(
    'forwards $cmd with exact payload mapping',
    async ({ cmd, call, payload }) => {
      invokeMock.mockResolvedValue({});
      await call();
      if (payload === undefined) expect(invokeMock).toHaveBeenCalledWith(cmd);
      else expect(invokeMock).toHaveBeenCalledWith(cmd, payload);
    },
  );

  it('returns filter evaluation and cache clear payloads verbatim', async () => {
    const batchResponse = {
      policySignature: 'pol_0123456789abcdef0123456789abcdef',
      items: [
        { targetKey: 'addon:ws:2814104912', status: 'completed' as const, complete: false },
        { targetKey: 'ws:999999999', status: 'failed' as const, error: 'Inference upstream timeout' },
      ],
    };
    invokeMock.mockResolvedValueOnce(batchResponse);
    expect(await evaluateFilterItems(sampleFilterTargets)).toEqual(batchResponse);

    const cacheClear = { count: 2, cacheGeneration: 1 };
    invokeMock.mockResolvedValueOnce(cacheClear);
    expect(await clearFilterCache()).toEqual(cacheClear);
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
    listenCallback?.({
      payload: {
        type: 'game_instance_status_changed',
        status: {
          ...createDefaultGameInstanceStatus(),
          state: 'hook_ready',
          phase: 'main_menu',
          pid: 14550,
          exePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
          resolvedExePath: 'C:/Steam/steamapps/common/Left 4 Dead 2/left4dead2.exe',
          hookDllStaged: true,
          insecureMode: true,
          hookAttached: true,
          hookProtocolVersion: 1,
          mountedVpkCount: 2,
          mountedAddonVpks: ['a.vpk', 'workshop/123.vpk'],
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
    expect(received[1]).toMatchObject({
      type: 'download_progress',
      taskId: 't-2',
      title: 'Yama Campaign Remastered',
      total: 4096,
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

    await previewEngine.moveAddonsToFolder(['ws:3011942811', 'ws:3120481120'], created.id);
    const report = await previewEngine.toggleAddonsInFolder(created.id, ['ws:3120481120'], true);
    expect(report.selectedAddonIds).toEqual(['ws:3120481120']);
    const snap1 = await previewEngine.getDashboardSnapshot();
    expect(snap1.addons.find((a) => a.id === 'ws:3120481120')?.enabled).toBe(true);
    expect(snap1.addons.find((a) => a.id === 'ws:3011942811')?.enabled).toBe(false);

    await previewEngine.deleteFolder(created.id, 'promote_children');
    const snap2 = await previewEngine.getDashboardSnapshot();
    expect(snap2.folders.some((f) => f.id === created.id)).toBe(false);
    expect(snap2.folders.find((f) => f.id === 'fld-campaigns')?.addonIds).toContain('ws:3120481120');
    expect(snap2.addons.some((a) => a.id === 'ws:3120481120')).toBe(true);

    const importedFolder = await previewEngine.importCollectionToFolder('3499001245');
    expect(importedFolder.name).toBe('Friday Coop Essential Pack');
    expect(importedFolder.addonIds).toContain('ws:2814104912');
    expect(importedFolder.addonIds).toContain('ws:2814105100');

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

    const wsBlocked = await previewEngine.toggleAddons(['ws:3209812304'], false, false);
    expect(wsBlocked.items[0]).toMatchObject({
      status: 'failed',
      error: { code: 'conflict' },
    });
  });
});
