import type {
  ClientFilterConfig,
  ExclusionDisplayLevel,
  FilterExclusionRecord,
  FilterFailureDisplay,
  FilterItemVerdict,
  FlaggedItemAction,
} from '../../api/ipc';

export type CoverFilterMode = 'none' | 'lazy' | 'blur' | 'hide';

export interface EffectiveModalities {
  imageSensitive: boolean;
  textSensitive: boolean;
  titleSensitive: boolean;
  descriptionSensitive: boolean;
  sensitiveImageIndices: number[];
}

export interface FilterEvaluationDisplay {
  pendingEvaluation: boolean;
  failureDisplay?: FilterFailureDisplay;
}

export interface CardFilterState extends EffectiveModalities, FilterEvaluationDisplay {
  scopeEnabled: boolean;
  flagged: boolean;
  hiddenCard: boolean;
  coverMode: CoverFilterMode;
  blurWholeCard: boolean;
  isBlurCardRevealed: boolean;
  redactTitle: boolean;
  redactDescription: boolean;
  redactMeta: boolean;
  showDiagnosticBadge: boolean;
  exclusionActive: boolean;
  exclusionDisplayLevel?: ExclusionDisplayLevel;
  exclusionInvalidated: boolean;
}

export interface DetailFilterState extends EffectiveModalities, FilterEvaluationDisplay {
  scopeEnabled: boolean;
  flagged: boolean;
  coverMode: CoverFilterMode;
  mapCoverMode: CoverFilterMode;
  redactText: boolean;
  exclusionActive: boolean;
  exclusionDisplayLevel?: ExclusionDisplayLevel;
  exclusionInvalidated: boolean;
  isImageIndexSensitive: (index: number) => boolean;
  imageModeAt: (index: number) => CoverFilterMode;
}

export type FilterDisplayConfig = Pick<
  ClientFilterConfig,
  | 'enabled'
  | 'applyToLibrary'
  | 'applyToWorkshop'
  | 'flaggedAction'
  | 'subdivideModalities'
  | 'failureDisplay'
>;

export interface ResolveCardFilterOptions {
  config: FilterDisplayConfig;
  scope: 'library' | 'workshop';
  verdict?: FilterItemVerdict | null;
  exclusion?: FilterExclusionRecord | null;
  revealed?: boolean;
  totalImages?: number;
  forceShowHiddenCards?: boolean;
  hasTargetFailed?: boolean;
  hasContent?: boolean;
}

export interface ResolveDetailFilterOptions {
  config: Omit<FilterDisplayConfig, 'flaggedAction'> & { flaggedAction?: FlaggedItemAction };
  scope: 'library' | 'workshop';
  verdict?: FilterItemVerdict | null;
  exclusion?: FilterExclusionRecord | null;
  revealed?: boolean;
  totalImages?: number;
  hasTargetFailed?: boolean;
  hasContent?: boolean;
}

function resolveEffectiveModalities(
  verdict: FilterItemVerdict,
  subdivideModalities: boolean,
  totalImages?: number,
): EffectiveModalities {
  if (!subdivideModalities) {
    const inferredCount =
      totalImages ??
      Math.max(
        verdict.probabilities.perImageProbs?.length ?? 0,
        (verdict.evaluatedImageIndices?.length ?? 0) > 0
          ? Math.max(...verdict.evaluatedImageIndices) + 1
          : 0,
        verdict.sensitiveImageIndices.length > 0
          ? Math.max(...verdict.sensitiveImageIndices) + 1
          : 1,
      );
    return {
      imageSensitive: true,
      textSensitive: true,
      titleSensitive: true,
      descriptionSensitive: true,
      sensitiveImageIndices: Array.from({ length: inferredCount }, (_, i) => i),
    };
  }
  return {
    imageSensitive: verdict.imageSensitive,
    textSensitive: verdict.textSensitive,
    titleSensitive: verdict.titleSensitive,
    descriptionSensitive: verdict.descriptionSensitive,
    sensitiveImageIndices: [...verdict.sensitiveImageIndices],
  };
}

function exclusionLevelToCoverMode(level: ExclusionDisplayLevel): CoverFilterMode {
  switch (level) {
    case 'normal':
      return 'none';
    case 'lazy_load':
      return 'lazy';
    case 'blur_image':
      return 'blur';
    case 'hide_image':
    case 'hide_text':
      return 'hide';
  }
}

function resolveEvaluationDisplay(
  verdict: FilterItemVerdict | null | undefined,
  hasTargetFailed: boolean | undefined,
  hasContent: boolean,
  failureDisplay: FilterFailureDisplay,
): FilterEvaluationDisplay {
  if (hasContent && (verdict === undefined || verdict?.complete === false)) {
    // A retry clears the failure state while retaining previous image findings.
    const failed = hasTargetFailed ?? (verdict?.complete === false);
    return failed
      ? { pendingEvaluation: false, failureDisplay: failureDisplay ?? 'notice' }
      : { pendingEvaluation: true };
  }
  return { pendingEvaluation: false };
}

interface FilterPreambleResult {
  scopeEnabled: boolean;
  activeExclusionLevel?: ExclusionDisplayLevel;
  exclusionInvalidated: boolean;
}

function resolveFilterPreamble(
  config: Pick<FilterDisplayConfig, 'enabled' | 'applyToLibrary' | 'applyToWorkshop'>,
  scope: 'library' | 'workshop',
  exclusion?: FilterExclusionRecord | null,
): FilterPreambleResult {
  const scopeEnabled =
    config.enabled && (scope === 'library' ? config.applyToLibrary : config.applyToWorkshop);

  if (scope === 'library' && exclusion) {
    if (exclusion.fingerprintValid) {
      return {
        scopeEnabled,
        activeExclusionLevel: exclusion.displayLevel,
        exclusionInvalidated: false,
      };
    }
    return { scopeEnabled, exclusionInvalidated: true };
  }

  return { scopeEnabled, exclusionInvalidated: false };
}

export function resolveCardFilterState({
  config,
  scope,
  verdict,
  exclusion,
  revealed = false,
  totalImages,
  forceShowHiddenCards = false,
  hasTargetFailed,
  hasContent = true,
}: ResolveCardFilterOptions): CardFilterState {
  const { scopeEnabled, activeExclusionLevel, exclusionInvalidated } = resolveFilterPreamble(
    config,
    scope,
    exclusion,
  );

  const neutral: CardFilterState = {
    scopeEnabled,
    pendingEvaluation: false,
    flagged: false,
    hiddenCard: false,
    coverMode: 'none',
    blurWholeCard: false,
    isBlurCardRevealed: false,
    redactTitle: false,
    redactDescription: false,
    redactMeta: false,
    showDiagnosticBadge: false,
    exclusionActive: false,
    exclusionInvalidated: false,
    imageSensitive: false,
    textSensitive: false,
    titleSensitive: false,
    descriptionSensitive: false,
    sensitiveImageIndices: [],
  };

  if (activeExclusionLevel) {
    const hideText = activeExclusionLevel === 'hide_text';
    return {
      ...neutral,
      exclusionActive: true,
      exclusionDisplayLevel: activeExclusionLevel,
      coverMode: exclusionLevelToCoverMode(activeExclusionLevel),
      redactTitle: hideText,
      redactDescription: hideText,
      redactMeta: hideText,
    };
  }

  if (!scopeEnabled) {
    return {
      ...neutral,
      exclusionInvalidated,
    };
  }

  const evaluation = resolveEvaluationDisplay(
    verdict, hasTargetFailed, hasContent, config.failureDisplay,
  );
  if (evaluation.pendingEvaluation || evaluation.failureDisplay) {
    if (config.flaggedAction === 'mark_only') {
      return {
        ...neutral,
        ...evaluation,
        exclusionInvalidated,
      };
    }
    const isHideImage = config.flaggedAction === 'hide_image';
    const hiddenCard =
      evaluation.failureDisplay === 'as_flagged' &&
      config.flaggedAction === 'hide_card' &&
      !forceShowHiddenCards;
    const blurCard = !hiddenCard && !isHideImage;
    const canReveal = !evaluation.pendingEvaluation && revealed;
    return {
      ...neutral,
      ...evaluation,
      exclusionInvalidated,
      hiddenCard,
      coverMode: 'hide',
      redactTitle: isHideImage,
      redactDescription: isHideImage,
      blurWholeCard: blurCard && !canReveal,
      isBlurCardRevealed: blurCard && canReveal,
    };
  }

  if (!verdict?.flagged || verdict.complete === false) {
    return {
      ...neutral,
      exclusionInvalidated,
    };
  }

  const modalities = resolveEffectiveModalities(verdict, config.subdivideModalities, totalImages);
  const action =
    forceShowHiddenCards && config.flaggedAction === 'hide_card'
      ? 'blur_card'
      : config.flaggedAction;

  switch (action) {
    case 'mark_only':
      return {
        ...neutral,
        ...modalities,
        flagged: true,
        exclusionInvalidated,
        showDiagnosticBadge: true,
      };
    case 'hide_image': {
      const pureTextFallback =
        !modalities.imageSensitive &&
        modalities.textSensitive &&
        !modalities.titleSensitive &&
        !modalities.descriptionSensitive;
      return {
        ...neutral,
        ...modalities,
        flagged: true,
        exclusionInvalidated,
        coverMode: modalities.imageSensitive ? 'hide' : 'none',
        redactTitle: modalities.titleSensitive || pureTextFallback,
        redactDescription: modalities.descriptionSensitive || pureTextFallback,
      };
    }
    case 'blur_card':
      return {
        ...neutral,
        ...modalities,
        flagged: true,
        exclusionInvalidated,
        coverMode: 'hide',
        blurWholeCard: !revealed,
        isBlurCardRevealed: revealed,
      };
    case 'hide_card':
    default:
      return {
        ...neutral,
        ...modalities,
        flagged: true,
        exclusionInvalidated,
        hiddenCard: true,
        coverMode: 'hide',
      };
  }
}

export function resolveDetailFilterState({
  config,
  scope,
  verdict,
  exclusion,
  revealed = false,
  totalImages,
  hasTargetFailed,
  hasContent = true,
}: ResolveDetailFilterOptions): DetailFilterState {
  const { scopeEnabled, activeExclusionLevel, exclusionInvalidated } = resolveFilterPreamble(
    config,
    scope,
    exclusion,
  );

  const safeFn = () => false;
  const noneModeFn = (): CoverFilterMode => 'none';

  const neutral: DetailFilterState = {
    scopeEnabled,
    pendingEvaluation: false,
    flagged: false,
    coverMode: 'none',
    mapCoverMode: 'none',
    redactText: false,
    exclusionActive: false,
    exclusionInvalidated: false,
    imageSensitive: false,
    textSensitive: false,
    titleSensitive: false,
    descriptionSensitive: false,
    sensitiveImageIndices: [],
    isImageIndexSensitive: safeFn,
    imageModeAt: noneModeFn,
  };

  if (activeExclusionLevel) {
    const mode = exclusionLevelToCoverMode(activeExclusionLevel);
    const isSensitive = mode === 'blur' || mode === 'hide';
    return {
      ...neutral,
      exclusionActive: true,
      exclusionDisplayLevel: activeExclusionLevel,
      coverMode: mode,
      mapCoverMode: mode,
      redactText: activeExclusionLevel === 'hide_text',
      isImageIndexSensitive: () => isSensitive,
      imageModeAt: () => mode,
    };
  }

  if (!scopeEnabled) {
    return {
      ...neutral,
      exclusionInvalidated,
    };
  }

  const evaluation = resolveEvaluationDisplay(
    verdict, hasTargetFailed, hasContent, config.failureDisplay,
  );
  const unverifiedCoverMode: CoverFilterMode = config.flaggedAction === 'mark_only'
    ? 'none'
    : evaluation.pendingEvaluation ? 'hide' : evaluation.failureDisplay ? 'blur' : 'none';
  const state: DetailFilterState = {
    ...neutral,
    ...evaluation,
    exclusionInvalidated,
    coverMode: unverifiedCoverMode,
    mapCoverMode: unverifiedCoverMode,
    redactText: unverifiedCoverMode === 'hide' || (unverifiedCoverMode === 'blur' && !revealed),
    imageModeAt: () => unverifiedCoverMode,
  };

  if (!verdict?.flagged || (verdict.complete === false && !hasContent)) {
    return state;
  }

  const modalities = resolveEffectiveModalities(verdict, config.subdivideModalities, totalImages);
  const isImageIndexSensitive = (slotIndex: number): boolean => {
    if (!config.subdivideModalities) return true;
    if (!modalities.imageSensitive) return false;
    if (modalities.sensitiveImageIndices.length === 0) {
      return true;
    }
    if (modalities.sensitiveImageIndices.includes(slotIndex)) {
      return true;
    }
    const evaluatedIndices = verdict.evaluatedImageIndices ?? [];
    if (evaluatedIndices.length > 0) {
      return !evaluatedIndices.includes(slotIndex);
    }
    const evaluatedCount = verdict.probabilities.perImageProbs?.length ?? 0;
    if (evaluatedCount === 0 || slotIndex >= evaluatedCount) {
      return true;
    }
    return false;
  };
  const imageModeAt = (index: number): CoverFilterMode => {
    if (unverifiedCoverMode !== 'none') return unverifiedCoverMode;
    return isImageIndexSensitive(index) ? 'blur' : 'none';
  };

  return {
    ...state,
    ...modalities,
    flagged: verdict.complete !== false,
    coverMode: imageModeAt(0),
    mapCoverMode: unverifiedCoverMode === 'none' && modalities.imageSensitive
      ? 'blur'
      : unverifiedCoverMode,
    isImageIndexSensitive,
    imageModeAt,
  };
}
