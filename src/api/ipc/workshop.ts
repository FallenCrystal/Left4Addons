import { cmd, cmd0, cmd1 } from './core';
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
export const searchWorkshop = cmd1<SearchQuery, SearchResponse>('search_workshop', 'query');
export const fetchWorkshopItem = cmd1<string, WorkshopItemRecord>(
  'fetch_workshop_item',
  'workshopId',
);
export const checkWorkshopDependencies = cmd1<string, DependencyCheckResult>(
  'check_workshop_dependencies',
  'workshopId',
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
export const cancelDownload = cmd1<string, boolean>('cancel_download', 'workshopId');
export const clearTask = cmd1<string, boolean>('clear_task', 'taskId');
export const clearFinishedTasks = cmd0<number>('clear_finished_tasks');
