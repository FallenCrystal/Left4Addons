import { convertFileSrc, invoke } from '@tauri-apps/api/core';
import type { AddonNamePreference, AddonSummary, RenameRuleConfig } from './addons';
import type { ClientFilterConfig, FilterExclusionRecord, FilterItemVerdict } from './filter';
import type {
  AddonFolder,
  BundleRecord,
  LoadoutProfile,
  LoadPriorityState,
  TrackedCollectionRecord,
} from './organize';
import type { ReconcileIssue } from './reconcile';
import type { TaskRecord } from './workshop';

export type AddonId = string;
export type WorkshopId = string;

export type DesktopErrorCode =
  | 'invalid_input'
  | 'not_found'
  | 'conflict'
  | 'io'
  | 'database'
  | 'config'
  | 'vpk'
  | 'network'
  | 'unsupported'
  | 'cancelled'
  | 'workshop'
  | 'recovery_required';

export interface DesktopError {
  code: DesktopErrorCode;
  message: string;
}

export type GameUpdateDummyPolicy =
  | 'ask'
  | 'auto_adopt_keep_customizations'
  | 'auto_keep_local_regenerate_dummy';

export interface AppConfig {
  loadingDir: string;
  workshopDir: string;
  gameExePath?: string | null;
  gameLaunchArgs: string;
  inheritSteamLaunchArgs: boolean;
  enableHotplug: boolean;
  enableLiveHotplug: boolean;
  downloadConcurrency: number;
  maxDownloadRetries: number;
  enableDummyBypass: boolean;
  autoAdoptNewWorkshopDownloads: boolean;
  gameUpdateDummyPolicy: GameUpdateDummyPolicy;
  disableSteamworksSdk: boolean;
  forceSteamworksSdkDownload: boolean;
  httpsOnly: boolean;
  catalogServerUrl?: string | null;
  sourceOrder: string[];
  renameRules: RenameRuleConfig;
  addonNamePreference?: AddonNamePreference;
  collapseCampaignBundles?: boolean;
  useIdiomaticWeaponNames?: boolean;
  filter: ClientFilterConfig;
}

export interface DashboardSnapshot {
  hostOs?: string;
  config: AppConfig;
  addons: AddonSummary[];
  bundles: BundleRecord[];
  collections: TrackedCollectionRecord[];
  folders: AddonFolder[];
  profiles: LoadoutProfile[];
  loadPriority?: LoadPriorityState;
  openIssues: ReconcileIssue[];
  tasks: TaskRecord[];
  filterExclusions: FilterExclusionRecord[];
  cachedFilterVerdicts?: FilterItemVerdict[];
  filterPolicySignature?: string;
  filterCacheGeneration?: number;
}

export interface SteamCapabilities {
  bridgeAvailable: boolean;
  bridgeInitialized: boolean;
  bridgeVersion?: string | null;
  currentUserSteamId?: string | null;
  lastError?: string | null;
}

export class IpcError extends Error {
  constructor(readonly code: string, message: string) {
    super(message);
  }
}

export async function invokeCommand<T>(...args: Parameters<typeof invoke>): Promise<T> {
  try {
    return await invoke<T>(...args);
  } catch (error) {
    if (
      typeof error === 'object' &&
      error !== null &&
      'code' in error &&
      typeof error.code === 'string' &&
      'message' in error &&
      typeof error.message === 'string'
    ) {
      throw new IpcError(error.code, error.message);
    }
    throw new IpcError('ipc', error instanceof Error ? error.message : String(error));
  }
}

export function cmd0<R>(command: string): () => Promise<R> {
  return () => invokeCommand<R>(command);
}

export function cmd<A extends unknown[], R>(
  command: string,
  mapArgs: (...args: A) => Record<string, unknown>,
): (...args: A) => Promise<R> {
  return (...args: A) => invokeCommand<R>(command, mapArgs(...args));
}

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

export const getDashboardSnapshot = cmd0<DashboardSnapshot>('get_dashboard_snapshot');
export const scanWorkspace = cmd0<DashboardSnapshot>('scan_workspace');
export const saveConfig = cmd<[config: AppConfig], AppConfig>('save_config', (config) => ({ config }));
export const detectGameAddonsPath = cmd0<string | null>('detect_game_addons_path');
export const getSteamCapabilities = cmd0<SteamCapabilities>('get_steam_capabilities');

export function workshopCoverUrl(url: string): string {
  const resource = new URL(convertFileSrc('image', 'l4a-cover'));
  resource.searchParams.set('url', url);
  return resource.toString();
}

export const openExternalUrl = cmd<[url: string], void>('open_external_url', (url) => ({ url }));
export const openInFileManager = cmd<[path: string], void>('open_in_file_manager', (path) => ({
  path,
}));
