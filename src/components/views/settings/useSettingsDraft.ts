import { useCallback, useEffect, useRef, useState } from 'react';
import { dequal } from 'dequal';
import { useTranslation } from 'react-i18next';
import { MIN_MAX_FILENAME_LENGTH, type AppConfig } from '../../../api/ipc';
import { isValidMaxFilenameLength, normalizeRenameRules } from '../../../utils/format';

export function normalizeFilterConfigForDirtyCheck(f: AppConfig['filter']): AppConfig['filter'] {
  const { localWorkingDir, ...rest } = f;
  return {
    ...rest,
    localWorkingDir: localWorkingDir ?? null,
  };
}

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
      const normalize = (cfg: AppConfig): AppConfig => {
        const {
          gameExePath,
          catalogServerUrl,
          filter,
          renameRules,
          useIdiomaticWeaponNames,
          ...rest
        } = cfg;
        return {
          ...rest,
          gameExePath: gameExePath ?? null,
          catalogServerUrl: catalogServerUrl ?? null,
          renameRules: normalizeRenameRules(renameRules, hostOs),
          useIdiomaticWeaponNames: useIdiomaticWeaponNames ?? true,
          filter: normalizeFilterConfigForDirtyCheck(filter),
        };
      };
      return dequal(normalize(a), normalize(b));
    },
    [hostOs],
  );

  const updateDraft = useCallback(
    (updater: (curr: AppConfig) => AppConfig) => {
      setDraft((prev) => updater(prev ?? config));
    },
    [config],
  );

  const discardDraft = useCallback(() => {
    setDraft(null);
  }, []);

  const dirty = draft !== null && !configsEqual(draft, config);
  const pathsChanged =
    effective.loadingDir !== config.loadingDir || effective.workshopDir !== config.workshopDir;

  const [saveBarMounted, setSaveBarMounted] = useState(dirty);
  const [lastPathsChanged, setLastPathsChanged] = useState(pathsChanged);

  if (dirty && !saveBarMounted) {
    setSaveBarMounted(true);
  }
  if (dirty && pathsChanged !== lastPathsChanged) {
    setLastPathsChanged(pathsChanged);
  }

  useEffect(() => {
    if (dirty || !saveBarMounted) return;
    const timer = window.setTimeout(() => {
      setSaveBarMounted(false);
    }, 180);
    return () => window.clearTimeout(timer);
  }, [dirty, saveBarMounted]);

  const maxFilenameLengthError = !isValidMaxFilenameLength(
    effective.renameRules.maxFilenameLength,
  );

  const handleSave = useCallback(async () => {
    if (!dirty || busy || filterStatusBusy) return;
    if (maxFilenameLengthError) {
      onNotify(
        t('settings.maxFilenameLengthTooSmall', { min: MIN_MAX_FILENAME_LENGTH }),
        'error',
      );
      return;
    }
    const savedDraft = draft;
    const payload: AppConfig = {
      ...effective,
      renameRules: normalizeRenameRules(effective.renameRules, hostOs),
    };
    const ok = await onSaveConfig(payload, pathsChanged);
    if (ok) {
      setDraft((curr) => (curr === savedDraft ? null : curr));
    }
  }, [
    busy,
    dirty,
    draft,
    effective,
    filterStatusBusy,
    hostOs,
    maxFilenameLengthError,
    onNotify,
    onSaveConfig,
    pathsChanged,
    t,
  ]);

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
    async ({
      nextConfig,
      blocked = false,
      skipIfEqual = true,
      mergeSaved,
    }: SavePartialDraftOptions): Promise<AppConfig | null> => {
      if (skipIfEqual && configsEqual(nextConfig, config)) {
        return config;
      }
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
      enableHotplug: saved.enableHotplug,
      enableLiveHotplug: saved.enableLiveHotplug,
      inheritSteamLaunchArgs: saved.inheritSteamLaunchArgs,
      gameExePath: saved.gameExePath,
      gameLaunchArgs: saved.gameLaunchArgs,
    }),
    [],
  );

  const flushGameDraft = useCallback(async (): Promise<AppConfig | null> => {
    if (!draft) return config;
    return savePartialDraft({
      nextConfig: {
        ...config,
        enableHotplug: draft.enableHotplug,
        enableLiveHotplug: draft.enableLiveHotplug,
        inheritSteamLaunchArgs: draft.inheritSteamLaunchArgs,
        gameExePath: draft.gameExePath ?? null,
        gameLaunchArgs: draft.gameLaunchArgs,
      },
      blocked: busy || filterStatusBusy || gameBusy,
      mergeSaved: mergeGameFields,
    });
  }, [busy, config, draft, filterStatusBusy, gameBusy, mergeGameFields, savePartialDraft]);

  const setHotplugEnabled = useCallback(
    async (enabled: boolean): Promise<boolean> => {
      const saved = await savePartialDraft({
        nextConfig: {
          ...config,
          enableHotplug: enabled,
          enableLiveHotplug: effective.enableLiveHotplug,
          inheritSteamLaunchArgs: effective.inheritSteamLaunchArgs,
          gameExePath: effective.gameExePath ?? null,
          gameLaunchArgs: effective.gameLaunchArgs,
        },
        blocked: busy || filterStatusBusy || gameBusy,
        skipIfEqual: false,
        mergeSaved: mergeGameFields,
      });
      return saved !== null;
    },
    [busy, config, effective, filterStatusBusy, gameBusy, mergeGameFields, savePartialDraft],
  );

  const saveFilterDraftFirst = useCallback(async (): Promise<AppConfig | null> => {
    if (busy || filterStatusBusy) return null;
    if (!draft) return config;
    const savedFilterDraft = draft.filter;
    return savePartialDraft({
      nextConfig: { ...config, filter: savedFilterDraft },
      blocked: false,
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
    onRegisterFlushGameDraft?.(async () => {
      const saved = await flushGameDraftRef.current();
      return saved !== null;
    });
    return () => onRegisterFlushGameDraft?.(null);
  }, [onRegisterFlushGameDraft]);

  const gameDirty =
    draft !== null &&
    (draft.enableHotplug !== config.enableHotplug ||
      draft.enableLiveHotplug !== config.enableLiveHotplug ||
      draft.inheritSteamLaunchArgs !== config.inheritSteamLaunchArgs ||
      (draft.gameExePath ?? null) !== (config.gameExePath ?? null) ||
      draft.gameLaunchArgs !== config.gameLaunchArgs);

  const filterDirty =
    draft !== null &&
    !dequal(
      normalizeFilterConfigForDirtyCheck(draft.filter),
      normalizeFilterConfigForDirtyCheck(config.filter),
    );

  return {
    draft,
    effective,
    dirty,
    gameDirty,
    filterDirty,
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
