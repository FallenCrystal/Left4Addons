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

  const handleLocalFilterStatusChanged = useCallback(
    (status: LocalFilterStatus) => {
      const prev = prevServiceStateRef.current;
      prevServiceStateRef.current = status.serviceState;
      setLocalFilterStatus(status);
      if (status.serviceState === 'running' && prev !== 'running') {
        retryFailedEvaluations();
      }
    },
    [retryFailedEvaluations],
  );

  const refreshLocalFilterStatus = useCallback(async () => {
    try {
      const status = await client.getLocalFilterStatus();
      prevServiceStateRef.current = status.serviceState;
      setLocalFilterStatus(status);
      return status;
    } catch (err) {
      notify(err instanceof Error ? err.message : String(err), { tone: 'error' });
      return null;
    }
  }, [client, notify]);

  const testLocalFilterCommand = useCallback(
    async (command: string, workingDir?: string | null) => {
      setFilterStatusBusy(true);
      try {
        const status = await client.testLocalFilterCommand(command, workingDir);
        if (status.serviceState === 'running') {
          prevServiceStateRef.current = status.serviceState;
          setLocalFilterStatus(status);
        }
        const modelSummary =
          [status.modelName, status.modelVersion, status.visionProvider]
            .filter(Boolean)
            .join(' · ') || 'OK';
        notify(tRef.current('filter.toastPingSuccess', { model: modelSummary }));
        return status;
      } catch (err) {
        notify(err instanceof Error ? err.message : String(err), { tone: 'error' });
        return null;
      } finally {
        setFilterStatusBusy(false);
      }
    },
    [client, notify, tRef],
  );

  const startLocalFilterService = useCallback(async () => {
    setFilterStatusBusy(true);
    try {
      const status = await client.startLocalFilterService();
      prevServiceStateRef.current = status.serviceState;
      setLocalFilterStatus(status);
      retryFailedEvaluations();
      notify(tRef.current('filter.toastServiceStarted'));
      return status;
    } catch (err) {
      notify(err instanceof Error ? err.message : String(err), { tone: 'error' });
      return null;
    } finally {
      setFilterStatusBusy(false);
    }
  }, [client, notify, retryFailedEvaluations, tRef]);

  const stopLocalFilterService = useCallback(async () => {
    setFilterStatusBusy(true);
    try {
      const status = await client.stopLocalFilterService();
      prevServiceStateRef.current = status.serviceState;
      setLocalFilterStatus(status);
      notify(tRef.current('filter.toastServiceStopped'));
      return status;
    } catch (err) {
      notify(err instanceof Error ? err.message : String(err), { tone: 'error' });
      return null;
    } finally {
      setFilterStatusBusy(false);
    }
  }, [client, notify, tRef]);

  const clearFilterCache = useCallback(async () => {
    setBusy(true);
    try {
      const { count, cacheGeneration: generation } = await client.clearFilterCache();
      resetLocalVerdicts(generation);
      notify(tRef.current('filter.toastCacheCleared', { count }));
      return count;
    } catch (err) {
      notify(err instanceof Error ? err.message : String(err), { tone: 'error' });
      return null;
    } finally {
      setBusy(false);
    }
  }, [client, notify, resetLocalVerdicts, setBusy, tRef]);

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
        const error = err instanceof Error ? err.message : String(err);
        appendEvaluationLog([{ targetKey: target.targetKey, status: 'failed', error }]);
        notify(error, { tone: 'error' });
        return null;
      }
    },
    [appendEvaluationLog, client, notify, tRef],
  );

  const upsertFilterExclusion = useCallback(
    async (request: UpsertFilterExclusionRequest): Promise<boolean> => {
      setBusy(true);
      const seq = nextSnapshotSeq();
      try {
        const next = await client.upsertFilterExclusion(request);
        commitSnapshot(seq, next);
        notify(tRef.current('filter.toastExclusionSaved'));
        return true;
      } catch (err) {
        notify(err instanceof Error ? err.message : String(err), { tone: 'error' });
        return false;
      } finally {
        setBusy(false);
      }
    },
    [client, commitSnapshot, nextSnapshotSeq, notify, setBusy, tRef],
  );

  const deleteFilterExclusion = useCallback(
    async (addonId: AddonId): Promise<boolean> => {
      setBusy(true);
      const seq = nextSnapshotSeq();
      try {
        const next = await client.deleteFilterExclusion(addonId);
        commitSnapshot(seq, next);
        retryFailedEvaluations();
        notify(tRef.current('filter.toastExclusionRemoved'));
        return true;
      } catch (err) {
        notify(err instanceof Error ? err.message : String(err), { tone: 'error' });
        return false;
      } finally {
        setBusy(false);
      }
    },
    [client, commitSnapshot, nextSnapshotSeq, notify, retryFailedEvaluations, setBusy, tRef],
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
