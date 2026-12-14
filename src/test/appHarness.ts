import { cleanup } from '@testing-library/react';
import { afterEach, beforeEach, vi } from 'vitest';
import '../i18n';
import { setAppLanguage } from '../i18n';
import type {
  CoreEvent,
  DashboardSnapshot,
  FilterEvaluationTarget,
  FilterItemVerdict,
  GameInstanceStatus,
} from '../api/ipc';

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
    state: 'stopped',
    phase: 'unknown',
    pid: null,
    exePath: null,
    resolvedExePath: null,
    hookDllStaged: false,
    insecureMode: false,
    canAttachHook: false,
    hookAttached: false,
    hookProtocolVersion: null,
    currentMap: null,
    currentGameMode: null,
    svPureLevel: 0,
    serverVanillaMode: false,
    addonsRestrictedByServer: false,
    mountedVpkCount: 0,
    mountedAddonVpks: [],
    pendingMainMenuSync: false,
    lastError: null,
    ...overrides,
  };
}

export function createSafeVerdict(
  target: Pick<FilterEvaluationTarget, 'targetKey' | 'revisionHint'>,
  overrides: Partial<FilterItemVerdict> = {},
): FilterItemVerdict {
  return {
    targetKey: target.targetKey,
    revisionHint: target.revisionHint,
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
