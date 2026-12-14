import { useCallback, useEffect, useRef, useState } from 'react';

export interface CopyFeedbackOptions {
  key?: string;
  successMessage?: string;
  errorMessage?: string;
}

export interface CopyDefaults {
  successMessage?: string;
  errorMessage?: string;
  resetMs?: number;
}

export function useCopyToClipboard(
  onNotify: (msg: string, tone?: 'default' | 'error') => void,
  defaults?: CopyDefaults,
) {
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const timerRef = useRef<number | null>(null);

  useEffect(
    () => () => {
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
      }
    },
    [],
  );

  const defaultSuccess = defaults?.successMessage ?? '已复制';
  const defaultError = defaults?.errorMessage ?? '复制失败';
  const resetMs = defaults?.resetMs ?? 1800;

  const copyText = useCallback(
    async (text: string, options?: CopyFeedbackOptions): Promise<boolean> => {
      if (!navigator.clipboard?.writeText) {
        onNotify(options?.errorMessage ?? defaultError, 'error');
        return false;
      }
      try {
        await navigator.clipboard.writeText(text);
        if (options?.key) {
          const targetKey = options.key;
          setCopiedKey(targetKey);
          if (timerRef.current !== null) {
            window.clearTimeout(timerRef.current);
          }
          timerRef.current = window.setTimeout(() => {
            setCopiedKey((curr) => (curr === targetKey ? null : curr));
            timerRef.current = null;
          }, resetMs);
        }
        onNotify(options?.successMessage ?? defaultSuccess);
        return true;
      } catch {
        onNotify(options?.errorMessage ?? defaultError, 'error');
        return false;
      }
    },
    [defaultError, defaultSuccess, onNotify, resetMs],
  );

  return { copiedKey, copyText };
}
