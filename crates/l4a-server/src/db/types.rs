use super::counts::ItemCountBucket;
use chrono::{DateTime, Utc};
use l4a_protocol::{WorkshopItemRecord, WorkshopItemStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RestrictionKind {
    Removed,
    PrivateOrUnavailable,
    UnlistedSearchOnly,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct RestrictionMarker {
    pub kind: RestrictionKind,
    pub observed_at: DateTime<Utc>,
    pub steam_version: Option<i64>,
}

pub(crate) fn is_stale_steam_version(cached: Option<i64>, incoming: Option<i64>) -> bool {
    cached
        .zip(incoming)
        .is_some_and(|(cached_ver, incoming_ver)| incoming_ver < cached_ver)
}

#[derive(Debug, Clone)]
pub struct StoredItemMeta {
    pub record: WorkshopItemRecord,
    pub is_admin_override: bool,
    pub last_verified_at: DateTime<Utc>,
    pub visibility_verified_at: DateTime<Utc>,
    pub removed_at: Option<DateTime<Utc>>,
    pub(super) steam_version: Option<i64>,
    pub(super) catalog_indexed: bool,
    pub is_listed: Option<bool>,
    pub(crate) consumer_appid: Option<u32>,
}

impl StoredItemMeta {
    pub(crate) fn is_in_public_catalog(&self) -> bool {
        self.catalog_indexed && self.is_listed == Some(true)
    }

    pub(super) fn count_bucket(&self) -> ItemCountBucket {
        ItemCountBucket {
            status: self.record.status,
            file_type: self.record.file_type,
            is_admin_override: self.is_admin_override,
            catalog_indexed: self.catalog_indexed,
            is_listed: self.is_listed,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct OverlayItemMeta {
    pub status: WorkshopItemStatus,
    pub is_admin_override: bool,
    pub visibility_verified_at: DateTime<Utc>,
    pub steam_version: Option<i64>,
    pub catalog_indexed: bool,
    pub is_listed: Option<bool>,
    pub creator_name: Option<String>,
    pub override_record: Option<WorkshopItemRecord>,
}

impl OverlayItemMeta {
    pub(crate) fn is_in_public_catalog(&self) -> bool {
        self.catalog_indexed && self.is_listed == Some(true)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogIndexPolicy {
    /// 仅写入或刷新按 ID 穿透缓存，不将未收录条目暴露到公开工坊首页与搜索。
    CacheOnly,
    /// Search can warm the by-ID cache while indexed metadata remains owned by catalog sync.
    RefreshUnindexedCache,
    /// 仅在本地尚无任何记录时以 `CacheOnly` 写入，避免非英文搜索预热覆盖英文主记录。
    InsertOnlyCache,
    /// 将公开条目纳入目录索引，供公开工坊首页与检索展示。
    IndexInCatalog,
}

#[derive(Debug, Default, Clone)]
pub struct UpstreamApplySummary {
    pub active_upserted: u64,
    /// Catalog promotions that preserved a newer cached snapshot.
    pub catalog_promoted: u64,
    pub tombstoned: u64,
    pub skipped_overrides: u64,
    pub skipped_stale: u64,
}

impl UpstreamApplySummary {
    pub(crate) fn active_written(&self) -> u64 {
        self.active_upserted + self.catalog_promoted
    }
}
