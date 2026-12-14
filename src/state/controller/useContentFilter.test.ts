import { StrictMode } from 'react';
import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { DashboardSnapshot, FilterEvaluationTarget, FilterItemVerdict } from '../../api/ipc';
import { previewEngine } from '../../api/previewStore';
import i18n from '../../i18n';
import {
  buildAddonFilterTarget,
  computeFilterPolicySignature,
  resolveDetailFilterState,
} from '../../utils/contentFilter';
import {
  createSafeVerdict,
  makeEvaluateBatchResponse,
  makeExclusion,
  makeWorkshopSearchItem,
} from '../../test/appHarness';
import { getClient, type DesktopClient } from './types';
import { useContentFilter } from './useContentFilter';

const safeVerdict = (target: FilterEvaluationTarget, evaluatedAt = Date.now()): FilterItemVerdict =>
  createSafeVerdict(target, { evaluatedAt: new Date(evaluatedAt).toISOString() });

const policy = (snapshot: DashboardSnapshot): string =>
  computeFilterPolicySignature(snapshot.config.filter);

async function makeFilterSnapshot(
  countOrMutate: number | ((s: DashboardSnapshot) => void),
  idPrefix = 'addon-fixture',
) {
  const snapshot = await previewEngine.getDashboardSnapshot();
  snapshot.config.filter.enabled = true;
  snapshot.config.filter.applyToLibrary = true;
  if (typeof countOrMutate === 'number') {
    snapshot.addons = Array.from({ length: countOrMutate }, (_, i) => ({
      ...snapshot.addons[0],
      id: `${idPrefix}-${i}`,
    }));
  } else {
    countOrMutate(snapshot);
  }
  const sig = policy(snapshot);
  snapshot.filterPolicySignature = sig;
  return { snapshot, sig };
}

function setup(snapshot: DashboardSnapshot, clientOverrides: Partial<DesktopClient>) {
  const snapshotRef = { current: snapshot };
  const params = {
    client: { ...getClient(false), ...clientOverrides },
    snapshotRef,
    tRef: { current: i18n.t },
    commitSnapshot: () => true,
    nextSnapshotSeq: () => 1,
    notify: () => {},
    setBusy: () => {},
  };
  const hook = renderHook(
    ({ snapshot }) => useContentFilter({ ...params, snapshot }),
    { initialProps: { snapshot } },
  );
  return { ...hook, snapshotRef };
}

describe('automatic content filter lifecycle', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    previewEngine.reset();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it.each(['enabled', 'applyToLibrary'] as const)(
    'discards queued targets once the saved %s switch is off',
    async (setting) => {
      const { snapshot, sig } = await makeFilterSnapshot(18);
      const releases: Array<() => void> = [];
      const evaluate = vi.fn(async (targets: FilterEvaluationTarget[]) => {
        expect(targets).toHaveLength(1);
        await new Promise<void>((r) => { releases.push(r); });
        return { items: [], policySignature: sig };
      });
      const { snapshotRef } = setup(snapshot, { evaluateFilterItems: evaluate });
      await act(() => vi.advanceTimersByTimeAsync(50));
      expect(evaluate).toHaveBeenCalledTimes(4);

      snapshotRef.current = {
        ...snapshot,
        config: { ...snapshot.config, filter: { ...snapshot.config.filter, [setting]: false } },
      };
      await act(async () => { for (const release of releases) release(); });
      expect(evaluate).toHaveBeenCalledTimes(4);
    },
  );

  it('rejects events from before a cache clear', async () => {
    const { snapshot, sig } = await makeFilterSnapshot((s) => { s.addons = s.addons.slice(0, 1); });
    const target = buildAddonFilterTarget(snapshot.addons[0]);
    const saved = safeVerdict(target);
    snapshot.cachedFilterVerdicts = [saved];

    const { result } = setup(snapshot, {
      evaluateFilterItems: vi.fn(async (targets: FilterEvaluationTarget[]) =>
        makeEvaluateBatchResponse(sig, targets, (item) => safeVerdict(item)),
      ),
      clearFilterCache: async () => ({ count: 1, cacheGeneration: 1 }),
    });
    expect(result.current.filterVerdicts[target.targetKey]).toEqual(saved);

    await act(async () => { await result.current.clearFilterCache(); });
    act(() => result.current.handleFilterVerdictsUpdated([safeVerdict(target)], sig, 0));
    expect(result.current.filterVerdicts[target.targetKey]).toBeUndefined();
  });

  it('retains partial image findings in details while rechecking the target', async () => {
    const { snapshot, sig } = await makeFilterSnapshot((s) => {
      s.config.filter.flaggedAction = 'mark_only';
      s.addons = [s.addons[0]];
    });
    const target = buildAddonFilterTarget(snapshot.addons[0]);
    const { targetKey } = target;
    const partial: FilterItemVerdict = {
      ...safeVerdict(target),
      flagged: true,
      decisionSource: 'model_direct_flag',
      imageSensitive: true,
      evaluatedImageIndices: [0, 1],
      sensitiveImageIndices: [0],
    };
    const evaluate = vi.fn<DesktopClient['evaluateFilterItems']>()
      .mockResolvedValueOnce({ policySignature: sig, items: [{ targetKey, status: 'completed', complete: false, verdict: partial }] })
      .mockResolvedValueOnce({ policySignature: sig, items: [{ targetKey, status: 'completed', complete: true, verdict: safeVerdict(target) }] });

    const { result } = setup(snapshot, { evaluateFilterItems: evaluate });
    const detail = () => resolveDetailFilterState({
      config: snapshot.config.filter,
      scope: 'library',
      verdict: result.current.filterVerdicts[targetKey],
      hasTargetFailed: result.current.failedTargetKeys.has(targetKey),
    });

    await act(() => vi.advanceTimersByTimeAsync(50));
    expect(result.current.filterVerdicts[targetKey].complete).toBe(false);
    expect(result.current.evaluatedRevisions[targetKey]).toBeUndefined();
    expect(detail()).toMatchObject({ failureDisplay: 'notice', flagged: false, coverMode: 'blur' });
    expect(detail().imageModeAt(1)).toBe('none');
    expect(detail().imageModeAt(2)).toBe('blur');

    act(() => result.current.retryFailedEvaluations());
    expect(detail()).toMatchObject({ pendingEvaluation: true, coverMode: 'blur' });
    await act(() => vi.advanceTimersByTimeAsync(50));
    expect(evaluate).toHaveBeenCalledTimes(2);
    expect(result.current.evaluatedRevisions[targetKey]).toBe(target.revisionHint);
    expect(detail()).toMatchObject({ pendingEvaluation: false, coverMode: 'none' });

    act(() => result.current.handleFilterVerdictsUpdated([{ ...partial, complete: false, evaluatedAt: new Date().toISOString() }], sig));
    expect(result.current.filterVerdicts[targetKey].complete).toBe(true);
  });

  it('clears failedTargetKeys and revealedCardIds for an addon when its revision changes', async () => {
    const { snapshot, sig } = await makeFilterSnapshot((s) => {
      s.config.filter.flaggedAction = 'blur_card';
      s.addons = [s.addons[0]];
    });
    const target = buildAddonFilterTarget(snapshot.addons[0]);

    let failNext = true;
    const evaluate = vi.fn(async (targets: FilterEvaluationTarget[]) => {
      if (failNext) {
        return {
          policySignature: sig,
          cacheGeneration: 0,
          items: targets.map((item) => ({ targetKey: item.targetKey, status: 'failed' as const, error: 'temporary error' })),
        };
      }
      return new Promise<never>(() => {});
    });

    const { result, rerender, snapshotRef } = setup(snapshot, { evaluateFilterItems: evaluate });
    await act(() => vi.advanceTimersByTimeAsync(100));
    expect(result.current.failedTargetKeys.has(target.targetKey)).toBe(true);

    act(() => result.current.revealCard(target.targetKey));
    expect(result.current.revealedCardIds.has(target.targetKey)).toBe(true);

    failNext = false;
    const updatedSnapshot: DashboardSnapshot = { ...snapshot, addons: [{ ...snapshot.addons[0], contentHash: 'updated-v2-hash' }] };
    snapshotRef.current = updatedSnapshot;
    rerender({ snapshot: updatedSnapshot });

    expect(result.current.failedTargetKeys.has(target.targetKey)).toBe(false);
    expect(result.current.revealedCardIds.has(target.targetKey)).toBe(false);
  });

  it('commits completed and failed cards immediately without waiting for slow in-flight cards', async () => {
    const { snapshot, sig } = await makeFilterSnapshot(6, 'addon-stream');
    let releaseSlow: (() => void) | undefined;
    const evaluate = vi.fn(async (targets: FilterEvaluationTarget[]) => {
      const target = targets[0];
      if (target.targetKey === 'addon:addon-stream-0') await new Promise<void>((r) => { releaseSlow = r; });
      if (target.targetKey === 'addon:addon-stream-2') {
        return { policySignature: sig, items: [{ targetKey: target.targetKey, status: 'failed' as const, error: 'boom' }] };
      }
      return makeEvaluateBatchResponse(sig, [target], (t) => safeVerdict(t));
    });

    const { result } = setup(snapshot, { evaluateFilterItems: evaluate });
    await act(() => vi.advanceTimersByTimeAsync(50));

    expect(result.current.filterVerdicts['addon:addon-stream-0']).toBeUndefined();
    for (const idx of [1, 3, 4, 5]) expect(result.current.filterVerdicts[`addon:addon-stream-${idx}`]).toBeDefined();
    expect(result.current.failedTargetKeys.has('addon:addon-stream-2')).toBe(true);

    await act(async () => { releaseSlow?.(); });
    expect(result.current.filterVerdicts['addon:addon-stream-0']).toBeDefined();
  });

  it('evaluates urgent and front-prioritized targets ahead of queued background cards', async () => {
    const { snapshot, sig } = await makeFilterSnapshot(8, 'addon-bg');
    snapshot.config.filter.applyToWorkshop = true;
    const dispatchedKeys: string[] = [];
    const resolvers = new Map<string, () => void>();
    const evaluate = vi.fn(async (targets: FilterEvaluationTarget[]) => {
      const target = targets[0];
      dispatchedKeys.push(target.targetKey);
      await new Promise<void>((r) => { resolvers.set(target.targetKey, r); });
      return makeEvaluateBatchResponse(sig, [target], (t) => safeVerdict(t));
    });

    const { result } = setup(snapshot, { evaluateFilterItems: evaluate });
    await act(() => vi.advanceTimersByTimeAsync(50));
    expect(dispatchedKeys).toEqual(['addon:addon-bg-0', 'addon:addon-bg-1', 'addon:addon-bg-2', 'addon:addon-bg-3']);

    act(() => {
      result.current.prioritizeFilterTargets(['addon:addon-bg-7'], { urgent: true });
      result.current.registerWorkshopItems([makeWorkshopSearchItem({ workshopId: '9999001', title: 'Active Workshop Page Item' })], { priority: 'front' });
    });

    await act(async () => { resolvers.get('addon:addon-bg-0')?.(); resolvers.get('addon:addon-bg-1')?.(); });
    expect(dispatchedKeys.slice(4, 6)).toEqual(['addon:addon-bg-7', 'ws:9999001']);
  });

  it('ignores a late failed or incomplete response once a card already completed via streaming event', async () => {
    const { snapshot, sig } = await makeFilterSnapshot((s) => { s.addons = [s.addons[0]]; });
    const target = buildAddonFilterTarget(snapshot.addons[0]);
    let releaseCall: (() => void) | undefined;
    const evaluate = vi.fn(async () => {
      await new Promise<void>((r) => { releaseCall = r; });
      return { policySignature: sig, items: [{ targetKey: target.targetKey, status: 'failed' as const, error: 'late error' }] };
    });

    const { result } = setup(snapshot, { evaluateFilterItems: evaluate });
    await act(() => vi.advanceTimersByTimeAsync(50));
    expect(evaluate).toHaveBeenCalledTimes(1);

    act(() => result.current.handleFilterVerdictsUpdated([safeVerdict(target)], sig, 0));
    expect(result.current.filterVerdicts[target.targetKey]).toBeDefined();

    await act(async () => { releaseCall?.(); });
    expect(result.current.failedTargetKeys.has(target.targetKey)).toBe(false);
    expect(result.current.filterEvaluationLog).toHaveLength(0);
    expect(result.current.filterVerdicts[target.targetKey]).toBeDefined();
  });

  it('preserves owner-scoped urgent and front priority across retryFailedEvaluations and cache clear', async () => {
    const { snapshot, sig } = await makeFilterSnapshot(6, 'addon-persist');
    snapshot.config.filter.applyToWorkshop = true;
    let currentGen = 0;
    let shouldFail = true;
    const dispatchedPerRound: string[] = [];
    const evaluate = vi.fn(async (targets: FilterEvaluationTarget[]) => {
      const target = targets[0];
      dispatchedPerRound.push(target.targetKey);
      if (shouldFail) {
        return { policySignature: sig, cacheGeneration: currentGen, items: [{ targetKey: target.targetKey, status: 'failed' as const, error: 'offline' }] };
      }
      return makeEvaluateBatchResponse(sig, [target], (t) => safeVerdict(t), currentGen);
    });

    const { result } = setup(snapshot, {
      evaluateFilterItems: evaluate,
      clearFilterCache: async () => ({ count: 8, cacheGeneration: (currentGen = 1) }),
    });

    act(() => {
      result.current.registerWorkshopItems([
        makeWorkshopSearchItem({ workshopId: '88001', title: 'Workshop Page Item 1' }),
        makeWorkshopSearchItem({ workshopId: '88002', title: 'Workshop Active Detail Item' }),
      ]);
      result.current.prioritizeFilterTargets(['ws:88001'], { owner: 'workshop-visible' });
      result.current.prioritizeFilterTargets(['ws:88002'], { urgent: true, owner: 'workshop-detail' });
    });

    await act(() => vi.advanceTimersByTimeAsync(50));
    expect(result.current.failedTargetKeys.size).toBe(8);

    shouldFail = false;
    dispatchedPerRound.length = 0;
    act(() => { result.current.retryFailedEvaluations(); });
    await act(() => vi.advanceTimersByTimeAsync(50));
    expect(dispatchedPerRound.slice(0, 2)).toEqual(['ws:88002', 'ws:88001']);

    dispatchedPerRound.length = 0;
    await act(async () => { await result.current.clearFilterCache(); });
    await act(() => vi.advanceTimersByTimeAsync(50));
    expect(dispatchedPerRound.slice(0, 2)).toEqual(['ws:88002', 'ws:88001']);
  });

  it('prepends a newly eligible front-scoped card ahead of existing items in pendingTargetsRef', async () => {
    const { snapshot, sig } = await makeFilterSnapshot(8, 'addon-front');
    snapshot.filterExclusions = [makeExclusion('addon-front-7', 'normal', undefined, { bindFingerprint: false })];
    const dispatchedKeys: string[] = [];
    const resolvers = new Map<string, () => void>();
    const evaluate = vi.fn(async (targets: FilterEvaluationTarget[]) => {
      const target = targets[0];
      dispatchedKeys.push(target.targetKey);
      await new Promise<void>((r) => { resolvers.set(target.targetKey, r); });
      return makeEvaluateBatchResponse(sig, [target], (t) => safeVerdict(t));
    });

    const { result, rerender, snapshotRef } = setup(snapshot, { evaluateFilterItems: evaluate });
    act(() => result.current.prioritizeFilterTargets(['addon:addon-front-7'], { owner: 'library-visible' }));
    await act(() => vi.advanceTimersByTimeAsync(50));
    expect(dispatchedKeys).toEqual(['addon:addon-front-0', 'addon:addon-front-1', 'addon:addon-front-2', 'addon:addon-front-3']);

    const nextSnapshot: DashboardSnapshot = { ...snapshot, filterExclusions: [] };
    snapshotRef.current = nextSnapshot;
    rerender({ snapshot: nextSnapshot });

    await act(async () => { resolvers.get('addon:addon-front-0')?.(); });
    expect(dispatchedKeys[4]).toBe('addon:addon-front-7');
  });

  it('demotes queued urgent targets when their owner scope closes before dispatch', async () => {
    const { snapshot, sig } = await makeFilterSnapshot(10, 'addon-demote');
    const dispatchedKeys: string[] = [];
    const resolvers = new Map<string, () => void>();
    const evaluate = vi.fn(async (targets: FilterEvaluationTarget[]) => {
      const target = targets[0];
      dispatchedKeys.push(target.targetKey);
      await new Promise<void>((r) => { resolvers.set(target.targetKey, r); });
      return makeEvaluateBatchResponse(sig, [target], (t) => safeVerdict(t));
    });

    const { result } = setup(snapshot, { evaluateFilterItems: evaluate });
    await act(() => vi.advanceTimersByTimeAsync(50));
    expect(dispatchedKeys).toHaveLength(4);

    act(() => {
      result.current.prioritizeFilterTargets(['addon:addon-demote-5'], { owner: 'library-visible' });
      result.current.prioritizeFilterTargets(['addon:addon-demote-8', 'addon:addon-demote-9'], { urgent: true, owner: 'bundle-detail' });
    });
    act(() => {
      result.current.prioritizeFilterTargets([], { urgent: true, owner: 'bundle-detail' });
    });

    await act(async () => { resolvers.get('addon:addon-demote-0')?.(); });
    expect(dispatchedKeys[4]).toBe('addon:addon-demote-5');
  });

  it('resets flushTimerRef on cleanup so StrictMode remounts flush queued evaluations normally', async () => {
    const { snapshot, sig } = await makeFilterSnapshot((s) => { s.addons = [s.addons[0]]; });
    const target = buildAddonFilterTarget(snapshot.addons[0]);
    const evaluate = vi.fn(async (targets: FilterEvaluationTarget[]) =>
      makeEvaluateBatchResponse(sig, targets, (item) => safeVerdict(item)),
    );

    const snapshotRef = { current: snapshot };
    const { result } = renderHook(
      () => useContentFilter({
        client: { ...getClient(false), evaluateFilterItems: evaluate },
        snapshot, snapshotRef, tRef: { current: i18n.t },
        commitSnapshot: () => true, nextSnapshotSeq: () => 1, notify: () => {}, setBusy: () => {},
      }),
      { wrapper: StrictMode },
    );

    await act(() => vi.advanceTimersByTimeAsync(50));
    expect(evaluate).toHaveBeenCalledTimes(1);
    expect(result.current.filterVerdicts[target.targetKey]).toBeDefined();
  });

  it('clears failedTargetKeys immediately when a streamed filter_verdicts_updated event arrives', async () => {
    const { snapshot, sig } = await makeFilterSnapshot((s) => { s.addons = [s.addons[0]]; });
    const target = buildAddonFilterTarget(snapshot.addons[0]);
    const evaluate = vi.fn(async () => ({
      policySignature: sig,
      items: [{ targetKey: target.targetKey, status: 'failed' as const, error: 'transient' }],
    }));

    const { result } = setup(snapshot, { evaluateFilterItems: evaluate });
    await act(() => vi.advanceTimersByTimeAsync(50));
    expect(result.current.failedTargetKeys.has(target.targetKey)).toBe(true);

    act(() => result.current.handleFilterVerdictsUpdated([safeVerdict(target)], sig, 0));
    expect(result.current.failedTargetKeys.has(target.targetKey)).toBe(false);
    expect(result.current.filterVerdicts[target.targetKey]).toBeDefined();
  });
});
