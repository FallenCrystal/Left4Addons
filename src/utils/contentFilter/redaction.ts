import type {
  AddonNamePreference,
  AddonSummary,
  FilterExclusionRecord,
  FilterFailureDisplay,
  FilterItemVerdict,
  WorkshopItemRecord,
} from '../../api/ipc';
import {
  formatAddonDisplayName,
  formatBundleMemberLabel,
  stripVpkExtension,
  type AddonSearchRedactionOptions,
} from '../format';
import {
  resolveCardFilterState,
  resolveDetailFilterState,
  type CardFilterState,
  type DetailFilterState,
  type EffectiveModalities,
  type FilterDisplayConfig,
} from './state';
import {
  addonFilterKey,
  buildAddonRevisionHint,
  buildWorkshopRevisionHint,
  collectAddonImageSources,
  hasFilterableAddonContent,
  hasFilterableWorkshopContent,
  workshopFilterKey,
} from './targets';

export type FilterTranslateFn = (key: string, options?: Record<string, unknown>) => string;

export interface FilterLookupSource {
  filterConfig: FilterDisplayConfig;
  verdicts: Record<string, FilterItemVerdict>;
  evaluatedRevisions?: Record<string, string>;
  exclusionsByAddonId: ReadonlyMap<string, FilterExclusionRecord>;
  revealedCardIds?: ReadonlySet<string>;
  failedTargetKeys?: ReadonlySet<string>;
}

export function resolveLookupVerdict(
  targetKey: string,
  filterCtx: Pick<FilterLookupSource, 'verdicts' | 'evaluatedRevisions'>,
  expectedRevision?: string,
  allowUnpinnedVerdict = false,
): FilterItemVerdict | null | undefined {
  const verdict = filterCtx.verdicts[targetKey];
  if (verdict) {
    if (
      expectedRevision === undefined ||
      verdict.revisionHint === expectedRevision ||
      (allowUnpinnedVerdict && verdict.revisionHint === undefined)
    ) {
      return verdict;
    }
    if (allowUnpinnedVerdict) return undefined;
  }
  const completedRevision = filterCtx.evaluatedRevisions?.[targetKey];
  if (
    completedRevision !== undefined &&
    (expectedRevision === undefined || completedRevision === expectedRevision)
  ) {
    return null;
  }
  return undefined;
}

export function resolveWorkshopVerdict(
  item: WorkshopItemRecord,
  filterCtx: Pick<FilterLookupSource, 'verdicts' | 'evaluatedRevisions'>,
): FilterItemVerdict | null | undefined {
  return resolveLookupVerdict(
    workshopFilterKey(item.workshopId),
    filterCtx,
    buildWorkshopRevisionHint(item),
  );
}

export function resolveAddonVerdict(
  addon: AddonSummary,
  filterCtx: Pick<FilterLookupSource, 'verdicts' | 'evaluatedRevisions'>,
): FilterItemVerdict | null | undefined {
  return resolveLookupVerdict(addonFilterKey(addon.id), filterCtx, buildAddonRevisionHint(addon), true);
}

function buildLibraryAddonFilterInput(addon: AddonSummary, filterCtx: FilterLookupSource) {
  const key = addonFilterKey(addon.id);
  return {
    config: filterCtx.filterConfig,
    scope: 'library' as const,
    verdict: resolveAddonVerdict(addon, filterCtx),
    exclusion: filterCtx.exclusionsByAddonId.get(addon.id),
    revealed: filterCtx.revealedCardIds?.has(key) ?? false,
    hasTargetFailed: filterCtx.failedTargetKeys?.has(key),
    hasContent: hasFilterableAddonContent(addon),
  };
}

export function resolveLibraryAddonCardFilter(
  addon: AddonSummary,
  filterCtx: FilterLookupSource,
  options?: { forceShowHiddenCards?: boolean },
): CardFilterState {
  return resolveCardFilterState({
    ...buildLibraryAddonFilterInput(addon, filterCtx),
    forceShowHiddenCards: options?.forceShowHiddenCards ?? false,
  });
}

export function resolveLibraryAddonDetailFilter(
  addon: AddonSummary,
  filterCtx: FilterLookupSource,
): DetailFilterState {
  return resolveDetailFilterState({
    ...buildLibraryAddonFilterInput(addon, filterCtx),
    totalImages: collectAddonImageSources(addon).length,
  });
}

function resolveWorkshopScopeCardFilter(
  workshopId: string,
  filterCtx: FilterLookupSource,
  options: {
    verdict: FilterItemVerdict | null | undefined;
    hasContent: boolean;
    forceShowHiddenCards?: boolean;
  },
): CardFilterState {
  const key = workshopFilterKey(workshopId);
  return resolveCardFilterState({
    config: filterCtx.filterConfig,
    scope: 'workshop',
    verdict: options.verdict,
    revealed: filterCtx.revealedCardIds?.has(key) ?? false,
    forceShowHiddenCards: options.forceShowHiddenCards,
    hasTargetFailed: filterCtx.failedTargetKeys?.has(key),
    hasContent: options.hasContent,
  });
}

export function resolveWorkshopCardFilter(
  item: WorkshopItemRecord,
  filterCtx: FilterLookupSource,
  options?: { forceShowHiddenCards?: boolean },
): CardFilterState {
  return resolveWorkshopScopeCardFilter(item.workshopId, filterCtx, {
    verdict: resolveWorkshopVerdict(item, filterCtx),
    hasContent: hasFilterableWorkshopContent(item),
    forceShowHiddenCards: options?.forceShowHiddenCards,
  });
}

export function getFilteredAddonFallbackCover(
  addon: AddonSummary,
  filterCtx: FilterLookupSource,
): string | undefined {
  const local = addon.localCoverImage?.trim();
  const primary = addon.coverImage?.trim();
  if (!local || !primary || primary === local) return local;
  const config = filterCtx.filterConfig;
  if (
    !config.enabled ||
    !config.applyToLibrary ||
    config.flaggedAction === 'mark_only' ||
    filterCtx.exclusionsByAddonId.get(addon.id)?.fingerprintValid
  ) {
    return local;
  }
  const slot = collectAddonImageSources(addon).indexOf(local);
  const verdict = resolveLookupVerdict(addonFilterKey(addon.id), filterCtx, buildAddonRevisionHint(addon));
  if (!verdict?.evaluatedImageIndices?.includes(slot)) return undefined;
  return resolveLibraryAddonDetailFilter(addon, filterCtx).imageModeAt(slot) === 'none' ? local : undefined;
}

export function shouldRedactAddonContentTags(
  state: Pick<CardFilterState, 'redactMeta' | 'redactTitle' | 'blurWholeCard' | 'hiddenCard'>,
  options?: { includeHidden?: boolean },
): boolean {
  return (
    state.redactMeta ||
    state.redactTitle ||
    state.blurWholeCard ||
    Boolean(options?.includeHidden && state.hiddenCard)
  );
}

function isUnverifiedCardShielded(state: CardFilterState): boolean {
  return (state.blurWholeCard || state.hiddenCard) && !state.flagged && !state.isBlurCardRevealed;
}

export function isCardTitleRedacted(
  state: CardFilterState,
  unverifiedCardShielded = isUnverifiedCardShielded(state),
): boolean {
  return (
    state.redactTitle ||
    ((state.blurWholeCard || state.hiddenCard) && state.titleSensitive) ||
    unverifiedCardShielded
  );
}

export function getAddonSearchRedaction(
  addon: AddonSummary,
  filterCtx: FilterLookupSource,
  options?: { forceShowHiddenCards?: boolean },
): AddonSearchRedactionOptions {
  return getCardSearchRedaction(resolveLibraryAddonCardFilter(addon, filterCtx, options));
}

export function getCardSearchRedaction(state: CardFilterState): AddonSearchRedactionOptions {
  const unverifiedCardShielded = isUnverifiedCardShielded(state);
  const unverifiedTitleShielded = !state.flagged && state.redactTitle;
  return {
    redactTitle: isCardTitleRedacted(state, unverifiedCardShielded),
    redactDescription:
      state.redactDescription ||
      ((state.blurWholeCard || state.hiddenCard) && state.descriptionSensitive) ||
      unverifiedCardShielded,
    redactMeta: state.redactMeta || unverifiedCardShielded || unverifiedTitleShielded,
    redactTags: shouldRedactAddonContentTags(state, { includeHidden: true }),
  };
}

export function isAddonTitleRedacted(addon: AddonSummary, filterCtx: FilterLookupSource): boolean {
  return Boolean(getAddonSearchRedaction(addon, filterCtx).redactTitle);
}

export function isWorkshopKeyTitleRedacted(
  workshopId: string,
  rawTitle: string | undefined,
  filterCtx: FilterLookupSource,
): boolean {
  return isCardTitleRedacted(
    resolveWorkshopScopeCardFilter(workshopId, filterCtx, {
      verdict: resolveLookupVerdict(workshopFilterKey(workshopId), filterCtx),
      hasContent: Boolean(rawTitle?.trim()),
    }),
  );
}

export function collectAddonKnownTitles(addon: AddonSummary, includeFileStem = false): string[] {
  const candidates = [
    addon.title,
    addon.workshopTitle,
    addon.addonTitle,
    includeFileStem && addon.currentFileName ? stripVpkExtension(addon.currentFileName) : undefined,
  ];
  return candidates.map((s) => s?.trim()).filter((s): s is string => Boolean(s));
}

export function matchesEvaluatedAddonTitle(addon: AddonSummary, candidate: string): boolean {
  const trimmed = candidate.trim();
  return !trimmed || collectAddonKnownTitles(addon, true).includes(trimmed);
}

export function isLinkedWorkshopTitleRedacted(
  workshopId: string,
  addon: AddonSummary | undefined,
  rawTitle: string | undefined,
  filterCtx: FilterLookupSource,
  options?: { transferKind?: 'download' | 'update' },
): boolean {
  if (!addon) {
    return isWorkshopKeyTitleRedacted(workshopId, rawTitle, filterCtx);
  }

  const addonKey = addonFilterKey(addon.id);
  const localState = resolveLibraryAddonCardFilter(addon, filterCtx);
  if (localState.exclusionActive) return localState.redactTitle;

  const addonVerdict = resolveAddonVerdict(addon, filterCtx);
  const addonFailed = filterCtx.failedTargetKeys?.has(addonKey) ?? false;
  const wsVerdict = resolveLookupVerdict(workshopFilterKey(workshopId), filterCtx);

  // Freshly downloaded Workshop item already verified safe in Workshop before library eval runs:
  // avoid falsely redacting the completion toast when the title matches the verified Workshop title.
  if (
    options?.transferKind === 'download' &&
    addonVerdict === undefined &&
    !addonFailed &&
    (wsVerdict === null || (wsVerdict !== undefined && !wsVerdict.flagged && wsVerdict.complete !== false))
  ) {
    const candidate = (rawTitle ?? addon.title).trim();
    const trustedWsTitle = addon.workshopTitle?.trim();
    if (!candidate || (trustedWsTitle && candidate === trustedWsTitle)) {
      return false;
    }
  }

  if (isAddonTitleRedacted(addon, filterCtx)) return true;

  if (!filterCtx.filterConfig.applyToLibrary) {
    return isWorkshopKeyTitleRedacted(workshopId, rawTitle ?? addon.title, filterCtx);
  }

  const trimmedRawTitle = rawTitle?.trim();
  if (
    trimmedRawTitle &&
    filterCtx.filterConfig.applyToWorkshop &&
    !matchesEvaluatedAddonTitle(addon, trimmedRawTitle)
  ) {
    return isWorkshopKeyTitleRedacted(workshopId, trimmedRawTitle, filterCtx);
  }

  if (wsVerdict?.flagged) {
    const wsState = resolveWorkshopScopeCardFilter(workshopId, filterCtx, {
      verdict: wsVerdict,
      hasContent: Boolean((rawTitle ?? addon.title).trim()),
    });
    return isCardTitleRedacted(wsState, false);
  }

  return false;
}

export function formatRedactedAddonLabel(
  workshopId: string | undefined,
  t: FilterTranslateFn,
  failureDisplay?: FilterFailureDisplay,
): string {
  const baseKey = failureDisplay === 'notice' ? 'filter.unverifiedTitle' : 'filter.redactedTitle';
  return workshopId ? t(`${baseKey}WithId`, { id: workshopId }) : t(baseKey);
}

function formatWithTitleRedaction(
  addon: AddonSummary,
  filterCtx: FilterLookupSource,
  t: FilterTranslateFn,
  renderVisible: () => string,
): string {
  const state = resolveLibraryAddonCardFilter(addon, filterCtx);
  if (getCardSearchRedaction(state).redactTitle) {
    return formatRedactedAddonLabel(addon.workshopId, t, state.failureDisplay);
  }
  return renderVisible();
}

export function formatFilteredAddonTitle(
  addon: AddonSummary,
  namePreference: AddonNamePreference | undefined,
  filterCtx: FilterLookupSource,
  t: FilterTranslateFn,
): string {
  return formatWithTitleRedaction(addon, filterCtx, t, () =>
    formatAddonDisplayName(addon, namePreference),
  );
}

export function formatFilteredBundleMemberLabel(
  addon: AddonSummary,
  siblings: readonly AddonSummary[],
  namePreference: AddonNamePreference | undefined,
  bundleName: string | undefined,
  filterCtx: FilterLookupSource,
  t: FilterTranslateFn,
): string {
  return formatWithTitleRedaction(addon, filterCtx, t, () =>
    formatBundleMemberLabel(addon, siblings, namePreference, bundleName),
  );
}

export function formatDiagnosticVerdictBadge(
  verdict: FilterItemVerdict,
  modalities: Pick<EffectiveModalities, 'imageSensitive' | 'textSensitive'>,
  labels: { imageTag: string; textTag: string },
): string {
  const { nsfwProb, goreProb } = verdict.probabilities;
  const categories: string[] = [];
  if (nsfwProb >= 0.15 && (nsfwProb >= 0.25 || nsfwProb >= goreProb)) categories.push('NSFW');
  if (goreProb >= 0.15) categories.push('Gore');
  const tags: string[] = [];
  if (modalities.imageSensitive) tags.push(`[${labels.imageTag}]`);
  if (modalities.textSensitive) tags.push(`[${labels.textTag}]`);
  return [
    `P=${verdict.evaluatedScore.toFixed(2)}`,
    categories.length > 0 ? categories.join('/') : 'Flag',
    tags.join(''),
  ]
    .filter(Boolean)
    .join(' · ');
}
