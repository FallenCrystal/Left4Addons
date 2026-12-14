use super::codec::RowExt;
use l4a_protocol::{CatalogStats, WorkshopFileType, WorkshopItemStatus};
use rusqlite::Row;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct CachedCounts {
    pub stats: CatalogStats,
    pub public_items: u64,
    pub public_collections: u64,
    pub public_active_items: u64,
    pub public_active_collections: u64,
}

#[derive(Clone, Copy)]
pub(super) struct CountsCacheEntry {
    pub(super) data_version: i64,
    pub(super) counts: CachedCounts,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct DbSnapshotVersion {
    write_seq: u64,
    data_version: i64,
}

impl DbSnapshotVersion {
    pub(super) fn new(write_seq: u64, data_version: i64) -> Self {
        Self {
            write_seq,
            data_version,
        }
    }

    pub(crate) fn write_seq(self) -> u64 {
        self.write_seq
    }

    pub(crate) fn is_not_older_than(self, other: Self) -> bool {
        self.write_seq > other.write_seq
            || (self.write_seq == other.write_seq && self.data_version >= other.data_version)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ItemCountBucket {
    pub status: WorkshopItemStatus,
    pub file_type: WorkshopFileType,
    pub is_admin_override: bool,
    pub catalog_indexed: bool,
    pub is_listed: Option<bool>,
}

impl ItemCountBucket {
    pub(super) fn from_row(row: &Row<'_>, offset: usize) -> rusqlite::Result<Self> {
        Ok(Self {
            status: row.get_enum(offset, WorkshopItemStatus::Unknown)?,
            file_type: row.get_enum(offset + 1, WorkshopFileType::Item)?,
            is_admin_override: row.get_bool(offset + 2)?,
            catalog_indexed: row.get_bool(offset + 3)?,
            is_listed: row.get_opt_bool(offset + 4)?,
        })
    }

    fn is_public(self) -> bool {
        self.catalog_indexed && self.is_listed == Some(true)
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub(super) struct CountsDelta {
    pub total_items: i64,
    pub active_items: i64,
    pub removed_items: i64,
    pub private_items: i64,
    pub collections_count: i64,
    pub overridden_items: i64,
    pub revisions_count: i64,
    pub audit_logs_count: i64,
    pub public_items: i64,
    pub public_collections: i64,
    pub public_active_items: i64,
    pub public_active_collections: i64,
}

impl CountsDelta {
    pub(super) fn record_item_change(
        &mut self,
        before: Option<ItemCountBucket>,
        after: Option<ItemCountBucket>,
    ) {
        if before == after {
            return;
        }
        if let Some(b) = before {
            self.add_bucket(b, -1);
        }
        if let Some(a) = after {
            self.add_bucket(a, 1);
        }
    }

    pub(super) fn add_bucket(&mut self, b: ItemCountBucket, sign: i64) {
        self.total_items += sign;
        match b.status {
            WorkshopItemStatus::Active => self.active_items += sign,
            WorkshopItemStatus::Removed => self.removed_items += sign,
            WorkshopItemStatus::PrivateOrUnavailable => self.private_items += sign,
            WorkshopItemStatus::Unknown => {}
        }
        if b.file_type == WorkshopFileType::Collection {
            self.collections_count += sign;
        }
        if b.is_admin_override {
            self.overridden_items += sign;
        }
        if b.is_public() {
            match b.file_type {
                WorkshopFileType::Item => {
                    self.public_items += sign;
                    if b.status == WorkshopItemStatus::Active {
                        self.public_active_items += sign;
                    }
                }
                WorkshopFileType::Collection => {
                    self.public_collections += sign;
                    if b.status == WorkshopItemStatus::Active {
                        self.public_active_collections += sign;
                    }
                }
            }
        }
    }

    pub(super) fn apply_to(self, counts: &mut CachedCounts) {
        fn add_signed(val: &mut u64, delta: i64) {
            if delta >= 0 {
                *val = val.saturating_add(delta as u64);
            } else {
                *val = val.saturating_sub(delta.unsigned_abs());
            }
        }
        add_signed(&mut counts.stats.total_items, self.total_items);
        add_signed(&mut counts.stats.active_items, self.active_items);
        add_signed(&mut counts.stats.removed_items, self.removed_items);
        add_signed(&mut counts.stats.private_items, self.private_items);
        add_signed(&mut counts.stats.collections_count, self.collections_count);
        add_signed(&mut counts.stats.overridden_items, self.overridden_items);
        add_signed(&mut counts.stats.revisions_count, self.revisions_count);
        add_signed(&mut counts.stats.audit_logs_count, self.audit_logs_count);
        add_signed(&mut counts.public_items, self.public_items);
        add_signed(&mut counts.public_collections, self.public_collections);
        add_signed(&mut counts.public_active_items, self.public_active_items);
        add_signed(
            &mut counts.public_active_collections,
            self.public_active_collections,
        );
    }
}
