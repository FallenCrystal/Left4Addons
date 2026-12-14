use crate::filter::{
    ClientFilterConfig, FilterExclusionRecord, FilterItemVerdict, LocalFilterStatus,
};
use crate::game::{GameInstanceStatus, HotplugSyncReport};
use crate::ids::{AddonId, BundleId, FolderId, IssueId, ProfileId, TaskId, WorkshopId};
use crate::workshop::{MetadataSource, WorkshopDependency, WorkshopItemStatus};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum AddonDirType {
    Loading,
    Workshop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum InstallState {
    Installed,
    UninstalledKnown,
    MissingFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileRole {
    RealAddon,
    DummyV1,
    DummyV2,
    Corrupted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct MapEntry {
    pub code: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhysicalFileRecord {
    pub path: String,
    pub dir_type: AddonDirType,
    pub file_name: String,
    pub enabled: bool,
    pub role: FileRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workshop_id: Option<WorkshopId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dummy_original_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dummy_original_time_updated: Option<i64>,
    pub file_size: u64,
    pub modified_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct AddonSummary {
    pub id: AddonId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workshop_id: Option<WorkshopId>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addon_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workshop_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub install_state: InstallState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_dir: Option<AddonDirType>,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_file_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    pub file_size: u64,
    pub files_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_cover_image: Option<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    #[cfg_attr(test, ts(as = "Option<Vec<String>>", optional))]
    pub content_tags: Vec<String>,
    #[serde(default)]
    pub maps: Vec<MapEntry>,
    #[serde(default)]
    #[cfg_attr(test, ts(as = "Option<Vec<WorkshopDependency>>", optional))]
    pub dependencies: Vec<WorkshopDependency>,
    #[serde(default)]
    pub has_dummy_bypass: bool,
    #[serde(default)]
    pub remote_status: WorkshopItemStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_time_updated: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_time_updated: Option<i64>,
    #[serde(default)]
    pub update_available: bool,
    #[serde(default)]
    pub addon_info: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ReconcileIssueKind {
    /// `loading/` 存在托管 VPK，且 `workshop/` 出现新的真实 VPK（原 Dummy 被游戏更新覆写）。
    DummyOverwrittenByGameUpdate,
    /// `workshop/` 出现全新未托管的真实 VPK（游戏启动或联机自动下载了新组件）。
    NewWorkshopAutoDownload,
    /// 两个目录存在完全相同指纹的真实 VPK。
    DuplicateIdenticalVpk,
    /// `workshop/` 存在孤儿 Dummy，但 `loading/` 对应真实 VPK 已不在。
    OrphanDummy,
    /// Dummy 仍为旧版 v1 或元信息指纹与 `loading/` 真实 VPK 不一致。
    StaleDummyMetadata,
    /// `workshop/` 目录内存在 `.vpk.disabled` 文件。
    DisabledWorkshopConflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ReconcileAction {
    /// 采用 `workshop/` 更新覆盖 `loading/`（保留自定义文件名、启用状态和所有分组），并重建 v2 Dummy。
    AdoptWorkshopUpdate,
    /// 丢弃 `workshop/` 更新，保留当前 `loading/` 版本并重建 v2 Dummy。
    KeepLocalAndRegenerateDummy,
    /// 删除 `loading/` 旧副本，回归由 `workshop/` 直接托管。
    KeepWorkshopDeleteLoading,
    /// 将 `workshop/` 新组件移入 `loading/`（按重命名规则）并在 `workshop/` 生成 v2 Dummy。
    ImportToLoadingAndCreateDummy,
    /// 保留在 `workshop/` 作为普通工坊模组管理。
    LeaveInWorkshop,
    /// 删除孤儿 Dummy 文件。
    RemoveOrphanDummy,
    /// 基于当前 `loading/` 真实 VPK 重新生成或升级为 v2 Dummy。
    RefreshDummy,
    /// 将 `workshop/` 中被禁用的文件恢复为 `.vpk`。
    EnableWorkshopFile,
    /// 暂时忽略此对账提示。
    Ignore,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ReconcileBatchItem {
    pub issue_id: IssueId,
    pub action: ReconcileAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct ReconcileItemResult {
    pub issue_id: IssueId,
    pub action: ReconcileAction,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<DesktopError>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ReconcileBatchReport {
    pub items: Vec<ReconcileItemResult>,
    pub snapshot: DashboardSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct ReconcileIssue {
    pub id: IssueId,
    pub kind: ReconcileIssueKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workshop_id: Option<WorkshopId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addon_id: Option<AddonId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loading_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workshop_path: Option<String>,
    pub summary: String,
    pub recommended_action: ReconcileAction,
    pub available_actions: Vec<ReconcileAction>,
    pub resolved: bool,
    pub detected_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct UpdateAvailableItem {
    pub addon_id: AddonId,
    pub workshop_id: WorkshopId,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_time_updated: Option<i64>,
    pub remote_time_updated: i64,
    pub source: MetadataSource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct RemovedUpstreamItem {
    pub addon_id: AddonId,
    pub workshop_id: WorkshopId,
    pub title: String,
    pub status: WorkshopItemStatus,
    pub local_file_preserved: bool,
    pub detected_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct ObsoleteDependencyHint {
    pub dependency_workshop_id: WorkshopId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dependency_addon_id: Option<AddonId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dependency_title: Option<String>,
    pub removed_from_parents: Vec<WorkshopId>,
    pub remaining_active_parents: Vec<WorkshopId>,
    pub can_safely_remove: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct DependencyDiff {
    pub parent_workshop_id: WorkshopId,
    pub parent_title: String,
    pub added_dependencies: Vec<WorkshopId>,
    pub removed_dependencies: Vec<WorkshopId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct CollectionSyncDiff {
    pub collection_id: WorkshopId,
    pub title: String,
    pub added_items: Vec<WorkshopId>,
    pub removed_items: Vec<WorkshopId>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub checked_items: usize,
    pub updates_available: Vec<UpdateAvailableItem>,
    pub removed_upstream: Vec<RemovedUpstreamItem>,
    pub dependency_diffs: Vec<DependencyDiff>,
    pub obsolete_dependencies: Vec<ObsoleteDependencyHint>,
    pub collection_diffs: Vec<CollectionSyncDiff>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum BundleKind {
    DependencyGraph,
    CampaignParts,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct BundleRecord {
    pub id: BundleId,
    pub name: String,
    pub kind: BundleKind,
    pub locked: bool,
    pub member_addon_ids: Vec<AddonId>,
    #[serde(default)]
    pub maps: Vec<MapEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_image: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct TrackedCollectionRecord {
    pub collection_id: WorkshopId,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub auto_sync: bool,
    #[serde(default)]
    pub member_workshop_ids: Vec<WorkshopId>,
    #[serde(default)]
    pub removed_upstream_ids: Vec<WorkshopId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_synced_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum FolderMode {
    /// 普通多选文件夹：子项自由启停，支持整组批量开关。
    #[default]
    Normal,
    /// 单选互斥文件夹：同一时间仅保留一个直接子项（组件、整合包或子文件夹）启用。
    Single,
    /// 随机单选文件夹：单选互斥，并支持一键随机切换。
    SingleRandom,
    /// 联动文件夹：切换任意成员时同步切换整个文件夹内托管组件。
    Lockstep,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct AddonFolder {
    pub id: FolderId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional = nullable))]
    pub parent_id: Option<FolderId>,
    pub name: String,
    #[serde(default)]
    pub mode: FolderMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub sort_order: i32,
    #[serde(default)]
    pub addon_ids: Vec<AddonId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields = nullable))]
#[serde(rename_all = "camelCase")]
pub struct SaveFolderRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<FolderId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<FolderId>,
    pub name: String,
    #[serde(default)]
    pub mode: FolderMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default)]
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_order: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum FolderDeletePolicy {
    /// 删除文件夹，并将直接子文件夹与直接组件上移至父文件夹（或未整理）。
    #[default]
    PromoteChildren,
    /// 删除该文件夹及其全部子文件夹，树下所有组件回到未整理状态（不删除磁盘文件）。
    UngroupSubtree,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct FolderToggleReport {
    pub folder_id: FolderId,
    pub enabled_count: usize,
    pub disabled_count: usize,
    #[serde(default)]
    pub selected_addon_ids: Vec<AddonId>,
    #[serde(default)]
    pub skipped_workshop_only: Vec<AddonId>,
    pub batch: AddonBatchReport,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct LoadoutProfile {
    pub id: ProfileId,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub enabled_addon_ids: Vec<AddonId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ProfileApplyReport {
    pub profile_id: ProfileId,
    pub enabled_count: usize,
    pub disabled_count: usize,
    pub skipped_workshop_only: Vec<AddonId>,
    pub missing_addons: Vec<AddonId>,
    pub batch: AddonBatchReport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum InvalidCharReplace {
    Space,
    #[default]
    Underscore,
    Empty,
}

/// L4D2 底层组件绝对路径缓冲区为 `char _[128]`，扣除结尾 NUL 字节后最多容纳 127 字节。
pub const L4D2_MAX_ADDON_PATH_BYTES: usize = 127;
/// 指定的非零最大文件名长度下限（0 表示不限；否则至少为 10 个字符以保证合理文件名与 `.vpk` 后缀）。
pub const MIN_MAX_FILENAME_LENGTH: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", default)]
pub struct RenameRuleConfig {
    pub enable_workshop_id_prefix: bool,
    pub enable_group_prefix: bool,
    pub convert_fullwidth_to_halfwidth: bool,
    pub replace_dots: bool,
    #[serde(alias = "cleanSpecialChars", alias = "clean_special_chars")]
    pub clean_non_ascii: bool,
    pub invalid_char_replace: InvalidCharReplace,
    pub max_filename_length: usize,
    pub enable_remove_double_spaces: bool,
    pub measure_utf8_path_limit: bool,
}

impl Default for RenameRuleConfig {
    fn default() -> Self {
        Self {
            enable_workshop_id_prefix: true,
            enable_group_prefix: true,
            convert_fullwidth_to_halfwidth: true,
            replace_dots: true,
            clean_non_ascii: false,
            invalid_char_replace: InvalidCharReplace::Underscore,
            max_filename_length: 0,
            enable_remove_double_spaces: true,
            measure_utf8_path_limit: cfg!(not(target_os = "windows")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct RenamePreviewItem {
    pub addon_id: AddonId,
    pub current_file_name: String,
    pub target_file_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum DesktopErrorCode {
    InvalidInput,
    NotFound,
    Conflict,
    Io,
    Database,
    Config,
    Vpk,
    Network,
    Unsupported,
    Cancelled,
    Workshop,
    RecoveryRequired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct DesktopError {
    pub code: DesktopErrorCode,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AddonOperationOutcome {
    Applied,
    Unchanged,
    Failed { error: DesktopError },
    NotAttempted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct AddonOperationResult {
    pub addon_id: AddonId,
    #[serde(flatten)]
    pub outcome: AddonOperationOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct AddonBatchReport {
    pub items: Vec<AddonOperationResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_error: Option<DesktopError>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum GameUpdateDummyPolicy {
    #[default]
    Ask,
    AutoAdoptKeepCustomizations,
    AutoKeepLocalRegenerateDummy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum AddonNamePreference {
    #[default]
    WorkshopTitle,
    AddonTitle,
    FileName,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields = nullable))]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    pub loading_dir: String,
    pub workshop_dir: String,
    #[serde(default = "default_concurrency")]
    pub download_concurrency: usize,
    #[serde(default = "default_retries")]
    pub max_download_retries: usize,
    #[serde(default)]
    pub enable_dummy_bypass: bool,
    #[serde(default)]
    pub auto_adopt_new_workshop_downloads: bool,
    #[serde(default)]
    pub game_update_dummy_policy: GameUpdateDummyPolicy,
    #[serde(default)]
    pub disable_steamworks_sdk: bool,
    #[serde(default)]
    pub force_steamworks_sdk_download: bool,
    #[serde(default = "crate::default_true")]
    pub https_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_server_url: Option<String>,
    #[serde(default = "default_provider_order")]
    pub source_order: Vec<String>,
    #[serde(default)]
    #[cfg_attr(test, ts(as = "Option<AddonNamePreference>", optional))]
    pub addon_name_preference: AddonNamePreference,
    #[serde(default = "crate::default_true")]
    #[cfg_attr(test, ts(as = "Option<bool>", optional))]
    pub collapse_campaign_bundles: bool,
    #[serde(default = "crate::default_true")]
    #[cfg_attr(test, ts(as = "Option<bool>", optional))]
    pub use_idiomatic_weapon_names: bool,
    #[serde(default)]
    pub rename_rules: RenameRuleConfig,
    #[serde(default)]
    pub filter: ClientFilterConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_exe_path: Option<String>,
    #[serde(default)]
    pub game_launch_args: String,
    #[serde(default = "crate::default_true")]
    pub inherit_steam_launch_args: bool,
    #[serde(default)]
    pub enable_hotplug: bool,
    #[serde(default = "crate::default_true")]
    pub enable_live_hotplug: bool,
}

fn default_concurrency() -> usize {
    2
}

fn default_retries() -> usize {
    3
}

fn default_provider_order() -> Vec<String> {
    vec![
        "catalog-server".to_string(),
        "steamworks-sdk".to_string(),
        "steam-web-api".to_string(),
    ]
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            loading_dir: String::new(),
            workshop_dir: String::new(),
            download_concurrency: default_concurrency(),
            max_download_retries: default_retries(),
            enable_dummy_bypass: false,
            auto_adopt_new_workshop_downloads: false,
            game_update_dummy_policy: GameUpdateDummyPolicy::default(),
            disable_steamworks_sdk: false,
            force_steamworks_sdk_download: false,
            https_only: true,
            catalog_server_url: None,
            source_order: default_provider_order(),
            addon_name_preference: AddonNamePreference::default(),
            collapse_campaign_bundles: true,
            use_idiomatic_weapon_names: true,
            rename_rules: RenameRuleConfig::default(),
            filter: ClientFilterConfig::default(),
            game_exe_path: None,
            game_launch_args: String::new(),
            inherit_steam_launch_args: true,
            enable_hotplug: false,
            enable_live_hotplug: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Download,
    Sync,
    Scan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct TaskRecord {
    pub id: TaskId,
    pub kind: TaskKind,
    pub status: TaskStatus,
    pub target_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_title: Option<String>,
    pub progress_percent: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct LoadPriorityState {
    #[serde(default)]
    pub custom_order_active: bool,
    #[serde(default)]
    pub ordered_addon_ids: Vec<AddonId>,
    #[serde(default)]
    pub addonlist_found: bool,
    #[serde(default)]
    pub addonlist_out_of_sync: bool,
    #[serde(default)]
    pub addonlist_disabled_addon_ids: Vec<AddonId>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct LoadPriorityApplyReport {
    pub ordered_count: usize,
    pub addonlist_synced: bool,
    pub applied_live: bool,
    pub requires_restart: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct DashboardSnapshot {
    #[serde(default = "default_host_os")]
    #[cfg_attr(test, ts(as = "Option<String>", optional))]
    pub host_os: String,
    pub config: AppConfig,
    pub addons: Vec<AddonSummary>,
    pub bundles: Vec<BundleRecord>,
    pub collections: Vec<TrackedCollectionRecord>,
    pub folders: Vec<AddonFolder>,
    pub profiles: Vec<LoadoutProfile>,
    pub open_issues: Vec<ReconcileIssue>,
    pub tasks: Vec<TaskRecord>,
    #[serde(default)]
    pub filter_exclusions: Vec<FilterExclusionRecord>,
    #[serde(default)]
    #[cfg_attr(test, ts(as = "Option<Vec<FilterItemVerdict>>", optional))]
    pub cached_filter_verdicts: Vec<FilterItemVerdict>,
    #[serde(default)]
    #[cfg_attr(test, ts(as = "Option<String>", optional))]
    pub filter_policy_signature: String,
    #[serde(default)]
    #[cfg_attr(test, ts(as = "Option<u64>", optional))]
    pub filter_cache_generation: u64,
    #[serde(default)]
    #[cfg_attr(test, ts(as = "Option<LoadPriorityState>", optional))]
    pub load_priority: LoadPriorityState,
}

fn default_host_os() -> String {
    std::env::consts::OS.to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct DependencyCheckResult {
    pub workshop_id: WorkshopId,
    #[serde(default)]
    pub dependencies: Vec<WorkshopDependency>,
    pub authoritative: bool,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum CoreEvent {
    SnapshotUpdated {
        external_change: bool,
    },
    DownloadProgress {
        task_id: TaskId,
        workshop_id: WorkshopId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional = nullable))]
        title: Option<String>,
        downloaded: u64,
        #[cfg_attr(test, ts(optional = nullable))]
        total: Option<u64>,
        percent: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional = nullable))]
        speed_bps: Option<u64>,
    },
    MissingDependenciesDetected {
        parent_workshop_id: WorkshopId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional = nullable))]
        parent_title: Option<String>,
        #[serde(default)]
        dependencies: Vec<WorkshopDependency>,
    },
    ReconcileIssuesDetected {
        count: usize,
    },
    WatchError {
        message: String,
    },
    FilterVerdictsUpdated {
        verdicts: Vec<FilterItemVerdict>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional = nullable))]
        policy_signature: Option<String>,
        #[serde(default)]
        #[cfg_attr(test, ts(as = "Option<u64>", optional))]
        cache_generation: u64,
    },
    LocalFilterStatusChanged {
        status: LocalFilterStatus,
    },
    GameInstanceStatusChanged {
        status: GameInstanceStatus,
    },
    AddonHotplugApplied {
        report: HotplugSyncReport,
    },
}
