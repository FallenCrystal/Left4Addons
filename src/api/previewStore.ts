import {
  IpcError,
  type AppConfig,
  type DashboardSnapshot,
  type SteamCapabilities,
} from './ipc';
import { isValidMaxFilenameLength, normalizeRenameRules } from '../utils/format';
import { PreviewContext, type EventHandler } from './preview/context';
import * as addons from './preview/addons';
import * as filter from './preview/filter';
import * as folders from './preview/folders';
import * as game from './preview/game';
import * as organize from './preview/organize';
import * as reconcile from './preview/reconcile';
import * as workshop from './preview/workshop';

type AnyFn = (...args: never[]) => unknown;
type CtxFn = (ctx: PreviewContext, ...args: never[]) => unknown;

type AsyncBoundSlice<T extends Record<string, CtxFn>> = {
  [K in keyof T]: T[K] extends (ctx: PreviewContext, ...args: infer A) => infer R
    ? (...args: A) => Promise<Awaited<R>>
    : never;
};

type AsyncPlainSlice<T extends Record<string, AnyFn>> = {
  [K in keyof T]: T[K] extends (...args: infer A) => infer R
    ? (...args: A) => Promise<Awaited<R>>
    : never;
};

function bindAsyncSlice<T extends Record<string, CtxFn>>(
  ctx: PreviewContext,
  slice: T,
): AsyncBoundSlice<T> {
  const out: Record<string, unknown> = {};
  for (const [key, fn] of Object.entries(slice)) {
    out[key] = async (...args: never[]) => fn(ctx, ...args);
  }
  return out as AsyncBoundSlice<T>;
}

function wrapAsyncSlice<T extends Record<string, AnyFn>>(slice: T): AsyncPlainSlice<T> {
  const out: Record<string, unknown> = {};
  for (const [key, fn] of Object.entries(slice)) {
    out[key] = async (...args: never[]) => fn(...args);
  }
  return out as AsyncPlainSlice<T>;
}

function createPreviewEngine() {
  const ctx = new PreviewContext();
  const { openExternalUrl, openInFileManager, ...ctxAddons } = addons;
  const {
    searchWorkshop,
    fetchWorkshopItem,
    checkWorkshopDependencies,
    cancelDownload,
    ...ctxWorkshop
  } = workshop;

  return {
    reset(): void {
      ctx.reset();
    },

    subscribe(handler: EventHandler): () => void {
      return ctx.subscribe(handler);
    },

    async getDashboardSnapshot(): Promise<DashboardSnapshot> {
      return ctx.getSnapshot();
    },

    async scanWorkspace(): Promise<DashboardSnapshot> {
      return ctx.commitSnapshotUpdate();
    },

    async saveConfig(config: AppConfig): Promise<AppConfig> {
      if (!isValidMaxFilenameLength(config.renameRules.maxFilenameLength)) {
        throw new IpcError('invalid_input', 'maxFilenameLength is too small');
      }
      const next = structuredClone(config);
      next.renameRules = normalizeRenameRules(next.renameRules, ctx.state.hostOs);
      ctx.state.config = next;
      return ctx.commitValue(ctx.state.config);
    },

    async detectGameAddonsPath(): Promise<string | null> {
      return '/SteamLibrary/steamapps/common/Left 4 Dead 2/left4dead2/addons';
    },

    async getSteamCapabilities(): Promise<SteamCapabilities> {
      return {
        bridgeAvailable: false,
        bridgeInitialized: false,
        lastError: 'Browser preview mode (desktop Tauri runtime not detected)',
      };
    },

    ...bindAsyncSlice(ctx, ctxAddons),
    ...bindAsyncSlice(ctx, ctxWorkshop),
    ...bindAsyncSlice(ctx, reconcile),
    ...bindAsyncSlice(ctx, folders),
    ...bindAsyncSlice(ctx, organize),
    ...bindAsyncSlice(ctx, filter),
    ...bindAsyncSlice(ctx, game),
    ...wrapAsyncSlice({
      openExternalUrl,
      openInFileManager,
      searchWorkshop,
      fetchWorkshopItem,
      checkWorkshopDependencies,
      cancelDownload,
    }),
  };
}

export type PreviewEngine = ReturnType<typeof createPreviewEngine>;

export const previewEngine = createPreviewEngine();
