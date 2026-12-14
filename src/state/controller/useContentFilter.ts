import type { Dispatch, RefObject, SetStateAction } from 'react';
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type {
  ClientFilterConfig,
  DashboardSnapshot,
  FilterEvaluationTarget,
  FilterExclusionRecord,
  FilterItemVerdict,
  WorkshopItemRecord,
} from '../../api/ipc';
import {
  addonFilterKey,
  buildAddonFilterTarget,
  buildWorkshopFilterTarget,
  computeFilterPolicySignature,
  createDefaultFilterConfig,
  isAutomaticFilterTargetEnabled,
} from '../../utils/contentFilter';
import {
  EMPTY_REVISIONS,
  EMPTY_STRING_SET,
  EMPTY_VERDICTS,
  MAX_EVALUATION_LOG_ENTRIES,
  applyAcceptedVerdicts,
  buildAddonRevMap,
  findStaleAddonKeys,
  reconcileVerdictStore,
  removeTargetKeys,
  type FilterEvalPriority,
  type FilterEvaluationIssue,
  type FilterEvaluationLogEntry,
  type FilterTargetKeys,
  type VerdictStoreState,
} from './contentFilterQueue';
import type { DesktopClient, NotifyFn, TranslateFn } from './types';
import { useFilterEvaluationQueue } from './useFilterEvaluationQueue';
import { useFilterServiceActions } from './useFilterServiceActions';

export type {
  FilterEvalPriority,
  FilterEvaluationLogEntry,
  PrioritizeFilterTargetsOptions,
} from './contentFilterQueue';

export interface UseContentFilterParams {
  client: DesktopClient;
  snapshot: DashboardSnapshot | null;
  snapshotRef?: RefObject<DashboardSnapshot | null>;
  tRef: RefObject<TranslateFn>;
  commitSnapshot: (seq: number, next: DashboardSnapshot) => boolean;
  nextSnapshotSeq: () => number;
  notify: NotifyFn;
  setBusy: Dispatch<SetStateAction<boolean>>;
}

export function useContentFilter({
  client,
  snapshot,
  snapshotRef,
  tRef,
  commitSnapshot,
  nextSnapshotSeq,
  notify,
  setBusy,
}: UseContentFilterParams) {
  const defaultConfig = useMemo(() => createDefaultFilterConfig(), []);
  const filterConfig: ClientFilterConfig = snapshot?.config.filter ?? defaultConfig;

  const computedPolicySignature = useMemo(
    () => computeFilterPolicySignature(filterConfig),
    [filterConfig],
  );
  const policySignature = snapshot?.filterPolicySignature?.trim() || computedPolicySignature;
  const [cacheGenerationFloor, setCacheGenerationFloor] = useState(0);
  const snapshotCacheGeneration = snapshot?.filterCacheGeneration ?? 0;
  const cacheGeneration = Math.max(cacheGenerationFloor, snapshotCacheGeneration);

  const [verdictStore, setVerdictStore] = useState<VerdictStoreState>(() => ({
    policySig: policySignature,
    cacheGeneration,
    map: {},
    revisions: {},
  }));
  const [filterEvaluationLog, setFilterEvaluationLog] = useState<FilterEvaluationLogEntry[]>([]);
  const evaluationLogId = useRef(0);
  const [revealedStore, setRevealedStore] = useState<FilterTargetKeys>(() => ({
    policySig: policySignature,
    keys: new Set(),
  }));
  const [failedStore, setFailedStore] = useState<FilterTargetKeys>(() => ({
    policySig: policySignature,
    keys: new Set(),
  }));
  const [evalRetryNonce, setEvalRetryNonce] = useState(0);

  const [hydrationTracker, setHydrationTracker] = useState<{
    addons: DashboardSnapshot['addons'] | undefined;
    addonRevs: Map<string, string>;
    cached: FilterItemVerdict[] | undefined;
    policySig: string;
    cacheGeneration: number;
  }>({
    addons: undefined,
    addonRevs: new Map(),
    cached: undefined,
    policySig: policySignature,
    cacheGeneration,
  });

  // Reconcile addon revisions and hydrate complete revision-matching cachedFilterVerdicts at t = 0ms
  if (
    snapshot?.addons !== hydrationTracker.addons ||
    snapshot?.cachedFilterVerdicts !== hydrationTracker.cached ||
    policySignature !== hydrationTracker.policySig ||
    cacheGeneration !== hydrationTracker.cacheGeneration
  ) {
    const currentRevByKey = buildAddonRevMap(snapshot?.addons);
    const staleAddonKeys = findStaleAddonKeys(hydrationTracker.addonRevs, currentRevByKey);

    setHydrationTracker({
      addons: snapshot?.addons,
      addonRevs: currentRevByKey,
      cached: snapshot?.cachedFilterVerdicts,
      policySig: policySignature,
      cacheGeneration,
    });

    if (staleAddonKeys.size > 0) {
      setFailedStore((prev) => removeTargetKeys(prev, policySignature, staleAddonKeys));
      setRevealedStore((prev) => removeTargetKeys(prev, policySignature, staleAddonKeys));
    }

    setVerdictStore((prev) =>
      reconcileVerdictStore(
        prev,
        snapshot,
        currentRevByKey,
        policySignature,
        cacheGeneration,
        snapshotCacheGeneration,
      ),
    );
  }

  const verdictStoreIsCurrent =
    verdictStore.policySig === policySignature && verdictStore.cacheGeneration === cacheGeneration;
  const filterVerdicts = verdictStoreIsCurrent ? verdictStore.map : EMPTY_VERDICTS;
  const evaluatedRevisions = verdictStoreIsCurrent ? verdictStore.revisions : EMPTY_REVISIONS;
  const revealedCardIds = useMemo(
    () => (revealedStore.policySig === policySignature ? revealedStore.keys : EMPTY_STRING_SET),
    [revealedStore, policySignature],
  );
  const failedTargetKeys = useMemo(
    () => (failedStore.policySig === policySignature ? failedStore.keys : EMPTY_STRING_SET),
    [failedStore, policySignature],
  );

  const exclusionsByAddonId = useMemo(() => {
    const map = new Map<string, FilterExclusionRecord>();
    for (const excl of snapshot?.filterExclusions ?? []) {
      map.set(excl.addonId, excl);
    }
    return map;
  }, [snapshot?.filterExclusions]);

  const latestSnapshotRef = useRef<DashboardSnapshot | null>(snapshot);
  const policySigRef = useRef(policySignature);
  const filterConfigRef = useRef(filterConfig);
  const cacheGenerationRef = useRef(cacheGeneration);
  const currentRevByKeyRef = useRef<Map<string, string>>(new Map());
  const prevEnabledRef = useRef(filterConfig.enabled);
  const evaluatedRevisionsRef = useRef<Record<string, string>>({});
  const filterVerdictsRef = useRef<Record<string, FilterItemVerdict>>({});
  const workshopRegistryRef = useRef<Map<string, FilterEvaluationTarget>>(new Map());

  const appendEvaluationLog = useCallback((issues: FilterEvaluationIssue[]) => {
    if (issues.length === 0) return;
    const at = new Date().toISOString();
    const entries = issues.map((issue) => ({ ...issue, at, id: ++evaluationLogId.current }));
    setFilterEvaluationLog((prev) => [...entries, ...prev].slice(0, MAX_EVALUATION_LOG_ENTRIES));
  }, []);

  const updateFailedTargets = useCallback(
    (sig: string, issues: FilterEvaluationIssue[], completedKeys: string[] = []) => {
      if (issues.length === 0 && completedKeys.length === 0) return;
      setFailedStore((prev) => {
        const next = new Set(prev.policySig === sig ? prev.keys : []);
        let changed = prev.policySig !== sig;
        for (const key of completedKeys) {
          if (next.delete(key)) changed = true;
        }
        for (const { targetKey } of issues) {
          if (!next.has(targetKey)) {
            next.add(targetKey);
            changed = true;
          }
        }
        return changed ? { policySig: sig, keys: next } : prev;
      });
      appendEvaluationLog(issues);
    },
    [appendEvaluationLog],
  );

  const targetStillEligible = useCallback(
    (targetKey: string, revision?: string) => {
      const latest = snapshotRef?.current ?? latestSnapshotRef.current;
      if (
        !isAutomaticFilterTargetEnabled(targetKey, latest?.config.filter ?? filterConfigRef.current)
      ) {
        return false;
      }
      if (targetKey.startsWith('addon:')) {
        return (
          revision !== undefined &&
          currentRevByKeyRef.current.get(targetKey) === revision &&
          !latest?.filterExclusions.some(
            (entry) => entry.fingerprintValid && addonFilterKey(entry.addonId) === targetKey,
          )
        );
      }
      const registered = workshopRegistryRef.current.get(targetKey);
      return !registered || registered.revisionHint === revision;
    },
    [snapshotRef],
  );

  const mergeVerdicts = useCallback(
    (incoming: FilterItemVerdict[]) => {
      const accepted = applyAcceptedVerdicts(
        incoming,
        filterVerdictsRef.current,
        evaluatedRevisionsRef.current,
        targetStillEligible,
      );
      if (accepted.length === 0) return;

      const sig = policySigRef.current;
      const generation = cacheGenerationRef.current;
      setVerdictStore((prev) => {
        if (policySigRef.current !== sig || cacheGenerationRef.current !== generation) return prev;
        const samePolicy = prev.policySig === sig && prev.cacheGeneration === generation;
        const map = { ...(samePolicy ? prev.map : {}) };
        const revisions = { ...(samePolicy ? prev.revisions : {}) };
        for (const verdict of accepted) {
          map[verdict.targetKey] = verdict;
          if (verdict.complete !== false && verdict.revisionHint != null) {
            revisions[verdict.targetKey] = verdict.revisionHint;
          } else {
            delete revisions[verdict.targetKey];
          }
        }
        return { policySig: sig, cacheGeneration: generation, map, revisions };
      });
    },
    [targetStillEligible],
  );

  const isCurrentEvaluation = useCallback((targetKey: string, revision: string) => {
    const verdict = filterVerdictsRef.current[targetKey];
    return Boolean(
      evaluatedRevisionsRef.current[targetKey] === revision && verdict && verdict.complete !== false,
    );
  }, []);

  const {
    enqueueTargets,
    prioritizeFilterTargets,
    resetQueueState,
    clearFailedSigs,
    deleteFailedSig,
    deleteFailedSigsForTargetKeys,
    removeQueuedTargetIfRev,
  } = useFilterEvaluationQueue({
    client,
    snapshotRef,
    latestSnapshotRef,
    policySigRef,
    filterConfigRef,
    cacheGenerationRef,
    workshopRegistryRef,
    targetStillEligible,
    isCurrentEvaluation,
    mergeVerdicts,
    updateFailedTargets,
  });

  const clearEvaluationState = useCallback(
    (sig: string, options?: { clearVerdictStore?: boolean; bumpRetry?: boolean }) => {
      resetQueueState();
      evaluatedRevisionsRef.current = {};
      filterVerdictsRef.current = {};
      if (options?.clearVerdictStore) {
        setVerdictStore({
          policySig: sig,
          cacheGeneration: cacheGenerationRef.current,
          map: {},
          revisions: {},
        });
      }
      setRevealedStore({ policySig: sig, keys: new Set() });
      setFailedStore({ policySig: sig, keys: new Set() });
      if (options?.bumpRetry) {
        setEvalRetryNonce((n) => n + 1);
      }
    },
    [resetQueueState],
  );

  useLayoutEffect(() => {
    latestSnapshotRef.current = snapshot;
    filterConfigRef.current = filterConfig;
  }, [snapshot, filterConfig]);

  useLayoutEffect(() => {
    const map = buildAddonRevMap(snapshot?.addons);
    deleteFailedSigsForTargetKeys(findStaleAddonKeys(currentRevByKeyRef.current, map));
    currentRevByKeyRef.current = map;
  }, [deleteFailedSigsForTargetKeys, snapshot?.addons]);

  useEffect(() => {
    if (policySigRef.current !== policySignature || cacheGenerationRef.current !== cacheGeneration) {
      policySigRef.current = policySignature;
      cacheGenerationRef.current = cacheGeneration;
      clearEvaluationState(policySignature);
    }
  }, [cacheGeneration, clearEvaluationState, policySignature]);

  useEffect(() => {
    evaluatedRevisionsRef.current = { ...evaluatedRevisions };
    filterVerdictsRef.current = { ...filterVerdicts };
  }, [evaluatedRevisions, filterVerdicts]);

  const retryFailedEvaluations = useCallback(() => {
    clearFailedSigs();
    setFailedStore({ policySig: policySigRef.current, keys: new Set() });
    setEvalRetryNonce((n) => n + 1);
  }, [clearFailedSigs]);

  useEffect(() => {
    const wasEnabled = prevEnabledRef.current;
    prevEnabledRef.current = filterConfig.enabled;
    if (filterConfig.enabled && !wasEnabled) {
      retryFailedEvaluations();
    }
  }, [filterConfig.enabled, retryFailedEvaluations]);

  // Automatic Library evaluation (skipping addons with a valid fingerprint exclusion)
  useEffect(() => {
    if (!filterConfig.enabled || !filterConfig.applyToLibrary || !snapshot) return;
    const targets: FilterEvaluationTarget[] = [];
    for (const addon of snapshot.addons) {
      if (!exclusionsByAddonId.get(addon.id)?.fingerprintValid) {
        targets.push(buildAddonFilterTarget(addon));
      }
    }
    enqueueTargets(targets);
  }, [
    cacheGeneration,
    enqueueTargets,
    evalRetryNonce,
    exclusionsByAddonId,
    filterConfig.applyToLibrary,
    filterConfig.enabled,
    policySignature,
    snapshot,
  ]);

  // Re-evaluate registered Workshop items when filter settings or policy change
  useEffect(() => {
    if (!filterConfig.enabled || !filterConfig.applyToWorkshop) return;
    enqueueTargets(Array.from(workshopRegistryRef.current.values()));
  }, [
    cacheGeneration,
    enqueueTargets,
    evalRetryNonce,
    filterConfig.applyToWorkshop,
    filterConfig.enabled,
    policySignature,
    snapshot?.cachedFilterVerdicts,
  ]);

  const registerWorkshopItems = useCallback(
    (
      items: WorkshopItemRecord[],
      options?: { onlyIfMissing?: boolean; priority?: FilterEvalPriority },
    ) => {
      if (items.length === 0) return;
      const onlyIfMissing = options?.onlyIfMissing ?? false;
      const sig = policySigRef.current;
      const staleKeys = new Set<string>();
      const targets: FilterEvaluationTarget[] = [];
      for (const item of items) {
        const target = buildWorkshopFilterTarget(item);
        const previous = workshopRegistryRef.current.get(target.targetKey);
        if (previous) {
          if (onlyIfMissing) continue;
          if (previous.revisionHint !== target.revisionHint) {
            staleKeys.add(target.targetKey);
            deleteFailedSig(sig, target.targetKey, previous.revisionHint ?? '');
          }
        }
        workshopRegistryRef.current.set(target.targetKey, target);
        targets.push(target);
      }
      if (staleKeys.size > 0) {
        setFailedStore((prev) => removeTargetKeys(prev, sig, staleKeys));
        setRevealedStore((prev) => removeTargetKeys(prev, sig, staleKeys));
      }
      if (workshopRegistryRef.current.size > 160) {
        const keys = Array.from(workshopRegistryRef.current.keys());
        for (let i = 0; i < keys.length - 120; i += 1) {
          workshopRegistryRef.current.delete(keys[i]);
        }
      }
      if (targets.length > 0 && filterConfig.enabled && filterConfig.applyToWorkshop) {
        enqueueTargets(targets, { priority: options?.priority });
      }
    },
    [deleteFailedSig, enqueueTargets, filterConfig.applyToWorkshop, filterConfig.enabled],
  );

  const handleFilterVerdictsUpdated = useCallback(
    (verdicts: FilterItemVerdict[], eventPolicySignature?: string, generation = 0) => {
      if (
        eventPolicySignature !== policySigRef.current ||
        generation !== cacheGenerationRef.current
      ) {
        return;
      }
      const completedKeys: string[] = [];
      for (const verdict of verdicts) {
        if (
          verdict.targetKey.startsWith('sandbox:') ||
          verdict.complete === false ||
          !targetStillEligible(verdict.targetKey, verdict.revisionHint)
        ) {
          continue;
        }
        const rev = verdict.revisionHint ?? '';
        deleteFailedSig(eventPolicySignature, verdict.targetKey, rev);
        removeQueuedTargetIfRev(verdict.targetKey, rev);
        completedKeys.push(verdict.targetKey);
      }
      if (completedKeys.length > 0) {
        updateFailedTargets(eventPolicySignature, [], completedKeys);
      }
      mergeVerdicts(verdicts);
    },
    [
      deleteFailedSig,
      mergeVerdicts,
      removeQueuedTargetIfRev,
      targetStillEligible,
      updateFailedTargets,
    ],
  );

  const revealCard = useCallback((cardKey: string) => {
    const sig = policySigRef.current;
    setRevealedStore((prev) => {
      const base = prev.policySig === sig ? prev.keys : new Set<string>();
      if (base.has(cardKey)) return prev;
      const next = new Set(base);
      next.add(cardKey);
      return { policySig: sig, keys: next };
    });
  }, []);

  const resetLocalVerdicts = useCallback(
    (generation?: number) => {
      if (generation != null) {
        cacheGenerationRef.current = Math.max(cacheGenerationRef.current, generation);
        setCacheGenerationFloor((floor) => Math.max(floor, generation));
      }
      clearEvaluationState(policySigRef.current, { clearVerdictStore: true, bumpRetry: true });
    },
    [clearEvaluationState],
  );

  const serviceActions = useFilterServiceActions({
    client,
    tRef,
    commitSnapshot,
    nextSnapshotSeq,
    notify,
    setBusy,
    appendEvaluationLog,
    retryFailedEvaluations,
    resetLocalVerdicts,
  });

  return {
    filterConfig,
    filterVerdicts,
    evaluatedRevisions,
    exclusionsByAddonId,
    filterEvaluationLog,
    revealedCardIds,
    failedTargetKeys,
    revealCard,
    retryFailedEvaluations,
    prioritizeFilterTargets,
    registerWorkshopItems,
    handleFilterVerdictsUpdated,
    ...serviceActions,
  };
}
