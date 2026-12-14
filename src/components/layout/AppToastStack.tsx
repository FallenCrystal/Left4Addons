import { useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { AlertTriangle, RefreshCw } from 'lucide-react';
import type { AddonSummary } from '../../api/ipc';
import { useContentFilterContext } from '../../state/ContentFilterContext';
import type { AppController } from '../../state/useAppController';
import { formatRedactedAddonLabel, isLinkedWorkshopTitleRedacted } from '../../utils/contentFilter';
import { formatAddonDisplayName } from '../../utils/format';
import { PersistentToast, Snackbar } from '../m3/primitives';

export interface AppToastStackProps {
  ctrl: AppController;
  addonsByWid: ReadonlyMap<string, AddonSummary>;
  uniqueMissingDeps: { workshopId: string; title?: string }[];
  onChooseMissingDepsInTasks: () => void;
}

export function AppToastStack({
  ctrl,
  addonsByWid,
  uniqueMissingDeps,
  onChooseMissingDepsInTasks,
}: AppToastStackProps) {
  const { t } = useTranslation();
  const filterCtx = useContentFilterContext();

  const missingDepsToastMessage = useMemo(() => {
    if (ctrl.missingDependencyPrompts.length === 0) return '';
    if (ctrl.missingDependencyPrompts.length === 1) {
      const prompt = ctrl.missingDependencyPrompts[0];
      const parentLocal = addonsByWid.get(prompt.parentWorkshopId);
      const namePref = ctrl.snapshot?.config.addonNamePreference ?? 'workshop_title';
      const parentRedacted = isLinkedWorkshopTitleRedacted(
        prompt.parentWorkshopId,
        parentLocal,
        prompt.parentTitle,
        filterCtx,
      );
      const safeParentLabel = parentRedacted
        ? formatRedactedAddonLabel(prompt.parentWorkshopId, t)
        : prompt.parentTitle?.trim() ||
          (parentLocal
            ? formatAddonDisplayName(parentLocal, namePref)
            : `#${prompt.parentWorkshopId}`);
      return t('toast.missingDepsSingle', {
        title: safeParentLabel,
        count: prompt.dependencies.length,
      });
    }
    return t('toast.missingDepsMulti', {
      count: uniqueMissingDeps.length,
      parents: ctrl.missingDependencyPrompts.length,
    });
  }, [
    addonsByWid,
    ctrl.missingDependencyPrompts,
    ctrl.snapshot?.config.addonNamePreference,
    filterCtx,
    t,
    uniqueMissingDeps.length,
  ]);

  return (
    <div className="md-toast-stack">
      <PersistentToast
        open={ctrl.hotplugReloadToastOpen}
        icon={<RefreshCw size={16} />}
        message={t('priority.toastHotplugConnectedReloadPrompt')}
        actions={[
          {
            label: t('priority.reloadAddons'),
            variant: 'primary',
            disabled: ctrl.gameBusy,
            onClick: () => {
              void ctrl.syncGameHotplug(true);
            },
          },
          {
            label: t('priority.reloadLater'),
            variant: 'subtle',
            onClick: ctrl.dismissHotplugReloadToast,
          },
        ]}
        onClose={ctrl.dismissHotplugReloadToast}
      />
      <PersistentToast
        open={ctrl.missingDepsToastOpen}
        icon={<AlertTriangle size={16} />}
        message={missingDepsToastMessage}
        actions={[
          {
            label: t('toast.chooseInTasks'),
            variant: 'primary',
            onClick: () => {
              onChooseMissingDepsInTasks();
              ctrl.dismissMissingDepsToast();
            },
          },
          {
            label: t('toast.downloadAll'),
            variant: 'primary',
            onClick: () => {
              ctrl.downloadMissingDependencies(
                uniqueMissingDeps.map((dep) => {
                  const depLocal = addonsByWid.get(dep.workshopId);
                  const redacted = isLinkedWorkshopTitleRedacted(
                    dep.workshopId,
                    depLocal,
                    dep.title,
                    filterCtx,
                  );
                  return {
                    workshopId: dep.workshopId,
                    title: redacted ? undefined : dep.title,
                  };
                }),
              );
            },
          },
          {
            label: t('toast.ignoreDeps'),
            variant: 'subtle',
            onClick: () => ctrl.ignoreMissingDependencies(),
          },
        ]}
        onClose={ctrl.dismissMissingDepsToast}
      />
      <Snackbar item={ctrl.snackbar} onClose={ctrl.dismissSnackbar} />
    </div>
  );
}
