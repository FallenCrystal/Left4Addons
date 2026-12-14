use super::images::validate_remote_filter_image_url;
use super::*;
use crate::engine::L4aEngine;
use crate::error::CoreError;
use l4a_protocol::{AppConfig, ClientFilterConfig, FilterEvaluationTarget, FilterProbabilities};

#[test]
fn steam_cdn_allowlist_accepts_trusted_hosts_and_rejects_ssrf_targets() {
    for valid in [
        "https://images.steamusercontent.com/ugc/123/abc/",
        "http://steamuserimages-a.akamaihd.net/ugc/123/abc.jpg",
        "https://steamcdn-a.akamaihd.net/steamcommunity/public/images/items/550/a.jpg",
        "https://cdn.cloudflare.steamstatic.com/steam/apps/550/header.jpg",
        "https://media.steampowered.com/steamcommunity/public/images/avatars/aa/bb.jpg",
        "http://cloud-3.steampowered.com/ugc/999/preview.jpg",
        "http://cloud.steampowered.com/ugc/999/preview.jpg",
    ] {
        let parsed = url::Url::parse(valid).unwrap();
        assert!(
            is_allowed_steam_cdn_image_url(&parsed),
            "expected {valid} to be allowed"
        );
    }

    for rejected in [
        "https://steamusercontent.com/ugc/123/a.jpg",
        "https://steamstatic.com/steam/apps/550/header.jpg",
        "https://evil-steamusercontent.com/ugc/123/a.jpg",
        "https://evil.example.com/a.jpg",
        "http://127.0.0.1:8080/a.jpg",
        "http://169.254.169.254/latest/meta-data/",
        "http://192.168.1.1/a.jpg",
        "https://10.0.0.1/a.jpg",
        "http://cloud.steampowered.com/non-ugc/preview.jpg",
        "https://images.steamusercontent.com:8443/ugc/123/a.jpg",
        "https://user:pass@images.steamusercontent.com/ugc/123/a.jpg",
    ] {
        let parsed = url::Url::parse(rejected).unwrap();
        assert!(
            !is_allowed_steam_cdn_image_url(&parsed),
            "expected {rejected} to be rejected"
        );
    }
}

#[test]
fn preview_validation_requires_an_effective_mirror_rule() {
    use crate::mirror::{MirrorRouter, RedirectHop};
    use crate::steam::MockSteamBridge;
    use crate::workshop::{SourceRoutingPolicy, WorkshopResolver};
    use std::sync::Arc;

    let mirror = Arc::new(MirrorRouter::from_rules(vec![serde_json::from_value(
        serde_json::json!({
            "rules": "assets.example.test",
            "target": "assets.example.test",
        }),
    )
    .unwrap()]));
    let dir = tempfile::tempdir().unwrap();
    let engine = L4aEngine::with_dependencies(
        crate::AppPaths::from_runtime_dir(dir.path()),
        Arc::new(crate::db::LocalDb::open_in_memory().unwrap()),
        AppConfig::default(),
        Arc::clone(&mirror),
        Arc::new(MockSteamBridge::new(false)),
        Arc::new(WorkshopResolver::new(
            vec![],
            SourceRoutingPolicy::default(),
        )),
        Arc::new(crate::NullEventSink),
    )
    .unwrap();

    let url = url::Url::parse("https://assets.example.test/cover.jpg").unwrap();
    assert!(matches!(
        validate_remote_filter_image_url(&engine, url.as_str()),
        Err(CoreError::InvalidInput(_))
    ));
    let resolved = mirror.resolve(url.as_str());
    let hop = RedirectHop {
        hop: 1,
        url: &url,
        same_origin: false,
        matched_mirror_rule: resolved.matched_rule,
        resolved: &resolved,
    };
    assert!(matches!(
        validate_filter_image_redirect_hop(&hop),
        Err(CoreError::InvalidInput(_))
    ));
}

#[test]
fn malformed_multibyte_utf8_data_urls_rejected_without_panicking() {
    for malformed in [
        "",
        "中文",
        "中",
        "data:中文;base64,AAA",
        "data:中;base64,AAA",
        "data:a中文",
        "data:image/中文;base64,AAA",
        "DATA:中文;base64,AAA=",
        "data:image/png;中文,AAA=",
    ] {
        assert!(
            decode_data_image_url(malformed).is_err(),
            "expected {malformed:?} to return Err without panicking"
        );
    }
}

#[test]
fn compute_content_signature_skips_empty_image_sources_before_max_images() {
    let base = FilterEvaluationTarget {
        target_key: "ws:1".into(),
        addon_id: None,
        workshop_id: None,
        title: "Sample".into(),
        description: None,
        tags: vec![],
        image_sources: vec!["".into(), "  https://example.com/a.jpg  ".into()],
        revision_hint: None,
        bypass_cache: false,
    };
    let mut changed = base.clone();
    changed.image_sources = vec!["".into(), "https://example.com/b.jpg".into()];

    assert_ne!(
        compute_content_signature(&base, 1),
        compute_content_signature(&changed, 1),
        "empty image_sources must be skipped before taking max_images"
    );

    let mut normalized = base.clone();
    normalized.image_sources[1] = "https://example.com/a.jpg".into();
    assert_eq!(
        compute_content_signature(&base, 1),
        compute_content_signature(&normalized, 1)
    );
    normalized.image_sources.swap(0, 1);
    assert_ne!(
        compute_content_signature(&base, 1),
        compute_content_signature(&normalized, 1),
        "cached verdicts use the original image slot indices"
    );
}

#[test]
fn modality_subdivision_honors_backfilled_description() {
    let cfg = ClientFilterConfig {
        subdivide_modalities: true,
        modality_threshold: 0.30,
        ..Default::default()
    };

    let target_no_local_desc = FilterEvaluationTarget {
        target_key: "addon:ws:100".into(),
        addon_id: Some(l4a_protocol::AddonId("ws:100".into())),
        workshop_id: Some(l4a_protocol::WorkshopId(100)),
        title: "Benign Local Title".into(),
        description: None,
        tags: vec![],
        image_sources: vec![],
        revision_hint: None,
        bypass_cache: false,
    };
    let probs_backfilled_desc = FilterProbabilities {
        prob: 0.91,
        gore_prob: 0.02,
        nsfw_prob: 0.91,
        text_prob: Some(0.91),
        title_prob: Some(0.03),
        description_prob: Some(0.91),
        ..Default::default()
    };
    let (text_s, title_s, desc_s, img_s, _) = compute_modality_subdivision(
        &cfg,
        &target_no_local_desc,
        &[],
        &probs_backfilled_desc,
        true,
    );
    assert!(text_s);
    assert!(!title_s);
    assert!(
        desc_s,
        "backfilled description_prob >= m_t must set description_sensitive"
    );
    assert!(!img_s);
}
