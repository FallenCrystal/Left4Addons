import type { CatalogMcpStatus, WorkshopItemStatus } from '../../src/shared/protocol.generated';

export type {
  AdminFetchUpstreamResponse,
  AdminItemDetailResponse,
  AdminItemOverrideRequest,
  AdminLoginResponse,
  AdminSessionInfo,
  AuditLogEntry,
  CatalogMcpConfigDto,
  CatalogMcpStatus,
  CatalogMcpToolDescriptionsDto,
  CatalogOverviewResponse,
  CatalogStats,
  CatalogSteamStatus,
  CatalogSyncConfigDto,
  CatalogSyncStatus,
  ItemRevisionEntry,
  MetadataSource,
  SearchResponse,
  SteamAuthFlowKind,
  SteamAuthFlowState,
  SteamAuthFlowStatus,
  SteamAuthMode,
  SteamConnectionState,
  WorkshopDependency,
  WorkshopFileType,
  WorkshopItemRecord,
  WorkshopItemStatus,
  WorkshopPreview,
} from '../../src/shared/protocol.generated';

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
