use crate::db::codec::{serialize_json_enum, RowExt};
use crate::db::{QueryAbortedError, QueryCancelToken};
use crate::search::MatchRank;
use l4a_protocol::{SearchQuery, WorkshopFileType, WorkshopId};
use rusqlite::{types::Value, Row, Rows};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

pub(super) const SEARCH_ORDER_COLUMNS: &str = "
    w.workshop_id, w.title, COALESCE(w.subscriptions, 0),
    COALESCE(w.time_updated, 0), COALESCE(w.time_created, 0)";
// Keep FTS5 on the outside of the join so SQLite runs MATCH once before looking up items.
const FTS_FIRST_SOURCE: &str = "
    FROM workshop_items_fts CROSS JOIN workshop_items w ON w.workshop_id = workshop_items_fts.rowid";
const FTS_COLLECTION_SOURCE: &str = "
    FROM workshop_items_fts JOIN workshop_items w ON w.workshop_id = workshop_items_fts.rowid";

pub(super) type MatchedIdPage = (u64, Vec<WorkshopId>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LocalSearchTarget {
    All,
    TitleOnly,
    DescriptionOnly,
}

impl LocalSearchTarget {
    pub(super) fn from_name(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("title" | "1") => Self::TitleOnly,
            Some("description" | "desc" | "2") => Self::DescriptionOnly,
            _ => Self::All,
        }
    }
}

pub(super) struct SearchFilters {
    pub(super) tag: Option<String>,
    pub(super) status: Option<String>,
    pub(super) public_only: bool,
    pub(super) file_type: Option<WorkshopFileType>,
    pub(super) exact_untyped_id: Option<i64>,
}

impl SearchFilters {
    pub(super) fn new(
        query: &SearchQuery,
        public_only: bool,
        exact_untyped_id: Option<WorkshopId>,
    ) -> Self {
        Self {
            tag: query
                .tag
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_lowercase),
            status: query.status.map(|status| serialize_json_enum(&status)),
            public_only,
            file_type: query.file_type,
            exact_untyped_id: exact_untyped_id.and_then(|wid| i64::try_from(wid.as_u64()).ok()),
        }
    }

    pub(super) fn fts_source(&self) -> &'static str {
        if self.file_type == Some(WorkshopFileType::Collection) {
            // For selective collection filters, let SQLite look up catalog rows first.
            FTS_COLLECTION_SOURCE
        } else {
            FTS_FIRST_SOURCE
        }
    }

    /// Build an index-friendly WHERE predicate list without optional-parameter OR disjunctions.
    pub(super) fn build_where(&self, params: &mut Vec<Value>) -> String {
        let mut clauses = Vec::new();
        if self.public_only {
            clauses.push("w.catalog_indexed = 1 AND w.is_listed = 1".to_string());
        }
        if let Some(ft) = self.file_type {
            params.push(Value::Text(serialize_json_enum(&ft)));
            let ft_idx = params.len();
            if let Some(exact_id) = self.exact_untyped_id {
                params.push(Value::Integer(exact_id));
                let id_idx = params.len();
                clauses.push(format!(
                    "(w.file_type = ?{ft_idx} OR w.workshop_id = ?{id_idx})"
                ));
            } else {
                clauses.push(format!("w.file_type = ?{ft_idx}"));
            }
        }
        if let Some(ref status) = self.status {
            params.push(Value::Text(status.clone()));
            clauses.push(format!("w.status = ?{}", params.len()));
        }
        if let Some(ref tag) = self.tag {
            params.push(Value::Text(tag.clone()));
            clauses.push(format!(
                "EXISTS (SELECT 1 FROM json_each(w.tags_json) WHERE LOWER(value) = ?{})",
                params.len()
            ));
        }
        if clauses.is_empty() {
            "1 = 1".to_string()
        } else {
            clauses.join(" AND ")
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum SearchSort {
    Updated,
    UpdatedAscending,
    Title,
    Subscriptions,
    Newest,
    Relevance,
}

impl SearchSort {
    pub(super) fn from_name(sort: Option<&str>) -> Self {
        match sort.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("updated" | "lastupdated") => Self::Updated,
            Some("updated_asc") => Self::UpdatedAscending,
            Some("title") => Self::Title,
            Some("subscriptions" | "totalprofiles" | "popular" | "trend" | "toprated") => {
                Self::Subscriptions
            }
            Some("newest" | "mostrecent") => Self::Newest,
            _ => Self::Relevance,
        }
    }

    pub(super) fn browse_order(self) -> &'static str {
        match self {
            Self::Updated => "COALESCE(w.time_updated, 0) DESC, w.workshop_id DESC",
            Self::UpdatedAscending => "COALESCE(w.time_updated, 0) ASC, w.workshop_id ASC",
            Self::Title => "w.title COLLATE NOCASE ASC, w.workshop_id ASC",
            Self::Subscriptions => "COALESCE(w.subscriptions, 0) DESC, w.workshop_id ASC",
            Self::Newest => "COALESCE(w.time_created, 0) DESC, w.workshop_id DESC",
            Self::Relevance => {
                "COALESCE(w.subscriptions, 0) DESC, COALESCE(w.time_updated, 0) DESC, w.workshop_id ASC"
            }
        }
    }

    fn entry(self, row: &Row<'_>, id: WorkshopId, rank: MatchRank) -> rusqlite::Result<PageEntry> {
        Ok(match self {
            Self::Updated => PageEntry::TimeDescending(Reverse((row.get(3)?, id))),
            Self::UpdatedAscending => PageEntry::TimeAscending(row.get(3)?, id),
            Self::Title => PageEntry::Title(row.get_ref(1)?.as_str()?.to_ascii_lowercase(), id),
            Self::Subscriptions => PageEntry::Subscriptions(Reverse(row.get(2)?), id),
            Self::Newest => PageEntry::TimeDescending(Reverse((row.get(4)?, id))),
            Self::Relevance => {
                PageEntry::Relevance(rank, Reverse(row.get(2)?), Reverse(row.get(3)?), id)
            }
        })
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum PageEntry {
    TimeDescending(Reverse<(i64, WorkshopId)>),
    TimeAscending(i64, WorkshopId),
    Title(String, WorkshopId),
    Subscriptions(Reverse<i64>, WorkshopId),
    Relevance(MatchRank, Reverse<i64>, Reverse<i64>, WorkshopId),
}

#[derive(PartialEq, Eq)]
struct RankedEntry {
    entry: PageEntry,
    id: WorkshopId,
}

impl Ord for RankedEntry {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.entry.cmp(&other.entry)
    }
}

impl PartialOrd for RankedEntry {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

pub(super) struct SearchPage {
    sort: SearchSort,
    offset: u64,
    limit: u64,
    pub(super) total: u64,
    best: BinaryHeap<RankedEntry>,
}

impl SearchPage {
    pub(super) fn new(sort: SearchSort, page_size: u32, offset: u64) -> Self {
        Self {
            sort,
            offset,
            limit: offset.saturating_add(u64::from(page_size)),
            total: 0,
            best: BinaryHeap::new(),
        }
    }

    pub(super) fn collect(
        &mut self,
        mut rows: Rows<'_>,
        cancel: &QueryCancelToken,
        score: impl Fn(&Row<'_>, WorkshopId) -> rusqlite::Result<Option<MatchRank>>,
    ) -> anyhow::Result<()> {
        let mut scanned: u32 = 0;
        while let Some(row) = rows.next()? {
            scanned = scanned.wrapping_add(1);
            if scanned & 0xFF == 0 && cancel.is_cancelled() {
                return Err(QueryAbortedError::Cancelled.into());
            }
            let id = row.workshop_id(0)?;
            if let Some(rank) = score(row, id)? {
                self.total += 1;
                let entry = RankedEntry {
                    entry: self.sort.entry(row, id, rank)?,
                    id,
                };
                // Count every validated match and keep only the best entries through this page.
                if (self.best.len() as u64) < self.limit {
                    self.best.push(entry);
                } else if let Some(mut last) = self.best.peek_mut() {
                    if entry.entry < last.entry {
                        *last = entry;
                    }
                }
            }
        }
        if cancel.is_cancelled() {
            return Err(QueryAbortedError::Cancelled.into());
        }
        Ok(())
    }

    pub(super) fn finish(mut self) -> MatchedIdPage {
        let offset = usize::try_from(self.offset).unwrap_or(usize::MAX);
        let page_len = self.best.len().saturating_sub(offset);
        // The requested page is at the end of the retained entries in sort order.
        let mut ids: Vec<_> = std::iter::from_fn(|| self.best.pop())
            .take(page_len)
            .map(|ranked| ranked.id)
            .collect();
        ids.reverse();
        (self.total, ids)
    }
}

/// Convert a decimal prefix (e.g. `"610"`) into disjoint `INTEGER PRIMARY KEY` B-tree ranges
/// matching all positive `i64` values whose decimal representation starts with `prefix`.
pub(super) fn numeric_prefix_ranges(prefix: &str) -> Vec<(i64, i64)> {
    if prefix.is_empty() || prefix.starts_with('0') || !prefix.bytes().all(|b| b.is_ascii_digit()) {
        return Vec::new();
    }
    let Ok(base) = prefix.parse::<u128>() else {
        return Vec::new();
    };
    let max_i64 = i64::MAX as u128;
    if base == 0 || base > max_i64 {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut scale: u128 = 1;
    while let Some(lo) = base.checked_mul(scale) {
        if lo > max_i64 {
            break;
        }
        let hi = lo.saturating_add(scale - 1).min(max_i64);
        ranges.push((lo as i64, hi as i64));
        let Some(next_scale) = scale.checked_mul(10) else {
            break;
        };
        scale = next_scale;
    }
    ranges
}
