import { cmd, cmd1 } from './core';
import type {
  DashboardSnapshot,
  ReconcileAction,
  ReconcileBatchItem,
  ReconcileBatchReport,
} from '../../shared/protocol.generated';

export type {
  ReconcileAction,
  ReconcileBatchItem,
  ReconcileBatchReport,
  ReconcileIssue,
  ReconcileIssueKind,
  ReconcileItemResult,
} from '../../shared/protocol.generated';

export const resolveReconcileIssue = cmd<
  [issueId: string, action: ReconcileAction],
  DashboardSnapshot
>('resolve_reconcile_issue', (issueId, action) => ({ issueId, action }));
export const resolveReconcileIssuesBatch = cmd1<ReconcileBatchItem[], ReconcileBatchReport>(
  'resolve_reconcile_issues_batch',
  'items',
);
