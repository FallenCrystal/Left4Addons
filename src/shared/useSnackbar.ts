import { useCallback, useEffect, useRef, useState } from 'react';
import type { SnackbarData } from '../components/m3/primitives/feedback';

export interface SnackbarNotifyOptions {
  tone?: 'default' | 'error';
  actionLabel?: string;
  onAction?: () => void;
}

export function useSnackbar(durationMs = 4500) {
  const [snackbar, setSnackbar] = useState<SnackbarData | null>(null);
  const snackTimerRef = useRef<number | null>(null);
  const snackIdRef = useRef(0);
  const latestSnackRef = useRef<{ id: number; message: string } | null>(null);

  useEffect(() => {
    return () => {
      if (snackTimerRef.current !== null) {
        window.clearTimeout(snackTimerRef.current);
      }
    };
  }, []);

  const notify = useCallback(
    (message: string, options?: SnackbarNotifyOptions): number => {
      if (snackTimerRef.current !== null) {
        window.clearTimeout(snackTimerRef.current);
      }
      snackIdRef.current += 1;
      const id = snackIdRef.current;
      latestSnackRef.current = { id, message };
      setSnackbar({
        id,
        message,
        tone: options?.tone ?? 'default',
        actionLabel: options?.actionLabel,
        onAction: options?.onAction,
      });
      snackTimerRef.current = window.setTimeout(() => {
        setSnackbar(null);
      }, durationMs);
      return id;
    },
    [durationMs],
  );

  const getLatestSnack = useCallback(() => latestSnackRef.current, []);

  const dismissSnackbar = useCallback(() => {
    if (snackTimerRef.current !== null) {
      window.clearTimeout(snackTimerRef.current);
    }
    setSnackbar(null);
  }, []);

  return {
    snackbar,
    notify,
    dismissSnackbar,
    getLatestSnack,
  };
}
