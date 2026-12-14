import {
  IpcError,
  type AddonBatchReport,
  type AddonSummary,
  type BundleRecord,
  type LoadoutProfile,
  type LoadPriorityApplyReport,
  type LoadPriorityState,
  type ProfileApplyReport,
  type TrackedCollectionRecord,
} from '../ipc';
import type { PreviewContext } from './context';
import { PREVIEW_CATALOG } from './fixtures';
import { alignBundleFolders } from './folderPlanner';

export function rebuildBundles(ctx: PreviewContext): BundleRecord[] {
  return structuredClone(ctx.state.bundles);
}

export function createManualBundle(
  ctx: PreviewContext,
  name: string,
  memberAddonIds: string[],
): BundleRecord {
  const bundle: BundleRecord = {
    id: `bundle-manual-${Date.now()}`,
    name,
    kind: 'manual',
    locked: true,
    memberAddonIds: [...memberAddonIds],
    maps: [],
  };
  ctx.state.bundles.push(bundle);
  alignBundleFolders(ctx);
  return ctx.commitValue(bundle);
}

export function deleteBundle(ctx: PreviewContext, bundleId: string): void {
  ctx.state.bundles = ctx.state.bundles.filter((b) => b.id !== bundleId);
  ctx.emitSnapshotUpdated();
}

export function setBundleLocked(ctx: PreviewContext, bundleId: string, locked: boolean): void {
  const bundle = ctx.state.bundles.find((b) => b.id === bundleId);
  if (bundle) bundle.locked = locked;
}

export function trackCollection(
  ctx: PreviewContext,
  collectionId: string,
  autoSync: boolean,
): TrackedCollectionRecord {
  const meta = PREVIEW_CATALOG.find((item) => item.workshopId === collectionId);
  const record: TrackedCollectionRecord = {
    collectionId,
    title: meta?.title ?? `Collection ${collectionId}`,
    description: meta?.description,
    autoSync,
    memberWorkshopIds: [...(meta?.collectionChildren ?? [])],
    removedUpstreamIds: [],
    lastSyncedAt: new Date().toISOString(),
  };
  const idx = ctx.state.collections.findIndex((c) => c.collectionId === collectionId);
  if (idx >= 0) ctx.state.collections[idx] = record;
  else ctx.state.collections.push(record);
  return structuredClone(record);
}

export function untrackCollection(ctx: PreviewContext, collectionId: string): void {
  ctx.state.collections = ctx.state.collections.filter((c) => c.collectionId !== collectionId);
}

export function saveProfile(ctx: PreviewContext, profile: LoadoutProfile): LoadoutProfile {
  const idx = ctx.state.profiles.findIndex((p) => p.id === profile.id);
  if (idx >= 0) ctx.state.profiles[idx] = structuredClone(profile);
  else ctx.state.profiles.push(structuredClone(profile));
  return ctx.commitValue(profile);
}

export function deleteProfile(ctx: PreviewContext, profileId: string): void {
  ctx.state.profiles = ctx.state.profiles.filter((p) => p.id !== profileId);
  ctx.emitSnapshotUpdated();
}

export function applyProfile(ctx: PreviewContext, profileId: string): ProfileApplyReport {
  const profile = ctx.state.profiles.find((p) => p.id === profileId);
  if (!profile) throw new IpcError('not_found', `预设不存在: ${profileId}`);
  const desired = new Set(profile.enabledAddonIds);
  const byId = ctx.addonMap();
  const missingAddons: string[] = [];
  const skippedWorkshopOnly: string[] = [];
  for (const aid of desired) {
    const found = byId.get(aid);
    if (!found || found.installState !== 'installed') {
      missingAddons.push(aid);
    }
  }
  let enabledCount = 0;
  let disabledCount = 0;
  const items: AddonBatchReport['items'] = [];
  for (const addon of ctx.state.addons) {
    if (addon.installState !== 'installed') continue;
    if (addon.primaryDir !== 'loading') {
      if (desired.has(addon.id) !== addon.enabled) {
        skippedWorkshopOnly.push(addon.id);
      }
      continue;
    }
    const shouldEnable = desired.has(addon.id);
    if (addon.enabled !== shouldEnable) {
      addon.enabled = shouldEnable;
      if (shouldEnable) enabledCount += 1;
      else disabledCount += 1;
      items.push({ addonId: addon.id, status: 'applied' });
    }
  }
  ctx.emitSnapshotUpdated();
  return {
    profileId,
    enabledCount,
    disabledCount,
    skippedWorkshopOnly,
    missingAddons,
    batch: { items },
  };
}

export function setAddonLoadOrder(
  ctx: PreviewContext,
  addonIds: string[],
): LoadPriorityApplyReport {
  const validIds = new Set(ctx.state.addons.map((a) => a.id));
  const deduped: string[] = [];
  const seen = new Set<string>();
  for (const id of addonIds) {
    if (validIds.has(id) && !seen.has(id)) {
      seen.add(id);
      deduped.push(id);
    }
  }
  ctx.customLoadOrder = deduped;
  ctx.state.loadPriority = ctx.buildLoadPriorityState();
  ctx.emitSnapshotUpdated();
  const hasEnabledReal = ctx.state.addons.some(
    (a) => a.installState === 'installed' && a.enabled && seen.has(a.id),
  );
  const runningUnhooked =
    ctx.gameStatus.state !== 'stopped' &&
    ctx.gameStatus.state !== 'hook_ready' &&
    ctx.gameStatus.state !== 'error';
  return {
    orderedCount: deduped.length,
    addonlistSynced: true,
    appliedLive: ctx.gameStatus.state === 'hook_ready',
    requiresRestart: runningUnhooked && deduped.length > 0 && hasEnabledReal,
    warnings: [],
  };
}

export function resetAddonLoadOrder(ctx: PreviewContext): LoadPriorityState {
  ctx.customLoadOrder = [];
  ctx.state.loadPriority = ctx.buildLoadPriorityState();
  return ctx.commitValue(ctx.state.loadPriority);
}

export function searchByMapCode(ctx: PreviewContext, query: string): AddonSummary[] {
  const needle = query.trim().toLowerCase();
  if (!needle) return [];
  return structuredClone(
    ctx.state.addons.filter((a) =>
      a.maps.some(
        (m) => m.code.toLowerCase().includes(needle) || m.name.toLowerCase().includes(needle),
      ),
    ),
  );
}
