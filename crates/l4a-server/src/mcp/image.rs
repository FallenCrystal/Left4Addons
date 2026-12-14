use image::{ImageDecoder, ImageFormat, ImageReader, Limits};
use l4a_logging::http::AuditedSend;
use l4a_protocol::WorkshopItemRecord;
use std::collections::HashSet;
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use url::Url;

const MAX_REDIRECT_HOPS: usize = 3;
const IMAGE_FETCH_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_IMAGE_DIMENSION: u32 = 4_096;
const MAX_IMAGE_PIXELS: u64 = 16_777_216;
const MAX_HEADER_ALLOC_BYTES: u64 = 16 * 1024 * 1024;

pub(crate) struct McpImageFetcher {
    image_client: reqwest::Client,
    loopback_image_client: reqwest::Client,
    allow_loopback_for_testing: AtomicBool,
}

impl McpImageFetcher {
    pub(crate) fn new() -> Self {
        let image_client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(IMAGE_FETCH_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("failed to build MCP image HTTP client");
        let loopback_image_client = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .timeout(IMAGE_FETCH_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("failed to build loopback MCP image HTTP client");
        Self {
            image_client,
            loopback_image_client,
            allow_loopback_for_testing: AtomicBool::new(false),
        }
    }

    pub(crate) fn set_allow_loopback_for_testing(&self, allow: bool) {
        self.allow_loopback_for_testing
            .store(allow, Ordering::Relaxed);
    }

    pub(crate) fn allow_loopback(&self) -> bool {
        self.allow_loopback_for_testing.load(Ordering::Relaxed)
    }

    pub(crate) async fn download_preview(
        &self,
        url: &Url,
        max_bytes: usize,
    ) -> Result<Vec<u8>, String> {
        let allow_loopback = self.allow_loopback();
        let initial = validate_allowed_image_url(url.as_str(), allow_loopback)?;
        tokio::time::timeout(
            IMAGE_FETCH_TIMEOUT,
            self.download_with_redirects(&initial, allow_loopback, max_bytes),
        )
        .await
        .map_err(|_| "读取预览图超时 (8s)".to_string())?
    }

    async fn download_with_redirects(
        &self,
        initial_url: &Url,
        allow_loopback: bool,
        max_bytes: usize,
    ) -> Result<Vec<u8>, String> {
        let mut current = initial_url.clone();
        for hop in 0..=MAX_REDIRECT_HOPS {
            let client = if super::config::is_loopback_host(&current) {
                &self.loopback_image_client
            } else {
                &self.image_client
            };

            let mut resp = client
                .get(current.clone())
                .send_audited_quiet("mcp.image.fetch")
                .await
                .map_err(|e| format!("拉取预览图失败 ({current}): {e}"))?;

            if resp.status().is_redirection() {
                if hop == MAX_REDIRECT_HOPS {
                    return Err("预览图重定向次数过多".to_string());
                }
                let loc = resp
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| "预览图重定向缺少 Location 头".to_string())?;
                let next = current
                    .join(loc)
                    .map_err(|_| "预览图重定向 URL 非法".to_string())?;
                current = validate_allowed_image_url(next.as_str(), allow_loopback)?;
                continue;
            }

            if !resp.status().is_success() {
                return Err(format!("拉取预览图返回 HTTP {}", resp.status()));
            }

            if let Some(len) = resp.content_length() {
                if len > max_bytes as u64 {
                    return Err("单张预览图大小超出限制".to_string());
                }
            }

            let mut buf = Vec::new();
            while let Some(chunk) = resp
                .chunk()
                .await
                .map_err(|e| format!("读取预览图响应体失败: {e}"))?
            {
                if buf.len().saturating_add(chunk.len()) > max_bytes {
                    return Err("单张预览图大小超出限制".to_string());
                }
                buf.extend_from_slice(&chunk);
            }

            if buf.is_empty() {
                return Err("预览图响应体为空".to_string());
            }
            return Ok(buf);
        }
        Err("预览图重定向次数过多".to_string())
    }
}

fn is_allowed_steam_image_host_and_path(host_lower: &str, path: &str) -> bool {
    if host_lower == "media.steampowered.com" {
        return true;
    }
    if let Some(sub) = host_lower.strip_suffix(".steamusercontent.com") {
        return !sub.is_empty() && !sub.starts_with('.') && !sub.ends_with('.');
    }
    if let Some(sub) = host_lower.strip_suffix(".steamstatic.com") {
        return !sub.is_empty() && !sub.starts_with('.') && !sub.ends_with('.');
    }
    if let Some(sub) = host_lower.strip_suffix(".akamaihd.net") {
        return !sub.contains('.')
            && (matches!(sub, "steamuserimages" | "steamcdn")
                || sub.starts_with("steamuserimages-")
                || sub.starts_with("steamcdn-"));
    }
    if let Some(sub) = host_lower.strip_suffix(".steampowered.com") {
        let is_cloud_host = sub == "cloud"
            || sub.starts_with("cloud-")
            || sub.strip_prefix("cloud").is_some_and(|digits| {
                !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
            });
        return !sub.contains('.') && is_cloud_host && path.starts_with("/ugc/");
    }
    false
}

pub(crate) fn validate_allowed_image_url(raw: &str, allow_loopback: bool) -> Result<Url, String> {
    let mut parsed = Url::parse(raw.trim()).map_err(|_| format!("非法的图片 URL: {raw}"))?;

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("图片 URL 不允许包含认证凭据".to_string());
    }

    let Some(host) = parsed.host_str() else {
        return Err("图片 URL 缺少主机名".to_string());
    };
    let host_lower = host.trim_end_matches('.').to_ascii_lowercase();

    if allow_loopback && super::config::is_loopback_host(&parsed) {
        return Ok(parsed);
    }

    if !matches!(parsed.scheme(), "https" | "http") {
        return Err("仅允许通过 HTTP/HTTPS 拉取受信任的 Steam CDN 预览图".to_string());
    }

    if parsed.port().is_some() {
        return Err("Steam CDN 预览图 URL 不允许指定非标准端口".to_string());
    }

    if !is_allowed_steam_image_host_and_path(&host_lower, parsed.path()) {
        return Err(format!(
            "图片链接不在受信任的 Steam CDN 白名单内: {host_lower}"
        ));
    }

    if parsed.scheme() == "http" {
        parsed
            .set_scheme("https")
            .map_err(|_| "无法将 Steam CDN 图片链接升级为 HTTPS".to_string())?;
    }

    Ok(parsed)
}

pub(crate) fn split_item_image_urls(
    record: &WorkshopItemRecord,
    gallery_limit: usize,
    allow_loopback: bool,
) -> (Option<Url>, Vec<Url>) {
    let mut seen = HashSet::new();
    let mut push_unique = |raw: &str| -> Option<Url> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let valid = validate_allowed_image_url(trimmed, allow_loopback).ok()?;
        seen.insert(valid.as_str().to_string()).then_some(valid)
    };

    let preview_url = record.preview_url.as_deref().and_then(&mut push_unique);
    let mut gallery_urls = Vec::new();
    if gallery_limit > 0 {
        for raw in record
            .previews
            .iter()
            .filter(|p| p.preview_type == 0)
            .filter_map(|p| p.url.as_deref())
        {
            if gallery_urls.len() >= gallery_limit {
                break;
            }
            if let Some(valid) = push_unique(raw) {
                gallery_urls.push(valid);
            }
        }
    }
    (preview_url, gallery_urls)
}

pub(crate) fn collect_item_preview_urls(
    record: &WorkshopItemRecord,
    max_images: usize,
    allow_loopback: bool,
) -> Vec<Url> {
    if max_images == 0 {
        return Vec::new();
    }
    let (preview, gallery) = split_item_image_urls(record, max_images, allow_loopback);
    preview
        .into_iter()
        .chain(gallery)
        .take(max_images)
        .collect()
}

/// Validates PNG/GIF/JPEG/WebP headers and bounds without decoding pixel buffers.
pub(crate) fn preview_mime(bytes: &[u8]) -> Option<&'static str> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let format = reader.format()?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Gif | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return None;
    }

    let mut limits = Limits::no_limits();
    limits.max_image_width = Some(MAX_IMAGE_DIMENSION);
    limits.max_image_height = Some(MAX_IMAGE_DIMENSION);
    limits.max_alloc = Some(MAX_HEADER_ALLOC_BYTES);
    reader.limits(limits);

    let decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    let pixels = u64::from(width) * u64::from(height);
    if width == 0 || height == 0 || pixels > MAX_IMAGE_PIXELS {
        return None;
    }
    Some(format.to_mime_type())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_cdn_allowlist_validates_hosts_paths_and_rejects_ssrf() {
        assert_eq!(
            validate_allowed_image_url("http://images.steamusercontent.com/ugc/1/cover.jpg", false)
                .unwrap()
                .scheme(),
            "https"
        );
        assert!(validate_allowed_image_url(
            "https://steamuserimages-a.akamaihd.net/ugc/123/img.png",
            false
        )
        .is_ok());
        assert!(validate_allowed_image_url(
            "https://cloud-4.steampowered.com/ugc/123/img.jpg",
            false
        )
        .is_ok());
        assert!(validate_allowed_image_url(
            "https://cloud2.steampowered.com/ugc/123/img.jpg",
            false
        )
        .is_ok());

        for rejected in [
            "http://127.0.0.1:8080/secret.png",
            "http://[::1]/secret.png",
            "https://user:pass@images.steamusercontent.com/ugc/1/a.jpg",
            "https://images.steamusercontent.com:8443/ugc/1/a.jpg",
            "https://cloud-4.steampowered.com/other/secret.jpg",
            "https://cloudfoo.steampowered.com/ugc/123/a.jpg",
            "https://steamcdnevil.akamaihd.net/ugc/123/a.jpg",
            "https://example.com/cover.jpg",
        ] {
            assert!(
                validate_allowed_image_url(rejected, false).is_err(),
                "expected rejection for {rejected}"
            );
        }

        assert!(validate_allowed_image_url("http://127.0.0.1:18080/a.jpg", true).is_ok());
        assert!(validate_allowed_image_url("http://[::1]:18080/a.jpg", true).is_ok());
        assert!(super::super::config::is_loopback_host(
            &Url::parse("http://localhost.:18080/a.jpg").unwrap()
        ));
    }

    fn png_crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    #[test]
    fn preview_mime_enforces_header_and_dimension_bounds() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(16, 16, image::Rgba([20, 140, 220, 255]))
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        assert_eq!(preview_mime(&png), Some("image/png"));

        // Oversized 8192x8192 PNG must be rejected without decoding.
        png[16..20].copy_from_slice(&8_192u32.to_be_bytes());
        png[20..24].copy_from_slice(&8_192u32.to_be_bytes());
        let crc = png_crc32(&png[12..29]);
        png[29..33].copy_from_slice(&crc.to_be_bytes());
        assert_eq!(preview_mime(&png), None);

        let mut jpeg = Vec::new();
        image::RgbImage::from_pixel(4, 4, image::Rgb([10, 20, 30]))
            .write_to(&mut Cursor::new(&mut jpeg), ImageFormat::Jpeg)
            .unwrap();
        assert_eq!(preview_mime(&jpeg), Some("image/jpeg"));

        let mut webp = Vec::new();
        image::RgbaImage::from_pixel(4, 4, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut Cursor::new(&mut webp), ImageFormat::WebP)
            .unwrap();
        assert_eq!(preview_mime(&webp), Some("image/webp"));

        // Truncated header and non-image payloads must be rejected.
        assert_eq!(
            preview_mime(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x10\x00\x00\x00\x10"),
            None
        );
        assert_eq!(preview_mime(b"not an image"), None);
    }

    #[test]
    fn preview_mime_comes_from_a_bounded_image_header() {
        let mut gif = Vec::new();
        image::RgbaImage::from_pixel(1, 1, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut Cursor::new(&mut gif), ImageFormat::Gif)
            .unwrap();
        assert_eq!(preview_mime(&gif), Some("image/gif"));
        gif[6..8].copy_from_slice(&5000u16.to_le_bytes());
        assert_eq!(preview_mime(&gif), None);
        assert_eq!(preview_mime(b"<html>Not an image</html>"), None);
    }
}
