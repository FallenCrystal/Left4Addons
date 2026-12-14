import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type { CoreEvent } from '../../shared/protocol.generated';

export type { CoreEvent };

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
