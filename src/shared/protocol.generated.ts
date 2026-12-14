// Auto-generated from crates/l4a-protocol via ts-rs.
// Regenerate with: UPDATE_TS_BINDINGS=1 cargo test -p l4a-protocol ts_bindings_are_up_to_date

export type AddonId = string;

export type WorkshopId = string;

export type BundleId = string;

export type FolderId = string;

export type ProfileId = string;

export type IssueId = string;

export type TaskId = string;

export type WorkshopItemStatus = 'active' | 'removed' | 'private_or_unavailable' | 'unknown';

export type WorkshopFileType = 'item' | 'collection';

export type MetadataSource = 'catalog_server' | 'steam_kit' | 'steamworks_sdk' | 'steam_web_api' | 'local_vpk' | 'admin_override';

export type WorkshopDependency = { workshopId: WorkshopId, title?: string, required: boolean, };

export type WorkshopPreview = { previewId?: string, url?: string, youtubeVideoId?: string, previewType: number, };

export type WorkshopItemRecord = { workshopId: WorkshopId, fileType: WorkshopFileType, status: WorkshopItemStatus, title: string, description?: string, creatorSteamId?: string, creatorName?: string, previewUrl?: string, previews?: WorkshopPreview[], fileUrl?: string, fileSize?: number, timeCreated?: number, timeUpdated?: number, tags: string[], dependencies: WorkshopDependency[], collectionChildren: WorkshopId[], subscriptions?: number, favorites?: number, source: MetadataSource, fetchedAt: string, };

export type SearchSource = 'steam' | 'catalog';

export type SearchQuery = { query?: string, tag?: string, status?: WorkshopItemStatus, sort?: string, page?: number, pageSize?: number, language?: string, searchTarget?: 'all' | 'title' | 'description', fileType?: WorkshopFileType, searchSource?: SearchSource, };

export type SearchResponse = { items: WorkshopItemRecord[], total: number, page: number, pageSize: number, source: MetadataSource, };

export type FilterScoreTarget = 'overall' | 'gore' | 'nsfw' | 'max_category';

export type FlaggedItemAction = 'mark_only' | 'hide_image' | 'blur_card' | 'hide_card';

export type FilterFailureDisplay = 'notice' | 'as_flagged';

export type ExclusionDisplayLevel = 'normal' | 'lazy_load' | 'blur_image' | 'hide_image' | 'hide_text';

export type LocalFilterServiceState = 'stopped' | 'starting' | 'running' | 'error';

export type FilterDecisionSource = 'model_safe' | 'model_direct_flag';

export type FilterProbabilities = { prob: number, goreProb: number, nsfwProb: number, corpseProb?: number, corpsePileProb?: number, corpseReviewFloor?: number, fusionProb?: number, corpseImageIndices?: number[], textProb?: number, textGoreProb?: number, textNsfwProb?: number, titleProb?: number, descriptionProb?: number, imageProb?: number, imageGoreProb?: number, imageNsfwProb?: number, perImageProbs?: number[], scoringRevision?: string, };

export type ClientFilterConfig = { enabled: boolean, applyToWorkshop: boolean, applyToLibrary: boolean, localCommand: string, localWorkingDir?: string | null, autoStartLocalService: boolean, maxImages: number, scoreTarget: FilterScoreTarget, enableDirectFlag: boolean, flagThreshold: number, flaggedAction: FlaggedItemAction, failureDisplay: FilterFailureDisplay, subdivideModalities: boolean, modalityThreshold: number, };

export type FilterCacheClearResult = { count: number, cacheGeneration: number, };

export type LocalFilterStatus = { configured: boolean, serviceState: LocalFilterServiceState, runningPid?: number, modelName?: string, modelVersion?: string, visionProvider?: string, stageMessage?: string, lastError?: string, cacheGeneration?: number, };

export type FilterExclusionRecord = { addonId: AddonId, displayLevel: ExclusionDisplayLevel, bindFingerprint: boolean, boundFingerprint?: string, currentFingerprint?: string, fingerprintValid: boolean, note?: string, createdAt: string, updatedAt: string, };

export type UpsertFilterExclusionRequest = { addonId: AddonId, displayLevel: ExclusionDisplayLevel, 
/**
 * An omitted value preserves the existing binding on a display-only edit.
 */
bindFingerprint?: boolean, note?: string, };

export type FilterEvaluationTarget = { 
/**
 * Stable client-side target identifier (`addon:<AddonId>` or `ws:<WorkshopId>`).
 */
targetKey: string, addonId?: AddonId, workshopId?: WorkshopId, title: string, description?: string, tags: string[], 
/**
 * Ordered image sources: remote URLs (`https://...`), local cache keys (`addon_cover_...`), or data URLs.
 */
imageSources: string[], revisionHint?: string, bypassCache?: boolean, };

export type FilterItemVerdict = { targetKey: string, revisionHint?: string, flagged: boolean, decisionSource: FilterDecisionSource, evaluatedScore: number, probabilities: FilterProbabilities, textSensitive: boolean, titleSensitive: boolean, descriptionSensitive: boolean, imageSensitive: boolean, 
/**
 * Original slot indices in `FilterEvaluationTarget.image_sources` that were actually evaluated.
 */
evaluatedImageIndices: number[], 
/**
 * Original slot indices in `FilterEvaluationTarget.image_sources` marked sensitive.
 */
sensitiveImageIndices: number[], 
/**
 * Whether all selected media were scored and the verdict can be reused.
 */
complete: boolean, evaluatedAt: string, };

export type FilterTargetOutcome = { 'status': 'completed', verdict: FilterItemVerdict, complete: boolean, } | { 'status': 'failed', error: string, };

export type FilterEvaluationItemResult = { targetKey: string, } & ({ 'status': 'completed', verdict: FilterItemVerdict, complete: boolean, } | { 'status': 'failed', error: string, });

export type FilterEvaluationBatchResponse = { policySignature: string, cacheGeneration?: number, items: FilterEvaluationItemResult[], };

export type GameInstanceState = 'stopped' | 'launching' | 'waiting_for_engine' | 'running_secured' | 'elevation_required' | 'running_insecure_unattached' | 'connecting_hook' | 'hook_ready' | 'error';

export type GameSessionPhase = 'unknown' | 'main_menu' | 'loading_map' | 'in_game';

export type GameInstanceStatus = { state: GameInstanceState, phase: GameSessionPhase, pid?: number | null, exePath?: string | null, resolvedExePath?: string | null, hookDllStaged: boolean, insecureMode: boolean, canAttachHook: boolean, hookAttached: boolean, hookProtocolVersion?: number | null, currentMap?: string | null, currentGameMode?: string | null, svPureLevel?: number, serverVanillaMode?: boolean, addonsRestrictedByServer?: boolean, mountedVpkCount: number, mountedAddonVpks: string[], pendingMainMenuSync: boolean, lastError?: string | null, };

export type LaunchGameRequest = { extraArgs?: string | null, map?: string | null, };

export type HotplugSyncReport = { applied: boolean, phase: GameSessionPhase, unmountedVpks: string[], mountedVpks: string[], executedCommands: string[], deferredToMainMenu: boolean, warnings: string[], };

export type AddonDirType = 'loading' | 'workshop';

export type InstallState = 'installed' | 'uninstalled_known' | 'missing_file';

export type AddonNamePreference = 'workshop_title' | 'addon_title' | 'file_name';

export type InvalidCharReplace = 'space' | 'underscore' | 'empty';

export type MapEntry = { code: string, name: string, imagePath?: string, imageHint?: string, };

export type AddonSummary = { id: AddonId, workshopId?: WorkshopId, title: string, addonTitle?: string, workshopTitle?: string, author?: string, version?: string, installState: InstallState, primaryDir?: AddonDirType, enabled: boolean, currentFileName?: string, currentPath?: string, contentHash?: string, fileSize: number, filesCount: number, coverImage?: string, localCoverImage?: string, categories: string[], contentTags?: string[], maps: MapEntry[], dependencies?: WorkshopDependency[], hasDummyBypass: boolean, remoteStatus: WorkshopItemStatus, localTimeUpdated?: number, remoteTimeUpdated?: number, updateAvailable: boolean, addonInfo: Record<string, string>, };

export type RenameRuleConfig = { enableWorkshopIdPrefix: boolean, enableGroupPrefix: boolean, convertFullwidthToHalfwidth: boolean, replaceDots: boolean, cleanNonAscii: boolean, invalidCharReplace: InvalidCharReplace, maxFilenameLength: number, enableRemoveDoubleSpaces: boolean, measureUtf8PathLimit: boolean, };

export type RenamePreviewItem = { addonId: AddonId, currentFileName: string, targetFileName: string, conflict?: string, };

export type DesktopErrorCode = 'invalid_input' | 'not_found' | 'conflict' | 'io' | 'database' | 'config' | 'vpk' | 'network' | 'unsupported' | 'cancelled' | 'workshop' | 'recovery_required';

export type DesktopError = { code: DesktopErrorCode, message: string, };

export type AddonOperationOutcome = { 'status': 'applied' } | { 'status': 'unchanged' } | { 'status': 'failed', error: DesktopError, } | { 'status': 'not_attempted' };

export type AddonOperationResult = { addonId: AddonId, } & ({ 'status': 'applied' } | { 'status': 'unchanged' } | { 'status': 'failed', error: DesktopError, } | { 'status': 'not_attempted' });

export type AddonBatchReport = { items: AddonOperationResult[], refreshError?: DesktopError, };

export type GameUpdateDummyPolicy = 'ask' | 'auto_adopt_keep_customizations' | 'auto_keep_local_regenerate_dummy';

export type AppConfig = { loadingDir: string, workshopDir: string, downloadConcurrency: number, maxDownloadRetries: number, enableDummyBypass: boolean, autoAdoptNewWorkshopDownloads: boolean, gameUpdateDummyPolicy: GameUpdateDummyPolicy, disableSteamworksSdk: boolean, forceSteamworksSdkDownload: boolean, httpsOnly: boolean, catalogServerUrl?: string | null, sourceOrder: string[], addonNamePreference?: AddonNamePreference, collapseCampaignBundles?: boolean, useIdiomaticWeaponNames?: boolean, renameRules: RenameRuleConfig, filter: ClientFilterConfig, gameExePath?: string | null, gameLaunchArgs: string, inheritSteamLaunchArgs: boolean, enableHotplug: boolean, enableLiveHotplug: boolean, };

export type TaskKind = 'download' | 'sync' | 'scan';

export type TaskStatus = 'queued' | 'running' | 'completed' | 'failed' | 'cancelled';

export type TaskRecord = { id: TaskId, kind: TaskKind, status: TaskStatus, targetId: string, targetTitle?: string, progressPercent: number, message?: string, error?: string, createdAt: string, updatedAt: string, };

export type ReconcileIssueKind = 'dummy_overwritten_by_game_update' | 'new_workshop_auto_download' | 'duplicate_identical_vpk' | 'orphan_dummy' | 'stale_dummy_metadata' | 'disabled_workshop_conflict';

export type ReconcileAction = 'adopt_workshop_update' | 'keep_local_and_regenerate_dummy' | 'keep_workshop_delete_loading' | 'import_to_loading_and_create_dummy' | 'leave_in_workshop' | 'remove_orphan_dummy' | 'refresh_dummy' | 'enable_workshop_file' | 'ignore';

export type ReconcileBatchItem = { issueId: IssueId, action: ReconcileAction, };

export type ReconcileItemResult = { issueId: IssueId, action: ReconcileAction, ok: boolean, error?: DesktopError, };

export type ReconcileBatchReport = { items: ReconcileItemResult[], snapshot: DashboardSnapshot, };

export type ReconcileIssue = { id: IssueId, kind: ReconcileIssueKind, workshopId?: WorkshopId, addonId?: AddonId, loadingPath?: string, workshopPath?: string, summary: string, recommendedAction: ReconcileAction, availableActions: ReconcileAction[], resolved: boolean, detectedAt: string, };

export type UpdateAvailableItem = { addonId: AddonId, workshopId: WorkshopId, title: string, localTimeUpdated?: number, remoteTimeUpdated: number, source: MetadataSource, };

export type RemovedUpstreamItem = { addonId: AddonId, workshopId: WorkshopId, title: string, status: WorkshopItemStatus, localFilePreserved: boolean, detectedAt: string, };

export type ObsoleteDependencyHint = { dependencyWorkshopId: WorkshopId, dependencyAddonId?: AddonId, dependencyTitle?: string, removedFromParents: WorkshopId[], remainingActiveParents: WorkshopId[], canSafelyRemove: boolean, };

export type DependencyDiff = { parentWorkshopId: WorkshopId, parentTitle: string, addedDependencies: WorkshopId[], removedDependencies: WorkshopId[], };

export type CollectionSyncDiff = { collectionId: WorkshopId, title: string, addedItems: WorkshopId[], removedItems: WorkshopId[], };

export type SyncReport = { checkedItems: number, updatesAvailable: UpdateAvailableItem[], removedUpstream: RemovedUpstreamItem[], dependencyDiffs: DependencyDiff[], obsoleteDependencies: ObsoleteDependencyHint[], collectionDiffs: CollectionSyncDiff[], warnings: string[], };

export type BundleKind = 'dependency_graph' | 'campaign_parts' | 'manual';

export type BundleRecord = { id: BundleId, name: string, kind: BundleKind, locked: boolean, memberAddonIds: AddonId[], maps: MapEntry[], coverImage?: string, };

export type TrackedCollectionRecord = { collectionId: WorkshopId, title: string, description?: string, autoSync: boolean, memberWorkshopIds: WorkshopId[], removedUpstreamIds: WorkshopId[], lastSyncedAt?: string, };

export type FolderMode = 'normal' | 'single' | 'single_random' | 'lockstep';

export type FolderDeletePolicy = 'promote_children' | 'ungroup_subtree';

export type AddonFolder = { id: FolderId, parentId?: FolderId | null, name: string, mode: FolderMode, color?: string, note: string, sortOrder: number, addonIds: AddonId[], };

export type SaveFolderRequest = { id?: FolderId | null, parentId?: FolderId | null, name: string, mode: FolderMode, color?: string | null, note: string, sortOrder?: number | null, };

export type FolderToggleReport = { folderId: FolderId, enabledCount: number, disabledCount: number, selectedAddonIds: AddonId[], skippedWorkshopOnly: AddonId[], batch: AddonBatchReport, };

export type LoadoutProfile = { id: ProfileId, name: string, description: string, enabledAddonIds: AddonId[], };

export type ProfileApplyReport = { profileId: ProfileId, enabledCount: number, disabledCount: number, skippedWorkshopOnly: AddonId[], missingAddons: AddonId[], batch: AddonBatchReport, };

export type LoadPriorityState = { customOrderActive: boolean, orderedAddonIds: AddonId[], addonlistFound: boolean, addonlistOutOfSync: boolean, addonlistDisabledAddonIds: AddonId[], };

export type LoadPriorityApplyReport = { orderedCount: number, addonlistSynced: boolean, appliedLive: boolean, requiresRestart: boolean, warnings: string[], };

export type DashboardSnapshot = { hostOs?: string, config: AppConfig, addons: AddonSummary[], bundles: BundleRecord[], collections: TrackedCollectionRecord[], folders: AddonFolder[], profiles: LoadoutProfile[], openIssues: ReconcileIssue[], tasks: TaskRecord[], filterExclusions: FilterExclusionRecord[], cachedFilterVerdicts?: FilterItemVerdict[], filterPolicySignature?: string, filterCacheGeneration?: number, loadPriority?: LoadPriorityState, };

export type DependencyCheckResult = { workshopId: WorkshopId, dependencies: WorkshopDependency[], authoritative: boolean, };

export type CoreEvent = { 'type': 'snapshot_updated', externalChange: boolean, } | { 'type': 'download_progress', taskId: TaskId, workshopId: WorkshopId, title?: string | null, downloaded: number, total?: number | null, percent: number, speedBps?: number | null, } | { 'type': 'missing_dependencies_detected', parentWorkshopId: WorkshopId, parentTitle?: string | null, dependencies: WorkshopDependency[], } | { 'type': 'reconcile_issues_detected', count: number, } | { 'type': 'watch_error', message: string, } | { 'type': 'filter_verdicts_updated', verdicts: FilterItemVerdict[], policySignature?: string | null, cacheGeneration?: number, } | { 'type': 'local_filter_status_changed', status: LocalFilterStatus, } | { 'type': 'game_instance_status_changed', status: GameInstanceStatus, } | { 'type': 'addon_hotplug_applied', report: HotplugSyncReport, };

export type SteamAuthMode = 'anonymous' | 'account';

export type SteamConnectionState = 'disconnected' | 'connecting' | 'connected' | 'reconnecting' | 'error';

export type SteamAuthFlowKind = 'qr' | 'credentials';

export type SteamAuthFlowState = 'waiting_for_scan' | 'waiting_for_code' | 'authenticating' | 'succeeded' | 'failed';

export type AdminLoginResponse = { token: string, username: string, expiresAt: string, };

export type AdminSessionInfo = { authenticated: boolean, username?: string, expiresAt?: string, csrfToken?: string, };

export type SteamAuthFlowStatus = { flowId: string, kind: SteamAuthFlowKind, state: SteamAuthFlowState, challengeUrl?: string, qrSvg?: string, codePrompt?: string, accountName?: string, error?: string, updatedAt: string, };

export type CatalogSteamStatus = { providerName: string, mode: SteamAuthMode, connectionState: SteamConnectionState, steamId?: string, accountName?: string, cellId?: number, countryCode?: string, connectedSince?: string, totalRequests: number, failedRequests: number, lastError?: string, activeAuthFlow?: SteamAuthFlowStatus, };

export type CatalogSyncConfigDto = { enableReadThrough: boolean, itemTtlSecs: number, listingRecheckTtlSecs: number, enableIncrementalSync: boolean, incrementalIntervalSecs: number, incrementalPagesPerTick: number, enableBackfill: boolean, backfillIntervalSecs: number, backfillBatchSize: number, };

export type CatalogSyncStatus = { config: CatalogSyncConfigDto, incrementalRunning: boolean, lastIncrementalAt?: string, lastIncrementalUpserted: number, highWaterTimeUpdated?: number, backfillRunning: boolean, backfillCursor?: string, backfillSyncedTotal: number, remoteWorkshopTotal?: number, lastSyncError?: string, };

export type CatalogStats = { totalItems: number, activeItems: number, removedItems: number, privateItems: number, collectionsCount: number, overriddenItems: number, revisionsCount: number, auditLogsCount: number, };

export type CatalogMcpToolDescriptionsDto = { catalogSearch?: string, catalogGetItem?: string, catalogGetImage?: string, };

export type CatalogMcpConfigDto = { enabled: boolean, origin?: string, serverName?: string, instructions?: string, toolDescriptions: CatalogMcpToolDescriptionsDto, allowImages: boolean, maxResults: number, maxPage: number, imageMaxBytes: number, };

export type CatalogMcpStatus = { config: CatalogMcpConfigDto, configRevision: string, defaultInstructions?: string, defaultToolDescriptions?: CatalogMcpToolDescriptionsDto, active: boolean, endpointUrl?: string, lastError?: string, };

export type CatalogOverviewResponse = { stats: CatalogStats, steam: CatalogSteamStatus, sync: CatalogSyncStatus, mcp?: CatalogMcpStatus, configPath: string | null, bindAddr: string, dbPath: string, };

export type AdminFetchUpstreamResponse = { items: WorkshopItemRecord[], removedIds: WorkshopId[], unavailableIds: WorkshopId[], };

export type AdminItemOverrideRequest = { status: WorkshopItemStatus, title?: string, description?: string, fileUrl?: string, previewUrl?: string, dependencies?: WorkshopDependency[], reason?: string, };

export type ItemRevisionEntry = { id: number, status: WorkshopItemStatus, title: string, timeUpdated?: number, dependencies: WorkshopDependency[], source: MetadataSource, recordedAt: string, };

export type AdminItemDetailResponse = { item: WorkshopItemRecord, isAdminOverride: boolean, lastVerifiedAt: string, removedAt?: string, revisions: ItemRevisionEntry[], };

export type AuditLogEntry = { id: number, workshopId?: WorkshopId, actor: string, action: string, reason: string, status?: WorkshopItemStatus, timeUpdated?: number, createdAt: string, };
