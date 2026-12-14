import type { RefObject } from 'react';
import { useCallback, useEffect, useMemo, useState } from 'react';
import type { DashboardSnapshot, WorkshopDependency, WorkshopItemRecord } from '../../api/ipc';
import { buildWorkshopTitleStubs } from './actionHelpers';
import type { FilterEvalPriority } from './contentFilterQueue';
import type { LiveDownloadState, MissingDependencyPrompt } from './types';
import type { MissingDepsDetectedEvent } from './useCoreEventSubscription';

export function pruneMissingPrompts(
  prompts: readonly MissingDependencyPrompt[],
  installedWorkshopIds: ReadonlySet<string>,
  liveDownloads: Record<string, LiveDownloadState>,
): { next: MissingDependencyPrompt[]; changed: boolean } {
  if (prompts.length === 0) {
    return { next: prompts as MissingDependencyPrompt[], changed: false };
  }
  let changed = false;
  const next: MissingDependencyPrompt[] = [];
  for (const prompt of prompts) {
    const filtered = prompt.dependencies.filter(
      (dep) => !installedWorkshopIds.has(dep.workshopId) && !(dep.workshopId in liveDownloads),
    );
    if (filtered.length === 0) {
      changed = true;
    } else if (filtered.length === prompt.dependencies.length) {
      next.push(prompt);
    } else {
      changed = true;
      next.push({ ...prompt, dependencies: filtered });
    }
  }
  return { next: changed ? next : (prompts as MissingDependencyPrompt[]), changed };
}

export interface UseMissingDependenciesParams {
  snapshot: DashboardSnapshot | null;
  snapshotRef: RefObject<DashboardSnapshot | null>;
  liveDownloads: Record<string, LiveDownloadState>;
  liveDownloadsRef: RefObject<Record<string, LiveDownloadState>>;
  registerWorkshopItems?: (
    items: WorkshopItemRecord[],
    options?: { onlyIfMissing?: boolean; priority?: FilterEvalPriority },
  ) => void;
}

export function useMissingDependencies({
  snapshot,
  snapshotRef,
  liveDownloads,
  liveDownloadsRef,
  registerWorkshopItems,
}: UseMissingDependenciesParams) {
  const [rawMissingDepPrompts, setRawMissingDepPrompts] = useState<MissingDependencyPrompt[]>([]);
  const [missingDepsToastOpen, setMissingDepsToastOpen] = useState(false);

  const installedWorkshopIds = useMemo(() => {
    const ids = new Set<string>();
    for (const addon of snapshot?.addons ?? []) {
      if (addon.workshopId && addon.installState === 'installed') {
        ids.add(addon.workshopId);
      }
    }
    return ids;
  }, [snapshot]);

  const { next: missingDependencyPrompts, changed: hasPrunableMissingDeps } = useMemo(
    () => pruneMissingPrompts(rawMissingDepPrompts, installedWorkshopIds, liveDownloads),
    [installedWorkshopIds, liveDownloads, rawMissingDepPrompts],
  );

  if (hasPrunableMissingDeps) {
    setRawMissingDepPrompts(
      (prev) => pruneMissingPrompts(prev, installedWorkshopIds, liveDownloads).next,
    );
  }

  if (missingDepsToastOpen && missingDependencyPrompts.length === 0) {
    setMissingDepsToastOpen(false);
  }

  useEffect(() => {
    if (!registerWorkshopItems) return;
    const stubs = buildWorkshopTitleStubs(missingDependencyPrompts);
    if (stubs.length > 0) {
      registerWorkshopItems(stubs, { onlyIfMissing: true, priority: 'front' });
    }
  }, [missingDependencyPrompts, registerWorkshopItems]);

  const handleMissingDependenciesDetected = useCallback(
    (ev: MissingDepsDetectedEvent) => {
      const currentAddons = snapshotRef.current?.addons ?? [];
      const currentLive = liveDownloadsRef.current;
      const seen = new Set<string>();
      const actionable: WorkshopDependency[] = [];
      for (const dep of ev.dependencies) {
        if (!dep.workshopId || dep.workshopId === ev.parentWorkshopId || seen.has(dep.workshopId)) {
          continue;
        }
        seen.add(dep.workshopId);
        if (currentLive[dep.workshopId]) continue;
        const localDep = currentAddons.find((a) => a.workshopId === dep.workshopId);
        if (localDep?.installState === 'installed') continue;
        actionable.push({
          workshopId: dep.workshopId,
          title: dep.title?.trim() || undefined,
          required: dep.required ?? true,
        });
      }
      if (actionable.length === 0) return;

      const now = Date.now();
      setRawMissingDepPrompts((prev) => {
        const existingIdx = prev.findIndex((p) => p.parentWorkshopId === ev.parentWorkshopId);
        if (existingIdx < 0) {
          return [
            {
              parentWorkshopId: ev.parentWorkshopId,
              parentTitle: ev.parentTitle?.trim() || undefined,
              dependencies: actionable,
              detectedAt: now,
            },
            ...prev,
          ];
        }
        const existing = prev[existingIdx];
        const mergedDeps = [...existing.dependencies];
        const existingIds = new Set(mergedDeps.map((d) => d.workshopId));
        for (const dep of actionable) {
          if (!existingIds.has(dep.workshopId)) {
            existingIds.add(dep.workshopId);
            mergedDeps.push(dep);
          } else {
            const idx = mergedDeps.findIndex((d) => d.workshopId === dep.workshopId);
            if (idx >= 0 && !mergedDeps[idx].title && dep.title) {
              mergedDeps[idx] = { ...mergedDeps[idx], title: dep.title };
            }
          }
        }
        const copy = [...prev];
        copy[existingIdx] = {
          ...existing,
          parentTitle: ev.parentTitle?.trim() || existing.parentTitle,
          dependencies: mergedDeps,
          detectedAt: now,
        };
        return copy;
      });
      setMissingDepsToastOpen(true);
    },
    [liveDownloadsRef, snapshotRef],
  );

  const pruneUninstalledParentPrompt = useCallback(
    (workshopId: string) => {
      const parentInstalled = snapshotRef.current?.addons.some(
        (a) => a.workshopId === workshopId && a.installState === 'installed',
      );
      if (!parentInstalled) {
        setRawMissingDepPrompts((prev) =>
          prev.some((p) => p.parentWorkshopId === workshopId)
            ? prev.filter((p) => p.parentWorkshopId !== workshopId)
            : prev,
        );
      }
    },
    [snapshotRef],
  );

  const removeDepsFromPrompts = useCallback((workshopIds: ReadonlySet<string>) => {
    setRawMissingDepPrompts((prev) => {
      const next: MissingDependencyPrompt[] = [];
      for (const prompt of prev) {
        const remaining = prompt.dependencies.filter((dep) => !workshopIds.has(dep.workshopId));
        if (remaining.length > 0) {
          next.push(
            remaining.length === prompt.dependencies.length
              ? prompt
              : { ...prompt, dependencies: remaining },
          );
        }
      }
      return next;
    });
  }, []);

  const dismissMissingDepsToast = useCallback(() => {
    setMissingDepsToastOpen(false);
  }, []);

  const ignoreMissingDependencies = useCallback(
    (parentWorkshopId?: string, depWorkshopId?: string) => {
      if (!parentWorkshopId) {
        setRawMissingDepPrompts([]);
        setMissingDepsToastOpen(false);
        return;
      }
      setRawMissingDepPrompts((prev) => {
        const next: MissingDependencyPrompt[] = [];
        for (const prompt of prev) {
          if (prompt.parentWorkshopId !== parentWorkshopId) {
            next.push(prompt);
            continue;
          }
          if (depWorkshopId) {
            const remaining = prompt.dependencies.filter(
              (dep) => dep.workshopId !== depWorkshopId,
            );
            if (remaining.length > 0) {
              next.push({ ...prompt, dependencies: remaining });
            }
          }
        }
        return next;
      });
    },
    [],
  );

  return {
    missingDependencyPrompts,
    missingDepsToastOpen: missingDepsToastOpen && missingDependencyPrompts.length > 0,
    handleMissingDependenciesDetected,
    pruneUninstalledParentPrompt,
    removeDepsFromPrompts,
    dismissMissingDepsToast,
    ignoreMissingDependencies,
  };
}
