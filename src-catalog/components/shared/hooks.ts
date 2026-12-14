import { useCallback, useEffect, useState } from 'react';
import { formatErrorMessage, type SteamConnectionState, type WorkshopItemStatus } from '../../api';

export type NotifyFn = (msg: string, tone?: 'default' | 'error') => void;
export type PillTone = 'primary' | 'secondary' | 'tertiary' | 'error' | 'surface';

export function connectionTone(state: SteamConnectionState): PillTone {
  return state === 'connected' ? 'primary' : state === 'error' ? 'error' : 'tertiary';
}

export function itemStatusTone(status: WorkshopItemStatus): PillTone {
  return status === 'active' ? 'primary' : status === 'removed' ? 'error' : 'tertiary';
}

export function useBusyAction(onNotify: NotifyFn) {
  const [busy, setBusy] = useState(false);

  const run = useCallback(
    async <T,>(
      action: () => Promise<T>,
      successMessage?: string | ((result: T) => string),
    ): Promise<T | undefined> => {
      setBusy(true);
      try {
        const result = await action();
        if (successMessage) {
          onNotify(typeof successMessage === 'function' ? successMessage(result) : successMessage);
        }
        return result;
      } catch (err) {
        onNotify(formatErrorMessage(err), 'error');
        return undefined;
      } finally {
        setBusy(false);
      }
    },
    [onNotify],
  );

  return { busy, run };
}

export function useReloadableQuery<T>(fetcher: () => Promise<T>, onNotify: NotifyFn) {
  const [data, setData] = useState<T | null>(null);
  const [loading, setLoading] = useState(true);
  const [tick, setTick] = useState(0);

  const reload = useCallback(() => {
    setLoading(true);
    setTick((n) => n + 1);
  }, []);

  useEffect(() => {
    let cancelled = false;
    void fetcher()
      .then((res) => {
        if (!cancelled) setData(res);
      })
      .catch((err) => {
        if (!cancelled) onNotify(formatErrorMessage(err), 'error');
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [fetcher, onNotify, tick]);

  return { data, loading, reload };
}
