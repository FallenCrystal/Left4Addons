export type WorkshopItemStatus = 'active' | 'removed' | 'private_or_unavailable' | 'unknown';
export type WorkshopFileType = 'item' | 'collection';
export type MetadataSource =
  | 'catalog_server'
  | 'steam_kit'
  | 'steamworks_sdk'
  | 'steam_web_api'
  | 'local_vpk'
  | 'admin_override';

export type SteamAuthMode = 'anonymous' | 'account';
export type SteamConnectionState =
  | 'disconnected'
  | 'connecting'
  | 'connected'
  | 'reconnecting'
  | 'error';
export type SteamAuthFlowKind = 'qr' | 'credentials';
export type SteamAuthFlowState =
  | 'waiting_for_scan'
  | 'waiting_for_code'
  | 'authenticating'
  | 'succeeded'
  | 'failed';

export interface WorkshopDependency {
  workshopId: string;
  title?: string;
  required: boolean;
}

export interface WorkshopPreview {
  previewId?: string;
  url?: string;
  youtubeVideoId?: string;
  previewType: number;
}

export interface WorkshopItemRecord {
  workshopId: string;
  fileType: WorkshopFileType;
  status: WorkshopItemStatus;
  title: string;
  description?: string;
  creatorSteamId?: string;
  creatorName?: string;
  previewUrl?: string;
  previews?: WorkshopPreview[];
  fileUrl?: string;
  fileSize?: number;
  timeCreated?: number;
  timeUpdated?: number;
  tags: string[];
  dependencies: WorkshopDependency[];
  collectionChildren: string[];
  subscriptions?: number;
  favorites?: number;
  source: MetadataSource;
  fetchedAt: string;
}

export interface SearchResponse {
  items: WorkshopItemRecord[];
  total: number;
  page: number;
  pageSize: number;
  source: MetadataSource;
}

export interface AdminLoginResponse {
  token: string;
  username: string;
  expiresAt: string;
}

export interface AdminSessionInfo {
  authenticated: boolean;
  username?: string;
  expiresAt?: string;
  csrfToken?: string;
}

export interface SteamAuthFlowStatus {
  flowId: string;
  kind: SteamAuthFlowKind;
  state: SteamAuthFlowState;
  challengeUrl?: string;
  qrSvg?: string;
  codePrompt?: string;
  accountName?: string;
  error?: string;
  updatedAt: string;
}

export interface CatalogSteamStatus {
  providerName: string;
  mode: SteamAuthMode;
  connectionState: SteamConnectionState;
  steamId?: string;
  accountName?: string;
  cellId?: number;
  countryCode?: string;
  connectedSince?: string;
  totalRequests: number;
  failedRequests: number;
  lastError?: string;
  activeAuthFlow?: SteamAuthFlowStatus;
}

export interface CatalogSyncConfigDto {
  enableReadThrough: boolean;
  itemTtlSecs: number;
  listingRecheckTtlSecs: number;
  enableIncrementalSync: boolean;
  incrementalIntervalSecs: number;
  incrementalPagesPerTick: number;
  enableBackfill: boolean;
  backfillIntervalSecs: number;
  backfillBatchSize: number;
}

export interface CatalogSyncStatus {
  config: CatalogSyncConfigDto;
  incrementalRunning: boolean;
  lastIncrementalAt?: string;
  lastIncrementalUpserted: number;
  highWaterTimeUpdated?: number;
  backfillRunning: boolean;
  backfillCursor?: string;
  backfillSyncedTotal: number;
  remoteWorkshopTotal?: number;
  lastSyncError?: string;
}

export interface CatalogStats {
  totalItems: number;
  activeItems: number;
  removedItems: number;
  privateItems: number;
  collectionsCount: number;
  overriddenItems: number;
  revisionsCount: number;
  auditLogsCount: number;
}

export interface CatalogMcpToolDescriptionsDto {
  catalogSearch?: string;
  catalogGetItem?: string;
  catalogGetImage?: string;
}

export interface CatalogMcpConfigDto {
  enabled: boolean;
  origin?: string;
  serverName?: string;
  instructions?: string;
  toolDescriptions: CatalogMcpToolDescriptionsDto;
  allowImages: boolean;
  maxResults: number;
  maxPage: number;
  imageMaxBytes: number;
}

export interface CatalogMcpStatus {
  config: CatalogMcpConfigDto;
  configRevision: string;
  defaultInstructions?: string;
  defaultToolDescriptions?: CatalogMcpToolDescriptionsDto;
  active: boolean;
  endpointUrl?: string;
  lastError?: string;
}

export interface CatalogOverviewResponse {
  stats: CatalogStats;
  steam: CatalogSteamStatus;
  sync: CatalogSyncStatus;
  mcp?: CatalogMcpStatus;
  configPath: string | null;
  bindAddr: string;
  dbPath: string;
}

export interface AdminFetchUpstreamResponse {
  items: WorkshopItemRecord[];
  removedIds: string[];
  unavailableIds: string[];
}

export interface AdminItemOverrideRequest {
  status: WorkshopItemStatus;
  title?: string;
  description?: string;
  fileUrl?: string;
  previewUrl?: string;
  dependencies?: WorkshopDependency[];
  reason?: string;
}

export interface ItemRevisionEntry {
  id: number;
  status: WorkshopItemStatus;
  title: string;
  timeUpdated?: number;
  dependencies: WorkshopDependency[];
  source: MetadataSource;
  recordedAt: string;
}

export interface AdminItemDetailResponse {
  item: WorkshopItemRecord;
  isAdminOverride: boolean;
  lastVerifiedAt: string;
  removedAt?: string;
  revisions: ItemRevisionEntry[];
}

export interface AuditLogEntry {
  id: number;
  workshopId?: string;
  actor: string;
  action: string;
  reason: string;
  status?: WorkshopItemStatus;
  timeUpdated?: number;
  createdAt: string;
}

export interface CatalogSearchFilter {
  q?: string;
  tag?: string;
  status?: WorkshopItemStatus | '';
  sort?: string;
  page?: number;
  pageSize?: number;
}

export const DEFAULT_MCP_STATUS: CatalogMcpStatus = {
  configRevision: '',
  config: {
    enabled: false,
    toolDescriptions: {},
    allowImages: false,
    maxResults: 20,
    maxPage: 20,
    imageMaxBytes: 2 * 1024 * 1024,
  },
  defaultInstructions: '',
  defaultToolDescriptions: {},
  active: false,
};
