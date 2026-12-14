import { dequal } from 'dequal';
import type { AddonSummary, DashboardSnapshot, FilterEvaluationTarget, FilterItemVerdict } from '../../api/ipc';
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

export type FilterEvaluationLogEntry = FilterEvaluationIssue & { id: number; at: string };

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

export const targetSigKey = (policySig: string, targetKey: string, rev: string) => `${policySig}::${targetKey}::${rev}`;
export const targetRevKey = (targetKey: string, rev: string) => `${targetKey}::${rev}`;

export function dedupeKeys(keys: readonly string[]): { list: string[]; seen: Set<string> } {
  const seen = new Set<string>();
  const list = keys.filter((k) => !seen.has(k) && (seen.add(k), true));
  return { list, seen };
}

export function removeTargetKeys(state: FilterTargetKeys, policySig: string, staleKeys: ReadonlySet<string>): FilterTargetKeys {
  if (state.policySig !== policySig || state.keys.size === 0) return state;
  const keys = new Set(state.keys);
  for (const key of staleKeys) keys.delete(key);
  return keys.size === state.keys.size ? state : { policySig, keys };
}

function isSameVerdict(a: FilterItemVerdict, b: FilterItemVerdict): boolean {
  if (a === b) return true;
  if ((a.complete !== false) !== (b.complete !== false)) return false;
  return dequal({ ...a, complete: a.complete !== false }, { ...b, complete: b.complete !== false });
}

export function prependTargetsToMap(
  current: Map<string, FilterEvaluationTarget>,
  promoted: readonly FilterEvaluationTarget[],
): Map<string, FilterEvaluationTarget> {
  if (promoted.length === 0) return current;
  const next = new Map<string, FilterEvaluationTarget>();
  for (const target of promoted) next.set(target.targetKey, target);
  for (const [key, target] of current) if (!next.has(key)) next.set(key, target);
  return next;
}

export function computeActivePriorityOrder(scopes: ReadonlyMap<string, PriorityScopeEntry>) {
  const orderedScopes = Array.from(scopes.values()).sort((a, b) => b.order - a.order);
  const collect = (wantUrgent: boolean, exclude?: Set<string>) => {
    const keys: string[] = [];
    const set = new Set<string>();
    for (const scope of orderedScopes) {
      if (scope.urgent !== wantUrgent) continue;
      for (const key of scope.keys) {
        if (!set.has(key) && !exclude?.has(key)) { set.add(key); keys.push(key); }
      }
    }
    return { keys, set };
  };
  const { keys: urgentKeys, set: urgentSet } = collect(true);
  const { keys: frontKeys, set: frontSet } = collect(false, urgentSet);
  return { urgentKeys, urgentSet, frontKeys, frontSet };
}

export function promoteKeyOrderInMap(
  current: Map<string, FilterEvaluationTarget>,
  orderedKeys: readonly string[],
): Map<string, FilterEvaluationTarget> {
  if (current.size <= 1 || orderedKeys.length === 0) return current;
  const promoted = orderedKeys.map((k) => current.get(k)).filter((t): t is FilterEvaluationTarget => Boolean(t));
  return prependTargetsToMap(current, promoted);
}

export function buildAddonRevMap(addons?: readonly AddonSummary[]): Map<string, string> {
  const map = new Map<string, string>();
  if (addons) for (const addon of addons) map.set(addonFilterKey(addon.id), buildAddonRevisionHint(addon));
  return map;
}

export function findStaleAddonKeys(prevRevs: ReadonlyMap<string, string>, nextRevs: ReadonlyMap<string, string>): Set<string> {
  const staleKeys = new Set<string>();
  for (const [key, prevRev] of prevRevs) if (nextRevs.get(key) !== prevRev) staleKeys.add(key);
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
  const samePolicy = prev.policySig === policySignature && prev.cacheGeneration === cacheGeneration;
  const nextMap = { ...(samePolicy ? prev.map : {}) };
  const nextRevs = { ...(samePolicy ? prev.revisions : {}) };
  let changed = !samePolicy;

  if (snapshot) {
    for (const key of new Set([...Object.keys(nextMap), ...Object.keys(nextRevs)])) {
      if (!key.startsWith('addon:')) continue;
      const currentRev = currentRevByKey.get(key);
      const mapInvalid = nextMap[key] && nextMap[key].revisionHint !== currentRev;
      const revInvalid = nextRevs[key] !== undefined && (currentRev === undefined || nextRevs[key] !== currentRev);
      if (mapInvalid || revInvalid) {
        delete nextMap[key];
        delete nextRevs[key];
        changed = true;
      }
    }
  }

  const cached = snapshotCacheGeneration === cacheGeneration ? (snapshot?.cachedFilterVerdicts ?? []) : [];
  for (const v of cached) {
    if (v.targetKey.startsWith('sandbox:') || v.complete === false || v.revisionHint == null) continue;
    if (v.revisionHint !== currentRevByKey.get(v.targetKey)) continue;
    if (!nextMap[v.targetKey] || nextMap[v.targetKey].complete === false) { nextMap[v.targetKey] = v; changed = true; }
    if (nextRevs[v.targetKey] !== v.revisionHint) { nextRevs[v.targetKey] = v.revisionHint; changed = true; }
  }

  return changed ? { policySig: policySignature, cacheGeneration, map: nextMap, revisions: nextRevs } : prev;
}

export function applyAcceptedVerdicts(
  incoming: readonly FilterItemVerdict[],
  verdictsMap: Record<string, FilterItemVerdict>,
  revisionsMap: Record<string, string>,
  isEligible: (targetKey: string, revision?: string) => boolean,
): FilterItemVerdict[] {
  const accepted: FilterItemVerdict[] = [];
  for (const verdict of incoming) {
    if (verdict.targetKey.startsWith('sandbox:') || !isEligible(verdict.targetKey, verdict.revisionHint) || (verdict.complete === false && !verdict.flagged)) {
      continue;
    }
    const existing = verdictsMap[verdict.targetKey];
    const complete = verdict.complete !== false;
    if (existing && existing.revisionHint === verdict.revisionHint) {
      const existingComplete = existing.complete !== false;
      if (existingComplete && !complete) continue;
      if (existingComplete === complete && Date.parse(existing.evaluatedAt) > Date.parse(verdict.evaluatedAt)) continue;
      if (isSameVerdict(existing, verdict) && (!complete || verdict.revisionHint == null || revisionsMap[verdict.targetKey] === verdict.revisionHint)) continue;
    }
    verdictsMap[verdict.targetKey] = verdict;
    accepted.push(verdict);
    if (complete && verdict.revisionHint != null) revisionsMap[verdict.targetKey] = verdict.revisionHint;
    else delete revisionsMap[verdict.targetKey];
  }
  return accepted;
}
