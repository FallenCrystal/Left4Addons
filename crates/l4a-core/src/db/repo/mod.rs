mod addons;
mod bundles;
mod collections;
mod filter;
mod folders;
pub(crate) mod metadata;
mod profiles;
mod reconcile_tasks;
mod workshop;

pub(crate) use bundles::{expand_bundle_siblings, pick_majority_folder};
pub use filter::CachedFilterVerdictRow;
pub(crate) use folders::AddonToggleState;
pub(super) use l4a_protocol::sqlite::RowExt;
pub use metadata::{
    clean_addon_title, clean_author_name, clean_workshop_title, derive_categories_from_info,
    is_remote_image_url, is_valid_local_cover_key, merge_categories,
    normalize_valid_remote_cover_url, parse_enum, serialize_enum,
};

use crate::db::migrations::run_migrations;
use crate::error::CoreError;
use l4a_protocol::{AddonId, PhysicalFileRecord};
use rusqlite::{Connection, Params, Row};
use std::collections::HashMap;
use std::hash::Hash;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

pub(super) fn query_all<T, C, P>(
    conn: &Connection,
    sql: &str,
    params: P,
    map_row: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
) -> Result<C, CoreError>
where
    C: FromIterator<T>,
    P: Params,
{
    Ok(conn
        .prepare_cached(sql)?
        .query_map(params, map_row)?
        .collect::<rusqlite::Result<C>>()?)
}

pub(super) fn group_rows_by_parent<K, V, P>(
    conn: &Connection,
    sql: &str,
    params: P,
    map_row: impl FnMut(&Row<'_>) -> rusqlite::Result<(K, V)>,
) -> Result<HashMap<K, Vec<V>>, CoreError>
where
    K: Eq + Hash,
    P: Params,
{
    let mut stmt = conn.prepare_cached(sql)?;
    let mut map: HashMap<K, Vec<V>> = HashMap::new();
    for row in stmt.query_map(params, map_row)? {
        let (key, value) = row?;
        map.entry(key).or_default().push(value);
    }
    Ok(map)
}

pub(super) fn to_json_array<T: serde::Serialize + ?Sized>(val: &T) -> String {
    serde_json::to_string(val).unwrap_or_else(|_| "[]".into())
}

pub(super) fn to_json_obj<T: serde::Serialize + ?Sized>(val: &T) -> String {
    serde_json::to_string(val).unwrap_or_else(|_| "{}".into())
}

pub(super) fn exec_require_found(
    conn: &Connection,
    sql: &str,
    params: impl Params,
    msg: impl FnOnce() -> String,
) -> Result<(), CoreError> {
    if conn.execute(sql, params)? == 0 {
        return Err(CoreError::NotFound(msg()));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct PhysicalFileRow {
    pub record: PhysicalFileRecord,
    pub addon_id: Option<AddonId>,
}

pub struct LocalDb {
    conn: Mutex<Connection>,
    // Serializes workspace operations with lifecycle writes to the dependency graph.
    workspace: Mutex<()>,
}

impl LocalDb {
    pub fn open(path: &Path) -> Result<Self, CoreError> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::from_conn(conn)
    }

    pub fn open_in_memory() -> Result<Self, CoreError> {
        Self::from_conn(Connection::open_in_memory()?)
    }

    fn from_conn(conn: Connection) -> Result<Self, CoreError> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        run_migrations(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            workspace: Mutex::new(()),
        })
    }

    pub(super) fn lock_conn(&self) -> Result<MutexGuard<'_, Connection>, CoreError> {
        self.conn
            .lock()
            .map_err(|_| CoreError::InvalidInput("本地数据库互斥锁异常".into()))
    }

    pub(crate) fn lock_workspace(&self) -> Result<MutexGuard<'_, ()>, CoreError> {
        self.workspace
            .lock()
            .map_err(|_| CoreError::Conflict("工作区锁状态异常".into()))
    }

    pub(crate) fn write<T>(
        &self,
        operation: impl FnOnce(&Connection) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        let result = operation(&tx)?;
        tx.commit()?;
        Ok(result)
    }
}
