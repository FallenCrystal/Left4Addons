use super::metadata::{
    is_valid_local_cover_key, normalize_valid_remote_cover_url, parse_enum, serialize_enum,
};
use super::LocalDb;
use crate::error::CoreError;
use chrono::{DateTime, Utc};
use l4a_protocol::{
    AddonFolder, AddonId, BundleId, BundleKind, BundleRecord, FolderDeletePolicy, FolderId,
    FolderMode, LoadoutProfile, ProfileId, SaveFolderRequest, TrackedCollectionRecord, WorkshopId,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{HashMap, HashSet, VecDeque};

impl LocalDb {
    pub fn list_bundles(&self) -> Result<Vec<BundleRecord>, CoreError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, kind, locked, maps_json, cover_image FROM bundles ORDER BY name COLLATE NOCASE ASC",
        )?;
        let mut bundles = Vec::new();
        let rows = stmt.query_map([], |r| {
            let kind_str: String = r.get(2)?;
            let maps_json: String = r.get(4)?;
            Ok(BundleRecord {
                id: BundleId(r.get(0)?),
                name: r.get(1)?,
                kind: parse_enum(&kind_str, BundleKind::Manual),
                locked: r.get::<_, i64>(3)? != 0,
                member_addon_ids: Vec::new(),
                maps: serde_json::from_str(&maps_json).unwrap_or_default(),
                cover_image: r.get::<_, Option<String>>(5)?.and_then(|c| {
                    normalize_valid_remote_cover_url(&c).or_else(|| {
                        let trimmed = c.trim();
                        is_valid_local_cover_key(trimmed).then(|| trimmed.to_owned())
                    })
                }),
            })
        })?;
        for row in rows {
            bundles.push(row?);
        }

        let mut mem_stmt = conn.prepare(
            "SELECT addon_id FROM bundle_members WHERE bundle_id = ?1 ORDER BY position ASC, addon_id ASC",
        )?;
        for b in &mut bundles {
            let members: Vec<AddonId> = mem_stmt
                .query_map(params![b.id.as_str()], |r| Ok(AddonId(r.get(0)?)))?
                .filter_map(Result::ok)
                .collect();
            b.member_addon_ids = members;
        }
        Ok(bundles)
    }

    pub fn save_bundle(&self, bundle: &BundleRecord) -> Result<(), CoreError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        Self::write_bundle_tx(&tx, bundle)?;
        tx.commit()?;
        Ok(())
    }

    /// 仅用于自动重建分包：若同 ID 的 Bundle 已被用户锁定或为手动分包，拒绝覆盖以严格保护锁定保证。
    pub fn save_auto_bundle(&self, bundle: &BundleRecord) -> Result<bool, CoreError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        let existing_protected: Option<bool> = tx
            .query_row(
                "SELECT locked, kind FROM bundles WHERE id = ?1",
                params![bundle.id.as_str()],
                |r| {
                    let locked = r.get::<_, i64>(0)? != 0;
                    let kind: String = r.get(1)?;
                    Ok(locked || kind == "manual")
                },
            )
            .optional()?;
        if existing_protected == Some(true) {
            return Ok(false);
        }
        Self::write_bundle_tx(&tx, bundle)?;
        tx.commit()?;
        Ok(true)
    }

    fn write_bundle_tx(tx: &Connection, bundle: &BundleRecord) -> Result<(), CoreError> {
        tx.execute(
            r#"
            INSERT INTO bundles (id, name, kind, locked, maps_json, cover_image)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                kind = excluded.kind,
                locked = excluded.locked,
                maps_json = excluded.maps_json,
                cover_image = COALESCE(excluded.cover_image, bundles.cover_image)
            "#,
            params![
                bundle.id.as_str(),
                bundle.name,
                serialize_enum(&bundle.kind),
                if bundle.locked { 1 } else { 0 },
                serde_json::to_string(&bundle.maps).unwrap_or_else(|_| "[]".into()),
                bundle.cover_image,
            ],
        )?;
        tx.execute(
            "DELETE FROM bundle_members WHERE bundle_id = ?1",
            params![bundle.id.as_str()],
        )?;
        let mut seen = HashSet::new();
        let mut pos = 0i64;
        for aid in &bundle.member_addon_ids {
            if !seen.insert(aid) {
                continue;
            }
            tx.execute(
                "INSERT OR IGNORE INTO bundle_members (bundle_id, addon_id, position) VALUES (?1, ?2, ?3)",
                params![bundle.id.as_str(), aid.as_str(), pos],
            )?;
            pos += 1;
        }
        Ok(())
    }

    pub fn delete_unlocked_auto_bundles(&self) -> Result<(), CoreError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM bundles WHERE locked = 0 AND kind != 'manual'",
            [],
        )?;
        Ok(())
    }

    pub fn delete_bundle(&self, id: &BundleId) -> Result<(), CoreError> {
        let conn = self.lock_conn()?;
        let affected = conn.execute("DELETE FROM bundles WHERE id = ?1", params![id.as_str()])?;
        if affected == 0 {
            return Err(CoreError::NotFound(format!("Bundle {id}")));
        }
        Ok(())
    }

    pub fn set_bundle_locked(&self, id: &BundleId, locked: bool) -> Result<(), CoreError> {
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "UPDATE bundles SET locked = ?2 WHERE id = ?1",
            params![id.as_str(), if locked { 1 } else { 0 }],
        )?;
        if affected == 0 {
            return Err(CoreError::NotFound(format!("Bundle {id}")));
        }
        Ok(())
    }

    pub fn list_tracked_collections(&self) -> Result<Vec<TrackedCollectionRecord>, CoreError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT collection_id, title, description, auto_sync, removed_upstream_json, last_synced_at
             FROM tracked_collections ORDER BY title COLLATE NOCASE ASC",
        )?;
        let mut list = Vec::new();
        let rows = stmt.query_map([], |r| {
            let cid_raw: i64 = r.get(0)?;
            let rem_json: String = r.get(4)?;
            let synced: Option<String> = r.get(5)?;
            Ok(TrackedCollectionRecord {
                collection_id: WorkshopId::new(cid_raw as u64).unwrap_or(WorkshopId(1)),
                title: r.get(1)?,
                description: r.get(2)?,
                auto_sync: r.get::<_, i64>(3)? != 0,
                member_workshop_ids: Vec::new(),
                removed_upstream_ids: serde_json::from_str(&rem_json).unwrap_or_default(),
                last_synced_at: synced.and_then(|s| {
                    DateTime::parse_from_rfc3339(&s)
                        .map(|d| d.with_timezone(&Utc))
                        .ok()
                }),
            })
        })?;
        for r in rows {
            list.push(r?);
        }

        let mut mem_stmt = conn.prepare(
            "SELECT workshop_id FROM collection_items WHERE collection_id = ?1 ORDER BY position ASC",
        )?;
        for c in &mut list {
            c.member_workshop_ids = mem_stmt
                .query_map(params![c.collection_id.as_u64() as i64], |r| {
                    let raw: i64 = r.get(0)?;
                    Ok(WorkshopId::new(raw as u64).unwrap_or(WorkshopId(1)))
                })?
                .filter_map(Result::ok)
                .collect();
        }
        Ok(list)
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
            r#"
            INSERT INTO tracked_collections (collection_id, title, description, auto_sync, removed_upstream_json, last_synced_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(collection_id) DO UPDATE SET
                title = excluded.title,
                description = COALESCE(excluded.description, tracked_collections.description),
                auto_sync = excluded.auto_sync,
                removed_upstream_json = excluded.removed_upstream_json,
                last_synced_at = excluded.last_synced_at
            "#,
            params![
                cid,
                col.title,
                col.description,
                if col.auto_sync { 1 } else { 0 },
                serde_json::to_string(&col.removed_upstream_ids).unwrap_or_else(|_| "[]".into()),
                col.last_synced_at.map(|d| d.to_rfc3339()),
            ],
        )?;
        tx.execute(
            "DELETE FROM collection_items WHERE collection_id = ?1",
            params![cid],
        )?;
        let mut seen = HashSet::new();
        let mut pos = 0i64;
        for wid in &col.member_workshop_ids {
            if !seen.insert(wid) {
                continue;
            }
            tx.execute(
                "INSERT OR IGNORE INTO collection_items (collection_id, workshop_id, position) VALUES (?1, ?2, ?3)",
                params![cid, wid.as_u64() as i64, pos],
            )?;
            pos += 1;
        }
        Ok(())
    }

    pub fn delete_tracked_collection(&self, collection_id: WorkshopId) -> Result<(), CoreError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM tracked_collections WHERE collection_id = ?1",
            params![collection_id.as_u64() as i64],
        )?;
        Ok(())
    }

    pub fn list_folders(&self) -> Result<Vec<AddonFolder>, CoreError> {
        let conn = self.lock_conn()?;
        Self::list_folders_tx(&conn)
    }

    pub fn get_folder(&self, id: &FolderId) -> Result<Option<AddonFolder>, CoreError> {
        let conn = self.lock_conn()?;
        Self::get_folder_tx(&conn, id)
    }

    fn list_folders_tx(conn: &Connection) -> Result<Vec<AddonFolder>, CoreError> {
        let mut stmt = conn.prepare(
            "SELECT id, parent_id, name, mode, color, note, sort_order
             FROM org_folders
             ORDER BY COALESCE(parent_id, '') ASC, sort_order ASC, name COLLATE NOCASE ASC, id ASC",
        )?;
        let mut folders = Vec::new();
        let rows = stmt.query_map([], |r| {
            let parent_raw: Option<String> = r.get(1)?;
            let mode_str: String = r.get(3)?;
            Ok(AddonFolder {
                id: FolderId(r.get(0)?),
                parent_id: parent_raw.map(FolderId),
                name: r.get(2)?,
                mode: parse_enum(&mode_str, FolderMode::Normal),
                color: r.get(4)?,
                note: r.get(5)?,
                sort_order: r.get(6)?,
                addon_ids: Vec::new(),
            })
        })?;
        for r in rows {
            folders.push(r?);
        }

        let mut mem_stmt = conn.prepare(
            "SELECT folder_id, addon_id FROM org_folder_addons ORDER BY sort_order ASC, addon_id ASC",
        )?;
        let mut by_folder: HashMap<String, Vec<AddonId>> = HashMap::new();
        let mem_rows = mem_stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, AddonId(r.get::<_, String>(1)?)))
        })?;
        for row in mem_rows {
            let (fid, aid) = row?;
            by_folder.entry(fid).or_default().push(aid);
        }
        for f in &mut folders {
            if let Some(list) = by_folder.remove(f.id.as_str()) {
                f.addon_ids = list;
            }
        }
        Ok(folders)
    }

    fn get_folder_tx(conn: &Connection, id: &FolderId) -> Result<Option<AddonFolder>, CoreError> {
        let mut folder = conn
            .query_row(
                "SELECT id, parent_id, name, mode, color, note, sort_order FROM org_folders WHERE id = ?1",
                params![id.as_str()],
                |r| {
                    let parent_raw: Option<String> = r.get(1)?;
                    let mode_str: String = r.get(3)?;
                    Ok(AddonFolder {
                        id: FolderId(r.get(0)?),
                        parent_id: parent_raw.map(FolderId),
                        name: r.get(2)?,
                        mode: parse_enum(&mode_str, FolderMode::Normal),
                        color: r.get(4)?,
                        note: r.get(5)?,
                        sort_order: r.get(6)?,
                        addon_ids: Vec::new(),
                    })
                },
            )
            .optional()?;
        if let Some(ref mut f) = folder {
            let mut stmt = conn.prepare(
                "SELECT addon_id FROM org_folder_addons WHERE folder_id = ?1 ORDER BY sort_order ASC, addon_id ASC",
            )?;
            f.addon_ids = stmt
                .query_map(params![id.as_str()], |r| Ok(AddonId(r.get(0)?)))?
                .filter_map(Result::ok)
                .collect();
        }
        Ok(folder)
    }

    fn assert_valid_folder_parent_tx(
        tx: &Connection,
        folder_id: &FolderId,
        parent_id: Option<&FolderId>,
    ) -> Result<(), CoreError> {
        let Some(target_parent) = parent_id else {
            return Ok(());
        };
        if target_parent == folder_id {
            return Err(CoreError::InvalidInput(
                "不能将文件夹移动到自身下".to_string(),
            ));
        }
        let mut cursor = Some(target_parent.clone());
        let mut visited = HashSet::new();
        while let Some(curr) = cursor {
            if !visited.insert(curr.clone()) {
                return Err(CoreError::InvalidInput("检测到文件夹循环嵌套".to_string()));
            }
            if &curr == folder_id {
                return Err(CoreError::InvalidInput(
                    "不能将文件夹移动到其子文件夹下".to_string(),
                ));
            }
            let next_parent: Option<Option<String>> = tx
                .query_row(
                    "SELECT parent_id FROM org_folders WHERE id = ?1",
                    params![curr.as_str()],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(parent_opt) = next_parent else {
                return Err(CoreError::NotFound(format!("父文件夹不存在: {curr}")));
            };
            cursor = parent_opt.map(FolderId);
        }
        Ok(())
    }

    fn next_child_folder_sort_order_tx(
        tx: &Connection,
        parent_id: Option<&FolderId>,
    ) -> Result<i32, CoreError> {
        let max_order: Option<i32> = match parent_id {
            Some(pid) => tx.query_row(
                "SELECT MAX(sort_order) FROM org_folders WHERE parent_id = ?1",
                params![pid.as_str()],
                |r| r.get(0),
            )?,
            None => tx.query_row(
                "SELECT MAX(sort_order) FROM org_folders WHERE parent_id IS NULL",
                [],
                |r| r.get(0),
            )?,
        };
        Ok(max_order.map_or(0, |v| v.saturating_add(1)))
    }

    pub fn save_folder(&self, req: &SaveFolderRequest) -> Result<AddonFolder, CoreError> {
        let name = req.name.trim();
        if name.is_empty() {
            return Err(CoreError::InvalidInput("文件夹名称不能为空".to_string()));
        }
        let color = req
            .color
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let note = req.note.trim().to_string();

        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;

        let folder_id = match req.id.as_ref() {
            Some(existing) if !existing.as_str().trim().is_empty() => {
                FolderId(existing.as_str().trim().to_string())
            }
            _ => FolderId(format!("fld-{}", uuid::Uuid::new_v4())),
        };

        Self::assert_valid_folder_parent_tx(&tx, &folder_id, req.parent_id.as_ref())?;

        let existing_meta: Option<(Option<String>, i32)> = tx
            .query_row(
                "SELECT parent_id, sort_order FROM org_folders WHERE id = ?1",
                params![folder_id.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;

        let sort_order = match req.sort_order {
            Some(explicit) => explicit,
            None => match &existing_meta {
                Some((old_parent, old_order))
                    if old_parent.as_deref() == req.parent_id.as_ref().map(FolderId::as_str) =>
                {
                    *old_order
                }
                _ => Self::next_child_folder_sort_order_tx(&tx, req.parent_id.as_ref())?,
            },
        };

        tx.execute(
            r#"
            INSERT INTO org_folders (id, parent_id, name, mode, color, note, sort_order)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(id) DO UPDATE SET
                parent_id = excluded.parent_id,
                name = excluded.name,
                mode = excluded.mode,
                color = excluded.color,
                note = excluded.note,
                sort_order = excluded.sort_order
            "#,
            params![
                folder_id.as_str(),
                req.parent_id.as_ref().map(FolderId::as_str),
                name,
                serialize_enum(&req.mode),
                color,
                note,
                sort_order,
            ],
        )?;

        let saved = Self::get_folder_tx(&tx, &folder_id)?
            .ok_or_else(|| CoreError::NotFound(format!("文件夹不存在: {folder_id}")))?;
        tx.commit()?;
        Ok(saved)
    }

    pub fn move_folder(
        &self,
        folder_id: &FolderId,
        new_parent_id: Option<&FolderId>,
        sort_order: Option<i32>,
    ) -> Result<AddonFolder, CoreError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;

        let existing: Option<(Option<String>, i32)> = tx
            .query_row(
                "SELECT parent_id, sort_order FROM org_folders WHERE id = ?1",
                params![folder_id.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((old_parent, old_order)) = existing else {
            return Err(CoreError::NotFound(format!("文件夹不存在: {folder_id}")));
        };

        Self::assert_valid_folder_parent_tx(&tx, folder_id, new_parent_id)?;

        let target_order = match sort_order {
            Some(explicit) => explicit,
            None if old_parent.as_deref() == new_parent_id.map(FolderId::as_str) => old_order,
            None => Self::next_child_folder_sort_order_tx(&tx, new_parent_id)?,
        };

        tx.execute(
            "UPDATE org_folders SET parent_id = ?2, sort_order = ?3 WHERE id = ?1",
            params![
                folder_id.as_str(),
                new_parent_id.map(FolderId::as_str),
                target_order,
            ],
        )?;

        let saved = Self::get_folder_tx(&tx, folder_id)?
            .ok_or_else(|| CoreError::NotFound(format!("文件夹不存在: {folder_id}")))?;
        tx.commit()?;
        Ok(saved)
    }

    pub fn delete_folder(
        &self,
        folder_id: &FolderId,
        policy: FolderDeletePolicy,
    ) -> Result<(), CoreError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;

        let parent_raw: Option<Option<String>> = tx
            .query_row(
                "SELECT parent_id FROM org_folders WHERE id = ?1",
                params![folder_id.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        let Some(parent_opt) = parent_raw else {
            return Err(CoreError::NotFound(format!("文件夹不存在: {folder_id}")));
        };

        match policy {
            FolderDeletePolicy::PromoteChildren => {
                // Move direct child folders up to parent_opt (or root if None).
                tx.execute(
                    "UPDATE org_folders SET parent_id = ?2 WHERE parent_id = ?1",
                    params![folder_id.as_str(), parent_opt.as_deref()],
                )?;

                // Move direct addons up to parent_opt (or unorganized if None).
                if let Some(ref pid) = parent_opt {
                    let base_order: i32 = tx
                        .query_row(
                            "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM org_folder_addons WHERE folder_id = ?1",
                            params![pid.as_str()],
                            |r| r.get(0),
                        )?;
                    let direct_addons: Vec<String> = {
                        let mut stmt = tx.prepare(
                            "SELECT addon_id FROM org_folder_addons WHERE folder_id = ?1 ORDER BY sort_order ASC, addon_id ASC",
                        )?;
                        let rows =
                            stmt.query_map(params![folder_id.as_str()], |r| r.get::<_, String>(0))?;
                        let mut out = Vec::new();
                        for row in rows {
                            out.push(row?);
                        }
                        out
                    };
                    for (offset, aid) in direct_addons.into_iter().enumerate() {
                        tx.execute(
                            "UPDATE org_folder_addons SET folder_id = ?2, sort_order = ?3 WHERE addon_id = ?1",
                            params![aid, pid.as_str(), base_order.saturating_add(offset as i32)],
                        )?;
                    }
                } else {
                    tx.execute(
                        "DELETE FROM org_folder_addons WHERE folder_id = ?1",
                        params![folder_id.as_str()],
                    )?;
                }

                tx.execute(
                    "DELETE FROM org_folders WHERE id = ?1",
                    params![folder_id.as_str()],
                )?;
            }
            FolderDeletePolicy::UngroupSubtree => {
                // Collect folder_id and all descendant folder IDs, then delete them all.
                let mut to_delete = Vec::new();
                let mut queue = VecDeque::new();
                let mut seen = HashSet::new();
                seen.insert(folder_id.0.clone());
                queue.push_back(folder_id.0.clone());

                let mut child_stmt =
                    tx.prepare("SELECT id FROM org_folders WHERE parent_id = ?1")?;
                while let Some(curr) = queue.pop_front() {
                    let children: Vec<String> = child_stmt
                        .query_map(params![curr.as_str()], |r| r.get::<_, String>(0))?
                        .filter_map(Result::ok)
                        .collect();
                    for cid in children {
                        if seen.insert(cid.clone()) {
                            queue.push_back(cid);
                        }
                    }
                    to_delete.push(curr);
                }
                drop(child_stmt);

                // Delete leaves first to satisfy any FK ordering cleanly.
                for id in to_delete.into_iter().rev() {
                    tx.execute(
                        "DELETE FROM org_folder_addons WHERE folder_id = ?1",
                        params![id.as_str()],
                    )?;
                    tx.execute(
                        "DELETE FROM org_folders WHERE id = ?1",
                        params![id.as_str()],
                    )?;
                }
            }
        }

        tx.commit()?;
        Ok(())
    }

    pub fn move_addons_to_folder(
        &self,
        addon_ids: &[AddonId],
        target_folder_id: Option<&FolderId>,
    ) -> Result<(), CoreError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;

        if let Some(fid) = target_folder_id {
            let exists: bool = tx
                .prepare("SELECT 1 FROM org_folders WHERE id = ?1")?
                .exists(params![fid.as_str()])?;
            if !exists {
                return Err(CoreError::NotFound(format!("文件夹不存在: {fid}")));
            }
            let base_order: i32 = tx.query_row(
                "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM org_folder_addons WHERE folder_id = ?1",
                params![fid.as_str()],
                |r| r.get(0),
            )?;
            let mut seen = HashSet::new();
            let mut offset = 0i32;
            for aid in addon_ids {
                if !seen.insert(aid) {
                    continue;
                }
                tx.execute(
                    r#"
                    INSERT INTO org_folder_addons (addon_id, folder_id, sort_order)
                    VALUES (?1, ?2, ?3)
                    ON CONFLICT(addon_id) DO UPDATE SET
                        folder_id = excluded.folder_id,
                        sort_order = excluded.sort_order
                    "#,
                    params![
                        aid.as_str(),
                        fid.as_str(),
                        base_order.saturating_add(offset)
                    ],
                )?;
                offset = offset.saturating_add(1);
            }
        } else {
            for aid in addon_ids {
                tx.execute(
                    "DELETE FROM org_folder_addons WHERE addon_id = ?1",
                    params![aid.as_str()],
                )?;
            }
        }

        tx.commit()?;
        Ok(())
    }

    pub fn set_folder_addons(
        &self,
        folder_id: &FolderId,
        addon_ids: &[AddonId],
    ) -> Result<AddonFolder, CoreError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;

        let exists: bool = tx
            .prepare("SELECT 1 FROM org_folders WHERE id = ?1")?
            .exists(params![folder_id.as_str()])?;
        if !exists {
            return Err(CoreError::NotFound(format!("文件夹不存在: {folder_id}")));
        }

        tx.execute(
            "DELETE FROM org_folder_addons WHERE folder_id = ?1",
            params![folder_id.as_str()],
        )?;

        let mut seen = HashSet::new();
        let mut pos = 0i32;
        for aid in addon_ids {
            if !seen.insert(aid) {
                continue;
            }
            tx.execute(
                r#"
                INSERT INTO org_folder_addons (addon_id, folder_id, sort_order)
                VALUES (?1, ?2, ?3)
                ON CONFLICT(addon_id) DO UPDATE SET
                    folder_id = excluded.folder_id,
                    sort_order = excluded.sort_order
                "#,
                params![aid.as_str(), folder_id.as_str(), pos],
            )?;
            pos = pos.saturating_add(1);
        }

        let updated = Self::get_folder_tx(&tx, folder_id)?
            .ok_or_else(|| CoreError::NotFound(format!("文件夹不存在: {folder_id}")))?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn get_folder_last_enabled(&self, folder_id: &FolderId) -> Result<Vec<AddonId>, CoreError> {
        let conn = self.lock_conn()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT last_enabled_json FROM org_folders WHERE id = ?1",
                params![folder_id.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(raw
            .and_then(|s| serde_json::from_str::<Vec<AddonId>>(&s).ok())
            .unwrap_or_default())
    }

    pub fn set_folder_last_enabled(
        &self,
        folder_id: &FolderId,
        addon_ids: &[AddonId],
    ) -> Result<(), CoreError> {
        let conn = self.lock_conn()?;
        let json = serde_json::to_string(addon_ids).unwrap_or_else(|_| "[]".into());
        conn.execute(
            "UPDATE org_folders SET last_enabled_json = ?2 WHERE id = ?1",
            params![folder_id.as_str(), json],
        )?;
        Ok(())
    }

    pub fn list_profiles(&self) -> Result<Vec<LoadoutProfile>, CoreError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, description FROM loadout_profiles ORDER BY name COLLATE NOCASE ASC",
        )?;
        let mut profiles = Vec::new();
        let rows = stmt.query_map([], |r| {
            Ok(LoadoutProfile {
                id: ProfileId(r.get(0)?),
                name: r.get(1)?,
                description: r.get(2)?,
                enabled_addon_ids: Vec::new(),
            })
        })?;
        for r in rows {
            profiles.push(r?);
        }

        let mut mem_stmt = conn.prepare(
            "SELECT addon_id FROM profile_addons WHERE profile_id = ?1 ORDER BY addon_id ASC",
        )?;
        for p in &mut profiles {
            p.enabled_addon_ids = mem_stmt
                .query_map(params![p.id.as_str()], |r| Ok(AddonId(r.get(0)?)))?
                .filter_map(Result::ok)
                .collect();
        }
        Ok(profiles)
    }

    pub fn save_profile(&self, profile: &LoadoutProfile) -> Result<(), CoreError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            r#"
            INSERT INTO loadout_profiles (id, name, description) VALUES (?1, ?2, ?3)
            ON CONFLICT(id) DO UPDATE SET name = excluded.name, description = excluded.description
            "#,
            params![profile.id.as_str(), profile.name, profile.description],
        )?;
        tx.execute(
            "DELETE FROM profile_addons WHERE profile_id = ?1",
            params![profile.id.as_str()],
        )?;
        for aid in &profile.enabled_addon_ids {
            tx.execute(
                "INSERT OR IGNORE INTO profile_addons (profile_id, addon_id) VALUES (?1, ?2)",
                params![profile.id.as_str(), aid.as_str()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_profile(&self, id: &ProfileId) -> Result<(), CoreError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM loadout_profiles WHERE id = ?1",
            params![id.as_str()],
        )?;
        Ok(())
    }
}
