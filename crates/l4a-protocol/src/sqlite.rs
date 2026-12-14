use crate::WorkshopId;
use chrono::{DateTime, Utc};
use rusqlite::Row;
use serde::de::DeserializeOwned;
use serde::Serialize;

pub fn serialize_json_enum<T: Serialize>(val: &T) -> String {
    serde_json::to_string(val)
        .unwrap_or_default()
        .trim_matches('"')
        .to_string()
}

pub fn parse_json_enum<T: DeserializeOwned>(raw: &str, fallback: T) -> T {
    serde_json::from_value(serde_json::Value::String(raw.to_string())).unwrap_or(fallback)
}

pub fn parse_rfc3339(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .map(|d| d.with_timezone(&Utc))
        .ok()
}

pub fn parse_rfc3339_or(raw: &str, fallback: DateTime<Utc>) -> DateTime<Utc> {
    parse_rfc3339(raw).unwrap_or(fallback)
}

pub fn parse_workshop_id_col(col: usize, raw: i64) -> rusqlite::Result<WorkshopId> {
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

pub trait RowExt {
    fn get_wid(&self, idx: usize) -> rusqlite::Result<WorkshopId>;
    fn get_opt_wid(&self, idx: usize) -> rusqlite::Result<Option<WorkshopId>>;
    fn get_rfc3339(&self, idx: usize) -> rusqlite::Result<DateTime<Utc>>;
    fn get_rfc3339_or(
        &self,
        idx: usize,
        fallback: DateTime<Utc>,
    ) -> rusqlite::Result<DateTime<Utc>>;
    fn get_opt_rfc3339(&self, idx: usize) -> rusqlite::Result<Option<DateTime<Utc>>>;
    fn get_opt_rfc3339_or_now(&self, idx: usize) -> rusqlite::Result<Option<DateTime<Utc>>>;
    fn get_json<T: DeserializeOwned>(
        &self,
        idx: usize,
        default: impl FnOnce() -> T,
    ) -> rusqlite::Result<T>;
    fn get_json_or_default<T: DeserializeOwned + Default>(&self, idx: usize)
        -> rusqlite::Result<T>;
    fn get_enum<T: DeserializeOwned>(&self, idx: usize, fallback: T) -> rusqlite::Result<T>;
    fn get_opt_enum<T: DeserializeOwned>(
        &self,
        idx: usize,
        fallback: T,
    ) -> rusqlite::Result<Option<T>>;
    fn get_bool(&self, idx: usize) -> rusqlite::Result<bool>;
    fn get_opt_bool(&self, idx: usize) -> rusqlite::Result<Option<bool>>;
}

impl RowExt for Row<'_> {
    fn get_wid(&self, idx: usize) -> rusqlite::Result<WorkshopId> {
        parse_workshop_id_col(idx, self.get(idx)?)
    }

    fn get_opt_wid(&self, idx: usize) -> rusqlite::Result<Option<WorkshopId>> {
        Ok(self
            .get::<_, Option<i64>>(idx)?
            .and_then(|v| u64::try_from(v).ok())
            .and_then(|v| WorkshopId::new(v).ok()))
    }

    fn get_rfc3339(&self, idx: usize) -> rusqlite::Result<DateTime<Utc>> {
        self.get_rfc3339_or(idx, Utc::now())
    }

    fn get_rfc3339_or(
        &self,
        idx: usize,
        fallback: DateTime<Utc>,
    ) -> rusqlite::Result<DateTime<Utc>> {
        let raw = self.get_ref(idx)?.as_str()?;
        Ok(parse_rfc3339_or(raw, fallback))
    }

    fn get_opt_rfc3339(&self, idx: usize) -> rusqlite::Result<Option<DateTime<Utc>>> {
        Ok(self.get_ref(idx)?.as_str_or_null()?.and_then(parse_rfc3339))
    }

    fn get_opt_rfc3339_or_now(&self, idx: usize) -> rusqlite::Result<Option<DateTime<Utc>>> {
        Ok(self
            .get_ref(idx)?
            .as_str_or_null()?
            .map(|raw| parse_rfc3339_or(raw, Utc::now())))
    }

    fn get_json<T: DeserializeOwned>(
        &self,
        idx: usize,
        default: impl FnOnce() -> T,
    ) -> rusqlite::Result<T> {
        Ok(self
            .get_ref(idx)?
            .as_str_or_null()?
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_else(default))
    }

    fn get_json_or_default<T: DeserializeOwned + Default>(
        &self,
        idx: usize,
    ) -> rusqlite::Result<T> {
        self.get_json(idx, T::default)
    }

    fn get_enum<T: DeserializeOwned>(&self, idx: usize, fallback: T) -> rusqlite::Result<T> {
        Ok(match self.get_ref(idx)?.as_str_or_null()? {
            Some(s) => parse_json_enum(s, fallback),
            None => fallback,
        })
    }

    fn get_opt_enum<T: DeserializeOwned>(
        &self,
        idx: usize,
        fallback: T,
    ) -> rusqlite::Result<Option<T>> {
        Ok(self
            .get_ref(idx)?
            .as_str_or_null()?
            .map(|s| parse_json_enum(s, fallback)))
    }

    fn get_bool(&self, idx: usize) -> rusqlite::Result<bool> {
        Ok(self.get::<_, i64>(idx)? != 0)
    }

    fn get_opt_bool(&self, idx: usize) -> rusqlite::Result<Option<bool>> {
        Ok(self.get::<_, Option<i64>>(idx)?.map(|v| v != 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_workshop_id_col_rejects_zero_and_negative_values() {
        assert_eq!(parse_workshop_id_col(0, 42).unwrap(), WorkshopId(42));
        assert!(matches!(
            parse_workshop_id_col(0, 0),
            Err(rusqlite::Error::FromSqlConversionFailure(0, _, _))
        ));
        assert!(matches!(
            parse_workshop_id_col(2, -5),
            Err(rusqlite::Error::FromSqlConversionFailure(2, _, _))
        ));
    }
}
