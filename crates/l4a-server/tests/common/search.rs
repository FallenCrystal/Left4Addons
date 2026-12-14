use super::{get_json, raw_request};
use axum::http::StatusCode;
use l4a_protocol::SearchResponse;
use l4a_server::upstream::{
    MockWorkshopUpstream, SteamSearchRequest, WorkshopObservation, WorkshopQueryPage,
    MATCHING_FILE_TYPE_ITEMS, QUERY_TYPE_RANKED_BY_TEXT_SEARCH, QUERY_TYPE_RANKED_BY_TREND,
};

pub fn ids_of(resp: &SearchResponse) -> Vec<u64> {
    resp.items.iter().map(|i| i.workshop_id.0).collect()
}

fn search_uri(params: &str) -> String {
    if params.is_empty() {
        "/api/v1/items/search".to_string()
    } else {
        format!("/api/v1/items/search?{params}")
    }
}

pub async fn search_result_ids(app: &axum::Router, params: &str) -> (u64, Vec<u64>) {
    let resp: SearchResponse = get_json(app, &search_uri(params)).await;
    (resp.total, ids_of(&resp))
}

pub async fn assert_cat(app: &axum::Router, params: &str, ids: &[u64]) {
    assert_eq!(
        search_result_ids(app, params).await,
        (ids.len() as u64, ids.to_vec()),
        "{params}"
    );
}

pub async fn search_with_mode(
    app: &axum::Router,
    uri: &str,
    headers: Vec<(&str, &str)>,
) -> (StatusCode, Option<String>, SearchResponse) {
    let (status, resp_headers, bytes) = raw_request(app, "GET", uri, headers, None).await;
    let hdr = |k| {
        resp_headers
            .get(k)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let (mode, source) = (hdr("x-l4a-search-mode"), hdr("x-l4a-search-source"));
    if let Some(ref m) = mode {
        let expected_source = if m == "steam" { "steam" } else { "catalog" };
        assert_eq!(
            source.as_deref(),
            Some(expected_source),
            "source mismatch for mode={m} uri={uri}"
        );
    }
    (status, mode, serde_json::from_slice(&bytes).unwrap())
}

pub async fn search_mode(
    app: &axum::Router,
    params: &str,
) -> (StatusCode, Option<String>, SearchResponse) {
    search_with_mode(app, &search_uri(params), vec![]).await
}

pub async fn assert_q(
    app: &axum::Router,
    params: &str,
    expected_mode: &str,
    expected_total: u64,
    expected_ids: &[u64],
) -> SearchResponse {
    let (status, mode, resp) = search_mode(app, params).await;
    assert_eq!(status, StatusCode::OK, "{params}");
    assert_eq!(mode.as_deref(), Some(expected_mode), "{params}");
    assert_eq!(resp.total, expected_total, "{params}");
    assert_eq!(ids_of(&resp), expected_ids, "{params}");
    resp
}

pub fn steam_req(
    query_type: u32,
    file_type: u32,
    page: u32,
    num_per_page: u32,
    search_text: Option<&str>,
    tag: Option<&str>,
    language: i32,
) -> SteamSearchRequest {
    SteamSearchRequest {
        query_type,
        file_type,
        page,
        num_per_page,
        search_text: search_text.map(str::to_string),
        required_tags: tag.map(|t| vec![t.to_string()]).unwrap_or_default(),
        language,
        days: (query_type == QUERY_TYPE_RANKED_BY_TREND).then_some(7),
        search_text_target: None,
    }
}

pub fn text_req(q: &str, language: i32) -> SteamSearchRequest {
    steam_req(
        QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
        MATCHING_FILE_TYPE_ITEMS,
        1,
        30,
        Some(q),
        None,
        language,
    )
}

pub fn insert_page(
    upstream: &MockWorkshopUpstream,
    req: SteamSearchRequest,
    total: u64,
    next_cursor: Option<&str>,
    outcomes: Vec<WorkshopObservation>,
) {
    upstream.insert_search_page(
        req,
        WorkshopQueryPage {
            total,
            next_cursor: next_cursor.map(str::to_owned),
            outcomes,
        },
    );
}

pub fn insert_text_page(
    upstream: &MockWorkshopUpstream,
    q: &str,
    language: i32,
    outcomes: Vec<WorkshopObservation>,
) {
    let total = outcomes.len() as u64;
    insert_page(upstream, text_req(q, language), total, None, outcomes);
}

pub fn insert_query_items(
    upstream: &MockWorkshopUpstream,
    query_type: u32,
    cursor: &str,
    next_cursor: Option<&str>,
    total: u64,
    outcomes: Vec<WorkshopObservation>,
) {
    upstream.insert_query_page(
        query_type,
        MATCHING_FILE_TYPE_ITEMS,
        cursor,
        WorkshopQueryPage {
            total,
            next_cursor: next_cursor.map(str::to_owned),
            outcomes,
        },
    );
}

pub fn insert_steam_search_results(
    upstream: &MockWorkshopUpstream,
    request: SteamSearchRequest,
    outcomes: &[WorkshopObservation],
) {
    for size in [request.num_per_page, 100] {
        for (index, page) in outcomes.chunks(size as usize).enumerate() {
            upstream.insert_search_page(
                SteamSearchRequest {
                    page: index as u32 + 1,
                    num_per_page: size,
                    ..request.clone()
                },
                WorkshopQueryPage {
                    total: outcomes.len() as u64,
                    next_cursor: None,
                    outcomes: page.to_vec(),
                },
            );
        }
    }
}
