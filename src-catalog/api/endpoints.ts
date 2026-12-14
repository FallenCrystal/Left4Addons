import {
  deleteJson,
  patchJson,
  postJson,
  requestJson,
  setCsrfToken,
  setSessionToken,
} from './client';
import type {
  AdminFetchUpstreamResponse,
  AdminItemDetailResponse,
  AdminItemOverrideRequest,
  AdminLoginResponse,
  AdminSessionInfo,
  AuditLogEntry,
  CatalogMcpConfigDto,
  CatalogMcpStatus,
  CatalogOverviewResponse,
  CatalogSearchFilter,
  CatalogSteamStatus,
  CatalogSyncConfigDto,
  CatalogSyncStatus,
  SearchResponse,
  SteamAuthFlowStatus,
  WorkshopItemRecord,
} from './types';

const ADMIN = '/api/v1/admin';
const itemUrl = (workshopId: string, suffix = '') =>
  `${ADMIN}/items/${encodeURIComponent(workshopId)}${suffix}`;

export async function getAdminSession(): Promise<AdminSessionInfo> {
  const session = await requestJson<AdminSessionInfo>(`${ADMIN}/auth/me`);
  setCsrfToken(session.csrfToken ?? null);
  return session;
}

export async function loginAdmin(username: string, password: string): Promise<AdminLoginResponse> {
  const res = await postJson<AdminLoginResponse>(`${ADMIN}/auth/login`, { username, password });
  setSessionToken(res.token);
  return res;
}

export async function logoutAdmin(): Promise<void> {
  await postJson<{ ok: boolean }>(`${ADMIN}/auth/logout`);
  setSessionToken(null);
}

export const changeAdminPassword = (currentPassword: string, newPassword: string): Promise<void> =>
  postJson<{ ok: boolean }>(`${ADMIN}/auth/password`, { currentPassword, newPassword }).then(
    () => undefined,
  );

export async function getOverview(): Promise<CatalogOverviewResponse> {
  const controller = new AbortController();
  const timer = globalThis.setTimeout(() => {
    controller.abort(new Error('刷新总览超时，请重试'));
  }, 20_000);
  try {
    return await requestJson<CatalogOverviewResponse>(`${ADMIN}/overview`, {
      signal: controller.signal,
    });
  } finally {
    globalThis.clearTimeout(timer);
  }
}

export const getSteamStatus = () => requestJson<CatalogSteamStatus>(`${ADMIN}/steam/status`);
export const reconnectSteam = () => postJson<CatalogSteamStatus>(`${ADMIN}/steam/reconnect`);
export const startQrAuth = () => postJson<SteamAuthFlowStatus>(`${ADMIN}/steam/auth/qr/start`);
export const startCredentialsAuth = (accountName: string, password: string) =>
  postJson<SteamAuthFlowStatus>(`${ADMIN}/steam/auth/credentials`, { accountName, password });
export const submitSteamGuardCode = (flowId: string, code: string) =>
  postJson<SteamAuthFlowStatus>(`${ADMIN}/steam/auth/guard`, { flowId, code });
export const setSteamRefreshToken = (accountName: string, refreshToken: string) =>
  postJson<CatalogSteamStatus>(`${ADMIN}/steam/auth/token`, { accountName, refreshToken });
export const switchSteamAnonymous = () =>
  postJson<CatalogSteamStatus>(`${ADMIN}/steam/auth/anonymous`);

export const updateSyncConfig = (config: CatalogSyncConfigDto) =>
  patchJson<CatalogSyncStatus>(`${ADMIN}/config/sync`, config);
export const triggerIncrementalSync = () => postJson<CatalogSyncStatus>(`${ADMIN}/sync/trigger`);
export const resetBackfillCursor = () => postJson<CatalogSyncStatus>(`${ADMIN}/sync/reset-cursor`);
export const fetchUpstreamItems = (ids: string[]) =>
  postJson<AdminFetchUpstreamResponse>(`${ADMIN}/sync/fetch`, { ids });

export function searchCatalogItems(filter: CatalogSearchFilter): Promise<SearchResponse> {
  const params = new URLSearchParams();
  if (filter.q?.trim()) params.set('q', filter.q.trim());
  if (filter.tag?.trim()) params.set('tag', filter.tag.trim());
  if (filter.status) params.set('status', filter.status);
  if (filter.sort) params.set('sort', filter.sort);
  params.set('page', String(filter.page ?? 1));
  params.set('pageSize', String(filter.pageSize ?? 25));
  return requestJson<SearchResponse>(`${ADMIN}/items/search?${params.toString()}`);
}

export const getAdminItemDetail = (workshopId: string) =>
  requestJson<AdminItemDetailResponse>(itemUrl(workshopId));
export const refreshAdminItem = (workshopId: string) =>
  postJson<AdminItemDetailResponse>(itemUrl(workshopId, '/refresh'));
export const overrideCatalogItem = (workshopId: string, payload: AdminItemOverrideRequest) =>
  postJson<WorkshopItemRecord>(itemUrl(workshopId, '/override'), payload);
export const clearItemOverride = (workshopId: string) =>
  deleteJson<AdminItemDetailResponse>(itemUrl(workshopId, '/override'));

export const getAuditLogs = (limit = 200) =>
  requestJson<AuditLogEntry[]>(`${ADMIN}/audit?limit=${limit}`);
export const getMcpStatus = () => requestJson<CatalogMcpStatus>(`${ADMIN}/mcp/status`);
export const updateMcpConfig = (config: CatalogMcpConfigDto, revision: string) =>
  patchJson<CatalogMcpStatus>(`${ADMIN}/config/mcp`, config, {
    headers: { 'If-Match': revision },
  });
