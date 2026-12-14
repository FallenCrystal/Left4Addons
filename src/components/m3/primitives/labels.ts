import { useSyncExternalStore } from 'react';

export type PrimitiveLabelKey =
  | 'common.close'
  | 'common.dismiss'
  | 'common.remove'
  | 'common.cancel'
  | 'common.previous'
  | 'common.next'
  | 'organize.contextMenuLabel'
  | 'settings.unsavedChanges';

const FALLBACK_LABELS: Record<PrimitiveLabelKey, string> = {
  'common.close': '关闭',
  'common.dismiss': '忽略',
  'common.remove': '移除',
  'common.cancel': '取消',
  'common.previous': '上一页',
  'common.next': '下一页',
  'organize.contextMenuLabel': '操作菜单',
  'settings.unsavedChanges': '有未保存更改',
};

type LabelResolver = (key: PrimitiveLabelKey) => string;
type SubscribeFn = (listener: () => void) => () => void;

let customResolver: LabelResolver | null = null;
let currentRevision = 0;
const bridgeListeners = new Set<() => void>();

export function registerPrimitiveLabelResolver(
  resolver: LabelResolver,
  subscribe: SubscribeFn,
): () => void {
  customResolver = resolver;
  currentRevision += 1;
  bridgeListeners.forEach((l) => l());
  const unsub = subscribe(() => {
    currentRevision += 1;
    bridgeListeners.forEach((l) => l());
  });
  return () => {
    unsub();
    if (customResolver === resolver) {
      customResolver = null;
      currentRevision += 1;
      bridgeListeners.forEach((l) => l());
    }
  };
}

function subscribePrimitiveLabels(listener: () => void): () => void {
  bridgeListeners.add(listener);
  return () => {
    bridgeListeners.delete(listener);
  };
}

export function usePrimitiveLabel(key: PrimitiveLabelKey, override?: string): string {
  useSyncExternalStore(
    subscribePrimitiveLabels,
    () => currentRevision,
    () => 0,
  );
  if (override !== undefined) return override;
  if (customResolver) {
    const resolved = customResolver(key);
    if (resolved && resolved !== key) return resolved;
  }
  return FALLBACK_LABELS[key];
}
