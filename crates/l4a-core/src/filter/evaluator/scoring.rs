use super::images::resolve_target_images;
use super::EvaluationPolicy;
use crate::engine::L4aEngine;
use crate::error::CoreError;
use chrono::Utc;
use l4a_protocol::{
    AppConfig, ClientFilterConfig, FilterDecisionSource, FilterEvaluationTarget, FilterItemVerdict,
    FilterProbabilities, FilterScoreTarget, RawFilterPredictRequest,
};

fn clamp_finite(value: f32, min: f32, max: f32, default: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        default
    }
}

fn pick_sensitivity_pair(first: f32, second: f32, prefer_second_on_tie: bool) -> (bool, bool) {
    if first >= 0.15 || second >= 0.15 {
        (first >= 0.15, second >= 0.15)
    } else if (prefer_second_on_tie && second >= first) || (!prefer_second_on_tie && second > first)
    {
        (false, true)
    } else {
        (true, false)
    }
}

pub(super) async fn evaluate_single_target(
    engine: &L4aEngine,
    app_cfg: &AppConfig,
    target: &FilterEvaluationTarget,
    policy: &EvaluationPolicy,
) -> Result<FilterItemVerdict, CoreError> {
    policy.check_target(engine, target)?;
    let cfg = &app_cfg.filter;
    let (imgs, had_load_error) = resolve_target_images(engine, target, policy.max_images).await;
    let submitted_slot_indices: Vec<usize> = imgs.iter().map(|(idx, _)| *idx).collect();
    let images_b64: Vec<String> = imgs.into_iter().map(|(_, b64)| b64).collect();
    policy.check_target(engine, target)?;
    let mut probs = engine
        .local_filter()
        .predict_local(
            &target.title,
            target.description.as_deref(),
            &target.tags,
            &images_b64,
            cfg.auto_start_local_service,
        )
        .await?;

    let evaluated_score = probs.score_for(cfg.score_target);
    let direct_flag_score = match cfg.score_target {
        FilterScoreTarget::Overall => probs.fusion_score(),
        _ => evaluated_score,
    };
    let flag_threshold = clamp_finite(cfg.flag_threshold, 0.0, 1.0, 0.72);
    let (flagged, decision_source) =
        if cfg.enable_direct_flag && direct_flag_score >= flag_threshold {
            (true, FilterDecisionSource::ModelDirectFlag)
        } else {
            (false, FilterDecisionSource::ModelSafe)
        };

    // If the backend returned raw Left4Filters output without unimodal breakdown,
    // issue follow-up unimodal predict calls when flagged & subdivide_modalities is true.
    if flagged && cfg.subdivide_modalities {
        policy.check_target(engine, target)?;
        populate_missing_unimodal_scores(
            engine,
            cfg.auto_start_local_service,
            target,
            &images_b64,
            &mut probs,
        )
        .await;
    }

    let evaluated_image_indices = compute_evaluated_image_indices(&submitted_slot_indices, &probs);
    let (
        text_sensitive,
        title_sensitive,
        description_sensitive,
        image_sensitive,
        sensitive_image_indices,
    ) = compute_modality_subdivision(cfg, target, &evaluated_image_indices, &probs, flagged);

    Ok(FilterItemVerdict {
        target_key: target.target_key.clone(),
        revision_hint: target.revision_hint.clone(),
        flagged,
        decision_source,
        evaluated_score,
        probabilities: probs,
        text_sensitive,
        title_sensitive,
        description_sensitive,
        image_sensitive,
        evaluated_image_indices,
        sensitive_image_indices,
        complete: !had_load_error,
        evaluated_at: Utc::now(),
    })
}

fn compute_evaluated_image_indices(
    submitted_slot_indices: &[usize],
    probs: &FilterProbabilities,
) -> Vec<usize> {
    if submitted_slot_indices.is_empty() {
        Vec::new()
    } else if !probs.per_image_probs.is_empty() {
        let count = probs
            .per_image_probs
            .len()
            .min(submitted_slot_indices.len());
        submitted_slot_indices[..count].to_vec()
    } else if probs.text_prob.is_some() && probs.image_prob.is_none() {
        // Server-side image evaluation was disabled when unimodal text breakdown omits image scores.
        Vec::new()
    } else {
        submitted_slot_indices.to_vec()
    }
}

async fn predict_raw(
    engine: &L4aEngine,
    auto_start: bool,
    req: RawFilterPredictRequest,
) -> Result<FilterProbabilities, CoreError> {
    engine.local_filter().predict_raw(&req, auto_start).await
}

async fn populate_missing_unimodal_scores(
    engine: &L4aEngine,
    auto_start: bool,
    target: &FilterEvaluationTarget,
    images_b64: &[String],
    probs: &mut FilterProbabilities,
) {
    let has_title = !target.title.trim().is_empty() || !target.tags.is_empty();
    let has_desc = target
        .description
        .as_deref()
        .is_some_and(|d| !d.trim().is_empty());
    let has_text = has_title || has_desc;
    let has_any_text_prob =
        probs.text_prob.is_some() || probs.title_prob.is_some() || probs.description_prob.is_some();
    let has_any_img_prob = probs.image_prob.is_some() || !probs.per_image_probs.is_empty();

    let server_omitted_text = has_any_img_prob && !has_any_text_prob;
    let server_omitted_img = has_any_text_prob && !has_any_img_prob;
    let image_only_zero = !has_text
        && probs.prob == 0.0
        && probs.gore_prob == 0.0
        && probs.nsfw_prob == 0.0
        && !has_any_img_prob;

    if has_text && probs.text_prob.is_none() && !server_omitted_text {
        if let Ok(tp) = predict_raw(
            engine,
            auto_start,
            RawFilterPredictRequest {
                title: Some(target.title.clone()),
                description: target.description.clone(),
                tags: target.tags.clone(),
                ..Default::default()
            },
        )
        .await
        {
            probs.text_prob = Some(tp.prob);
            probs.text_gore_prob = Some(tp.gore_prob);
            probs.text_nsfw_prob = Some(tp.nsfw_prob);
        }

        if has_title && probs.title_prob.is_none() {
            probs.title_prob = if !has_desc {
                probs.text_prob
            } else {
                predict_raw(
                    engine,
                    auto_start,
                    RawFilterPredictRequest {
                        title: Some(target.title.clone()),
                        tags: target.tags.clone(),
                        ..Default::default()
                    },
                )
                .await
                .ok()
                .map(|r| r.prob)
            };
        }

        if has_desc && probs.description_prob.is_none() {
            probs.description_prob = if !has_title {
                probs.text_prob
            } else {
                predict_raw(
                    engine,
                    auto_start,
                    RawFilterPredictRequest {
                        description: target.description.clone(),
                        ..Default::default()
                    },
                )
                .await
                .ok()
                .map(|r| r.prob)
            };
        }
    }

    if !images_b64.is_empty()
        && (probs.image_prob.is_none() || probs.per_image_probs.is_empty())
        && !server_omitted_img
        && !image_only_zero
    {
        let mut per_img = Vec::with_capacity(images_b64.len());
        let (mut max_ov, mut max_gore, mut max_nsfw) = (0.0_f32, 0.0_f32, 0.0_f32);
        let mut corpse_indices = Vec::new();
        for (index, b64) in images_b64.iter().enumerate() {
            let Ok(ir) = predict_raw(
                engine,
                auto_start,
                RawFilterPredictRequest {
                    images_base64: vec![b64.clone()],
                    ..Default::default()
                },
            )
            .await
            else {
                return;
            };
            let score = ir.fusion_score();
            per_img.push(score);
            max_ov = max_ov.max(score);
            max_gore = max_gore.max(ir.gore_prob);
            max_nsfw = max_nsfw.max(ir.nsfw_prob);
            if ir.corpse_review_floor.is_some() {
                corpse_indices.push(index);
            }
        }
        if !per_img.is_empty() {
            if probs.image_prob.is_none() {
                probs.image_prob = Some(max_ov);
                probs.image_gore_prob = Some(max_gore);
                probs.image_nsfw_prob = Some(max_nsfw);
            }
            if probs.per_image_probs.is_empty() {
                probs.per_image_probs = per_img;
            }
            if probs.corpse_review_floor.is_some() && probs.corpse_image_indices.is_empty() {
                probs.corpse_image_indices = corpse_indices;
            }
        }
    }
}

pub fn compute_modality_subdivision(
    cfg: &ClientFilterConfig,
    target: &FilterEvaluationTarget,
    evaluated_slot_indices: &[usize],
    probs: &FilterProbabilities,
    flagged: bool,
) -> (bool, bool, bool, bool, Vec<usize>) {
    if !flagged {
        return (false, false, false, false, Vec::new());
    }

    let has_title =
        !target.title.trim().is_empty() || !target.tags.is_empty() || probs.title_prob.is_some();
    let has_desc = target
        .description
        .as_deref()
        .is_some_and(|d| !d.trim().is_empty())
        || probs.description_prob.is_some();
    let has_text = has_title || has_desc;
    let n_imgs = evaluated_slot_indices.len();
    let map_slot = |idx: usize| evaluated_slot_indices.get(idx).copied();

    if !cfg.subdivide_modalities {
        let text_sensitive = has_text || n_imgs == 0;
        let sensitive_image_indices = if !target.image_sources.is_empty() {
            (0..target.image_sources.len()).collect()
        } else {
            evaluated_slot_indices.to_vec()
        };
        return (
            text_sensitive,
            has_title || (!has_desc && text_sensitive),
            has_desc,
            n_imgs > 0 || !target.image_sources.is_empty(),
            sensitive_image_indices,
        );
    }

    let m_t = clamp_finite(cfg.modality_threshold, 0.05, 0.95, 0.30);
    let mut title_sensitive = has_title && probs.title_prob.is_some_and(|p| p >= m_t);
    let mut description_sensitive = has_desc && probs.description_prob.is_some_and(|p| p >= m_t);
    let mut text_sensitive = has_text
        && (probs.text_prob.is_some_and(|p| p >= m_t) || title_sensitive || description_sensitive);

    let scored_len = probs.per_image_probs.len().min(n_imgs);
    let mut sensitive_image_indices: Vec<usize> = probs.per_image_probs[..scored_len]
        .iter()
        .enumerate()
        .filter_map(|(idx, &p)| (p >= m_t).then(|| map_slot(idx)).flatten())
        .collect();
    if cfg.score_target == FilterScoreTarget::Overall {
        sensitive_image_indices.extend(
            probs
                .corpse_image_indices
                .iter()
                .filter_map(|&i| map_slot(i)),
        );
        sensitive_image_indices.sort_unstable();
        sensitive_image_indices.dedup();
    }

    let mut image_sensitive = n_imgs > 0
        && (probs.image_prob.is_some_and(|p| p >= m_t) || !sensitive_image_indices.is_empty());

    // Ensure a flagged item always identifies at least one sensitive modality.
    if !text_sensitive && !image_sensitive {
        let has_any_unimodal = probs.text_prob.is_some()
            || probs.image_prob.is_some()
            || !probs.per_image_probs.is_empty();
        if !has_any_unimodal {
            text_sensitive = has_text || n_imgs == 0;
            image_sensitive = n_imgs > 0;
        } else if has_text && n_imgs > 0 {
            let tp = probs
                .text_prob
                .or(probs.title_prob)
                .or(probs.description_prob)
                .unwrap_or(0.0);
            let ip = probs.image_prob.unwrap_or_else(|| {
                probs.per_image_probs[..scored_len]
                    .iter()
                    .copied()
                    .fold(0.0_f32, f32::max)
            });
            (text_sensitive, image_sensitive) = pick_sensitivity_pair(tp, ip, true);
        } else {
            text_sensitive = has_text || n_imgs == 0;
            image_sensitive = !has_text && n_imgs > 0;
        }
    }

    if text_sensitive && !title_sensitive && !description_sensitive {
        match (has_title, has_desc) {
            (true, true) => match (probs.title_prob, probs.description_prob) {
                (Some(tp), Some(dp)) => {
                    (title_sensitive, description_sensitive) = pick_sensitivity_pair(tp, dp, false);
                }
                (Some(_), None) => title_sensitive = true,
                (None, Some(_)) => description_sensitive = true,
                (None, None) => (title_sensitive, description_sensitive) = (true, true),
            },
            (false, true) => description_sensitive = true,
            _ => title_sensitive = true,
        }
    }

    if image_sensitive && sensitive_image_indices.is_empty() && n_imgs > 0 {
        if scored_len > 0 {
            let over_floor: Vec<usize> = probs.per_image_probs[..scored_len]
                .iter()
                .enumerate()
                .filter_map(|(i, &p)| (p >= 0.15).then(|| map_slot(i)).flatten())
                .collect();
            if !over_floor.is_empty() {
                sensitive_image_indices = over_floor;
            } else if let Some(orig) = probs.per_image_probs[..scored_len]
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .and_then(|(best_idx, _)| map_slot(best_idx))
            {
                sensitive_image_indices.push(orig);
            }
        } else {
            sensitive_image_indices = evaluated_slot_indices.to_vec();
        }
    }

    (
        text_sensitive,
        title_sensitive,
        description_sensitive,
        image_sensitive,
        sensitive_image_indices,
    )
}
