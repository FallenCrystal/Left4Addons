use super::{
    has_table,
    schema::{
        check_migration_aborted, checkpoint_and_shrink, passive_checkpoint,
        LOG_PROGRESS_EVERY_ROWS, PASSIVE_CHECKPOINT_EVERY_CHUNKS,
    },
    MigrationProgress, ServerRepo,
};
use crate::search::{self, SEARCH_INDEX_VERSION};
use rusqlite::{params, Connection, Params, Statement, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::time::Instant;

const STATE_SEARCH_INDEX_VERSION: &str = "search_index_version";
const STATE_SEARCH_INDEX_REBUILD: &str = "migration_search_index_rebuild";
const REBUILD_CHUNK_ROWS: i64 = 1_000;

const DROP_REBUILD_TRACKING: &str = "
    DROP TRIGGER IF EXISTS migration_search_index_insert;
    DROP TRIGGER IF EXISTS migration_search_index_update;
    DROP TRIGGER IF EXISTS migration_search_index_delete;
    DROP TABLE IF EXISTS migration_search_index_changes;";

#[derive(Deserialize, Serialize)]
struct SearchIndexRebuild {
    version: String,
    after: Option<i64>,
}

struct SearchIndexRow {
    id: i64,
    title: Option<String>,
    creator_name: Option<String>,
    description: Option<String>,
}

impl ServerRepo {
    pub(super) fn search_index_is_current(conn: &Connection) -> anyhow::Result<bool> {
        let version = Self::get_sync_state_with_conn(conn, STATE_SEARCH_INDEX_VERSION)?;
        Ok(version.as_deref() == Some(SEARCH_INDEX_VERSION)
            && has_table(conn, "workshop_items_fts")?)
    }

    pub(super) fn search_index_rebuild_pending(conn: &Connection) -> anyhow::Result<bool> {
        Ok(Self::get_sync_state_with_conn(conn, STATE_SEARCH_INDEX_REBUILD)?.is_some())
    }

    pub(super) fn ensure_search_index_chunked(
        conn: &mut Connection,
        verify_count: bool,
        is_wal: bool,
        announce: bool,
        progress: Option<&MigrationProgress>,
    ) -> anyhow::Result<()> {
        check_migration_aborted(progress)?;
        if let Some(p) = progress {
            p.set("正在校验 FTS5 全文搜索索引完整性…");
        }
        if !Self::begin_search_index_rebuild(conn, verify_count)? {
            return Ok(());
        }
        if let Some(p) = progress {
            p.set("正在分块重建 FTS5 全文搜索索引…");
        }
        let started = Instant::now();
        if announce {
            tracing::info!("Rebuilding catalog FTS5 search index in chunks...");
        }
        let mut chunks = 0usize;
        let mut processed_rows = 0u64;
        let mut next_log_at = LOG_PROGRESS_EVERY_ROWS;
        loop {
            check_migration_aborted(progress)?;
            let Some(rows) = Self::rebuild_search_index_step(conn)? else {
                break;
            };
            chunks += 1;
            processed_rows += rows as u64;
            if chunks.is_multiple_of(PASSIVE_CHECKPOINT_EVERY_CHUNKS) {
                passive_checkpoint(conn, is_wal);
                crate::purge_allocator_pages();
            }
            if processed_rows >= next_log_at {
                if let Some(p) = progress {
                    p.set(format!(
                        "正在分块重建 FTS5 全文搜索索引 (已处理 {processed_rows} 条)…"
                    ));
                }
                if announce {
                    tracing::info!(
                        processed_rows,
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        "Rebuilding catalog FTS5 search index..."
                    );
                }
                next_log_at += LOG_PROGRESS_EVERY_ROWS;
            }
        }
        checkpoint_and_shrink(conn, is_wal);
        crate::purge_allocator_pages();
        if announce {
            tracing::info!(
                processed_rows,
                elapsed_ms = started.elapsed().as_millis() as u64,
                "Finished catalog FTS5 search index rebuild"
            );
        }
        Ok(())
    }

    fn begin_search_index_rebuild(
        conn: &mut Connection,
        verify_count: bool,
    ) -> anyhow::Result<bool> {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let pending = Self::load_search_index_rebuild(&tx)?;
        if pending
            .as_ref()
            .is_some_and(|rebuild| rebuild.version == SEARCH_INDEX_VERSION)
        {
            return Ok(true);
        }
        if pending.is_none()
            && Self::search_index_is_current(&tx)?
            && (!verify_count || search_index_count_matches(&tx)?)
        {
            return Ok(false);
        }

        // Keep the published table available while the replacement is built. Track concurrent
        // changes to the source so writes from older server processes are reflected at promotion.
        tx.execute_batch(DROP_REBUILD_TRACKING)?;
        tx.execute_batch(
            "DROP TABLE IF EXISTS workshop_items_fts_staging;
             CREATE VIRTUAL TABLE workshop_items_fts_staging USING fts5(
                 title_tokens,
                 title_compact,
                 title_pinyin,
                 creator_tokens,
                 desc_tokens,
                 desc_aliases,
                 tokenize = 'unicode61 remove_diacritics 0'
             );
             CREATE TABLE migration_search_index_changes (workshop_id INTEGER PRIMARY KEY);
             CREATE TRIGGER migration_search_index_insert AFTER INSERT ON workshop_items
             BEGIN
                 INSERT INTO migration_search_index_changes VALUES (NEW.workshop_id)
                 ON CONFLICT DO NOTHING;
             END;
             CREATE TRIGGER migration_search_index_update
             AFTER UPDATE OF workshop_id, title, creator_name, description ON workshop_items
             WHEN OLD.workshop_id IS NOT NEW.workshop_id
                 OR OLD.title IS NOT NEW.title
                 OR OLD.creator_name IS NOT NEW.creator_name
                 OR OLD.description IS NOT NEW.description
             BEGIN
                 INSERT INTO migration_search_index_changes VALUES (OLD.workshop_id), (NEW.workshop_id)
                 ON CONFLICT DO NOTHING;
             END;
             CREATE TRIGGER migration_search_index_delete AFTER DELETE ON workshop_items
             BEGIN
                 INSERT INTO migration_search_index_changes VALUES (OLD.workshop_id)
                 ON CONFLICT DO NOTHING;
             END;",
        )?;
        Self::save_search_index_rebuild(
            &tx,
            &SearchIndexRebuild {
                version: SEARCH_INDEX_VERSION.to_owned(),
                after: None,
            },
        )?;
        tx.commit()?;
        Ok(true)
    }

    fn load_search_index_rebuild(conn: &Connection) -> anyhow::Result<Option<SearchIndexRebuild>> {
        Self::get_sync_state_with_conn(conn, STATE_SEARCH_INDEX_REBUILD)?
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .transpose()
    }

    fn save_search_index_rebuild(
        tx: &Transaction<'_>,
        rebuild: &SearchIndexRebuild,
    ) -> anyhow::Result<()> {
        Self::set_sync_states_tx(
            tx,
            &[(STATE_SEARCH_INDEX_REBUILD, &serde_json::to_string(rebuild)?)],
        )
    }

    fn rebuild_search_index_step(conn: &mut Connection) -> anyhow::Result<Option<usize>> {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // The cursor and the indexed chunk commit together, even when another connection
        // advances the same migration or a process exits between chunks.
        let Some(mut rebuild) = Self::load_search_index_rebuild(&tx)? else {
            anyhow::ensure!(
                Self::search_index_is_current(&tx)?,
                "Catalog search index rebuild disappeared before publication"
            );
            return Ok(None);
        };
        anyhow::ensure!(
            rebuild.version == SEARCH_INDEX_VERSION,
            "Catalog search index migration version changed"
        );
        let batch = read_search_index_rows(
            &tx,
            "SELECT workshop_id, title, creator_name, description
             FROM workshop_items
             WHERE workshop_id >= ?1 AND workshop_id IS NOT ?2
             ORDER BY workshop_id ASC LIMIT ?3",
            params![
                rebuild.after.unwrap_or(i64::MIN),
                rebuild.after,
                REBUILD_CHUNK_ROWS
            ],
        )?;
        if let Some(last) = batch.last() {
            write_staged_rows(&tx, &batch)?;
            rebuild.after = Some(last.id);
            Self::save_search_index_rebuild(&tx, &rebuild)?;
            tx.commit()?;
            return Ok(Some(batch.len()));
        }

        let changes = read_search_index_rows(
            &tx,
            "SELECT changes.workshop_id, items.title, items.creator_name, items.description
             FROM migration_search_index_changes changes
             LEFT JOIN workshop_items items ON items.workshop_id = changes.workshop_id
             ORDER BY changes.workshop_id ASC LIMIT ?1",
            [REBUILD_CHUNK_ROWS],
        )?;
        if let Some(last) = changes.last() {
            write_staged_rows(&tx, &changes)?;
            tx.prepare_cached(
                "DELETE FROM migration_search_index_changes WHERE workshop_id <= ?1",
            )?
            .execute([last.id])?;
            tx.commit()?;
            return Ok(Some(changes.len()));
        }

        tx.execute_batch(DROP_REBUILD_TRACKING)?;
        tx.execute_batch(
            "DROP TABLE IF EXISTS workshop_items_fts;
             ALTER TABLE workshop_items_fts_staging RENAME TO workshop_items_fts;",
        )?;
        tx.execute(
            "DELETE FROM sync_state WHERE key = ?1",
            [STATE_SEARCH_INDEX_REBUILD],
        )?;
        Self::set_sync_states_tx(&tx, &[(STATE_SEARCH_INDEX_VERSION, SEARCH_INDEX_VERSION)])?;
        tx.commit()?;
        Ok(None)
    }

    pub(super) fn upsert_search_index_tx(
        tx: &Connection,
        wid: i64,
        title: &str,
        creator_name: Option<&str>,
        description: Option<&str>,
    ) -> anyhow::Result<()> {
        tx.prepare_cached("DELETE FROM workshop_items_fts WHERE rowid = ?1")?
            .execute([wid])?;
        let mut insert = tx.prepare_cached(
            "INSERT INTO workshop_items_fts (
                 rowid, title_tokens, title_compact, title_pinyin, creator_tokens, desc_tokens, desc_aliases
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        insert_search_document(&mut insert, wid, title, creator_name, description)
    }
}

fn search_index_count_matches(conn: &Connection) -> anyhow::Result<bool> {
    // Older chunked migrations could publish the current version with missing documents.
    // Count the FTS5 rowid table without reading the indexed text.
    Ok(conn.query_row(
        "SELECT (SELECT COUNT(*) FROM workshop_items_fts_docsize)
              = (SELECT COUNT(*) FROM workshop_items)",
        [],
        |row| row.get(0),
    )?)
}

fn read_search_index_rows(
    conn: &Connection,
    sql: &str,
    params: impl Params,
) -> anyhow::Result<Vec<SearchIndexRow>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map(params, |row| {
        Ok(SearchIndexRow {
            id: row.get(0)?,
            title: row.get(1)?,
            creator_name: row.get(2)?,
            description: row.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn write_staged_rows(conn: &Connection, rows: &[SearchIndexRow]) -> anyhow::Result<()> {
    let mut insert = conn.prepare_cached(
        "INSERT OR REPLACE INTO workshop_items_fts_staging (
             rowid, title_tokens, title_compact, title_pinyin, creator_tokens, desc_tokens, desc_aliases
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    for row in rows {
        if let Some(title) = &row.title {
            insert_search_document(
                &mut insert,
                row.id,
                title,
                row.creator_name.as_deref(),
                row.description.as_deref(),
            )?;
        } else {
            conn.prepare_cached("DELETE FROM workshop_items_fts_staging WHERE rowid = ?1")?
                .execute([row.id])?;
        }
    }
    Ok(())
}

fn insert_search_document(
    stmt: &mut Statement<'_>,
    wid: i64,
    title: &str,
    creator_name: Option<&str>,
    description: Option<&str>,
) -> anyhow::Result<()> {
    let doc = search::build_indexed_document(title, creator_name, description);
    stmt.execute(params![
        wid,
        doc.title_tokens,
        doc.title_compact,
        doc.title_pinyin,
        doc.creator_tokens,
        doc.desc_tokens,
        doc.desc_aliases,
    ])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::STATE_DATA_MIGRATION_VERSION;

    #[test]
    fn overlapping_rebuilds_resume_the_same_index_and_replay_concurrent_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("catalog.db");
        drop(ServerRepo::open(&path).unwrap());

        let mut first = Connection::open(&path).unwrap();
        first.execute_batch(
            "WITH RECURSIVE ids(id) AS (VALUES(3) UNION ALL SELECT id + 1 FROM ids WHERE id < 1003)
             INSERT INTO workshop_items
                 (workshop_id, file_type, status, title, source, fetched_at, last_verified_at)
             SELECT id, 'item', 'active', 'Original ' || id, 'steam_kit', '2026-01-01', '2026-01-01'
             FROM ids;",
        )
        .unwrap();
        // A running process can keep querying the published index during the rebuild.
        ServerRepo::upsert_search_index_tx(&first, 3, "Original 3", None, None).unwrap();
        first
            .execute(
                "UPDATE sync_state SET value = 'old' WHERE key = ?1",
                [STATE_SEARCH_INDEX_VERSION],
            )
            .unwrap();
        assert!(ServerRepo::begin_search_index_rebuild(&mut first, true).unwrap());
        assert_eq!(
            ServerRepo::rebuild_search_index_step(&mut first).unwrap(),
            Some(1000)
        );

        let mut second = Connection::open(&path).unwrap();
        assert!(ServerRepo::begin_search_index_rebuild(&mut second, true).unwrap());
        let published_count: i64 = second
            .query_row("SELECT COUNT(*) FROM workshop_items_fts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(published_count, 1);
        second.execute_batch(
            "UPDATE workshop_items SET title = 'Renamed map' WHERE workshop_id = 3;
             DELETE FROM workshop_items WHERE workshop_id = 4;
             INSERT INTO workshop_items
                 (workshop_id, file_type, status, title, source, fetched_at, last_verified_at)
             VALUES (2, 'item', 'active', 'Inserted behind cursor', 'steam_kit', '2026-01-01', '2026-01-01'),
                    (1004, 'item', 'active', 'Inserted ahead of cursor', 'steam_kit', '2026-01-01', '2026-01-01');",
        )
        .unwrap();
        assert_eq!(
            ServerRepo::rebuild_search_index_step(&mut second).unwrap(),
            Some(2)
        );
        drop(first);
        drop(second);

        // Restart after both previous participants have stopped, with staged changes still queued.
        drop(ServerRepo::open(&path).unwrap());
        let conn = Connection::open(&path).unwrap();
        assert!(ServerRepo::search_index_is_current(&conn).unwrap());
        assert!(!ServerRepo::search_index_rebuild_pending(&conn).unwrap());
        assert!(!has_table(&conn, "workshop_items_fts_staging").unwrap());
        assert!(!has_table(&conn, "migration_search_index_changes").unwrap());
        let ids = |sql| {
            conn.prepare(sql)
                .unwrap()
                .query_map([], |r| r.get::<_, i64>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        assert_eq!(
            ids("SELECT rowid FROM workshop_items_fts ORDER BY rowid"),
            ids("SELECT workshop_id FROM workshop_items ORDER BY workshop_id")
        );
        assert_eq!(
            ids("SELECT rowid FROM workshop_items_fts WHERE workshop_items_fts MATCH 'renamed'"),
            vec![3]
        );
        assert!(ids("SELECT rowid FROM workshop_items_fts WHERE rowid = 3 AND workshop_items_fts MATCH 'original'").is_empty());
    }

    #[test]
    fn repairs_a_partial_index_previously_marked_current() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("catalog.db");
        drop(ServerRepo::open(&path).unwrap());

        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "INSERT INTO workshop_items
                 (workshop_id, file_type, status, title, source, fetched_at, last_verified_at)
             VALUES (1, 'item', 'active', 'Missing map', 'steam_kit', '2026-01-01', '2026-01-01')",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE sync_state SET value = '3' WHERE key = ?1",
            [STATE_DATA_MIGRATION_VERSION],
        )
        .unwrap();
        assert!(ServerRepo::search_index_is_current(&conn).unwrap());
        assert!(!search_index_count_matches(&conn).unwrap());
        drop(conn);

        drop(ServerRepo::open(&path).unwrap());
        let conn = Connection::open(&path).unwrap();
        assert!(search_index_count_matches(&conn).unwrap());
        let found_id: i64 = conn
            .query_row(
                "SELECT rowid FROM workshop_items_fts WHERE workshop_items_fts MATCH 'missing'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(found_id, 1);
    }
}
