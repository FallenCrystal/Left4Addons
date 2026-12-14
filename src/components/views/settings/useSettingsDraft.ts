import { useCallback, useEffect, useRef, useState } from 'react';
import { dequal } from 'dequal';
import { useTranslation } from 'react-i18next';
import { MIN_MAX_FILENAME_LENGTH, type AppConfig } from '../../../api/ipc';
import { isValidMaxFilenameLength, normalizeRenameRules } from '../../../utils/format';

export const normalizeFilterConfigForDirtyCheck = (f: AppConfig['filter']): AppConfig['filter'] => ({
  ...f,
  localWorkingDir: f.localWorkingDir ?? null,
});

export interface SavePartialDraftOptions {
  nextConfig: AppConfig;
  blocked?: boolean;
  skipIfEqual?: boolean;
  mergeSaved: (curr: AppConfig, saved: AppConfig) => AppConfig;
}

export interface UseSettingsDraftParams {
  config: AppConfig;
  hostOs?: string;
  busy: boolean;
  filterStatusBusy: boolean;
  gameBusy: boolean;
  onSaveConfig: (next: AppConfig, forceRescan?: boolean) => Promise<AppConfig | null>;
  onNotify: (msg: string, tone?: 'default' | 'error') => void;
  onRegisterFlushGameDraft?: (fn: (() => Promise<boolean>) | null) => void;
}

const pickGameFields = (
  src: AppConfig,
  enableHotplug = src.enableHotplug,
): Pick<
  AppConfig,
  'enableHotplug' | 'enableLiveHotplug' | 'inheritSteamLaunchArgs' | 'gameExePath' | 'gameLaunchArgs'
> => ({
  enableHotplug,
  enableLiveHotplug: src.enableLiveHotplug,
  inheritSteamLaunchArgs: src.inheritSteamLaunchArgs,
  gameExePath: src.gameExePath ?? null,
  gameLaunchArgs: src.gameLaunchArgs,
});

export function useSettingsDraft({
  config,
  hostOs,
  busy,
  filterStatusBusy,
  gameBusy,
  onSaveConfig,
  onNotify,
  onRegisterFlushGameDraft,
}: UseSettingsDraftParams) {
  const { t } = useTranslation();
  const [draft, setDraft] = useState<AppConfig | null>(null);
  const effective = draft ?? config;

  const configsEqual = useCallback(
    (a: AppConfig, b: AppConfig): boolean => {
      const normalize = (cfg: AppConfig): AppConfig => ({
        ...cfg,
        gameExePath: cfg.gameExePath ?? null,
        catalogServerUrl: cfg.catalogServerUrl ?? null,
        renameRules: normalizeRenameRules(cfg.renameRules, hostOs),
        useIdiomaticWeaponNames: cfg.useIdiomaticWeaponNames ?? true,
        filter: normalizeFilterConfigForDirtyCheck(cfg.filter),
      });
      return dequal(normalize(a), normalize(b));
    },
    [hostOs],
  );

  const updateDraft = useCallback(
    (updater: (curr: AppConfig) => AppConfig) => setDraft((prev) => updater(prev ?? config)),
    [config],
  );
  const discardDraft = useCallback(() => setDraft(null), []);

  const dirty = draft !== null && !configsEqual(draft, config);
  const pathsChanged =
    effective.loadingDir !== config.loadingDir || effective.workshopDir !== config.workshopDir;

  const [saveBarMounted, setSaveBarMounted] = useState(dirty);
  const [lastPathsChanged, setLastPathsChanged] = useState(pathsChanged);
  if (dirty && !saveBarMounted) setSaveBarMounted(true);
  if (dirty && pathsChanged !== lastPathsChanged) setLastPathsChanged(pathsChanged);

  useEffect(() => {
    if (dirty || !saveBarMounted) return;
    const timer = window.setTimeout(() => setSaveBarMounted(false), 180);
    return () => window.clearTimeout(timer);
  }, [dirty, saveBarMounted]);

  const maxFilenameLengthError = !isValidMaxFilenameLength(effective.renameRules.maxFilenameLength);

  const handleSave = useCallback(async () => {
    if (!dirty || busy || filterStatusBusy) return;
    if (maxFilenameLengthError) {
      onNotify(t('settings.maxFilenameLengthTooSmall', { min: MIN_MAX_FILENAME_LENGTH }), 'error');
      return;
    }
    const savedDraft = draft;
    const ok = await onSaveConfig(
      { ...effective, renameRules: normalizeRenameRules(effective.renameRules, hostOs) },
      pathsChanged,
    );
    if (ok) setDraft((curr) => (curr === savedDraft ? null : curr));
  }, [busy, dirty, draft, effective, filterStatusBusy, hostOs, maxFilenameLengthError, onNotify, onSaveConfig, pathsChanged, t]);

  const handleSaveRef = useRef(handleSave);
  const pendingShortcutSaveRef = useRef(false);

  useEffect(() => {
    handleSaveRef.current = handleSave;
    if (pendingShortcutSaveRef.current) {
      pendingShortcutSaveRef.current = false;
      void handleSave();
    }
  }, [handleSave]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') {
        e.preventDefault();
        const active = document.activeElement;
        if (active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement) {
          pendingShortcutSaveRef.current = true;
          active.blur();
          window.setTimeout(() => {
            if (pendingShortcutSaveRef.current) {
              pendingShortcutSaveRef.current = false;
              void handleSaveRef.current();
            }
          }, 0);
        } else {
          void handleSaveRef.current();
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);

  const savePartialDraft = useCallback(
    async ({ nextConfig, blocked = false, skipIfEqual = true, mergeSaved }: SavePartialDraftOptions): Promise<AppConfig | null> => {
      if (skipIfEqual && configsEqual(nextConfig, config)) return config;
      if (blocked) return null;
      const saved = await onSaveConfig(nextConfig, false);
      if (saved) {
        setDraft((curr) => {
          if (!curr) return null;
          const merged = mergeSaved(curr, saved);
          return configsEqual(merged, saved) ? null : merged;
        });
      }
      return saved;
    },
    [config, configsEqual, onSaveConfig],
  );

  const mergeGameFields = useCallback(
    (curr: AppConfig, saved: AppConfig): AppConfig => ({
      ...curr,
      ...pickGameFields(saved),
      gameExePath: saved.gameExePath,
    }),
    [],
  );

  const flushGameDraft = useCallback(
    async (): Promise<AppConfig | null> =>
      draft
        ? savePartialDraft({
            nextConfig: { ...config, ...pickGameFields(draft) },
            blocked: busy || filterStatusBusy || gameBusy,
            mergeSaved: mergeGameFields,
          })
        : config,
    [busy, config, draft, filterStatusBusy, gameBusy, mergeGameFields, savePartialDraft],
  );

  const setHotplugEnabled = useCallback(
    async (enabled: boolean): Promise<boolean> =>
      (await savePartialDraft({
        nextConfig: { ...config, ...pickGameFields(effective, enabled) },
        blocked: busy || filterStatusBusy || gameBusy,
        skipIfEqual: false,
        mergeSaved: mergeGameFields,
      })) !== null,
    [busy, config, effective, filterStatusBusy, gameBusy, mergeGameFields, savePartialDraft],
  );

  const saveFilterDraftFirst = useCallback(async (): Promise<AppConfig | null> => {
    if (busy || filterStatusBusy) return null;
    if (!draft) return config;
    const savedFilterDraft = draft.filter;
    return savePartialDraft({
      nextConfig: { ...config, filter: savedFilterDraft },
      mergeSaved: (curr, saved) => ({
        ...curr,
        filter: curr.filter === savedFilterDraft ? saved.filter : curr.filter,
      }),
    });
  }, [busy, config, draft, filterStatusBusy, savePartialDraft]);

  const flushGameDraftRef = useRef(flushGameDraft);
  useEffect(() => {
    flushGameDraftRef.current = flushGameDraft;
  }, [flushGameDraft]);

  useEffect(() => {
    onRegisterFlushGameDraft?.(async () => (await flushGameDraftRef.current()) !== null);
    return () => onRegisterFlushGameDraft?.(null);
  }, [onRegisterFlushGameDraft]);

  return {
    draft,
    effective,
    dirty,
    gameDirty: draft !== null && !dequal(pickGameFields(draft), pickGameFields(config)),
    filterDirty:
      draft !== null &&
      !dequal(normalizeFilterConfigForDirtyCheck(draft.filter), normalizeFilterConfigForDirtyCheck(config.filter)),
    pathsChanged,
    saveBarMounted,
    lastPathsChanged,
    maxFilenameLengthError,
    updateDraft,
    discardDraft,
    handleSave,
    savePartialDraft,
    flushGameDraft,
    setHotplugEnabled,
    saveFilterDraftFirst,
  };
}
