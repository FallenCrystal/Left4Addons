use super::plan::{SearchFilters, SEARCH_ORDER_COLUMNS};
use crate::db::{CatalogIndexPolicy, ServerRepo};
use crate::upstream::WorkshopObservation;
use chrono::{TimeDelta, Utc};
use l4a_protocol::{
    AdminItemOverrideRequest, MetadataSource, SearchQuery, WorkshopFetchOutcome, WorkshopFileType,
    WorkshopId, WorkshopItemRecord, WorkshopItemStatus,
};
use rusqlite::{params_from_iter, types::Value};

#[test]
fn public_text_search_uses_an_index_suited_to_the_file_type() {
    let repo = ServerRepo::open_in_memory().unwrap();
    for (file_type, expected_index) in [
        (WorkshopFileType::Item, "workshop_items_fts"),
        (WorkshopFileType::Collection, "file_type=?"),
    ] {
        let query = SearchQuery {
            file_type: Some(file_type),
            ..SearchQuery::default()
        };
        let filters = SearchFilters::new(&query, true, None);
        let mut params = Vec::new();
        let where_clause = filters.build_where(&mut params);
        params.push(Value::Text(
            "{title_tokens creator_tokens} : \"增 城\"".into(),
        ));
        let fts_source = filters.fts_source();
        let sql = format!(
            "EXPLAIN QUERY PLAN
             SELECT {SEARCH_ORDER_COLUMNS}, w.creator_name {fts_source}
             WHERE workshop_items_fts MATCH ?{} AND {where_clause}",
            params.len()
        );
        let first_step = repo
            .with_read_snapshot(|conn| {
                Ok(conn.query_row(&sql, params_from_iter(&params), |row| {
                    row.get::<_, String>(3)
                })?)
            })
            .unwrap();

        assert!(
            first_step.contains(expected_index),
            "{file_type:?}: {first_step}"
        );
    }
}

#[test]
fn fast_browse_totals_stay_consistent_across_counts_deltas() {
    let make_record =
        |id: u64, file_type: WorkshopFileType, status: WorkshopItemStatus| WorkshopItemRecord {
            workshop_id: WorkshopId(id),
            file_type,
            status,
            title: format!("Item {id}"),
            description: None,
            creator_steam_id: None,
            creator_name: None,
            preview_url: None,
            previews: Vec::new(),
            file_url: None,
            file_size: None,
            time_created: Some(100),
            time_updated: Some(200),
            tags: Vec::new(),
            dependencies: Vec::new(),
            collection_children: Vec::new(),
            subscriptions: Some(10),
            favorites: None,
            source: MetadataSource::SteamKit,
            fetched_at: Utc::now(),
        };

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("catalog.db");
    let repo = ServerRepo::open(&db_path).unwrap();

    // Warm cached_counts on an empty DB so every subsequent mutation tests CountsDelta.
    assert_eq!(repo.stats().unwrap().total_items, 0);

    let public_item = make_record(1, WorkshopFileType::Item, WorkshopItemStatus::Active);
    let public_col = make_record(2, WorkshopFileType::Collection, WorkshopItemStatus::Active);
    let cache_only_item = make_record(3, WorkshopFileType::Item, WorkshopItemStatus::Active);
    let removed_item = make_record(4, WorkshopFileType::Item, WorkshopItemStatus::Removed);
    let unlisted_item = make_record(5, WorkshopFileType::Item, WorkshopItemStatus::Active);

    repo.apply_upstream_outcomes_with_policy(
        &[
            WorkshopFetchOutcome::Found {
                item: public_item.clone(),
            }
            .into(),
            WorkshopFetchOutcome::Found { item: public_col }.into(),
            WorkshopFetchOutcome::Found { item: removed_item }.into(),
            WorkshopObservation {
                outcome: WorkshopFetchOutcome::Found {
                    item: unlisted_item.clone(),
                },
                listed: false,
                consumer_appid: Some(550),
            },
        ],
        CatalogIndexPolicy::IndexInCatalog,
    )
    .unwrap();

    // Insert CacheOnly, then promote it to catalog_indexed = 1 via IndexInCatalog.
    repo.apply_upstream_outcomes_with_policy(
        &[WorkshopFetchOutcome::Found {
            item: cache_only_item.clone(),
        }
        .into()],
        CatalogIndexPolicy::CacheOnly,
    )
    .unwrap();
    repo.apply_upstream_outcomes_with_policy(
        &[WorkshopFetchOutcome::Found {
            item: WorkshopItemRecord {
                fetched_at: cache_only_item.fetched_at + TimeDelta::seconds(5),
                ..cache_only_item
            },
        }
        .into()],
        CatalogIndexPolicy::IndexInCatalog,
    )
    .unwrap();

    // Demote a public item via persist_confirmed_restrictions (`is_listed = 0`) and override another.
    repo.persist_confirmed_restrictions(&[WorkshopObservation {
        outcome: WorkshopFetchOutcome::Found {
            item: WorkshopItemRecord {
                fetched_at: public_item.fetched_at + TimeDelta::seconds(10),
                ..public_item
            },
        },
        listed: false,
        consumer_appid: Some(550),
    }])
    .unwrap();

    repo.apply_admin_override(
        WorkshopId(6),
        "admin",
        AdminItemOverrideRequest {
            status: WorkshopItemStatus::PrivateOrUnavailable,
            title: Some("Locked private".into()),
            description: None,
            file_url: None,
            preview_url: None,
            dependencies: None,
            reason: Some("hide".into()),
        },
    )
    .unwrap();

    assert!(repo.try_cached_stats().is_some());

    // Compare warm fast_browse_total results against a freshly opened repo (cold cache -> COUNT(*)).
    let cold = ServerRepo::open(&db_path).unwrap();
    for public_only in [true, false] {
        for file_type in [
            None,
            Some(WorkshopFileType::Item),
            Some(WorkshopFileType::Collection),
        ] {
            for status in [
                None,
                Some(WorkshopItemStatus::Active),
                Some(WorkshopItemStatus::Removed),
                Some(WorkshopItemStatus::PrivateOrUnavailable),
            ] {
                let query = SearchQuery {
                    file_type,
                    status,
                    page: 1,
                    page_size: 10,
                    ..SearchQuery::default()
                };
                let warm_res = repo.search(&query, public_only).unwrap();
                let cold_res = cold.search(&query, public_only).unwrap();
                assert_eq!(
                    warm_res.total, cold_res.total,
                    "mismatch for public_only={public_only} file_type={file_type:?} status={status:?}"
                );
            }
        }
    }
}
