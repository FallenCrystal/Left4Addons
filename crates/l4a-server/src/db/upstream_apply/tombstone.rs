use crate::db::codec::{serialize_json_enum, workshop_id_to_i64};
use crate::db::counts::{CountsDelta, ItemCountBucket};
use crate::db::{ServerRepo, StoredItemMeta};
use chrono::{DateTime, Utc};
use l4a_protocol::{MetadataSource, WorkshopId, WorkshopItemStatus};
use rusqlite::{params, Connection};

impl ServerRepo {
    pub(super) fn apply_tombstone_tx(
        tx: &Connection,
        prev: &StoredItemMeta,
        observed_at: DateTime<Utc>,
        next_status: WorkshopItemStatus,
        source: MetadataSource,
        reason: &str,
        delta: &mut CountsDelta,
    ) -> anyhow::Result<()> {
        let wid = prev.record.workshop_id;
        let wid_i64 = workshop_id_to_i64(wid)?;
        let observed_at = observed_at.to_rfc3339();
        let before = prev.count_bucket();
        let after = tx
            .prepare_cached(
                "UPDATE workshop_items
                 SET status = ?2, file_url = NULL, source = ?3,
                     fetched_at = ?4, removed_at = COALESCE(removed_at, ?4),
                     last_verified_at = ?4, visibility_verified_at = ?4,
                     visibility_verified_epoch = NULL
                 WHERE workshop_id = ?1
                 RETURNING status, file_type, is_admin_override, catalog_indexed, is_listed",
            )?
            .query_row(
                params![
                    wid_i64,
                    serialize_json_enum(&next_status),
                    serialize_json_enum(&source),
                    observed_at,
                ],
                |r| ItemCountBucket::from_row(r, 0),
            )?;
        delta.record_item_change(Some(before), Some(after));

        if next_status == WorkshopItemStatus::PrivateOrUnavailable {
            Self::scrub_private_details_tx(tx, Some(wid), true)?;
        }
        if prev.record.status != next_status {
            let rev_record = Self::get_item_tx(tx, wid)?
                .ok_or_else(|| anyhow::anyhow!("更新墓碑后找不到工坊条目 {wid}"))?
                .record;
            Self::insert_revision_tx(tx, &rev_record, &Utc::now().to_rfc3339(), delta)?;
            Self::append_audit_log_tx(
                tx,
                Some(wid),
                "steamkit-sync",
                "tombstone_detected",
                reason,
                Some(next_status),
                prev.record.time_updated,
                delta,
            )?;
        }
        Ok(())
    }

    pub(in crate::db) fn scrub_private_row_tx(
        tx: &Connection,
        wid_i64: i64,
        update_index: bool,
    ) -> anyhow::Result<bool> {
        let deps_cleared = tx
            .prepare_cached(
                "UPDATE workshop_item_dependencies
                 SET dep_title = NULL
                 WHERE dep_workshop_id = ?1 AND dep_title IS NOT NULL",
            )?
            .execute(params![wid_i64])?;

        let deps_deleted = tx
            .prepare_cached(
                "DELETE FROM workshop_item_dependencies
                 WHERE parent_workshop_id = ?1
                   AND EXISTS (
                       SELECT 1 FROM workshop_items
                       WHERE workshop_id = ?1
                         AND status = 'private_or_unavailable'
                         AND is_admin_override = 0
                   )",
            )?
            .execute(params![wid_i64])?;

        let needs_fts_scrub = if update_index {
            tx.prepare_cached(
                "SELECT 1 FROM workshop_items
                 WHERE workshop_id = ?1
                   AND status = 'private_or_unavailable'
                   AND is_admin_override = 0
                   AND (title IS NOT 'Workshop #' || workshop_id
                        OR description IS NOT NULL OR creator_name IS NOT NULL)",
            )?
            .exists(params![wid_i64])?
        } else {
            false
        };

        let row_updated = tx
            .prepare_cached(
                "UPDATE workshop_items
                 SET title = 'Workshop #' || workshop_id, description = NULL,
                     creator_steam_id = NULL, creator_name = NULL, preview_url = NULL,
                     previews_json = '[]', file_url = NULL, file_size = NULL,
                     time_created = NULL, time_updated = NULL, tags_json = '[]',
                     collection_children_json = '[]', subscriptions = NULL, favorites = NULL,
                     visibility_verified_epoch = NULL
                 WHERE workshop_id = ?1
                   AND status = 'private_or_unavailable'
                   AND is_admin_override = 0
                   AND (title IS NOT 'Workshop #' || workshop_id
                        OR description IS NOT NULL
                        OR creator_steam_id IS NOT NULL OR creator_name IS NOT NULL
                        OR preview_url IS NOT NULL OR previews_json IS NOT '[]'
                        OR file_url IS NOT NULL OR file_size IS NOT NULL
                        OR time_created IS NOT NULL OR time_updated IS NOT NULL
                        OR tags_json IS NOT '[]' OR collection_children_json IS NOT '[]'
                        OR subscriptions IS NOT NULL OR favorites IS NOT NULL
                        OR visibility_verified_epoch IS NOT NULL)",
            )?
            .execute(params![wid_i64])?;

        if needs_fts_scrub {
            Self::upsert_search_index_tx(tx, wid_i64, &format!("Workshop #{wid_i64}"), None, None)?;
        }
        Ok(deps_cleared > 0 || deps_deleted > 0 || row_updated > 0 || needs_fts_scrub)
    }

    pub(in crate::db) fn scrub_private_details_tx(
        tx: &Connection,
        wid: Option<WorkshopId>,
        update_index: bool,
    ) -> anyhow::Result<()> {
        if let Some(wid) = wid {
            // Fast O(log N) primary-key / child-index path for single-item private tombstones.
            let wid_i64 = workshop_id_to_i64(wid)?;
            Self::scrub_private_row_tx(tx, wid_i64, update_index)?;
            return Ok(());
        }

        let mut stmt = tx.prepare(
            "SELECT workshop_id FROM workshop_items WHERE status = 'private_or_unavailable'",
        )?;
        let ids: Vec<i64> = stmt
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        for wid_i64 in ids {
            Self::scrub_private_row_tx(tx, wid_i64, update_index)?;
        }
        Ok(())
    }
}
