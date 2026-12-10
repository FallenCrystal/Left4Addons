use crate::mirror::ResolvedRequest;
use crate::workshop::error::WorkshopError;
use l4a_protocol::WorkshopId;
use reqwest::header::{CONTENT_RANGE, ETAG};
use reqwest::{Response, StatusCode, Url};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ResumeMetadata {
    pub(super) workshop_id: WorkshopId,
    pub(super) resolved_url: String,
    pub(super) resource_fingerprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) signed_resource_fingerprint: Option<String>,
    pub(super) dest_file_name: String,
    pub(super) total_size: Option<u64>,
    pub(super) etag: Option<String>,
}

impl ResumeMetadata {
    pub(super) fn matches_resource(
        &self,
        fingerprint: &str,
        signed_fingerprint: Option<&str>,
    ) -> bool {
        self.resource_fingerprint.as_deref() == Some(fingerprint)
            || (signed_fingerprint.is_some()
                && self.signed_resource_fingerprint.as_deref() == signed_fingerprint)
    }

    pub(super) fn strong_etag(&self) -> Option<&str> {
        self.etag.as_deref().filter(|etag| is_strong_etag(etag))
    }
}

pub(super) fn load_resume_state(
    meta_path: &Path,
    partial_path: &Path,
    workshop_id: WorkshopId,
    dest_name: &str,
    resolved: &ResolvedRequest,
) -> Option<(u64, ResumeMetadata)> {
    let stored_meta = fs::read(meta_path)
        .ok()
        .and_then(|raw| serde_json::from_slice::<ResumeMetadata>(&raw).ok())
        .filter(|meta| {
            meta.workshop_id == workshop_id
                && meta.dest_file_name == dest_name
                && meta.resource_fingerprint.is_some()
                && meta.strong_etag().is_some()
                && same_download_entry(&meta.resolved_url, resolved)
        })?;
    let offset = fs::metadata(partial_path).ok()?.len();
    (offset > 0).then_some((offset, stored_meta))
}

pub(super) fn response_lengths(
    response: &Response,
    offset: u64,
    previous_total: Option<u64>,
) -> Result<(Option<u64>, Option<u64>), WorkshopError> {
    if response.status() != StatusCode::PARTIAL_CONTENT {
        return Ok((response.content_length(), None));
    }
    let mut ranges = response.headers().get_all(CONTENT_RANGE).iter();
    let header = ranges
        .next()
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| WorkshopError::IntegrityMismatch("206 响应缺少 Content-Range 头".into()))?;
    if ranges.next().is_some() {
        return Err(WorkshopError::IntegrityMismatch(
            "206 响应包含多个 Content-Range 头".into(),
        ));
    }
    let (start, end_exclusive, total) = parse_content_range(header)
        .ok_or_else(|| WorkshopError::IntegrityMismatch(format!("无效 Content-Range: {header}")))?;
    if start != offset {
        return Err(WorkshopError::IntegrityMismatch(format!(
            "续传偏移不一致: 期望 {offset}, 实际 {start}"
        )));
    }
    if response
        .content_length()
        .is_some_and(|len| len != end_exclusive - start)
    {
        return Err(WorkshopError::IntegrityMismatch(
            "Content-Length 与 Content-Range 声明的长度不一致".into(),
        ));
    }
    if previous_total
        .zip(total)
        .is_some_and(|(old, new)| old != new)
    {
        return Err(WorkshopError::IntegrityMismatch(
            "远端总文件大小已变化".into(),
        ));
    }
    let total = total
        .or(previous_total)
        .ok_or_else(|| WorkshopError::IntegrityMismatch("206 响应缺少可校验的文件总长度".into()))?;
    if end_exclusive > total {
        return Err(WorkshopError::IntegrityMismatch(
            "Content-Range 超出文件总长度".into(),
        ));
    }
    Ok((Some(total), Some(end_exclusive)))
}

fn strip_fragment(url: &str) -> &str {
    url.split_once('#').map_or(url, |(url, _)| url)
}

fn allows_signature_rotation(resolved: &ResolvedRequest) -> bool {
    !resolved.matched_rule
        && !resolved.insecure_tls
        && resolved.original_host.is_none()
        && resolved.headers.is_empty()
}

fn same_download_entry(previous: &str, current: &ResolvedRequest) -> bool {
    strip_fragment(previous) == strip_fragment(&current.url)
        || (allows_signature_rotation(current)
            && url_without_signature_values(previous).is_some_and(|previous| {
                Some(previous) == url_without_signature_values(&current.url)
            }))
}

pub(super) fn resource_fingerprints(resolved: &ResolvedRequest) -> (String, Option<String>) {
    let url = strip_fragment(&resolved.url);
    let headers: BTreeMap<_, _> = resolved.headers.iter().collect();
    // The effective route may contain a signed URL or credentials in its headers.
    let hash_url = |url: &str| {
        let resource = serde_json::to_vec(&(url, &resolved.original_host, &headers))
            .expect("download resource is serializable");
        format!("{:x}", Sha256::digest(resource))
    };
    let signed = if !allows_signature_rotation(resolved) {
        None
    } else {
        url_without_signature_values(url)
            // Older sidecars used the same field for unrecognized signature schemes.
            .map(|normalized| format!("v2:{}", hash_url(&normalized)))
    };
    (hash_url(url), signed)
}

fn url_without_signature_values(url: &str) -> Option<String> {
    let url = strip_fragment(url);
    let (base, query) = url.split_once('?')?;
    if query.is_empty() || query.contains(';') {
        return None;
    }
    let parsed = Url::parse(base).ok()?;
    if parsed.scheme() != "https"
        || parsed.port().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    let host = parsed.host_str()?;
    let (algo_field, required_fields, optional_fields): (&str, &[&str], &[&str]) =
        if is_s3_endpoint(host)
            && single_query_value(query, "X-Amz-Algorithm") == Some("AWS4-HMAC-SHA256")
        {
            (
                "X-Amz-Algorithm",
                &["X-Amz-Signature", "X-Amz-Date", "X-Amz-Expires"],
                &[
                    "X-Amz-Credential",
                    "X-Amz-Security-Token",
                    "X-Amz-SignedHeaders",
                ],
            )
        } else if (host == "storage.googleapis.com" || host.ends_with(".storage.googleapis.com"))
            && matches!(
                single_query_value(query, "X-Goog-Algorithm"),
                Some("GOOG4-RSA-SHA256" | "GOOG4-HMAC-SHA256")
            )
        {
            (
                "X-Goog-Algorithm",
                &["X-Goog-Signature", "X-Goog-Date", "X-Goog-Expires"],
                &[
                    "X-Goog-Credential",
                    "X-Goog-Security-Token",
                    "X-Goog-SignedHeaders",
                ],
            )
        } else {
            return None;
        };
    if required_fields
        .iter()
        .any(|name| single_query_value(query, name).is_none())
        || optional_fields
            .iter()
            .any(|name| !optional_query_value_valid(query, name))
    {
        return None;
    }
    // These providers identify objects by host, path and any non-signing query parameters
    // (such as `versionId`, `generation`, `partNumber`, or `response-*` overrides).
    let non_signing: Vec<&str> = query
        .split('&')
        .filter(|pair| {
            let key = pair.split_once('=').map_or(*pair, |(key, _)| key);
            key != algo_field && !required_fields.contains(&key) && !optional_fields.contains(&key)
        })
        .collect();
    if non_signing.is_empty() {
        Some(parsed.as_str().to_owned())
    } else {
        Some(format!("{}?{}", parsed.as_str(), non_signing.join("&")))
    }
}

fn is_s3_endpoint(host: &str) -> bool {
    let Some(endpoint) = host.strip_suffix(".amazonaws.com") else {
        return false;
    };
    let mut labels = endpoint.rsplit('.');
    match (labels.next(), labels.next()) {
        (Some("s3"), _) => true,
        (Some(region), Some("s3")) => is_aws_region(region),
        (Some(region), Some("dualstack")) => is_aws_region(region) && labels.next() == Some("s3"),
        _ => false,
    }
}

fn is_aws_region(region: &str) -> bool {
    region.rsplit_once('-').is_some_and(|(prefix, index)| {
        prefix.contains('-')
            && !prefix.starts_with('-')
            && !prefix.ends_with('-')
            && !index.is_empty()
            && index.bytes().all(|byte| byte.is_ascii_digit())
    })
}

fn single_query_value<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    let mut matches = query
        .split('&')
        .filter_map(|pair| match pair.split_once('=') {
            Some((key, value)) if key == name => Some(Some(value)),
            None if pair == name => Some(None),
            _ => None,
        });
    let first = matches.next()??;
    (!first.is_empty() && matches.next().is_none()).then_some(first)
}

fn optional_query_value_valid(query: &str, name: &str) -> bool {
    let mut matches = query
        .split('&')
        .filter_map(|pair| match pair.split_once('=') {
            Some((key, value)) if key == name => Some(Some(value)),
            None if pair == name => Some(None),
            _ => None,
        });
    match matches.next() {
        None => true,
        Some(Some(value)) => !value.is_empty() && matches.next().is_none(),
        Some(None) => false,
    }
}

fn is_strong_etag(etag: &str) -> bool {
    etag.strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .is_some_and(|value| {
            value
                .bytes()
                .all(|byte| byte == b'!' || (b'#'..=b'~').contains(&byte))
        })
}

pub(super) fn response_strong_etag(response: &Response) -> Option<&str> {
    let mut values = response.headers().get_all(ETAG).iter();
    let etag = values.next()?.to_str().ok()?.trim();
    (values.next().is_none() && is_strong_etag(etag)).then_some(etag)
}

fn parse_content_range(header: &str) -> Option<(u64, u64, Option<u64>)> {
    let (unit, rest) = header.trim().split_once(' ')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (range_part, total_part) = rest.split_once('/')?;
    let (start_str, end_str) = range_part.split_once('-')?;
    let start = start_str.trim().parse::<u64>().ok()?;
    let end = end_str.trim().parse::<u64>().ok()?.checked_add(1)?;
    let total = if total_part.trim() == "*" {
        None
    } else {
        Some(total_part.trim().parse::<u64>().ok()?)
    };
    (start < end && total.is_none_or(|total| end <= total)).then_some((start, end, total))
}

pub(super) fn calc_percent(downloaded: u64, total_size: Option<u64>) -> u8 {
    total_size
        .filter(|t| *t > 0)
        .map(|t| (((downloaded as f64 / t as f64) * 100.0) as u8).min(99))
        .unwrap_or(0)
}

pub(super) fn is_retryable(err: &WorkshopError) -> bool {
    match err {
        WorkshopError::Network(_) | WorkshopError::IntegrityMismatch(_) => true,
        WorkshopError::HttpStatus { status, .. } => *status >= 500 || *status == 429,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_urls_preserve_provider_object_identity() {
        for (base, signing, version) in [
            (
                "https://bucket.s3.us-west-2.amazonaws.com/addon.vpk",
                "X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Date=old&X-Amz-Expires=60&X-Amz-Signature=old",
                "versionId",
            ),
            (
                "https://storage.googleapis.com/bucket/addon.vpk",
                "X-Goog-Algorithm=GOOG4-RSA-SHA256&X-Goog-Date=old&X-Goog-Expires=60&X-Goog-Signature=old",
                "generation",
            ),
        ] {
            let first = format!("{base}?{version}=1&{signing}");
            let rotated = first.replace("=old", "=new").replace("=60&", "=120&");
            let revised = rotated.replace(&format!("{version}=1"), &format!("{version}=2"));
            let original = url_without_signature_values(&first).unwrap();
            assert_eq!(url_without_signature_values(&rotated), Some(original.clone()));
            assert_ne!(url_without_signature_values(&revised), Some(original));
        }
    }

    #[test]
    fn normalization_requires_a_known_signing_format_and_endpoint() {
        for url in [
            "https://mirror.example.test/addon.vpk?version=1&signature=old&expires=100",
            "https://mirror.example.test/addon.vpk?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Signature=old&X-Amz-Date=old&X-Amz-Expires=60",
            "https://bucket.s3.us-west-2.amazonaws.com/addon.vpk?X-Amz-Signature=old",
            "https://bucket.s3.--2.amazonaws.com/addon.vpk?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Date=old&X-Amz-Expires=60&X-Amz-Signature=old",
            "https://bucket.s3.us-west-2.amazonaws.com/addon.vpk?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Date=old&X-Amz-Date&X-Amz-Expires=60&X-Amz-Signature=old",
            "https://bucket.s3.us-west-2.amazonaws.com/addon.vpk?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=&X-Amz-Date=old&X-Amz-Expires=60&X-Amz-Signature=old",
            "https://bucket.s3.us-west-2.amazonaws.com/addon.vpk?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=a&X-Amz-Credential=b&X-Amz-Date=old&X-Amz-Expires=60&X-Amz-Signature=old",
        ] {
            assert!(url_without_signature_values(url).is_none(), "expected None for {url}");
        }
    }

    #[test]
    fn signed_urls_resume_across_sts_credential_rollover_dualstack_and_reject_mirror_overrides() {
        let s3_day1 = "https://bucket.s3.dualstack.us-west-2.amazonaws.com/addon.vpk?versionId=7&X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=ASIAOLD%2F20261129%2Fus-west-2%2Fs3%2Faws4_request&X-Amz-Date=20261129T235900Z&X-Amz-Expires=300&X-Amz-SignedHeaders=host&X-Amz-Security-Token=tok-old&X-Amz-Signature=sig-old";
        let s3_day2 = "https://bucket.s3.dualstack.us-west-2.amazonaws.com/addon.vpk?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=ASIANEW%2F20261130%2Fus-west-2%2Fs3%2Faws4_request&X-Amz-Date=20261130T000100Z&X-Amz-Expires=600&X-Amz-Security-Token=tok-new&X-Amz-SignedHeaders=host&versionId=7&X-Amz-Signature=sig-new";
        let s3_new_ver = s3_day2.replace("versionId=7", "versionId=8");

        let gcs_day1 = "https://storage.googleapis.com/bucket/addon.vpk?generation=42&X-Goog-Algorithm=GOOG4-RSA-SHA256&X-Goog-Credential=svc%40proj.iam.gserviceaccount.com%2F20261129%2Fauto%2Fstorage%2Fgoog4_request&X-Goog-Date=20261129T235900Z&X-Goog-Expires=300&X-Goog-SignedHeaders=host&X-Goog-Signature=sig1";
        let gcs_day2 = "https://storage.googleapis.com/bucket/addon.vpk?X-Goog-Algorithm=GOOG4-RSA-SHA256&X-Goog-Credential=svc%40proj.iam.gserviceaccount.com%2F20261130%2Fauto%2Fstorage%2Fgoog4_request&X-Goog-Date=20261130T000200Z&X-Goog-Expires=600&X-Goog-SignedHeaders=host&X-Goog-Security-Token=sts2&generation=42&X-Goog-Signature=sig2";

        assert_eq!(
            url_without_signature_values(s3_day1),
            url_without_signature_values(s3_day2)
        );
        assert_ne!(
            url_without_signature_values(s3_day1),
            url_without_signature_values(&s3_new_ver)
        );
        assert_eq!(
            url_without_signature_values(gcs_day1),
            url_without_signature_values(gcs_day2)
        );

        let plain_req = |url: &str| ResolvedRequest {
            url: url.to_string(),
            original_host: None,
            headers: Default::default(),
            insecure_tls: false,
            matched_rule: false,
        };
        let fp1 = resource_fingerprints(&plain_req(s3_day1));
        let fp2 = resource_fingerprints(&plain_req(s3_day2));
        let dir = tempfile::tempdir().unwrap();
        let meta_path = dir.path().join("1.part.meta.json");
        let part_path = dir.path().join("1.vpk.part");
        let meta = ResumeMetadata {
            workshop_id: WorkshopId(1),
            resolved_url: s3_day1.to_string(),
            resource_fingerprint: Some(fp1.0),
            signed_resource_fingerprint: fp1.1,
            dest_file_name: "addon.vpk".into(),
            total_size: Some(6),
            etag: Some("\"etag-v1\"".into()),
        };
        fs::write(&meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();
        fs::write(&part_path, b"abc").unwrap();

        let loaded = load_resume_state(
            &meta_path,
            &part_path,
            WorkshopId(1),
            "addon.vpk",
            &plain_req(s3_day2),
        );
        assert!(loaded.is_some());
        assert!(meta.matches_resource(&fp2.0, fp2.1.as_deref()));

        // Mirror route overrides must not speculate a Range request on a rotated signature.
        let mut mirrored = plain_req(s3_day2);
        mirrored.original_host = Some("mirror.example.test".into());
        assert!(resource_fingerprints(&mirrored).1.is_none());
        assert!(load_resume_state(
            &meta_path,
            &part_path,
            WorkshopId(1),
            "addon.vpk",
            &mirrored,
        )
        .is_none());

        let mut rewritten = plain_req(s3_day2);
        rewritten.matched_rule = true;
        assert!(resource_fingerprints(&rewritten).1.is_none());
        assert!(load_resume_state(
            &meta_path,
            &part_path,
            WorkshopId(1),
            "addon.vpk",
            &rewritten,
        )
        .is_none());
    }
}
