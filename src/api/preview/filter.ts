import {
  IpcError,
  type AddonId,
  type DashboardSnapshot,
  type FilterCacheClearResult,
  type FilterEvaluationBatchResponse,
  type FilterEvaluationTarget,
  type LocalFilterStatus,
  type UpsertFilterExclusionRequest,
} from '../ipc';
import { computeFilterPolicySignature } from '../../utils/contentFilter';
import { DEFAULT_LOCAL_FILTER_META, type PreviewContext } from './context';

export function getLocalFilterStatus(ctx: PreviewContext): LocalFilterStatus {
  return structuredClone({
    ...ctx.filterStatus,
    configured: Boolean(ctx.state.config.filter.localCommand.trim()),
    cacheGeneration: ctx.cacheGeneration,
  });
}

export function testLocalFilterCommand(
  ctx: PreviewContext,
  command: string,
  workingDir?: string | null,
): LocalFilterStatus {
  const trimmedCmd = command.trim();
  if (!trimmedCmd) {
    throw new IpcError('config', '未配置本地过滤启动命令');
  }
  const trimmedCwd = workingDir?.trim() || '';
  const matchesRunning =
    ctx.filterStatus.serviceState === 'running' &&
    trimmedCmd === ctx.state.config.filter.localCommand.trim() &&
    trimmedCwd === (ctx.state.config.filter.localWorkingDir?.trim() || '');
  return {
    configured: true,
    serviceState: matchesRunning ? 'running' : 'stopped',
    runningPid: matchesRunning ? ctx.filterStatus.runningPid : undefined,
    ...DEFAULT_LOCAL_FILTER_META,
    cacheGeneration: ctx.cacheGeneration,
  };
}

export function startLocalFilterService(ctx: PreviewContext): LocalFilterStatus {
  ctx.filterStatus.configured = true;
  ctx.filterStatus.serviceState = 'running';
  ctx.filterStatus.runningPid = 48210;
  const status = getLocalFilterStatus(ctx);
  ctx.emit({ type: 'local_filter_status_changed', status });
  return status;
}

export function stopLocalFilterService(ctx: PreviewContext): LocalFilterStatus {
  ctx.filterStatus.serviceState = 'stopped';
  ctx.filterStatus.runningPid = undefined;
  const status = getLocalFilterStatus(ctx);
  ctx.emit({ type: 'local_filter_status_changed', status });
  return status;
}

export function evaluateFilterItems(
  ctx: PreviewContext,
  targets: FilterEvaluationTarget[],
  _automatic = false,
): FilterEvaluationBatchResponse {
  const policySignature = computeFilterPolicySignature(ctx.state.config.filter);
  const now = new Date().toISOString();
  return {
    policySignature,
    cacheGeneration: ctx.cacheGeneration,
    items: targets.map((target) => ({
      targetKey: target.targetKey,
      status: 'completed',
      complete: true,
      verdict: {
        targetKey: target.targetKey,
        revisionHint: target.revisionHint,
        flagged: false,
        decisionSource: 'model_safe',
        evaluatedScore: 0.01,
        probabilities: { prob: 0.01, goreProb: 0.005, nsfwProb: 0.005 },
        textSensitive: false,
        titleSensitive: false,
        descriptionSensitive: false,
        imageSensitive: false,
        evaluatedImageIndices: target.imageSources.map((_, idx) => idx),
        sensitiveImageIndices: [],
        complete: true,
        evaluatedAt: now,
      },
    })),
  };
}

export function clearFilterCache(ctx: PreviewContext): FilterCacheClearResult {
  ctx.cacheGeneration += 1;
  return { count: 0, cacheGeneration: ctx.cacheGeneration };
}

export function upsertFilterExclusion(
  ctx: PreviewContext,
  request: UpsertFilterExclusionRequest,
): DashboardSnapshot {
  const addon = ctx.state.addons.find((a) => a.id === request.addonId);
  if (!addon) throw new IpcError('not_found', 'Addon not found');
  const now = new Date().toISOString();
  const existingIdx = ctx.state.filterExclusions.findIndex((e) => e.addonId === request.addonId);
  const existing = ctx.state.filterExclusions[existingIdx];
  const bindFingerprint = request.bindFingerprint ?? existing?.bindFingerprint ?? false;
  const boundFingerprint =
    request.bindFingerprint === undefined
      ? existing?.boundFingerprint
      : request.bindFingerprint
        ? addon.contentHash
        : undefined;
  const next = {
    addonId: request.addonId,
    displayLevel: request.displayLevel,
    bindFingerprint,
    boundFingerprint,
    currentFingerprint: addon.contentHash,
    fingerprintValid: !bindFingerprint || Boolean(boundFingerprint && addon.contentHash === boundFingerprint),
    note: request.note?.trim() || undefined,
    createdAt: existing?.createdAt ?? now,
    updatedAt: now,
  };
  if (existingIdx >= 0) ctx.state.filterExclusions[existingIdx] = next;
  else ctx.state.filterExclusions.unshift(next);
  return ctx.commitSnapshotUpdate();
}

export function deleteFilterExclusion(
  ctx: PreviewContext,
  addonId: AddonId,
): DashboardSnapshot {
  ctx.state.filterExclusions = ctx.state.filterExclusions.filter((e) => e.addonId !== addonId);
  return ctx.commitSnapshotUpdate();
}
