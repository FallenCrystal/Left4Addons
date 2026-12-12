import type { useTranslation } from 'react-i18next';
import * as ipc from '../../api/ipc';
import type { AddonBatchReport, CoreEvent, WorkshopDependency } from '../../api/ipc';
import { previewEngine } from '../../api/previewStore';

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

export function getClient(tauri: boolean): DesktopClient {
  if (tauri) {
    return ipc satisfies DesktopClient;
  }
  return new Proxy({} as DesktopClient, {
    get(_target, prop: string) {
      if (prop === 'subscribeCoreEvents') {
        return async (handler: (ev: CoreEvent) => void) => previewEngine.subscribe(handler);
      }
      const fn = Reflect.get(previewEngine, prop);
      return typeof fn === 'function' ? fn.bind(previewEngine) : fn;
    },
  });
}
