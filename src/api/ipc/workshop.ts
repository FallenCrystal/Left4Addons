import { cmd, cmd0 } from './core';
import type {
  AddonSummary,
  DependencyCheckResult,
  SearchQuery,
  SearchResponse,
  SyncReport,
  WorkshopItemRecord,
} from '../../shared/protocol.generated';

export type {
  CollectionSyncDiff,
  DependencyCheckResult,
  DependencyDiff,
  MetadataSource,
  ObsoleteDependencyHint,
  RemovedUpstreamItem,
  SearchQuery,
  SearchResponse,
  SearchSource,
  SyncReport,
  TaskKind,
  TaskRecord,
  TaskStatus,
  UpdateAvailableItem,
  WorkshopDependency,
  WorkshopFileType,
  WorkshopItemRecord,
  WorkshopItemStatus,
  WorkshopPreview,
} from '../../shared/protocol.generated';

export const syncWorkshop = cmd0<SyncReport>('sync_workshop');

export const searchWorkshop = cmd<[query: SearchQuery], SearchResponse>(
  'search_workshop',
  (query) => ({ query }),
);

export const fetchWorkshopItem = cmd<[workshopId: string], WorkshopItemRecord>(
  'fetch_workshop_item',
  (workshopId) => ({ workshopId }),
);

export const checkWorkshopDependencies = cmd<[workshopId: string], DependencyCheckResult>(
  'check_workshop_dependencies',
  (workshopId) => ({ workshopId }),
);

export const getSubscribedWorkshopIds = cmd0<string[]>('get_subscribed_workshop_ids');

export const downloadWorkshopItem = cmd<[workshopId: string, titleHint?: string], AddonSummary>(
  'download_workshop_item',
  (workshopId, titleHint) => ({ workshopId, titleHint }),
);

export const updateWorkshopItem = cmd<[workshopId: string, titleHint?: string], AddonSummary>(
  'update_workshop_item',
  (workshopId, titleHint) => ({ workshopId, titleHint }),
);

export const cancelDownload = cmd<[workshopId: string], boolean>(
  'cancel_download',
  (workshopId) => ({ workshopId }),
);

export const clearTask = cmd<[taskId: string], boolean>('clear_task', (taskId) => ({ taskId }));
export const clearFinishedTasks = cmd0<number>('clear_finished_tasks');
