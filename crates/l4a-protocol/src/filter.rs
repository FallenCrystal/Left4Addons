use crate::ids::{AddonId, WorkshopId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub const CATALOG_FILTER_MAX_BODY_BYTES: usize = 48 * 1024 * 1024;
pub const FILTER_REMOTE_VERDICT_MAX_AGE_SECS: i64 = 3_600;

// Stock Left4Filters 1.1 reports corpse scores and the routed overall score.
// Its default thresholds are needed when it supplies no separate routing metadata.
const STOCK_CORPSE_THRESHOLD: f32 = 0.3854;
const STOCK_CORPSE_PILE_THRESHOLD: f32 = 0.1985;
const STOCK_CORPSE_REVIEW_FLOOR: f32 = 0.20;

fn default_true() -> bool {
    true
}

fn default_max_images() -> u32 {
    2
}

fn default_flag_threshold() -> f32 {
    0.72
}

fn default_modality_threshold() -> f32 {
    0.30
}

/// Sensitivity probabilities in `[0, 1]` (with optional unimodal breakdown).
/// Returned by a local `Left4Filters` stdio worker or custom HTTP prediction endpoint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FilterProbabilities {
    pub prob: f32,
    #[serde(alias = "gore_prob", default)]
    pub gore_prob: f32,
    #[serde(alias = "nsfw_prob", default)]
    pub nsfw_prob: f32,
    #[serde(
        alias = "corpse_prob",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub corpse_prob: Option<f32>,
    #[serde(
        alias = "corpse_pile_prob",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub corpse_pile_prob: Option<f32>,
    #[serde(
        alias = "corpse_review_floor",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub corpse_review_floor: Option<f32>,
    #[serde(
        alias = "fusion_prob",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub fusion_prob: Option<f32>,
    #[serde(
        alias = "corpse_image_indices",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub corpse_image_indices: Vec<usize>,
    #[serde(alias = "text_prob", default, skip_serializing_if = "Option::is_none")]
    pub text_prob: Option<f32>,
    #[serde(
        alias = "text_gore_prob",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub text_gore_prob: Option<f32>,
    #[serde(
        alias = "text_nsfw_prob",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub text_nsfw_prob: Option<f32>,
    #[serde(alias = "title_prob", default, skip_serializing_if = "Option::is_none")]
    pub title_prob: Option<f32>,
    #[serde(
        alias = "description_prob",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub description_prob: Option<f32>,
    #[serde(alias = "image_prob", default, skip_serializing_if = "Option::is_none")]
    pub image_prob: Option<f32>,
    #[serde(
        alias = "image_gore_prob",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub image_gore_prob: Option<f32>,
    #[serde(
        alias = "image_nsfw_prob",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub image_nsfw_prob: Option<f32>,
    #[serde(
        alias = "per_image_probs",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub per_image_probs: Vec<f32>,
    #[serde(
        alias = "scoring_revision",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub scoring_revision: Option<String>,
}

impl FilterProbabilities {
    pub fn fusion_score(&self) -> f32 {
        self.fusion_prob.unwrap_or_else(|| {
            if self
                .corpse_review_floor
                .is_some_and(|floor| self.prob <= floor)
            {
                // A stock endpoint only reports the routed score. A score at the
                // floor provides no independent evidence for a direct flag.
                0.0
            } else {
                self.prob
            }
        })
    }

    pub fn set_fusion_score(&mut self, score: f32) {
        self.prob = self
            .corpse_review_floor
            .map_or(score, |floor| score.max(floor));
        self.fusion_prob = self
            .corpse_review_floor
            .filter(|&floor| score <= floor)
            .map(|_| score);
    }

    pub fn infer_stock_corpse_review(&mut self, image_count: usize) {
        let floor = STOCK_CORPSE_REVIEW_FLOOR;
        if image_count > 0
            && self.corpse_review_floor.is_none()
            && self.fusion_prob.is_none()
            && self.text_prob.is_none()
            && self.image_prob.is_none()
            && self.per_image_probs.is_empty()
            && self.prob >= floor
            && matches!((self.corpse_prob, self.corpse_pile_prob), (Some(corpse), Some(pile))
                if corpse >= STOCK_CORPSE_THRESHOLD || pile >= STOCK_CORPSE_PILE_THRESHOLD)
        {
            self.corpse_review_floor = Some(floor);
        }
        if image_count == 1
            && self.corpse_review_floor.is_some()
            && self.corpse_image_indices.is_empty()
        {
            self.corpse_image_indices.push(0);
        }
    }

    pub fn merge_corpse_scores(&mut self, part: &Self, image_offset: usize, image_count: usize) {
        fn max_optional(a: Option<f32>, b: Option<f32>) -> Option<f32> {
            match (a, b) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            }
        }

        self.corpse_prob = max_optional(self.corpse_prob, part.corpse_prob);
        self.corpse_pile_prob = max_optional(self.corpse_pile_prob, part.corpse_pile_prob);
        self.corpse_review_floor = max_optional(self.corpse_review_floor, part.corpse_review_floor);
        self.corpse_image_indices.extend(
            part.corpse_image_indices
                .iter()
                .filter(|&&index| index < image_count)
                .map(|index| image_offset + index),
        );
    }

    pub fn score_for(&self, target: FilterScoreTarget) -> f32 {
        match target {
            FilterScoreTarget::Overall => self.prob,
            FilterScoreTarget::Gore => self.gore_prob,
            FilterScoreTarget::Nsfw => self.nsfw_prob,
            FilterScoreTarget::MaxCategory => self.gore_prob.max(self.nsfw_prob),
        }
    }
}

/// Request contract for custom JSON prediction endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FilterPredictRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workshop_id: Option<WorkshopId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(
        alias = "image_base64",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub image_base64: Option<String>,
    #[serde(
        alias = "images_base64",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub images_base64: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub image_urls: Vec<String>,
}

/// Wire request DTO for raw `Left4Filters` endpoints (`deploy/server.py` & `deploy/jsonl_api.py`),
/// which expect `snake_case` image fields (`image_base64`, `images_base64`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub struct RawFilterPredictRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_base64: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images_base64: Vec<String>,
}

// ============================================================================
// Desktop Client Filter Configuration, Local Stdio Worker & Exclusions
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ClientFilterSourceMode {
    #[default]
    #[serde(alias = "catalog")]
    Local,
    CustomEndpoint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FilterScoreTarget {
    #[default]
    Overall,
    Gore,
    Nsfw,
    MaxCategory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FlaggedItemAction {
    MarkOnly,
    HideImage,
    #[default]
    BlurCard,
    HideCard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FilterFailureDisplay {
    #[default]
    Notice,
    AsFlagged,
}

/// Progressive display levels for Library Exclusions (`排除项展示页面等级`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExclusionDisplayLevel {
    Normal,
    #[default]
    LazyLoad,
    BlurImage,
    HideImage,
    HideText,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientFilterConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub mode: ClientFilterSourceMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_endpoint_url: Option<String>,
    #[serde(default = "default_true")]
    pub apply_to_workshop: bool,
    #[serde(default = "default_true")]
    pub apply_to_library: bool,

    // Local stdio command settings (Left4Filters `l4filter.py --stdio` / `jsonl_api.py`)
    #[serde(default)]
    pub local_command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_working_dir: Option<String>,
    #[serde(default = "default_true")]
    pub auto_start_local_service: bool,
    #[serde(default = "default_max_images")]
    pub max_images: u32,

    // Threshold routing
    #[serde(default)]
    pub score_target: FilterScoreTarget,
    #[serde(default = "default_true")]
    pub enable_direct_flag: bool,
    #[serde(default = "default_flag_threshold")]
    pub flag_threshold: f32,

    // Flagged UI actions & unimodal subdivision
    #[serde(default)]
    pub flagged_action: FlaggedItemAction,
    #[serde(default)]
    pub failure_display: FilterFailureDisplay,
    #[serde(default = "default_true")]
    pub subdivide_modalities: bool,
    #[serde(default = "default_modality_threshold")]
    pub modality_threshold: f32,
}

impl Default for ClientFilterConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: ClientFilterSourceMode::Local,
            custom_endpoint_url: None,
            apply_to_workshop: true,
            apply_to_library: true,
            local_command: String::new(),
            local_working_dir: None,
            auto_start_local_service: true,
            max_images: default_max_images(),
            score_target: FilterScoreTarget::Overall,
            enable_direct_flag: true,
            flag_threshold: default_flag_threshold(),
            flagged_action: FlaggedItemAction::BlurCard,
            failure_display: FilterFailureDisplay::default(),
            subdivide_modalities: true,
            modality_threshold: default_modality_threshold(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterCacheClearResult {
    pub count: u64,
    pub cache_generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LocalFilterServiceState {
    #[default]
    Stopped,
    Starting,
    Running,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LocalFilterStatus {
    pub configured: bool,
    pub service_state: LocalFilterServiceState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running_pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vision_provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage_message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_generation: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterExclusionRecord {
    pub addon_id: AddonId,
    pub display_level: ExclusionDisplayLevel,
    pub bind_fingerprint: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_fingerprint: Option<String>,
    pub fingerprint_valid: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertFilterExclusionRequest {
    pub addon_id: AddonId,
    pub display_level: ExclusionDisplayLevel,
    /// An omitted value preserves the existing binding on a display-only edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind_fingerprint: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterDecisionSource {
    ModelSafe,
    ModelDirectFlag,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterEvaluationTarget {
    /// Stable client-side target identifier (`addon:<AddonId>` or `ws:<WorkshopId>`).
    pub target_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addon_id: Option<AddonId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workshop_id: Option<WorkshopId>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Ordered image sources: remote URLs (`https://...`), local cache keys (`addon_cover_...`), or data URLs.
    #[serde(default)]
    pub image_sources: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision_hint: Option<String>,
    #[serde(default)]
    pub bypass_cache: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterItemVerdict {
    pub target_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision_hint: Option<String>,
    pub flagged: bool,
    pub decision_source: FilterDecisionSource,
    pub evaluated_score: f32,
    pub probabilities: FilterProbabilities,
    pub text_sensitive: bool,
    pub title_sensitive: bool,
    pub description_sensitive: bool,
    pub image_sensitive: bool,
    /// Original slot indices in `FilterEvaluationTarget.image_sources` that were actually evaluated.
    #[serde(default)]
    pub evaluated_image_indices: Vec<usize>,
    /// Original slot indices in `FilterEvaluationTarget.image_sources` marked sensitive.
    #[serde(default)]
    pub sensitive_image_indices: Vec<usize>,
    /// Whether all selected media were scored and the verdict can be reused.
    #[serde(default = "default_true")]
    pub complete: bool,
    pub evaluated_at: DateTime<Utc>,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "status",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum FilterTargetOutcome {
    Completed {
        verdict: FilterItemVerdict,
        complete: bool,
    },
    Failed {
        error: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterEvaluationItemResult {
    pub target_key: String,
    #[serde(flatten)]
    pub outcome: FilterTargetOutcome,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterEvaluationBatchResponse {
    pub policy_signature: String,
    #[serde(default)]
    pub cache_generation: u64,
    pub items: Vec<FilterEvaluationItemResult>,
}

impl ClientFilterConfig {
    /// Canonical deterministic policy identifier shared across native engine, IPC events, and UI.
    pub fn canonical_policy_signature(&self, https_only: bool) -> String {
        let max_images = self.max_images.clamp(1, 8);
        let mode_part = match self.mode {
            ClientFilterSourceMode::Local => format!(
                "local:cmd={}:cwd={}:max={}",
                fnv1a_hex(self.local_command.trim().as_bytes()),
                fnv1a_hex(
                    self.local_working_dir
                        .as_deref()
                        .unwrap_or("")
                        .trim()
                        .as_bytes()
                ),
                max_images
            ),
            ClientFilterSourceMode::CustomEndpoint => format!(
                "custom:url={}:https={}:max={}",
                self.custom_endpoint_url
                    .as_deref()
                    .unwrap_or("")
                    .trim()
                    .trim_end_matches('/'),
                https_only,
                max_images
            ),
        };
        let raw = format!(
            "v6|{mode_part}|st={:?}|df={}:{:.4}|sub={}:{:.4}",
            self.score_target,
            self.enable_direct_flag,
            self.flag_threshold,
            self.subdivide_modalities,
            self.modality_threshold
        );
        format!("pol_{}", fnv1a_hex(raw.as_bytes()))
    }
}

pub fn fnv1a_hex(bytes: &[u8]) -> String {
    let mut h1: u64 = 0xcbf29ce484222325;
    let mut h2: u64 = 0x84222325cbf29ce4;
    for (idx, &b) in bytes.iter().enumerate() {
        h1 ^= u64::from(b);
        h1 = h1.wrapping_mul(0x100000001b3);
        h2 ^= u64::from(b.rotate_left((idx % 7) as u32));
        h2 = h2.wrapping_mul(0x100000001b3);
    }
    format!("{h1:016x}{h2:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_corpse_floor_is_inferred_without_raising_fusion_score() {
        let mut raw: FilterProbabilities = serde_json::from_value(serde_json::json!({
            "prob": 0.20,
            "gore_prob": 0.01,
            "nsfw_prob": 0.02,
            "corpse_prob": 0.35,
            "corpse_pile_prob": 0.21
        }))
        .unwrap();
        raw.infer_stock_corpse_review(1);
        assert_eq!(raw.corpse_review_floor, Some(0.20));
        assert_eq!(raw.fusion_score(), 0.0);
        assert_eq!(raw.corpse_image_indices, vec![0]);
    }

    #[test]
    fn raw_filter_predict_request_serializes_snake_case_image_fields() {
        let req = RawFilterPredictRequest {
            title: Some("Addon".into()),
            description: None,
            tags: vec!["UI".into()],
            image_base64: Some("AAA=".into()),
            images_base64: vec!["BBB=".into()],
        };
        let encoded = serde_json::to_value(&req).unwrap();
        assert_eq!(encoded["image_base64"], "AAA=");
        assert_eq!(encoded["images_base64"], serde_json::json!(["BBB="]));
        assert!(encoded.get("imageBase64").is_none());
        assert!(encoded.get("imagesBase64").is_none());
    }

    #[test]
    fn legacy_catalog_filter_mode_deserializes_to_local() {
        let parsed: ClientFilterSourceMode = serde_json::from_str("\"catalog\"").unwrap();
        assert_eq!(parsed, ClientFilterSourceMode::Local);
    }

    #[test]
    fn failure_display_defaults_to_notice_and_does_not_change_the_policy() {
        let mut cfg: ClientFilterConfig = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(cfg.failure_display, FilterFailureDisplay::Notice);
        let signature = cfg.canonical_policy_signature(true);

        cfg.failure_display = FilterFailureDisplay::AsFlagged;
        assert_eq!(cfg.canonical_policy_signature(true), signature);
        assert_eq!(
            serde_json::to_value(&cfg).unwrap()["failureDisplay"],
            "as_flagged"
        );
    }

    #[test]
    fn canonical_policy_signature_tracks_local_command_cwd_and_max_images() {
        let base = ClientFilterConfig {
            enabled: true,
            mode: ClientFilterSourceMode::Local,
            local_command: "python deploy/l4filter.py --stdio".into(),
            local_working_dir: Some("/opt/l4f".into()),
            max_images: 2,
            ..Default::default()
        };
        let diff_cmd = ClientFilterConfig {
            local_command: "python deploy/l4filter.py --stdio --vision-provider cuda".into(),
            ..base.clone()
        };
        let diff_cwd = ClientFilterConfig {
            local_working_dir: Some("/opt/l4f-v2".into()),
            ..base.clone()
        };
        let diff_max = ClientFilterConfig {
            max_images: 4,
            ..base.clone()
        };

        assert_ne!(
            base.canonical_policy_signature(true),
            diff_cmd.canonical_policy_signature(true)
        );
        assert_ne!(
            base.canonical_policy_signature(true),
            diff_cwd.canonical_policy_signature(true)
        );
        assert_ne!(
            base.canonical_policy_signature(true),
            diff_max.canonical_policy_signature(true)
        );

        let golden = ClientFilterConfig {
            enabled: true,
            mode: ClientFilterSourceMode::Local,
            local_command: r#""C:\工具\Left4Filters\python.exe" "C:\数据\l4filter.py" --stdio"#
                .into(),
            local_working_dir: Some(r"C:\工具\Left4Filters\deploy".into()),
            max_images: 4,
            score_target: FilterScoreTarget::MaxCategory,
            enable_direct_flag: true,
            flag_threshold: 0.65,
            subdivide_modalities: true,
            modality_threshold: 0.45,
            ..Default::default()
        };
        assert_eq!(
            golden.canonical_policy_signature(true),
            "pol_45337b612a6f65a08ca286c5c447ea32"
        );
    }
}
