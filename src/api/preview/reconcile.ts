import type {
  DashboardSnapshot,
  ReconcileAction,
  ReconcileBatchItem,
  ReconcileBatchReport,
} from '../ipc';
import type { PreviewContext } from './context';

function applyReconcileIssueAction(ctx: PreviewContext, issueId: string, action: ReconcileAction): void {
  const issue = ctx.state.openIssues.find((entry) => entry.id === issueId);
  if (!issue) return;
  const addon = ctx.state.addons.find(
    (a) => (issue.addonId && a.id === issue.addonId) || (issue.workshopId && a.workshopId === issue.workshopId),
  );
  if (addon) {
    switch (action) {
      case 'adopt_workshop_update':
        Object.assign(addon, { installState: 'installed', primaryDir: 'loading', hasDummyBypass: true, updateAvailable: false });
        if (addon.remoteTimeUpdated !== undefined) addon.localTimeUpdated = addon.remoteTimeUpdated;
        break;
      case 'keep_local_and_regenerate_dummy':
        addon.primaryDir = 'loading';
        addon.hasDummyBypass = true;
        break;
      case 'import_to_loading_and_create_dummy':
        Object.assign(addon, { installState: 'installed', primaryDir: 'loading', enabled: true, hasDummyBypass: true });
        if (addon.currentFileName) addon.currentPath = `${ctx.state.config.loadingDir}/${addon.currentFileName}`;
        break;
      case 'keep_workshop_delete_loading':
        Object.assign(addon, { primaryDir: 'workshop', hasDummyBypass: false, updateAvailable: false });
        if (issue.workshopPath) addon.currentPath = issue.workshopPath;
        break;
      case 'refresh_dummy':
        addon.hasDummyBypass = true;
        break;
      case 'remove_orphan_dummy':
        addon.hasDummyBypass = false;
        break;
      case 'enable_workshop_file':
        addon.enabled = true;
        break;
      case 'leave_in_workshop':
      case 'ignore':
        break;
    }
  }
  ctx.state.openIssues = ctx.state.openIssues.filter((entry) => entry.id !== issueId);
}

export function resolveReconcileIssue(ctx: PreviewContext, issueId: string, action: ReconcileAction): DashboardSnapshot {
  applyReconcileIssueAction(ctx, issueId, action);
  return ctx.commitSnapshotUpdate();
}

export function resolveReconcileIssuesBatch(ctx: PreviewContext, items: ReconcileBatchItem[]): ReconcileBatchReport {
  for (const item of items) applyReconcileIssueAction(ctx, item.issueId, item.action);
  return {
    snapshot: ctx.commitSnapshotUpdate(),
    items: items.map((item) => ({ issueId: item.issueId, action: item.action, ok: true })),
  };
}
