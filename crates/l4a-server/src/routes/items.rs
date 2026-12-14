use super::{err_resp, internal_err, AdminActor, ApiError, ApiResult, RouteState, WorkshopIdPath};
use crate::search_service::SearchServiceError;
use axum::{
    extract::{Query, Request, State},
    http::{
        header::{ACCEPT_LANGUAGE, VARY},
        HeaderMap, HeaderName, HeaderValue, Method, StatusCode,
    },
    middleware::Next,
    response::Response,
    Json,
};
use l4a_protocol::{
    AdminItemDetailResponse, AdminItemOverrideRequest, SearchQuery, SearchResponse, SearchSource,
    WorkshopFileType, WorkshopItemRecord, WorkshopItemStatus,
};
use serde::Deserialize;
use serde_json::Value;
use std::str::FromStr;

const MAX_SEARCH_QUERY_CHARS: usize = 512;
const MAX_SEARCH_TAG_CHARS: usize = 128;

fn parse_non_empty_query<'de, D, T>(
    deserializer: D,
    parse: impl FnOnce(&str) -> Result<T, String>,
) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let Some(raw) = Option::<String>::deserialize(deserializer)? else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    parse(trimmed).map(Some).map_err(serde::de::Error::custom)
}

fn empty_string_as_none<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    parse_non_empty_query(deserializer, |trimmed| {
        serde_json::from_value(Value::String(trimmed.to_string()))
            .or_else(|_| serde_json::from_str(trimmed))
            .map_err(|err| err.to_string())
    })
}

fn empty_string_as_none_from_str<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: FromStr,
    T::Err: std::fmt::Display,
{
    parse_non_empty_query(deserializer, |trimmed| {
        T::from_str(trimmed).map_err(|err| err.to_string())
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SearchParams {
    q: Option<String>,
    tag: Option<String>,
    #[serde(default, deserialize_with = "empty_string_as_none")]
    status: Option<WorkshopItemStatus>,
    sort: Option<String>,
    #[serde(default, deserialize_with = "empty_string_as_none")]
    page: Option<u32>,
    #[serde(default, deserialize_with = "empty_string_as_none")]
    page_size: Option<u32>,
    #[serde(alias = "language")]
    lang: Option<String>,
    #[serde(alias = "search_target", alias = "search_text_target")]
    search_target: Option<String>,
    #[serde(
        default,
        alias = "filetype",
        alias = "file_type",
        deserialize_with = "empty_string_as_none"
    )]
    file_type: Option<WorkshopFileType>,
    #[serde(
        default,
        alias = "source",
        alias = "search_source",
        deserialize_with = "empty_string_as_none_from_str"
    )]
    search_source: Option<SearchSource>,
}

impl From<SearchParams> for SearchQuery {
    fn from(params: SearchParams) -> Self {
        Self {
            query: params.q,
            tag: params.tag,
            status: params.status,
            sort: params.sort,
            page: params.page.unwrap_or(1),
            page_size: params.page_size.unwrap_or(30),
            language: params.lang,
            search_target: params.search_target,
            file_type: params.file_type,
            search_source: params.search_source,
        }
    }
}

fn validate_search_query(q: &SearchQuery) -> Result<(), ApiError> {
    if q.query
        .as_deref()
        .is_some_and(|s| s.trim().chars().count() > MAX_SEARCH_QUERY_CHARS)
    {
        return Err(err_resp(
            StatusCode::BAD_REQUEST,
            format!("搜索关键词长度不能超过 {MAX_SEARCH_QUERY_CHARS} 个字符"),
        ));
    }
    if q.tag
        .as_deref()
        .is_some_and(|s| s.trim().chars().count() > MAX_SEARCH_TAG_CHARS)
    {
        return Err(err_resp(
            StatusCode::BAD_REQUEST,
            format!("标签参数长度不能超过 {MAX_SEARCH_TAG_CHARS} 个字符"),
        ));
    }
    Ok(())
}

fn search_err(err: anyhow::Error) -> ApiError {
    if let Some(service_err) = err
        .chain()
        .find_map(|cause| cause.downcast_ref::<SearchServiceError>())
    {
        return match service_err {
            SearchServiceError::UnsupportedForSource(msg) => err_resp(StatusCode::BAD_REQUEST, msg),
            SearchServiceError::SteamUnavailable(msg) => {
                tracing::warn!(error = %msg, "Explicit Steam search failed");
                err_resp(StatusCode::SERVICE_UNAVAILABLE, msg)
            }
        };
    }
    if let Some(aborted) = err
        .chain()
        .find_map(|cause| cause.downcast_ref::<crate::db::QueryAbortedError>())
    {
        tracing::warn!(error = %aborted, "Search request aborted due to concurrency limit or timeout");
        return match aborted {
            crate::db::QueryAbortedError::Timeout => err_resp(
                StatusCode::SERVICE_UNAVAILABLE,
                "搜索耗时过长，请缩小关键词范围后重试",
            ),
            crate::db::QueryAbortedError::Busy => {
                err_resp(StatusCode::SERVICE_UNAVAILABLE, "搜索服务繁忙，请稍后重试")
            }
            crate::db::QueryAbortedError::Cancelled => {
                err_resp(StatusCode::SERVICE_UNAVAILABLE, "搜索请求已取消")
            }
        };
    }
    internal_err(err)
}

pub(super) async fn append_search_vary(request: Request, next: Next) -> Response {
    let should_vary = matches!(request.method(), &Method::GET | &Method::HEAD);
    let mut response = next.run(request).await;
    if !should_vary {
        return response;
    }
    let has_accept_lang = response
        .headers()
        .get_all(VARY)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(','))
        .any(|part| part.trim().eq_ignore_ascii_case("accept-language"));
    if !has_accept_lang {
        response
            .headers_mut()
            .append(VARY, HeaderValue::from_static("Accept-Language"));
    }
    response
}

pub(super) async fn search_items(
    State(state): State<RouteState>,
    headers: HeaderMap,
    Query(params): Query<SearchParams>,
) -> Result<(HeaderMap, Json<SearchResponse>), ApiError> {
    let q = SearchQuery::from(params);
    validate_search_query(&q)?;
    let accept_language = headers
        .get_all(ACCEPT_LANGUAGE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect::<Vec<_>>()
        .join(",");
    let output = state
        .server
        .search
        .search(&q, Some(&accept_language))
        .await
        .map_err(search_err)?;
    let mut resp_headers = HeaderMap::new();
    resp_headers.insert(
        HeaderName::from_static("x-l4a-search-mode"),
        HeaderValue::from_static(output.mode.as_header_value()),
    );
    resp_headers.insert(
        HeaderName::from_static("x-l4a-search-source"),
        HeaderValue::from_static(output.mode.effective_source().as_str()),
    );
    Ok((resp_headers, Json(output.response)))
}

pub(super) async fn admin_search_items(
    State(state): State<RouteState>,
    _actor: AdminActor,
    Query(params): Query<SearchParams>,
) -> ApiResult<SearchResponse> {
    let q = SearchQuery::from(params);
    validate_search_query(&q)?;
    let resp = state
        .server
        .search
        .search_admin(&q)
        .await
        .map_err(search_err)?;
    Ok(Json(resp))
}

pub(super) async fn admin_get_item_detail(
    State(state): State<RouteState>,
    _actor: AdminActor,
    WorkshopIdPath(wid): WorkshopIdPath,
) -> ApiResult<AdminItemDetailResponse> {
    let detail = state
        .db_admin_read(move |repo| repo.get_admin_item_detail(wid))
        .await?
        .ok_or_else(|| err_resp(StatusCode::NOT_FOUND, format!("缓存中不存在条目 {wid}")))?;
    Ok(Json(detail))
}

pub(super) async fn admin_refresh_item(
    State(state): State<RouteState>,
    _actor: AdminActor,
    WorkshopIdPath(wid): WorkshopIdPath,
) -> ApiResult<AdminItemDetailResponse> {
    let existing = state.db_admin_read(move |repo| repo.get_item(wid)).await?;
    if existing.as_ref().is_some_and(|e| e.is_admin_override) {
        return Err(err_resp(
            StatusCode::CONFLICT,
            "该条目处于管理员覆写锁定状态，请先解除覆写后再执行上游重刷",
        ));
    }

    state
        .server
        .sync
        .admin_refresh_cached(&[wid])
        .await
        .map_err(|e| err_resp(StatusCode::BAD_GATEWAY, e.to_string()))?;

    let detail = state
        .db_admin_read(move |repo| repo.get_admin_item_detail(wid))
        .await?
        .ok_or_else(|| {
            err_resp(
                StatusCode::NOT_FOUND,
                format!("上游与本地均不存在条目 {wid}"),
            )
        })?;
    Ok(Json(detail))
}

pub(super) async fn admin_override_item(
    State(state): State<RouteState>,
    AdminActor(actor): AdminActor,
    WorkshopIdPath(wid): WorkshopIdPath,
    Json(req): Json<AdminItemOverrideRequest>,
) -> ApiResult<WorkshopItemRecord> {
    let updated = state
        .db_write(move |repo| repo.apply_admin_override(wid, &actor, req))
        .await?;
    Ok(Json(updated))
}

pub(super) async fn admin_clear_item_override(
    State(state): State<RouteState>,
    AdminActor(actor): AdminActor,
    WorkshopIdPath(wid): WorkshopIdPath,
) -> ApiResult<AdminItemDetailResponse> {
    let existed = state
        .db_write(move |repo| repo.clear_admin_override(wid, &actor))
        .await?;
    if !existed {
        return Err(err_resp(StatusCode::NOT_FOUND, format!("未找到条目 {wid}")));
    }

    if state.server.config_store.get().sync.enable_read_through {
        let _ = state.server.sync.admin_refresh_cached(&[wid]).await;
    }

    let detail = state
        .db_admin_read(move |repo| repo.get_admin_item_detail(wid))
        .await?
        .ok_or_else(|| err_resp(StatusCode::NOT_FOUND, format!("未找到条目 {wid}")))?;
    Ok(Json(detail))
}
