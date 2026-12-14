import type { RefObject } from 'react';
import { useCallback, useEffect, useRef, useState } from 'react';
import { dequal } from 'dequal';
import type { AppConfig, DashboardSnapshot } from '../../api/ipc';
import { computeFilterPolicySignature } from '../../utils/contentFilter';
import { formatErr } from './actionHelpers';
import type { DesktopClient, NotifyFn, TranslateFn } from './types';

export function samePolicy(a: AppConfig, b: AppConfig): boolean {
  if (dequal(a.filter, b.filter)) return true;
  return computeFilterPolicySignature(a.filter) === computeFilterPolicySignature(b.filter);
}

export interface UseSnapshotStoreParams {
  client: DesktopClient;
  isTauri: boolean;
  tRef: RefObject<TranslateFn>;
  notify: NotifyFn;
}

export function useSnapshotStore({ client, isTauri, tRef, notify }: UseSnapshotStoreParams) {
  const [snapshot, setSnapshot] = useState<DashboardSnapshot | null>(null);
  const [initError, setInitError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [scanning, setScanning] = useState(false);
  const [busy, setBusy] = useState(false);
  const [bootstrapNonce, setBootstrapNonce] = useState(0);

  const snapshotSeqRef = useRef(0);
  const lastCommittedSeqRef = useRef(0);
  const lastSavedConfigSeqRef = useRef(0);
  const refreshPromiseRef = useRef<Promise<boolean> | null>(null);
  const refreshQueuedRef = useRef(false);
  const snapshotRef = useRef<DashboardSnapshot | null>(null);

  const publishSnapshot = useCallback((next: DashboardSnapshot) => {
    snapshotRef.current = next;
    setSnapshot(next);
    setInitError(null);
  }, []);

  const nextSnapshotSeq = useCallback(() => {
    snapshotSeqRef.current += 1;
    return snapshotSeqRef.current;
  }, []);

  const commitSnapshot = useCallback(
    (seq: number, next: DashboardSnapshot): boolean => {
      if (seq < lastCommittedSeqRef.current) {
        return false;
      }
      lastCommittedSeqRef.current = seq;
      const current = snapshotRef.current;
      // A refresh started before a config save can still contain fresh addon data.
      const keepCurrentConfig = Boolean(current && seq < lastSavedConfigSeqRef.current);
      if (keepCurrentConfig && current) {
        const policyMatches = samePolicy(current.config, next.config);
        publishSnapshot({
          ...next,
          config: current.config,
          cachedFilterVerdicts: policyMatches
            ? next.cachedFilterVerdicts
            : current.cachedFilterVerdicts,
          filterPolicySignature: policyMatches
            ? (next.filterPolicySignature ?? current.filterPolicySignature)
            : current.filterPolicySignature,
        });
      } else {
        publishSnapshot(next);
      }
      return true;
    },
    [publishSnapshot],
  );

  const commitSavedConfig = useCallback(
    (config: AppConfig) => {
      const current = snapshotRef.current;
      if (!current) return;
      lastSavedConfigSeqRef.current = nextSnapshotSeq();
      const policyUnchanged = samePolicy(current.config, config);
      publishSnapshot({
        ...current,
        config,
        cachedFilterVerdicts: policyUnchanged ? current.cachedFilterVerdicts : [],
        filterPolicySignature: policyUnchanged
          ? current.filterPolicySignature
          : computeFilterPolicySignature(config.filter),
      });
    },
    [nextSnapshotSeq, publishSnapshot],
  );

  const refresh = useCallback(async (): Promise<boolean> => {
    if (refreshPromiseRef.current) {
      refreshQueuedRef.current = true;
      return refreshPromiseRef.current;
    }
    const run = (async () => {
      let ok = true;
      try {
        do {
          refreshQueuedRef.current = false;
          ok = true;
          const seq = nextSnapshotSeq();
          try {
            const next = await client.getDashboardSnapshot();
            commitSnapshot(seq, next);
          } catch (err) {
            ok = false;
            notify(formatErr(err, tRef.current), { tone: 'error' });
          }
        } while (refreshQueuedRef.current);
      } finally {
        refreshPromiseRef.current = null;
      }
      return ok;
    })();
    refreshPromiseRef.current = run;
    return run;
  }, [client, commitSnapshot, nextSnapshotSeq, notify, tRef]);

  const bootstrap = useCallback(() => {
    setLoading(true);
    setInitError(null);
    setBootstrapNonce((n) => n + 1);
  }, []);

  useEffect(() => {
    let active = true;
    const snapSeq = nextSnapshotSeq();

    void client
      .getDashboardSnapshot()
      .then(async (initial) => {
        if (!active) return;
        commitSnapshot(snapSeq, initial);
        setLoading(false);

        if (isTauri) {
          setScanning(true);
          const scanSeq = nextSnapshotSeq();
          try {
            const scanned = await client.scanWorkspace();
            if (active) commitSnapshot(scanSeq, scanned);
          } catch (err) {
            if (active) {
              notify(formatErr(err, tRef.current), { tone: 'error' });
            }
          } finally {
            if (active) setScanning(false);
          }
        }
      })
      .catch((err) => {
        if (!active) return;
        const msg = formatErr(err, tRef.current);
        setInitError(msg);
        setLoading(false);
        notify(msg, { tone: 'error' });
      });

    return () => {
      active = false;
    };
  }, [bootstrapNonce, client, commitSnapshot, isTauri, nextSnapshotSeq, notify, tRef]);

  return {
    snapshot,
    snapshotRef,
    initError,
    loading,
    scanning,
    setScanning,
    busy,
    setBusy,
    bootstrap,
    refresh,
    commitSnapshot,
    commitSavedConfig,
    nextSnapshotSeq,
  };
}
