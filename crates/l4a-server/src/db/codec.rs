use l4a_protocol::WorkshopId;
use rusqlite::{Connection, MappedRows, Row};
use std::sync::{Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

pub(crate) use l4a_protocol::sqlite::{serialize_json_enum, RowExt};

pub(super) fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn read_unpoisoned<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn write_unpoisoned<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn workshop_id_to_i64(wid: WorkshopId) -> anyhow::Result<i64> {
    i64::try_from(wid.as_u64())
        .map_err(|_| anyhow::anyhow!("WorkshopId 超出 SQLite 整数范围: {wid}"))
}

pub(super) fn trim_non_empty(raw: String) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

pub(super) fn in_placeholders(len: usize) -> String {
    vec!["?"; len].join(", ")
}

pub(super) fn collect_rows<T, F>(rows: MappedRows<'_, F>) -> anyhow::Result<Vec<T>>
where
    F: FnMut(&Row<'_>) -> rusqlite::Result<T>,
{
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub(super) fn query_count(conn: &Connection, sql: &str) -> anyhow::Result<u64> {
    let count: i64 = conn.prepare_cached(sql)?.query_row([], |r| r.get(0))?;
    Ok(count.max(0) as u64)
}
