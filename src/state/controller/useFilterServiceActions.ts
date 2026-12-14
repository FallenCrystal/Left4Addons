import type { Dispatch, RefObject, SetStateAction } from 'react';
import { useCallback, useRef, useState } from 'react';
import type {
  AddonId,
  DashboardSnapshot,
  FilterEvaluationTarget,
  FilterItemVerdict,
  LocalFilterStatus,
  UpsertFilterExclusionRequest,
} from '../../api/ipc';
import { formatErrorMessage } from '../../shared/format';
import type { FilterEvaluationIssue } from './contentFilterQueue';
import type { DesktopClient, NotifyFn, TranslateFn } from './types';

export interface UseFilterServiceActionsParams {
  client: DesktopClient;
  tRef: RefObject<TranslateFn>;
  commitSnapshot: (seq: number, next: DashboardSnapshot) => boolean;
  nextSnapshotSeq: () => number;
  notify: NotifyFn;
  setBusy: Dispatch<SetStateAction<boolean>>;
  appendEvaluationLog: (issues: FilterEvaluationIssue[]) => void;
  retryFailedEvaluations: () => void;
  resetLocalVerdicts: (generation?: number) => void;
}

export function useFilterServiceActions({
  client,
  tRef,
  commitSnapshot,
  nextSnapshotSeq,
  notify,
  setBusy,
  appendEvaluationLog,
  retryFailedEvaluations,
  resetLocalVerdicts,
}: UseFilterServiceActionsParams) {
  const [localFilterStatus, setLocalFilterStatus] = useState<LocalFilterStatus | null>(null);
  const [filterStatusBusy, setFilterStatusBusy] = useState(false);
  const prevServiceStateRef = useRef<string | undefined>(undefined);

  const commitStatus = useCallback((status: LocalFilterStatus) => {
    prevServiceStateRef.current = status.serviceState;
    setLocalFilterStatus(status);
  }, []);

  const handleLocalFilterStatusChanged = useCallback(
    (status: LocalFilterStatus) => {
      const prev = prevServiceStateRef.current;
      commitStatus(status);
      if (status.serviceState === 'running' && prev !== 'running') {
        retryFailedEvaluations();
      }
    },
    [commitStatus, retryFailedEvaluations],
  );

  const runBusy = useCallback(
    async <T, F>(
      setFlag: Dispatch<SetStateAction<boolean>> | null,
      action: () => Promise<T>,
      fallback: F,
    ): Promise<T | F> => {
      setFlag?.(true);
      try {
        return await action();
      } catch (err) {
        notify(formatErrorMessage(err), { tone: 'error' });
        return fallback;
      } finally {
        setFlag?.(false);
      }
    },
    [notify],
  );

  const refreshLocalFilterStatus = useCallback(
    () =>
      runBusy(
        null,
        async () => {
          const status = await client.getLocalFilterStatus();
          commitStatus(status);
          return status;
        },
        null,
      ),
    [client, commitStatus, runBusy],
  );

  const testLocalFilterCommand = useCallback(
    (command: string, workingDir?: string | null) =>
      runBusy(
        setFilterStatusBusy,
        async () => {
          const status = await client.testLocalFilterCommand(command, workingDir);
          if (status.serviceState === 'running') commitStatus(status);
          const modelSummary =
            [status.modelName, status.modelVersion, status.visionProvider]
              .filter(Boolean)
              .join(' · ') || 'OK';
          notify(tRef.current('filter.toastPingSuccess', { model: modelSummary }));
          return status;
        },
        null,
      ),
    [client, commitStatus, notify, runBusy, tRef],
  );

  const startLocalFilterService = useCallback(
    () =>
      runBusy(
        setFilterStatusBusy,
        async () => {
          const status = await client.startLocalFilterService();
          commitStatus(status);
          retryFailedEvaluations();
          notify(tRef.current('filter.toastServiceStarted'));
          return status;
        },
        null,
      ),
    [client, commitStatus, notify, retryFailedEvaluations, runBusy, tRef],
  );

  const stopLocalFilterService = useCallback(
    () =>
      runBusy(
        setFilterStatusBusy,
        async () => {
          const status = await client.stopLocalFilterService();
          commitStatus(status);
          notify(tRef.current('filter.toastServiceStopped'));
          return status;
        },
        null,
      ),
    [client, commitStatus, notify, runBusy, tRef],
  );

  const clearFilterCache = useCallback(
    () =>
      runBusy(
        setBusy,
        async () => {
          const { count, cacheGeneration: generation } = await client.clearFilterCache();
          resetLocalVerdicts(generation);
          notify(tRef.current('filter.toastCacheCleared', { count }));
          return count;
        },
        null,
      ),
    [client, notify, resetLocalVerdicts, runBusy, setBusy, tRef],
  );

  const evaluateSandboxTarget = useCallback(
    async (target: FilterEvaluationTarget): Promise<FilterItemVerdict | null> => {
      try {
        const response = await client.evaluateFilterItems([{ ...target, bypassCache: true }]);
        const first = response.items[0];
        if (!first) return null;
        if (first.status === 'failed') {
          appendEvaluationLog([
            { targetKey: target.targetKey, status: 'failed', error: first.error },
          ]);
          notify(first.error, { tone: 'error' });
          return null;
        }
        if (first.complete === false || first.verdict.complete === false) {
          appendEvaluationLog([{ targetKey: target.targetKey, status: 'incomplete' }]);
          notify(tRef.current('filter.evalIncompleteDetail'), { tone: 'error' });
          return null;
        }
        return first.verdict;
      } catch (err) {
        const error = formatErrorMessage(err);
        appendEvaluationLog([{ targetKey: target.targetKey, status: 'failed', error }]);
        notify(error, { tone: 'error' });
        return null;
      }
    },
    [appendEvaluationLog, client, notify, tRef],
  );

  const runExclusionMutation = useCallback(
    (
      action: () => Promise<DashboardSnapshot>,
      toastKey: string,
      afterCommit?: () => void,
    ): Promise<boolean> =>
      runBusy(
        setBusy,
        async () => {
          const seq = nextSnapshotSeq();
          const next = await action();
          commitSnapshot(seq, next);
          afterCommit?.();
          notify(tRef.current(toastKey));
          return true;
        },
        false,
      ),
    [commitSnapshot, nextSnapshotSeq, notify, runBusy, setBusy, tRef],
  );

  const upsertFilterExclusion = useCallback(
    (request: UpsertFilterExclusionRequest) =>
      runExclusionMutation(
        () => client.upsertFilterExclusion(request),
        'filter.toastExclusionSaved',
      ),
    [client, runExclusionMutation],
  );

  const deleteFilterExclusion = useCallback(
    (addonId: AddonId) =>
      runExclusionMutation(
        () => client.deleteFilterExclusion(addonId),
        'filter.toastExclusionRemoved',
        retryFailedEvaluations,
      ),
    [client, retryFailedEvaluations, runExclusionMutation],
  );

  return {
    localFilterStatus,
    filterStatusBusy,
    handleLocalFilterStatusChanged,
    refreshLocalFilterStatus,
    testLocalFilterCommand,
    startLocalFilterService,
    stopLocalFilterService,
    clearFilterCache,
    evaluateSandboxTarget,
    upsertFilterExclusion,
    deleteFilterExclusion,
  };
}
