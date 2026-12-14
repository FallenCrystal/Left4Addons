import { useCallback, useEffect, useRef, useState } from 'react';

export interface CopyFeedbackOptions {
  successMessage?: string;
  errorMessage?: string;
}

export function useCopyToClipboard(
  onNotify: (msg: string, tone?: 'default' | 'error') => void,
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

  const copyText = useCallback(
    async (
      key: string,
      text: string,
      label: string,
      options?: CopyFeedbackOptions,
    ) => {
      try {
        await navigator.clipboard.writeText(text);
        setCopiedKey(key);
        if (timerRef.current !== null) {
          window.clearTimeout(timerRef.current);
        }
        timerRef.current = window.setTimeout(() => {
          setCopiedKey((curr) => (curr === key ? null : curr));
          timerRef.current = null;
        }, 1800);
        onNotify(options?.successMessage ?? `已复制${label}`);
      } catch {
        onNotify(options?.errorMessage ?? `复制失败，请手动复制${label}`, 'error');
      }
    },
    [onNotify],
  );

  return { copiedKey, copyText };
}
