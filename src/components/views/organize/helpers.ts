import { useEffect, useMemo } from 'react';
import type { useTranslation } from 'react-i18next';
import type { AddonSummary, BundleRecord, LoadoutProfile } from '../../../api/ipc';
import { useContentFilterContext } from '../../../state/ContentFilterContext';
import {
  addonFilterKey,
  formatRedactedAddonLabel,
  resolveAddonVerdict,
  type resolveBundleCoverPresentation,
} from '../../../utils/contentFilter';

export interface ProfileDiff {
  toEnable: AddonSummary[];
  toDisable: AddonSummary[];
  unchangedEnabled: AddonSummary[];
  missingIds: string[];
}

export interface MemberRowBadge {
  text: string;
  tone: 'primary' | 'secondary' | 'tertiary' | 'error' | 'surface';
}

export function computeProfileDiff(
  profile: LoadoutProfile,
  addonsById: Map<string, AddonSummary>,
  loadingAddons: AddonSummary[],
): ProfileDiff {
  const desired = new Set(profile.enabledAddonIds);
  const toEnable: AddonSummary[] = [];
  const toDisable: AddonSummary[] = [];
  const unchangedEnabled: AddonSummary[] = [];
  const missingIds: string[] = [];

  for (const id of desired) {
    const found = addonsById.get(id);
    if (!found || found.installState !== 'installed') {
      missingIds.push(id);
    }
  }
  for (const addon of loadingAddons) {
    const want = desired.has(addon.id);
    if (want && !addon.enabled) toEnable.push(addon);
    else if (!want && addon.enabled) toDisable.push(addon);
    else if (want && addon.enabled) unchangedEnabled.push(addon);
  }
  return { toEnable, toDisable, unchangedEnabled, missingIds };
}

export function resolveFilteredBundleTitle(
  bundle: BundleRecord,
  coverPres: ReturnType<typeof resolveBundleCoverPresentation> | null,
  visibleMembers: readonly AddonSummary[],
  allMembers: readonly AddonSummary[],
  t: ReturnType<typeof useTranslation>['t'],
): string {
  if (coverPres?.redactTitle || coverPres?.blurWholeCard) {
    const wid =
      visibleMembers.find((m) => m.workshopId)?.workshopId ??
      allMembers.find((m) => m.workshopId)?.workshopId;
    return formatRedactedAddonLabel(wid, t, coverPres.failureDisplay);
  }
  return bundle.name;
}

export function countVisibleBundleMaps(
  bundle: BundleRecord,
  visibleMembers: readonly AddonSummary[],
  allMembers: readonly AddonSummary[],
): number {
  if (visibleMembers.length === allMembers.length) return bundle.maps.length;
  const codes = new Set<string>();
  for (const m of visibleMembers) {
    for (const map of m.maps) codes.add(map.code);
  }
  return codes.size;
}

export function usePrioritizeFilterKeys(
  addons: readonly AddonSummary[],
  owner: string,
  options?: { limit?: number; urgent?: boolean },
): void {
  const filterCtx = useContentFilterContext();
  const { prioritizeFilterTargets } = filterCtx;
  const limit = options?.limit ?? 24;
  const urgent = options?.urgent ?? false;

  const sig = useMemo(() => {
    const keys: string[] = [];
    const seen = new Set<string>();
    for (const addon of addons) {
      if (keys.length >= limit) break;
      if (filterCtx.exclusionsByAddonId.get(addon.id)?.fingerprintValid) continue;
      const verdict = resolveAddonVerdict(addon, filterCtx);
      if (verdict === null || (verdict !== undefined && verdict.complete !== false)) continue;
      const key = addonFilterKey(addon.id);
      if (!seen.has(key)) {
        seen.add(key);
        keys.push(key);
      }
    }
    return keys.join('\0');
  }, [addons, filterCtx, limit]);

  useEffect(() => {
    if (!owner) return;
    prioritizeFilterTargets(sig ? sig.split('\0') : [], { owner, urgent });
    return () => {
      prioritizeFilterTargets([], { owner });
    };
  }, [owner, prioritizeFilterTargets, sig, urgent]);
}
