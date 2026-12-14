import { cmd, cmd0 } from './core';
import type { AddonSummary } from './addons';

export type WorkshopItemStatus = 'active' | 'removed' | 'private_or_unavailable' | 'unknown';
export type WorkshopFileType = 'item' | 'collection';
export type MetadataSource =
  | 'catalog_server'
  | 'steam_kit'
  | 'steamworks_sdk'
  | 'steam_web_api'
  | 'local_vpk'
  | 'admin_override';

export interface TaskRecord {
  id: string;
  kind: 'download' | 'sync' | 'scan';
  status: 'queued' | 'running' | 'completed' | 'failed' | 'cancelled';
  targetId: string;
  targetTitle?: string;
  progressPercent: number;
  message?: string;
  error?: string;
  createdAt: string;
  updatedAt: string;
}

export interface WorkshopDependency {
  workshopId: string;
  title?: string;
  required: boolean;
}

export interface DependencyCheckResult {
  workshopId: string;
  dependencies: WorkshopDependency[];
  authoritative: boolean;
}

export interface WorkshopPreview {
  previewId?: string;
  url?: string;
  youtubeVideoId?: string;
  previewType: number;
}

export interface WorkshopItemRecord {
  workshopId: string;
  fileType: WorkshopFileType;
  status: WorkshopItemStatus;
  title: string;
  description?: string;
  creatorSteamId?: string;
  creatorName?: string;
  previewUrl?: string;
  previews?: WorkshopPreview[];
  fileUrl?: string;
  fileSize?: number;
  timeCreated?: number;
  timeUpdated?: number;
  tags: string[];
  dependencies: WorkshopDependency[];
  collectionChildren: string[];
  subscriptions?: number;
  favorites?: number;
  source: MetadataSource;
  fetchedAt: string;
}

export type SearchSource = 'steam' | 'catalog';

export interface SearchQuery {
  query?: string;
  tag?: string;
  status?: WorkshopItemStatus;
  sort?: string;
  page?: number;
  pageSize?: number;
  language?: string;
  searchTarget?: 'all' | 'title' | 'description';
  fileType?: WorkshopFileType;
  searchSource?: SearchSource;
}

export interface SearchResponse {
  items: WorkshopItemRecord[];
  total: number;
  page: number;
  pageSize: number;
  source: MetadataSource;
}

export interface UpdateAvailableItem {
  addonId: string;
  workshopId: string;
  title: string;
  localTimeUpdated?: number;
  remoteTimeUpdated: number;
  source: MetadataSource;
}

export interface RemovedUpstreamItem {
  addonId: string;
  workshopId: string;
  title: string;
  status: WorkshopItemStatus;
  localFilePreserved: boolean;
  detectedAt: string;
}

export interface DependencyDiff {
  parentWorkshopId: string;
  parentTitle: string;
  addedDependencies: string[];
  removedDependencies: string[];
}

export interface ObsoleteDependencyHint {
  dependencyWorkshopId: string;
  dependencyAddonId?: string;
  dependencyTitle?: string;
  removedFromParents: string[];
  remainingActiveParents: string[];
  canSafelyRemove: boolean;
}

export interface CollectionSyncDiff {
  collectionId: string;
  title: string;
  addedItems: string[];
  removedItems: string[];
}

export interface SyncReport {
  checkedItems: number;
  updatesAvailable: UpdateAvailableItem[];
  removedUpstream: RemovedUpstreamItem[];
  dependencyDiffs: DependencyDiff[];
  obsoleteDependencies: ObsoleteDependencyHint[];
  collectionDiffs: CollectionSyncDiff[];
  warnings: string[];
}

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
