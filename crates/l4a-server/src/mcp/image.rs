use l4a_logging::http::AuditedSend;
use l4a_protocol::WorkshopItemRecord;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use url::Url;

const MAX_REDIRECT_HOPS: usize = 3;
const IMAGE_FETCH_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_IMAGE_DIMENSION: u32 = 4_096;
const MAX_IMAGE_PIXELS: u64 = 16_777_216;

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
            let client = if is_loopback_url(&current) {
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

fn is_loopback_url(url: &Url) -> bool {
    url.scheme() == "http"
        && matches!(
            url.host_str()
                .map(|h| h.trim_end_matches('.').to_ascii_lowercase())
                .as_deref(),
            Some("127.0.0.1" | "localhost")
        )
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

    if allow_loopback
        && parsed.scheme() == "http"
        && matches!(host_lower.as_str(), "127.0.0.1" | "localhost")
    {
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

pub(crate) fn collect_item_preview_urls(
    record: &WorkshopItemRecord,
    max_images: usize,
    allow_loopback: bool,
) -> Vec<Url> {
    if max_images == 0 {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut urls = Vec::with_capacity(max_images);

    let candidates = record.preview_url.iter().map(String::as_str).chain(
        record
            .previews
            .iter()
            .filter(|p| p.preview_type == 0)
            .filter_map(|p| p.url.as_deref()),
    );

    for raw in candidates {
        if urls.len() >= max_images {
            break;
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(valid) = validate_allowed_image_url(trimmed, allow_loopback) {
            if seen.insert(valid.as_str().to_string()) {
                urls.push(valid);
            }
        }
    }
    urls
}

/// Validates PNG/GIF/JPEG/WebP headers and bounds without decoding pixel buffers.
pub(crate) fn preview_mime(bytes: &[u8]) -> Option<&'static str> {
    let (width, height, mime) = sniff_header(bytes)?;
    let pixels = u64::from(width) * u64::from(height);
    if width == 0
        || height == 0
        || width > MAX_IMAGE_DIMENSION
        || height > MAX_IMAGE_DIMENSION
        || pixels > MAX_IMAGE_PIXELS
    {
        return None;
    }
    Some(mime)
}

fn sniff_header(bytes: &[u8]) -> Option<(u32, u32, &'static str)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        if bytes.len() < 24 || &bytes[12..16] != b"IHDR" {
            return None;
        }
        let ihdr_len = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        if ihdr_len != 13 {
            return None;
        }
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return Some((w, h, "image/png"));
    }

    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        if bytes.len() < 10 {
            return None;
        }
        let w = u32::from(u16::from_le_bytes([bytes[6], bytes[7]]));
        let h = u32::from(u16::from_le_bytes([bytes[8], bytes[9]]));
        return Some((w, h, "image/gif"));
    }

    if let Some(mut headers) = bytes.strip_prefix(&[0xFF, 0xD8]) {
        while !headers.is_empty() {
            let after_ff = headers.strip_prefix(&[0xFF])?;
            let pos = after_ff.iter().position(|&b| b != 0xFF)?;
            let marker = after_ff[pos];
            if marker == 0 {
                return None;
            }
            headers = &after_ff[pos + 1..];
            match marker {
                0x01 | 0xD0..=0xD8 => continue,
                0xD9 | 0xDA => break,
                _ => {}
            }
            let len_bytes = headers.get(..2)?;
            let len = usize::from(u16::from_be_bytes([len_bytes[0], len_bytes[1]]));
            let (segment, rest) = headers.split_at_checked(len).filter(|_| len >= 2)?;
            headers = rest;
            let body = &segment[2..];
            if matches!(
                marker,
                0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
            ) {
                if body.len() < 6 {
                    return None;
                }
                let h = u32::from(u16::from_be_bytes([body[1], body[2]]));
                let w = u32::from(u16::from_be_bytes([body[3], body[4]]));
                return Some((w, h, "image/jpeg"));
            }
        }
        return None;
    }

    if bytes.len() >= 20 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        let chunk_type = &bytes[12..16];
        let chunk_size = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]) as usize;
        let header = &bytes[20..][..chunk_size.min(bytes.len() - 20)];
        let (w, h) = match chunk_type {
            b"VP8X" => {
                if header.len() < 10 {
                    return None;
                }
                (
                    u32::from_le_bytes([header[4], header[5], header[6], 0]) + 1,
                    u32::from_le_bytes([header[7], header[8], header[9], 0]) + 1,
                )
            }
            b"VP8 " => {
                if header.len() < 10
                    || (header[0] & 0x01) != 0
                    || header[3..6] != [0x9D, 0x01, 0x2A]
                {
                    return None;
                }
                (
                    u32::from(u16::from_le_bytes([header[6], header[7]]) & 0x3FFF),
                    u32::from(u16::from_le_bytes([header[8], header[9]]) & 0x3FFF),
                )
            }
            b"VP8L" => {
                if header.len() < 5 || header[0] != 0x2F {
                    return None;
                }
                let bits = u32::from_le_bytes([header[1], header[2], header[3], header[4]]);
                ((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1)
            }
            _ => return None,
        };
        return Some((w, h, "image/webp"));
    }

    None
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
        assert!(is_loopback_url(
            &Url::parse("http://localhost.:18080/a.jpg").unwrap()
        ));
    }

    #[test]
    fn preview_mime_enforces_header_and_dimension_bounds() {
        let mut png =
            b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x10\x00\x00\x00\x10".to_vec();
        assert_eq!(preview_mime(&png), Some("image/png"));

        // Oversized 8192x8192 PNG must be rejected without decoding.
        png[16..20].copy_from_slice(&8_192u32.to_be_bytes());
        png[20..24].copy_from_slice(&8_192u32.to_be_bytes());
        assert_eq!(preview_mime(&png), None);

        assert_eq!(preview_mime(b"not an image"), None);
    }
}
