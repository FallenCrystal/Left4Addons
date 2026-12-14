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
} from './priorityHelpers';
import { buildFolderTree } from './treeHelpers';

function makeAddon(
  id: string,
  title: string,
  opts: Partial<AddonSummary> = {},
): AddonSummary {
  return {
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
  };
}

describe('priorityHelpers', () => {
  const a = makeAddon('ws:1', 'Alpha');
  const b = makeAddon('ws:2', 'Beta');
  const c = makeAddon('ws:3', 'Gamma');
  const dDisabled = makeAddon('ws:4', 'Delta', { enabled: false });
  const eUninstalled = makeAddon('ws:5', 'Epsilon', {
    installState: 'uninstalled_known',
    enabled: false,
  });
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
    // Uninstalled ws:5 and duplicate ws:3 are dropped; missing installed ws:2 (enabled) and ws:4 (disabled) appended.
    expect(resolveEffectiveLoadOrder(allAddons, lp)).toEqual(['ws:3', 'ws:1', 'ws:2', 'ws:4']);
  });

  it('reconciles a local draft order when addons are installed or removed', () => {
    expect(reconcileDraftOrder(['ws:3', 'ws:99', 'ws:1'], ['ws:1', 'ws:2', 'ws:3'])).toEqual([
      'ws:3',
      'ws:1',
      'ws:2',
    ]);
  });

  it('reorders visible rows in enabled scope while preserving disabled and hidden addons', () => {
    const fullOrder = ['ws:4', 'ws:1', 'ws:2', 'ws:3']; // ws:4 is disabled
    const enabledRows = buildPriorityDisplayRows({
      orderedAddonIds: fullOrder,
      addonsById: byId,
      bundles: [],
      collapseBundles: true,
      scope: 'enabled',
    });
    expect(enabledRows.map((r) => r.key)).toEqual(['addon:ws:1', 'addon:ws:2', 'addon:ws:3']);

    // Move ws:3 (index 2) to index 1 (before ws:2)
    const mid = reorderPriorityRow(fullOrder, enabledRows, 2, 1);
    expect(mid).toEqual(['ws:4', 'ws:1', 'ws:3', 'ws:2']);

    // Move ws:3 (index 2) to top (index 0) -> lands at global index 0
    const top = reorderPriorityRow(fullOrder, enabledRows, 2, 0);
    expect(top).toEqual(['ws:3', 'ws:4', 'ws:1', 'ws:2']);

    // Move ws:1 (index 0) to bottom (index 2) -> lands at global end
    const bottom = reorderPriorityRow(fullOrder, enabledRows, 0, 2);
    expect(bottom).toEqual(['ws:4', 'ws:2', 'ws:3', 'ws:1']);

    // Hidden addon omitted visually still stays intact in draft order!
    const hiddenRows = buildPriorityDisplayRows({
      orderedAddonIds: fullOrder,
      addonsById: byId,
      bundles: [],
      collapseBundles: true,
      scope: 'all',
      hiddenAddonIds: new Set(['ws:2']),
    });
    expect(hiddenRows.map((r) => r.key)).toEqual(['addon:ws:4', 'addon:ws:1', 'addon:ws:3']);
    const movedWithHidden = reorderPriorityRow(fullOrder, hiddenRows, 2, 1);
    expect(movedWithHidden).toEqual(['ws:4', 'ws:3', 'ws:1', 'ws:2']);

    // Rank maps with hiddenAddonIds match visible numbering without gaps
    const hiddenRankMaps = buildPriorityRankMaps(fullOrder, byId, new Set(['ws:1']));
    expect(hiddenRankMaps.enabledRankById.get('ws:1')).toBeUndefined();
    expect(hiddenRankMaps.enabledRankById.get('ws:2')).toBe(1);
    expect(hiddenRankMaps.enabledRankById.get('ws:3')).toBe(2);
    expect(hiddenRankMaps.enabledCount).toBe(2);
  });

  it('collapses multi-part campaign bundles at their highest-priority member and moves them atomically', () => {
    const part1 = makeAddon('ws:10', 'Chernobyl Part 1', {
      categories: ['Campaign'],
      maps: [{ code: 'ch_01', name: 'Zone 1' }],
    });
    const part2 = makeAddon('ws:11', 'Chernobyl Part 2', { categories: ['Campaign'] });
    const hud = makeAddon('ws:12', 'HUD');
    const list = [hud, part1, part2];
    const map = new Map(list.map((x) => [x.id, x]));
    const bundle: BundleRecord = {
      id: 'b1',
      name: 'Chernobyl',
      kind: 'campaign_parts',
      locked: false,
      memberAddonIds: ['ws:10', 'ws:11'],
      maps: [{ code: 'ch_01', name: 'Zone 1' }],
    };

    const fullOrder = ['ws:12', 'ws:11', 'ws:10'];
    const rows = buildPriorityDisplayRows({
      orderedAddonIds: fullOrder,
      addonsById: map,
      bundles: [bundle],
      collapseBundles: true,
      scope: 'enabled',
    });
    expect(rows).toHaveLength(2);
    expect(rows[1].kind).toBe('bundle');
    expect(rows[1].memberIds).toEqual(['ws:11', 'ws:10']);

    const moved = reorderPriorityRow(fullOrder, rows, 1, 0);
    expect(moved).toEqual(['ws:11', 'ws:10', 'ws:12']);
  });

  it('supports boost, demote, folder-tree sorting, rank maps, and rank deltas', () => {
    const fullOrder = ['ws:1', 'ws:2', 'ws:3', 'ws:4'];
    expect(boostAddonIdsToTop(fullOrder, ['ws:3', 'ws:4'])).toEqual([
      'ws:3',
      'ws:4',
      'ws:1',
      'ws:2',
    ]);
    expect(demoteAddonIdsToBottom(fullOrder, ['ws:1', 'ws:2'])).toEqual([
      'ws:3',
      'ws:4',
      'ws:1',
      'ws:2',
    ]);

    const folders: AddonFolder[] = [
      {
        id: 'f-b',
        parentId: null,
        name: 'Second',
        mode: 'normal',
        note: '',
        sortOrder: 1,
        addonIds: ['ws:1'],
      },
      {
        id: 'f-a',
        parentId: null,
        name: 'First',
        mode: 'normal',
        note: '',
        sortOrder: 0,
        addonIds: ['ws:3'],
      },
      {
        id: 'f-a-child',
        parentId: 'f-a',
        name: 'Child',
        mode: 'normal',
        note: '',
        sortOrder: 0,
        addonIds: ['ws:4'],
      },
    ];
    const tree = buildFolderTree(folders, allAddons, byId, [], false);
    expect(sortOrderByFolderTree(tree, fullOrder, byId)).toEqual([
      'ws:3',
      'ws:4',
      'ws:1',
      'ws:2',
    ]);

    const ranks = buildPriorityRankMaps(['ws:3', 'ws:4', 'ws:1', 'ws:2'], byId);
    expect(ranks.allRankById.get('ws:3')).toBe(1);
    expect(ranks.allRankById.get('ws:4')).toBe(2);
    expect(ranks.enabledRankById.get('ws:3')).toBe(1);
    expect(ranks.enabledRankById.get('ws:4')).toBeUndefined();
    expect(ranks.enabledRankById.get('ws:1')).toBe(2);

    const beforeRows = buildPriorityDisplayRows({
      orderedAddonIds: ['ws:1', 'ws:2', 'ws:3'],
      addonsById: byId,
      bundles: [],
      collapseBundles: false,
      scope: 'enabled',
    });
    const afterRows = buildPriorityDisplayRows({
      orderedAddonIds: ['ws:3', 'ws:1', 'ws:2'],
      addonsById: byId,
      bundles: [],
      collapseBundles: false,
      scope: 'enabled',
    });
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
    expect(displayItems.map((item) => (item.kind === 'addon' ? item.addon.id : item.bundle.id))).toEqual([
      'ws:3',
      'ws:1',
      'ws:2',
      'ws:4',
      'ws:5',
    ]);
  });

  it('computes drop targets accurately for both unfiltered and search-filtered lists', () => {
    const order = ['ws:a', 'ws:b', 'ws:c', 'ws:d', 'ws:e', 'ws:f'];
    const addonsById = new Map(order.map((id) => [id, makeAddon(id, id)]));
    const allRows = buildPriorityDisplayRows({
      orderedAddonIds: order,
      addonsById,
      bundles: [],
      collapseBundles: false,
      scope: 'all',
    });

    // Filtered visible rows: B (scope 1), D (scope 3), F (scope 5)
    // Suppress visual no-ops: dragging B before D or F after D
    expect(computePriorityDropTarget(0, 1, 1, 3, 'before')).toBeNull();
    expect(computePriorityDropTarget(2, 1, 5, 3, 'after')).toBeNull();

    // Drag B (display 0, scope 1) after D (display 1, scope 3) -> immediately below D
    const bAfterD = computePriorityDropTarget(0, 1, 1, 3, 'after');
    expect(bAfterD).toEqual({ hoverIndex: 3, placement: 'after', toIndex: 3 });
    expect(reorderPriorityRow(order, allRows, 1, bAfterD!.toIndex)).toEqual([
      'ws:a',
      'ws:c',
      'ws:d',
      'ws:b',
      'ws:e',
      'ws:f',
    ]);

    // Drag F (display 2, scope 5) before D (display 1, scope 3) -> immediately above D
    const fBeforeD = computePriorityDropTarget(2, 1, 5, 3, 'before');
    expect(fBeforeD).toEqual({ hoverIndex: 3, placement: 'before', toIndex: 3 });
    expect(reorderPriorityRow(order, allRows, 5, fBeforeD!.toIndex)).toEqual([
      'ws:a',
      'ws:b',
      'ws:c',
      'ws:f',
      'ws:d',
      'ws:e',
    ]);

    // Drag B (display 0, scope 1) after F (display 2, scope 5) -> immediately below F (end)
    const bAfterF = computePriorityDropTarget(0, 2, 1, 5, 'after');
    expect(bAfterF).toEqual({ hoverIndex: 5, placement: 'after', toIndex: 5 });
    expect(reorderPriorityRow(order, allRows, 1, bAfterF!.toIndex)).toEqual([
      'ws:a',
      'ws:c',
      'ws:d',
      'ws:e',
      'ws:f',
      'ws:b',
    ]);
  });

  it('anchors collapsed bundle reorders on visible members without wrong jumps or deadlocks', () => {
    const p1Disabled = makeAddon('ws:p1', 'Camp Part 1', {
      enabled: false,
      categories: ['Campaign'],
      maps: [{ code: 'c_01', name: 'M1' }],
    });
    const p2 = makeAddon('ws:p2', 'Camp Part 2', { categories: ['Campaign'] });
    const p3 = makeAddon('ws:p3', 'Camp Part 3', { categories: ['Campaign'] });
    const modA = makeAddon('ws:a', 'Mod A');
    const modB = makeAddon('ws:b', 'Mod B');
    const modC = makeAddon('ws:c', 'Mod C');
    const map = new Map([p1Disabled, p2, p3, modA, modB, modC].map((x) => [x.id, x]));
    const bundle: BundleRecord = {
      id: 'b-camp',
      name: 'Camp',
      kind: 'campaign_parts',
      locked: false,
      memberAddonIds: ['ws:p1', 'ws:p2', 'ws:p3'],
      maps: [{ code: 'c_01', name: 'M1' }],
    };

    // Scenario 1 (wrong-jump regression): disabled P1 precedes A while visible bundle sits after A.
    const jumpOrder = ['ws:p1', 'ws:a', 'ws:p2', 'ws:p3', 'ws:c'];
    const jumpRows = buildPriorityDisplayRows({
      orderedAddonIds: jumpOrder,
      addonsById: map,
      bundles: [bundle],
      collapseBundles: true,
      scope: 'enabled',
    });
    expect(jumpRows.map((r) => r.key)).toEqual(['addon:ws:a', 'bundle:b-camp', 'addon:ws:c']);
    // Moving C up once (2 -> 1) must land right before P2 (between A and Bundle), NOT before A!
    expect(reorderPriorityRow(jumpOrder, jumpRows, 2, 1)).toEqual([
      'ws:p1',
      'ws:a',
      'ws:c',
      'ws:p2',
      'ws:p3',
    ]);

    // Scenario 2 (move-down deadlock regression): disabled P1 sits between A and B while visible bundle sits after B.
    const deadlockOrder = ['ws:a', 'ws:p1', 'ws:b', 'ws:p2', 'ws:p3'];
    const deadlockRows = buildPriorityDisplayRows({
      orderedAddonIds: deadlockOrder,
      addonsById: map,
      bundles: [bundle],
      collapseBundles: true,
      scope: 'enabled',
    });
    expect(deadlockRows.map((r) => r.key)).toEqual(['addon:ws:a', 'addon:ws:b', 'bundle:b-camp']);
    // Moving A down past B (0 -> 1) must land between B and P2 instead of splicing back before P1!
    expect(reorderPriorityRow(deadlockOrder, deadlockRows, 0, 1)).toEqual([
      'ws:p1',
      'ws:b',
      'ws:a',
      'ws:p2',
      'ws:p3',
    ]);

    // Moving the collapsed bundle itself still coalesces all installed parts (including disabled P1) atomically.
    expect(reorderPriorityRow(deadlockOrder, deadlockRows, 2, 0)).toEqual([
      'ws:p1',
      'ws:p2',
      'ws:p3',
      'ws:a',
      'ws:b',
    ]);
  });

  it('detects committed load order changes while preserving drafts across addon installs/deletions', () => {
    // Switching customOrderActive on or off always invalidates local draft.
    expect(
      didCommittedLoadOrderChange(
        { customOrderActive: false, orderedAddonIds: ['ws:1', 'ws:2'] },
        { customOrderActive: true, orderedAddonIds: ['ws:2', 'ws:1'] },
      ),
    ).toBe(true);
    expect(
      didCommittedLoadOrderChange(
        { customOrderActive: true, orderedAddonIds: ['ws:2', 'ws:1'] },
        { customOrderActive: false, orderedAddonIds: ['ws:1', 'ws:2'] },
      ),
    ).toBe(true);

    // Background install or purge that keeps surviving order intact must NOT clear an unsaved draft.
    expect(
      didCommittedLoadOrderChange(
        { customOrderActive: true, orderedAddonIds: ['ws:1', 'ws:2', 'ws:3'] },
        { customOrderActive: true, orderedAddonIds: ['ws:1', 'ws:2', 'ws:3', 'ws:4'] },
      ),
    ).toBe(false);
    expect(
      didCommittedLoadOrderChange(
        { customOrderActive: true, orderedAddonIds: ['ws:1', 'ws:2', 'ws:3'] },
        { customOrderActive: true, orderedAddonIds: ['ws:1', 'ws:3'] },
      ),
    ).toBe(false);

    // External reorder (e.g. boost from AddonDetailSheet) must invalidate the stale draft.
    expect(
      didCommittedLoadOrderChange(
        { customOrderActive: true, orderedAddonIds: ['ws:1', 'ws:2', 'ws:3'] },
        { customOrderActive: true, orderedAddonIds: ['ws:3', 'ws:1', 'ws:2'] },
      ),
    ).toBe(true);
  });
});

describe('previewEngine load priority methods', () => {
  beforeEach(() => {
    previewEngine.reset();
  });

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

    // Empty order does not require restart even when saving cleanly.
    const emptyReport = await previewEngine.setAddonLoadOrder([]);
    expect(emptyReport.requiresRestart).toBe(false);

    // Purge first addon in custom order -> removed cleanly from orderedAddonIds
    await previewEngine.setAddonLoadOrder(reversed);
    const purgedId = reversed[0];
    await previewEngine.deleteAddons([purgedId], true, true);
    const afterPurge = await previewEngine.getDashboardSnapshot();
    expect(afterPurge.loadPriority?.orderedAddonIds).not.toContain(purgedId);

    const resetState = await previewEngine.resetAddonLoadOrder();
    expect(resetState.customOrderActive).toBe(false);
  });
});
