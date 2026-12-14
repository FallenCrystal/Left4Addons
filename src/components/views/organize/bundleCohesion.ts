import type { AddonFolder, AddonSummary, BundleRecord } from '../../../api/ipc';
import { getInstalledBundleMembers } from '../library/helpers';

export interface CohesiveFolderLookup {
  addonToFolderId: Map<string, string>;
  cohesiveAddonFolder: Map<string, string>;
  bundleToFolderId: Map<string, string | null>;
}

export function expandBundleAddonIds(
  addonIds: readonly string[],
  bundles: readonly BundleRecord[],
): string[] {
  if (addonIds.length === 0 || bundles.length === 0) return [...addonIds];
  const bundleByMember = new Map<string, readonly string[]>();
  for (const b of bundles) {
    if (b.memberAddonIds.length >= 2) {
      for (const m of b.memberAddonIds) {
        if (!bundleByMember.has(m)) bundleByMember.set(m, b.memberAddonIds);
      }
    }
  }
  const out: string[] = [];
  const seen = new Set<string>();
  for (const id of addonIds) {
    const members = bundleByMember.get(id);
    if (members) {
      for (const m of members) {
        if (!seen.has(m)) {
          seen.add(m);
          out.push(m);
        }
      }
    } else if (!seen.has(id)) {
      seen.add(id);
      out.push(id);
    }
  }
  return out;
}

/**
 * Resolves a cohesive folder placement for a multi-part bundle so that
 * bundle siblings always stay together in the tree (tie-breaking on first member order).
 */
export function resolveBundleFolderId(
  bundle: BundleRecord,
  addonsById: ReadonlyMap<string, AddonSummary>,
  addonToFolderId: ReadonlyMap<string, string>,
): string | null {
  const installed = getInstalledBundleMembers(bundle, addonsById);
  const memberIds =
    installed.length > 0 ? installed.map((m) => m.id) : bundle.memberAddonIds;

  const counts = new Map<string, number>();
  let firstFolderId: string | null = null;
  for (const memberId of memberIds) {
    const fid = addonToFolderId.get(memberId);
    if (fid) {
      if (!firstFolderId) firstFolderId = fid;
      counts.set(fid, (counts.get(fid) ?? 0) + 1);
    }
  }
  if (counts.size === 0) return null;
  if (counts.size === 1) return firstFolderId;

  let bestId = firstFolderId;
  let bestCount = -1;
  for (const [fid, count] of counts.entries()) {
    if (count > bestCount) {
      bestCount = count;
      bestId = fid;
    }
  }
  return bestId;
}

export function buildCohesiveFolderLookup(
  folders: readonly AddonFolder[],
  bundles: readonly BundleRecord[],
  addonsById: ReadonlyMap<string, AddonSummary>,
): CohesiveFolderLookup {
  const addonToFolderId = new Map<string, string>();
  for (const f of folders) {
    for (const aid of f.addonIds) {
      if (!addonToFolderId.has(aid)) {
        addonToFolderId.set(aid, f.id);
      }
    }
  }
  const bundleToFolderId = new Map<string, string | null>();
  const cohesiveAddonFolder = new Map<string, string>(addonToFolderId);
  for (const b of bundles) {
    const resolvedFid = resolveBundleFolderId(b, addonsById, addonToFolderId);
    bundleToFolderId.set(b.id, resolvedFid);
    if (resolvedFid && b.memberAddonIds.length >= 2) {
      for (const mid of b.memberAddonIds) {
        if (!cohesiveAddonFolder.has(mid)) {
          cohesiveAddonFolder.set(mid, resolvedFid);
        }
      }
    }
  }
  return { addonToFolderId, cohesiveAddonFolder, bundleToFolderId };
}
