mod plan;
#[cfg(test)]
mod tests;

use self::plan::{
    numeric_prefix_ranges, LocalSearchTarget, MatchedIdPage, SearchFilters, SearchPage, SearchSort,
    SEARCH_ORDER_COLUMNS,
};
use super::codec::RowExt;
use super::counts::CachedCounts;
use super::{QueryAbortedError, QueryCancelToken, ServerRepo};
use crate::search::{self, ParsedQuery};
use l4a_protocol::{MetadataSource, SearchQuery, SearchResponse, WorkshopFileType, WorkshopId};
use rusqlite::{params_from_iter, types::Value, Connection};

impl ServerRepo {
    pub fn search(&self, query: &SearchQuery, public_only: bool) -> anyhow::Result<SearchResponse> {
        self.search_cancellable(query, public_only, &QueryCancelToken::new())
    }

    pub fn search_cancellable(
        &self,
        query: &SearchQuery,
        public_only: bool,
        cancel: &QueryCancelToken,
    ) -> anyhow::Result<SearchResponse> {
        self.search_cancellable_with_exact_untyped(query, public_only, None, cancel)
    }

    pub(crate) fn search_cancellable_with_exact_untyped(
        &self,
        query: &SearchQuery,
        public_only: bool,
        exact_untyped_id: Option<WorkshopId>,
        cancel: &QueryCancelToken,
    ) -> anyhow::Result<SearchResponse> {
        let page = query.page.max(1);
        let page_size = query.page_size.clamp(1, 100);
        let offset = u64::from(page - 1) * u64::from(page_size);
        self.with_cancellable_read_snapshot(cancel, |conn| {
            let (total, ids) = self.ranked_matches(
                conn,
                query,
                public_only,
                exact_untyped_id,
                offset,
                page_size,
                cancel,
            )?;
            if cancel.is_cancelled() {
                return Err(QueryAbortedError::Cancelled.into());
            }
            let mut by_id = Self::get_items_with_conn(conn, &ids)?;
            if cancel.is_cancelled() {
                return Err(QueryAbortedError::Cancelled.into());
            }
            let items = ids
                .into_iter()
                .filter_map(|id| by_id.remove(&id).map(|meta| meta.record))
                .collect();
            Ok(SearchResponse {
                items,
                total,
                page,
                page_size,
                source: MetadataSource::CatalogServer,
            })
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn ranked_matches(
        &self,
        conn: &Connection,
        query: &SearchQuery,
        public_only: bool,
        exact_untyped_id: Option<WorkshopId>,
        offset: u64,
        limit: u32,
        cancel: &QueryCancelToken,
    ) -> anyhow::Result<MatchedIdPage> {
        if cancel.is_cancelled() {
            return Err(QueryAbortedError::Cancelled.into());
        }
        let filters = SearchFilters::new(query, public_only, exact_untyped_id);
        let sort = SearchSort::from_name(query.sort.as_deref());
        let target = LocalSearchTarget::from_name(query.search_target.as_deref());
        let parsed = query.query.as_deref().and_then(search::parse_query);

        let Some(parsed) = parsed else {
            return self.browse_items(conn, &filters, sort, limit, offset, cancel);
        };
        let is_hash_exact = target == LocalSearchTarget::All && parsed.raw_trimmed.starts_with('#');
        if let Some(id) = parsed
            .exact_workshop_id
            .filter(|_| parsed.numeric_prefix.is_none() || is_hash_exact)
        {
            return Self::search_exact_id(conn, &filters, id, offset);
        }

        let mut selection = SearchPage::new(sort, limit, offset);
        if parsed.terms.is_empty() {
            Self::search_symbol_only(conn, &parsed, &filters, target, &mut selection, cancel)?;
        } else {
            Self::search_indexed(conn, &parsed, &filters, target, &mut selection, cancel)?;
        }
        Ok(selection.finish())
    }

    fn fast_browse_total(filters: &SearchFilters, counts: &CachedCounts) -> Option<u64> {
        if filters.tag.is_some() || filters.exact_untyped_id.is_some() {
            return None;
        }
        if filters.public_only {
            match (filters.file_type, filters.status.as_deref()) {
                (Some(WorkshopFileType::Item), None) => Some(counts.public_items),
                (Some(WorkshopFileType::Collection), None) => Some(counts.public_collections),
                (None, None) => Some(counts.public_items + counts.public_collections),
                (Some(WorkshopFileType::Item), Some("active")) => Some(counts.public_active_items),
                (Some(WorkshopFileType::Collection), Some("active")) => {
                    Some(counts.public_active_collections)
                }
                (None, Some("active")) => {
                    Some(counts.public_active_items + counts.public_active_collections)
                }
                _ => None,
            }
        } else {
            match (filters.file_type, filters.status.as_deref()) {
                (None, None) => Some(counts.stats.total_items),
                (None, Some("active")) => Some(counts.stats.active_items),
                (None, Some("removed")) => Some(counts.stats.removed_items),
                (None, Some("private_or_unavailable")) => Some(counts.stats.private_items),
                (Some(WorkshopFileType::Collection), None) => Some(counts.stats.collections_count),
                (Some(WorkshopFileType::Item), None) => Some(
                    counts
                        .stats
                        .total_items
                        .saturating_sub(counts.stats.collections_count),
                ),
                _ => None,
            }
        }
    }

    fn browse_items(
        &self,
        conn: &Connection,
        filters: &SearchFilters,
        sort: SearchSort,
        page_size: u32,
        offset: u64,
        cancel: &QueryCancelToken,
    ) -> anyhow::Result<MatchedIdPage> {
        let mut filter_params = Vec::new();
        let where_clause = filters.build_where(&mut filter_params);
        let order_by = sort.browse_order();

        let mut list_params = filter_params.clone();
        list_params.push(Value::Integer(i64::from(page_size)));
        let limit_idx = list_params.len();
        list_params.push(Value::Integer(i64::try_from(offset).unwrap_or(i64::MAX)));
        let offset_idx = list_params.len();

        let seq_before = self.write_seq();
        let pre_cached = (seq_before & 1 == 0)
            .then(|| self.try_cached_counts())
            .flatten()
            .and_then(|c| {
                Self::fast_browse_total(filters, &c.counts).map(|total| (total, c.data_version))
            });

        let sql = format!(
            "SELECT w.workshop_id FROM workshop_items w WHERE {where_clause}
             ORDER BY {order_by} LIMIT ?{limit_idx} OFFSET ?{offset_idx}"
        );
        let mut stmt = conn.prepare_cached(&sql)?;
        let mut rows = stmt.query(params_from_iter(list_params.iter()))?;
        let mut ids = Vec::new();
        let first = rows.next()?;
        // First `rows.next()` pins the WAL snapshot. Check for local and external commits.
        let snapshot_verified_total = pre_cached
            .filter(|&(_, data_version)| {
                seq_before == self.write_seq() && self.external_data_version() == Some(data_version)
            })
            .map(|(total, _)| total);
        if let Some(row) = first {
            let mut scanned: u32 = 1;
            ids.push(row.workshop_id(0)?);
            while let Some(row) = rows.next()? {
                scanned = scanned.wrapping_add(1);
                if scanned & 0xFF == 0 && cancel.is_cancelled() {
                    return Err(QueryAbortedError::Cancelled.into());
                }
                ids.push(row.workshop_id(0)?);
            }
        }
        drop(rows);
        if cancel.is_cancelled() {
            return Err(QueryAbortedError::Cancelled.into());
        }
        let total = if let Some(fast_total) = snapshot_verified_total {
            fast_total
        } else {
            let count_sql = format!("SELECT COUNT(*) FROM workshop_items w WHERE {where_clause}");
            let mut count_stmt = conn.prepare_cached(&count_sql)?;
            count_stmt.query_row(params_from_iter(filter_params.iter()), |r| r.get(0))?
        };
        Ok((total, ids))
    }

    fn search_exact_id(
        conn: &Connection,
        filters: &SearchFilters,
        id: u64,
        offset: u64,
    ) -> anyhow::Result<MatchedIdPage> {
        let Ok(id) = i64::try_from(id) else {
            return Ok((0, Vec::new()));
        };
        let mut params = vec![Value::Integer(id)];
        let where_clause = filters.build_where(&mut params);
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT w.workshop_id FROM workshop_items w
             WHERE w.workshop_id = ?1 AND {where_clause}"
        ))?;
        let mut rows = stmt.query(params_from_iter(params.iter()))?;
        if rows.next()?.is_none() {
            return Ok((0, Vec::new()));
        }
        let ids = if offset == 0 {
            vec![WorkshopId(id as u64)]
        } else {
            Vec::new()
        };
        Ok((1, ids))
    }

    fn search_indexed(
        conn: &Connection,
        parsed: &ParsedQuery,
        filters: &SearchFilters,
        target: LocalSearchTarget,
        page: &mut SearchPage,
        cancel: &QueryCancelToken,
    ) -> anyhow::Result<()> {
        let fts_source = filters.fts_source();
        if target != LocalSearchTarget::DescriptionOnly {
            let fts_query = match target {
                LocalSearchTarget::TitleOnly => search::build_title_only_fts_query(parsed),
                LocalSearchTarget::All => search::build_primary_fts_query(parsed),
                LocalSearchTarget::DescriptionOnly => unreachable!(),
            };
            if let Some(fts_query) = fts_query {
                let mut params = Vec::new();
                let where_clause = filters.build_where(&mut params);
                params.push(Value::Text(fts_query));
                let fts_idx = params.len();

                let mut numeric_ranges = if target == LocalSearchTarget::All {
                    parsed
                        .numeric_prefix
                        .as_deref()
                        .map(numeric_prefix_ranges)
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                if target == LocalSearchTarget::All && numeric_ranges.is_empty() {
                    if let Some(exact) = parsed
                        .exact_workshop_id
                        .and_then(|id| i64::try_from(id).ok())
                    {
                        numeric_ranges.push((exact, exact));
                    }
                }

                let sql = if !numeric_ranges.is_empty() {
                    let mut union_parts = vec![format!(
                        "SELECT rowid AS workshop_id FROM workshop_items_fts WHERE workshop_items_fts MATCH ?{fts_idx}"
                    )];
                    for (lo, hi) in numeric_ranges {
                        params.push(Value::Integer(lo));
                        let lo_idx = params.len();
                        params.push(Value::Integer(hi));
                        let hi_idx = params.len();
                        union_parts.push(format!(
                            "SELECT workshop_id FROM workshop_items WHERE workshop_id BETWEEN ?{lo_idx} AND ?{hi_idx}"
                        ));
                    }
                    let candidates = union_parts.join(" UNION ");
                    format!(
                        "SELECT {SEARCH_ORDER_COLUMNS}, w.creator_name
                         FROM ({candidates}) candidates
                         JOIN workshop_items w ON w.workshop_id = candidates.workshop_id
                         WHERE {where_clause}"
                    )
                } else {
                    format!(
                        "SELECT {SEARCH_ORDER_COLUMNS}, w.creator_name
                         {fts_source}
                         WHERE workshop_items_fts MATCH ?{fts_idx} AND {where_clause}"
                    )
                };

                let mut stmt = conn.prepare_cached(&sql)?;
                let rows = stmt.query(params_from_iter(params.iter()))?;
                page.collect(rows, cancel, |row, id| {
                    let title = row.get_ref(1)?.as_str()?;
                    let creator = row.get_ref(5)?.as_str_or_null()?;
                    Ok(match target {
                        LocalSearchTarget::TitleOnly => {
                            search::score_title_only_candidate(parsed, title)
                        }
                        LocalSearchTarget::All => {
                            search::score_primary_candidate(parsed, id.as_u64(), title, creator)
                        }
                        LocalSearchTarget::DescriptionOnly => unreachable!(),
                    })
                })?;
            }
        }

        if cancel.is_cancelled() {
            return Err(QueryAbortedError::Cancelled.into());
        }

        if target == LocalSearchTarget::DescriptionOnly
            || (target == LocalSearchTarget::All && page.total == 0)
        {
            if let Some(desc_query) = search::build_desc_fts_query(parsed) {
                let mut params = Vec::new();
                let where_clause = filters.build_where(&mut params);
                params.push(Value::Text(desc_query));
                let fts_idx = params.len();
                let mut stmt = conn.prepare_cached(&format!(
                    "SELECT {SEARCH_ORDER_COLUMNS}, w.description {fts_source}
                     WHERE workshop_items_fts MATCH ?{fts_idx} AND {where_clause}"
                ))?;
                let rows = stmt.query(params_from_iter(params.iter()))?;
                page.collect(rows, cancel, |row, _| {
                    let description = row.get_ref(5)?.as_str_or_null()?;
                    Ok(description.and_then(|desc| search::score_desc_candidate(parsed, desc)))
                })?;
            }
        }

        Ok(())
    }

    fn search_symbol_only(
        conn: &Connection,
        parsed: &ParsedQuery,
        filters: &SearchFilters,
        target: LocalSearchTarget,
        page: &mut SearchPage,
        cancel: &QueryCancelToken,
    ) -> anyhow::Result<()> {
        if target != LocalSearchTarget::DescriptionOnly {
            let mut params = Vec::new();
            let where_clause = filters.build_where(&mut params);
            let mut stmt = conn.prepare_cached(&format!(
                "SELECT {SEARCH_ORDER_COLUMNS} FROM workshop_items w WHERE {where_clause}"
            ))?;
            let rows = stmt.query(params_from_iter(params.iter()))?;
            page.collect(rows, cancel, |row, _| {
                let title = row.get_ref(1)?.as_str()?;
                Ok(search::score_symbol_only_title(parsed, title))
            })?;
        }

        if cancel.is_cancelled() {
            return Err(QueryAbortedError::Cancelled.into());
        }

        if target == LocalSearchTarget::DescriptionOnly
            || (target == LocalSearchTarget::All && page.total == 0)
        {
            let mut params = Vec::new();
            let where_clause = filters.build_where(&mut params);
            let mut stmt = conn.prepare_cached(&format!(
                "SELECT {SEARCH_ORDER_COLUMNS}, w.description FROM workshop_items w
                 WHERE {where_clause} AND w.description IS NOT NULL"
            ))?;
            let rows = stmt.query(params_from_iter(params.iter()))?;
            page.collect(rows, cancel, |row, _| {
                let description = row.get_ref(5)?.as_str()?;
                Ok(search::score_symbol_only_desc(parsed, description))
            })?;
        }

        Ok(())
    }
}
