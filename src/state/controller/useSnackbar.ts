import { useCallback, useEffect, useRef, useState } from 'react';
import type { NotifyOptions, SnackbarItem } from './types';

export function useSnackbar() {
  const [snackbar, setSnackbar] = useState<SnackbarItem | null>(null);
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

  const notify = useCallback((message: string, options?: NotifyOptions): number => {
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
    }, 4500);
    return id;
  }, []);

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
