import { cleanup } from '@testing-library/react';
import { afterEach, beforeEach, vi } from 'vitest';
import '../i18n';
import { setAppLanguage } from '../i18n';
import type {
  CoreEvent,
  DashboardSnapshot,
  FilterEvaluationBatchResponse,
  FilterEvaluationTarget,
  FilterItemVerdict,
  GameInstanceStatus,
} from '../api/ipc';
import { createDefaultGameInstanceStatus } from '../api/ipc/gameDefaults';

export const invokeMock = vi.fn();
let eventHandler: ((ev: { payload: CoreEvent }) => void) | null = null;

export function getEventHandler(): ((ev: { payload: CoreEvent }) => void) | null {
  return eventHandler;
}

export function emitCoreEvent(payload: CoreEvent): void {
  eventHandler?.({ payload });
}

export const tauriCoreMock = {
  invoke: (...args: unknown[]) => invokeMock(...args),
  convertFileSrc: (path: string, protocol: string) => `${protocol}://localhost/${path}`,
};

export const tauriWindowMock = {
  getCurrentWindow: () => ({
    minimize: vi.fn(async () => {}),
    toggleMaximize: vi.fn(async () => {}),
    isMaximized: vi.fn(async () => false),
    close: vi.fn(async () => {}),
    startDragging: vi.fn(async () => {}),
    onResized: vi.fn(async () => () => {}),
  }),
};

export const tauriEventMock = {
  listen: vi.fn(async (_name: string, cb: (ev: { payload: CoreEvent }) => void) => {
    eventHandler = cb;
    return () => {
      eventHandler = null;
    };
  }),
};

export function setTauriMode(enabled: boolean): void {
  const win = window as unknown as Record<string, unknown>;
  if (enabled) {
    win.__TAURI_INTERNALS__ = {};
  } else {
    delete win.__TAURI_INTERNALS__;
  }
}

export function setupAppTestHooks(): void {
  beforeEach(async () => {
    setTauriMode(false);
    invokeMock.mockReset();
    eventHandler = null;
    const { previewEngine } = await import('../api/previewStore');
    previewEngine.reset();
    setAppLanguage('en');
  });

  afterEach(() => {
    vi.useRealTimers();
    setTauriMode(false);
    cleanup();
  });
}

export async function getPreviewSnapshot(): Promise<DashboardSnapshot> {
  const { previewEngine } = await import('../api/previewStore');
  return previewEngine.getDashboardSnapshot();
}

export function createGameStatus(
  overrides: Partial<GameInstanceStatus> = {},
): GameInstanceStatus {
  return {
    ...createDefaultGameInstanceStatus(),
    ...overrides,
  };
}

type VerdictTarget = string | Pick<FilterEvaluationTarget, 'targetKey' | 'revisionHint'>;

export function createSafeVerdict(
  target: VerdictTarget,
  overrides: Partial<FilterItemVerdict> = {},
): FilterItemVerdict {
  const targetKey = typeof target === 'string' ? target : target.targetKey;
  const revisionHint = typeof target === 'string' ? undefined : target.revisionHint;
  return {
    targetKey,
    revisionHint,
    flagged: false,
    decisionSource: 'model_safe',
    evaluatedScore: 0.05,
    probabilities: { prob: 0.05, goreProb: 0.02, nsfwProb: 0.03 },
    textSensitive: false,
    titleSensitive: false,
    descriptionSensitive: false,
    imageSensitive: false,
    evaluatedImageIndices: [],
    sensitiveImageIndices: [],
    complete: true,
    evaluatedAt: '2026-11-26T00:00:00Z',
    ...overrides,
  };
}

export function createFlaggedVerdict(
  target: VerdictTarget,
  overrides: Partial<FilterItemVerdict> = {},
): FilterItemVerdict {
  return createSafeVerdict(target, {
    flagged: true,
    decisionSource: 'model_direct_flag',
    evaluatedScore: 0.88,
    probabilities: { prob: 0.88, goreProb: 0.88, nsfwProb: 0.01 },
    textSensitive: true,
    titleSensitive: true,
    descriptionSensitive: true,
    imageSensitive: true,
    evaluatedImageIndices: [0],
    sensitiveImageIndices: [0],
    ...overrides,
  });
}

export function makeEvaluateBatchResponse(
  policySignature: string,
  targets: FilterEvaluationTarget[],
  buildVerdict: (target: FilterEvaluationTarget) => FilterItemVerdict = (t) => createSafeVerdict(t),
  cacheGeneration?: number,
): FilterEvaluationBatchResponse {
  return {
    policySignature,
    ...(cacheGeneration !== undefined ? { cacheGeneration } : {}),
    items: targets.map((t) => {
      const verdict = buildVerdict(t);
      return {
        targetKey: t.targetKey,
        status: 'completed' as const,
        complete: verdict.complete,
        verdict,
      };
    }),
  };
}
