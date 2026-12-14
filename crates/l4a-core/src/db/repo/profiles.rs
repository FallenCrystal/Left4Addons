use super::LocalDb;
use crate::error::CoreError;
use l4a_protocol::{AddonId, LoadoutProfile, ProfileId};
use rusqlite::{params, Connection};
use std::collections::{HashMap, HashSet};

impl LocalDb {
    pub fn list_profiles(&self) -> Result<Vec<LoadoutProfile>, CoreError> {
        let conn = self.lock_conn()?;
        let mut profiles = conn
            .prepare("SELECT id, name, description FROM loadout_profiles ORDER BY name COLLATE NOCASE ASC")?
            .query_map([], |r| {
                Ok(LoadoutProfile {
                    id: ProfileId(r.get(0)?),
                    name: r.get(1)?,
                    description: r.get(2)?,
                    enabled_addon_ids: Vec::new(),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        if profiles.is_empty() {
            return Ok(profiles);
        }

        let mut by_profile: HashMap<String, Vec<AddonId>> = HashMap::new();
        let mut mem_stmt =
            conn.prepare("SELECT profile_id, addon_id FROM profile_addons ORDER BY addon_id ASC")?;
        for row in mem_stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, AddonId(r.get(1)?))))? {
            let (pid, aid) = row?;
            by_profile.entry(pid).or_default().push(aid);
        }
        for p in &mut profiles {
            if let Some(addons) = by_profile.remove(p.id.as_str()) {
                p.enabled_addon_ids = addons;
            }
        }
        Ok(profiles)
    }

    pub fn save_profile(&self, profile: &LoadoutProfile) -> Result<(), CoreError> {
        self.write(|tx| {
            tx.execute(
                "INSERT INTO loadout_profiles (id, name, description) VALUES (?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET name = excluded.name, description = excluded.description",
                params![profile.id.as_str(), profile.name, profile.description],
            )?;
            tx.execute("DELETE FROM profile_addons WHERE profile_id = ?1", params![profile.id.as_str()])?;
            for aid in &profile.enabled_addon_ids {
                tx.execute(
                    "INSERT OR IGNORE INTO profile_addons (profile_id, addon_id) VALUES (?1, ?2)",
                    params![profile.id.as_str(), aid.as_str()],
                )?;
            }
            Ok(())
        })
    }

    pub fn delete_profile(&self, id: &ProfileId) -> Result<(), CoreError> {
        self.lock_conn()?.execute(
            "DELETE FROM loadout_profiles WHERE id = ?1",
            params![id.as_str()],
        )?;
        Ok(())
    }

    pub fn list_load_order(&self) -> Result<Vec<AddonId>, CoreError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare("SELECT addon_id FROM addon_load_order ORDER BY position ASC, addon_id ASC")?;
        let rows = stmt
            .query_map([], |r| Ok(AddonId(r.get(0)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn replace_load_order(&self, addon_ids: &[AddonId]) -> Result<(), CoreError> {
        self.write(|tx| {
            tx.execute("DELETE FROM addon_load_order", [])?;
            let mut seen = HashSet::new();
            let mut pos: i64 = 0;
            for aid in addon_ids {
                let trimmed = aid.as_str().trim();
                if trimmed.is_empty() || !seen.insert(trimmed.to_owned()) {
                    continue;
                }
                tx.execute(
                    "INSERT INTO addon_load_order (addon_id, position) VALUES (?1, ?2)",
                    params![trimmed, pos],
                )?;
                pos += 1;
            }
            Ok(())
        })
    }

    pub fn clear_load_order(&self) -> Result<(), CoreError> {
        self.lock_conn()?
            .execute("DELETE FROM addon_load_order", [])?;
        Ok(())
    }

    pub(super) fn migrate_addon_id_table_tx(
        tx: &Connection,
        table: &str,
        old_id: &AddonId,
        new_id: &AddonId,
    ) -> Result<(), CoreError> {
        if old_id == new_id {
            return Ok(());
        }
        tx.execute(
            &format!("UPDATE OR IGNORE {table} SET addon_id = ?2 WHERE addon_id = ?1"),
            params![old_id.as_str(), new_id.as_str()],
        )?;
        tx.execute(
            &format!("DELETE FROM {table} WHERE addon_id = ?1"),
            params![old_id.as_str()],
        )?;
        Ok(())
    }

    pub(crate) fn migrate_load_order_addon_id_tx(
        tx: &Connection,
        old_id: &AddonId,
        new_id: &AddonId,
    ) -> Result<(), CoreError> {
        Self::migrate_addon_id_table_tx(tx, "addon_load_order", old_id, new_id)
    }
}
