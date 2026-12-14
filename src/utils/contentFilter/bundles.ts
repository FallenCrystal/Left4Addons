import type { AddonSummary, BundleRecord, MapEntry } from '../../api/ipc';
import {
  collectAddonKnownTitles,
  getFilteredAddonFallbackCover,
  isCardTitleRedacted,
  resolveLibraryAddonCardFilter,
  resolveLibraryAddonDetailFilter,
  type FilterLookupSource,
} from './redaction';
import type {
  CardFilterState,
  CoverFilterMode,
  DetailFilterState,
  FilterEvaluationDisplay,
} from './state';
import { collectAddonImageSources } from './targets';

export interface BundleCoverPresentation extends FilterEvaluationDisplay {
  ownerMember?: AddonSummary;
  src?: string;
  fallbackSrc?: string;
  coverMode: CoverFilterMode;
  coverEvaluation: FilterEvaluationDisplay & { blurWholeCard: boolean };
  redactTitle: boolean;
  redactAuthor: boolean;
  author?: string;
  blurWholeCard: boolean;
}

function memberTitleOverlapsBundleName(member: AddonSummary, bundleNameLower: string): boolean {
  return collectAddonKnownTitles(member).some((raw) => {
    const c = raw.toLowerCase();
    return c === bundleNameLower || c.includes(bundleNameLower) || bundleNameLower.includes(c);
  });
}

export function resolveBundleCoverPresentation(
  visibleMembers: readonly AddonSummary[],
  filterCtx: FilterLookupSource,
  options?: {
    allMembers?: readonly AddonSummary[];
    bundleCoverImage?: string;
    bundleName?: string;
    forceShowHiddenCards?: boolean;
  },
): BundleCoverPresentation {
  const cardFilterOpts = { forceShowHiddenCards: options?.forceShowHiddenCards };
  const eligible = visibleMembers
    .map((member) => ({
      member,
      state: resolveLibraryAddonCardFilter(member, filterCtx, cardFilterOpts),
    }))
    .filter((entry) => !entry.state.hiddenCard || options?.forceShowHiddenCards);

  let redactTitle = eligible.length > 0 && eligible.some((e) => isCardTitleRedacted(e.state));

  if (!redactTitle && options?.allMembers && options.allMembers.length > 0) {
    const bundleNameLower = options.bundleName?.trim().toLowerCase() ?? '';
    const visibleIdSet = new Set(eligible.map((e) => e.member.id));
    const omittedTitleSensitiveMembers = options.allMembers.filter(
      (member) =>
        !visibleIdSet.has(member.id) &&
        isCardTitleRedacted(resolveLibraryAddonCardFilter(member, filterCtx, cardFilterOpts)),
    );
    if (omittedTitleSensitiveMembers.length > 0 && bundleNameLower) {
      const omittedMatches = omittedTitleSensitiveMembers.some((m) =>
        memberTitleOverlapsBundleName(m, bundleNameLower),
      );
      const safeVisibleMatches = eligible.some(
        (e) =>
          !isCardTitleRedacted(e.state) && memberTitleOverlapsBundleName(e.member, bundleNameLower),
      );
      if (omittedMatches || !safeVisibleMatches) {
        redactTitle = true;
      }
    }
  }

  const author = eligible.find((e) => !e.state.redactMeta && e.member.author?.trim())?.member.author;
  const redactAuthor =
    !author && eligible.some((e) => e.state.redactMeta && e.member.author?.trim());
  const effectiveBlurWholeCard =
    eligible.length > 0 && eligible.every((e) => e.state.blurWholeCard);
  const anyPendingBlur =
    effectiveBlurWholeCard && eligible.some((e) => e.state.pendingEvaluation);
  const memberFailureDisplay = eligible.find((e) => e.state.failureDisplay)?.state.failureDisplay;

  const withCover = eligible.filter((e) =>
    Boolean(e.member.coverImage?.trim() || e.member.localCoverImage?.trim()),
  );
  const ownerEntry =
    withCover.find((e) => e.member.maps.length > 0 && e.state.coverMode === 'none') ??
    withCover.find((e) => e.state.coverMode === 'none') ??
    withCover.find((e) => e.member.maps.length > 0) ??
    withCover[0];

  const presentationForCover = (ownerState?: CardFilterState) => {
    const coverMode: CoverFilterMode = effectiveBlurWholeCard
      ? 'hide'
      : (ownerState?.coverMode ?? 'none');
    const coverPendingEvaluation = ownerState?.pendingEvaluation ?? false;
    return {
      coverMode,
      pendingEvaluation: effectiveBlurWholeCard ? anyPendingBlur : coverPendingEvaluation,
      failureDisplay: memberFailureDisplay ?? ownerState?.failureDisplay,
      coverEvaluation: {
        pendingEvaluation: coverPendingEvaluation,
        failureDisplay: ownerState?.failureDisplay,
        blurWholeCard: effectiveBlurWholeCard,
      },
      redactTitle,
      redactAuthor,
      author,
      blurWholeCard: effectiveBlurWholeCard,
    };
  };

  if (ownerEntry) {
    return {
      ...presentationForCover(ownerEntry.state),
      ownerMember: ownerEntry.member,
      src: ownerEntry.member.coverImage,
      fallbackSrc: getFilteredAddonFallbackCover(ownerEntry.member, filterCtx),
    };
  }

  const fallbackBundleCover = options?.bundleCoverImage?.trim();
  if (fallbackBundleCover && eligible.length > 0) {
    const candidateAllMembers = options?.allMembers ?? visibleMembers;
    const bundleOwner = candidateAllMembers.find(
      (m) =>
        m.coverImage?.trim() === fallbackBundleCover ||
        m.localCoverImage?.trim() === fallbackBundleCover,
    );
    if (bundleOwner) {
      const bundleOwnerState = resolveLibraryAddonCardFilter(
        bundleOwner,
        filterCtx,
        cardFilterOpts,
      );
      if (!bundleOwnerState.hiddenCard || options?.forceShowHiddenCards) {
        return {
          ...presentationForCover(bundleOwnerState),
          ownerMember: bundleOwner,
          src: fallbackBundleCover,
          fallbackSrc:
            bundleOwner.localCoverImage?.trim() !== fallbackBundleCover
              ? getFilteredAddonFallbackCover(bundleOwner, filterCtx)
              : undefined,
        };
      }
    }
  }

  return { ...presentationForCover(), ownerMember: eligible[0]?.member };
}

export interface FilteredBundleMapItem extends FilterEvaluationDisplay {
  map: MapEntry;
  coverMode: CoverFilterMode;
  redactText: boolean;
}

function toFilteredMapItem(
  map: MapEntry,
  coverMode: CoverFilterMode,
  detail: DetailFilterState,
): FilteredBundleMapItem {
  return {
    map,
    coverMode,
    pendingEvaluation: detail.pendingEvaluation,
    failureDisplay: detail.failureDisplay,
    redactText: detail.redactText,
  };
}

export function buildFilteredAddonMaps(
  addon: AddonSummary,
  filterCtx: FilterLookupSource,
  detailOverride?: DetailFilterState,
): FilteredBundleMapItem[] {
  if (addon.maps.length === 0) return [];
  const detail = detailOverride ?? resolveLibraryAddonDetailFilter(addon, filterCtx);
  const imgSources = collectAddonImageSources(addon);
  return addon.maps.map((map) => {
    const trimmedImg = map.imagePath?.trim();
    const imgIdx = trimmedImg ? imgSources.indexOf(trimmedImg) : -1;
    const coverMode: CoverFilterMode = trimmedImg
      ? imgIdx >= 0
        ? detail.imageModeAt(imgIdx)
        : detail.mapCoverMode
      : 'none';
    return toFilteredMapItem(map, coverMode, detail);
  });
}

export function buildFilteredBundleMaps(
  bundle: BundleRecord,
  visibleMembers: readonly AddonSummary[],
  allMembers: readonly AddonSummary[],
  filterCtx: FilterLookupSource,
): FilteredBundleMapItem[] {
  if (allMembers.some((m) => m.maps.length > 0)) {
    const seenCodes = new Set<string>();
    const out: FilteredBundleMapItem[] = [];
    for (const member of visibleMembers) {
      for (const item of buildFilteredAddonMaps(member, filterCtx)) {
        const codeKey = item.map.code.toLowerCase();
        if (seenCodes.has(codeKey)) continue;
        seenCodes.add(codeKey);
        out.push(item);
      }
    }
    return out;
  }

  if (bundle.maps.length > 0 && visibleMembers.length > 0) {
    const detail = resolveLibraryAddonDetailFilter(visibleMembers[0], filterCtx);
    return bundle.maps.map((map) =>
      toFilteredMapItem(map, map.imagePath?.trim() ? detail.mapCoverMode : 'none', detail),
    );
  }

  return [];
}
