import type { RefObject } from 'react';
import { useEffect, useLayoutEffect, useRef } from 'react';
import type {
  CoreEvent,
  FilterItemVerdict,
  GameInstanceStatus,
  HotplugSyncReport,
  LocalFilterStatus,
} from '../../api/ipc';
import { translateBackendMessage } from '../../utils/format';
import { formatErr } from './actionHelpers';
import type { DesktopClient, NotifyFn, TranslateFn } from './types';

export type DownloadProgressEvent = Extract<CoreEvent, { type: 'download_progress' }>;
export type MissingDepsDetectedEvent = Extract<
  CoreEvent,
  { type: 'missing_dependencies_detected' }
>;

export interface UseCoreEventSubscriptionParams {
  client: DesktopClient;
  tRef: RefObject<TranslateFn>;
  onOpenReconcileRef: RefObject<(() => void) | undefined>;
  notify: NotifyFn;
  refresh: () => Promise<boolean>;
  onDownloadProgress: (ev: DownloadProgressEvent) => void;
  onMissingDependenciesDetected: (ev: MissingDepsDetectedEvent) => void;
  onFilterVerdictsUpdated?: (
    verdicts: FilterItemVerdict[],
    policySignature?: string,
    cacheGeneration?: number,
  ) => void;
  onLocalFilterStatusChanged?: (status: LocalFilterStatus) => void;
  onGameInstanceStatusChanged?: (status: GameInstanceStatus) => void;
  onAddonHotplugApplied?: (report: HotplugSyncReport) => void;
  onCoreEventsSubscribed?: () => void;
}

export function useCoreEventSubscription({
  client,
  tRef,
  onOpenReconcileRef,
  notify,
  refresh,
  onDownloadProgress,
  onMissingDependenciesDetected,
  onFilterVerdictsUpdated,
  onLocalFilterStatusChanged,
  onGameInstanceStatusChanged,
  onAddonHotplugApplied,
  onCoreEventsSubscribed,
}: UseCoreEventSubscriptionParams) {
  const handlersRef = useRef({
    onDownloadProgress,
    onMissingDependenciesDetected,
    onFilterVerdictsUpdated,
    onLocalFilterStatusChanged,
    onGameInstanceStatusChanged,
    onAddonHotplugApplied,
    onCoreEventsSubscribed,
  });

  useLayoutEffect(() => {
    handlersRef.current = {
      onDownloadProgress,
      onMissingDependenciesDetected,
      onFilterVerdictsUpdated,
      onLocalFilterStatusChanged,
      onGameInstanceStatusChanged,
      onAddonHotplugApplied,
      onCoreEventsSubscribed,
    };
  }, [
    onAddonHotplugApplied,
    onCoreEventsSubscribed,
    onDownloadProgress,
    onFilterVerdictsUpdated,
    onGameInstanceStatusChanged,
    onLocalFilterStatusChanged,
    onMissingDependenciesDetected,
  ]);

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;

    void client
      .subscribeCoreEvents((ev) => {
        if (!active) return;
        const handlers = handlersRef.current;
        switch (ev.type) {
          case 'snapshot_updated':
            void refresh();
            break;
          case 'download_progress':
            handlers.onDownloadProgress(ev);
            break;
          case 'missing_dependencies_detected':
            handlers.onMissingDependenciesDetected(ev);
            break;
          case 'reconcile_issues_detected':
            notify(tRef.current('toast.reconcileDetected', { count: ev.count }), {
              actionLabel: tRef.current('common.view'),
              onAction: () => onOpenReconcileRef.current?.(),
            });
            break;
          case 'watch_error':
            notify(translateBackendMessage(ev.message, tRef.current), { tone: 'error' });
            break;
          case 'filter_verdicts_updated':
            handlers.onFilterVerdictsUpdated?.(
              ev.verdicts,
              ev.policySignature ?? undefined,
              ev.cacheGeneration,
            );
            break;
          case 'local_filter_status_changed':
            handlers.onLocalFilterStatusChanged?.(ev.status);
            break;
          case 'game_instance_status_changed':
            handlers.onGameInstanceStatusChanged?.(ev.status);
            break;
          case 'addon_hotplug_applied':
            handlers.onAddonHotplugApplied?.(ev.report);
            break;
        }
      })
      .then((fn) => {
        if (!active) {
          fn();
          return;
        }
        unlisten = fn;
        handlersRef.current.onCoreEventsSubscribed?.();
      })
      .catch((err) => {
        if (!active) return;
        notify(formatErr(err, tRef.current), { tone: 'error' });
      });

    return () => {
      active = false;
      unlisten?.();
    };
  }, [client, notify, onOpenReconcileRef, refresh, tRef]);
}
