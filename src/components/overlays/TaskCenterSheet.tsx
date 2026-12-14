import { useId, useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { Activity, RefreshCw } from 'lucide-react';
import type {
  AddonNamePreference,
  AddonSummary,
  SyncReport,
  TaskRecord,
  WorkshopDependency,
} from '../../api/ipc';
import { useContentFilterContext } from '../../state/ContentFilterContext';
import type { LiveDownloadState, MissingDependencyPrompt } from '../../state/useAppController';
import {
  formatFilteredAddonTitle,
  formatRedactedAddonLabel,
  isLinkedWorkshopTitleRedacted,
} from '../../utils/contentFilter';
import { formatAddonDisplayName } from '../../utils/format';
import { Button, EmptyState, SideSheet, Tabs } from '../m3/primitives';
import { MissingDepsSection } from './tasks/MissingDepsSection';
import { SyncReportTab } from './tasks/SyncReportTab';
import { TaskQueueSections } from './tasks/TaskQueueSections';

export interface TaskCenterSheetProps {
  open: boolean;
  tab: 'queue' | 'sync';
  onTabChange: (tab: 'queue' | 'sync') => void;
  onClose: () => void;
  addons: AddonSummary[];
  namePreference?: AddonNamePreference;
  tasks: TaskRecord[];
  liveDownloads: Record<string, LiveDownloadState>;
  missingDependencyPrompts?: MissingDependencyPrompt[];
  syncReport: SyncReport | null;
  syncing: boolean;
  busy: boolean;
  onSync: () => void;
  onCancelDownload: (workshopId: string) => void;
  onClearTask: (taskId: string) => Promise<boolean> | void;
  onClearFinishedTasks: () => Promise<number> | void;
  onDownloadItem: (workshopId: string, title?: string) => void;
  onDownloadMissingDependencies?: (items: { workshopId: string; title?: string }[]) => void;
  onIgnoreMissingDependencies?: (parentWorkshopId?: string, depWorkshopId?: string) => void;
  onUpdateItem: (workshopId: string, title?: string) => void;
  onSafeDeleteObsolete: (workshopId: string) => void;
}

export function TaskCenterSheet({
  open,
  tab,
  onTabChange,
  onClose,
  addons,
  namePreference = 'workshop_title',
  tasks,
  liveDownloads,
  missingDependencyPrompts = [],
  syncReport,
  syncing,
  busy,
  onSync,
  onCancelDownload,
  onClearTask,
  onClearFinishedTasks,
  onDownloadItem,
  onDownloadMissingDependencies,
  onIgnoreMissingDependencies,
  onUpdateItem,
  onSafeDeleteObsolete,
}: TaskCenterSheetProps) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();
  const tabsId = useId();
  const activeList = Object.values(liveDownloads);

  const { addonsById, addonsByWid } = useMemo(() => {
    const byId = new Map<string, AddonSummary>();
    const byWid = new Map<string, AddonSummary>();
    for (const a of addons) {
      byId.set(a.id, a);
      if (a.workshopId) byWid.set(a.workshopId, a);
    }
    return { addonsById: byId, addonsByWid: byWid };
  }, [addons]);

  const findAddon = (wid: string, addonId?: string) =>
    (addonId ? addonsById.get(addonId) : undefined) ?? addonsByWid.get(wid);

  const resolveSafeWidTitle = (wid: string, rawFallback?: string | null, addonId?: string) => {
    const found = findAddon(wid, addonId);
    if (isLinkedWorkshopTitleRedacted(wid, found, rawFallback ?? undefined, filterCtx)) {
      return formatRedactedAddonLabel(wid, t);
    }
    return found ? rawFallback?.trim() || formatAddonDisplayName(found, namePreference) : rawFallback?.trim() || undefined;
  };

  const addonLabel = (wid: string) => {
    const found = addonsByWid.get(wid);
    if (isLinkedWorkshopTitleRedacted(wid, found, undefined, filterCtx)) {
      return formatRedactedAddonLabel(wid, t);
    }
    return found ? formatFilteredAddonTitle(found, namePreference, filterCtx, t) : undefined;
  };

  const safeTitleHint = (wid: string, rawHint?: string | null) =>
    isLinkedWorkshopTitleRedacted(wid, addonsByWid.get(wid), rawHint ?? undefined, filterCtx)
      ? undefined
      : rawHint?.trim() || undefined;

  const activeTasksByWid = useMemo(() => {
    const map = new Map<string, TaskRecord>();
    for (const task of tasks) {
      if (task.kind === 'download' && (task.status === 'running' || task.status === 'queued') && !map.has(task.targetId)) {
        map.set(task.targetId, task);
      }
    }
    return map;
  }, [tasks]);

  const historyTasks = useMemo(() => {
    const activeTaskIds = new Set(activeList.map((dl) => dl.taskId));
    const activeWids = new Set(activeList.map((dl) => dl.workshopId));
    return tasks.filter(
      (task) =>
        !activeTaskIds.has(task.id) &&
        !(task.kind === 'download' && (task.status === 'running' || task.status === 'queued') && activeWids.has(task.targetId)),
    );
  }, [tasks, activeList]);

  const allMissingDeps = useMemo(() => {
    const seen = new Set<string>();
    const list: WorkshopDependency[] = [];
    for (const prompt of missingDependencyPrompts) {
      for (const dep of prompt.dependencies) {
        if (!seen.has(dep.workshopId)) {
          seen.add(dep.workshopId);
          list.push(dep);
        }
      }
    }
    return list;
  }, [missingDependencyPrompts]);

  const syncIssueCount = syncReport
    ? syncReport.updatesAvailable.length +
      syncReport.removedUpstream.length +
      syncReport.obsoleteDependencies.length +
      syncReport.dependencyDiffs.length +
      syncReport.collectionDiffs.length +
      syncReport.warnings.length
    : undefined;

  return (
    <SideSheet
      open={open}
      title={t('nav.tasks')}
      onClose={onClose}
      headerTrailing={
        <Button
          variant="tonal"
          size="sm"
          disabled={syncing}
          icon={<RefreshCw size={14} className={syncing ? 'md-spin' : undefined} />}
          onClick={onSync}
        >
          {t('nav.sync')}
        </Button>
      }
    >
      <Tabs
        compact
        idPrefix={tabsId}
        value={tab}
        onChange={onTabChange}
        tabs={[
          { value: 'queue', label: t('tasks.queue'), count: activeList.length + historyTasks.length + allMissingDeps.length },
          { value: 'sync', label: t('tasks.syncReport'), count: syncIssueCount },
        ]}
      />

      <div
        className="md-sheet-body"
        role="tabpanel"
        id={`${tabsId}-panel-${tab}`}
        aria-labelledby={`${tabsId}-tab-${tab}`}
      >
        {tab === 'queue' ? (
          activeList.length === 0 && historyTasks.length === 0 && missingDependencyPrompts.length === 0 ? (
            <EmptyState icon={<Activity size={24} />} title={t('tasks.emptyTasks')} />
          ) : (
            <>
              <MissingDepsSection
                missingDependencyPrompts={missingDependencyPrompts}
                allMissingDeps={allMissingDeps}
                resolveSafeWidTitle={resolveSafeWidTitle}
                safeTitleHint={safeTitleHint}
                onDownloadItem={onDownloadItem}
                onDownloadMissingDependencies={onDownloadMissingDependencies}
                onIgnoreMissingDependencies={onIgnoreMissingDependencies}
              />
              <TaskQueueSections
                activeList={activeList}
                activeTasksByWid={activeTasksByWid}
                historyTasks={historyTasks}
                resolveSafeWidTitle={resolveSafeWidTitle}
                onCancelDownload={onCancelDownload}
                onClearTask={onClearTask}
                onClearFinishedTasks={onClearFinishedTasks}
              />
            </>
          )
        ) : (
          <SyncReportTab
            syncReport={syncReport}
            syncing={syncing}
            busy={busy}
            addonsByWid={addonsByWid}
            liveDownloads={liveDownloads}
            resolveSafeWidTitle={resolveSafeWidTitle}
            addonLabel={addonLabel}
            safeTitleHint={safeTitleHint}
            onSync={onSync}
            onDownloadItem={onDownloadItem}
            onUpdateItem={onUpdateItem}
            onSafeDeleteObsolete={onSafeDeleteObsolete}
          />
        )}
      </div>
    </SideSheet>
  );
}
