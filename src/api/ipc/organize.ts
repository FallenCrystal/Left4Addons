import { cmd, cmd0, cmd1 } from './core';
import type {
  AddonFolder,
  AddonSummary,
  BundleRecord,
  FolderDeletePolicy,
  FolderToggleReport,
  LoadoutProfile,
  LoadPriorityApplyReport,
  LoadPriorityState,
  ProfileApplyReport,
  SaveFolderRequest,
  TrackedCollectionRecord,
} from '../../shared/protocol.generated';

export type {
  AddonFolder,
  BundleKind,
  BundleRecord,
  FolderDeletePolicy,
  FolderMode,
  FolderToggleReport,
  LoadoutProfile,
  LoadPriorityApplyReport,
  LoadPriorityState,
  ProfileApplyReport,
  SaveFolderRequest,
  TrackedCollectionRecord,
} from '../../shared/protocol.generated';

export const rebuildBundles = cmd0<BundleRecord[]>('rebuild_bundles');
export const createManualBundle = cmd<[name: string, memberAddonIds: string[]], BundleRecord>(
  'create_manual_bundle',
  (name, memberAddonIds) => ({ name, memberAddonIds }),
);
export const deleteBundle = cmd1<string, void>('delete_bundle', 'bundleId');
export const setBundleLocked = cmd<[bundleId: string, locked: boolean], void>(
  'set_bundle_locked',
  (bundleId, locked) => ({ bundleId, locked }),
);
export const trackCollection = cmd<
  [collectionId: string, autoSync: boolean],
  TrackedCollectionRecord
>('track_collection', (collectionId, autoSync) => ({ collectionId, autoSync }));
export const untrackCollection = cmd1<string, void>('untrack_collection', 'collectionId');
export const saveFolder = cmd1<SaveFolderRequest, AddonFolder>('save_folder', 'request');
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
export const rollRandomFolder = cmd1<string, FolderToggleReport>('roll_random_folder', 'folderId');
export const importCollectionToFolder = cmd<
  [collectionId: string, parentId?: string | null],
  AddonFolder
>('import_collection_to_folder', (collectionId, parentId) => ({
  collectionId,
  parentId: parentId ?? null,
}));
export const saveProfile = cmd1<LoadoutProfile, LoadoutProfile>('save_profile', 'profile');
export const deleteProfile = cmd1<string, void>('delete_profile', 'profileId');
export const applyProfile = cmd1<string, ProfileApplyReport>('apply_profile', 'profileId');
export const setAddonLoadOrder = cmd1<string[], LoadPriorityApplyReport>(
  'set_addon_load_order',
  'addonIds',
);
export const resetAddonLoadOrder = cmd0<LoadPriorityState>('reset_addon_load_order');
export const searchByMapCode = cmd1<string, AddonSummary[]>('search_by_map_code', 'query');
