import { act, cleanup, fireEvent, render, screen, within, type RenderResult } from '@testing-library/react';
import type { ReactElement } from 'react';
import { afterEach, beforeEach, vi } from 'vitest';
import '../i18n';
import { setAppLanguage } from '../i18n';
import type {
  CoreEvent,
  DashboardSnapshot,
  ExclusionDisplayLevel,
  FilterEvaluationBatchResponse,
  FilterEvaluationTarget,
  FilterExclusionRecord,
  FilterItemVerdict,
  GameInstanceStatus,
  LocalFilterStatus,
  TaskRecord,
  WorkshopItemRecord,
} from '../api/ipc';
import { createDefaultGameInstanceStatus } from '../api/ipc/gameDefaults';

export const TEST_ISO = '2026-11-26T00:00:00Z';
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
    return () => { eventHandler = null; };
  }),
};

export function setTauriMode(enabled: boolean): void {
  const win = window as unknown as Record<string, unknown>;
  if (enabled) win.__TAURI_INTERNALS__ = {};
  else delete win.__TAURI_INTERNALS__;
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

export async function setupTauriSnapshot(
  mutate?: (snapshot: DashboardSnapshot) => void,
): Promise<DashboardSnapshot> {
  setTauriMode(true);
  const { previewEngine } = await import('../api/previewStore');
  const snapshot = await previewEngine.getDashboardSnapshot();
  mutate?.(snapshot);
  return snapshot;
}

export type InvokeHandler =
  | ((args: Record<string, unknown>, cmd: string) => unknown)
  | Record<string, unknown>
  | readonly unknown[]
  | string
  | number
  | boolean
  | null
  | undefined;

export function mockInvokeMap(
  fallback: DashboardSnapshot | (() => DashboardSnapshot),
  handlers: Record<string, InvokeHandler> = {},
): void {
  invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    if (cmd in handlers) {
      const handler = handlers[cmd];
      return typeof handler === 'function'
        ? await (handler as (a: Record<string, unknown>, c: string) => unknown)(args ?? {}, cmd)
        : handler;
    }
    if (cmd === 'get_local_filter_status') {
      const { previewEngine } = await import('../api/previewStore');
      return previewEngine.getLocalFilterStatus();
    }
    if (cmd === 'get_game_instance_status') return createDefaultGameInstanceStatus();
    if (cmd === 'get_steam_capabilities') return { sdkAvailable: true };
    const snap = typeof fallback === 'function' ? fallback() : fallback;
    return structuredClone(snap);
  });
}

export function createGameStatus(overrides: Partial<GameInstanceStatus> = {}): GameInstanceStatus {
  return { ...createDefaultGameInstanceStatus(), ...overrides };
}

export function makeExclusion(
  addonId: string,
  displayLevel: ExclusionDisplayLevel,
  contentHash?: string,
  overrides: Partial<FilterExclusionRecord> = {},
): FilterExclusionRecord {
  return {
    addonId,
    displayLevel,
    bindFingerprint: true,
    boundFingerprint: contentHash,
    currentFingerprint: contentHash,
    fingerprintValid: true,
    createdAt: TEST_ISO,
    updatedAt: TEST_ISO,
    ...overrides,
  };
}

export function makeFilterStatus(overrides: Partial<LocalFilterStatus> = {}): LocalFilterStatus {
  return { configured: true, serviceState: 'stopped', cacheGeneration: 0, ...overrides };
}

export function makeWorkshopSearchItem(
  item: Pick<WorkshopItemRecord, 'workshopId' | 'title'> & Partial<WorkshopItemRecord>,
): WorkshopItemRecord {
  return {
    fileType: 'item',
    status: 'active',
    tags: [],
    dependencies: [],
    collectionChildren: [],
    source: 'catalog_server',
    fetchedAt: TEST_ISO,
    ...item,
  };
}

export function makeSearchResponse(items: WorkshopItemRecord[]) {
  return { items, total: items.length, page: 1, pageSize: 24, source: 'catalog_server' as const };
}

export function makeTask(overrides: Partial<TaskRecord> & Pick<TaskRecord, 'id' | 'targetId'>): TaskRecord {
  return {
    kind: 'download',
    status: 'completed',
    progressPercent: 100,
    createdAt: TEST_ISO,
    updatedAt: TEST_ISO,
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
    evaluatedAt: TEST_ISO,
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
      return { targetKey: t.targetKey, status: 'completed' as const, complete: verdict.complete, verdict };
    }),
  };
}

export async function renderAndWait(
  ui: ReactElement,
  readyText: string | RegExp = 'Chernobyl: Chapter One',
): Promise<RenderResult> {
  const res = render(ui);
  await screen.findByText(readyText);
  return res;
}

export async function openSettingsSection(sectionName: string | RegExp): Promise<void> {
  fireEvent.click(await screen.findByRole('button', { name: 'Settings' }));
  fireEvent.click(await screen.findByRole('button', { name: sectionName }));
}

export async function openOrganize(itemName?: string | RegExp) {
  fireEvent.click(await screen.findByRole('button', { name: 'Organize' }));
  const treeNav = within(await screen.findByRole('navigation', { name: 'Folder tree navigation' }));
  const contentEl = document.querySelector('.l4a-organize-content') as HTMLElement;
  const content = within(contentEl);
  if (itemName) fireEvent.click(treeNav.getByRole('button', { name: itemName }));
  return { treeNav, content, contentEl };
}

export async function searchWorkshop(query: string): Promise<void> {
  fireEvent.click(screen.getByRole('button', { name: 'Workshop' }));
  const input = await screen.findByPlaceholderText('Search Workshop, ID, or URL');
  fireEvent.change(input, { target: { value: query } });
  fireEvent.submit(input.closest('form')!);
}

export function selectOption(
  comboboxName: string | RegExp,
  optionName: string | RegExp,
  scope?: HTMLElement,
): void {
  const q = scope ? within(scope) : screen;
  fireEvent.click(q.getByRole('combobox', { name: comboboxName }));
  fireEvent.click(within(screen.getByRole('listbox', { name: comboboxName })).getByRole('option', { name: optionName }));
}

export function pressEscape(): void {
  fireEvent.keyDown(window, { key: 'Escape' });
}

export function emitAct(payload: CoreEvent): void {
  act(() => emitCoreEvent(payload));
}
