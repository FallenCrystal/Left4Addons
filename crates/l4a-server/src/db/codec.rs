use chrono::{DateTime, Utc};
use l4a_protocol::WorkshopId;
use rusqlite::Row;
use std::sync::{Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

pub(super) fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

pub(super) fn read_unpoisoned<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    match lock.read() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

pub(super) fn write_unpoisoned<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    match lock.write() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

pub(super) fn serialize_json_enum<T: serde::Serialize>(val: &T) -> String {
    serde_json::to_string(val)
        .unwrap_or_default()
        .trim_matches('"')
        .to_string()
}

pub(super) fn parse_json_enum<T: serde::de::DeserializeOwned>(s: &str, fallback: T) -> T {
    serde_json::from_value(serde_json::Value::String(s.to_string())).unwrap_or(fallback)
}

pub(super) fn parse_rfc3339_or_now(raw: &str) -> DateTime<Utc> {
    parse_rfc3339_or(raw, Utc::now())
}

pub(super) fn parse_rfc3339_or(raw: &str, fallback: DateTime<Utc>) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(raw)
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or(fallback)
}

pub(super) fn parse_workshop_id_col(col: usize, raw: i64) -> rusqlite::Result<WorkshopId> {
    u64::try_from(raw)
        .ok()
        .and_then(|id| WorkshopId::new(id).ok())
        .ok_or_else(|| {
            rusqlite::Error::FromSqlConversionFailure(
                col,
                rusqlite::types::Type::Integer,
                format!("invalid workshop_id in SQLite row: {raw}").into(),
            )
        })
}

pub(super) fn workshop_id_to_i64(wid: WorkshopId) -> anyhow::Result<i64> {
    i64::try_from(wid.as_u64())
        .map_err(|_| anyhow::anyhow!("WorkshopId 超出 SQLite 整数范围: {wid}"))
}

pub(crate) trait RowExt {
    fn json_enum<T: serde::de::DeserializeOwned>(
        &self,
        idx: usize,
        fallback: T,
    ) -> rusqlite::Result<T>;
    fn opt_json_enum<T: serde::de::DeserializeOwned>(
        &self,
        idx: usize,
        fallback: T,
    ) -> rusqlite::Result<Option<T>>;
    fn json_or_default<T: serde::de::DeserializeOwned + Default>(
        &self,
        idx: usize,
    ) -> rusqlite::Result<T>;
    fn rfc3339_or(&self, idx: usize, fallback: DateTime<Utc>) -> rusqlite::Result<DateTime<Utc>>;
    fn opt_rfc3339_or_now(&self, idx: usize) -> rusqlite::Result<Option<DateTime<Utc>>>;
    fn workshop_id(&self, idx: usize) -> rusqlite::Result<WorkshopId>;
    fn opt_workshop_id(&self, idx: usize) -> rusqlite::Result<Option<WorkshopId>>;
    fn bool_col(&self, idx: usize) -> rusqlite::Result<bool>;
    fn opt_bool_col(&self, idx: usize) -> rusqlite::Result<Option<bool>>;
}

impl RowExt for Row<'_> {
    fn json_enum<T: serde::de::DeserializeOwned>(
        &self,
        idx: usize,
        fallback: T,
    ) -> rusqlite::Result<T> {
        let raw = self.get_ref(idx)?.as_str()?;
        Ok(parse_json_enum(raw, fallback))
    }

    fn opt_json_enum<T: serde::de::DeserializeOwned>(
        &self,
        idx: usize,
        fallback: T,
    ) -> rusqlite::Result<Option<T>> {
        Ok(self
            .get_ref(idx)?
            .as_str_or_null()?
            .map(|raw| parse_json_enum(raw, fallback)))
    }

    fn json_or_default<T: serde::de::DeserializeOwned + Default>(
        &self,
        idx: usize,
    ) -> rusqlite::Result<T> {
        let raw = self.get_ref(idx)?.as_str()?;
        Ok(serde_json::from_str(raw).unwrap_or_default())
    }

    fn rfc3339_or(&self, idx: usize, fallback: DateTime<Utc>) -> rusqlite::Result<DateTime<Utc>> {
        let raw = self.get_ref(idx)?.as_str()?;
        Ok(parse_rfc3339_or(raw, fallback))
    }

    fn opt_rfc3339_or_now(&self, idx: usize) -> rusqlite::Result<Option<DateTime<Utc>>> {
        Ok(self
            .get_ref(idx)?
            .as_str_or_null()?
            .map(parse_rfc3339_or_now))
    }

    fn workshop_id(&self, idx: usize) -> rusqlite::Result<WorkshopId> {
        parse_workshop_id_col(idx, self.get(idx)?)
    }

    fn opt_workshop_id(&self, idx: usize) -> rusqlite::Result<Option<WorkshopId>> {
        Ok(self
            .get::<_, Option<i64>>(idx)?
            .and_then(|v| u64::try_from(v).ok())
            .and_then(|v| WorkshopId::new(v).ok()))
    }

    fn bool_col(&self, idx: usize) -> rusqlite::Result<bool> {
        Ok(self.get::<_, i64>(idx)? != 0)
    }

    fn opt_bool_col(&self, idx: usize) -> rusqlite::Result<Option<bool>> {
        Ok(self.get::<_, Option<i64>>(idx)?.map(|v| v != 0))
    }
}
