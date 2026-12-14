use crate::db::repo::{
    is_remote_image_url, is_valid_local_cover_key, normalize_valid_remote_cover_url,
};
use crate::engine::L4aEngine;
use crate::error::CoreError;
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use data_url::DataUrl;
use l4a_logging::http::AuditedSend;
use l4a_protocol::FilterEvaluationTarget;
use std::time::Duration;

const MAX_INLINE_IMAGE_BYTES: usize = 16 * 1024 * 1024;

pub(crate) fn is_loopback_url(raw: &str) -> bool {
    url::Url::parse(raw).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https")
            && u.username().is_empty()
            && u.password().is_none()
            && u.host_str().is_some_and(|h| {
                h.eq_ignore_ascii_case("localhost") || matches!(h, "127.0.0.1" | "::1" | "[::1]")
            })
    })
}

#[derive(Debug, Clone)]
pub(super) enum ValidatedRemoteImage {
    SteamCdn(String),
    LoopbackTest(String),
    Mirrored(String),
}

pub(super) async fn resolve_target_images(
    engine: &L4aEngine,
    target: &FilterEvaluationTarget,
    max_images: usize,
) -> (Vec<(usize, String)>, bool) {
    if max_images == 0 || target.image_sources.is_empty() {
        return (Vec::new(), false);
    }

    let mut loaded = Vec::with_capacity(max_images.min(target.image_sources.len()));
    let mut had_load_error = false;
    for (slot_idx, raw_src) in target.image_sources.iter().enumerate() {
        if loaded.len() >= max_images {
            break;
        }
        let trimmed = raw_src.trim();
        if trimmed.is_empty() {
            continue;
        }
        match load_single_image(engine, trimmed).await {
            Ok(img) => loaded.push((slot_idx, img)),
            Err(err) => {
                had_load_error = true;
                tracing::debug!(
                    slot = slot_idx,
                    source = %trimmed,
                    error = %err,
                    "Skipping filter preview image that failed to load"
                );
            }
        }
    }
    (loaded, had_load_error)
}

fn has_ascii_prefix_ignore_case(s: &str, prefix: &[u8]) -> bool {
    s.as_bytes()
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

pub(crate) fn is_allowed_steam_cdn_image_url(parsed: &url::Url) -> bool {
    matches!(parsed.scheme(), "http" | "https")
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.port().is_none()
        && crate::mirror::is_steam_cdn_image_host(parsed)
}

pub(super) fn validate_remote_filter_image_url(
    engine: &L4aEngine,
    src: &str,
) -> Result<ValidatedRemoteImage, CoreError> {
    let normalized = normalize_valid_remote_cover_url(src)
        .ok_or_else(|| CoreError::InvalidInput("无效的远程预览图地址".into()))?;
    let mut parsed = url::Url::parse(&normalized)
        .map_err(|_| CoreError::InvalidInput("无效的远程预览图 URL".into()))?;

    if is_allowed_steam_cdn_image_url(&parsed) {
        if parsed.scheme() == "http" {
            let _ = parsed.set_scheme("https");
        }
        return Ok(ValidatedRemoteImage::SteamCdn(parsed.into()));
    }

    if engine.allow_loopback_image_urls_for_testing() && is_loopback_url(&normalized) {
        return Ok(ValidatedRemoteImage::LoopbackTest(normalized));
    }

    // An effective mirror rule changes the authority or supplies request headers.
    let https_only = engine.config().https_only;
    let resolved = engine
        .mirror_router()
        .resolve_with_https_only(&normalized, https_only);
    if resolved.matched_rule {
        engine
            .mirror_router()
            .validate_url_with_https_only(&normalized, https_only)
            .map_err(|e| CoreError::InvalidInput(e.to_string()))?;
        return Ok(ValidatedRemoteImage::Mirrored(normalized));
    }

    Err(CoreError::InvalidInput(
        "远程预览图地址不在受信任的 Steam 创意工坊 CDN 白名单内".into(),
    ))
}

pub(crate) fn validate_filter_image_redirect_hop(
    hop: &crate::mirror::RedirectHop<'_>,
) -> Result<(), CoreError> {
    if !hop.url.username().is_empty() || hop.url.password().is_some() {
        return Err(CoreError::InvalidInput(
            "预览图重定向地址不得包含内联凭据".into(),
        ));
    }
    // Same-origin hops inherit the effective mirror rule from their route.
    if hop.matched_mirror_rule {
        return Ok(());
    }
    // Unmirrored hops (same-origin or cross-origin) must stay strictly inside the trusted
    // public Steam CDN allowlist and use HTTPS (blocking private/loopback SSRF and HTTP downgrades).
    if is_allowed_steam_cdn_image_url(hop.url) && hop.resolved.url.starts_with("https://") {
        return Ok(());
    }
    Err(CoreError::InvalidInput(
        "预览图重定向地址不在受信任的 Steam 创意工坊 CDN 白名单内".into(),
    ))
}

async fn fetch_validated_remote_image(
    engine: &L4aEngine,
    remote: &ValidatedRemoteImage,
) -> Result<String, CoreError> {
    let (_mime, bytes) = match remote {
        ValidatedRemoteImage::LoopbackTest(url) => fetch_loopback_image(engine, url).await?,
        ValidatedRemoteImage::SteamCdn(url) | ValidatedRemoteImage::Mirrored(url) => {
            engine.fetch_filter_preview(url).await?
        }
    };
    Ok(STANDARD.encode(&bytes))
}

pub(crate) async fn load_single_image(engine: &L4aEngine, src: &str) -> Result<String, CoreError> {
    if is_valid_local_cover_key(src) {
        let bytes = engine.read_cached_image(src)?;
        let _mime = detect_image_mime(&bytes, Some(src))?;
        return Ok(STANDARD.encode(&bytes));
    }

    if has_ascii_prefix_ignore_case(src, b"data:") {
        let (_mime, bytes) = decode_data_image_url(src)?;
        return Ok(STANDARD.encode(&bytes));
    }

    if is_remote_image_url(src) {
        let remote = validate_remote_filter_image_url(engine, src)?;
        return fetch_validated_remote_image(engine, &remote).await;
    }

    Err(CoreError::InvalidInput("不受支持的图片来源格式".into()))
}

pub(crate) fn decode_data_image_url(src: &str) -> Result<(String, Vec<u8>), CoreError> {
    let parsed =
        DataUrl::process(src).map_err(|_| CoreError::InvalidInput("无效的 data URL".into()))?;
    let mime = parsed.mime_type();
    let valid_subtype = !mime.subtype.is_empty()
        && mime
            .subtype
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-'));
    let is_b64 = src.split_once(',').is_some_and(|(header, _)| {
        let trimmed = header.trim_end_matches([' ', '\t', '\n', '\r']);
        trimmed
            .rsplit_once(';')
            .is_some_and(|(_, last)| last.trim().eq_ignore_ascii_case("base64"))
    });
    if mime.type_ != "image" || !valid_subtype || !is_b64 {
        return Err(CoreError::InvalidInput(
            "data URL 必须是 base64 编码的图片".into(),
        ));
    }

    let mut bytes = Vec::new();
    parsed
        .decode(|chunk| {
            if bytes.len().saturating_add(chunk.len()) > MAX_INLINE_IMAGE_BYTES {
                return Err(());
            }
            bytes.extend_from_slice(chunk);
            Ok(())
        })
        .map_err(|err| match err {
            data_url::forgiving_base64::DecodeError::InvalidBase64(_) => {
                CoreError::InvalidInput("解析 data URL base64 失败".into())
            }
            data_url::forgiving_base64::DecodeError::WriteError(()) => {
                CoreError::InvalidInput("内联图片为空或超出大小限制".into())
            }
        })?;
    if bytes.is_empty() {
        return Err(CoreError::InvalidInput("内联图片为空或超出大小限制".into()));
    }
    let mime = detect_image_mime(&bytes, None)?;
    Ok((mime, bytes))
}

fn detect_image_mime(bytes: &[u8], filename_hint: Option<&str>) -> Result<String, CoreError> {
    if let Ok(fmt) = image::guess_format(bytes) {
        return Ok(fmt.to_mime_type().to_string());
    }
    if let Some(fmt) = filename_hint
        .and_then(|name| std::path::Path::new(name).extension())
        .and_then(image::ImageFormat::from_extension)
        .filter(|fmt| {
            matches!(
                fmt,
                image::ImageFormat::Jpeg | image::ImageFormat::Png | image::ImageFormat::WebP
            )
        })
    {
        return Ok(fmt.to_mime_type().to_string());
    }
    Err(CoreError::InvalidInput("无法识别图片文件格式".into()))
}

async fn fetch_loopback_image(
    engine: &L4aEngine,
    url: &str,
) -> Result<(String, Vec<u8>), CoreError> {
    let mut resp = engine
        .loopback_http_client()
        .get(url)
        .timeout(Duration::from_secs(15))
        .send_audited_quiet("filter.image.loopback")
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| CoreError::Network(e.to_string()))?;
    let mut bytes = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| CoreError::Network(e.to_string()))?
    {
        if bytes.len() + chunk.len() > MAX_INLINE_IMAGE_BYTES {
            return Err(CoreError::InvalidInput("预览图片体积过大".into()));
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        return Err(CoreError::InvalidInput("预览图片为空".into()));
    }
    let fmt = image::guess_format(&bytes)
        .map_err(|_| CoreError::InvalidInput("无法识别预览图格式".into()))?;
    Ok((fmt.to_mime_type().to_string(), bytes))
}
