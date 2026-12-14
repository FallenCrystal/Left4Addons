use super::{json_request, raw_request};
use axum::http::StatusCode;
use l4a_protocol::SearchResponse;
use l4a_server::upstream::{
    MockWorkshopUpstream, SteamSearchRequest, WorkshopObservation, WorkshopQueryPage,
    QUERY_TYPE_RANKED_BY_TREND,
};

pub async fn search_result_ids(app: &axum::Router, params: &str) -> (u64, Vec<u64>) {
    let (status, bytes) = json_request(
        app,
        "GET",
        &format!("/api/v1/items/search?{params}"),
        vec![],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{params}");
    let response: SearchResponse = serde_json::from_slice(&bytes).unwrap();
    let ids = response
        .items
        .iter()
        .map(|item| item.workshop_id.0)
        .collect();
    (response.total, ids)
}

pub async fn search_with_mode(
    app: &axum::Router,
    uri: &str,
    headers: Vec<(&str, &str)>,
) -> (StatusCode, Option<String>, SearchResponse) {
    let (status, resp_headers, bytes) = raw_request(app, "GET", uri, headers, None).await;
    let mode = resp_headers
        .get("x-l4a-search-mode")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let source = resp_headers
        .get("x-l4a-search-source")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    if let Some(ref m) = mode {
        let expected_source = if m == "steam" { "steam" } else { "catalog" };
        assert_eq!(
            source.as_deref(),
            Some(expected_source),
            "X-L4A-Search-Source mismatch for mode={m} uri={uri}"
        );
    }
    let body: SearchResponse = serde_json::from_slice(&bytes).unwrap();
    (status, mode, body)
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
