// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type { AddonFolder, AddonSummary, BundleRecord } from '../../../api/ipc';
import { evaluateOrganizeDrop } from './dragRules';
import {
  buildCohesiveFolderLookup,
  buildFolderTree,
  collectDescendantFolderIds,
  findRuleEnforcingFolderId,
  getFolderPathString,
  hasSingleFolderBatchConflict,
  partitionBatchToggleTargets,
  resolveBundleFolderId,
} from './treeHelpers';

const makeAddon = (id: string, overrides: Partial<AddonSummary> = {}): AddonSummary => ({
  id,
  title: id,
  categories: [],
  maps: [],
  filesCount: 1,
  fileSize: 1024,
  installState: 'installed',
  primaryDir: 'loading',
  enabled: true,
  hasDummyBypass: false,
  updateAvailable: false,
  remoteStatus: 'active',
  addonInfo: {},
  ...overrides,
});

const makeFolder = (id: string, overrides: Partial<AddonFolder> = {}): AddonFolder => ({
  id,
  parentId: null,
  name: id,
  mode: 'normal',
  note: '',
  sortOrder: 0,
  addonIds: [],
  ...overrides,
});

describe('organize treeHelpers', () => {
  it('builds nested trees, keeps multi-part bundles cohesive, and computes unorganized items', () => {
    const addons = [
      makeAddon('ws:1', { categories: ['Campaign'], enabled: true, fileSize: 100 }),
      makeAddon('ws:2', { categories: ['Campaign'], enabled: true, fileSize: 200 }),
      makeAddon('ws:3', { categories: ['Weapon'], enabled: false, fileSize: 300 }),
      makeAddon('ws:4', { categories: ['Skin'], enabled: true, fileSize: 400 }),
    ];
    const addonsById = new Map(addons.map((a) => [a.id, a]));
    const bundles: BundleRecord[] = [
      { id: 'bundle:camp', name: 'Camp Bundle', kind: 'campaign_parts', locked: false, memberAddonIds: ['ws:1', 'ws:2'], maps: [] },
    ];
    const folders: AddonFolder[] = [
      makeFolder('f-root', { name: 'Campaigns', sortOrder: 0 }),
      makeFolder('f-sub', { parentId: 'f-root', name: 'Featured', sortOrder: 0, addonIds: ['ws:1'] }),
      makeFolder('f-wep', { name: 'Weapons', mode: 'single_random', sortOrder: 1, addonIds: ['ws:3'] }),
    ];

    const tree = buildFolderTree(folders, addons, addonsById, bundles, true);
    expect(tree.roots.map((n) => n.folder.id)).toEqual(['f-root', 'f-wep']);
    expect(tree.byId.get('f-root')?.children.map((n) => n.folder.id)).toEqual(['f-sub']);
    expect(tree.bundleToFolderId.get('bundle:camp')).toBe('f-sub');

    const subNode = tree.byId.get('f-sub')!;
    expect(subNode.directAddonIds).toEqual(['ws:1', 'ws:2']);
    expect(subNode.recursiveItemCount).toBe(1);
    expect(subNode.pathLabel).toBe('Campaigns / Featured');
    expect(subNode.totalSize).toBe(300);
    expect(subNode.activeLogicalUnits).toBe(1);
    expect(tree.unorganizedAddonIds).toEqual(['ws:4']);
    expect(getFolderPathString('f-sub', folders)).toBe('Campaigns / Featured');
  });

  it('safely handles cyclic folder parent references without infinite loops', () => {
    const folders = [makeFolder('a', { parentId: 'b', name: 'A' }), makeFolder('b', { parentId: 'a', name: 'B' })];
    const tree = buildFolderTree(folders, [], new Map(), [], true);
    expect(tree.byId.size).toBe(2);
    expect(collectDescendantFolderIds('a', folders)).toEqual(new Set(['a', 'b']));
  });

  it('detects direct and ancestor rule-enforcing folders and partitions batch toggle targets', () => {
    const folders: AddonFolder[] = [
      makeFolder('f-single', { mode: 'single', addonIds: ['a1', 'a1b'] }),
      makeFolder('f-single-child-a', { parentId: 'f-single', addonIds: ['a2', 'a2b'] }),
      makeFolder('f-single-child-b', { parentId: 'f-single', addonIds: ['a8'] }),
      makeFolder('f-lock', { mode: 'lockstep', addonIds: ['a3'] }),
      makeFolder('f-lock-child', { parentId: 'f-lock', addonIds: ['a4'] }),
      makeFolder('f-lock-nested', { parentId: 'f-lock', mode: 'lockstep', addonIds: ['a6'] }),
      makeFolder('f-lock-single', { parentId: 'f-lock', mode: 'single', addonIds: ['a7'] }),
      makeFolder('f-lock-single-norm', { parentId: 'f-lock-single', addonIds: ['a9'] }),
      makeFolder('f-normal', { addonIds: ['a5'] }),
    ];

    const expectedRuleFolder: Array<[string, string | null]> = [
      ['a1', 'f-single'],
      ['a2', 'f-single-child-a'],
      ['a3', 'f-lock'],
      ['a4', 'f-lock'],
      ['a6', 'f-lock'],
      ['a7', 'f-lock-single'],
      ['a9', 'f-lock-single-norm'],
      ['a5', null],
      ['unorganized', null],
    ];
    for (const [id, expected] of expectedRuleFolder) {
      expect(findRuleEnforcingFolderId(id, folders)).toBe(expected);
    }

    const { cohesiveAddonFolder } = buildCohesiveFolderLookup(folders, [], new Map());
    expect(hasSingleFolderBatchConflict(['a2', 'a2b'], folders, [], cohesiveAddonFolder)).toBe(false);
    expect(hasSingleFolderBatchConflict(['a2', 'a8'], folders, [], cohesiveAddonFolder)).toBe(true);
    expect(hasSingleFolderBatchConflict(['a1', 'a1b'], folders, [], cohesiveAddonFolder)).toBe(true);

    const partitioned = partitionBatchToggleTargets(['a5', 'a2', 'a2b', 'a8'], folders, [], cohesiveAddonFolder, true);
    expect(partitioned.unruledIds).toEqual(['a5']);
    expect(partitioned.ruledByFolder.get('f-single-child-a')).toEqual(['a2', 'a2b']);
    expect(partitioned.ruledByFolder.has('f-single-child-b')).toBe(false);
  });

  it('resolves bundle folder by majority placement and validates pointer drop targets', () => {
    const addons = [makeAddon('1'), makeAddon('2'), makeAddon('3')];
    const bundle: BundleRecord = { id: 'b1', name: 'B1', kind: 'campaign_parts', locked: false, memberAddonIds: ['1', '2', '3'], maps: [] };
    expect(
      resolveBundleFolderId(bundle, new Map(addons.map((a) => [a.id, a])), new Map([['1', 'f-a'], ['2', 'f-b'], ['3', 'f-b']])),
    ).toBe('f-b');

    const folders: AddonFolder[] = [
      makeFolder('f-root', { addonIds: ['1'] }),
      makeFolder('f-child', { parentId: 'f-root', addonIds: ['2'] }),
      makeFolder('f-other'),
    ];
    const addonSrc = { kind: 'addons' as const, addonIds: ['1'], label: 'Addon 1', count: 1 };
    const rootFolderSrc = { kind: 'folder' as const, folderId: 'f-root', label: 'Campaigns', parentId: null };
    const childFolderSrc = { kind: 'folder' as const, folderId: 'f-child', label: 'Featured', parentId: 'f-root' };

    const dropCases: Array<[Parameters<typeof evaluateOrganizeDrop>[0], 'folder' | 'unorganized' | 'root', string | null, boolean, boolean]> = [
      [addonSrc, 'folder', 'f-root', false, false],
      [addonSrc, 'folder', 'f-other', true, true],
      [addonSrc, 'unorganized', null, true, true],
      [addonSrc, 'root', null, false, false],
      [rootFolderSrc, 'folder', 'f-child', true, false],
      [rootFolderSrc, 'root', null, false, false],
      [childFolderSrc, 'root', null, true, true],
    ];
    for (const [src, kind, fid, applicable, valid] of dropCases) {
      expect(evaluateOrganizeDrop(src, kind, fid, folders)).toEqual({ applicable, valid });
    }
  });

  it('computes activeSingleUnit and recursive canEnableMore/isEffectivelyActive for nested single-select subfolders', () => {
    const bgm1 = makeAddon('bgm1', { enabled: true });
    const bgm2 = makeAddon('bgm2', { enabled: false });
    const mdl1 = makeAddon('mdl1', { enabled: true });
    const mdl2 = makeAddon('mdl2', { enabled: false });
    const addons = [bgm1, bgm2, mdl1, mdl2];
    const folders: AddonFolder[] = [
      makeFolder('tank', { name: 'Tank', sortOrder: 0 }),
      makeFolder('bgm', { parentId: 'tank', name: 'BGM', mode: 'single', addonIds: ['bgm1', 'bgm2'] }),
      makeFolder('model', { parentId: 'tank', name: 'Model', mode: 'single', addonIds: ['mdl1', 'mdl2'] }),
    ];

    const tree = buildFolderTree(folders, addons, new Map(addons.map((a) => [a.id, a])), [], true);
    const tank = tree.byId.get('tank')!;
    const bgm = tree.byId.get('bgm')!;
    const model = tree.byId.get('model')!;

    expect(bgm.activeLogicalUnits).toBe(1);
    expect(bgm.activeSingleUnit).toEqual({ kind: 'addon', addon: bgm1 });
    expect(bgm.canEnableMore).toBe(false);
    expect(bgm.isEffectivelyActive).toBe(true);

    expect(model.activeLogicalUnits).toBe(1);
    expect(model.activeSingleUnit).toEqual({ kind: 'addon', addon: mdl1 });
    expect(model.canEnableMore).toBe(false);
    expect(model.isEffectivelyActive).toBe(true);

    expect(tank.subtreeEnabledLoading.length).toBe(2);
    expect(tank.subtreeLoading.length).toBe(4);
    expect(tank.canEnableMore).toBe(false);
    expect(tank.hasAnyEnabled).toBe(true);
    expect(tank.isEffectivelyActive).toBe(true);
    expect(tank.hasSubtreeConflict).toBe(false);

    const addonsPartial = [bgm1, bgm2, makeAddon('mdl1', { enabled: false }), mdl2];
    const treePartial = buildFolderTree(folders, addonsPartial, new Map(addonsPartial.map((a) => [a.id, a])), [], true);
    expect(treePartial.byId.get('model')!.canEnableMore).toBe(true);
    expect(treePartial.byId.get('model')!.activeSingleUnit).toBeNull();
    expect(treePartial.byId.get('tank')!.canEnableMore).toBe(true);
    expect(treePartial.byId.get('tank')!.isEffectivelyActive).toBe(false);
  });

  it('never leaks bundles from outside the scoped addons array in buildLibraryDisplayItems', async () => {
    const { buildLibraryDisplayItems } = await import('../library/helpers');
    const c1 = makeAddon('ws:c1', { categories: ['Campaign'], title: 'Chernobyl Part 1' });
    const c2 = makeAddon('ws:c2', { categories: ['Campaign'], title: 'Chernobyl Part 2' });
    const other = makeAddon('ws:other', { categories: ['Weapon'], title: 'M4A1' });
    const addonsById = new Map([c1, c2, other].map((a) => [a.id, a]));
    const bundles: BundleRecord[] = [
      { id: 'b:camp', name: 'Chernobyl', kind: 'campaign_parts', locked: false, memberAddonIds: ['ws:c1', 'ws:c2'], maps: [] },
    ];
    const baseOpts = {
      addonsById,
      bundles,
      collapseBundles: true,
      externalFilter: null,
      scope: 'all' as const,
      effectiveCategory: 'All',
      trimmedQuery: '',
      sortBy: 'title' as const,
      namePreference: 'workshop_title' as const,
    };

    const unorganizedView = buildLibraryDisplayItems({ ...baseOpts, addons: [other] });
    expect(unorganizedView.displayItems).toHaveLength(1);
    expect(unorganizedView.displayItems[0]).toEqual({ kind: 'addon', addon: other });
    expect(buildLibraryDisplayItems({ ...baseOpts, addons: [] }).displayItems).toHaveLength(0);
  });
});
