use super::row_ext::RowExt;
use super::LocalDb;
use crate::error::CoreError;
use l4a_protocol::{TrackedCollectionRecord, WorkshopId};
use rusqlite::{params, Connection, Row};
use std::collections::{HashMap, HashSet};

fn map_tracked_collection_row(r: &Row<'_>) -> rusqlite::Result<TrackedCollectionRecord> {
    Ok(TrackedCollectionRecord {
        collection_id: r.get_wid(0)?,
        title: r.get(1)?,
        description: r.get(2)?,
        auto_sync: r.get_bool(3)?,
        member_workshop_ids: Vec::new(),
        removed_upstream_ids: r.get_json(4, Vec::new)?,
        last_synced_at: r.get_opt_rfc3339(5)?,
    })
}

impl LocalDb {
    pub(super) fn query_tracked_collections_tx(
        conn: &Connection,
        only_id: Option<WorkshopId>,
    ) -> Result<Vec<TrackedCollectionRecord>, CoreError> {
        let filter_id = only_id.map(|w| w.as_u64() as i64);
        let mut list = conn
            .prepare(
                "SELECT collection_id, title, description, auto_sync, removed_upstream_json, last_synced_at
                 FROM tracked_collections WHERE (?1 IS NULL OR collection_id = ?1)
                 ORDER BY title COLLATE NOCASE ASC",
            )?
            .query_map(params![filter_id], map_tracked_collection_row)?
            .collect::<Result<Vec<_>, _>>()?;
        if list.is_empty() {
            return Ok(list);
        }

        let mut by_collection: HashMap<WorkshopId, Vec<WorkshopId>> = HashMap::new();
        let mut mem_stmt = conn.prepare_cached(
            "SELECT collection_id, workshop_id FROM collection_items
             WHERE (?1 IS NULL OR collection_id = ?1)
             ORDER BY position ASC",
        )?;
        for row in mem_stmt.query_map(params![filter_id], |r| Ok((r.get_wid(0)?, r.get_wid(1)?)))? {
            let (cid, wid) = row?;
            by_collection.entry(cid).or_default().push(wid);
        }
        for c in &mut list {
            if let Some(members) = by_collection.remove(&c.collection_id) {
                c.member_workshop_ids = members;
            }
        }
        Ok(list)
    }

    pub fn list_tracked_collections(&self) -> Result<Vec<TrackedCollectionRecord>, CoreError> {
        Self::query_tracked_collections_tx(&*self.lock_conn()?, None)
    }

    pub fn get_tracked_collection(
        &self,
        collection_id: WorkshopId,
    ) -> Result<Option<TrackedCollectionRecord>, CoreError> {
        Ok(Self::query_tracked_collections_tx(&*self.lock_conn()?, Some(collection_id))?.pop())
    }

    pub fn save_tracked_collection(&self, col: &TrackedCollectionRecord) -> Result<(), CoreError> {
        self.write(|tx| Self::save_tracked_collection_tx(tx, col))
    }

    pub(crate) fn save_tracked_collection_tx(
        tx: &Connection,
        col: &TrackedCollectionRecord,
    ) -> Result<(), CoreError> {
        let cid = col.collection_id.as_u64() as i64;
        tx.execute(
            "INSERT INTO tracked_collections (collection_id, title, description, auto_sync, removed_upstream_json, last_synced_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(collection_id) DO UPDATE SET
                 title = excluded.title, description = COALESCE(excluded.description, tracked_collections.description),
                 auto_sync = excluded.auto_sync, removed_upstream_json = excluded.removed_upstream_json,
                 last_synced_at = excluded.last_synced_at",
            params![
                cid,
                col.title,
                col.description,
                i64::from(col.auto_sync),
                serde_json::to_string(&col.removed_upstream_ids).unwrap_or_else(|_| "[]".into()),
                col.last_synced_at.map(|d| d.to_rfc3339()),
            ],
        )?;
        tx.execute(
            "DELETE FROM collection_items WHERE collection_id = ?1",
            params![cid],
        )?;
        let mut seen = HashSet::new();
        for (pos, wid) in col
            .member_workshop_ids
            .iter()
            .filter(|w| seen.insert(*w))
            .enumerate()
        {
            tx.execute(
                "INSERT OR IGNORE INTO collection_items (collection_id, workshop_id, position) VALUES (?1, ?2, ?3)",
                params![cid, wid.as_u64() as i64, pos as i64],
            )?;
        }
        Ok(())
    }

    pub fn delete_tracked_collection(&self, collection_id: WorkshopId) -> Result<(), CoreError> {
        self.lock_conn()?.execute(
            "DELETE FROM tracked_collections WHERE collection_id = ?1",
            params![collection_id.as_u64() as i64],
        )?;
        Ok(())
    }
}
