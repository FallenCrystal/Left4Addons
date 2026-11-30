use super::{
    parse_json_enum, parse_rfc3339_or_now, serialize_json_enum, CachedCounts, CountsCacheEntry,
    CountsDelta, ItemCountBucket, ServerRepo,
};
use chrono::Utc;
use l4a_protocol::{
    AdminItemOverrideRequest, AuditLogEntry, CatalogStats, MetadataSource, WorkshopFileType,
    WorkshopId, WorkshopItemRecord, WorkshopItemStatus,
};
use rusqlite::{params, Connection, OptionalExtension, Transaction};

impl ServerRepo {
    pub fn apply_admin_override(
        &self,
        wid: WorkshopId,
        actor: &str,
        req: AdminItemOverrideRequest,
    ) -> anyhow::Result<WorkshopItemRecord> {
        self.with_item_write_tx(wid, |tx, delta| {
            let existing = Self::get_item_tx(tx, wid)?;
            let replace_deps = req.dependencies.is_some();
            let now = Utc::now();

            let next_record = if let Some(cur) = existing {
                let mut r = cur.record;
                r.status = req.status;
                if let Some(title) = req.title.filter(|s| !s.trim().is_empty()) {
                    r.title = title;
                }
                if let Some(desc) = req.description {
                    r.description = Some(desc);
                }
                if let Some(url) = req.file_url {
                    r.file_url = if url.trim().is_empty() {
                        None
                    } else {
                        Some(url.trim().to_string())
                    };
                }
                if let Some(preview) = req.preview_url {
                    r.preview_url = if preview.trim().is_empty() {
                        None
                    } else {
                        Some(preview.trim().to_string())
                    };
                }
                if let Some(deps) = req.dependencies {
                    r.dependencies = deps;
                }
                r.source = MetadataSource::AdminOverride;
                r.fetched_at = now;
                r
            } else {
                WorkshopItemRecord {
                    workshop_id: wid,
                    file_type: WorkshopFileType::Item,
                    status: req.status,
                    title: req
                        .title
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| format!("Workshop #{wid}")),
                    description: req.description,
                    creator_steam_id: None,
                    creator_name: None,
                    preview_url: req.preview_url.filter(|s| !s.trim().is_empty()),
                    previews: Vec::new(),
                    file_url: req.file_url.filter(|s| !s.trim().is_empty()),
                    file_size: None,
                    time_created: None,
                    time_updated: Some(now.timestamp()),
                    tags: Vec::new(),
                    dependencies: req.dependencies.unwrap_or_default(),
                    collection_children: Vec::new(),
                    subscriptions: None,
                    favorites: None,
                    source: MetadataSource::AdminOverride,
                    fetched_at: now,
                }
            };

            Self::upsert_item_tx(
                tx,
                &next_record,
                true,
                replace_deps,
                true,
                None,
                None,
                None,
                Some(true),
                None,
                delta,
            )?;
            let reason = req
                .reason
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "管理员手动覆写并锁定条目状态".to_string());
            Self::append_audit_log_tx(
                tx,
                Some(wid),
                actor,
                "admin_override",
                &reason,
                Some(next_record.status),
                next_record.time_updated,
                delta,
            )?;
            Ok(next_record)
        })
    }

    pub fn clear_admin_override(&self, wid: WorkshopId, actor: &str) -> anyhow::Result<bool> {
        let wid_i64 = super::workshop_id_to_i64(wid)?;
        self.with_write_tx(|tx, delta| {
            let before = Self::get_item_bucket_tx(tx, wid_i64)?;
            let after = tx
                .query_row(
                    "UPDATE workshop_items
                     SET is_admin_override = 0,
                         source = 'catalog_server',
                         visibility_verified_epoch = CASE
                             WHEN catalog_indexed = 1
                              AND status = 'active'
                              AND (is_listed IS NULL OR is_listed = 1)
                             THEN CASE
                                 WHEN is_listed IS NULL THEN 0
                                 ELSE COALESCE(unixepoch(COALESCE(visibility_verified_at, last_verified_at)), 0)
                             END
                             ELSE NULL
                         END
                     WHERE workshop_id = ?1
                     RETURNING status, file_type, is_admin_override, catalog_indexed, is_listed",
                    params![wid_i64],
                    |r| {
                        Ok(ItemCountBucket::from_columns(
                            &r.get::<_, String>(0)?,
                            &r.get::<_, String>(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                        ))
                    },
                )
                .optional()?;
            if let Some(after_bucket) = after {
                if after_bucket.status == WorkshopItemStatus::PrivateOrUnavailable {
                    Self::scrub_private_details_tx(tx, Some(wid), true)?;
                }
                delta.record_item_change(before, Some(after_bucket));
                Self::append_audit_log_tx(
                    tx,
                    Some(wid),
                    actor,
                    "clear_override",
                    "管理员解除条目覆写锁定",
                    None,
                    None,
                    delta,
                )?;
                Ok(true)
            } else {
                Ok(false)
            }
        })
    }

    pub fn append_audit_log(
        &self,
        workshop_id: Option<WorkshopId>,
        actor: &str,
        action: &str,
        reason: &str,
        status: Option<WorkshopItemStatus>,
        time_updated: Option<i64>,
    ) -> anyhow::Result<()> {
        self.with_write_tx(|tx, delta| {
            Self::append_audit_log_tx(
                tx,
                workshop_id,
                actor,
                action,
                reason,
                status,
                time_updated,
                delta,
            )
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn append_audit_log_tx(
        tx: &Connection,
        workshop_id: Option<WorkshopId>,
        actor: &str,
        action: &str,
        reason: &str,
        status: Option<WorkshopItemStatus>,
        time_updated: Option<i64>,
        delta: &mut CountsDelta,
    ) -> anyhow::Result<()> {
        let wid_i64 = workshop_id.map(super::workshop_id_to_i64).transpose()?;
        tx.execute(
            r#"
            INSERT INTO audit_log (
                workshop_id, actor, action, reason, status, time_updated, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            "#,
            params![
                wid_i64,
                actor,
                action,
                reason,
                status.map(|s| serialize_json_enum(&s)),
                time_updated,
                Utc::now().to_rfc3339(),
            ],
        )?;
        delta.audit_logs_count += 1;
        Ok(())
    }

    pub fn list_audit_logs(&self, limit: usize) -> anyhow::Result<Vec<AuditLogEntry>> {
        let conn = self.lock_reader()?;
        let mut stmt = conn.prepare_cached(
            "SELECT id, workshop_id, actor, action, reason, status, time_updated, created_at
             FROM audit_log ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit.clamp(1, 500) as i64], |r| {
            let wid_raw: Option<i64> = r.get(1)?;
            let status_str: Option<String> = r.get(5)?;
            let created_str: String = r.get(7)?;
            Ok(AuditLogEntry {
                id: r.get(0)?,
                workshop_id: wid_raw
                    .and_then(|v| u64::try_from(v).ok())
                    .and_then(|v| WorkshopId::new(v).ok()),
                actor: r.get(2)?,
                action: r.get(3)?,
                reason: r.get(4)?,
                status: status_str
                    .as_deref()
                    .map(|s| parse_json_enum(s, WorkshopItemStatus::Unknown)),
                time_updated: r.get(6)?,
                created_at: parse_rfc3339_or_now(&created_str),
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_sync_state(&self, key: &str) -> anyhow::Result<Option<String>> {
        let conn = self.lock_reader()?;
        Self::get_sync_state_with_conn(&conn, key)
    }

    pub(crate) fn get_sync_states<const N: usize>(
        &self,
        keys: [&str; N],
    ) -> anyhow::Result<[Option<String>; N]> {
        self.with_read_snapshot(|conn| {
            let mut values = [const { None }; N];
            for (value, key) in values.iter_mut().zip(keys) {
                *value = Self::get_sync_state_with_conn(conn, key)?;
            }
            Ok(values)
        })
    }

    pub(super) fn get_sync_state_with_conn(
        conn: &Connection,
        key: &str,
    ) -> anyhow::Result<Option<String>> {
        Ok(conn
            .prepare_cached("SELECT value FROM sync_state WHERE key = ?1")?
            .query_row(params![key], |r| r.get(0))
            .optional()?)
    }

    pub fn set_sync_state(&self, key: &str, value: &str) -> anyhow::Result<()> {
        self.set_sync_states(&[(key, value)])
    }

    pub(crate) fn set_sync_states(&self, entries: &[(&str, &str)]) -> anyhow::Result<()> {
        self.with_write_tx(|tx, _delta| Self::set_sync_states_tx(tx, entries))
    }

    pub(super) fn set_sync_states_tx(
        tx: &Transaction<'_>,
        entries: &[(&str, &str)],
    ) -> anyhow::Result<()> {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO sync_state (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )?;
        for (key, value) in entries {
            stmt.execute(params![key, value])?;
        }
        Ok(())
    }

    pub fn try_cached_total_items(&self) -> Option<u64> {
        self.try_cached_counts().map(|c| c.counts.stats.total_items)
    }

    pub fn try_cached_stats(&self) -> Option<CatalogStats> {
        self.try_cached_counts().map(|c| c.counts.stats)
    }

    pub fn total_items_count(&self) -> anyhow::Result<u64> {
        if let Some(total) = self.try_cached_total_items() {
            return Ok(total);
        }
        let conn = self.lock_reader()?;
        let total = conn
            .prepare_cached("SELECT COUNT(*) FROM workshop_items")?
            .query_row([], |row| row.get(0))?;
        Ok(total)
    }

    pub fn stats(&self) -> anyhow::Result<CatalogStats> {
        Ok(self.load_or_compute_counts()?.stats)
    }

    pub(super) fn get_item_bucket_tx(
        conn: &Connection,
        wid_i64: i64,
    ) -> anyhow::Result<Option<ItemCountBucket>> {
        Ok(conn
            .prepare_cached(
                "SELECT status, file_type, is_admin_override, catalog_indexed, is_listed
                 FROM workshop_items WHERE workshop_id = ?1",
            )?
            .query_row(params![wid_i64], |r| {
                Ok(ItemCountBucket::from_columns(
                    &r.get::<_, String>(0)?,
                    &r.get::<_, String>(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                ))
            })
            .optional()?)
    }

    fn load_or_compute_counts(&self) -> anyhow::Result<CachedCounts> {
        if let Some(cached) = self.try_cached_counts() {
            return Ok(cached.counts);
        }
        // Coalesce concurrent cold/invalidated count scans onto a single reader instead of
        // saturating the reader pool with duplicate scans under overlapping overview polls.
        let _compute_guard = match self.counts_compute_lock.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(cached) = self.try_cached_counts() {
            return Ok(cached.counts);
        }
        let seq_before = self.write_seq();
        let version_before = self.external_data_version();
        let computed = self.with_read_snapshot(Self::compute_counts_tx)?;
        if let Some(data_version) = version_before.filter(|&version| {
            seq_before & 1 == 0
                && seq_before == self.write_seq()
                && self.external_data_version() == Some(version)
        }) {
            let mut guard = match self.cached_counts.write() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            // Re-verify under `cached_counts` write lock so we never clobber a concurrent writer delta.
            if self.write_seq() == seq_before {
                *guard = Some(CountsCacheEntry {
                    data_version,
                    counts: computed,
                });
            }
        }
        Ok(computed)
    }

    fn compute_counts_tx(conn: &Transaction<'_>) -> anyhow::Result<CachedCounts> {
        let mut counts = CachedCounts::default();

        // Single sequential pass over covering index `idx_workshop_items_counts_v1`
        // `(status, file_type, catalog_indexed, is_listed)` computes all status, collection,
        // and public/active counts without touching any `workshop_items` table pages.
        {
            let mut stmt = conn.prepare_cached(
                "SELECT status, file_type, catalog_indexed, is_listed, COUNT(*)
                 FROM workshop_items
                 GROUP BY status, file_type, catalog_indexed, is_listed",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, i64>(4)?.max(0) as u64,
                ))
            })?;
            for row in rows {
                let (status_raw, ftype_raw, catalog_indexed, is_listed, n) = row?;
                let status = parse_json_enum(&status_raw, WorkshopItemStatus::Unknown);
                let file_type = parse_json_enum(&ftype_raw, WorkshopFileType::Item);
                counts.stats.total_items += n;
                match status {
                    WorkshopItemStatus::Active => counts.stats.active_items += n,
                    WorkshopItemStatus::Removed => counts.stats.removed_items += n,
                    WorkshopItemStatus::PrivateOrUnavailable => counts.stats.private_items += n,
                    WorkshopItemStatus::Unknown => {}
                }
                if file_type == WorkshopFileType::Collection {
                    counts.stats.collections_count += n;
                }
                if catalog_indexed != 0 && is_listed.is_some_and(|v| v != 0) {
                    match file_type {
                        WorkshopFileType::Item => {
                            counts.public_items += n;
                            if status == WorkshopItemStatus::Active {
                                counts.public_active_items += n;
                            }
                        }
                        WorkshopFileType::Collection => {
                            counts.public_collections += n;
                            if status == WorkshopItemStatus::Active {
                                counts.public_active_collections += n;
                            }
                        }
                    }
                }
            }
        }

        // Partial covering index `idx_workshop_items_admin_override_v1` scans only overridden rows.
        counts.stats.overridden_items = conn
            .prepare_cached("SELECT COUNT(*) FROM workshop_items WHERE is_admin_override = 1")?
            .query_row([], |r| r.get::<_, i64>(0))?
            .max(0) as u64;
        counts.stats.revisions_count = conn
            .prepare_cached("SELECT COUNT(*) FROM workshop_item_revisions")?
            .query_row([], |r| r.get::<_, i64>(0))?
            .max(0) as u64;
        counts.stats.audit_logs_count = conn
            .prepare_cached("SELECT COUNT(*) FROM audit_log")?
            .query_row([], |r| r.get::<_, i64>(0))?
            .max(0) as u64;

        Ok(counts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};

    #[test]
    fn total_item_count_skips_full_stats_on_cache_miss_and_during_a_write() {
        let dir = tempfile::tempdir().unwrap();
        let repo = ServerRepo::open_with_pool_size(&dir.path().join("catalog.db"), 1).unwrap();
        repo.with_transaction(|tx| {
            tx.execute(
                "INSERT INTO workshop_items
                     (workshop_id, file_type, status, title, source, fetched_at, last_verified_at)
                 VALUES (1, 'item', 'active', 'Test map', 'steam_kit', '2026-01-01', '2026-01-01')",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        let reader = repo.lock_reader().unwrap();
        reader.authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
            AuthAction::Read { table_name, .. } if table_name != "workshop_items" => {
                Authorization::Deny
            }
            _ => Authorization::Allow,
        }));
        drop(reader);

        assert_eq!(repo.total_items_count().unwrap(), 1);
        assert!(repo.try_cached_stats().is_none());
        let _writer = repo.lock_writer().unwrap();
        assert_eq!(repo.total_items_count().unwrap(), 1);
    }
}
