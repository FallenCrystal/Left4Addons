import { cmd } from './core';
import type {
  AddonBatchReport,
  AddonDirType,
  RenamePreviewItem,
  RenameRuleConfig,
} from '../../shared/protocol.generated';

export type {
  AddonBatchReport,
  AddonDirType,
  AddonNamePreference,
  AddonOperationOutcome,
  AddonOperationResult,
  AddonSummary,
  InstallState,
  InvalidCharReplace,
  MapEntry,
  RenamePreviewItem,
  RenameRuleConfig,
} from '../../shared/protocol.generated';

export const L4D2_MAX_ADDON_PATH_BYTES = 127;
export const MIN_MAX_FILENAME_LENGTH = 10;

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
