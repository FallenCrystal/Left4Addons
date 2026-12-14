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

export async function getAdminSession(): Promise<AdminSessionInfo> {
  const session = await requestJson<AdminSessionInfo>('/api/v1/admin/auth/me');
  setCsrfToken(session.csrfToken ?? null);
  return session;
}

export async function loginAdmin(username: string, password: string): Promise<AdminLoginResponse> {
  const res = await postJson<AdminLoginResponse>('/api/v1/admin/auth/login', {
    username,
    password,
  });
  setSessionToken(res.token);
  return res;
}

export async function logoutAdmin(): Promise<void> {
  await postJson<{ ok: boolean }>('/api/v1/admin/auth/logout');
  setSessionToken(null);
}

export async function changeAdminPassword(
  currentPassword: string,
  newPassword: string,
): Promise<void> {
  await postJson<{ ok: boolean }>('/api/v1/admin/auth/password', {
    currentPassword,
    newPassword,
  });
}

export async function getOverview(): Promise<CatalogOverviewResponse> {
  const controller = new AbortController();
  const timer = globalThis.setTimeout(() => {
    controller.abort(new Error('刷新总览超时，请重试'));
  }, 20_000);
  try {
    return await requestJson<CatalogOverviewResponse>('/api/v1/admin/overview', {
      signal: controller.signal,
    });
  } finally {
    globalThis.clearTimeout(timer);
  }
}

export async function getSteamStatus(): Promise<CatalogSteamStatus> {
  return requestJson<CatalogSteamStatus>('/api/v1/admin/steam/status');
}

export async function reconnectSteam(): Promise<CatalogSteamStatus> {
  return postJson<CatalogSteamStatus>('/api/v1/admin/steam/reconnect');
}

export async function startQrAuth(): Promise<SteamAuthFlowStatus> {
  return postJson<SteamAuthFlowStatus>('/api/v1/admin/steam/auth/qr/start');
}

export async function startCredentialsAuth(
  accountName: string,
  password: string,
): Promise<SteamAuthFlowStatus> {
  return postJson<SteamAuthFlowStatus>('/api/v1/admin/steam/auth/credentials', {
    accountName,
    password,
  });
}

export async function submitSteamGuardCode(
  flowId: string,
  code: string,
): Promise<SteamAuthFlowStatus> {
  return postJson<SteamAuthFlowStatus>('/api/v1/admin/steam/auth/guard', {
    flowId,
    code,
  });
}

export async function setSteamRefreshToken(
  accountName: string,
  refreshToken: string,
): Promise<CatalogSteamStatus> {
  return postJson<CatalogSteamStatus>('/api/v1/admin/steam/auth/token', {
    accountName,
    refreshToken,
  });
}

export async function switchSteamAnonymous(): Promise<CatalogSteamStatus> {
  return postJson<CatalogSteamStatus>('/api/v1/admin/steam/auth/anonymous');
}

export async function updateSyncConfig(
  config: CatalogSyncConfigDto,
): Promise<CatalogSyncStatus> {
  return patchJson<CatalogSyncStatus>('/api/v1/admin/config/sync', config);
}

export async function triggerIncrementalSync(): Promise<CatalogSyncStatus> {
  return postJson<CatalogSyncStatus>('/api/v1/admin/sync/trigger');
}

export async function resetBackfillCursor(): Promise<CatalogSyncStatus> {
  return postJson<CatalogSyncStatus>('/api/v1/admin/sync/reset-cursor');
}

export async function fetchUpstreamItems(ids: string[]): Promise<AdminFetchUpstreamResponse> {
  return postJson<AdminFetchUpstreamResponse>('/api/v1/admin/sync/fetch', { ids });
}

export async function searchCatalogItems(filter: CatalogSearchFilter): Promise<SearchResponse> {
  const params = new URLSearchParams();
  if (filter.q?.trim()) params.set('q', filter.q.trim());
  if (filter.tag?.trim()) params.set('tag', filter.tag.trim());
  if (filter.status) params.set('status', filter.status);
  if (filter.sort) params.set('sort', filter.sort);
  params.set('page', String(filter.page ?? 1));
  params.set('pageSize', String(filter.pageSize ?? 25));
  return requestJson<SearchResponse>(`/api/v1/admin/items/search?${params.toString()}`);
}

export async function getAdminItemDetail(workshopId: string): Promise<AdminItemDetailResponse> {
  return requestJson<AdminItemDetailResponse>(
    `/api/v1/admin/items/${encodeURIComponent(workshopId)}`,
  );
}

export async function refreshAdminItem(workshopId: string): Promise<AdminItemDetailResponse> {
  return postJson<AdminItemDetailResponse>(
    `/api/v1/admin/items/${encodeURIComponent(workshopId)}/refresh`,
  );
}

export async function overrideCatalogItem(
  workshopId: string,
  payload: AdminItemOverrideRequest,
): Promise<WorkshopItemRecord> {
  return postJson<WorkshopItemRecord>(
    `/api/v1/admin/items/${encodeURIComponent(workshopId)}/override`,
    payload,
  );
}

export async function clearItemOverride(workshopId: string): Promise<AdminItemDetailResponse> {
  return deleteJson<AdminItemDetailResponse>(
    `/api/v1/admin/items/${encodeURIComponent(workshopId)}/override`,
  );
}

export async function getAuditLogs(limit = 200): Promise<AuditLogEntry[]> {
  return requestJson<AuditLogEntry[]>(`/api/v1/admin/audit?limit=${limit}`);
}

export async function getMcpStatus(): Promise<CatalogMcpStatus> {
  return requestJson<CatalogMcpStatus>('/api/v1/admin/mcp/status');
}

export async function updateMcpConfig(
  config: CatalogMcpConfigDto,
  revision: string,
): Promise<CatalogMcpStatus> {
  return patchJson<CatalogMcpStatus>('/api/v1/admin/config/mcp', config, {
    headers: { 'If-Match': revision },
  });
}
