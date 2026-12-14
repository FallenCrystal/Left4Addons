import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Download, X } from 'lucide-react';
import type { WorkshopDependency } from '../../../api/ipc';
import type { MissingDependencyPrompt } from '../../../state/useAppController';
import { Button, Checkbox, IconButton } from '../../m3/primitives';

export interface MissingDepsSectionProps {
  missingDependencyPrompts: MissingDependencyPrompt[];
  allMissingDeps: WorkshopDependency[];
  resolveSafeWidTitle: (
    wid: string,
    rawFallback?: string | null,
    addonId?: string,
  ) => string | undefined;
  safeTitleHint: (wid: string, rawHint?: string | null) => string | undefined;
  onDownloadItem: (workshopId: string, title?: string) => void;
  onDownloadMissingDependencies?: (items: { workshopId: string; title?: string }[]) => void;
  onIgnoreMissingDependencies?: (parentWorkshopId?: string, depWorkshopId?: string) => void;
}

export function MissingDepsSection({
  missingDependencyPrompts,
  allMissingDeps,
  resolveSafeWidTitle,
  safeTitleHint,
  onDownloadItem,
  onDownloadMissingDependencies,
  onIgnoreMissingDependencies,
}: MissingDepsSectionProps) {
  const { t } = useTranslation();
  const [unselectedDepKeys, setUnselectedDepKeys] = useState<Set<string>>(() => new Set());

  const activePromptDepKeys = useMemo(() => {
    const keys = new Set<string>();
    for (const prompt of missingDependencyPrompts) {
      for (const dep of prompt.dependencies) {
        keys.add(`${prompt.parentWorkshopId}:${dep.workshopId}`);
      }
    }
    return keys;
  }, [missingDependencyPrompts]);

  if (unselectedDepKeys.size > 0) {
    let hasStaleKey = false;
    for (const key of unselectedDepKeys) {
      if (!activePromptDepKeys.has(key)) {
        hasStaleKey = true;
        break;
      }
    }
    if (hasStaleKey) {
      setUnselectedDepKeys((prev) => {
        const next = new Set<string>();
        for (const key of prev) {
          if (activePromptDepKeys.has(key)) {
            next.add(key);
          }
        }
        return next;
      });
    }
  }

  if (missingDependencyPrompts.length === 0) return null;

  const toggleDepSelection = (parentWid: string, depWid: string, checked: boolean) => {
    const key = `${parentWid}:${depWid}`;
    setUnselectedDepKeys((prev) => {
      if (checked) {
        if (!prev.has(key)) return prev;
        const next = new Set(prev);
        next.delete(key);
        return next;
      }
      if (prev.has(key)) return prev;
      const next = new Set(prev);
      next.add(key);
      return next;
    });
  };

  const triggerMissingDepsDownload = (deps: WorkshopDependency[]) => {
    const targets = deps.map((dep) => ({
      workshopId: dep.workshopId,
      title: safeTitleHint(dep.workshopId, dep.title),
    }));
    if (targets.length === 0) return;
    if (onDownloadMissingDependencies) {
      onDownloadMissingDependencies(targets);
    } else {
      for (const target of targets) {
        onDownloadItem(target.workshopId, target.title);
      }
    }
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
      <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
        <div className="l4a-row-wrap" style={{ gap: 6 }}>
          <span className="md-label-medium" style={{ color: 'var(--md-sys-color-tertiary)' }}>
            {t('tasks.missingDeps')}
          </span>
          <span className="md-pill" data-tone="tertiary">
            {allMissingDeps.length}
          </span>
        </div>
        {missingDependencyPrompts.length > 1 && (
          <div className="l4a-row-wrap" style={{ gap: 4 }}>
            <Button
              variant="tonal"
              size="sm"
              icon={<Download size={13} />}
              onClick={() => triggerMissingDepsDownload(allMissingDeps)}
            >
              {t('tasks.downloadAll', { count: allMissingDeps.length })}
            </Button>
            <Button
              variant="text"
              size="sm"
              onClick={() => onIgnoreMissingDependencies?.()}
            >
              {t('tasks.ignoreAll')}
            </Button>
          </div>
        )}
      </div>

      {missingDependencyPrompts.map((prompt) => {
        const parentLabel =
          resolveSafeWidTitle(prompt.parentWorkshopId, prompt.parentTitle) ??
          `#${prompt.parentWorkshopId}`;
        const selectedDeps = prompt.dependencies.filter(
          (dep) => !unselectedDepKeys.has(`${prompt.parentWorkshopId}:${dep.workshopId}`),
        );
        return (
          <div key={prompt.parentWorkshopId} className="l4a-list">
            <div className="l4a-list-header">
              <div className="l4a-list-main" style={{ gap: 2 }}>
                <span className="md-title-small l4a-truncate">
                  {t('tasks.missingDepsFor', { title: parentLabel })}
                </span>
                {parentLabel !== `#${prompt.parentWorkshopId}` && (
                  <span
                    className="md-body-small md-mono"
                    style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                  >
                    #{prompt.parentWorkshopId}
                  </span>
                )}
              </div>
              <div className="l4a-row-wrap" style={{ gap: 6 }}>
                {selectedDeps.length > 0 && selectedDeps.length < prompt.dependencies.length && (
                  <Button
                    variant="tonal"
                    size="sm"
                    icon={<Download size={13} />}
                    onClick={() => triggerMissingDepsDownload(selectedDeps)}
                  >
                    {t('tasks.downloadSelected', { count: selectedDeps.length })}
                  </Button>
                )}
                <Button
                  variant="filled"
                  size="sm"
                  icon={<Download size={13} />}
                  onClick={() => triggerMissingDepsDownload(prompt.dependencies)}
                >
                  {t('tasks.downloadAll', { count: prompt.dependencies.length })}
                </Button>
                <Button
                  variant="text"
                  size="sm"
                  onClick={() => onIgnoreMissingDependencies?.(prompt.parentWorkshopId)}
                >
                  {t('tasks.ignoreAll')}
                </Button>
              </div>
            </div>

            {prompt.dependencies.map((dep) => {
              const isChecked = !unselectedDepKeys.has(
                `${prompt.parentWorkshopId}:${dep.workshopId}`,
              );
              const depLabel =
                resolveSafeWidTitle(dep.workshopId, dep.title) ?? `#${dep.workshopId}`;
              return (
                <div
                  key={dep.workshopId}
                  className="l4a-list-row"
                  style={{ minHeight: 50, cursor: 'default' }}
                >
                  <Checkbox
                    checked={isChecked}
                    onChange={(next) =>
                      toggleDepSelection(prompt.parentWorkshopId, dep.workshopId, next)
                    }
                    label={depLabel}
                  />
                  <div className="l4a-list-main">
                    <span className="md-title-small l4a-truncate">{depLabel}</span>
                    <span
                      className="md-body-small md-mono"
                      style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                    >
                      #{dep.workshopId}
                    </span>
                  </div>
                  <div className="l4a-list-trailing">
                    <Button
                      variant="tonal"
                      size="sm"
                      icon={<Download size={13} />}
                      onClick={() => triggerMissingDepsDownload([dep])}
                    >
                      {t('common.download')}
                    </Button>
                    {onIgnoreMissingDependencies && (
                      <IconButton
                        size="sm"
                        label={t('tasks.ignoreSingle')}
                        onClick={() =>
                          onIgnoreMissingDependencies(prompt.parentWorkshopId, dep.workshopId)
                        }
                      >
                        <X size={15} />
                      </IconButton>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        );
      })}
    </div>
  );
}
