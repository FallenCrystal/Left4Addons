// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type { AddonFolder, AddonSummary, BundleRecord } from '../../../api/ipc';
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
import { evaluateOrganizeDrop } from './useOrganizeDragDrop';

function makeAddon(id: string, overrides: Partial<AddonSummary> = {}): AddonSummary {
  return {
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
  };
}

function makeFolder(id: string, overrides: Partial<AddonFolder> = {}): AddonFolder {
  return {
    id,
    parentId: null,
    name: id,
    mode: 'normal',
    note: '',
    sortOrder: 0,
    addonIds: [],
    ...overrides,
  };
}

describe('organize treeHelpers', () => {
  it('builds nested trees, keeps multi-part bundles cohesive, and computes unorganized items', () => {
    const a1 = makeAddon('ws:1', { categories: ['Campaign'], enabled: true, fileSize: 100 });
    const a2 = makeAddon('ws:2', { categories: ['Campaign'], enabled: true, fileSize: 200 });
    const a3 = makeAddon('ws:3', { categories: ['Weapon'], enabled: false, fileSize: 300 });
    const a4 = makeAddon('ws:4', { categories: ['Skin'], enabled: true, fileSize: 400 });
    const addons = [a1, a2, a3, a4];
    const addonsById = new Map(addons.map((a) => [a.id, a]));

    // Only Part 1 (`ws:1`) is explicitly stored in `f-sub`; Part 2 (`ws:2`) should follow cohesively.
    const bundles: BundleRecord[] = [
      {
        id: 'bundle:camp',
        name: 'Camp Bundle',
        kind: 'campaign_parts',
        locked: false,
        memberAddonIds: ['ws:1', 'ws:2'],
        maps: [],
      },
    ];
    const folders: AddonFolder[] = [
      makeFolder('f-root', { name: 'Campaigns', sortOrder: 0 }),
      makeFolder('f-sub', {
        parentId: 'f-root',
        name: 'Featured',
        sortOrder: 0,
        addonIds: ['ws:1'],
      }),
      makeFolder('f-wep', {
        name: 'Weapons',
        mode: 'single_random',
        sortOrder: 1,
        addonIds: ['ws:3'],
      }),
    ];

    const tree = buildFolderTree(folders, addons, addonsById, bundles, true);

    expect(tree.roots.map((n) => n.folder.id)).toEqual(['f-root', 'f-wep']);
    expect(tree.byId.get('f-root')?.children.map((n) => n.folder.id)).toEqual(['f-sub']);
    expect(tree.bundleToFolderId.get('bundle:camp')).toBe('f-sub');

    const subNode = tree.byId.get('f-sub')!;
    // Both parts are cohesively attributed to f-sub, counted as 1 logical collapsed item!
    expect(subNode.directAddonIds).toEqual(['ws:1', 'ws:2']);
    expect(subNode.recursiveItemCount).toBe(1);
    expect(subNode.pathLabel).toBe('Campaigns / Featured');
    expect(subNode.totalSize).toBe(300);
    expect(subNode.activeLogicalUnits).toBe(1);

    // Only ws:4 remains unorganized (ws:2 was cohesively claimed by Camp Bundle in f-sub).
    expect(tree.unorganizedAddonIds).toEqual(['ws:4']);
    expect(getFolderPathString('f-sub', folders)).toBe('Campaigns / Featured');
  });

  it('safely handles cyclic folder parent references without infinite loops', () => {
    const folders: AddonFolder[] = [
      makeFolder('a', { parentId: 'b', name: 'A' }),
      makeFolder('b', { parentId: 'a', name: 'B' }),
    ];
    const tree = buildFolderTree(folders, [], new Map(), [], true);
    expect(tree.byId.size).toBe(2);
    expect(collectDescendantFolderIds('a', folders)).toEqual(new Set(['a', 'b']));
  });

  it('detects direct and ancestor rule-enforcing folders and partitions batch toggle targets', () => {
    const folders: AddonFolder[] = [
      makeFolder('f-single', { mode: 'single', addonIds: ['a1', 'a1b'] }),
      makeFolder('f-single-child-a', {
        parentId: 'f-single',
        mode: 'normal',
        addonIds: ['a2', 'a2b'],
      }),
      makeFolder('f-single-child-b', {
        parentId: 'f-single',
        mode: 'normal',
        addonIds: ['a8'],
      }),
      makeFolder('f-lock', { mode: 'lockstep', addonIds: ['a3'] }),
      makeFolder('f-lock-child', { parentId: 'f-lock', mode: 'normal', addonIds: ['a4'] }),
      makeFolder('f-lock-nested', { parentId: 'f-lock', mode: 'lockstep', addonIds: ['a6'] }),
      makeFolder('f-lock-single', { parentId: 'f-lock', mode: 'single', addonIds: ['a7'] }),
      makeFolder('f-lock-single-norm', {
        parentId: 'f-lock-single',
        mode: 'normal',
        addonIds: ['a9'],
      }),
      makeFolder('f-normal', { mode: 'normal', addonIds: ['a5'] }),
    ];

    expect(findRuleEnforcingFolderId('a1', folders)).toBe('f-single');
    expect(findRuleEnforcingFolderId('a2', folders)).toBe('f-single-child-a');
    expect(findRuleEnforcingFolderId('a3', folders)).toBe('f-lock');
    expect(findRuleEnforcingFolderId('a4', folders)).toBe('f-lock');
    expect(findRuleEnforcingFolderId('a6', folders)).toBe('f-lock');
    expect(findRuleEnforcingFolderId('a7', folders)).toBe('f-lock-single');
    // Lockstep -> Single -> Normal must target the Normal leaf so Single knows which branch was chosen!
    expect(findRuleEnforcingFolderId('a9', folders)).toBe('f-lock-single-norm');
    expect(findRuleEnforcingFolderId('a5', folders)).toBeNull();
    expect(findRuleEnforcingFolderId('unorganized', folders)).toBeNull();

    const { cohesiveAddonFolder } = buildCohesiveFolderLookup(folders, [], new Map());
    // Two siblings inside the SAME Normal child under a Single parent do NOT conflict!
    expect(
      hasSingleFolderBatchConflict(['a2', 'a2b'], folders, [], cohesiveAddonFolder),
    ).toBe(false);
    // Two items in DIFFERENT branches of a Single parent DO conflict!
    expect(
      hasSingleFolderBatchConflict(['a2', 'a8'], folders, [], cohesiveAddonFolder),
    ).toBe(true);
    expect(
      hasSingleFolderBatchConflict(['a1', 'a1b'], folders, [], cohesiveAddonFolder),
    ).toBe(true);

    const partitioned = partitionBatchToggleTargets(
      ['a5', 'a2', 'a2b', 'a8'],
      folders,
      [],
      cohesiveAddonFolder,
      true,
    );
    expect(partitioned.unruledIds).toEqual(['a5']);
    expect(partitioned.ruledByFolder.get('f-single-child-a')).toEqual(['a2', 'a2b']);
    expect(partitioned.ruledByFolder.has('f-single-child-b')).toBe(false);
  });

  it('resolves bundle folder by majority placement and validates pointer drop targets', () => {
    const addons = [makeAddon('1'), makeAddon('2'), makeAddon('3')];
    const addonsById = new Map(addons.map((a) => [a.id, a]));
    const bundle: BundleRecord = {
      id: 'b1',
      name: 'B1',
      kind: 'campaign_parts',
      locked: false,
      memberAddonIds: ['1', '2', '3'],
      maps: [],
    };
    const mapping = new Map<string, string>([
      ['1', 'f-a'],
      ['2', 'f-b'],
      ['3', 'f-b'],
    ]);
    expect(resolveBundleFolderId(bundle, addonsById, mapping)).toBe('f-b');

    const folders: AddonFolder[] = [
      makeFolder('f-root', { addonIds: ['1'] }),
      makeFolder('f-child', { parentId: 'f-root', addonIds: ['2'] }),
      makeFolder('f-other', { addonIds: [] }),
    ];

    // Addon already in f-root is a no-op on f-root, valid on f-other and unorganized, inapplicable on root
    const addonSrc = {
      kind: 'addons' as const,
      addonIds: ['1'],
      label: 'Addon 1',
      count: 1,
    };
    expect(evaluateOrganizeDrop(addonSrc, 'folder', 'f-root', folders)).toEqual({
      applicable: false,
      valid: false,
    });
    expect(evaluateOrganizeDrop(addonSrc, 'folder', 'f-other', folders)).toEqual({
      applicable: true,
      valid: true,
    });
    expect(evaluateOrganizeDrop(addonSrc, 'unorganized', null, folders)).toEqual({
      applicable: true,
      valid: true,
    });
    expect(evaluateOrganizeDrop(addonSrc, 'root', null, folders)).toEqual({
      applicable: false,
      valid: false,
    });

    // Root folder cannot drop into its own child (applicable: true, valid: false) or onto root (no-op)
    const rootFolderSrc = {
      kind: 'folder' as const,
      folderId: 'f-root',
      label: 'Campaigns',
      parentId: null,
    };
    expect(evaluateOrganizeDrop(rootFolderSrc, 'folder', 'f-child', folders)).toEqual({
      applicable: true,
      valid: false,
    });
    expect(evaluateOrganizeDrop(rootFolderSrc, 'root', null, folders)).toEqual({
      applicable: false,
      valid: false,
    });

    // Nested child folder CAN be un-nested back to root
    const childFolderSrc = {
      kind: 'folder' as const,
      folderId: 'f-child',
      label: 'Featured',
      parentId: 'f-root',
    };
    expect(evaluateOrganizeDrop(childFolderSrc, 'root', null, folders)).toEqual({
      applicable: true,
      valid: true,
    });
  });

  it('computes activeSingleUnit and recursive canEnableMore/isEffectivelyActive for nested single-select subfolders', () => {
    const bgm1 = makeAddon('bgm1', { enabled: true });
    const bgm2 = makeAddon('bgm2', { enabled: false });
    const mdl1 = makeAddon('mdl1', { enabled: true });
    const mdl2 = makeAddon('mdl2', { enabled: false });
    const addons = [bgm1, bgm2, mdl1, mdl2];
    const addonsById = new Map(addons.map((a) => [a.id, a]));

    const folders: AddonFolder[] = [
      makeFolder('tank', { name: 'Tank', mode: 'normal', sortOrder: 0 }),
      makeFolder('bgm', {
        parentId: 'tank',
        name: 'BGM',
        mode: 'single',
        addonIds: ['bgm1', 'bgm2'],
      }),
      makeFolder('model', {
        parentId: 'tank',
        name: 'Model',
        mode: 'single',
        addonIds: ['mdl1', 'mdl2'],
      }),
    ];

    const tree = buildFolderTree(folders, addons, addonsById, [], true);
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

    // Parent normal folder with both single-select children active has nothing left to enable!
    expect(tank.subtreeEnabledLoading.length).toBe(2);
    expect(tank.subtreeLoading.length).toBe(4);
    expect(tank.canEnableMore).toBe(false);
    expect(tank.hasAnyEnabled).toBe(true);
    expect(tank.isEffectivelyActive).toBe(true);
    expect(tank.hasSubtreeConflict).toBe(false);

    // If Model has 0 active, Tank accurately reports canEnableMore === true and isEffectivelyActive === false
    const mdl1Off = makeAddon('mdl1', { enabled: false });
    const addonsPartial = [bgm1, bgm2, mdl1Off, mdl2];
    const treePartial = buildFolderTree(
      folders,
      addonsPartial,
      new Map(addonsPartial.map((a) => [a.id, a])),
      [],
      true,
    );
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
    const allAddons = [c1, c2, other];
    const addonsById = new Map(allAddons.map((a) => [a.id, a]));
    const bundles: BundleRecord[] = [
      {
        id: 'b:camp',
        name: 'Chernobyl',
        kind: 'campaign_parts',
        locked: false,
        memberAddonIds: ['ws:c1', 'ws:c2'],
        maps: [],
      },
    ];

    const unorganizedView = buildLibraryDisplayItems({
      addons: [other],
      addonsById,
      bundles,
      collapseBundles: true,
      externalFilter: null,
      scope: 'all',
      effectiveCategory: 'All',
      trimmedQuery: '',
      sortBy: 'title',
      namePreference: 'workshop_title',
    });
    expect(unorganizedView.displayItems).toHaveLength(1);
    expect(unorganizedView.displayItems[0]).toEqual({ kind: 'addon', addon: other });

    const emptyFolderView = buildLibraryDisplayItems({
      addons: [],
      addonsById,
      bundles,
      collapseBundles: true,
      externalFilter: null,
      scope: 'all',
      effectiveCategory: 'All',
      trimmedQuery: '',
      sortBy: 'title',
      namePreference: 'workshop_title',
    });
    expect(emptyFolderView.displayItems).toHaveLength(0);
  });
});
