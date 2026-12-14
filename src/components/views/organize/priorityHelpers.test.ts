// @vitest-environment node
import { beforeEach, describe, expect, it } from 'vitest';
import type { AddonFolder, AddonSummary, BundleRecord, LoadPriorityState } from '../../../api/ipc';
import { previewEngine } from '../../../api/previewStore';
import { buildLibraryDisplayItems } from '../library/helpers';
import {
  boostAddonIdsToTop,
  buildPriorityDisplayRows,
  buildPriorityRankMaps,
  computePriorityDropTarget,
  computeRowRankDeltas,
  demoteAddonIdsToBottom,
  didCommittedLoadOrderChange,
  reconcileDraftOrder,
  reorderPriorityRow,
  resolveEffectiveLoadOrder,
  sortOrderByFolderTree,
  type PriorityScope,
} from './priorityHelpers';
import { buildFolderTree } from './treeHelpers';

const makeAddon = (id: string, title: string, opts: Partial<AddonSummary> = {}): AddonSummary => ({
  id,
  title,
  installState: 'installed',
  primaryDir: 'loading',
  enabled: true,
  fileSize: 1024,
  filesCount: 1,
  categories: ['Skin'],
  maps: [],
  hasDummyBypass: false,
  remoteStatus: 'active',
  updateAvailable: false,
  addonInfo: {},
  ...opts,
});

const buildRows = (
  orderedAddonIds: string[],
  addonsById: Map<string, AddonSummary>,
  opts: { bundles?: BundleRecord[]; collapseBundles?: boolean; scope?: PriorityScope; hiddenAddonIds?: Set<string> } = {},
) =>
  buildPriorityDisplayRows({
    orderedAddonIds,
    addonsById,
    bundles: opts.bundles ?? [],
    collapseBundles: opts.collapseBundles ?? true,
    scope: opts.scope ?? 'enabled',
    hiddenAddonIds: opts.hiddenAddonIds,
  });

describe('priorityHelpers', () => {
  const a = makeAddon('ws:1', 'Alpha');
  const b = makeAddon('ws:2', 'Beta');
  const c = makeAddon('ws:3', 'Gamma');
  const dDisabled = makeAddon('ws:4', 'Delta', { enabled: false });
  const eUninstalled = makeAddon('ws:5', 'Epsilon', { installState: 'uninstalled_known', enabled: false });
  const allAddons = [a, b, c, dDisabled, eUninstalled];
  const byId = new Map(allAddons.map((x) => [x.id, x]));

  it('resolves effective order from backend state and appends new installed addons cleanly', () => {
    const lp: LoadPriorityState = {
      customOrderActive: true,
      orderedAddonIds: ['ws:3', 'ws:5', 'ws:1', 'ws:3'],
      addonlistFound: true,
      addonlistOutOfSync: false,
      addonlistDisabledAddonIds: [],
    };
    expect(resolveEffectiveLoadOrder(allAddons, lp)).toEqual(['ws:3', 'ws:1', 'ws:2', 'ws:4']);
  });

  it('reconciles a local draft order when addons are installed or removed', () => {
    expect(reconcileDraftOrder(['ws:3', 'ws:99', 'ws:1'], ['ws:1', 'ws:2', 'ws:3'])).toEqual(['ws:3', 'ws:1', 'ws:2']);
  });

  it('reorders visible rows in enabled scope while preserving disabled and hidden addons', () => {
    const fullOrder = ['ws:4', 'ws:1', 'ws:2', 'ws:3'];
    const enabledRows = buildRows(fullOrder, byId);
    expect(enabledRows.map((r) => r.key)).toEqual(['addon:ws:1', 'addon:ws:2', 'addon:ws:3']);

    expect(reorderPriorityRow(fullOrder, enabledRows, 2, 1)).toEqual(['ws:4', 'ws:1', 'ws:3', 'ws:2']);
    expect(reorderPriorityRow(fullOrder, enabledRows, 2, 0)).toEqual(['ws:3', 'ws:4', 'ws:1', 'ws:2']);
    expect(reorderPriorityRow(fullOrder, enabledRows, 0, 2)).toEqual(['ws:4', 'ws:2', 'ws:3', 'ws:1']);

    const hiddenRows = buildRows(fullOrder, byId, { scope: 'all', hiddenAddonIds: new Set(['ws:2']) });
    expect(hiddenRows.map((r) => r.key)).toEqual(['addon:ws:4', 'addon:ws:1', 'addon:ws:3']);
    expect(reorderPriorityRow(fullOrder, hiddenRows, 2, 1)).toEqual(['ws:4', 'ws:3', 'ws:1', 'ws:2']);

    const hiddenRankMaps = buildPriorityRankMaps(fullOrder, byId, new Set(['ws:1']));
    expect(hiddenRankMaps.enabledRankById.get('ws:1')).toBeUndefined();
    expect(hiddenRankMaps.enabledRankById.get('ws:2')).toBe(1);
    expect(hiddenRankMaps.enabledRankById.get('ws:3')).toBe(2);
    expect(hiddenRankMaps.enabledCount).toBe(2);
  });

  it('collapses multi-part campaign bundles at their highest-priority member and moves them atomically', () => {
    const part1 = makeAddon('ws:10', 'Chernobyl Part 1', { categories: ['Campaign'], maps: [{ code: 'ch_01', name: 'Zone 1' }] });
    const part2 = makeAddon('ws:11', 'Chernobyl Part 2', { categories: ['Campaign'] });
    const hud = makeAddon('ws:12', 'HUD');
    const map = new Map([hud, part1, part2].map((x) => [x.id, x]));
    const bundle: BundleRecord = {
      id: 'b1',
      name: 'Chernobyl',
      kind: 'campaign_parts',
      locked: false,
      memberAddonIds: ['ws:10', 'ws:11'],
      maps: [{ code: 'ch_01', name: 'Zone 1' }],
    };

    const fullOrder = ['ws:12', 'ws:11', 'ws:10'];
    const rows = buildRows(fullOrder, map, { bundles: [bundle] });
    expect(rows).toHaveLength(2);
    expect(rows[1].kind).toBe('bundle');
    expect(rows[1].memberIds).toEqual(['ws:11', 'ws:10']);
    expect(reorderPriorityRow(fullOrder, rows, 1, 0)).toEqual(['ws:11', 'ws:10', 'ws:12']);
  });

  it('supports boost, demote, folder-tree sorting, rank maps, and rank deltas', () => {
    const fullOrder = ['ws:1', 'ws:2', 'ws:3', 'ws:4'];
    expect(boostAddonIdsToTop(fullOrder, ['ws:3', 'ws:4'])).toEqual(['ws:3', 'ws:4', 'ws:1', 'ws:2']);
    expect(demoteAddonIdsToBottom(fullOrder, ['ws:1', 'ws:2'])).toEqual(['ws:3', 'ws:4', 'ws:1', 'ws:2']);

    const folders: AddonFolder[] = [
      { id: 'f-b', parentId: null, name: 'Second', mode: 'normal', note: '', sortOrder: 1, addonIds: ['ws:1'] },
      { id: 'f-a', parentId: null, name: 'First', mode: 'normal', note: '', sortOrder: 0, addonIds: ['ws:3'] },
      { id: 'f-a-child', parentId: 'f-a', name: 'Child', mode: 'normal', note: '', sortOrder: 0, addonIds: ['ws:4'] },
    ];
    const tree = buildFolderTree(folders, allAddons, byId, [], false);
    expect(sortOrderByFolderTree(tree, fullOrder, byId)).toEqual(['ws:3', 'ws:4', 'ws:1', 'ws:2']);

    const ranks = buildPriorityRankMaps(['ws:3', 'ws:4', 'ws:1', 'ws:2'], byId);
    expect(ranks.allRankById.get('ws:3')).toBe(1);
    expect(ranks.allRankById.get('ws:4')).toBe(2);
    expect(ranks.enabledRankById.get('ws:3')).toBe(1);
    expect(ranks.enabledRankById.get('ws:4')).toBeUndefined();
    expect(ranks.enabledRankById.get('ws:1')).toBe(2);

    const beforeRows = buildRows(['ws:1', 'ws:2', 'ws:3'], byId, { collapseBundles: false });
    const afterRows = buildRows(['ws:3', 'ws:1', 'ws:2'], byId, { collapseBundles: false });
    const deltas = computeRowRankDeltas(beforeRows, afterRows);
    expect(deltas.get('addon:ws:3')).toBe(2);
    expect(deltas.get('addon:ws:1')).toBe(-1);
    expect(deltas.get('addon:ws:2')).toBe(-1);
  });

  it('sorts library display items by load priority rank with uninstalled items last', () => {
    const ranks = buildPriorityRankMaps(['ws:3', 'ws:1', 'ws:2', 'ws:4'], byId);
    const { displayItems } = buildLibraryDisplayItems({
      addons: allAddons,
      addonsById: byId,
      bundles: [],
      collapseBundles: false,
      externalFilter: null,
      scope: 'all',
      effectiveCategory: 'All',
      trimmedQuery: '',
      sortBy: 'priority',
      priorityRankById: ranks.allRankById,
      namePreference: 'workshop_title',
    });
    expect(displayItems.map((i) => (i.kind === 'addon' ? i.addon.id : i.bundle.id))).toEqual([
      'ws:3',
      'ws:1',
      'ws:2',
      'ws:4',
      'ws:5',
    ]);
  });

  it('computes drop targets accurately for both unfiltered and search-filtered lists', () => {
    const order = ['ws:a', 'ws:b', 'ws:c', 'ws:d', 'ws:e', 'ws:f'];
    const allRows = buildRows(order, new Map(order.map((id) => [id, makeAddon(id, id)])), {
      collapseBundles: false,
      scope: 'all',
    });

    expect(computePriorityDropTarget(0, 1, 1, 3, 'before')).toBeNull();
    expect(computePriorityDropTarget(2, 1, 5, 3, 'after')).toBeNull();

    const cases: Array<[[number, number, number, number, 'before' | 'after'], number, string[]]> = [
      [[0, 1, 1, 3, 'after'], 3, ['ws:a', 'ws:c', 'ws:d', 'ws:b', 'ws:e', 'ws:f']],
      [[2, 1, 5, 3, 'before'], 3, ['ws:a', 'ws:b', 'ws:c', 'ws:f', 'ws:d', 'ws:e']],
      [[0, 2, 1, 5, 'after'], 5, ['ws:a', 'ws:c', 'ws:d', 'ws:e', 'ws:f', 'ws:b']],
    ];
    for (const [args, toIndex, expectedOrder] of cases) {
      const target = computePriorityDropTarget(...args);
      expect(target).toEqual({ hoverIndex: args[3], placement: args[4], toIndex });
      expect(reorderPriorityRow(order, allRows, args[2], target!.toIndex)).toEqual(expectedOrder);
    }
  });

  it('anchors collapsed bundle reorders on visible members without wrong jumps or deadlocks', () => {
    const p1Disabled = makeAddon('ws:p1', 'Camp Part 1', {
      enabled: false,
      categories: ['Campaign'],
      maps: [{ code: 'c_01', name: 'M1' }],
    });
    const p2 = makeAddon('ws:p2', 'Camp Part 2', { categories: ['Campaign'] });
    const p3 = makeAddon('ws:p3', 'Camp Part 3', { categories: ['Campaign'] });
    const map = new Map(
      [p1Disabled, p2, p3, makeAddon('ws:a', 'Mod A'), makeAddon('ws:b', 'Mod B'), makeAddon('ws:c', 'Mod C')].map(
        (x) => [x.id, x],
      ),
    );
    const bundle: BundleRecord = {
      id: 'b-camp',
      name: 'Camp',
      kind: 'campaign_parts',
      locked: false,
      memberAddonIds: ['ws:p1', 'ws:p2', 'ws:p3'],
      maps: [{ code: 'c_01', name: 'M1' }],
    };

    const jumpOrder = ['ws:p1', 'ws:a', 'ws:p2', 'ws:p3', 'ws:c'];
    const jumpRows = buildRows(jumpOrder, map, { bundles: [bundle] });
    expect(jumpRows.map((r) => r.key)).toEqual(['addon:ws:a', 'bundle:b-camp', 'addon:ws:c']);
    expect(reorderPriorityRow(jumpOrder, jumpRows, 2, 1)).toEqual(['ws:p1', 'ws:a', 'ws:c', 'ws:p2', 'ws:p3']);

    const deadlockOrder = ['ws:a', 'ws:p1', 'ws:b', 'ws:p2', 'ws:p3'];
    const deadlockRows = buildRows(deadlockOrder, map, { bundles: [bundle] });
    expect(deadlockRows.map((r) => r.key)).toEqual(['addon:ws:a', 'addon:ws:b', 'bundle:b-camp']);
    expect(reorderPriorityRow(deadlockOrder, deadlockRows, 0, 1)).toEqual(['ws:p1', 'ws:b', 'ws:a', 'ws:p2', 'ws:p3']);
    expect(reorderPriorityRow(deadlockOrder, deadlockRows, 2, 0)).toEqual(['ws:p1', 'ws:p2', 'ws:p3', 'ws:a', 'ws:b']);
  });

  it.each([
    [false, ['ws:1', 'ws:2'], true, ['ws:2', 'ws:1'], true],
    [true, ['ws:2', 'ws:1'], false, ['ws:1', 'ws:2'], true],
    [true, ['ws:1', 'ws:2', 'ws:3'], true, ['ws:1', 'ws:2', 'ws:3', 'ws:4'], false],
    [true, ['ws:1', 'ws:2', 'ws:3'], true, ['ws:1', 'ws:3'], false],
    [true, ['ws:1', 'ws:2', 'ws:3'], true, ['ws:3', 'ws:1', 'ws:2'], true],
  ])(
    'detects committed load order changes (%s -> %s)',
    (prevActive, prevIds, nextActive, nextIds, expected) => {
      expect(
        didCommittedLoadOrderChange(
          { customOrderActive: prevActive, orderedAddonIds: prevIds },
          { customOrderActive: nextActive, orderedAddonIds: nextIds },
        ),
      ).toBe(expected);
    },
  );
});

describe('previewEngine load priority methods', () => {
  beforeEach(() => previewEngine.reset());

  it('supports setAddonLoadOrder, resetAddonLoadOrder, and purge cleanup', async () => {
    const initial = await previewEngine.getDashboardSnapshot();
    expect(initial.loadPriority?.customOrderActive).toBe(false);
    expect(initial.loadPriority?.orderedAddonIds.length).toBeGreaterThan(2);

    const reversed = [...initial.loadPriority!.orderedAddonIds].reverse();
    const report = await previewEngine.setAddonLoadOrder(reversed);
    expect(report.addonlistSynced).toBe(true);
    expect(report.orderedCount).toBe(reversed.length);
    expect(report.requiresRestart).toBe(false);

    const afterSet = await previewEngine.getDashboardSnapshot();
    expect(afterSet.loadPriority?.customOrderActive).toBe(true);
    expect(afterSet.loadPriority?.orderedAddonIds).toEqual(reversed);

    const emptyReport = await previewEngine.setAddonLoadOrder([]);
    expect(emptyReport.requiresRestart).toBe(false);

    await previewEngine.setAddonLoadOrder(reversed);
    const purgedId = reversed[0];
    await previewEngine.deleteAddons([purgedId], true, true);
    const afterPurge = await previewEngine.getDashboardSnapshot();
    expect(afterPurge.loadPriority?.orderedAddonIds).not.toContain(purgedId);

    const resetState = await previewEngine.resetAddonLoadOrder();
    expect(resetState.customOrderActive).toBe(false);
  });
});
