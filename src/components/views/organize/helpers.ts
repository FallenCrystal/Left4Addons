import { useEffect, useMemo } from 'react';
import type { useTranslation } from 'react-i18next';
import type {
  AddonNamePreference,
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
  formatFilteredAddonTitle,
  formatRedactedAddonLabel,
  getAddonSearchRedaction,
  getFilteredAddonFallbackCover,
  resolveAddonVerdict,
  resolveBundleCoverPresentation,
  resolveLibraryAddonCardFilter,
  type BundleCoverPresentation,
  type CoverFilterMode,
} from '../../../utils/contentFilter';
import { matchesAddonSearch } from '../../../utils/format';
import type { AddonCover } from '../../m3/AddonCover';
import type { FilterCardOverlay, FilterFailureBadge } from '../../m3/ContentFilterIndicators';
import type { FolderTreeNode } from './treeHelpers';

export type ItemControlKind = 'radio' | 'lockstep_linked' | 'switch';

export function resolveItemControlKind(
  folderNode: FolderTreeNode | null,
  isWorkshopOnly: boolean,
): ItemControlKind {
  if (isWorkshopOnly) return 'switch';
  const directMode = folderNode?.folder.mode ?? 'normal';
  if (directMode === 'single' || directMode === 'single_random') return 'radio';
  if (folderNode?.path.some((p) => p.mode === 'lockstep')) return 'lockstep_linked';
  return 'switch';
}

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

export interface FilteredItemPresentation {
  displayName: string;
  safeLabel: string;
  cover: {
    src?: string;
    fallbackSrc?: string;
    category?: string;
    filterMode: CoverFilterMode;
    evaluation: Parameters<typeof AddonCover>[0]['evaluation'];
  };
  overlayState: Parameters<typeof FilterCardOverlay>[0]['state'];
  failureState: Parameters<typeof FilterFailureBadge>[0]['state'];
  blurWholeCard: boolean;
  pendingEvaluation: boolean;
  onReveal: () => void;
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

export function resolveAddonPresentation(
  addon: AddonSummary,
  namePreference: AddonNamePreference,
  filterCtx: ContentFilterContextValue,
  t: ReturnType<typeof useTranslation>['t'],
): FilteredItemPresentation & {
  cardFilter: ReturnType<typeof resolveLibraryAddonCardFilter>;
} {
  const cardKey = addonFilterKey(addon.id);
  const cardFilter = resolveLibraryAddonCardFilter(addon, filterCtx);
  const displayName = formatFilteredAddonTitle(addon, namePreference, filterCtx, t);
  const safeLabel = cardFilter.blurWholeCard
    ? formatRedactedAddonLabel(addon.workshopId, t, cardFilter.failureDisplay)
    : displayName;
  return {
    cardFilter,
    displayName,
    safeLabel,
    cover: {
      src: addon.coverImage ?? undefined,
      fallbackSrc: getFilteredAddonFallbackCover(addon, filterCtx) ?? undefined,
      category: addon.categories[0],
      filterMode: cardFilter.coverMode,
      evaluation: cardFilter,
    },
    overlayState: cardFilter,
    failureState: cardFilter,
    blurWholeCard: cardFilter.blurWholeCard,
    pendingEvaluation: cardFilter.pendingEvaluation,
    onReveal: () => filterCtx.revealCard(cardKey),
  };
}

export function resolveBundlePresentation(
  bundle: BundleRecord,
  visibleMembers: readonly AddonSummary[],
  allMembers: readonly AddonSummary[],
  filterCtx: ContentFilterContextValue,
  t: ReturnType<typeof useTranslation>['t'],
): FilteredItemPresentation & {
  coverPres: ReturnType<typeof resolveBundleCoverPresentation>;
  visibleMapsCount: number;
} {
  const { coverPres, displayName, visibleMapsCount, revealAll } = resolveBundleCardState(
    bundle,
    visibleMembers,
    allMembers,
    filterCtx,
    t,
  );
  return {
    coverPres,
    visibleMapsCount,
    displayName,
    safeLabel: displayName,
    cover: {
      src: coverPres.src ?? undefined,
      fallbackSrc: coverPres.fallbackSrc ?? undefined,
      category: 'Campaign',
      filterMode: coverPres.coverMode,
      evaluation: coverPres.coverEvaluation,
    },
    overlayState: coverPres,
    failureState: coverPres,
    blurWholeCard: coverPres.blurWholeCard,
    pendingEvaluation: coverPres.pendingEvaluation,
    onReveal: revealAll,
  };
}

export function matchesBundleSearch(
  bundle: BundleRecord,
  visibleMembers: readonly AddonSummary[],
  query: string,
  filterCtx: ContentFilterContextValue,
  allKnownMembers: readonly AddonSummary[] = visibleMembers,
): boolean {
  const needle = query.trim().toLowerCase();
  if (!needle) return true;
  const pres = resolveBundleCoverPresentation(visibleMembers, filterCtx, {
    allMembers: allKnownMembers,
    bundleCoverImage: bundle.coverImage,
    bundleName: bundle.name,
  });
  const bundleTitleRedacted = pres.redactTitle || pres.blurWholeCard;
  if (!bundleTitleRedacted && bundle.name.toLowerCase().includes(needle)) return true;
  return visibleMembers.some((m) =>
    matchesAddonSearch(m, query, getAddonSearchRedaction(m, filterCtx)),
  );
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
  }, [owner, prioritizeFilterTargets, sig, urgent]);

  useEffect(() => {
    if (!owner) return;
    return () => {
      prioritizeFilterTargets([], { owner });
    };
  }, [owner, prioritizeFilterTargets]);
}
