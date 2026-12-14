import { cmd, cmd0, type AddonId, type DashboardSnapshot, type WorkshopId } from './core';

export const LEFT4FILTERS_DOCS_URL =
  'https://github.com/FallenCrystal/Left4Filters/blob/main/deploy/README.md';

export type FilterScoreTarget = 'overall' | 'gore' | 'nsfw' | 'max_category';
export type FlaggedItemAction = 'mark_only' | 'hide_image' | 'blur_card' | 'hide_card';
export type FilterFailureDisplay = 'notice' | 'as_flagged';

export type ExclusionDisplayLevel =
  | 'normal'
  | 'lazy_load'
  | 'blur_image'
  | 'hide_image'
  | 'hide_text';

export type LocalFilterServiceState = 'stopped' | 'starting' | 'running' | 'error';
export type FilterDecisionSource = 'model_safe' | 'model_direct_flag';

export interface FilterProbabilities {
  prob: number;
  goreProb: number;
  nsfwProb: number;
  corpseProb?: number;
  corpsePileProb?: number;
  corpseReviewFloor?: number;
  fusionProb?: number;
  corpseImageIndices?: number[];
  textProb?: number;
  textGoreProb?: number;
  textNsfwProb?: number;
  titleProb?: number;
  descriptionProb?: number;
  imageProb?: number;
  imageGoreProb?: number;
  imageNsfwProb?: number;
  perImageProbs?: number[];
  scoringRevision?: string;
}

export interface ClientFilterConfig {
  enabled: boolean;
  applyToWorkshop: boolean;
  applyToLibrary: boolean;
  localCommand: string;
  localWorkingDir?: string | null;
  autoStartLocalService: boolean;
  maxImages: number;
  scoreTarget: FilterScoreTarget;
  enableDirectFlag: boolean;
  flagThreshold: number;
  flaggedAction: FlaggedItemAction;
  failureDisplay: FilterFailureDisplay;
  subdivideModalities: boolean;
  modalityThreshold: number;
}

export interface FilterCacheClearResult {
  count: number;
  cacheGeneration: number;
}

export interface LocalFilterStatus {
  configured: boolean;
  serviceState: LocalFilterServiceState;
  runningPid?: number;
  modelName?: string;
  modelVersion?: string;
  visionProvider?: string;
  stageMessage?: string;
  lastError?: string;
  cacheGeneration?: number;
}

export interface FilterExclusionRecord {
  addonId: AddonId;
  displayLevel: ExclusionDisplayLevel;
  bindFingerprint: boolean;
  boundFingerprint?: string;
  currentFingerprint?: string;
  fingerprintValid: boolean;
  note?: string;
  createdAt: string;
  updatedAt: string;
}

export interface UpsertFilterExclusionRequest {
  addonId: AddonId;
  displayLevel: ExclusionDisplayLevel;
  bindFingerprint?: boolean;
  note?: string;
}

export interface FilterEvaluationTarget {
  targetKey: string;
  addonId?: AddonId;
  workshopId?: WorkshopId;
  title: string;
  description?: string;
  tags: string[];
  imageSources: string[];
  revisionHint?: string;
  bypassCache?: boolean;
}

export interface FilterItemVerdict {
  targetKey: string;
  revisionHint?: string;
  flagged: boolean;
  decisionSource: FilterDecisionSource;
  evaluatedScore: number;
  probabilities: FilterProbabilities;
  textSensitive: boolean;
  titleSensitive: boolean;
  descriptionSensitive: boolean;
  imageSensitive: boolean;
  evaluatedImageIndices: number[];
  sensitiveImageIndices: number[];
  complete: boolean;
  evaluatedAt: string;
}

export type FilterTargetOutcome =
  | { status: 'completed'; verdict: FilterItemVerdict; complete: boolean }
  | { status: 'failed'; error: string };

export type FilterEvaluationItemResult = {
  targetKey: string;
} & FilterTargetOutcome;

export interface FilterEvaluationBatchResponse {
  policySignature: string;
  cacheGeneration?: number;
  items: FilterEvaluationItemResult[];
}

export const getLocalFilterStatus = cmd0<LocalFilterStatus>('get_local_filter_status');

export const testLocalFilterCommand = cmd<
  [command: string, workingDir?: string | null],
  LocalFilterStatus
>('test_local_filter_command', (command, workingDir) => ({
  command,
  workingDir: workingDir ?? null,
}));

export const startLocalFilterService = cmd0<LocalFilterStatus>('start_local_filter_service');
export const stopLocalFilterService = cmd0<LocalFilterStatus>('stop_local_filter_service');

export const evaluateFilterItems = cmd<
  [targets: FilterEvaluationTarget[], automatic?: boolean],
  FilterEvaluationBatchResponse
>('evaluate_filter_items', (targets, automatic = false) =>
  automatic ? { targets, automatic } : { targets },
);

export const clearFilterCache = cmd0<FilterCacheClearResult>('clear_filter_cache');

export const upsertFilterExclusion = cmd<
  [request: UpsertFilterExclusionRequest],
  DashboardSnapshot
>('upsert_filter_exclusion', (request) => ({ request }));

export const deleteFilterExclusion = cmd<[addonId: AddonId], DashboardSnapshot>(
  'delete_filter_exclusion',
  (addonId) => ({ addonId }),
);
