use crate::db::codec::{serialize_json_enum, workshop_id_to_i64};
use crate::db::counts::{CountsDelta, ItemCountBucket};
use crate::db::{ServerRepo, StoredItemMeta};
use chrono::{DateTime, Utc};
use l4a_protocol::{WorkshopDependency, WorkshopId, WorkshopItemRecord, WorkshopItemStatus};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;

impl ServerRepo {
    pub fn upsert_item(
        &self,
        record: &WorkshopItemRecord,
        is_admin_override: bool,
        replace_deps: bool,
    ) -> anyhow::Result<()> {
        self.with_item_write_tx(record.workshop_id, |tx, delta| {
            Self::upsert_item_tx(
                tx,
                record,
                is_admin_override,
                replace_deps,
                true,
                (!is_admin_override).then_some(true),
                (!is_admin_override).then_some(record.fetched_at),
                (!is_admin_override)
                    .then_some(record.time_updated)
                    .flatten(),
                Some(true),
                None,
                delta,
            )
        })
    }

    /// Checks whether an incoming upstream `WorkshopItemRecord` has zero material metadata or
    /// dependency changes compared to `prev`, allowing `apply_upstream_batch` to skip full row,
    /// JSON, FTS5, secondary-index, and dependency-table rewrites.
    pub(in crate::db) fn item_materially_unchanged(
        prev: &StoredItemMeta,
        item: &WorkshopItemRecord,
        consumer_appid: Option<u32>,
    ) -> bool {
        let deps_unchanged = prev.record.dependencies.len() == item.dependencies.len()
            && prev
                .record
                .dependencies
                .iter()
                .zip(&item.dependencies)
                .all(|(cur, inc)| {
                    cur.workshop_id == inc.workshop_id
                        && cur.required == inc.required
                        && (inc.title.is_none() || cur.title == inc.title)
                });

        prev.record.file_type == item.file_type
            && prev.record.status == item.status
            && prev.record.source == item.source
            && (item.status != WorkshopItemStatus::Active || prev.removed_at.is_none())
            && prev.record.title == item.title
            && (item.description.is_none() || item.description == prev.record.description)
            && (item.creator_steam_id.is_none()
                || item.creator_steam_id == prev.record.creator_steam_id)
            && (item.creator_name.is_none() || item.creator_name == prev.record.creator_name)
            && (item.preview_url.is_none() || item.preview_url == prev.record.preview_url)
            && prev.record.previews == item.previews
            && prev.record.file_url == item.file_url
            && (item.file_size.is_none() || item.file_size == prev.record.file_size)
            && (item.time_created.is_none() || item.time_created == prev.record.time_created)
            && (item.time_updated.is_none() || item.time_updated == prev.record.time_updated)
            && (item.tags.is_empty() || prev.record.tags == item.tags)
            && (item.collection_children.is_empty()
                || prev.record.collection_children == item.collection_children)
            && (item.subscriptions.is_none() || item.subscriptions == prev.record.subscriptions)
            && (item.favorites.is_none() || item.favorites == prev.record.favorites)
            && (consumer_appid.is_none() || consumer_appid == prev.consumer_appid)
            && deps_unchanged
    }

    /// Narrow verification/visibility update for materially unchanged items. Avoids rewriting
    /// JSON blobs, FTS5, revisions, dependencies, and sort indexes when metadata did not change.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::db) fn touch_unchanged_item_tx(
        tx: &Connection,
        prev: &StoredItemMeta,
        fetched_at: DateTime<Utc>,
        listed: Option<bool>,
        visibility_verified_at: Option<DateTime<Utc>>,
        steam_version: Option<i64>,
        catalog_indexed: Option<bool>,
        consumer_appid: Option<u32>,
        delta: &mut CountsDelta,
    ) -> anyhow::Result<()> {
        let wid = workshop_id_to_i64(prev.record.workshop_id)?;
        let fetched_str = fetched_at.to_rfc3339();
        let fetched_epoch = fetched_at.timestamp();
        let vis_str = visibility_verified_at.map(|dt| dt.to_rfc3339());
        let vis_epoch = visibility_verified_at.map(|dt| dt.timestamp());

        let membership_unchanged = (listed.is_none() || listed == prev.is_listed)
            && (catalog_indexed != Some(true) || prev.catalog_indexed);

        if membership_unchanged {
            // Ultra-narrow path: neither `is_listed` nor `catalog_indexed` changes, so SQLite
            // leaves all public-catalog/browse secondary indexes completely untouched.
            let eligible_state = if prev.catalog_indexed
                && prev.record.status == WorkshopItemStatus::Active
                && !prev.is_admin_override
                && prev.is_listed != Some(false)
            {
                if prev.is_listed.is_none() {
                    2
                } else {
                    1
                }
            } else {
                0
            };
            tx.prepare_cached(
                "UPDATE workshop_items
                 SET fetched_at = ?2,
                     last_verified_at = ?2,
                     visibility_verified_at = COALESCE(?3, visibility_verified_at, ?2),
                     steam_version = COALESCE(?4, steam_version),
                     consumer_appid = COALESCE(?5, consumer_appid),
                     visibility_verified_epoch = CASE
                         WHEN ?6 = 2 THEN 0
                         WHEN ?6 = 1 THEN COALESCE(?7, visibility_verified_epoch, unixepoch(visibility_verified_at), ?8)
                         ELSE NULL
                     END
                 WHERE workshop_id = ?1",
            )?
            .execute(params![
                wid,
                fetched_str,
                vis_str,
                steam_version,
                consumer_appid,
                eligible_state,
                vis_epoch,
                fetched_epoch,
            ])?;
        } else {
            let before = prev.count_bucket();
            let after = tx
                .prepare_cached(
                    "UPDATE workshop_items
                     SET fetched_at = ?2,
                         last_verified_at = ?2,
                         visibility_verified_at = COALESCE(?3, visibility_verified_at, ?2),
                         is_listed = COALESCE(?4, is_listed),
                         steam_version = COALESCE(?5, steam_version),
                         catalog_indexed = CASE WHEN ?6 = 1 THEN 1 ELSE catalog_indexed END,
                         consumer_appid = COALESCE(?7, consumer_appid),
                         visibility_verified_epoch = CASE
                             WHEN (CASE WHEN ?6 = 1 THEN 1 ELSE catalog_indexed END) = 1
                              AND status = 'active'
                              AND is_admin_override = 0
                              AND (COALESCE(?4, is_listed) IS NULL OR COALESCE(?4, is_listed) = 1)
                             THEN CASE
                                 WHEN COALESCE(?4, is_listed) IS NULL THEN 0
                                 ELSE COALESCE(?8, visibility_verified_epoch, unixepoch(visibility_verified_at), ?9)
                             END
                             ELSE NULL
                         END
                     WHERE workshop_id = ?1
                     RETURNING status, file_type, is_admin_override, catalog_indexed, is_listed",
                )?
                .query_row(
                    params![
                        wid,
                        fetched_str,
                        vis_str,
                        listed,
                        steam_version,
                        catalog_indexed,
                        consumer_appid,
                        vis_epoch,
                        fetched_epoch,
                    ],
                    |r| ItemCountBucket::from_row(r, 0),
                )?;
            delta.record_item_change(Some(before), Some(after));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::db) fn upsert_item_tx(
        tx: &Connection,
        record: &WorkshopItemRecord,
        is_admin_override: bool,
        replace_deps: bool,
        record_revision: bool,
        listed: Option<bool>,
        visibility_verified_at: Option<DateTime<Utc>>,
        steam_version: Option<i64>,
        catalog_indexed: Option<bool>,
        consumer_appid: Option<u32>,
        delta: &mut CountsDelta,
    ) -> anyhow::Result<()> {
        let wid = workshop_id_to_i64(record.workshop_id)?;
        let now = Utc::now().to_rfc3339();
        let removed_at = match record.status {
            WorkshopItemStatus::Removed | WorkshopItemStatus::PrivateOrUnavailable => {
                Some(now.clone())
            }
            _ => None,
        };

        let existing_summary = tx
            .prepare_cached(
                "SELECT title, creator_name, description, status, file_type,
                        is_admin_override, catalog_indexed, is_listed
                 FROM workshop_items WHERE workshop_id = ?1",
            )?
            .query_row(params![wid], |r| {
                let title: String = r.get(0)?;
                let creator_name: Option<String> = r.get(1)?;
                let description: Option<String> = r.get(2)?;
                let bucket = ItemCountBucket::from_row(r, 3)?;
                Ok((title, creator_name, description, bucket))
            })
            .optional()?;

        let searchable_fields_unchanged =
            existing_summary
                .as_ref()
                .is_some_and(|(cur_title, cur_creator, cur_desc, _)| {
                    cur_title == &record.title
                        && record
                            .creator_name
                            .as_deref()
                            .is_none_or(|inc| Some(inc) == cur_creator.as_deref())
                        && record
                            .description
                            .as_deref()
                            .is_none_or(|inc| Some(inc) == cur_desc.as_deref())
                });
        let before_bucket = existing_summary.as_ref().map(|(_, _, _, b)| *b);
        let previous_public_title = existing_summary.as_ref().and_then(|(title, _, _, bucket)| {
            (bucket.status != WorkshopItemStatus::PrivateOrUnavailable).then_some(title.as_str())
        });

        let fetched_epoch = record.fetched_at.timestamp();
        let vis_epoch = visibility_verified_at.map(|dt| dt.timestamp());

        let mut upsert = tx.prepare_cached(
            r#"
            INSERT INTO workshop_items (
                workshop_id, file_type, status, title, description, creator_steam_id,
                creator_name, preview_url, previews_json, file_url, file_size,
                time_created, time_updated, tags_json, collection_children_json,
                subscriptions, favorites, is_admin_override, source,
                fetched_at, removed_at, last_verified_at, visibility_verified_at,
                is_listed, steam_version, catalog_indexed, consumer_appid,
                visibility_verified_epoch
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11,
                ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?20, COALESCE(?25, ?20),
                COALESCE(?22, CASE WHEN ?18 = 1 THEN 1 END), ?23, COALESCE(?24, ?18), ?26,
                CASE
                    WHEN COALESCE(?24, ?18) = 1
                     AND ?3 = 'active'
                     AND ?18 = 0
                     AND (?22 IS NULL OR ?22 = 1)
                    THEN CASE
                        WHEN ?22 IS NULL THEN 0
                        ELSE COALESCE(?27, ?28)
                    END
                    ELSE NULL
                END
            )
            ON CONFLICT(workshop_id) DO UPDATE SET
                file_type = excluded.file_type,
                status = excluded.status,
                title = excluded.title,
                description = COALESCE(excluded.description, workshop_items.description),
                creator_steam_id = COALESCE(excluded.creator_steam_id, workshop_items.creator_steam_id),
                creator_name = COALESCE(excluded.creator_name, workshop_items.creator_name),
                preview_url = COALESCE(excluded.preview_url, workshop_items.preview_url),
                previews_json = excluded.previews_json,
                file_url = excluded.file_url,
                file_size = COALESCE(excluded.file_size, workshop_items.file_size),
                time_created = COALESCE(excluded.time_created, workshop_items.time_created),
                time_updated = COALESCE(excluded.time_updated, workshop_items.time_updated),
                tags_json = CASE WHEN excluded.tags_json = '[]' THEN workshop_items.tags_json ELSE excluded.tags_json END,
                collection_children_json = CASE WHEN excluded.collection_children_json = '[]' THEN workshop_items.collection_children_json ELSE excluded.collection_children_json END,
                subscriptions = COALESCE(excluded.subscriptions, workshop_items.subscriptions),
                favorites = COALESCE(excluded.favorites, workshop_items.favorites),
                is_admin_override = excluded.is_admin_override,
                source = excluded.source,
                fetched_at = excluded.fetched_at,
                removed_at = CASE WHEN excluded.status = 'active' THEN NULL ELSE COALESCE(workshop_items.removed_at, excluded.removed_at) END,
                last_verified_at = excluded.last_verified_at,
                visibility_verified_at = COALESCE(?25, workshop_items.visibility_verified_at, excluded.last_verified_at),
                is_listed = COALESCE(?22, workshop_items.is_listed),
                steam_version = COALESCE(excluded.steam_version, workshop_items.steam_version),
                catalog_indexed = CASE
                    WHEN ?24 = 1 THEN 1
                    ELSE workshop_items.catalog_indexed
                END,
                consumer_appid = COALESCE(excluded.consumer_appid, workshop_items.consumer_appid),
                visibility_verified_epoch = CASE
                    WHEN (CASE WHEN ?24 = 1 THEN 1 ELSE workshop_items.catalog_indexed END) = 1
                     AND excluded.status = 'active'
                     AND excluded.is_admin_override = 0
                     AND (COALESCE(?22, workshop_items.is_listed) IS NULL OR COALESCE(?22, workshop_items.is_listed) = 1)
                    THEN CASE
                        WHEN COALESCE(?22, workshop_items.is_listed) IS NULL THEN 0
                        ELSE COALESCE(?27, workshop_items.visibility_verified_epoch, unixepoch(workshop_items.visibility_verified_at), ?28)
                    END
                    ELSE NULL
                END
            RETURNING title, creator_name, description, status, file_type,
                      is_admin_override, catalog_indexed, is_listed
            "#,
        )?;
        let (updated_search_fields, after_bucket) = upsert.query_row(
            params![
                wid,
                serialize_json_enum(&record.file_type),
                serialize_json_enum(&record.status),
                record.title,
                record.description,
                record.creator_steam_id,
                record.creator_name,
                record.preview_url,
                serde_json::to_string(&record.previews)?,
                record.file_url,
                record.file_size.map(|v| v as i64),
                record.time_created,
                record.time_updated,
                serde_json::to_string(&record.tags)?,
                serde_json::to_string(&record.collection_children)?,
                record.subscriptions.map(|v| v as i64),
                record.favorites.map(|v| v as i64),
                if is_admin_override { 1 } else { 0 },
                serialize_json_enum(&record.source),
                record.fetched_at.to_rfc3339(),
                removed_at,
                listed,
                steam_version,
                catalog_indexed,
                visibility_verified_at.map(|dt| dt.to_rfc3339()),
                consumer_appid,
                vis_epoch,
                fetched_epoch,
            ],
            |r| {
                let search_fields = if searchable_fields_unchanged {
                    None
                } else {
                    Some((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                };
                let after = ItemCountBucket::from_row(r, 3)?;
                Ok((search_fields, after))
            },
        )?;
        drop(upsert);
        delta.record_item_change(before_bucket, Some(after_bucket));

        if let Some((title, creator, description)) = updated_search_fields {
            Self::upsert_search_index_tx(
                tx,
                wid,
                &title,
                creator.as_deref(),
                description.as_deref(),
            )?;
        }

        if replace_deps {
            tx.prepare_cached(
                "UPDATE workshop_item_dependencies
                 SET status = 'removed_upstream', updated_at = ?2
                 WHERE parent_workshop_id = ?1 AND status = 'active'",
            )?
            .execute(params![wid, now])?;
        }

        for dep in &record.dependencies {
            let dep_wid = workshop_id_to_i64(dep.workshop_id)?;
            let dep_meta = tx
                .prepare_cached("SELECT title, status FROM workshop_items WHERE workshop_id = ?1")?
                .query_row(params![dep_wid], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .optional()?;
            let resolved_dep_title = match dep_meta {
                Some((_, status)) if status == "private_or_unavailable" => None,
                Some((title, _)) => dep.title.clone().or(Some(title)),
                None => dep.title.clone(),
            };
            tx.prepare_cached(
                r#"
                INSERT INTO workshop_item_dependencies (
                    parent_workshop_id, dep_workshop_id, dep_title, required, status, updated_at
                ) VALUES (?1, ?2, ?3, ?4, 'active', ?5)
                ON CONFLICT(parent_workshop_id, dep_workshop_id) DO UPDATE SET
                    dep_title = COALESCE(excluded.dep_title, workshop_item_dependencies.dep_title),
                    required = excluded.required,
                    status = 'active',
                    updated_at = excluded.updated_at
                "#,
            )?
            .execute(params![
                wid,
                dep_wid,
                resolved_dep_title,
                if dep.required { 1 } else { 0 },
                now,
            ])?;
        }

        // Refresh missing titles and copies of the previous canonical title.
        if previous_public_title != Some(record.title.as_str())
            && record.status != WorkshopItemStatus::PrivateOrUnavailable
            && !record.title.starts_with("Workshop #")
        {
            tx.prepare_cached(
                "UPDATE workshop_item_dependencies
                 SET dep_title = ?2
                 WHERE dep_workshop_id = ?1 AND (dep_title IS NULL OR dep_title = ?3)",
            )?
            .execute(params![wid, record.title, previous_public_title])?;
        }

        if record_revision {
            Self::insert_revision_tx(tx, record, &now, delta)?;
        }

        Ok(())
    }

    pub(in crate::db) fn insert_revision_tx(
        tx: &Connection,
        record: &WorkshopItemRecord,
        recorded_at: &str,
        delta: &mut CountsDelta,
    ) -> anyhow::Result<()> {
        let wid = workshop_id_to_i64(record.workshop_id)?;
        tx.prepare_cached(
            r#"
            INSERT INTO workshop_item_revisions (
                workshop_id, status, title, time_updated, dependencies_json, source, recorded_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            "#,
        )?
        .execute(params![
            wid,
            serialize_json_enum(&record.status),
            record.title,
            record.time_updated,
            serde_json::to_string(&record.dependencies)?,
            serialize_json_enum(&record.source),
            recorded_at,
        ])?;
        delta.revisions_count += 1;
        Ok(())
    }
}

pub(in crate::db) fn dependency_requirements(
    dependencies: &[WorkshopDependency],
) -> HashMap<WorkshopId, bool> {
    dependencies
        .iter()
        .map(|dep| (dep.workshop_id, dep.required))
        .collect()
}
