import type { RefObject } from 'react';
import { useCallback, useEffect, useRef } from 'react';
import type {
  ClientFilterConfig,
  DashboardSnapshot,
  FilterEvaluationTarget,
  FilterItemVerdict,
} from '../../api/ipc';
import { formatErrorMessage } from '../../shared/format';
import {
  buildAddonFilterTarget,
  isAutomaticFilterTargetEnabled,
} from '../../utils/contentFilter';
import {
  EVAL_DEBOUNCE_MS,
  MAX_CONCURRENT_EVAL_REQUESTS,
  computeActivePriorityOrder,
  dedupeKeys,
  prependTargetsToMap,
  promoteKeyOrderInMap,
  targetRevKey,
  targetSigKey,
  type FilterEvalPriority,
  type FilterEvaluationIssue,
  type PrioritizeFilterTargetsOptions,
  type PriorityScopeEntry,
} from './contentFilterQueue';
import type { DesktopClient } from './types';

export interface UseFilterEvaluationQueueParams {
  client: DesktopClient;
  snapshotRef?: RefObject<DashboardSnapshot | null>;
  latestSnapshotRef: RefObject<DashboardSnapshot | null>;
  policySigRef: RefObject<string>;
  filterConfigRef: RefObject<ClientFilterConfig>;
  cacheGenerationRef: RefObject<number>;
  workshopRegistryRef: RefObject<Map<string, FilterEvaluationTarget>>;
  targetStillEligible: (targetKey: string, revision?: string) => boolean;
  isCurrentEvaluation: (targetKey: string, revision: string) => boolean;
  mergeVerdicts: (incoming: FilterItemVerdict[]) => void;
  updateFailedTargets: (
    sig: string,
    issues: FilterEvaluationIssue[],
    completedKeys?: string[],
  ) => void;
}

export function useFilterEvaluationQueue({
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
}: UseFilterEvaluationQueueParams) {
  const evalEpochRef = useRef(0);
  const activeBatchCountRef = useRef(0);
  const priorityTargetsRef = useRef<Map<string, FilterEvaluationTarget>>(new Map());
  const pendingTargetsRef = useRef<Map<string, FilterEvaluationTarget>>(new Map());
  const priorityScopesRef = useRef<Map<string, PriorityScopeEntry>>(new Map());
  const priorityScopeSeqRef = useRef(0);
  const inFlightSigsRef = useRef<Set<string>>(new Set());
  const inFlightTargetRevsRef = useRef<Map<string, number>>(new Map());
  const failedSigsRef = useRef<Set<string>>(new Set());
  const flushTimerRef = useRef<number | null>(null);

  useEffect(() => {
    const inFlightSigs = inFlightSigsRef.current;
    const inFlightTargetRevs = inFlightTargetRevsRef.current;
    return () => {
      evalEpochRef.current += 1;
      activeBatchCountRef.current = 0;
      inFlightSigs.clear();
      inFlightTargetRevs.clear();
      if (flushTimerRef.current !== null) {
        window.clearTimeout(flushTimerRef.current);
        flushTimerRef.current = null;
      }
    };
  }, []);

  const isTargetInFlight = useCallback((sigNow: string, targetKey: string, rev: string) => {
    return (
      inFlightSigsRef.current.has(targetSigKey(sigNow, targetKey, rev)) ||
      (inFlightTargetRevsRef.current.get(targetRevKey(targetKey, rev)) ?? 0) > 0
    );
  }, []);

  const canScheduleTarget = useCallback(
    (sigNow: string, target: FilterEvaluationTarget, checkEligibility = true): boolean => {
      const rev = target.revisionHint ?? '';
      if (checkEligibility && !targetStillEligible(target.targetKey, target.revisionHint)) {
        return false;
      }
      return (
        !isCurrentEvaluation(target.targetKey, rev) &&
        !isTargetInFlight(sigNow, target.targetKey, rev) &&
        !failedSigsRef.current.has(targetSigKey(sigNow, target.targetKey, rev))
      );
    },
    [isCurrentEvaluation, isTargetInFlight, targetStillEligible],
  );

  const resetQueueState = useCallback(() => {
    evalEpochRef.current += 1;
    activeBatchCountRef.current = 0;
    priorityTargetsRef.current.clear();
    pendingTargetsRef.current.clear();
    inFlightSigsRef.current.clear();
    inFlightTargetRevsRef.current.clear();
    failedSigsRef.current.clear();
    if (flushTimerRef.current !== null) {
      window.clearTimeout(flushTimerRef.current);
      flushTimerRef.current = null;
    }
  }, []);

  const clearFailedSigs = useCallback(() => {
    failedSigsRef.current.clear();
  }, []);

  const deleteFailedSig = useCallback((sig: string, targetKey: string, rev: string) => {
    failedSigsRef.current.delete(targetSigKey(sig, targetKey, rev));
  }, []);

  const deleteFailedSigsForTargetKeys = useCallback((staleKeys: ReadonlySet<string>) => {
    if (staleKeys.size === 0) return;
    for (const sigEntry of Array.from(failedSigsRef.current)) {
      const parts = sigEntry.split('::');
      if (parts.length >= 2 && staleKeys.has(parts[1])) {
        failedSigsRef.current.delete(sigEntry);
      }
    }
  }, []);

  const removeQueuedTargetIfRev = useCallback((targetKey: string, rev: string) => {
    for (const queue of [priorityTargetsRef.current, pendingTargetsRef.current]) {
      const queued = queue.get(targetKey);
      if (queued && (queued.revisionHint ?? '') === rev) {
        queue.delete(targetKey);
      }
    }
  }, []);

  const flushEvaluationQueue = useCallback(() => {
    if (flushTimerRef.current !== null) {
      window.clearTimeout(flushTimerRef.current);
      flushTimerRef.current = null;
    }

    const takeNextTarget = (sigNow: string): FilterEvaluationTarget | null => {
      for (const queue of [priorityTargetsRef.current, pendingTargetsRef.current]) {
        for (const [key, target] of queue) {
          queue.delete(key);
          if (!canScheduleTarget(sigNow, target)) {
            continue;
          }
          return target;
        }
      }
      return null;
    };

    const pump = () => {
      while (
        activeBatchCountRef.current < MAX_CONCURRENT_EVAL_REQUESTS &&
        (priorityTargetsRef.current.size > 0 || pendingTargetsRef.current.size > 0)
      ) {
        const dispatchSig = policySigRef.current;
        const target = takeNextTarget(dispatchSig);
        if (!target) {
          break;
        }

        const chunk = [target];
        const epoch = evalEpochRef.current;
        const reqRev = target.revisionHint ?? '';
        const targetSig = targetSigKey(dispatchSig, target.targetKey, reqRev);
        const revKey = targetRevKey(target.targetKey, reqRev);
        inFlightSigsRef.current.add(targetSig);
        inFlightTargetRevsRef.current.set(
          revKey,
          (inFlightTargetRevsRef.current.get(revKey) ?? 0) + 1,
        );
        activeBatchCountRef.current += 1;
        let requeueUnderCurrentPolicy = false;

        void client
          .evaluateFilterItems(chunk, true)
          .then((response) => {
            if (
              evalEpochRef.current !== epoch ||
              (response.cacheGeneration ?? 0) !== cacheGenerationRef.current
            ) {
              return;
            }
            if (dispatchSig !== policySigRef.current) {
              requeueUnderCurrentPolicy = true;
              return;
            }
            if (
              response.policySignature &&
              response.policySignature !== policySigRef.current
            ) {
              return;
            }
            const sig = policySigRef.current;

            const verdicts: FilterItemVerdict[] = [];
            const clearedKeys: string[] = [];
            const issues: FilterEvaluationIssue[] = [];

            for (const item of response.items) {
              if (
                item.targetKey !== target.targetKey ||
                !targetStillEligible(item.targetKey, reqRev)
              ) {
                continue;
              }
              const itemSig = targetSigKey(sig, item.targetKey, reqRev);
              const dispatchItemSig = targetSigKey(dispatchSig, item.targetKey, reqRev);

              if (
                item.status === 'completed' &&
                item.complete !== false &&
                item.verdict.complete !== false
              ) {
                verdicts.push(item.verdict);
                failedSigsRef.current.delete(itemSig);
                failedSigsRef.current.delete(dispatchItemSig);
                clearedKeys.push(item.targetKey);
                continue;
              }

              // Never let a late failure/incomplete result overwrite an already-completed card.
              if (isCurrentEvaluation(item.targetKey, reqRev)) {
                continue;
              }

              failedSigsRef.current.add(itemSig);
              if (item.status === 'failed') {
                issues.push({ targetKey: item.targetKey, status: 'failed', error: item.error });
              } else {
                issues.push({ targetKey: item.targetKey, status: 'incomplete' });
                if (item.verdict.flagged) {
                  verdicts.push({ ...item.verdict, complete: false });
                }
              }
            }

            updateFailedTargets(sig, issues, clearedKeys);
            mergeVerdicts(verdicts);
          })
          .catch((err) => {
            if (evalEpochRef.current !== epoch) return;
            if (dispatchSig !== policySigRef.current) {
              requeueUnderCurrentPolicy = true;
              return;
            }
            const sig = policySigRef.current;
            const error = formatErrorMessage(err);
            if (
              !targetStillEligible(target.targetKey, target.revisionHint) ||
              isCurrentEvaluation(target.targetKey, reqRev)
            ) {
              return;
            }
            failedSigsRef.current.add(targetSigKey(sig, target.targetKey, reqRev));
            updateFailedTargets(sig, [{ targetKey: target.targetKey, status: 'failed', error }]);
          })
          .finally(() => {
            if (evalEpochRef.current === epoch) {
              inFlightSigsRef.current.delete(targetSig);
              const nextCount = (inFlightTargetRevsRef.current.get(revKey) ?? 1) - 1;
              if (nextCount <= 0) {
                inFlightTargetRevsRef.current.delete(revKey);
              } else {
                inFlightTargetRevsRef.current.set(revKey, nextCount);
              }
              activeBatchCountRef.current = Math.max(0, activeBatchCountRef.current - 1);
              if (requeueUnderCurrentPolicy && canScheduleTarget(policySigRef.current, target)) {
                const { urgentKeys, urgentSet, frontKeys, frontSet } = computeActivePriorityOrder(
                  priorityScopesRef.current,
                );
                if (urgentSet.has(target.targetKey)) {
                  priorityTargetsRef.current.set(target.targetKey, target);
                  priorityTargetsRef.current = promoteKeyOrderInMap(
                    priorityTargetsRef.current,
                    urgentKeys,
                  );
                } else if (frontSet.has(target.targetKey)) {
                  pendingTargetsRef.current.set(target.targetKey, target);
                  pendingTargetsRef.current = promoteKeyOrderInMap(
                    pendingTargetsRef.current,
                    frontKeys,
                  );
                } else {
                  pendingTargetsRef.current.set(target.targetKey, target);
                }
              }
              pump();
            }
          });
      }

      if (
        priorityTargetsRef.current.size === 0 &&
        pendingTargetsRef.current.size === 0 &&
        flushTimerRef.current !== null
      ) {
        window.clearTimeout(flushTimerRef.current);
        flushTimerRef.current = null;
      }
    };

    pump();
  }, [
    cacheGenerationRef,
    canScheduleTarget,
    client,
    isCurrentEvaluation,
    mergeVerdicts,
    policySigRef,
    targetStillEligible,
    updateFailedTargets,
  ]);

  const scheduleQueueFlushIfIdle = useCallback(() => {
    if (
      flushTimerRef.current === null &&
      activeBatchCountRef.current < MAX_CONCURRENT_EVAL_REQUESTS &&
      (priorityTargetsRef.current.size > 0 || pendingTargetsRef.current.size > 0)
    ) {
      flushTimerRef.current = window.setTimeout(flushEvaluationQueue, EVAL_DEBOUNCE_MS);
    }
  }, [flushEvaluationQueue]);

  const enqueueTargets = useCallback(
    (targets: FilterEvaluationTarget[], options?: { priority?: FilterEvalPriority }) => {
      if (targets.length === 0) return;
      const priority = options?.priority ?? 'normal';
      const { urgentKeys, urgentSet, frontKeys, frontSet } = computeActivePriorityOrder(
        priorityScopesRef.current,
      );
      const sig = policySigRef.current;
      const explicitUrgent: FilterEvaluationTarget[] = [];
      const explicitFront: FilterEvaluationTarget[] = [];
      let addedUrgentScope = false;
      let addedFrontScope = false;
      let added = false;

      for (const target of targets) {
        if (!canScheduleTarget(sig, target, false)) {
          continue;
        }
        added = true;
        if (priority === 'urgent') {
          pendingTargetsRef.current.delete(target.targetKey);
          explicitUrgent.push(target);
        } else if (urgentSet.has(target.targetKey)) {
          pendingTargetsRef.current.delete(target.targetKey);
          priorityTargetsRef.current.set(target.targetKey, target);
          addedUrgentScope = true;
        } else if (priorityTargetsRef.current.has(target.targetKey)) {
          priorityTargetsRef.current.set(target.targetKey, target);
        } else if (priority === 'front') {
          explicitFront.push(target);
        } else if (frontSet.has(target.targetKey)) {
          pendingTargetsRef.current.set(target.targetKey, target);
          addedFrontScope = true;
        } else {
          pendingTargetsRef.current.set(target.targetKey, target);
        }
      }

      if (explicitUrgent.length > 0) {
        priorityTargetsRef.current = prependTargetsToMap(priorityTargetsRef.current, explicitUrgent);
      } else if (addedUrgentScope) {
        priorityTargetsRef.current = promoteKeyOrderInMap(priorityTargetsRef.current, urgentKeys);
      }

      if (explicitFront.length > 0) {
        pendingTargetsRef.current = prependTargetsToMap(pendingTargetsRef.current, explicitFront);
      } else if (addedFrontScope) {
        pendingTargetsRef.current = promoteKeyOrderInMap(pendingTargetsRef.current, frontKeys);
      }

      if (added) {
        scheduleQueueFlushIfIdle();
      }
    },
    [canScheduleTarget, policySigRef, scheduleQueueFlushIfIdle],
  );

  const prioritizeFilterTargets = useCallback(
    (targetKeys: string[], options?: PrioritizeFilterTargetsOptions) => {
      const urgent = options?.urgent ?? false;
      const owner = options?.owner ?? (urgent ? '__default_urgent__' : '__default_front__');
      const { list: dedupedKeys, seen: seenInput } = dedupeKeys(targetKeys);

      const prevEntry = priorityScopesRef.current.get(owner);
      const removedFromUrgent = new Set<string>();
      if (prevEntry?.urgent) {
        for (const oldKey of prevEntry.keys) {
          if (!urgent || !seenInput.has(oldKey)) {
            removedFromUrgent.add(oldKey);
          }
        }
      }

      if (dedupedKeys.length === 0) {
        priorityScopesRef.current.delete(owner);
      } else {
        priorityScopeSeqRef.current += 1;
        priorityScopesRef.current.set(owner, {
          urgent,
          keys: dedupedKeys,
          order: priorityScopeSeqRef.current,
        });
      }

      const { urgentKeys, urgentSet, frontKeys } = computeActivePriorityOrder(
        priorityScopesRef.current,
      );

      // Demote still-queued targets belonging only to a closed/updated urgent scope.
      if (removedFromUrgent.size > 0) {
        for (const key of removedFromUrgent) {
          if (!urgentSet.has(key)) {
            const demoted = priorityTargetsRef.current.get(key);
            if (demoted) {
              priorityTargetsRef.current.delete(key);
              pendingTargetsRef.current.set(key, demoted);
            }
          }
        }
      }

      // Resolve any urgent target not yet queued (e.g. when child sheet effects run before parent enqueue).
      if (urgent && dedupedKeys.length > 0) {
        const sig = policySigRef.current;
        const liveSnapshot = snapshotRef?.current ?? latestSnapshotRef.current;
        const liveAddons = liveSnapshot?.addons;
        const liveFilterCfg = liveSnapshot?.config.filter ?? filterConfigRef.current;

        for (const key of dedupedKeys) {
          if (priorityTargetsRef.current.has(key) || pendingTargetsRef.current.has(key)) {
            continue;
          }
          if (key.startsWith('addon:') && liveAddons) {
            const addonId = key.slice('addon:'.length);
            const matched = liveAddons.find((addon) => addon.id === addonId);
            const excluded = liveSnapshot?.filterExclusions.some(
              (entry) => entry.fingerprintValid && entry.addonId === addonId,
            );
            if (matched && !excluded && isAutomaticFilterTargetEnabled(key, liveFilterCfg)) {
              const candidate = buildAddonFilterTarget(matched);
              if (canScheduleTarget(sig, candidate, false)) {
                priorityTargetsRef.current.set(key, candidate);
              }
            }
          } else {
            const registered = workshopRegistryRef.current.get(key);
            if (registered && canScheduleTarget(sig, registered)) {
              priorityTargetsRef.current.set(key, registered);
            }
          }
        }
      }

      // Move any queued urgent targets from pendingTargetsRef into priorityTargetsRef, then enforce urgent order.
      for (const key of urgentKeys) {
        const pendingTarget = pendingTargetsRef.current.get(key);
        if (pendingTarget) {
          pendingTargetsRef.current.delete(key);
          if (!priorityTargetsRef.current.has(key)) {
            priorityTargetsRef.current.set(key, pendingTarget);
          }
        }
      }
      priorityTargetsRef.current = promoteKeyOrderInMap(priorityTargetsRef.current, urgentKeys);

      // Reorder front targets to the front of pendingTargetsRef (never demoting urgent items).
      pendingTargetsRef.current = promoteKeyOrderInMap(pendingTargetsRef.current, frontKeys);

      scheduleQueueFlushIfIdle();
    },
    [
      canScheduleTarget,
      filterConfigRef,
      latestSnapshotRef,
      policySigRef,
      scheduleQueueFlushIfIdle,
      snapshotRef,
      workshopRegistryRef,
    ],
  );

  return {
    enqueueTargets,
    prioritizeFilterTargets,
    resetQueueState,
    clearFailedSigs,
    deleteFailedSig,
    deleteFailedSigsForTargetKeys,
    removeQueuedTargetIfRev,
  };
}
