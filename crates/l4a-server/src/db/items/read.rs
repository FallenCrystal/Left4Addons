use crate::db::codec::RowExt;
use crate::db::{OverlayItemMeta, ServerRepo, StoredItemMeta};
use chrono::{DateTime, Utc};
use l4a_protocol::{
    AdminItemDetailResponse, ItemRevisionEntry, MetadataSource, WorkshopCollectionRecord,
    WorkshopDependency, WorkshopFileType, WorkshopId, WorkshopItemRecord, WorkshopItemStatus,
};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Row};
use std::collections::{HashMap, HashSet};

const ITEM_META_COLUMNS: &str = "
    file_type, status, title, description, creator_steam_id,
    creator_name, preview_url, previews_json, file_url, file_size,
    time_created, time_updated, tags_json, collection_children_json,
    subscriptions, favorites, is_admin_override, source,
    fetched_at, removed_at, last_verified_at, steam_version,
    catalog_indexed, is_listed,
    COALESCE(visibility_verified_at, last_verified_at), consumer_appid";

fn stored_item_meta_from_row(
    workshop_id: WorkshopId,
    r: &Row<'_>,
    offset: usize,
) -> rusqlite::Result<StoredItemMeta> {
    let record = WorkshopItemRecord {
        workshop_id,
        file_type: r.json_enum(offset, WorkshopFileType::Item)?,
        status: r.json_enum(offset + 1, WorkshopItemStatus::Unknown)?,
        title: r.get(offset + 2)?,
        description: r.get(offset + 3)?,
        creator_steam_id: r.get(offset + 4)?,
        creator_name: r.get(offset + 5)?,
        preview_url: r.get(offset + 6)?,
        previews: r.json_or_default(offset + 7)?,
        file_url: r.get(offset + 8)?,
        file_size: r.get::<_, Option<i64>>(offset + 9)?.map(|v| v as u64),
        time_created: r.get(offset + 10)?,
        time_updated: r.get(offset + 11)?,
        tags: r.json_or_default(offset + 12)?,
        dependencies: Vec::new(),
        collection_children: r.json_or_default(offset + 13)?,
        subscriptions: r.get::<_, Option<i64>>(offset + 14)?.map(|v| v as u64),
        favorites: r.get::<_, Option<i64>>(offset + 15)?.map(|v| v as u64),
        source: r.json_enum(offset + 17, MetadataSource::CatalogServer)?,
        fetched_at: r.rfc3339_or(offset + 18, Utc::now())?,
    };
    Ok(StoredItemMeta {
        record,
        is_admin_override: r.bool_col(offset + 16)?,
        last_verified_at: r.rfc3339_or(offset + 20, DateTime::UNIX_EPOCH)?,
        visibility_verified_at: r.rfc3339_or(offset + 24, DateTime::UNIX_EPOCH)?,
        removed_at: r.opt_rfc3339_or_now(offset + 19)?,
        steam_version: r.get(offset + 21)?,
        catalog_indexed: r.bool_col(offset + 22)?,
        is_listed: r.opt_bool_col(offset + 23)?,
        consumer_appid: r.get(offset + 25)?,
    })
}

fn dedup_i64_ids(ids: &[WorkshopId]) -> Vec<i64> {
    let mut seen = HashSet::with_capacity(ids.len());
    ids.iter()
        .filter(|id| seen.insert(**id))
        .filter_map(|id| i64::try_from(id.as_u64()).ok())
        .collect()
}

impl ServerRepo {
    pub fn get_item(&self, workshop_id: WorkshopId) -> anyhow::Result<Option<StoredItemMeta>> {
        self.with_read_snapshot(|snapshot| Self::get_item_with_conn(snapshot, workshop_id))
    }

    pub fn get_item_tx(
        tx: &Connection,
        workshop_id: WorkshopId,
    ) -> anyhow::Result<Option<StoredItemMeta>> {
        Self::get_item_with_conn(tx, workshop_id)
    }

    pub(in crate::db) fn get_item_with_conn(
        conn: &Connection,
        workshop_id: WorkshopId,
    ) -> anyhow::Result<Option<StoredItemMeta>> {
        let Ok(wid_i64) = i64::try_from(workshop_id.as_u64()) else {
            return Ok(None);
        };
        let sql = format!("SELECT {ITEM_META_COLUMNS} FROM workshop_items WHERE workshop_id = ?1");
        let mut stmt = conn.prepare_cached(&sql)?;
        let row = stmt
            .query_row(params![wid_i64], |r| {
                stored_item_meta_from_row(workshop_id, r, 0)
            })
            .optional()?;

        let Some(mut meta) = row else {
            return Ok(None);
        };
        meta.record.dependencies = Self::load_active_deps(conn, workshop_id)?;
        Ok(Some(meta))
    }

    pub(in crate::db) fn get_items_with_conn(
        conn: &Connection,
        ids: &[WorkshopId],
    ) -> anyhow::Result<HashMap<WorkshopId, StoredItemMeta>> {
        let unique_i64 = dedup_i64_ids(ids);
        if unique_i64.is_empty() {
            return Ok(HashMap::new());
        }

        let mut out = HashMap::with_capacity(unique_i64.len());
        let mut found_i64 = Vec::with_capacity(unique_i64.len());
        for chunk in unique_i64.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(", ");
            let sql = format!(
                "SELECT workshop_id, {ITEM_META_COLUMNS}
                 FROM workshop_items
                 WHERE workshop_id IN ({placeholders})"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(chunk.iter().copied()), |r| {
                let raw_id: i64 = r.get(0)?;
                let wid = r.workshop_id(0)?;
                Ok((raw_id, wid, stored_item_meta_from_row(wid, r, 1)?))
            })?;
            for row in rows {
                let (raw_id, wid, meta) = row?;
                found_i64.push(raw_id);
                out.insert(wid, meta);
            }
        }

        if found_i64.is_empty() {
            return Ok(out);
        }

        for chunk in found_i64.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(", ");
            let sql = format!(
                "SELECT edge.parent_workshop_id,
                        edge.dep_workshop_id,
                        CASE WHEN dep.status = 'private_or_unavailable' THEN NULL ELSE edge.dep_title END,
                        edge.required
                 FROM workshop_item_dependencies edge
                 LEFT JOIN workshop_items dep ON dep.workshop_id = edge.dep_workshop_id
                 WHERE edge.parent_workshop_id IN ({placeholders}) AND edge.status = 'active'
                 ORDER BY edge.parent_workshop_id ASC, edge.dep_workshop_id ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(chunk.iter().copied()), |r| {
                Ok((
                    r.workshop_id(0)?,
                    WorkshopDependency {
                        workshop_id: r.workshop_id(1)?,
                        title: r.get(2)?,
                        required: r.bool_col(3)?,
                    },
                ))
            })?;
            for row in rows {
                let (parent_wid, dep) = row?;
                if let Some(meta) = out.get_mut(&parent_wid) {
                    meta.record.dependencies.push(dep);
                }
            }
        }

        Ok(out)
    }

    fn load_active_deps(
        conn: &Connection,
        parent_id: WorkshopId,
    ) -> anyhow::Result<Vec<WorkshopDependency>> {
        let Ok(parent_i64) = i64::try_from(parent_id.as_u64()) else {
            return Ok(Vec::new());
        };
        let mut stmt = conn.prepare_cached(
            "SELECT edge.dep_workshop_id,
                    CASE WHEN dep.status = 'private_or_unavailable' THEN NULL ELSE edge.dep_title END,
                    edge.required
             FROM workshop_item_dependencies edge
             LEFT JOIN workshop_items dep ON dep.workshop_id = edge.dep_workshop_id
             WHERE edge.parent_workshop_id = ?1 AND edge.status = 'active'
             ORDER BY edge.dep_workshop_id ASC",
        )?;
        let rows = stmt.query_map(params![parent_i64], |r| {
            Ok(WorkshopDependency {
                workshop_id: r.workshop_id(0)?,
                title: r.get(1)?,
                required: r.bool_col(2)?,
            })
        })?;
        let mut out = Vec::new();
        for dep in rows {
            out.push(dep?);
        }
        Ok(out)
    }

    pub fn get_batch(
        &self,
        ids: &[WorkshopId],
    ) -> anyhow::Result<(Vec<StoredItemMeta>, Vec<WorkshopId>)> {
        self.with_read_snapshot(|snapshot| {
            let map = Self::get_items_with_conn(snapshot, ids)?;
            let mut found = Vec::new();
            let mut missing = Vec::new();
            for id in ids {
                match map.get(id) {
                    Some(meta) => found.push(meta.clone()),
                    None => missing.push(*id),
                }
            }
            Ok((found, missing))
        })
    }

    /// Lightweight batched lookup for Steam search local overlays; full records are loaded only for admin overrides.
    pub(crate) fn get_overlay_batch(
        &self,
        ids: &[WorkshopId],
    ) -> anyhow::Result<HashMap<WorkshopId, OverlayItemMeta>> {
        let unique_i64 = dedup_i64_ids(ids);
        if unique_i64.is_empty() {
            return Ok(HashMap::new());
        }

        self.with_read_snapshot(|snapshot| {
            let mut out = HashMap::with_capacity(unique_i64.len());
            let mut override_ids = Vec::new();
            for chunk in unique_i64.chunks(500) {
                let placeholders = vec!["?"; chunk.len()].join(", ");
                let sql = format!(
                    "SELECT workshop_id, status, is_admin_override,
                            COALESCE(visibility_verified_at, last_verified_at),
                            steam_version, catalog_indexed, is_listed, creator_name
                     FROM workshop_items
                     WHERE workshop_id IN ({placeholders})"
                );
                let mut stmt = snapshot.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(chunk.iter().copied()), |r| {
                    Ok((
                        r.workshop_id(0)?,
                        OverlayItemMeta {
                            status: r.json_enum(1, WorkshopItemStatus::Unknown)?,
                            is_admin_override: r.bool_col(2)?,
                            visibility_verified_at: r.rfc3339_or(3, DateTime::UNIX_EPOCH)?,
                            steam_version: r.get(4)?,
                            catalog_indexed: r.bool_col(5)?,
                            is_listed: r.opt_bool_col(6)?,
                            creator_name: r.get(7)?,
                            override_record: None,
                        },
                    ))
                })?;
                for row in rows {
                    let (wid, meta) = row?;
                    if meta.is_admin_override {
                        override_ids.push(wid);
                    }
                    out.insert(wid, meta);
                }
            }
            if !override_ids.is_empty() {
                let mut overrides = Self::get_items_with_conn(snapshot, &override_ids)?;
                for wid in override_ids {
                    if let Some(full) = overrides.remove(&wid) {
                        if let Some(meta) = out.get_mut(&wid) {
                            meta.override_record = Some(full.record);
                        }
                    }
                }
            }
            Ok(out)
        })
    }

    pub fn get_admin_item_detail(
        &self,
        workshop_id: WorkshopId,
    ) -> anyhow::Result<Option<AdminItemDetailResponse>> {
        self.with_read_snapshot(|snapshot| {
            let Some(meta) = Self::get_item_with_conn(snapshot, workshop_id)? else {
                return Ok(None);
            };
            let revisions = Self::list_revisions_with_conn(snapshot, workshop_id)?;
            Ok(Some(AdminItemDetailResponse {
                item: meta.record,
                is_admin_override: meta.is_admin_override,
                last_verified_at: meta.last_verified_at,
                removed_at: meta.removed_at,
                revisions,
            }))
        })
    }

    pub fn get_collection(
        &self,
        collection_id: WorkshopId,
    ) -> anyhow::Result<Option<WorkshopCollectionRecord>> {
        self.with_read_snapshot(|snapshot| {
            let Some(meta) = Self::get_item_with_conn(snapshot, collection_id)? else {
                return Ok(None);
            };
            if meta.record.file_type != WorkshopFileType::Collection {
                return Ok(None);
            }
            let child_ids = meta.record.collection_children.clone();
            let child_map = Self::get_items_with_conn(snapshot, &child_ids)?;
            let mut items = Vec::with_capacity(child_ids.len());
            for cid in &child_ids {
                if let Some(child_meta) = child_map.get(cid) {
                    items.push(child_meta.record.clone());
                }
            }
            Ok(Some(WorkshopCollectionRecord {
                collection_id,
                status: meta.record.status,
                title: Some(meta.record.title),
                description: meta.record.description,
                preview_url: meta.record.preview_url,
                child_ids,
                items,
                source: MetadataSource::CatalogServer,
                fetched_at: meta.record.fetched_at,
            }))
        })
    }

    pub fn list_revisions(
        &self,
        workshop_id: WorkshopId,
    ) -> anyhow::Result<Vec<ItemRevisionEntry>> {
        let conn = self.lock_reader()?;
        Self::list_revisions_with_conn(&conn, workshop_id)
    }

    fn list_revisions_with_conn(
        conn: &Connection,
        workshop_id: WorkshopId,
    ) -> anyhow::Result<Vec<ItemRevisionEntry>> {
        let Ok(wid) = i64::try_from(workshop_id.as_u64()) else {
            return Ok(Vec::new());
        };
        let mut stmt = conn.prepare_cached(
            "SELECT id, status, title, time_updated, dependencies_json, source, recorded_at
             FROM workshop_item_revisions
             WHERE workshop_id = ?1
             ORDER BY id DESC
             LIMIT 100",
        )?;
        let rows = stmt.query_map(params![wid], |r| {
            Ok(ItemRevisionEntry {
                id: r.get(0)?,
                status: r.json_enum(1, WorkshopItemStatus::Unknown)?,
                title: r.get(2)?,
                time_updated: r.get(3)?,
                dependencies: r.json_or_default(4)?,
                source: r.json_enum(5, MetadataSource::SteamKit)?,
                recorded_at: r.rfc3339_or(6, Utc::now())?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }
}
