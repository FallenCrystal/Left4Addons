import type { Dispatch, RefObject, SetStateAction } from 'react';
import type { AddonBatchReport, GameInstanceStatus, WorkshopItemRecord } from '../../api/ipc';
import { formatErrorMessage } from '../../shared/format';
import { summarizeBatchReport, translateBackendMessage } from '../../utils/format';
import type { BatchDialogPayload, MissingDependencyPrompt, NotifyFn, TranslateFn } from './types';

export interface BusyActionContext {
  tRef: RefObject<TranslateFn>;
  notify: NotifyFn;
  refresh: () => Promise<boolean>;
  setBusy: Dispatch<SetStateAction<boolean>>;
}

export interface BatchMutationContext extends BusyActionContext {
  gameStatusRef: RefObject<GameInstanceStatus>;
  getHotplugNotifySeq: () => number;
  setBatchReport: Dispatch<SetStateAction<BatchDialogPayload | null>>;
}

export interface ToggleSummaryContext extends BatchMutationContext {
  getLastHotplugSnackId?: () => number | null;
  getLatestSnack?: () => { id: number; message: string } | null;
}

export interface ToggleSummaryReport {
  enabledCount: number;
  disabledCount: number;
  skippedWorkshopOnly: string[];
  missingAddons?: string[];
  batch: AddonBatchReport;
}

export function formatErr(err: unknown, t: TranslateFn): string {
  return translateBackendMessage(formatErrorMessage(err), t);
}

export function formatUnhookedEnableToast(
  gameStatus: GameInstanceStatus,
  count: number,
  t: TranslateFn,
): string | null {
  if (count <= 0 || gameStatus.state === 'stopped' || gameStatus.state === 'hook_ready') {
    return null;
  }
  return t(
    gameStatus.canAttachHook
      ? 'game.toastEnabledWhileUnhookedCanHook'
      : 'game.toastEnabledWhileUnhooked',
    { count },
  );
}

export async function runBusyAction<T, F>(
  ctx: BusyActionContext,
  fn: () => Promise<T>,
  fallback: F,
  toastMessage?: (result: T) => string | null,
): Promise<T | F> {
  ctx.setBusy(true);
  try {
    const result = await fn();
    const refreshed = await ctx.refresh();
    if (refreshed && toastMessage) {
      const msg = toastMessage(result);
      if (msg) ctx.notify(msg);
    }
    return result;
  } catch (err) {
    ctx.notify(formatErr(err, ctx.tRef.current), { tone: 'error' });
    return fallback;
  } finally {
    ctx.setBusy(false);
  }
}

export async function runBatchMutation(
  ctx: BatchMutationContext,
  fn: () => Promise<AddonBatchReport>,
  options?: { enabledAction?: boolean },
): Promise<AddonBatchReport | null> {
  ctx.setBusy(true);
  const seqBefore = ctx.getHotplugNotifySeq();
  try {
    const report = await fn();
    const refreshed = await ctx.refresh();
    const counts = summarizeBatchReport(report);
    if (counts.hasIssue) {
      ctx.setBatchReport({ batch: report });
    } else if (refreshed && ctx.getHotplugNotifySeq() === seqBefore) {
      if (counts.applied > 0) {
        const unhookedMsg = options?.enabledAction
          ? formatUnhookedEnableToast(ctx.gameStatusRef.current, counts.applied, ctx.tRef.current)
          : null;
        ctx.notify(
          unhookedMsg ?? ctx.tRef.current('toast.appliedCount', { count: counts.applied }),
        );
      } else {
        ctx.notify(ctx.tRef.current('toast.unchangedAll'));
      }
    }
    return report;
  } catch (err) {
    ctx.notify(formatErr(err, ctx.tRef.current), { tone: 'error' });
    return null;
  } finally {
    ctx.setBusy(false);
  }
}

export function notifyToggleSummary(
  ctx: ToggleSummaryContext,
  report: ToggleSummaryReport,
  seqBefore: number,
  refreshed: boolean,
): void {
  const counts = summarizeBatchReport(report.batch);
  if (counts.hasIssue) {
    ctx.setBatchReport({
      batch: report.batch,
      profileSummary: {
        enabledCount: report.enabledCount,
        disabledCount: report.disabledCount,
        skippedWorkshopOnly: report.skippedWorkshopOnly,
        missingAddons: report.missingAddons ?? [],
      },
    });
    return;
  }
  if (!refreshed) return;

  const hotplugNotified = ctx.getHotplugNotifySeq() !== seqBefore;
  const extraNotes: string[] = [];
  if (report.skippedWorkshopOnly.length > 0) {
    extraNotes.push(
      ctx.tRef.current('organize.profileSkipped', {
        count: report.skippedWorkshopOnly.length,
      }),
    );
  }
  if ((report.missingAddons?.length ?? 0) > 0) {
    extraNotes.push(
      ctx.tRef.current('organize.profileMissing', { count: report.missingAddons!.length }),
    );
  }

  if (hotplugNotified) {
    if (extraNotes.length > 0) {
      const latestSnack = ctx.getLatestSnack?.();
      const hotplugSnackId = ctx.getLastHotplugSnackId?.();
      const hotplugMsg =
        latestSnack && hotplugSnackId != null && latestSnack.id === hotplugSnackId
          ? latestSnack.message
          : undefined;
      ctx.notify([hotplugMsg, ...extraNotes].filter(Boolean).join(' · '));
    }
    return;
  }

  const unhookedMsg = formatUnhookedEnableToast(
    ctx.gameStatusRef.current,
    report.enabledCount,
    ctx.tRef.current,
  );
  if (unhookedMsg) {
    ctx.notify([unhookedMsg, ...extraNotes].join(' · '));
    return;
  }

  if (report.enabledCount === 0 && report.disabledCount === 0) {
    ctx.notify([ctx.tRef.current('toast.unchangedAll'), ...extraNotes].join(' · '));
    return;
  }

  const parts = [
    ctx.tRef.current('organize.profileApplied', {
      enabled: report.enabledCount,
      disabled: report.disabledCount,
    }),
    ...extraNotes,
  ];
  ctx.notify(parts.join(' · '));
}

export async function runToggleAction<R extends ToggleSummaryReport>(
  ctx: ToggleSummaryContext,
  fn: () => Promise<R>,
): Promise<R | null> {
  ctx.setBusy(true);
  const seqBefore = ctx.getHotplugNotifySeq();
  try {
    const report = await fn();
    const refreshed = await ctx.refresh();
    notifyToggleSummary(ctx, report, seqBefore, refreshed);
    return report;
  } catch (err) {
    ctx.notify(formatErr(err, ctx.tRef.current), { tone: 'error' });
    return null;
  } finally {
    ctx.setBusy(false);
  }
}

export function buildWorkshopTitleStubs(
  prompts: readonly MissingDependencyPrompt[],
): WorkshopItemRecord[] {
  if (prompts.length === 0) return [];
  const nowIso = new Date().toISOString();
  const stubs: WorkshopItemRecord[] = [];
  const seen = new Set<string>();
  const pushStub = (wid: string, title?: string) => {
    const trimmed = title?.trim();
    if (!trimmed || seen.has(wid)) return;
    seen.add(wid);
    stubs.push({
      workshopId: wid,
      fileType: 'item',
      status: 'active',
      title: trimmed,
      tags: [],
      dependencies: [],
      collectionChildren: [],
      source: 'catalog_server',
      fetchedAt: nowIso,
    });
  };
  for (const prompt of prompts) {
    pushStub(prompt.parentWorkshopId, prompt.parentTitle);
    for (const dep of prompt.dependencies) {
      pushStub(dep.workshopId, dep.title);
    }
  }
  return stubs;
}
