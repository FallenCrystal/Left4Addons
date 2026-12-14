import { dequal } from 'dequal';
import type {
  AddonSummary,
  DashboardSnapshot,
  FilterEvaluationTarget,
  FilterItemVerdict,
} from '../../api/ipc';
import { addonFilterKey, buildAddonRevisionHint } from '../../utils/contentFilter';

export const MAX_CONCURRENT_EVAL_REQUESTS = 4;
export const EVAL_DEBOUNCE_MS = 50;
export const MAX_EVALUATION_LOG_ENTRIES = 100;

export const EMPTY_STRING_SET = new Set<string>();
export const EMPTY_VERDICTS: Record<string, FilterItemVerdict> = {};
export const EMPTY_REVISIONS: Record<string, string> = {};

export type FilterEvalPriority = 'normal' | 'front' | 'urgent';

export interface PrioritizeFilterTargetsOptions {
  urgent?: boolean;
  owner?: string;
}

export interface PriorityScopeEntry {
  urgent: boolean;
  keys: string[];
  order: number;
}

export type FilterEvaluationIssue =
  | { targetKey: string; status: 'failed'; error?: string }
  | { targetKey: string; status: 'incomplete' };

export type FilterEvaluationLogEntry = FilterEvaluationIssue & {
  id: number;
  at: string;
};

export interface FilterTargetKeys {
  policySig: string;
  keys: Set<string>;
}

export interface VerdictStoreState {
  policySig: string;
  cacheGeneration: number;
  map: Record<string, FilterItemVerdict>;
  revisions: Record<string, string>;
}

export function targetSigKey(policySig: string, targetKey: string, rev: string): string {
  return `${policySig}::${targetKey}::${rev}`;
}

export function targetRevKey(targetKey: string, rev: string): string {
  return `${targetKey}::${rev}`;
}

export function dedupeKeys(keys: readonly string[]): {
  list: string[];
  seen: Set<string>;
} {
  const list: string[] = [];
  const seen = new Set<string>();
  for (const key of keys) {
    if (!seen.has(key)) {
      seen.add(key);
      list.push(key);
    }
  }
  return { list, seen };
}

export function removeTargetKeys(
  state: FilterTargetKeys,
  policySig: string,
  staleKeys: ReadonlySet<string>,
): FilterTargetKeys {
  if (state.policySig !== policySig || state.keys.size === 0) return state;
  const keys = new Set(state.keys);
  for (const key of staleKeys) keys.delete(key);
  return keys.size === state.keys.size ? state : { policySig, keys };
}

export function isSameVerdict(a: FilterItemVerdict, b: FilterItemVerdict): boolean {
  if (a === b) return true;
  if ((a.complete !== false) !== (b.complete !== false)) return false;
  return dequal(
    { ...a, complete: a.complete !== false },
    { ...b, complete: b.complete !== false },
  );
}

export function prependTargetsToMap(
  current: Map<string, FilterEvaluationTarget>,
  promoted: readonly FilterEvaluationTarget[],
): Map<string, FilterEvaluationTarget> {
  if (promoted.length === 0) return current;
  const next = new Map<string, FilterEvaluationTarget>();
  for (const target of promoted) {
    next.set(target.targetKey, target);
  }
  for (const [key, target] of current) {
    if (!next.has(key)) {
      next.set(key, target);
    }
  }
  return next;
}

export function computeActivePriorityOrder(scopes: ReadonlyMap<string, PriorityScopeEntry>): {
  urgentKeys: string[];
  urgentSet: Set<string>;
  frontKeys: string[];
  frontSet: Set<string>;
} {
  const orderedScopes = Array.from(scopes.values()).sort((a, b) => b.order - a.order);
  const urgentKeys: string[] = [];
  const urgentSet = new Set<string>();
  const frontKeys: string[] = [];
  const frontSet = new Set<string>();

  for (const scope of orderedScopes) {
    if (!scope.urgent) continue;
    for (const key of scope.keys) {
      if (!urgentSet.has(key)) {
        urgentSet.add(key);
        urgentKeys.push(key);
      }
    }
  }
  for (const scope of orderedScopes) {
    if (scope.urgent) continue;
    for (const key of scope.keys) {
      if (!urgentSet.has(key) && !frontSet.has(key)) {
        frontSet.add(key);
        frontKeys.push(key);
      }
    }
  }
  return { urgentKeys, urgentSet, frontKeys, frontSet };
}

export function promoteKeyOrderInMap(
  current: Map<string, FilterEvaluationTarget>,
  orderedKeys: readonly string[],
): Map<string, FilterEvaluationTarget> {
  if (current.size <= 1 || orderedKeys.length === 0) return current;
  const promoted: FilterEvaluationTarget[] = [];
  for (const key of orderedKeys) {
    const target = current.get(key);
    if (target) {
      promoted.push(target);
    }
  }
  return prependTargetsToMap(current, promoted);
}

export function buildAddonRevMap(addons?: readonly AddonSummary[]): Map<string, string> {
  const map = new Map<string, string>();
  if (!addons) return map;
  for (const addon of addons) {
    map.set(addonFilterKey(addon.id), buildAddonRevisionHint(addon));
  }
  return map;
}

export function findStaleAddonKeys(
  prevRevs: ReadonlyMap<string, string>,
  nextRevs: ReadonlyMap<string, string>,
): Set<string> {
  const staleKeys = new Set<string>();
  for (const [key, prevRev] of prevRevs) {
    if (nextRevs.get(key) !== prevRev) {
      staleKeys.add(key);
    }
  }
  return staleKeys;
}

export function reconcileVerdictStore(
  prev: VerdictStoreState,
  snapshot: DashboardSnapshot | null,
  currentRevByKey: ReadonlyMap<string, string>,
  policySignature: string,
  cacheGeneration: number,
  snapshotCacheGeneration: number,
): VerdictStoreState {
  const samePolicy =
    prev.policySig === policySignature && prev.cacheGeneration === cacheGeneration;
  const nextMap = { ...(samePolicy ? prev.map : {}) };
  const nextRevs = { ...(samePolicy ? prev.revisions : {}) };
  let changed = !samePolicy;

  if (snapshot) {
    for (const key of Object.keys(nextMap)) {
      if (key.startsWith('addon:') && nextMap[key].revisionHint !== currentRevByKey.get(key)) {
        delete nextMap[key];
        delete nextRevs[key];
        changed = true;
      }
    }
    for (const key of Object.keys(nextRevs)) {
      if (!key.startsWith('addon:')) continue;
      const currentRev = currentRevByKey.get(key);
      if (currentRev === undefined || nextRevs[key] !== currentRev) {
        delete nextRevs[key];
        delete nextMap[key];
        changed = true;
      }
    }
  }

  const cached =
    snapshotCacheGeneration === cacheGeneration ? (snapshot?.cachedFilterVerdicts ?? []) : [];

  for (const v of cached) {
    if (v.targetKey.startsWith('sandbox:')) continue;
    if (v.complete === false || v.revisionHint == null) continue;
    const currentRev = currentRevByKey.get(v.targetKey);
    if (currentRev === undefined || v.revisionHint !== currentRev) continue;
    if (!nextMap[v.targetKey] || nextMap[v.targetKey].complete === false) {
      nextMap[v.targetKey] = v;
      changed = true;
    }
    if (nextRevs[v.targetKey] !== v.revisionHint) {
      nextRevs[v.targetKey] = v.revisionHint;
      changed = true;
    }
  }

  return changed
    ? { policySig: policySignature, cacheGeneration, map: nextMap, revisions: nextRevs }
    : prev;
}

export function applyAcceptedVerdicts(
  incoming: readonly FilterItemVerdict[],
  verdictsMap: Record<string, FilterItemVerdict>,
  revisionsMap: Record<string, string>,
  isEligible: (targetKey: string, revision?: string) => boolean,
): FilterItemVerdict[] {
  const accepted: FilterItemVerdict[] = [];
  for (const verdict of incoming) {
    if (
      verdict.targetKey.startsWith('sandbox:') ||
      !isEligible(verdict.targetKey, verdict.revisionHint) ||
      (verdict.complete === false && !verdict.flagged)
    ) {
      continue;
    }
    const existing = verdictsMap[verdict.targetKey];
    const complete = verdict.complete !== false;
    if (existing && existing.revisionHint === verdict.revisionHint) {
      const existingComplete = existing.complete !== false;
      if (existingComplete && !complete) continue;
      if (
        existingComplete === complete &&
        Date.parse(existing.evaluatedAt) > Date.parse(verdict.evaluatedAt)
      ) {
        continue;
      }
      if (
        isSameVerdict(existing, verdict) &&
        (!complete ||
          verdict.revisionHint == null ||
          revisionsMap[verdict.targetKey] === verdict.revisionHint)
      ) {
        continue;
      }
    }
    verdictsMap[verdict.targetKey] = verdict;
    accepted.push(verdict);
    if (complete && verdict.revisionHint != null) {
      revisionsMap[verdict.targetKey] = verdict.revisionHint;
    } else {
      delete revisionsMap[verdict.targetKey];
    }
  }
  return accepted;
}
