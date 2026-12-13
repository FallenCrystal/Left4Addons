import { useCallback, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  AlertCircle,
  ArrowDown,
  ArrowUp,
  Check,
  Cpu,
  Download,
  Filter,
  FolderOpen,
  FolderSearch,
  Gamepad2,
  Palette,
  RefreshCw,
  RotateCcw,
  Shield,
  TextCursorInput,
} from 'lucide-react';
import {
  createDefaultGameInstanceStatus,
  MIN_MAX_FILENAME_LENGTH,
  type AddonId,
  type AddonSummary,
  type AppConfig,
  type FilterEvaluationTarget,
  type FilterExclusionRecord,
  type FilterItemVerdict,
  type GameInstanceStatus,
  type GameUpdateDummyPolicy,
  type HotplugSyncReport,
  type InvalidCharReplace,
  type LaunchGameRequest,
  type LocalFilterStatus,
  type SteamCapabilities,
  type UpsertFilterExclusionRequest,
} from '../../api/ipc';
import type { FilterEvaluationLogEntry } from '../../state/controller/useContentFilter';
import {
  isValidMaxFilenameLength,
  isWindowsHost,
  normalizeRenameRules,
  previewFilenameByRules,
} from '../../utils/format';
import { THEME_SEEDS, type ThemeMode, type ThemePreference } from '../../utils/theme';
import {
  Button,
  IconButton,
  SegmentedButton,
  Switch,
  TextField,
} from '../m3/primitives';
import { FilterSettingsSection } from './settings/FilterSettingsSection';
import { GameHookSettingsSection } from './settings/GameHookSettingsSection';

export type SettingsSection =
  | 'paths'
  | 'game'
  | 'bypass'
  | 'downloads'
  | 'sources'
  | 'filter'
  | 'rename'
  | 'appearance';

export interface SettingsViewProps {
  config: AppConfig;
  hostOs?: string;
  section: SettingsSection;
  onSectionChange: (section: SettingsSection) => void;
  steamCaps: SteamCapabilities | null;
  checkingSteamCaps: boolean;
  busy: boolean;
  themePref: ThemePreference;
  language: 'zh' | 'en';
  addons?: AddonSummary[];
  exclusions?: FilterExclusionRecord[];
  localFilterStatus?: LocalFilterStatus | null;
  filterStatusBusy?: boolean;
  filterEvaluationLog?: readonly FilterEvaluationLogEntry[];
  onSaveConfig: (next: AppConfig, forceRescan?: boolean) => Promise<AppConfig | null>;
  onDetectPath: () => Promise<string | null>;
  onOpenInFileManager: (path: string) => void;
  onOpenExternalUrl?: (url: string) => unknown;
  onRefreshSteamCaps: () => void;
  onChangeTheme: (pref: ThemePreference) => void;
  onChangeLanguage: (lang: 'zh' | 'en') => void;
  onNotify: (msg: string, tone?: 'default' | 'error') => void;
  onRefreshLocalFilterStatus?: () => Promise<LocalFilterStatus | null>;
  onTestLocalFilterCommand?: (
    command: string,
    workingDir?: string | null,
  ) => Promise<LocalFilterStatus | null>;
  onStartLocalFilterService?: () => Promise<LocalFilterStatus | null>;
  onStopLocalFilterService?: () => Promise<LocalFilterStatus | null>;
  onClearFilterCache?: () => Promise<number | null>;
  onRetryFailedEvaluations?: () => void;
  onEvaluateSandboxTarget?: (
    target: FilterEvaluationTarget,
  ) => Promise<FilterItemVerdict | null>;
  onUpsertFilterExclusion?: (request: UpsertFilterExclusionRequest) => Promise<boolean>;
  onDeleteFilterExclusion?: (addonId: AddonId) => Promise<boolean>;
  onSelectAddon?: (addon: AddonSummary) => void;
  gameStatus?: GameInstanceStatus;
  gameBusy?: boolean;
  lastHotplugReport?: HotplugSyncReport | null;
  onRefreshGameStatus?: (options?: { silent?: boolean }) => Promise<GameInstanceStatus | null>;
  onLaunchGame?: (request?: LaunchGameRequest) => Promise<GameInstanceStatus | null>;
  onAttachGameHook?: () => Promise<GameInstanceStatus | null>;
  onDetachGameHook?: () => Promise<GameInstanceStatus | null>;
  onSyncGameHotplug?: (forceFullReload?: boolean) => Promise<HotplugSyncReport | null>;
  onRegisterFlushGameDraft?: (fn: (() => Promise<boolean>) | null) => void;
}

const DEFAULT_GAME_STATUS = createDefaultGameInstanceStatus();

const DEFAULT_RENAME_PREVIEW_SAMPLE = {
  workshopId: '2814104912',
  groupName: 'Campaigns',
  title: '  Chernobyl： Chapter  One（v2.4）  ',
};

const NOOP_ASYNC_NULL = async () => null;
const NOOP_ASYNC_FALSE = async () => false;
const NOOP_VOID = () => {};

function normalizeFilterConfigForDirtyCheck(f: AppConfig['filter']): AppConfig['filter'] {
  const { localWorkingDir, ...rest } = f;
  return {
    ...rest,
    localWorkingDir: localWorkingDir ?? null,
  };
}

export function SettingsView({
  config,
  hostOs,
  section,
  onSectionChange,
  steamCaps,
  checkingSteamCaps,
  busy,
  themePref,
  language,
  addons = [],
  exclusions = [],
  localFilterStatus = null,
  filterStatusBusy = false,
  filterEvaluationLog = [],
  onSaveConfig,
  onDetectPath,
  onOpenInFileManager,
  onOpenExternalUrl,
  onRefreshSteamCaps,
  onChangeTheme,
  onChangeLanguage,
  onNotify,
  onRefreshLocalFilterStatus = NOOP_ASYNC_NULL,
  onTestLocalFilterCommand = NOOP_ASYNC_NULL,
  onStartLocalFilterService = NOOP_ASYNC_NULL,
  onStopLocalFilterService = NOOP_ASYNC_NULL,
  onClearFilterCache = NOOP_ASYNC_NULL,
  onRetryFailedEvaluations = NOOP_VOID,
  onEvaluateSandboxTarget = NOOP_ASYNC_NULL,
  onUpsertFilterExclusion = NOOP_ASYNC_FALSE,
  onDeleteFilterExclusion = NOOP_ASYNC_FALSE,
  onSelectAddon,
  gameStatus = DEFAULT_GAME_STATUS,
  gameBusy = false,
  lastHotplugReport = null,
  onRefreshGameStatus = NOOP_ASYNC_NULL,
  onLaunchGame = NOOP_ASYNC_NULL,
  onAttachGameHook = NOOP_ASYNC_NULL,
  onDetachGameHook = NOOP_ASYNC_NULL,
  onSyncGameHotplug = NOOP_ASYNC_NULL,
  onRegisterFlushGameDraft,
}: SettingsViewProps) {
  const { t } = useTranslation();
  const [draft, setDraft] = useState<AppConfig | null>(null);
  const [detecting, setDetecting] = useState(false);
  const [previewSample, setPreviewSample] = useState(DEFAULT_RENAME_PREVIEW_SAMPLE);

  const effective = draft ?? config;

  useEffect(() => {
    if (section === 'sources' && !steamCaps && !checkingSteamCaps) {
      onRefreshSteamCaps();
    }
  }, [section, steamCaps, checkingSteamCaps, onRefreshSteamCaps]);

  useEffect(() => {
    if (section === 'game') {
      void onRefreshGameStatus({ silent: true });
    }
  }, [section, onRefreshGameStatus]);

  const sections: { id: SettingsSection; label: string; icon: typeof FolderSearch }[] = [
    { id: 'paths', label: t('settings.sections.paths'), icon: FolderSearch },
    { id: 'game', label: t('settings.sections.game'), icon: Gamepad2 },
    { id: 'bypass', label: t('settings.sections.bypass'), icon: Shield },
    { id: 'downloads', label: t('settings.sections.downloads'), icon: Download },
    { id: 'sources', label: t('settings.sections.sources'), icon: Cpu },
    { id: 'filter', label: t('settings.sections.filter'), icon: Filter },
    { id: 'rename', label: t('settings.sections.rename'), icon: TextCursorInput },
    { id: 'appearance', label: t('settings.sections.appearance'), icon: Palette },
  ];

  const isWindows = isWindowsHost(hostOs);

  const normalizeConfigForDirtyCheck = useCallback(
    (cfg: AppConfig): AppConfig => {
      const { gameExePath, catalogServerUrl, filter, renameRules, ...rest } = cfg;
      return {
        ...rest,
        gameExePath: gameExePath ?? null,
        catalogServerUrl: catalogServerUrl ?? null,
        renameRules: normalizeRenameRules(renameRules, hostOs),
        filter: normalizeFilterConfigForDirtyCheck(filter),
      };
    },
    [hostOs],
  );

  const updateDraft = (updater: (curr: AppConfig) => AppConfig) => {
    setDraft((prev) => updater(prev ?? config));
  };

  const dirty =
    draft !== null &&
    JSON.stringify(normalizeConfigForDirtyCheck(draft)) !==
      JSON.stringify(normalizeConfigForDirtyCheck(config));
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

  const flushGameDraft = useCallback(async (): Promise<AppConfig | null> => {
    if (!draft) return config;
    const nextConfig: AppConfig = {
      ...config,
      enableHotplug: draft.enableHotplug,
      enableLiveHotplug: draft.enableLiveHotplug,
      inheritSteamLaunchArgs: draft.inheritSteamLaunchArgs,
      gameExePath: draft.gameExePath ?? null,
      gameLaunchArgs: draft.gameLaunchArgs,
    };
    if (
      JSON.stringify(normalizeConfigForDirtyCheck(nextConfig)) ===
      JSON.stringify(normalizeConfigForDirtyCheck(config))
    ) {
      return config;
    }
    if (busy || filterStatusBusy || gameBusy) return null;
    const saved = await onSaveConfig(nextConfig, false);
    if (saved) {
      setDraft((curr) => {
        if (!curr) return null;
        const merged: AppConfig = {
          ...curr,
          enableHotplug: saved.enableHotplug,
          enableLiveHotplug: saved.enableLiveHotplug,
          inheritSteamLaunchArgs: saved.inheritSteamLaunchArgs,
          gameExePath: saved.gameExePath,
          gameLaunchArgs: saved.gameLaunchArgs,
        };
        return JSON.stringify(normalizeConfigForDirtyCheck(merged)) ===
          JSON.stringify(normalizeConfigForDirtyCheck(saved))
          ? null
          : merged;
      });
    }
    return saved;
  }, [
    busy,
    config,
    draft,
    filterStatusBusy,
    gameBusy,
    normalizeConfigForDirtyCheck,
    onSaveConfig,
  ]);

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

  const handleDetect = async () => {
    setDetecting(true);
    try {
      const detected = await onDetectPath();
      if (detected) {
        const sep = detected.includes('\\') ? '\\' : '/';
        const normalized = detected.replace(/[\\/]+$/, '');
        updateDraft((prev) => ({
          ...prev,
          loadingDir: normalized,
          workshopDir: `${normalized}${sep}workshop`,
        }));
        onNotify(t('settings.detected'));
      } else {
        onNotify(t('settings.notDetected'), 'error');
      }
    } finally {
      setDetecting(false);
    }
  };

  const moveProvider = (idx: number, delta: -1 | 1) => {
    const nextIdx = idx + delta;
    if (nextIdx < 0 || nextIdx >= effective.sourceOrder.length) return;
    updateDraft((prev) => {
      const list = [...prev.sourceOrder];
      const [item] = list.splice(idx, 1);
      list.splice(nextIdx, 0, item);
      return { ...prev, sourceOrder: list };
    });
  };

  const effectiveRenameRules = normalizeRenameRules(effective.renameRules, hostOs);
  const previewSampleModified =
    previewSample.title !== DEFAULT_RENAME_PREVIEW_SAMPLE.title ||
    previewSample.workshopId !== DEFAULT_RENAME_PREVIEW_SAMPLE.workshopId ||
    previewSample.groupName !== DEFAULT_RENAME_PREVIEW_SAMPLE.groupName;

  const renameSample = previewFilenameByRules(
    effectiveRenameRules,
    {
      workshopId: previewSample.workshopId.trim() || undefined,
      groupName: previewSample.groupName.trim() || undefined,
      title: previewSample.title,
    },
    { baseDir: effective.loadingDir },
  );

  return (
    <div className="l4a-view l4a-settings-view">
      <header className="l4a-view-header">
        <h1 className="md-headline-small">{t('nav.settings')}</h1>
      </header>

      <div className="l4a-settings-layout">
        <nav className="l4a-settings-nav" aria-label={t('settings.navLabel')}>
          {sections.map((item) => {
            const Icon = item.icon;
            return (
              <button
                key={item.id}
                type="button"
                className="l4a-settings-nav-item"
                data-active={section === item.id ? 'true' : 'false'}
                onClick={() => onSectionChange(item.id)}
              >
                <Icon size={18} />
                <span>{item.label}</span>
              </button>
            );
          })}
        </nav>

        <div className="l4a-settings-pane">
          {section === 'paths' && (
            <section className="l4a-section-card">
              <TextField
                label={t('settings.loadingDir')}
                value={effective.loadingDir}
                onChange={(e) => updateDraft((d) => ({ ...d, loadingDir: e.target.value }))}
                trailing={
                  <div className="l4a-row-wrap" style={{ gap: 4, flexWrap: 'nowrap' }}>
                    {config.loadingDir && (
                      <IconButton
                        size="sm"
                        label={t('common.openFolder')}
                        onClick={() => onOpenInFileManager(config.loadingDir)}
                      >
                        <FolderOpen size={15} />
                      </IconButton>
                    )}
                    <Button
                      variant="tonal"
                      size="sm"
                      disabled={detecting}
                      onClick={() => void handleDetect()}
                    >
                      {t('settings.autoDetect')}
                    </Button>
                  </div>
                }
              />
              <TextField
                label={t('settings.workshopDir')}
                value={effective.workshopDir}
                onChange={(e) => updateDraft((d) => ({ ...d, workshopDir: e.target.value }))}
                trailing={
                  config.workshopDir ? (
                    <IconButton
                      size="sm"
                      label={t('common.openFolder')}
                      onClick={() => onOpenInFileManager(config.workshopDir)}
                    >
                      <FolderOpen size={15} />
                    </IconButton>
                  ) : undefined
                }
              />
            </section>
          )}

          {section === 'game' && (
            <GameHookSettingsSection
              effectiveConfig={effective}
              dirty={
                draft !== null &&
                (draft.enableHotplug !== config.enableHotplug ||
                  draft.enableLiveHotplug !== config.enableLiveHotplug ||
                  draft.inheritSteamLaunchArgs !== config.inheritSteamLaunchArgs ||
                  (draft.gameExePath ?? null) !== (config.gameExePath ?? null) ||
                  draft.gameLaunchArgs !== config.gameLaunchArgs)
              }
              busy={busy || filterStatusBusy}
              gameStatus={gameStatus}
              gameBusy={gameBusy}
              lastHotplugReport={lastHotplugReport}
              onUpdateConfig={updateDraft}
              onSetHotplugEnabled={async (enabled) => {
                if (busy || filterStatusBusy || gameBusy) return false;
                const saved = await onSaveConfig(
                  {
                    ...config,
                    enableHotplug: enabled,
                    enableLiveHotplug: effective.enableLiveHotplug,
                    inheritSteamLaunchArgs: effective.inheritSteamLaunchArgs,
                    gameExePath: effective.gameExePath ?? null,
                    gameLaunchArgs: effective.gameLaunchArgs,
                  },
                  false,
                );
                if (!saved) {
                  return false;
                }
                setDraft((curr) => {
                  if (!curr) return null;
                  const merged: AppConfig = {
                    ...curr,
                    enableHotplug: saved.enableHotplug,
                    enableLiveHotplug: saved.enableLiveHotplug,
                    inheritSteamLaunchArgs: saved.inheritSteamLaunchArgs,
                    gameExePath: saved.gameExePath,
                    gameLaunchArgs: saved.gameLaunchArgs,
                  };
                  return JSON.stringify(normalizeConfigForDirtyCheck(merged)) ===
                    JSON.stringify(normalizeConfigForDirtyCheck(saved))
                    ? null
                    : merged;
                });
                return true;
              }}
              onSaveDraftFirst={flushGameDraft}
              onRefreshGameStatus={onRefreshGameStatus}
              onLaunchGame={onLaunchGame}
              onAttachGameHook={onAttachGameHook}
              onDetachGameHook={onDetachGameHook}
              onSyncGameHotplug={onSyncGameHotplug}
            />
          )}

          {section === 'bypass' && (
            <section className="l4a-section-card">
              <div className="l4a-setting-row">
                <span className="md-title-small">{t('settings.enableDummyBypass')}</span>
                <Switch
                  checked={effective.enableDummyBypass}
                  label={t('settings.enableDummyBypass')}
                  onChange={(v) =>
                    updateDraft((d) => ({
                      ...d,
                      enableDummyBypass: v,
                      gameUpdateDummyPolicy: !v ? 'ask' : d.gameUpdateDummyPolicy,
                    }))
                  }
                />
              </div>
              <div className="l4a-divider" />
              <div className="l4a-setting-row">
                <span className="md-title-small">{t('settings.autoAdoptNew')}</span>
                <Switch
                  checked={effective.autoAdoptNewWorkshopDownloads}
                  disabled={!effective.enableDummyBypass}
                  label={t('settings.autoAdoptNew')}
                  onChange={(v) =>
                    updateDraft((d) => ({ ...d, autoAdoptNewWorkshopDownloads: v }))
                  }
                />
              </div>
              <div className="l4a-divider" />
              <div className="l4a-setting-row" style={{ flexWrap: 'wrap' }}>
                <span className="md-title-small">{t('settings.updatePolicy')}</span>
                <SegmentedButton<GameUpdateDummyPolicy>
                  ariaLabel={t('settings.updatePolicy')}
                  value={effective.gameUpdateDummyPolicy}
                  onChange={(v) => updateDraft((d) => ({ ...d, gameUpdateDummyPolicy: v }))}
                  options={[
                    { value: 'ask', label: t('settings.policy.ask') },
                    {
                      value: 'auto_adopt_keep_customizations',
                      label: t('settings.policy.auto_adopt_keep_customizations'),
                      disabled: !effective.enableDummyBypass,
                    },
                    {
                      value: 'auto_keep_local_regenerate_dummy',
                      label: t('settings.policy.auto_keep_local_regenerate_dummy'),
                      disabled: !effective.enableDummyBypass,
                    },
                  ]}
                />
              </div>
            </section>
          )}

          {section === 'downloads' && (
            <section className="l4a-section-card">
              <div className="l4a-setting-row">
                <span className="md-title-small">{t('settings.concurrency')}</span>
                <div className="l4a-row-wrap">
                  <Button
                    variant="outlined"
                    size="sm"
                    disabled={effective.downloadConcurrency <= 1}
                    onClick={() =>
                      updateDraft((d) => ({
                        ...d,
                        downloadConcurrency: Math.max(1, d.downloadConcurrency - 1),
                      }))
                    }
                  >
                    −
                  </Button>
                  <span className="md-title-medium md-mono" style={{ minWidth: 28, textAlign: 'center' }}>
                    {effective.downloadConcurrency}
                  </span>
                  <Button
                    variant="outlined"
                    size="sm"
                    disabled={effective.downloadConcurrency >= 8}
                    onClick={() =>
                      updateDraft((d) => ({
                        ...d,
                        downloadConcurrency: Math.min(8, d.downloadConcurrency + 1),
                      }))
                    }
                  >
                    +
                  </Button>
                </div>
              </div>
              <div className="l4a-divider" />
              <div className="l4a-setting-row">
                <span className="md-title-small">{t('settings.retries')}</span>
                <div className="l4a-row-wrap">
                  <Button
                    variant="outlined"
                    size="sm"
                    disabled={effective.maxDownloadRetries <= 0}
                    onClick={() =>
                      updateDraft((d) => ({
                        ...d,
                        maxDownloadRetries: Math.max(0, d.maxDownloadRetries - 1),
                      }))
                    }
                  >
                    −
                  </Button>
                  <span className="md-title-medium md-mono" style={{ minWidth: 28, textAlign: 'center' }}>
                    {effective.maxDownloadRetries}
                  </span>
                  <Button
                    variant="outlined"
                    size="sm"
                    disabled={effective.maxDownloadRetries >= 10}
                    onClick={() =>
                      updateDraft((d) => ({
                        ...d,
                        maxDownloadRetries: Math.min(10, d.maxDownloadRetries + 1),
                      }))
                    }
                  >
                    +
                  </Button>
                </div>
              </div>
            </section>
          )}

          {section === 'sources' && (
            <>
              <section className="l4a-section-card">
                <span className="md-label-medium" style={{ color: 'var(--md-sys-color-on-surface-variant)' }}>
                  {t('settings.sourceOrder')}
                </span>
                <div className="l4a-list">
                  {effective.sourceOrder.map((src, idx) => (
                    <div
                      key={src}
                      className="l4a-list-row"
                      style={{ minHeight: 50, cursor: 'default' }}
                    >
                      <span className="md-pill md-mono" data-tone="secondary">
                        {idx + 1}
                      </span>
                      <span className="md-title-small" style={{ flex: 1 }}>
                        {t(`settings.provider.${src}`, { defaultValue: src })}
                      </span>
                      <IconButton
                        size="sm"
                        label={t('common.moveUp')}
                        disabled={idx === 0}
                        onClick={() => moveProvider(idx, -1)}
                      >
                        <ArrowUp size={15} />
                      </IconButton>
                      <IconButton
                        size="sm"
                        label={t('common.moveDown')}
                        disabled={idx === effective.sourceOrder.length - 1}
                        onClick={() => moveProvider(idx, 1)}
                      >
                        <ArrowDown size={15} />
                      </IconButton>
                    </div>
                  ))}
                </div>
              </section>

              <section className="l4a-section-card">
                <div className="l4a-setting-row">
                  <span className="md-title-small">{t('settings.httpsOnly')}</span>
                  <Switch
                    checked={effective.httpsOnly}
                    label={t('settings.httpsOnly')}
                    onChange={(v) => updateDraft((d) => ({ ...d, httpsOnly: v }))}
                  />
                </div>
                <TextField
                  label={t('settings.catalogUrl')}
                  placeholder={effective.httpsOnly ? 'https://catalog.example.com' : 'http://127.0.0.1:8787'}
                  value={effective.catalogServerUrl ?? ''}
                  onChange={(e) =>
                    updateDraft((d) => ({
                      ...d,
                      catalogServerUrl: e.target.value || null,
                    }))
                  }
                />
              </section>

              <section className="l4a-section-card">
                <div className="l4a-setting-row">
                  <div className="l4a-row-wrap">
                    <span className="md-title-small">{t('settings.sdkStatus')}</span>
                    <span
                      className="md-pill"
                      data-tone={
                        checkingSteamCaps
                          ? 'tertiary'
                          : steamCaps?.bridgeInitialized
                            ? 'primary'
                            : 'surface'
                      }
                    >
                      {checkingSteamCaps
                        ? t('settings.sdkChecking')
                        : steamCaps?.bridgeInitialized
                          ? t('settings.sdkReady')
                          : t('settings.sdkUnavailable')}
                    </span>
                    {steamCaps?.bridgeVersion && (
                      <span className="md-body-small md-mono" style={{ color: 'var(--md-sys-color-on-surface-variant)' }}>
                        v{steamCaps.bridgeVersion}
                      </span>
                    )}
                    {steamCaps?.currentUserSteamId && (
                      <span className="md-body-small md-mono" style={{ color: 'var(--md-sys-color-on-surface-variant)' }}>
                        {steamCaps.currentUserSteamId}
                      </span>
                    )}
                  </div>
                  <Button
                    variant="tonal"
                    size="sm"
                    disabled={checkingSteamCaps}
                    icon={<RefreshCw size={13} className={checkingSteamCaps ? 'md-spin' : undefined} />}
                    onClick={onRefreshSteamCaps}
                  >
                    {t('settings.refreshSdk')}
                  </Button>
                </div>
                {steamCaps?.lastError && !steamCaps.bridgeInitialized && (
                  <div className="l4a-path-chip">
                    <AlertCircle size={14} style={{ color: 'var(--md-sys-color-error)', flexShrink: 0 }} />
                    <span className="md-body-small selectable">{steamCaps.lastError}</span>
                  </div>
                )}
                <div className="l4a-divider" />
                <div className="l4a-setting-row">
                  <span className="md-title-small">{t('settings.disableSdk')}</span>
                  <Switch
                    checked={effective.disableSteamworksSdk}
                    label={t('settings.disableSdk')}
                    onChange={(v) => updateDraft((d) => ({ ...d, disableSteamworksSdk: v }))}
                  />
                </div>
                <div className="l4a-divider" />
                <div className="l4a-setting-row">
                  <span className="md-title-small">{t('settings.forceSdkDownload')}</span>
                  <Switch
                    checked={effective.forceSteamworksSdkDownload}
                    disabled={effective.disableSteamworksSdk}
                    label={t('settings.forceSdkDownload')}
                    onChange={(v) =>
                      updateDraft((d) => ({ ...d, forceSteamworksSdkDownload: v }))
                    }
                  />
                </div>
              </section>
            </>
          )}

          {section === 'filter' && (
            <FilterSettingsSection
              effectiveConfig={effective}
              dirty={
                draft !== null &&
                JSON.stringify(normalizeFilterConfigForDirtyCheck(draft.filter)) !==
                  JSON.stringify(normalizeFilterConfigForDirtyCheck(config.filter))
              }
              busy={busy}
              filterStatusBusy={filterStatusBusy}
              localStatus={localFilterStatus}
              evaluationLog={filterEvaluationLog}
              addons={addons}
              namePreference={effective.addonNamePreference ?? 'workshop_title'}
              exclusions={exclusions}
              onUpdateFilter={(updater) =>
                updateDraft((d) => ({ ...d, filter: updater(d.filter) }))
              }
              onSaveDraftFirst={async () => {
                if (busy || filterStatusBusy) return null;
                if (!draft) return config;
                if (
                  JSON.stringify(normalizeFilterConfigForDirtyCheck(draft.filter)) ===
                  JSON.stringify(normalizeFilterConfigForDirtyCheck(config.filter))
                ) {
                  return config;
                }
                const savedFilterDraft = draft.filter;
                const saved = await onSaveConfig(
                  { ...config, filter: savedFilterDraft },
                  false,
                );
                if (saved) {
                  setDraft((curr) => {
                    if (!curr) return null;
                    const merged: AppConfig = {
                      ...curr,
                      filter: curr.filter === savedFilterDraft ? saved.filter : curr.filter,
                    };
                    return JSON.stringify(normalizeConfigForDirtyCheck(merged)) ===
                      JSON.stringify(normalizeConfigForDirtyCheck(saved))
                      ? null
                      : merged;
                  });
                }
                return saved;
              }}
              onRefreshLocalStatus={onRefreshLocalFilterStatus}
              onTestLocalCommand={onTestLocalFilterCommand}
              onOpenExternalUrl={onOpenExternalUrl}
              onStartLocalService={onStartLocalFilterService}
              onStopLocalService={onStopLocalFilterService}
              onClearFilterCache={onClearFilterCache}
              onRetryFailedEvaluations={onRetryFailedEvaluations}
              onEvaluateSandbox={onEvaluateSandboxTarget}
              onUpsertExclusion={onUpsertFilterExclusion}
              onDeleteExclusion={onDeleteFilterExclusion}
              onSelectAddon={onSelectAddon}
            />
          )}

          {section === 'rename' && (
            <section className="l4a-section-card">
              <div className="md-field">
                <div className="l4a-row-wrap" style={{ justifyContent: 'space-between' }}>
                  <span className="md-field-label">{t('settings.previewLabel')}</span>
                  {previewSampleModified && (
                    <Button
                      variant="text"
                      size="sm"
                      icon={<RotateCcw size={13} />}
                      onClick={() => setPreviewSample(DEFAULT_RENAME_PREVIEW_SAMPLE)}
                    >
                      {t('settings.resetPreviewSample')}
                    </Button>
                  )}
                </div>
                <div className="l4a-preview-box">{renameSample}</div>
              </div>
              <TextField
                label={t('settings.previewSampleTitle')}
                value={previewSample.title}
                onChange={(e) => setPreviewSample((s) => ({ ...s, title: e.target.value }))}
              />
              <div className="l4a-row-wrap" style={{ gap: 12 }}>
                <div style={{ flex: 1, minWidth: 160 }}>
                  <TextField
                    label={t('settings.previewSampleWorkshopId')}
                    value={previewSample.workshopId}
                    onChange={(e) =>
                      setPreviewSample((s) => ({ ...s, workshopId: e.target.value }))
                    }
                  />
                </div>
                <div style={{ flex: 1, minWidth: 160 }}>
                  <TextField
                    label={t('settings.previewSampleGroup')}
                    value={previewSample.groupName}
                    onChange={(e) =>
                      setPreviewSample((s) => ({ ...s, groupName: e.target.value }))
                    }
                  />
                </div>
              </div>

              <div className="l4a-divider" />
              <div className="l4a-setting-row">
                <span className="md-title-small">{t('settings.workshopIdPrefix')}</span>
                <Switch
                  checked={effective.renameRules.enableWorkshopIdPrefix}
                  label={t('settings.workshopIdPrefix')}
                  onChange={(v) =>
                    updateDraft((d) => ({
                      ...d,
                      renameRules: { ...d.renameRules, enableWorkshopIdPrefix: v },
                    }))
                  }
                />
              </div>
              <div className="l4a-divider" />
              <div className="l4a-setting-row">
                <span className="md-title-small">{t('settings.groupPrefix')}</span>
                <Switch
                  checked={effective.renameRules.enableGroupPrefix}
                  label={t('settings.groupPrefix')}
                  onChange={(v) =>
                    updateDraft((d) => ({
                      ...d,
                      renameRules: { ...d.renameRules, enableGroupPrefix: v },
                    }))
                  }
                />
              </div>
              <div className="l4a-divider" />
              <div className="l4a-setting-row">
                <span className="md-title-small">{t('settings.convertFullwidthToHalfwidth')}</span>
                <Switch
                  checked={effective.renameRules.convertFullwidthToHalfwidth}
                  label={t('settings.convertFullwidthToHalfwidth')}
                  onChange={(v) =>
                    updateDraft((d) => ({
                      ...d,
                      renameRules: { ...d.renameRules, convertFullwidthToHalfwidth: v },
                    }))
                  }
                />
              </div>
              <div className="l4a-divider" />
              <div className="l4a-setting-row">
                <span className="md-title-small">{t('settings.replaceDots')}</span>
                <Switch
                  checked={effective.renameRules.replaceDots}
                  label={t('settings.replaceDots')}
                  onChange={(v) =>
                    updateDraft((d) => ({
                      ...d,
                      renameRules: { ...d.renameRules, replaceDots: v },
                    }))
                  }
                />
              </div>
              <div className="l4a-divider" />
              <div className="l4a-setting-row">
                <span className="md-title-small">{t('settings.cleanNonAscii')}</span>
                <Switch
                  checked={effective.renameRules.cleanNonAscii}
                  label={t('settings.cleanNonAscii')}
                  onChange={(v) =>
                    updateDraft((d) => ({
                      ...d,
                      renameRules: { ...d.renameRules, cleanNonAscii: v },
                    }))
                  }
                />
              </div>
              {effective.renameRules.cleanNonAscii && (
                <div className="l4a-setting-row">
                  <span className="md-title-small">{t('settings.invalidCharReplace')}</span>
                  <SegmentedButton<InvalidCharReplace>
                    ariaLabel={t('settings.invalidCharReplace')}
                    value={effective.renameRules.invalidCharReplace}
                    onChange={(v) =>
                      updateDraft((d) => ({
                        ...d,
                        renameRules: { ...d.renameRules, invalidCharReplace: v },
                      }))
                    }
                    options={[
                      { value: 'underscore', label: t('settings.replace.underscore') },
                      { value: 'space', label: t('settings.replace.space') },
                      { value: 'empty', label: t('settings.replace.empty') },
                    ]}
                  />
                </div>
              )}
              <div className="l4a-divider" />
              <div className="l4a-setting-row">
                <span className="md-title-small">{t('settings.removeDoubleSpaces')}</span>
                <Switch
                  checked={effective.renameRules.enableRemoveDoubleSpaces}
                  label={t('settings.removeDoubleSpaces')}
                  onChange={(v) =>
                    updateDraft((d) => ({
                      ...d,
                      renameRules: { ...d.renameRules, enableRemoveDoubleSpaces: v },
                    }))
                  }
                />
              </div>
              <div className="l4a-divider" />
              <div className="l4a-setting-row">
                <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                  <span className="md-title-small">{t('settings.measureUtf8PathLimit')}</span>
                  <span
                    className="md-body-small"
                    style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
                  >
                    {isWindows
                      ? t('settings.measureUtf8PathLimitHintWindows')
                      : t('settings.measureUtf8PathLimitHintFixed')}
                  </span>
                </div>
                <Switch
                  checked={effectiveRenameRules.measureUtf8PathLimit}
                  disabled={!isWindows}
                  label={t('settings.measureUtf8PathLimit')}
                  onChange={(v) => {
                    if (!isWindows) return;
                    updateDraft((d) => ({
                      ...d,
                      renameRules: { ...d.renameRules, measureUtf8PathLimit: v },
                    }));
                  }}
                />
              </div>
              <div className="l4a-divider" />
              <TextField
                label={t('settings.maxFilenameLength')}
                type="number"
                min={0}
                max={240}
                value={effective.renameRules.maxFilenameLength}
                onChange={(e) =>
                  updateDraft((d) => ({
                    ...d,
                    renameRules: {
                      ...d.renameRules,
                      maxFilenameLength: Math.max(
                        0,
                        Math.min(240, Number.parseInt(e.target.value || '0', 10) || 0),
                      ),
                    },
                  }))
                }
                trailing={
                  <div className="l4a-row-wrap" style={{ gap: 4, flexWrap: 'nowrap' }}>
                    <Button
                      variant="outlined"
                      size="sm"
                      disabled={effective.renameRules.maxFilenameLength <= 0}
                      onClick={() =>
                        updateDraft((d) => {
                          const next = d.renameRules.maxFilenameLength - 10;
                          return {
                            ...d,
                            renameRules: {
                              ...d.renameRules,
                              maxFilenameLength: next < MIN_MAX_FILENAME_LENGTH ? 0 : next,
                            },
                          };
                        })
                      }
                    >
                      −
                    </Button>
                    <Button
                      variant="outlined"
                      size="sm"
                      disabled={effective.renameRules.maxFilenameLength >= 240}
                      onClick={() =>
                        updateDraft((d) => ({
                          ...d,
                          renameRules: {
                            ...d.renameRules,
                            maxFilenameLength: Math.min(240, d.renameRules.maxFilenameLength + 10),
                          },
                        }))
                      }
                    >
                      +
                    </Button>
                  </div>
                }
              />
              {maxFilenameLengthError && (
                <span
                  role="alert"
                  className="md-body-small"
                  style={{ color: 'var(--md-sys-color-error)' }}
                >
                  {t('settings.maxFilenameLengthTooSmall', { min: MIN_MAX_FILENAME_LENGTH })}
                </span>
              )}
              <span
                className="md-body-small"
                style={{ color: 'var(--md-sys-color-on-surface-variant)' }}
              >
                {t('settings.pathLimitNote')}
              </span>
            </section>
          )}

          {section === 'appearance' && (
            <>
              <section className="l4a-section-card">
                <div className="l4a-setting-row" style={{ flexWrap: 'wrap' }}>
                  <span className="md-title-small">{t('settings.themeMode')}</span>
                  <SegmentedButton<ThemeMode>
                    ariaLabel={t('settings.themeMode')}
                    value={themePref.mode}
                    onChange={(mode) => onChangeTheme({ ...themePref, mode })}
                    options={[
                      { value: 'system', label: t('settings.theme.system') },
                      { value: 'light', label: t('settings.theme.light') },
                      { value: 'dark', label: t('settings.theme.dark') },
                    ]}
                  />
                </div>
                <div className="l4a-divider" />
                <div className="l4a-setting-row">
                  <span className="md-title-small">{t('settings.seedColor')}</span>
                  <div className="l4a-color-swatches">
                    {THEME_SEEDS.map((s) => (
                      <button
                        key={s.id}
                        type="button"
                        className="l4a-swatch"
                        style={{ backgroundColor: s.swatch }}
                        data-selected={themePref.seed === s.id ? 'true' : 'false'}
                        aria-label={s.id}
                        onClick={() => onChangeTheme({ ...themePref, seed: s.id })}
                      >
                        {themePref.seed === s.id && <Check size={15} strokeWidth={2.8} />}
                      </button>
                    ))}
                  </div>
                </div>
                <div className="l4a-divider" />
                <div className="l4a-setting-row">
                  <span className="md-title-small">{t('settings.language')}</span>
                  <SegmentedButton<'zh' | 'en'>
                    ariaLabel={t('settings.language')}
                    value={language}
                    onChange={onChangeLanguage}
                    options={[
                      { value: 'zh', label: '中文' },
                      { value: 'en', label: 'English' },
                    ]}
                  />
                </div>
              </section>

              <section className="l4a-section-card">
                <div className="l4a-setting-row" style={{ flexWrap: 'wrap' }}>
                  <span className="md-title-small">{t('settings.addonNamePreference')}</span>
                  <SegmentedButton<'workshop_title' | 'addon_title' | 'file_name'>
                    ariaLabel={t('settings.addonNamePreference')}
                    value={effective.addonNamePreference ?? 'workshop_title'}
                    onChange={(v) => updateDraft((d) => ({ ...d, addonNamePreference: v }))}
                    options={[
                      { value: 'workshop_title', label: t('settings.namePref.workshop_title') },
                      { value: 'addon_title', label: t('settings.namePref.addon_title') },
                      { value: 'file_name', label: t('settings.namePref.file_name') },
                    ]}
                  />
                </div>
                <div className="l4a-divider" />
                <div className="l4a-setting-row">
                  <span className="md-title-small">{t('settings.collapseCampaignBundles')}</span>
                  <Switch
                    checked={effective.collapseCampaignBundles ?? true}
                    label={t('settings.collapseCampaignBundles')}
                    onChange={(v) =>
                      updateDraft((d) => ({ ...d, collapseCampaignBundles: v }))
                    }
                  />
                </div>
              </section>
            </>
          )}
        </div>
      </div>

      {saveBarMounted && (
        <div
          className="l4a-settings-save-bar"
          role="region"
          aria-label={t('settings.unsavedChanges')}
          data-state={dirty ? 'open' : 'closing'}
        >
          <span className="l4a-settings-save-dot" aria-hidden="true" />
          <span className="md-label-large">{t('settings.unsavedChanges')}</span>
          <div className="l4a-spacer" />
          <Button
            variant="text"
            size="sm"
            disabled={busy || filterStatusBusy || !dirty}
            onClick={() => setDraft(null)}
          >
            {t('common.cancel')}
          </Button>
          <Button
            variant="filled"
            size="sm"
            disabled={busy || filterStatusBusy || !dirty || maxFilenameLengthError}
            onClick={() => void handleSave()}
          >
            {(dirty ? pathsChanged : lastPathsChanged)
              ? t('settings.saveAndScan')
              : t('common.save')}
          </Button>
        </div>
      )}
    </div>
  );
}
