pub mod catalog_backend;
pub mod steam_bridge;
pub mod steam_web_api;

pub use catalog_backend::CatalogBackendProvider;
pub use steam_bridge::SteamBridgeProvider;
pub use steam_web_api::SteamWebApiProvider;

use crate::mirror::{MirrorRouter, RedirectRequestOptions};
use crate::workshop::error::WorkshopError;
use l4a_logging::http;
use reqwest::{Method, RequestBuilder};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use std::time::Duration;

#[derive(Deserialize)]
#[serde(untagged)]
enum StrOrNum {
    U64(u64),
    I64(i64),
    Str(String),
    Other(serde::de::IgnoredAny),
}

pub(crate) fn u64_from_str_or_num<'de, D>(de: D) -> Result<Option<u64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(match Option::<StrOrNum>::deserialize(de)? {
        Some(StrOrNum::U64(n)) => Some(n),
        Some(StrOrNum::I64(n)) => u64::try_from(n).ok(),
        Some(StrOrNum::Str(s)) => s.parse().ok(),
        Some(StrOrNum::Other(_)) | None => None,
    })
}

pub(crate) fn i64_from_str_or_num<'de, D>(de: D) -> Result<Option<i64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(match Option::<StrOrNum>::deserialize(de)? {
        Some(StrOrNum::I64(n)) => Some(n),
        Some(StrOrNum::U64(n)) => i64::try_from(n).ok(),
        Some(StrOrNum::Str(s)) => s.parse().ok(),
        Some(StrOrNum::Other(_)) | None => None,
    })
}

pub(super) async fn send_json<T, F>(
    mirror: &MirrorRouter,
    method: Method,
    url: &str,
    timeout: Duration,
    op_name: &'static str,
    parse_json_error: bool,
    configure: F,
) -> Result<T, WorkshopError>
where
    T: DeserializeOwned,
    F: FnMut(RequestBuilder, usize, &Method) -> RequestBuilder,
{
    let resp = mirror
        .send_with_redirects(
            method,
            url,
            RedirectRequestOptions {
                timeout: Some(timeout),
                ..Default::default()
            },
            configure,
            |_| Ok::<(), WorkshopError>(()),
            |req, hop| http::send_redirect_hop(req, op_name, hop),
        )
        .await
        .map_err(|e| WorkshopError::Network(e.to_string()))?
        .response;

    let status = resp.status();
    if !status.is_success() {
        let raw_body = resp.text().await.unwrap_or_default();
        let body = if parse_json_error {
            serde_json::from_str::<serde_json::Value>(&raw_body)
                .ok()
                .and_then(|v| {
                    v.get("error")
                        .and_then(|e| e.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                })
                .unwrap_or(raw_body)
        } else {
            raw_body
        };
        return Err(WorkshopError::HttpStatus {
            status: status.as_u16(),
            body,
        });
    }

    resp.json::<T>()
        .await
        .map_err(|e| WorkshopError::Parse(e.to_string()))
}

pub(super) async fn send_post<T: DeserializeOwned>(
    mirror: &MirrorRouter,
    url: &str,
    timeout: Duration,
    op_name: &'static str,
    mut attach: impl FnMut(RequestBuilder) -> RequestBuilder,
) -> Result<T, WorkshopError> {
    send_json(
        mirror,
        Method::POST,
        url,
        timeout,
        op_name,
        false,
        |req, _, method| {
            if *method == Method::POST {
                attach(req)
            } else {
                req
            }
        },
    )
    .await
}
