use super::ddl::{OBSOLETE_INDEXES, V2_STATUS_INDEX};
use super::helpers::{
    check_migration_aborted, checkpoint_and_shrink, has_index, next_workshop_id_upper_bound,
    passive_checkpoint, set_phase,
};
use super::{
    LOG_PROGRESS_EVERY_ROWS, PASSIVE_CHECKPOINT_EVERY_CHUNKS, STATE_LEGACY_BACKFILL_STEAM_VERSION,
    STATE_LEGACY_BACKFILL_VISIBILITY_AT,
};
use crate::db::{MigrationProgress, ServerRepo, STATE_DATA_MIGRATION_VERSION};
use rusqlite::{params, Connection, TransactionBehavior};
use std::time::Instant;

const MIGRATION_CHUNK_ROWS: i64 = 2_000;
const MIGRATION_SCAN_CHUNK_ROWS: i64 = 5_000;
const MIGRATION_SCRUB_BATCH: usize = 500;

#[allow(clippy::too_many_arguments)]
fn run_legacy_backfill_chunks(
    conn: &mut Connection,
    is_wal: bool,
    announce: bool,
    progress: Option<&MigrationProgress>,
    state_key: &str,
    phase_msg: &str,
    first_sql: &str,
    next_sql: &str,
    done_log: &str,
) -> anyhow::Result<()> {
    if ServerRepo::get_sync_state_with_conn(conn, state_key)?.is_none() {
        return Ok(());
    }
    set_phase(progress, phase_msg);
    let mut after: Option<i64> = None;
    let mut chunks = 0usize;
    let mut dirty_chunks = 0usize;
    loop {
        check_migration_aborted(progress)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (Some(hi), _) = next_workshop_id_upper_bound(&tx, after, MIGRATION_CHUNK_ROWS)? else {
            tx.execute("DELETE FROM sync_state WHERE key = ?1", params![state_key])?;
            tx.commit()?;
            break;
        };
        let changed = match after {
            Some(prev) => tx.prepare_cached(next_sql)?.execute(params![prev, hi])?,
            None => tx.prepare_cached(first_sql)?.execute(params![hi])?,
        };
        tx.commit()?;
        after = Some(hi);
        chunks += 1;
        if changed > 0 {
            dirty_chunks += 1;
        }
        if chunks.is_multiple_of(PASSIVE_CHECKPOINT_EVERY_CHUNKS) && dirty_chunks > 0 {
            passive_checkpoint(conn, is_wal);
        }
    }
    if dirty_chunks > 0 {
        checkpoint_and_shrink(conn, is_wal);
    }
    if announce {
        tracing::info!("{done_log}");
    }
    Ok(())
}

impl ServerRepo {
    pub(super) fn run_pending_legacy_column_backfills(
        conn: &mut Connection,
        is_wal: bool,
        announce: bool,
        progress: Option<&MigrationProgress>,
    ) -> anyhow::Result<()> {
        run_legacy_backfill_chunks(
            conn,
            is_wal,
            announce,
            progress,
            STATE_LEGACY_BACKFILL_VISIBILITY_AT,
            "正在迁移旧版条目可见性校验时间…",
            "UPDATE workshop_items
             SET visibility_verified_at = last_verified_at
             WHERE workshop_id <= ?1
               AND is_listed IS NOT NULL
               AND visibility_verified_at IS NULL",
            "UPDATE workshop_items
             SET visibility_verified_at = last_verified_at
             WHERE workshop_id > ?1 AND workshop_id <= ?2
               AND is_listed IS NOT NULL
               AND visibility_verified_at IS NULL",
            "Legacy visibility_verified_at backfill completed",
        )?;

        run_legacy_backfill_chunks(
            conn,
            is_wal,
            announce,
            progress,
            STATE_LEGACY_BACKFILL_STEAM_VERSION,
            "正在迁移旧版 Steam 更新版本水位…",
            "UPDATE workshop_items
             SET steam_version = time_updated
             WHERE workshop_id <= ?1
               AND is_admin_override = 0
               AND source != 'admin_override'
               AND steam_version IS NULL
               AND time_updated IS NOT NULL",
            "UPDATE workshop_items
             SET steam_version = time_updated
             WHERE workshop_id > ?1 AND workshop_id <= ?2
               AND is_admin_override = 0
               AND source != 'admin_override'
               AND steam_version IS NULL
               AND time_updated IS NOT NULL",
            "Legacy steam_version backfill completed",
        )?;

        Ok(())
    }

    pub(super) fn drop_obsolete_indexes(
        conn: &mut Connection,
        is_wal: bool,
        announce: bool,
        progress: Option<&MigrationProgress>,
    ) -> anyhow::Result<()> {
        let mut dropped_any = false;
        for name in OBSOLETE_INDEXES {
            check_migration_aborted(progress)?;
            if !has_index(conn, name)? {
                continue;
            }
            set_phase(progress, format!("正在移除旧版索引 ({name})…"));
            if announce {
                tracing::info!(index = name, "Dropping obsolete catalog SQLite index");
            }
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if name == V2_STATUS_INDEX && has_index(&tx, name)? {
                // v2 recreates this index on open and writes without maintaining the epoch.
                // Persist the need to backfill in the same commit that removes the signal.
                tx.execute(
                    "DELETE FROM sync_state WHERE key = ?1",
                    params![STATE_DATA_MIGRATION_VERSION],
                )?;
            }
            tx.execute(&format!("DROP INDEX IF EXISTS {name}"), [])?;
            tx.commit()?;
            dropped_any = true;
        }
        if dropped_any {
            checkpoint_and_shrink(conn, is_wal);
            crate::purge_allocator_pages();
        }
        Ok(())
    }

    pub(super) fn scrub_private_details_chunked(
        conn: &mut Connection,
        is_wal: bool,
        announce: bool,
        progress: Option<&MigrationProgress>,
    ) -> anyhow::Result<()> {
        check_migration_aborted(progress)?;
        set_phase(progress, "正在检查并清理私密工坊条目历史缓存…");
        let mut private_ids: Vec<i64> = {
            let mut stmt = conn.prepare(
                "SELECT workshop_id FROM workshop_items
                 WHERE status = 'private_or_unavailable'
                   AND is_admin_override = 0
                   AND source != 'admin_override'
                   AND (title IS NOT 'Workshop #' || workshop_id
                        OR description IS NOT NULL
                        OR creator_steam_id IS NOT NULL OR creator_name IS NOT NULL
                        OR preview_url IS NOT NULL OR previews_json IS NOT '[]'
                        OR file_url IS NOT NULL OR file_size IS NOT NULL
                        OR time_created IS NOT NULL OR time_updated IS NOT NULL
                        OR tags_json IS NOT '[]' OR collection_children_json IS NOT '[]'
                        OR subscriptions IS NOT NULL OR favorites IS NOT NULL
                        OR visibility_verified_epoch IS NOT NULL
                        OR EXISTS (
                            SELECT 1 FROM workshop_item_dependencies d
                            WHERE d.parent_workshop_id = workshop_items.workshop_id
                               OR (d.dep_workshop_id = workshop_items.workshop_id AND d.dep_title IS NOT NULL)
                        ))",
            )?;
            let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        if private_ids.is_empty() {
            return Ok(());
        }
        private_ids.sort_unstable();

        let mut scrubbed_total = 0u64;
        let mut dirty_batches = 0usize;
        for (idx, chunk) in private_ids.chunks(MIGRATION_SCRUB_BATCH).enumerate() {
            check_migration_aborted(progress)?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let update_index = Self::search_index_is_current(&tx)?;
            let mut batch_changed = 0u64;
            for &wid_i64 in chunk {
                if Self::scrub_private_row_tx(&tx, wid_i64, update_index)? {
                    batch_changed += 1;
                }
            }
            tx.commit()?;
            scrubbed_total += batch_changed;
            if batch_changed > 0 {
                dirty_batches += 1;
            }
            if (idx + 1).is_multiple_of(PASSIVE_CHECKPOINT_EVERY_CHUNKS) && dirty_batches > 0 {
                passive_checkpoint(conn, is_wal);
            }
        }
        if dirty_batches > 0 {
            checkpoint_and_shrink(conn, is_wal);
        }
        if announce && scrubbed_total > 0 {
            tracing::info!(
                scrubbed_items = scrubbed_total,
                "Scrubbed legacy private Workshop item metadata"
            );
        }
        Ok(())
    }

    pub(super) fn backfill_override_and_visibility_epoch_chunked(
        conn: &mut Connection,
        is_wal: bool,
        announce: bool,
        progress: Option<&MigrationProgress>,
    ) -> anyhow::Result<()> {
        const EPOCH_EXPR: &str = "CASE
            WHEN catalog_indexed = 1
             AND status = 'active'
             AND is_admin_override = 0
             AND source != 'admin_override'
             AND (is_listed IS NULL OR is_listed = 1)
            THEN CASE
                WHEN is_listed IS NULL THEN 0
                ELSE COALESCE(unixepoch(COALESCE(visibility_verified_at, last_verified_at)), 0)
            END
            ELSE NULL
        END";

        let first_sql = format!(
            "UPDATE workshop_items
             SET is_admin_override = CASE WHEN source = 'admin_override' THEN 1 ELSE is_admin_override END,
                 visibility_verified_epoch = {EPOCH_EXPR}
             WHERE workshop_id <= ?1
               AND ((source = 'admin_override' AND is_admin_override = 0)
                    OR visibility_verified_epoch IS NOT ({EPOCH_EXPR}))"
        );
        let next_sql = format!(
            "UPDATE workshop_items
             SET is_admin_override = CASE WHEN source = 'admin_override' THEN 1 ELSE is_admin_override END,
                 visibility_verified_epoch = {EPOCH_EXPR}
             WHERE workshop_id > ?1 AND workshop_id <= ?2
               AND ((source = 'admin_override' AND is_admin_override = 0)
                    OR visibility_verified_epoch IS NOT ({EPOCH_EXPR}))"
        );

        set_phase(progress, "正在回填目录可见性校验索引…");
        let started = Instant::now();
        let mut after: Option<i64> = None;
        let mut chunks = 0usize;
        let mut dirty_chunks = 0usize;
        let mut scanned_rows = 0u64;
        let mut updated_rows = 0u64;
        let mut next_log_at = LOG_PROGRESS_EVERY_ROWS;

        loop {
            check_migration_aborted(progress)?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let (Some(hi), chunk_count) =
                next_workshop_id_upper_bound(&tx, after, MIGRATION_SCAN_CHUNK_ROWS)?
            else {
                tx.commit()?;
                break;
            };
            let changed = match after {
                Some(prev) => tx.prepare_cached(&next_sql)?.execute(params![prev, hi])?,
                None => tx.prepare_cached(&first_sql)?.execute(params![hi])?,
            };
            tx.commit()?;

            after = Some(hi);
            chunks += 1;
            scanned_rows += chunk_count;
            updated_rows += changed as u64;
            if changed > 0 {
                dirty_chunks += 1;
            }
            if chunks.is_multiple_of(PASSIVE_CHECKPOINT_EVERY_CHUNKS) && dirty_chunks > 0 {
                passive_checkpoint(conn, is_wal);
            }
            if scanned_rows >= next_log_at {
                set_phase(
                    progress,
                    format!("正在回填目录可见性校验索引 (已扫描 {scanned_rows} 条)…"),
                );
                if announce {
                    tracing::info!(
                        scanned_rows,
                        updated_rows,
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        "Backfilling visibility_verified_epoch..."
                    );
                }
                next_log_at += LOG_PROGRESS_EVERY_ROWS;
            }
        }
        if dirty_chunks > 0 {
            checkpoint_and_shrink(conn, is_wal);
        }
        if announce && updated_rows > 0 {
            tracing::info!(
                updated_rows,
                elapsed_ms = started.elapsed().as_millis() as u64,
                "Finished visibility_verified_epoch backfill"
            );
        }
        Ok(())
    }
}
