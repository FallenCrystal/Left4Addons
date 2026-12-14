use super::metadata::parse_enum;
use chrono::{DateTime, Utc};
use l4a_protocol::WorkshopId;
use rusqlite::Row;
use serde::de::DeserializeOwned;

pub(crate) trait RowExt {
    fn get_wid(&self, idx: usize) -> rusqlite::Result<WorkshopId>;
    fn get_opt_wid(&self, idx: usize) -> rusqlite::Result<Option<WorkshopId>>;
    fn get_rfc3339(&self, idx: usize) -> rusqlite::Result<DateTime<Utc>>;
    fn get_opt_rfc3339(&self, idx: usize) -> rusqlite::Result<Option<DateTime<Utc>>>;
    fn get_json<T: DeserializeOwned>(
        &self,
        idx: usize,
        default: impl FnOnce() -> T,
    ) -> rusqlite::Result<T>;
    fn get_enum<T: DeserializeOwned>(&self, idx: usize, default: T) -> rusqlite::Result<T>;
    fn get_opt_enum<T: DeserializeOwned>(
        &self,
        idx: usize,
        default: T,
    ) -> rusqlite::Result<Option<T>>;
    fn get_bool(&self, idx: usize) -> rusqlite::Result<bool>;
}

impl RowExt for Row<'_> {
    fn get_wid(&self, idx: usize) -> rusqlite::Result<WorkshopId> {
        let raw: i64 = self.get(idx)?;
        Ok(WorkshopId::new(raw as u64).unwrap_or(WorkshopId(1)))
    }

    fn get_opt_wid(&self, idx: usize) -> rusqlite::Result<Option<WorkshopId>> {
        let raw: Option<i64> = self.get(idx)?;
        Ok(raw.and_then(|v| WorkshopId::new(v as u64).ok()))
    }

    fn get_rfc3339(&self, idx: usize) -> rusqlite::Result<DateTime<Utc>> {
        let raw: String = self.get(idx)?;
        Ok(DateTime::parse_from_rfc3339(&raw)
            .map(|d| d.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now()))
    }

    fn get_opt_rfc3339(&self, idx: usize) -> rusqlite::Result<Option<DateTime<Utc>>> {
        let raw: Option<String> = self.get(idx)?;
        Ok(raw.and_then(|s| {
            DateTime::parse_from_rfc3339(&s)
                .map(|d| d.with_timezone(&Utc))
                .ok()
        }))
    }

    fn get_json<T: DeserializeOwned>(
        &self,
        idx: usize,
        default: impl FnOnce() -> T,
    ) -> rusqlite::Result<T> {
        let raw: Option<String> = self.get(idx)?;
        Ok(raw
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_else(default))
    }

    fn get_enum<T: DeserializeOwned>(&self, idx: usize, default: T) -> rusqlite::Result<T> {
        let raw: Option<String> = self.get(idx)?;
        Ok(match raw {
            Some(s) => parse_enum(&s, default),
            None => default,
        })
    }

    fn get_opt_enum<T: DeserializeOwned>(
        &self,
        idx: usize,
        default: T,
    ) -> rusqlite::Result<Option<T>> {
        let raw: Option<String> = self.get(idx)?;
        Ok(raw.map(|s| parse_enum(&s, default)))
    }

    fn get_bool(&self, idx: usize) -> rusqlite::Result<bool> {
        Ok(self.get::<_, i64>(idx)? != 0)
    }
}
