import { convertFileSrc, invoke } from '@tauri-apps/api/core';
import type { AppConfig, DashboardSnapshot } from '../../shared/protocol.generated';

export type {
  AddonId,
  AppConfig,
  DashboardSnapshot,
  DesktopError,
  DesktopErrorCode,
  GameUpdateDummyPolicy,
  WorkshopId,
} from '../../shared/protocol.generated';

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
