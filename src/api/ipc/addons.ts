import { cmd, type DesktopError } from './core';
import type { WorkshopDependency, WorkshopItemStatus } from './workshop';

export type AddonDirType = 'loading' | 'workshop';
export type InstallState = 'installed' | 'uninstalled_known' | 'missing_file';
export type AddonNamePreference = 'workshop_title' | 'addon_title' | 'file_name';
export type InvalidCharReplace = 'space' | 'underscore' | 'empty';

export const L4D2_MAX_ADDON_PATH_BYTES = 127;
export const MIN_MAX_FILENAME_LENGTH = 10;

export interface MapEntry {
  code: string;
  name: string;
  imagePath?: string;
  imageHint?: string;
}

export interface AddonSummary {
  id: string;
  workshopId?: string;
  title: string;
  addonTitle?: string;
  workshopTitle?: string;
  author?: string;
  version?: string;
  installState: InstallState;
  primaryDir?: AddonDirType;
  enabled: boolean;
  currentFileName?: string;
  currentPath?: string;
  contentHash?: string;
  fileSize: number;
  filesCount: number;
  coverImage?: string;
  localCoverImage?: string;
  categories: string[];
  contentTags?: string[];
  maps: MapEntry[];
  dependencies?: WorkshopDependency[];
  hasDummyBypass: boolean;
  remoteStatus: WorkshopItemStatus;
  localTimeUpdated?: number;
  remoteTimeUpdated?: number;
  updateAvailable: boolean;
  addonInfo: Record<string, string>;
}

export interface RenameRuleConfig {
  enableWorkshopIdPrefix: boolean;
  enableGroupPrefix: boolean;
  convertFullwidthToHalfwidth: boolean;
  replaceDots: boolean;
  cleanNonAscii: boolean;
  invalidCharReplace: InvalidCharReplace;
  maxFilenameLength: number;
  enableRemoveDoubleSpaces: boolean;
  measureUtf8PathLimit: boolean;
}

export interface RenamePreviewItem {
  addonId: string;
  currentFileName: string;
  targetFileName: string;
  conflict?: string;
}

export type AddonOperationResult = { addonId: string } & (
  | { status: 'applied' | 'unchanged' | 'not_attempted' }
  | { status: 'failed'; error: DesktopError }
);

export interface AddonBatchReport {
  items: AddonOperationResult[];
  refreshError?: DesktopError;
}

export const moveAddons = cmd<
  [addonIds: string[], targetDirType: AddonDirType],
  AddonBatchReport
>('move_addons', (addonIds, targetDirType) => ({ addonIds, targetDirType }));

export const toggleAddons = cmd<
  [addonIds: string[], enabled: boolean, allowWorkshopDir?: boolean],
  AddonBatchReport
>('toggle_addons', (addonIds, enabled, allowWorkshopDir = false) => ({
  addonIds,
  enabled,
  allowWorkshopDir,
}));

export const previewRename = cmd<
  [rules: RenameRuleConfig, addonIds?: string[]],
  RenamePreviewItem[]
>('preview_rename', (rules, addonIds = []) => ({ rules, addonIds }));

export const applyRenames = cmd<
  [renames: [addonId: string, fileName: string][]],
  AddonBatchReport
>('apply_renames', (renames) => ({ renames }));

export const deleteAddons = cmd<
  [addonIds: string[], deleteDiskFile: boolean, purgeKnownRecord: boolean],
  AddonBatchReport
>('delete_addons', (addonIds, deleteDiskFile, purgeKnownRecord) => ({
  addonIds,
  deleteDiskFile,
  purgeKnownRecord,
}));

export const safeDeleteObsoleteDependency = cmd<
  [workshopId: string, deleteDiskFile: boolean, purgeKnownRecord: boolean],
  AddonBatchReport
>('safe_delete_obsolete_dependency', (workshopId, deleteDiskFile, purgeKnownRecord) => ({
  workshopId,
  deleteDiskFile,
  purgeKnownRecord,
}));

export const readCachedImage = cmd<[cacheKey: string], number[]>(
  'read_cached_image',
  (cacheKey) => ({ cacheKey }),
);
