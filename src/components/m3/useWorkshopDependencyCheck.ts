import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AddonSummary,
  DependencyCheckResult,
  WorkshopDependency,
} from '../../api/ipc';

const EMPTY_DEPENDENCIES: WorkshopDependency[] = [];

export type CheckWorkshopDependenciesFn = (
  workshopId: string,
  options?: { silent?: boolean },
) => Promise<DependencyCheckResult | null>;

export interface WorkshopDependencyCheckController {
  effectiveDependencies: WorkshopDependency[];
  isCheckingDeps: boolean;
  checkedResult: DependencyCheckResult | null;
  triggerManualCheck: () => void;
}

export function useWorkshopDependencyCheck({
  workshopId,
  canAutoCheck,
  fallbackDependencies = EMPTY_DEPENDENCIES,
  onCheckDependencies,
}: {
  workshopId: string | null | undefined;
  canAutoCheck: boolean;
  fallbackDependencies?: WorkshopDependency[];
  onCheckDependencies?: CheckWorkshopDependenciesFn;
}): WorkshopDependencyCheckController {
  const [depCheckState, setDepCheckState] = useState<{
    workshopId: string;
    manualChecking: boolean;
    completed: boolean;
    result: DependencyCheckResult | null;
  } | null>(null);
  const depCheckSeqRef = useRef(0);

  const normalizedWid = workshopId ?? null;
  if (depCheckState && depCheckState.workshopId !== normalizedWid) {
    setDepCheckState(null);
  }

  useEffect(() => {
    if (!normalizedWid || !canAutoCheck || !onCheckDependencies) {
      return;
    }
    const seq = ++depCheckSeqRef.current;
    let active = true;
    void onCheckDependencies(normalizedWid, { silent: true }).then((res) => {
      if (!active || seq !== depCheckSeqRef.current) return;
      setDepCheckState({
        workshopId: normalizedWid,
        manualChecking: false,
        completed: true,
        result: res,
      });
    });
    return () => {
      active = false;
    };
  }, [canAutoCheck, normalizedWid, onCheckDependencies]);

  const effectiveDependencies = useMemo<WorkshopDependency[]>(() => {
    if (
      normalizedWid &&
      depCheckState?.workshopId === normalizedWid &&
      depCheckState.result
    ) {
      return depCheckState.result.dependencies;
    }
    return fallbackDependencies;
  }, [normalizedWid, depCheckState, fallbackDependencies]);

  const isCheckingDeps = Boolean(
    normalizedWid &&
      onCheckDependencies &&
      (depCheckState?.workshopId === normalizedWid
        ? depCheckState.manualChecking || !depCheckState.completed
        : canAutoCheck),
  );

  const checkedResult =
    normalizedWid && depCheckState?.workshopId === normalizedWid ? depCheckState.result : null;

  const triggerManualCheck = useCallback(() => {
    if (!normalizedWid || !onCheckDependencies) return;
    const seq = ++depCheckSeqRef.current;
    setDepCheckState((prev) => ({
      workshopId: normalizedWid,
      manualChecking: true,
      completed: prev?.workshopId === normalizedWid ? prev.completed : false,
      result: prev?.workshopId === normalizedWid ? prev.result : null,
    }));
    void onCheckDependencies(normalizedWid, { silent: false }).then((res) => {
      if (seq !== depCheckSeqRef.current) return;
      setDepCheckState((prev) =>
        prev?.workshopId === normalizedWid
          ? {
              workshopId: normalizedWid,
              manualChecking: false,
              completed: true,
              result: res ?? prev.result,
            }
          : prev,
      );
    });
  }, [normalizedWid, onCheckDependencies]);

  return {
    effectiveDependencies,
    isCheckingDeps,
    checkedResult,
    triggerManualCheck,
  };
}

export type AddonByWorkshopIdMap = ReadonlyMap<string, AddonSummary>;
