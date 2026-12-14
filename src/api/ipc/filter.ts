import { cmd, cmd0 } from './core';
import type {
  AddonId,
  DashboardSnapshot,
  FilterCacheClearResult,
  FilterEvaluationBatchResponse,
  FilterEvaluationTarget,
  LocalFilterStatus,
  UpsertFilterExclusionRequest,
} from '../../shared/protocol.generated';

export type {
  ClientFilterConfig,
  ExclusionDisplayLevel,
  FilterCacheClearResult,
  FilterDecisionSource,
  FilterEvaluationBatchResponse,
  FilterEvaluationItemResult,
  FilterEvaluationTarget,
  FilterExclusionRecord,
  FilterFailureDisplay,
  FilterItemVerdict,
  FilterProbabilities,
  FilterScoreTarget,
  FilterTargetOutcome,
  FlaggedItemAction,
  LocalFilterServiceState,
  LocalFilterStatus,
  UpsertFilterExclusionRequest,
} from '../../shared/protocol.generated';

export const LEFT4FILTERS_DOCS_URL =
  'https://github.com/FallenCrystal/Left4Filters/blob/main/deploy/README.md';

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
