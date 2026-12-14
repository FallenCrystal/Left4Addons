mod common;

use common::{sample_item, spawn_test_server};
use l4a_core::mirror::MirrorRouter;
use l4a_core::workshop::{CatalogBackendProvider, WorkshopProvider};
use l4a_protocol::{MetadataSource, WorkshopFetchOutcome, WorkshopFileType, WorkshopId};
use l4a_server::{
    build_router,
    upstream::{
        MockWorkshopUpstream, SteamSearchRequest, SteamSearchTarget, WorkshopObservation,
        WorkshopQueryPage, MATCHING_FILE_TYPE_COLLECTIONS, QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
    },
    ServerState,
};
use std::sync::Arc;

#[tokio::test]
async fn collection_auto_hydration_and_catalog_backend_provider_roundtrip() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let mut col = sample_item(5000, "Friday Coop Collection", 3000, None);
    col.file_type = WorkshopFileType::Collection;
    col.collection_children = vec![WorkshopId(5001), WorkshopId(5002)];
    upstream.insert_item(col);
    upstream.insert_item(sample_item(
        5001,
        "Member Addon One",
        3001,
        Some("https://cdn.steamusercontent.com/ugc/5001.vpk"),
    ));
    upstream.insert_item(sample_item(
        5002,
        "Member Addon Two",
        3002,
        Some("https://cdn.steamusercontent.com/ugc/5002.vpk"),
    ));

    let state = ServerState::in_memory_with_upstream("admin-key-123", upstream).unwrap();
    let (base_url, _task) = spawn_test_server(build_router(state)).await;

    let provider = CatalogBackendProvider::new(base_url, Arc::new(MirrorRouter::empty()));

    // Fetching collection automatically read-through fetches both the collection and its child items
    let fetched_col = provider.fetch_collection(WorkshopId(5000)).await.unwrap();
    assert_eq!(fetched_col.title.as_deref(), Some("Friday Coop Collection"));
    assert_eq!(
        fetched_col.child_ids,
        vec![WorkshopId(5001), WorkshopId(5002)]
    );
    assert_eq!(fetched_col.items.len(), 2);
    assert!(fetched_col
        .items
        .iter()
        .all(|item| item.source == MetadataSource::CatalogServer));
    assert_eq!(
        fetched_col.items[0].file_url.as_deref(),
        Some("https://cdn.steamusercontent.com/ugc/5001.vpk")
    );

    // Fetching normal item via /collections/{id} returns 404
    assert!(provider.fetch_collection(WorkshopId(5001)).await.is_err());
}

#[tokio::test]
async fn catalog_backend_provider_search_forwards_language_target_file_type_and_source() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let mut col = sample_item(7701, "Coop Collection", 300, None);
    col.file_type = WorkshopFileType::Collection;
    col.collection_children = vec![WorkshopId(7702)];
    upstream.insert_search_page(
        SteamSearchRequest {
            query_type: QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            file_type: MATCHING_FILE_TYPE_COLLECTIONS,
            page: 1,
            num_per_page: 24,
            search_text: Some("Coop".into()),
            required_tags: vec!["Campaigns".into()],
            language: 6,
            days: None,
            search_text_target: Some(SteamSearchTarget::Title),
        },
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: col,
            })],
        },
    );

    let state = ServerState::in_memory_with_upstream("admin-key-123", upstream.clone()).unwrap();
    let mut local_col = sample_item(7799, "Local Coop Collection", 200, None);
    local_col.file_type = WorkshopFileType::Collection;
    local_col.tags = vec!["Campaigns".into()];
    state.repo.upsert_item(&local_col, false, true).unwrap();

    let (base_url, _task) = spawn_test_server(build_router(state)).await;

    let provider = CatalogBackendProvider::new(base_url, Arc::new(MirrorRouter::empty()));
    let resp = provider
        .search(&l4a_protocol::SearchQuery {
            query: Some("Coop".into()),
            tag: Some("Campaigns".into()),
            status: None,
            sort: None,
            page: 1,
            page_size: 24,
            language: Some("zh-CN".into()),
            search_target: Some("title".into()),
            file_type: Some(WorkshopFileType::Collection),
            search_source: Some(l4a_protocol::SearchSource::Steam),
        })
        .await
        .unwrap();

    assert_eq!(resp.total, 1);
    assert_eq!(resp.items[0].workshop_id, WorkshopId(7701));
    assert_eq!(resp.items[0].file_type, WorkshopFileType::Collection);
    let recorded = upstream.recorded_searches();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].language, 6);
    assert_eq!(recorded[0].file_type, MATCHING_FILE_TYPE_COLLECTIONS);
    assert_eq!(
        recorded[0].search_text_target,
        Some(SteamSearchTarget::Title)
    );

    // Explicit Catalog source returns local collection with zero extra Steam RPCs
    let cat_resp = provider
        .search(&l4a_protocol::SearchQuery {
            query: Some("Coop".into()),
            tag: Some("Campaigns".into()),
            status: None,
            sort: None,
            page: 1,
            page_size: 24,
            language: Some("zh-CN".into()),
            search_target: Some("title".into()),
            file_type: Some(WorkshopFileType::Collection),
            search_source: Some(l4a_protocol::SearchSource::Catalog),
        })
        .await
        .unwrap();
    assert_eq!(cat_resp.total, 1);
    assert_eq!(cat_resp.items[0].workshop_id, WorkshopId(7799));
    assert_eq!(upstream.recorded_searches().len(), 1);
}
