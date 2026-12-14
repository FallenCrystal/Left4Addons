import { useEffect, useMemo } from 'react';
import type { AddonSummary, DependencyCheckResult, WorkshopItemRecord } from '../../../api/ipc';
import type { ContentFilterContextValue } from '../../../state/ContentFilterContext';
import {
  addonFilterKey,
  matchesEvaluatedAddonTitle,
  workshopFilterKey,
} from '../../../utils/contentFilter';
import {
  useWorkshopDependencyCheck,
  type WorkshopDependencyCheckController,
} from '../../m3/useWorkshopDependencyCheck';

export function useAddonDetailFilterSync({
  addon,
  addonsByWid,
  filterCtx,
  onCheckDependencies,
}: {
  addon: AddonSummary | null;
  addonsByWid: ReadonlyMap<string, AddonSummary>;
  filterCtx: ContentFilterContextValue;
  onCheckDependencies?: (
    workshopId: string,
    options?: { silent?: boolean },
  ) => Promise<DependencyCheckResult | null>;
}): WorkshopDependencyCheckController {
  const currentAddonId = addon?.id ?? null;
  const currentWorkshopId = addon?.workshopId;
  const currentRemoteUnavailable =
    addon?.remoteStatus === 'removed' || addon?.remoteStatus === 'private_or_unavailable';
  const canAutoCheckDeps = Boolean(
    currentWorkshopId && !currentRemoteUnavailable && onCheckDependencies,
  );

  const depCheck = useWorkshopDependencyCheck({
    workshopId: currentWorkshopId,
    canAutoCheck: canAutoCheckDeps,
    fallbackDependencies: addon?.dependencies,
    onCheckDependencies,
  });
  const { effectiveDependencies } = depCheck;
  const { filterConfig, prioritizeFilterTargets, registerWorkshopItems } = filterCtx;

  const detailPriorityKeysSig = useMemo(() => {
    if (!currentAddonId) return '';
    const keys: string[] = [addonFilterKey(currentAddonId)];
    const seen = new Set<string>(keys);
    for (const dep of effectiveDependencies) {
      const depTitle = dep.title?.trim();
      if (!depTitle) continue;
      const depLocal = addonsByWid.get(dep.workshopId);
      const key =
        filterConfig.applyToLibrary && depLocal && matchesEvaluatedAddonTitle(depLocal, depTitle)
          ? addonFilterKey(depLocal.id)
          : workshopFilterKey(dep.workshopId);
      if (!seen.has(key)) {
        seen.add(key);
        keys.push(key);
      }
    }
    return keys.join('\0');
  }, [addonsByWid, currentAddonId, effectiveDependencies, filterConfig.applyToLibrary]);

  useEffect(() => {
    if (effectiveDependencies.length === 0) return;
    const nowIso = new Date().toISOString();
    const stubs: WorkshopItemRecord[] = [];
    const seen = new Set<string>();
    for (const dep of effectiveDependencies) {
      const depTitle = dep.title?.trim();
      if (!depTitle || seen.has(dep.workshopId)) continue;
      const depLocal = addonsByWid.get(dep.workshopId);
      if (
        filterConfig.applyToLibrary &&
        depLocal &&
        matchesEvaluatedAddonTitle(depLocal, depTitle)
      ) {
        continue;
      }
      seen.add(dep.workshopId);
      stubs.push({
        workshopId: dep.workshopId,
        fileType: 'item',
        status: 'active',
        title: depTitle,
        tags: [],
        dependencies: [],
        collectionChildren: [],
        source: 'catalog_server',
        fetchedAt: nowIso,
      });
    }
    if (stubs.length > 0) {
      registerWorkshopItems(stubs, { onlyIfMissing: true, priority: 'front' });
    }
  }, [addonsByWid, effectiveDependencies, filterConfig.applyToLibrary, registerWorkshopItems]);

  useEffect(() => {
    prioritizeFilterTargets(detailPriorityKeysSig ? detailPriorityKeysSig.split('\0') : [], {
      urgent: true,
      owner: 'addon-detail',
    });
  }, [detailPriorityKeysSig, prioritizeFilterTargets]);

  useEffect(() => {
    return () => {
      prioritizeFilterTargets([], { urgent: true, owner: 'addon-detail' });
    };
  }, [prioritizeFilterTargets]);

  return depCheck;
}
