import { useEffect } from 'react';
import { useTranslation } from 'react-i18next';
import {
  Cpu,
  Download,
  Filter,
  FolderSearch,
  Gamepad2,
  Palette,
  Shield,
  TextCursorInput,
} from 'lucide-react';
import {
  createDefaultGameInstanceStatus,
  type AddonId,
  type AddonSummary,
  type AppConfig,
  type FilterEvaluationTarget,
  type FilterExclusionRecord,
  type FilterItemVerdict,
  type GameInstanceStatus,
  type HotplugSyncReport,
  type LaunchGameRequest,
  type LocalFilterStatus,
  type SteamCapabilities,
  type UpsertFilterExclusionRequest,
} from '../../api/ipc';
import type { FilterEvaluationLogEntry } from '../../state/controller/useContentFilter';
import { isWindowsHost, normalizeRenameRules } from '../../utils/format';
import type { ThemePreference } from '../../utils/theme';
import { AppearanceSettingsSection } from './settings/AppearanceSettingsSection';
import { BypassSettingsSection } from './settings/BypassSettingsSection';
import { DownloadsSettingsSection } from './settings/DownloadsSettingsSection';
import { FilterSettingsSection } from './settings/FilterSettingsSection';
import { GameHookSettingsSection } from './settings/GameHookSettingsSection';
import { PathsSettingsSection } from './settings/PathsSettingsSection';
import { RenameSettingsSection } from './settings/RenameSettingsSection';
import { FloatingSaveBar } from './settings/SettingPrimitives';
import { SourcesSettingsSection } from './settings/SourcesSettingsSection';
import { useSettingsDraft } from './settings/useSettingsDraft';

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

const NOOP_ASYNC_NULL = async () => null;
const NOOP_ASYNC_FALSE = async () => false;
const NOOP_VOID = () => {};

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

  const {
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
    flushGameDraft,
    setHotplugEnabled,
    saveFilterDraftFirst,
  } = useSettingsDraft({
    config,
    hostOs,
    busy,
    filterStatusBusy,
    gameBusy,
    onSaveConfig,
    onNotify,
    onRegisterFlushGameDraft,
  });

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
  const effectiveRenameRules = normalizeRenameRules(effective.renameRules, hostOs);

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
            <PathsSettingsSection
              config={config}
              effectiveConfig={effective}
              onUpdateDraft={updateDraft}
              onDetectPath={onDetectPath}
              onOpenInFileManager={onOpenInFileManager}
              onNotify={onNotify}
            />
          )}

          {section === 'game' && (
            <GameHookSettingsSection
              effectiveConfig={effective}
              dirty={gameDirty}
              busy={busy || filterStatusBusy}
              gameStatus={gameStatus}
              gameBusy={gameBusy}
              lastHotplugReport={lastHotplugReport}
              onUpdateConfig={updateDraft}
              onSetHotplugEnabled={setHotplugEnabled}
              onSaveDraftFirst={flushGameDraft}
              onRefreshGameStatus={onRefreshGameStatus}
              onLaunchGame={onLaunchGame}
              onAttachGameHook={onAttachGameHook}
              onDetachGameHook={onDetachGameHook}
              onSyncGameHotplug={onSyncGameHotplug}
            />
          )}

          {section === 'bypass' && (
            <BypassSettingsSection effectiveConfig={effective} onUpdateDraft={updateDraft} />
          )}

          {section === 'downloads' && (
            <DownloadsSettingsSection effectiveConfig={effective} onUpdateDraft={updateDraft} />
          )}

          {section === 'sources' && (
            <SourcesSettingsSection
              effectiveConfig={effective}
              steamCaps={steamCaps}
              checkingSteamCaps={checkingSteamCaps}
              onUpdateDraft={updateDraft}
              onRefreshSteamCaps={onRefreshSteamCaps}
            />
          )}

          {section === 'filter' && (
            <FilterSettingsSection
              effectiveConfig={effective}
              dirty={filterDirty}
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
              onSaveDraftFirst={saveFilterDraftFirst}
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
            <RenameSettingsSection
              effectiveConfig={effective}
              effectiveRenameRules={effectiveRenameRules}
              isWindows={isWindows}
              maxFilenameLengthError={maxFilenameLengthError}
              onUpdateRenameRules={(updater) =>
                updateDraft((d) => ({ ...d, renameRules: updater(d.renameRules) }))
              }
            />
          )}

          {section === 'appearance' && (
            <AppearanceSettingsSection
              effectiveConfig={effective}
              themePref={themePref}
              language={language}
              onUpdateDraft={updateDraft}
              onChangeTheme={onChangeTheme}
              onChangeLanguage={onChangeLanguage}
            />
          )}
        </div>
      </div>

      <FloatingSaveBar
        mounted={saveBarMounted}
        dirty={dirty}
        disabled={busy || filterStatusBusy}
        saveDisabled={maxFilenameLengthError}
        saveLabel={
          (dirty ? pathsChanged : lastPathsChanged)
            ? t('settings.saveAndScan')
            : t('common.save')
        }
        onDiscard={discardDraft}
        onSave={() => void handleSave()}
      />
    </div>
  );
}
