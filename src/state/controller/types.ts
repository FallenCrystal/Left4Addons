import type { useTranslation } from 'react-i18next';
import * as ipc from '../../api/ipc';
import type { AddonBatchReport, CoreEvent, WorkshopDependency } from '../../api/ipc';

export type TranslateFn = ReturnType<typeof useTranslation>['t'];

export interface LiveDownloadState {
  requestId: number;
  taskId: string;
  workshopId: string;
  title?: string;
  downloaded: number;
  total?: number;
  percent: number;
  speedBps: number;
  hasProgress: boolean;
  cancelling: boolean;
  updatedAt: number;
}

export interface MissingDependencyPrompt {
  parentWorkshopId: string;
  parentTitle?: string;
  dependencies: WorkshopDependency[];
  detectedAt: number;
}

export interface DownloadSpeedTracker {
  latestDownloaded: number;
  lastSampleBytes: number;
  lastSampleAt: number;
  lastEventAt: number;
  backendSpeed: boolean;
}

export interface SnackbarItem {
  id: number;
  message: string;
  tone?: 'default' | 'error';
  actionLabel?: string;
  onAction?: () => void;
}

export interface NotifyOptions {
  tone?: 'default' | 'error';
  actionLabel?: string;
  onAction?: () => void;
}

export type NotifyFn = (message: string, options?: NotifyOptions) => number | void;

export interface BatchDialogPayload {
  batch: AddonBatchReport;
  profileSummary?: {
    enabledCount: number;
    disabledCount: number;
    skippedWorkshopOnly: string[];
    missingAddons: string[];
  };
}

export type DesktopClient = Omit<
  typeof ipc,
  | 'LEFT4FILTERS_DOCS_URL'
  | 'DEFAULT_GAME_LAUNCH_ARGS'
  | 'createDefaultGameInstanceStatus'
  | 'formatServerRestrictionReason'
  | 'IpcError'
  | 'isTauriRuntime'
  | 'readCachedImage'
  | 'workshopCoverUrl'
>;

let previewStorePromise: Promise<typeof import('../../api/previewStore')> | null = null;

function loadPreviewEngine() {
  previewStorePromise ??= import('../../api/previewStore');
  return previewStorePromise.then((mod) => mod.previewEngine);
}

export function getClient(tauri: boolean): DesktopClient {
  if (tauri) {
    return ipc satisfies DesktopClient;
  }
  return new Proxy({} as DesktopClient, {
    get(_target, prop) {
      if (typeof prop !== 'string' || prop === 'then') {
        return undefined;
      }
      return (...args: unknown[]) =>
        loadPreviewEngine().then((previewEngine) => {
          if (prop === 'subscribeCoreEvents') {
            return previewEngine.subscribe(args[0] as (ev: CoreEvent) => void);
          }
          const fn = Reflect.get(previewEngine, prop);
          return typeof fn === 'function' ? fn.apply(previewEngine, args) : fn;
        });
    },
  });
}
