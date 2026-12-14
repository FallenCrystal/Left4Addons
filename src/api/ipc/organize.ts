import type { AddonBatchReport, AddonSummary, MapEntry } from './addons';
import { cmd, cmd0, type AddonId } from './core';

export type BundleKind = 'dependency_graph' | 'campaign_parts' | 'manual';

export interface BundleRecord {
  id: string;
  name: string;
  kind: BundleKind;
  locked: boolean;
  memberAddonIds: string[];
  maps: MapEntry[];
  coverImage?: string;
}

export interface TrackedCollectionRecord {
  collectionId: string;
  title: string;
  description?: string;
  autoSync: boolean;
  memberWorkshopIds: string[];
  removedUpstreamIds: string[];
  lastSyncedAt?: string;
}

export type FolderMode = 'normal' | 'single' | 'single_random' | 'lockstep';
export type FolderDeletePolicy = 'promote_children' | 'ungroup_subtree';

export interface AddonFolder {
  id: string;
  parentId?: string | null;
  name: string;
  mode: FolderMode;
  color?: string;
  note: string;
  sortOrder: number;
  addonIds: string[];
}

export interface SaveFolderRequest {
  id?: string | null;
  parentId?: string | null;
  name: string;
  mode: FolderMode;
  color?: string | null;
  note: string;
  sortOrder?: number | null;
}

export interface FolderToggleReport {
  folderId: string;
  enabledCount: number;
  disabledCount: number;
  selectedAddonIds: string[];
  skippedWorkshopOnly: string[];
  batch: AddonBatchReport;
}

export interface LoadoutProfile {
  id: string;
  name: string;
  description: string;
  enabledAddonIds: string[];
}

export interface ProfileApplyReport {
  profileId: string;
  enabledCount: number;
  disabledCount: number;
  skippedWorkshopOnly: string[];
  missingAddons: string[];
  batch: AddonBatchReport;
}

export interface LoadPriorityState {
  customOrderActive: boolean;
  orderedAddonIds: AddonId[];
  addonlistFound: boolean;
  addonlistOutOfSync: boolean;
  addonlistDisabledAddonIds: AddonId[];
}

export interface LoadPriorityApplyReport {
  orderedCount: number;
  addonlistSynced: boolean;
  appliedLive: boolean;
  requiresRestart: boolean;
  warnings: string[];
}

export const rebuildBundles = cmd0<BundleRecord[]>('rebuild_bundles');

export const createManualBundle = cmd<[name: string, memberAddonIds: string[]], BundleRecord>(
  'create_manual_bundle',
  (name, memberAddonIds) => ({ name, memberAddonIds }),
);

export const deleteBundle = cmd<[bundleId: string], void>('delete_bundle', (bundleId) => ({
  bundleId,
}));

export const setBundleLocked = cmd<[bundleId: string, locked: boolean], void>(
  'set_bundle_locked',
  (bundleId, locked) => ({ bundleId, locked }),
);

export const trackCollection = cmd<
  [collectionId: string, autoSync: boolean],
  TrackedCollectionRecord
>('track_collection', (collectionId, autoSync) => ({ collectionId, autoSync }));

export const untrackCollection = cmd<[collectionId: string], void>(
  'untrack_collection',
  (collectionId) => ({ collectionId }),
);

export const saveFolder = cmd<[request: SaveFolderRequest], AddonFolder>(
  'save_folder',
  (request) => ({ request }),
);

export const moveFolder = cmd<
  [folderId: string, parentId?: string | null, sortOrder?: number | null],
  AddonFolder
>('move_folder', (folderId, parentId, sortOrder) => ({
  folderId,
  parentId: parentId ?? null,
  sortOrder: sortOrder ?? null,
}));

export const deleteFolder = cmd<[folderId: string, policy?: FolderDeletePolicy], void>(
  'delete_folder',
  (folderId, policy = 'promote_children') => ({ folderId, policy }),
);

export const moveAddonsToFolder = cmd<[addonIds: string[], folderId?: string | null], void>(
  'move_addons_to_folder',
  (addonIds, folderId) => ({ addonIds, folderId: folderId ?? null }),
);

export const setFolderAddons = cmd<[folderId: string, addonIds: string[]], AddonFolder>(
  'set_folder_addons',
  (folderId, addonIds) => ({ folderId, addonIds }),
);

export const toggleFolder = cmd<[folderId: string, enabled: boolean], FolderToggleReport>(
  'toggle_folder',
  (folderId, enabled) => ({ folderId, enabled }),
);

export const toggleAddonsInFolder = cmd<
  [folderId: string, addonIds: string[], enabled: boolean],
  FolderToggleReport
>('toggle_addons_in_folder', (folderId, addonIds, enabled) => ({
  folderId,
  addonIds,
  enabled,
}));

export const rollRandomFolder = cmd<[folderId: string], FolderToggleReport>(
  'roll_random_folder',
  (folderId) => ({ folderId }),
);

export const importCollectionToFolder = cmd<
  [collectionId: string, parentId?: string | null],
  AddonFolder
>('import_collection_to_folder', (collectionId, parentId) => ({
  collectionId,
  parentId: parentId ?? null,
}));

export const saveProfile = cmd<[profile: LoadoutProfile], LoadoutProfile>(
  'save_profile',
  (profile) => ({ profile }),
);

export const deleteProfile = cmd<[profileId: string], void>('delete_profile', (profileId) => ({
  profileId,
}));

export const applyProfile = cmd<[profileId: string], ProfileApplyReport>(
  'apply_profile',
  (profileId) => ({ profileId }),
);

export const setAddonLoadOrder = cmd<[addonIds: string[]], LoadPriorityApplyReport>(
  'set_addon_load_order',
  (addonIds) => ({ addonIds }),
);

export const resetAddonLoadOrder = cmd0<LoadPriorityState>('reset_addon_load_order');

export const searchByMapCode = cmd<[query: string], AddonSummary[]>(
  'search_by_map_code',
  (query) => ({ query }),
);
