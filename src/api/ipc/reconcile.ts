import { cmd, type DashboardSnapshot, type DesktopError } from './core';

export type ReconcileIssueKind =
  | 'dummy_overwritten_by_game_update'
  | 'new_workshop_auto_download'
  | 'duplicate_identical_vpk'
  | 'orphan_dummy'
  | 'stale_dummy_metadata'
  | 'disabled_workshop_conflict';

export type ReconcileAction =
  | 'adopt_workshop_update'
  | 'keep_local_and_regenerate_dummy'
  | 'keep_workshop_delete_loading'
  | 'import_to_loading_and_create_dummy'
  | 'leave_in_workshop'
  | 'remove_orphan_dummy'
  | 'refresh_dummy'
  | 'enable_workshop_file'
  | 'ignore';

export interface ReconcileIssue {
  id: string;
  kind: ReconcileIssueKind;
  workshopId?: string;
  addonId?: string;
  loadingPath?: string;
  workshopPath?: string;
  summary: string;
  recommendedAction: ReconcileAction;
  availableActions: ReconcileAction[];
  resolved: boolean;
  detectedAt: string;
}

export interface ReconcileBatchItem {
  issueId: string;
  action: ReconcileAction;
}

export interface ReconcileItemResult {
  issueId: string;
  action: ReconcileAction;
  ok: boolean;
  error?: DesktopError;
}

export interface ReconcileBatchReport {
  items: ReconcileItemResult[];
  snapshot: DashboardSnapshot;
}

export const resolveReconcileIssue = cmd<
  [issueId: string, action: ReconcileAction],
  DashboardSnapshot
>('resolve_reconcile_issue', (issueId, action) => ({ issueId, action }));

export const resolveReconcileIssuesBatch = cmd<
  [items: ReconcileBatchItem[]],
  ReconcileBatchReport
>('resolve_reconcile_issues_batch', (items) => ({ items }));
