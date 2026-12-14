use super::bundles::expand_bundle_siblings;
use super::metadata::serialize_enum;
use super::row_ext::RowExt;
use super::LocalDb;
use crate::error::CoreError;
use l4a_protocol::{
    AddonDirType, AddonFolder, AddonId, BundleRecord, FolderDeletePolicy, FolderId, FolderMode,
    InstallState, SaveFolderRequest, WorkshopId,
};
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::collections::{HashMap, HashSet};

pub(crate) type AddonToggleState = (InstallState, Option<AddonDirType>, bool);
pub(crate) type FolderToggleSnapshot = (
    Vec<(AddonFolder, Vec<AddonId>)>,
    HashMap<AddonId, AddonToggleState>,
    Vec<BundleRecord>,
);

fn map_folder_row(r: &Row<'_>) -> rusqlite::Result<(AddonFolder, Vec<AddonId>)> {
    Ok((
        AddonFolder {
            id: FolderId(r.get(0)?),
            parent_id: r.get::<_, Option<String>>(1)?.map(FolderId),
            name: r.get(2)?,
            mode: r.get_enum(3, FolderMode::Normal)?,
            color: r.get(4)?,
            note: r.get(5)?,
            sort_order: r.get(6)?,
            addon_ids: Vec::new(),
        },
        r.get_json(7, Vec::new)?,
    ))
}

impl LocalDb {
    pub fn list_folders(&self) -> Result<Vec<AddonFolder>, CoreError> {
        Ok(Self::query_folders_tx(&*self.lock_conn()?, None)?
            .into_iter()
            .map(|(f, _)| f)
            .collect())
    }

    pub fn get_folder(&self, id: &FolderId) -> Result<Option<AddonFolder>, CoreError> {
        Ok(Self::query_folders_tx(&*self.lock_conn()?, Some(id))?
            .pop()
            .map(|(f, _)| f))
    }

    fn query_folders_tx(
        conn: &Connection,
        only_id: Option<&FolderId>,
    ) -> Result<Vec<(AddonFolder, Vec<AddonId>)>, CoreError> {
        let filter_id = only_id.map(FolderId::as_str);
        let mut folders = conn
            .prepare(
                "SELECT id, parent_id, name, mode, color, note, sort_order, last_enabled_json
                 FROM org_folders WHERE (?1 IS NULL OR id = ?1)
                 ORDER BY COALESCE(parent_id, '') ASC, sort_order ASC, name COLLATE NOCASE ASC, id ASC",
            )?
            .query_map(params![filter_id], map_folder_row)?
            .collect::<Result<Vec<_>, _>>()?;
        if folders.is_empty() {
            return Ok(folders);
        }
        let mut by_folder: HashMap<String, Vec<AddonId>> = HashMap::new();
        let mut stmt = conn.prepare(
            "SELECT folder_id, addon_id FROM org_folder_addons
             WHERE (?1 IS NULL OR folder_id = ?1)
             ORDER BY sort_order ASC, addon_id ASC",
        )?;
        for row in stmt.query_map(params![filter_id], |r| {
            Ok((r.get::<_, String>(0)?, AddonId(r.get(1)?)))
        })? {
            let (fid, aid) = row?;
            by_folder.entry(fid).or_default().push(aid);
        }
        for (f, _) in &mut folders {
            if let Some(list) = by_folder.remove(f.id.as_str()) {
                f.addon_ids = list;
            }
        }
        Ok(folders)
    }

    pub(crate) fn load_folder_toggle_data(&self) -> Result<FolderToggleSnapshot, CoreError> {
        let conn = self.lock_conn()?;
        let folders = Self::query_folders_tx(&conn, None)?;
        let addons = conn
            .prepare("SELECT id, install_state, primary_dir, enabled FROM addons")?
            .query_map([], |r| {
                Ok((
                    AddonId(r.get(0)?),
                    (
                        r.get_enum(1, InstallState::Installed)?,
                        r.get_opt_enum(2, AddonDirType::Loading)?,
                        r.get_bool(3)?,
                    ),
                ))
            })?
            .collect::<Result<HashMap<_, _>, _>>()?;
        Ok((folders, addons, Self::list_bundles_tx(&conn)?))
    }

    fn require_folder_tx(conn: &Connection, id: &FolderId) -> Result<AddonFolder, CoreError> {
        Self::query_folders_tx(conn, Some(id))?
            .pop()
            .map(|(f, _)| f)
            .ok_or_else(|| CoreError::NotFound(format!("文件夹不存在: {id}")))
    }

    fn assert_folder_exists_tx(tx: &Connection, id: &FolderId) -> Result<(), CoreError> {
        if !tx
            .prepare("SELECT 1 FROM org_folders WHERE id = ?1")?
            .exists(params![id.as_str()])?
        {
            return Err(CoreError::NotFound(format!("文件夹不存在: {id}")));
        }
        Ok(())
    }

    fn folder_parent_and_order_tx(
        tx: &Connection,
        id: &FolderId,
    ) -> Result<Option<(Option<String>, i32)>, CoreError> {
        Ok(tx
            .query_row(
                "SELECT parent_id, sort_order FROM org_folders WHERE id = ?1",
                params![id.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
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
            return Err(CoreError::InvalidInput("不能将文件夹移动到自身下".into()));
        }
        let mut cursor = Some(target_parent.clone());
        let mut visited = HashSet::new();
        while let Some(curr) = cursor {
            if !visited.insert(curr.clone()) {
                return Err(CoreError::InvalidInput("检测到文件夹循环嵌套".into()));
            }
            if &curr == folder_id {
                return Err(CoreError::InvalidInput(
                    "不能将文件夹移动到其子文件夹下".into(),
                ));
            }
            let Some(parent_opt) = tx
                .query_row(
                    "SELECT parent_id FROM org_folders WHERE id = ?1",
                    params![curr.as_str()],
                    |r| r.get::<_, Option<String>>(0),
                )
                .optional()?
            else {
                return Err(CoreError::NotFound(format!("父文件夹不存在: {curr}")));
            };
            cursor = parent_opt.map(FolderId);
        }
        Ok(())
    }

    fn next_sort_order_tx(
        tx: &Connection,
        sql: &str,
        param: Option<&str>,
    ) -> Result<i32, CoreError> {
        let max_order: Option<i32> = tx.query_row(sql, params![param], |r| r.get(0))?;
        Ok(max_order.map_or(0, |v| v.saturating_add(1)))
    }

    fn next_child_folder_sort_order_tx(
        tx: &Connection,
        parent_id: Option<&FolderId>,
    ) -> Result<i32, CoreError> {
        Self::next_sort_order_tx(
            tx,
            "SELECT MAX(sort_order) FROM org_folders WHERE parent_id IS ?1",
            parent_id.map(FolderId::as_str),
        )
    }

    fn resolve_folder_sort_order_tx(
        tx: &Connection,
        parent_id: Option<&FolderId>,
        sort_order: Option<i32>,
        existing: Option<&(Option<String>, i32)>,
    ) -> Result<i32, CoreError> {
        if let Some(explicit) = sort_order {
            return Ok(explicit);
        }
        if let Some((old_parent, old_order)) = existing {
            if old_parent.as_deref() == parent_id.map(FolderId::as_str) {
                return Ok(*old_order);
            }
        }
        Self::next_child_folder_sort_order_tx(tx, parent_id)
    }

    pub(super) fn next_folder_addon_sort_order_tx(
        tx: &Connection,
        folder_id: &str,
    ) -> Result<i32, CoreError> {
        Self::next_sort_order_tx(
            tx,
            "SELECT MAX(sort_order) FROM org_folder_addons WHERE folder_id = ?1",
            Some(folder_id),
        )
    }

    pub(super) fn upsert_folder_addons_tx(
        tx: &Connection,
        folder_id: &str,
        addon_ids: &[AddonId],
        start_order: i32,
    ) -> Result<(), CoreError> {
        let mut seen = HashSet::new();
        for (offset, aid) in addon_ids.iter().filter(|id| seen.insert(*id)).enumerate() {
            tx.execute(
                "INSERT INTO org_folder_addons (addon_id, folder_id, sort_order) VALUES (?1, ?2, ?3)
                 ON CONFLICT(addon_id) DO UPDATE SET folder_id = excluded.folder_id, sort_order = excluded.sort_order",
                params![aid.as_str(), folder_id, start_order.saturating_add(offset as i32)],
            )?;
        }
        Ok(())
    }

    pub fn save_folder(&self, req: &SaveFolderRequest) -> Result<AddonFolder, CoreError> {
        self.write(|tx| Self::save_folder_tx(tx, req))
    }

    fn save_folder_tx(tx: &Connection, req: &SaveFolderRequest) -> Result<AddonFolder, CoreError> {
        let name = req.name.trim();
        if name.is_empty() {
            return Err(CoreError::InvalidInput("文件夹名称不能为空".into()));
        }
        let color = req
            .color
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let folder_id = req
            .id
            .as_ref()
            .map(|id| id.as_str().trim())
            .filter(|s| !s.is_empty())
            .map_or_else(
                || FolderId(format!("fld-{}", uuid::Uuid::new_v4())),
                |s| FolderId(s.to_owned()),
            );

        Self::assert_valid_folder_parent_tx(tx, &folder_id, req.parent_id.as_ref())?;
        let existing_meta = Self::folder_parent_and_order_tx(tx, &folder_id)?;
        let sort_order = Self::resolve_folder_sort_order_tx(
            tx,
            req.parent_id.as_ref(),
            req.sort_order,
            existing_meta.as_ref(),
        )?;

        tx.execute(
            "INSERT INTO org_folders (id, parent_id, name, mode, color, note, sort_order) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
                 parent_id = excluded.parent_id, name = excluded.name, mode = excluded.mode,
                 color = excluded.color, note = excluded.note, sort_order = excluded.sort_order",
            params![
                folder_id.as_str(),
                req.parent_id.as_ref().map(FolderId::as_str),
                name,
                serialize_enum(&req.mode),
                color,
                req.note.trim(),
                sort_order,
            ],
        )?;
        Self::require_folder_tx(tx, &folder_id)
    }

    pub fn move_folder(
        &self,
        folder_id: &FolderId,
        new_parent_id: Option<&FolderId>,
        sort_order: Option<i32>,
    ) -> Result<AddonFolder, CoreError> {
        self.write(|tx| {
            let existing = Self::folder_parent_and_order_tx(tx, folder_id)?
                .ok_or_else(|| CoreError::NotFound(format!("文件夹不存在: {folder_id}")))?;
            Self::assert_valid_folder_parent_tx(tx, folder_id, new_parent_id)?;
            let target_order =
                Self::resolve_folder_sort_order_tx(tx, new_parent_id, sort_order, Some(&existing))?;
            tx.execute(
                "UPDATE org_folders SET parent_id = ?2, sort_order = ?3 WHERE id = ?1",
                params![
                    folder_id.as_str(),
                    new_parent_id.map(FolderId::as_str),
                    target_order
                ],
            )?;
            Self::require_folder_tx(tx, folder_id)
        })
    }

    pub fn delete_folder(
        &self,
        folder_id: &FolderId,
        policy: FolderDeletePolicy,
    ) -> Result<(), CoreError> {
        self.write(|tx| {
            let parent_opt = Self::folder_parent_and_order_tx(tx, folder_id)?
                .ok_or_else(|| CoreError::NotFound(format!("文件夹不存在: {folder_id}")))?
                .0
                .map(FolderId);

            match policy {
                FolderDeletePolicy::PromoteChildren => {
                    let child_ids: Vec<String> = tx
                        .prepare("SELECT id FROM org_folders WHERE parent_id = ?1 ORDER BY sort_order ASC, name COLLATE NOCASE ASC, id ASC")?
                        .query_map(params![folder_id.as_str()], |r| r.get(0))?
                        .collect::<Result<Vec<_>, _>>()?;
                    let base_folder_order =
                        Self::next_child_folder_sort_order_tx(tx, parent_opt.as_ref())?;
                    for (offset, cid) in child_ids.into_iter().enumerate() {
                        tx.execute(
                            "UPDATE org_folders SET parent_id = ?2, sort_order = ?3 WHERE id = ?1",
                            params![
                                cid,
                                parent_opt.as_ref().map(FolderId::as_str),
                                base_folder_order.saturating_add(offset as i32),
                            ],
                        )?;
                    }

                    if let Some(ref pid) = parent_opt {
                        let base_order = Self::next_folder_addon_sort_order_tx(tx, pid.as_str())?;
                        let direct_addons: Vec<AddonId> = tx
                            .prepare("SELECT addon_id FROM org_folder_addons WHERE folder_id = ?1 ORDER BY sort_order ASC, addon_id ASC")?
                            .query_map(params![folder_id.as_str()], |r| Ok(AddonId(r.get(0)?)))?
                            .collect::<Result<Vec<_>, _>>()?;
                        Self::upsert_folder_addons_tx(tx, pid.as_str(), &direct_addons, base_order)?;
                    }
                    tx.execute("DELETE FROM org_folders WHERE id = ?1", params![folder_id.as_str()])?;
                }
                FolderDeletePolicy::UngroupSubtree => {
                    tx.execute(
                        "WITH RECURSIVE subtree(id) AS (
                             SELECT ?1 UNION SELECT f.id FROM org_folders f JOIN subtree s ON f.parent_id = s.id
                         )
                         DELETE FROM org_folders WHERE id IN (SELECT id FROM subtree)",
                        params![folder_id.as_str()],
                    )?;
                }
            }
            Ok(())
        })
    }

    pub fn move_addons_to_folder(
        &self,
        addon_ids: &[AddonId],
        target_folder_id: Option<&FolderId>,
    ) -> Result<(), CoreError> {
        self.write(|tx| Self::move_addons_to_folder_tx(tx, addon_ids, target_folder_id))
    }

    fn move_addons_to_folder_tx(
        tx: &Connection,
        addon_ids: &[AddonId],
        target_folder_id: Option<&FolderId>,
    ) -> Result<(), CoreError> {
        let mut by_member = HashMap::new();
        for members in Self::multi_part_bundles_tx(tx)? {
            for m in &members {
                by_member.insert(m.clone(), members.clone());
            }
        }
        let expanded = expand_bundle_siblings(addon_ids, &by_member, &HashSet::new());
        if let Some(fid) = target_folder_id {
            Self::assert_folder_exists_tx(tx, fid)?;
            let base_order = Self::next_folder_addon_sort_order_tx(tx, fid.as_str())?;
            Self::upsert_folder_addons_tx(tx, fid.as_str(), &expanded, base_order)?;
        } else {
            for aid in expanded {
                tx.execute(
                    "DELETE FROM org_folder_addons WHERE addon_id = ?1",
                    params![aid.as_str()],
                )?;
            }
        }
        Ok(())
    }

    pub fn import_collection_to_folder(
        &self,
        collection_id: WorkshopId,
        parent_id: Option<&FolderId>,
    ) -> Result<AddonFolder, CoreError> {
        self.write(|tx| {
            let collection = Self::query_tracked_collections_tx(tx, Some(collection_id))?
                .pop()
                .ok_or_else(|| CoreError::NotFound(format!("未找到追踪合集 #{collection_id}")))?;
            let trimmed = collection.title.trim();
            let target_name = if trimmed.is_empty() {
                format!("Collection #{collection_id}")
            } else {
                trimmed.to_owned()
            };
            let reused: Option<String> = tx
                .query_row(
                    "SELECT id FROM org_folders WHERE parent_id IS ?1 AND name = ?2 COLLATE NOCASE
                     ORDER BY sort_order ASC, id ASC LIMIT 1",
                    params![parent_id.map(FolderId::as_str), target_name],
                    |r| r.get(0),
                )
                .optional()?;
            let folder_id = match reused {
                Some(id) => FolderId(id),
                None => {
                    Self::save_folder_tx(
                        tx,
                        &SaveFolderRequest {
                            id: None,
                            parent_id: parent_id.cloned(),
                            name: target_name,
                            mode: FolderMode::Normal,
                            color: None,
                            note: format!("Steam Collection #{collection_id}"),
                            sort_order: None,
                        },
                    )?
                    .id
                }
            };

            let mut stmt = tx.prepare(
                "SELECT id FROM addons WHERE workshop_id = ?1 AND install_state = 'installed'
                 ORDER BY title COLLATE NOCASE ASC, id ASC",
            )?;
            let mut to_move = Vec::new();
            for wid in &collection.member_workshop_ids {
                for row in
                    stmt.query_map(params![wid.as_u64() as i64], |r| Ok(AddonId(r.get(0)?)))?
                {
                    to_move.push(row?);
                }
            }
            if !to_move.is_empty() {
                Self::move_addons_to_folder_tx(tx, &to_move, Some(&folder_id))?;
            }
            Self::require_folder_tx(tx, &folder_id)
        })
    }

    pub fn set_folder_addons(
        &self,
        folder_id: &FolderId,
        addon_ids: &[AddonId],
    ) -> Result<AddonFolder, CoreError> {
        self.write(|tx| {
            Self::assert_folder_exists_tx(tx, folder_id)?;
            let prev_in_folder: HashSet<AddonId> = tx
                .prepare("SELECT addon_id FROM org_folder_addons WHERE folder_id = ?1")?
                .query_map(params![folder_id.as_str()], |r| Ok(AddonId(r.get(0)?)))?
                .collect::<Result<HashSet<_>, _>>()?;
            let req_set: HashSet<&AddonId> = addon_ids.iter().collect();

            let mut by_member = HashMap::new();
            let mut removed_members = HashSet::new();
            for members in Self::multi_part_bundles_tx(tx)? {
                let any_removed = members
                    .iter()
                    .any(|m| prev_in_folder.contains(m) && !req_set.contains(m));
                let any_added = members
                    .iter()
                    .any(|m| !prev_in_folder.contains(m) && req_set.contains(m));
                if any_removed && !any_added {
                    removed_members.extend(members);
                } else {
                    for m in &members {
                        by_member.insert(m.clone(), members.clone());
                    }
                }
            }

            let cohesive = expand_bundle_siblings(addon_ids, &by_member, &removed_members);
            tx.execute(
                "DELETE FROM org_folder_addons WHERE folder_id = ?1",
                params![folder_id.as_str()],
            )?;
            Self::upsert_folder_addons_tx(tx, folder_id.as_str(), &cohesive, 0)?;
            Self::align_bundle_folders_tx(tx)?;
            Self::require_folder_tx(tx, folder_id)
        })
    }

    pub fn set_folder_last_enabled(
        &self,
        folder_id: &FolderId,
        addon_ids: &[AddonId],
    ) -> Result<(), CoreError> {
        let json = serde_json::to_string(addon_ids).unwrap_or_else(|_| "[]".into());
        self.lock_conn()?.execute(
            "UPDATE org_folders SET last_enabled_json = ?2 WHERE id = ?1",
            params![folder_id.as_str(), json],
        )?;
        Ok(())
    }

    pub(crate) fn migrate_folder_addon_id_tx(
        tx: &Connection,
        old_id: &AddonId,
        new_id: &AddonId,
    ) -> Result<(), CoreError> {
        Self::migrate_addon_id_table_tx(tx, "org_folder_addons", old_id, new_id)
    }
}
