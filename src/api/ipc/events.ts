import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type { FilterItemVerdict, LocalFilterStatus } from './filter';
import type { GameInstanceStatus, HotplugSyncReport } from './game';
import type { WorkshopDependency } from './workshop';

export type CoreEvent =
  | { type: 'snapshot_updated'; externalChange: boolean }
  | {
      type: 'download_progress';
      taskId: string;
      workshopId: string;
      title?: string | null;
      downloaded: number;
      total?: number | null;
      percent: number;
      speedBps?: number | null;
    }
  | {
      type: 'missing_dependencies_detected';
      parentWorkshopId: string;
      parentTitle?: string | null;
      dependencies: WorkshopDependency[];
    }
  | { type: 'reconcile_issues_detected'; count: number }
  | { type: 'watch_error'; message: string }
  | {
      type: 'filter_verdicts_updated';
      verdicts: FilterItemVerdict[];
      policySignature?: string | null;
      cacheGeneration?: number;
    }
  | { type: 'local_filter_status_changed'; status: LocalFilterStatus }
  | { type: 'game_instance_status_changed'; status: GameInstanceStatus }
  | { type: 'addon_hotplug_applied'; report: HotplugSyncReport };

export async function subscribeCoreEvents(
  handler: (payload: CoreEvent) => void,
): Promise<UnlistenFn> {
  return listen<CoreEvent>('l4a-core-event', (event) => {
    const payload = event.payload;
    if (payload.type === 'download_progress') {
      handler({
        ...payload,
        title: payload.title ?? undefined,
        total: payload.total ?? undefined,
        speedBps: payload.speedBps ?? undefined,
      });
      return;
    }
    if (payload.type === 'missing_dependencies_detected') {
      handler({
        ...payload,
        parentTitle: payload.parentTitle ?? undefined,
        dependencies: Array.isArray(payload.dependencies)
          ? payload.dependencies.map((dep) => ({
              workshopId: dep.workshopId,
              title: dep.title ?? undefined,
              required: dep.required ?? true,
            }))
          : [],
      });
      return;
    }
    if (payload.type === 'filter_verdicts_updated') {
      handler({
        ...payload,
        policySignature: payload.policySignature ?? undefined,
      });
      return;
    }
    handler(payload);
  });
}
