import { useEffect, useMemo } from 'react';
import type { useTranslation } from 'react-i18next';
import type {
  AddonSummary,
  BundleRecord,
  LoadoutProfile,
  TrackedCollectionRecord,
} from '../../../api/ipc';
import {
  useContentFilterContext,
  type ContentFilterContextValue,
} from '../../../state/ContentFilterContext';
import {
  addonFilterKey,
  formatRedactedAddonLabel,
  resolveAddonVerdict,
  resolveBundleCoverPresentation,
  type BundleCoverPresentation,
} from '../../../utils/contentFilter';

export interface ProfileDiff {
  toEnable: AddonSummary[];
  toDisable: AddonSummary[];
  unchangedEnabled: AddonSummary[];
  skippedWorkshop: AddonSummary[];
  missingIds: string[];
}

export interface MemberRowBadge {
  text: string;
  tone: 'primary' | 'secondary' | 'tertiary' | 'error' | 'surface';
}

export function computeProfileDiff(
  profile: LoadoutProfile,
  addonsById: ReadonlyMap<string, AddonSummary>,
  loadingAddons: readonly AddonSummary[],
): ProfileDiff {
  const desired = new Set(profile.enabledAddonIds);
  const toEnable: AddonSummary[] = [];
  const toDisable: AddonSummary[] = [];
  const unchangedEnabled: AddonSummary[] = [];
  const skippedWorkshop: AddonSummary[] = [];
  const missingIds: string[] = [];

  for (const id of desired) {
    const found = addonsById.get(id);
    if (!found || found.installState !== 'installed') {
      missingIds.push(id);
    } else if (found.primaryDir !== 'loading') {
      skippedWorkshop.push(found);
    }
  }
  for (const addon of loadingAddons) {
    const want = desired.has(addon.id);
    if (want && !addon.enabled) toEnable.push(addon);
    else if (!want && addon.enabled) toDisable.push(addon);
    else if (want && addon.enabled) unchangedEnabled.push(addon);
  }
  return { toEnable, toDisable, unchangedEnabled, skippedWorkshop, missingIds };
}

export function resolveFilteredBundleTitle(
  bundle: BundleRecord,
  coverPres: BundleCoverPresentation | null,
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

export function resolveBundleCardState(
  bundle: BundleRecord,
  visibleMembers: readonly AddonSummary[],
  allKnownMembers: readonly AddonSummary[],
  filterCtx: ContentFilterContextValue,
  t: ReturnType<typeof useTranslation>['t'],
  options?: { forceShowHiddenCards?: boolean },
): {
  coverPres: BundleCoverPresentation;
  displayName: string;
  visibleMapsCount: number;
  revealAll: () => void;
} {
  const coverPres = resolveBundleCoverPresentation([...visibleMembers], filterCtx, {
    allMembers: [...allKnownMembers],
    bundleCoverImage: bundle.coverImage,
    bundleName: bundle.name,
    forceShowHiddenCards: options?.forceShowHiddenCards,
  });
  const displayName = resolveFilteredBundleTitle(
    bundle,
    coverPres,
    visibleMembers,
    allKnownMembers,
    t,
  );
  const visibleMapsCount = countVisibleBundleMaps(bundle, visibleMembers, allKnownMembers);
  const revealAll = () => {
    for (const member of visibleMembers) {
      filterCtx.revealCard(addonFilterKey(member.id));
    }
  };
  return { coverPres, displayName, visibleMapsCount, revealAll };
}

export function getVisibleCollectionWorkshopIds(
  col: TrackedCollectionRecord,
  addonsByWorkshopId: ReadonlyMap<string, AddonSummary>,
  hiddenAddonIds: ReadonlySet<string>,
): string[] {
  return col.memberWorkshopIds.filter((wid) => {
    const local = addonsByWorkshopId.get(wid);
    return !local || !hiddenAddonIds.has(local.id);
  });
}

export function resolveContextMenuPoint(e: {
  clientX: number;
  clientY: number;
  currentTarget: EventTarget | null;
}): { x: number; y: number } {
  if (e.clientX === 0 && e.clientY === 0 && e.currentTarget instanceof HTMLElement) {
    const rect = e.currentTarget.getBoundingClientRect();
    return {
      x: Math.round(rect.left + Math.min(24, rect.width / 2)),
      y: Math.round(rect.bottom - 4),
    };
  }
  return { x: e.clientX, y: e.clientY };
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
