import type {
  AddonBatchReport,
  AddonDirType,
  RenamePreviewItem,
  RenameRuleConfig,
} from '../ipc';
import {
  normalizeRenameRules,
  previewFilenameByRules,
  sanitizeVpkFilename,
} from '../../utils/format';
import type { PreviewContext } from './context';

export function moveAddons(
  ctx: PreviewContext,
  addonIds: string[],
  targetDirType: AddonDirType,
): AddonBatchReport {
  return ctx.batchMap(
    addonIds,
    (id) => id,
    (addonId, addon) => {
      if (!addon) return ctx.notFoundItem(addonId);
      addon.primaryDir = targetDirType;
      return { addonId, status: 'applied' };
    },
  );
}

export function toggleAddons(
  ctx: PreviewContext,
  addonIds: string[],
  enabled: boolean,
  allowWorkshopDir = false,
): AddonBatchReport {
  return ctx.batchMap(
    addonIds,
    (id) => id,
    (addonId, addon) => {
      if (!addon) return ctx.notFoundItem(addonId);
      if (addon.primaryDir === 'workshop' && !allowWorkshopDir) {
        return {
          addonId,
          status: 'failed',
          error: { code: 'conflict', message: 'Workshop directory toggle blocked' },
        };
      }
      if (addon.enabled === enabled) return { addonId, status: 'unchanged' };
      addon.enabled = enabled;
      return { addonId, status: 'applied' };
    },
  );
}

export function previewRename(
  ctx: PreviewContext,
  rules: RenameRuleConfig,
  addonIds?: string[],
): RenamePreviewItem[] {
  const normalized = normalizeRenameRules(rules, ctx.state.hostOs);
  const idSet = addonIds && addonIds.length > 0 ? new Set(addonIds) : null;
  return ctx.state.addons
    .filter((a) => a.installState === 'installed' && a.currentFileName && (!idSet || idSet.has(a.id)))
    .map((a) => ({
      addonId: a.id,
      currentFileName: a.currentFileName!,
      targetFileName: previewFilenameByRules(
        normalized,
        {
          workshopId: a.workshopId,
          groupName: ctx.state.folders.find((f) => f.addonIds.includes(a.id))?.name,
          title: a.title,
        },
        { baseDir: ctx.state.config.loadingDir },
      ),
    }));
}

export function applyRenames(
  ctx: PreviewContext,
  renames: [string, string][],
): AddonBatchReport {
  return ctx.batchMap(
    renames,
    ([addonId]) => addonId,
    ([addonId, newName], addon) => {
      if (!addon) return ctx.notFoundItem(addonId);
      addon.currentFileName = sanitizeVpkFilename(newName, ctx.state.config.renameRules, {
        baseDir: ctx.state.config.loadingDir,
      });
      return { addonId, status: 'applied' };
    },
  );
}

export function deleteAddons(
  ctx: PreviewContext,
  addonIds: string[],
  deleteDiskFile: boolean,
  purgeKnownRecord: boolean,
): AddonBatchReport {
  const purgeIds = new Set<string>();
  const { items } = ctx.batchMap(
    addonIds,
    (id) => id,
    (addonId, addon) => {
      if (!addon) {
        return { addonId, status: 'unchanged' };
      }
      if (purgeKnownRecord && !deleteDiskFile && addon.installState === 'installed') {
        return {
          addonId,
          status: 'failed',
          error: { code: 'conflict', message: `Addon ${addonId} is still installed` },
        };
      }
      if (purgeKnownRecord) {
        purgeIds.add(addonId);
        return { addonId, status: 'applied' };
      }
      if (deleteDiskFile && addon.installState !== 'uninstalled_known') {
        addon.installState = 'uninstalled_known';
        addon.enabled = false;
        addon.primaryDir = undefined;
        addon.currentFileName = undefined;
        addon.currentPath = undefined;
        addon.hasDummyBypass = false;
        addon.updateAvailable = false;
        return { addonId, status: 'applied' };
      }
      return { addonId, status: 'unchanged' };
    },
    'none',
  );
  if (purgeIds.size > 0) {
    ctx.state.addons = ctx.state.addons.filter((a) => !purgeIds.has(a.id));
    for (const f of ctx.state.folders) {
      f.addonIds = f.addonIds.filter((id) => !purgeIds.has(id));
    }
    ctx.customLoadOrder = ctx.customLoadOrder.filter((id) => !purgeIds.has(id));
  }
  return ctx.makeBatchReport(items, 'if_applied');
}

export function safeDeleteObsoleteDependency(
  ctx: PreviewContext,
  workshopId: string,
  deleteDiskFile: boolean,
  purgeKnownRecord: boolean,
): AddonBatchReport {
  return deleteAddons(ctx, [`ws:${workshopId}`], deleteDiskFile, purgeKnownRecord);
}

export function openExternalUrl(_ctx: PreviewContext, url: string): void {
  if (typeof window !== 'undefined') {
    window.open(url, '_blank', 'noopener,noreferrer');
  }
}

export function openInFileManager(_ctx: PreviewContext, _path: string): void {}
