use super::metadata::{is_valid_local_cover_key, normalize_valid_remote_cover_url, serialize_enum};
use super::row_ext::RowExt;
use super::LocalDb;
use crate::error::CoreError;
use l4a_protocol::{AddonId, BundleId, BundleKind, BundleRecord};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::Hash;

pub(crate) fn pick_majority_folder<F: Eq + Hash + Clone>(
    members: &[AddonId],
    lookup: impl Fn(&AddonId) -> Option<F>,
) -> Option<F> {
    let mut counts = HashMap::new();
    let mut order = Vec::new();
    for fid in members.iter().filter_map(lookup) {
        let entry = counts.entry(fid.clone()).or_insert(0);
        if *entry == 0 {
            order.push(fid);
        }
        *entry += 1;
    }
    order.into_iter().rev().max_by_key(|fid| counts[fid])
}

pub(crate) fn expand_bundle_siblings(
    addon_ids: &[AddonId],
    by_member: &HashMap<AddonId, Vec<AddonId>>,
    skip: &HashSet<AddonId>,
) -> Vec<AddonId> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for aid in addon_ids {
        if skip.contains(aid) {
            continue;
        }
        if let Some(members) = by_member.get(aid) {
            for m in members {
                if seen.insert(m.clone()) {
                    out.push(m.clone());
                }
            }
        } else if seen.insert(aid.clone()) {
            out.push(aid.clone());
        }
    }
    out
}

impl LocalDb {
    pub fn list_bundles(&self) -> Result<Vec<BundleRecord>, CoreError> {
        Self::list_bundles_tx(&*self.lock_conn()?)
    }

    pub(super) fn list_bundles_tx(conn: &Connection) -> Result<Vec<BundleRecord>, CoreError> {
        let mut bundles = conn
            .prepare("SELECT id, name, kind, locked, maps_json, cover_image FROM bundles ORDER BY name COLLATE NOCASE ASC")?
            .query_map([], |r| {
                Ok(BundleRecord {
                    id: BundleId(r.get(0)?),
                    name: r.get(1)?,
                    kind: r.get_enum(2, BundleKind::Manual)?,
                    locked: r.get_bool(3)?,
                    member_addon_ids: Vec::new(),
                    maps: r.get_json(4, Vec::new)?,
                    cover_image: r.get::<_, Option<String>>(5)?.and_then(|c| {
                        normalize_valid_remote_cover_url(&c).or_else(|| {
                            let t = c.trim();
                            is_valid_local_cover_key(t).then(|| t.to_owned())
                        })
                    }),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        if bundles.is_empty() {
            return Ok(bundles);
        }

        let mut by_bundle: HashMap<String, Vec<AddonId>> = HashMap::new();
        let mut mem_stmt = conn.prepare(
            "SELECT bundle_id, addon_id FROM bundle_members ORDER BY bundle_id ASC, position ASC, addon_id ASC",
        )?;
        for row in mem_stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, AddonId(r.get(1)?))))? {
            let (bid, aid) = row?;
            by_bundle.entry(bid).or_default().push(aid);
        }
        for b in &mut bundles {
            if let Some(members) = by_bundle.remove(b.id.as_str()) {
                b.member_addon_ids = members;
            }
        }
        Ok(bundles)
    }

    pub fn save_bundle(&self, bundle: &BundleRecord) -> Result<(), CoreError> {
        self.write(|tx| {
            Self::write_bundle_tx(tx, bundle)?;
            Self::align_bundle_folders_tx(tx)
        })
    }

    /// 仅用于自动重建分包：若同 ID 的 Bundle 已被用户锁定或为手动分包，拒绝覆盖以严格保护锁定保证。
    pub fn save_auto_bundle(&self, bundle: &BundleRecord) -> Result<bool, CoreError> {
        self.write(|tx| {
            let protected = tx
                .query_row(
                    "SELECT locked, kind FROM bundles WHERE id = ?1",
                    params![bundle.id.as_str()],
                    |r| Ok(r.get_bool(0)? || r.get::<_, String>(1)? == "manual"),
                )
                .optional()?;
            if protected == Some(true) {
                return Ok(false);
            }
            Self::write_bundle_tx(tx, bundle)?;
            Ok(true)
        })
    }

    fn write_bundle_tx(tx: &Connection, bundle: &BundleRecord) -> Result<(), CoreError> {
        tx.execute(
            "INSERT INTO bundles (id, name, kind, locked, maps_json, cover_image) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET
                 name = excluded.name, kind = excluded.kind, locked = excluded.locked,
                 maps_json = excluded.maps_json, cover_image = COALESCE(excluded.cover_image, bundles.cover_image)",
            params![
                bundle.id.as_str(),
                bundle.name,
                serialize_enum(&bundle.kind),
                i64::from(bundle.locked),
                serde_json::to_string(&bundle.maps).unwrap_or_else(|_| "[]".into()),
                bundle.cover_image,
            ],
        )?;
        tx.execute(
            "DELETE FROM bundle_members WHERE bundle_id = ?1",
            params![bundle.id.as_str()],
        )?;
        let mut seen = HashSet::new();
        for (pos, aid) in bundle
            .member_addon_ids
            .iter()
            .filter(|id| seen.insert(*id))
            .enumerate()
        {
            tx.execute(
                "INSERT OR IGNORE INTO bundle_members (bundle_id, addon_id, position) VALUES (?1, ?2, ?3)",
                params![bundle.id.as_str(), aid.as_str(), pos as i64],
            )?;
        }
        Ok(())
    }

    pub fn delete_unlocked_auto_bundles(&self) -> Result<(), CoreError> {
        self.lock_conn()?.execute(
            "DELETE FROM bundles WHERE locked = 0 AND kind != 'manual'",
            [],
        )?;
        Ok(())
    }

    pub fn delete_bundle(&self, id: &BundleId) -> Result<(), CoreError> {
        if self
            .lock_conn()?
            .execute("DELETE FROM bundles WHERE id = ?1", params![id.as_str()])?
            == 0
        {
            return Err(CoreError::NotFound(format!("Bundle {id}")));
        }
        Ok(())
    }

    pub fn set_bundle_locked(&self, id: &BundleId, locked: bool) -> Result<(), CoreError> {
        if self.lock_conn()?.execute(
            "UPDATE bundles SET locked = ?2 WHERE id = ?1",
            params![id.as_str(), i64::from(locked)],
        )? == 0
        {
            return Err(CoreError::NotFound(format!("Bundle {id}")));
        }
        Ok(())
    }

    pub(super) fn multi_part_bundles_tx(tx: &Connection) -> Result<Vec<Vec<AddonId>>, CoreError> {
        let mut by_id: BTreeMap<String, Vec<AddonId>> = BTreeMap::new();
        let mut stmt = tx.prepare(
            "SELECT bm.bundle_id, bm.addon_id FROM bundle_members bm
             JOIN bundles b ON b.id = bm.bundle_id
             ORDER BY bm.bundle_id ASC, bm.position ASC, bm.addon_id ASC",
        )?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, AddonId(r.get(1)?))))? {
            let (bid, aid) = row?;
            by_id.entry(bid).or_default().push(aid);
        }
        Ok(by_id.into_values().filter(|m| m.len() >= 2).collect())
    }

    pub(crate) fn align_bundle_folders(&self) -> Result<(), CoreError> {
        self.write(Self::align_bundle_folders_tx)
    }

    pub(crate) fn align_bundle_folders_tx(tx: &Connection) -> Result<(), CoreError> {
        let bundles = Self::multi_part_bundles_tx(tx)?;
        if bundles.is_empty() {
            return Ok(());
        }
        let mut folder_by_addon: HashMap<AddonId, String> = tx
            .prepare("SELECT addon_id, folder_id FROM org_folder_addons")?
            .query_map([], |r| Ok((AddonId(r.get(0)?), r.get::<_, String>(1)?)))?
            .collect::<Result<HashMap<_, _>, _>>()?;
        if folder_by_addon.is_empty() {
            return Ok(());
        }
        for members in bundles {
            let Some(target_fid) =
                pick_majority_folder(&members, |m| folder_by_addon.get(m).cloned())
            else {
                continue;
            };
            let to_append: Vec<AddonId> = members
                .into_iter()
                .filter(|m| folder_by_addon.get(m) != Some(&target_fid))
                .collect();
            if !to_append.is_empty() {
                let start = Self::next_folder_addon_sort_order_tx(tx, &target_fid)?;
                Self::upsert_folder_addons_tx(tx, &target_fid, &to_append, start)?;
                for m in to_append {
                    folder_by_addon.insert(m, target_fid.clone());
                }
            }
        }
        Ok(())
    }
}
