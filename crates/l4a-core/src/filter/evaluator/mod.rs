mod images;
mod scoring;
mod signatures;
#[cfg(test)]
mod tests;

pub(crate) use images::validate_filter_image_redirect_hop;
#[cfg(test)]
pub(crate) use images::{
    decode_data_image_url, is_allowed_steam_cdn_image_url, is_loopback_url, load_single_image,
};
pub use scoring::compute_modality_subdivision;
pub use signatures::{
    build_addon_filter_target, build_addon_revision_hint, collect_addon_image_sources,
    compute_addon_state_sig, compute_content_signature,
};

use crate::engine::{FilterCacheState, L4aEngine};
use crate::error::CoreError;
use futures_util::stream::{self, StreamExt};
use l4a_protocol::{
    AddonId, AppConfig, ClientFilterConfig, CoreEvent, FilterEvaluationBatchResponse,
    FilterEvaluationItemResult, FilterEvaluationTarget, FilterItemVerdict, FilterTargetOutcome,
};
use scoring::evaluate_single_target;
use signatures::target_is_stale_for_addon;
use std::collections::{HashMap, HashSet};
use std::sync::MutexGuard;

const EVAL_CONCURRENCY: usize = 4;
const POLICY_CHANGED: &str = "过滤评估策略已更新，请重试";

struct DeduplicatedMiss {
    indices: Vec<usize>,
    target: FilterEvaluationTarget,
    content_sig: String,
    expected_addon_sig: Option<String>,
    has_local_addon: bool,
    persist_cache: bool,
}

pub(super) struct EvaluationPolicy {
    pub(super) signature: String,
    pub(super) cache_generation: u64,
    pub(super) max_images: usize,
    pub(super) automatic: bool,
}

fn is_automatic_target_enabled(cfg: &ClientFilterConfig, target: &FilterEvaluationTarget) -> bool {
    cfg.enabled
        && (!target.target_key.starts_with("addon:") || cfg.apply_to_library)
        && (!target.target_key.starts_with("ws:") || cfg.apply_to_workshop)
}

impl EvaluationPolicy {
    fn lock_current<'a>(
        &self,
        engine: &'a L4aEngine,
    ) -> Result<(MutexGuard<'a, FilterCacheState>, AppConfig), CoreError> {
        let cache = engine.filter_cache.lock().unwrap();
        let live = engine.config();
        if cache.generation != self.cache_generation
            || self.signature != engine.current_filter_policy_signature(&live)
        {
            return Err(CoreError::InvalidInput(POLICY_CHANGED.into()));
        }
        Ok((cache, live))
    }

    pub(super) fn check_target(
        &self,
        engine: &L4aEngine,
        target: &FilterEvaluationTarget,
    ) -> Result<(), CoreError> {
        let (_cache, live) = self.lock_current(engine)?;
        if self.automatic && !is_automatic_target_enabled(&live.filter, target) {
            return Err(CoreError::InvalidInput("该范围的自动内容过滤已停用".into()));
        }
        Ok(())
    }

    fn still_valid_for_target(
        &self,
        engine: &L4aEngine,
        live: &AppConfig,
        target: &FilterEvaluationTarget,
        has_local_addon: bool,
        expected_addon_sig: Option<&str>,
    ) -> bool {
        (!self.automatic || is_automatic_target_enabled(&live.filter, target))
            && local_addon_still_matches(engine, target, has_local_addon, expected_addon_sig)
    }

    fn emit_verdicts(&self, engine: &L4aEngine, verdicts: Vec<FilterItemVerdict>) {
        if !verdicts.is_empty() {
            engine.emit_event(CoreEvent::FilterVerdictsUpdated {
                verdicts,
                policy_signature: Some(self.signature.clone()),
                cache_generation: self.cache_generation,
            });
        }
    }
}

pub async fn evaluate_targets(
    engine: &L4aEngine,
    targets: Vec<FilterEvaluationTarget>,
    automatic: bool,
) -> Result<FilterEvaluationBatchResponse, CoreError> {
    let (generation, app_cfg) = {
        let cache = engine.filter_cache.lock().unwrap();
        (cache.generation, engine.config())
    };

    let policy = EvaluationPolicy {
        signature: app_cfg.filter.canonical_policy_signature(),
        cache_generation: generation,
        max_images: app_cfg.filter.max_images.clamp(1, 8) as usize,
        automatic,
    };
    let items = evaluate_on_policy(engine, &app_cfg, &targets, &policy).await?;
    let cache = engine.filter_cache.lock().unwrap();
    let live = engine.config();
    let current_policy = engine.current_filter_policy_signature(&live);

    if cache.generation == generation && current_policy == policy.signature {
        return Ok(FilterEvaluationBatchResponse {
            policy_signature: policy.signature,
            cache_generation: generation,
            items,
        });
    }

    Ok(FilterEvaluationBatchResponse {
        policy_signature: policy.signature,
        cache_generation: generation,
        items: targets
            .into_iter()
            .map(|target| FilterEvaluationItemResult {
                target_key: target.target_key,
                outcome: FilterTargetOutcome::Failed {
                    error: POLICY_CHANGED.into(),
                },
            })
            .collect(),
    })
}

async fn evaluate_on_policy(
    engine: &L4aEngine,
    app_cfg: &AppConfig,
    targets: &[FilterEvaluationTarget],
    policy: &EvaluationPolicy,
) -> Result<Vec<FilterEvaluationItemResult>, CoreError> {
    let cfg = &app_cfg.filter;
    let batch_started = std::time::Instant::now();

    let mut addons = HashMap::new();
    for id in targets.iter().filter_map(target_addon_id) {
        if let std::collections::hash_map::Entry::Vacant(entry) = addons.entry(id) {
            let addon = engine.db().get_addon(entry.key())?;
            entry.insert(addon);
        }
    }

    let mut target_keys: Vec<String> = Vec::with_capacity(targets.len());
    let mut ordered_outcomes: Vec<Option<FilterTargetOutcome>> = vec![None; targets.len()];
    let mut cached_hits: Vec<CachedHit<'_>> = Vec::new();
    let mut miss_groups: Vec<DeduplicatedMiss> = Vec::new();
    let mut miss_index_by_key: HashMap<(String, String), usize> = HashMap::new();

    for (idx, target) in targets.iter().cloned().enumerate() {
        target_keys.push(target.target_key.clone());

        if target.target_key.trim().is_empty() {
            let err = CoreError::InvalidInput("targetKey 不能为空".into());
            tracing::warn!(index = idx, error = %err, "Filter target is missing a valid targetKey");
            ordered_outcomes[idx] = Some(FilterTargetOutcome::Failed {
                error: err.to_string(),
            });
            continue;
        }

        if let Err(err) = policy.check_target(engine, &target) {
            ordered_outcomes[idx] = Some(FilterTargetOutcome::Failed {
                error: err.to_string(),
            });
            continue;
        }
        let matched_addon = target_addon_id(&target).and_then(|id| addons.get(&id)?.as_ref());
        let has_local_addon = matched_addon.is_some();
        let expected_addon_sig = matched_addon.and_then(|addon| {
            (!target_is_stale_for_addon(&target, addon)).then(|| compute_addon_state_sig(addon))
        });
        let stale_addon_target = has_local_addon && expected_addon_sig.is_none();

        let content_sig = compute_content_signature(&target, policy.max_images);
        if !target.bypass_cache && !stale_addon_target {
            if let Some(mut cached) = engine.db().get_cached_filter_verdict(
                &target.target_key,
                &content_sig,
                &policy.signature,
                expected_addon_sig.as_deref(),
                None,
            )? {
                cached.complete = true;
                cached_hits.push(CachedHit {
                    target: &targets[idx],
                    has_local_addon,
                    expected_addon_sig,
                    verdict: cached.clone(),
                });
                ordered_outcomes[idx] = Some(FilterTargetOutcome::Completed {
                    verdict: cached,
                    complete: true,
                });
                continue;
            }
        }

        let persist_this = !target.bypass_cache && !stale_addon_target;
        let dedup_key = (target.target_key.clone(), content_sig.clone());
        if let Some(&existing_group_idx) = miss_index_by_key.get(&dedup_key) {
            miss_groups[existing_group_idx].indices.push(idx);
            miss_groups[existing_group_idx].persist_cache |= persist_this;
        } else {
            let group_idx = miss_groups.len();
            miss_index_by_key.insert(dedup_key, group_idx);
            miss_groups.push(DeduplicatedMiss {
                indices: vec![idx],
                target,
                content_sig,
                expected_addon_sig,
                has_local_addon,
                persist_cache: persist_this,
            });
        }
    }

    let cache_hit_count = cached_hits.len();
    let miss_count = miss_groups.len();
    for hit in &cached_hits {
        tracing::debug!(
            target_key = %hit.target.target_key,
            flagged = hit.verdict.flagged,
            source = ?hit.verdict.decision_source,
            score = hit.verdict.evaluated_score,
            "Filter verdict cache hit"
        );
    }

    // Emit cache hits immediately so already-known cards render without waiting for uncached misses.
    emit_cached_verdicts_if_still_valid(engine, policy, cached_hits);

    if !miss_groups.is_empty() {
        let prestart_err = if !engine.local_filter().is_running()
            && cfg.auto_start_local_service
            && engine.local_filter().is_configured()
        {
            engine.local_filter().ensure_started().await.err()
        } else {
            None
        };

        if let Some(err) = prestart_err {
            tracing::warn!(error = %err, "Failed to pre-start local filter service");
            let err_msg = err.to_string();
            for group in miss_groups {
                for idx in group.indices {
                    ordered_outcomes[idx] = Some(FilterTargetOutcome::Failed {
                        error: err_msg.clone(),
                    });
                }
            }
        } else {
            let computed = run_deduplicated_misses(engine, app_cfg, miss_groups, policy).await;
            for (indices, outcome) in computed {
                for idx in indices {
                    ordered_outcomes[idx] = Some(outcome.clone());
                }
            }
        }
    }

    let (mut flagged, mut safe, mut failed) = (0usize, 0usize, 0usize);
    for outcome in &ordered_outcomes {
        match outcome {
            Some(FilterTargetOutcome::Completed { verdict, .. }) if verdict.flagged => flagged += 1,
            Some(FilterTargetOutcome::Completed { .. }) => safe += 1,
            _ => failed += 1,
        }
    }
    tracing::info!(
        automatic = policy.automatic,
        targets = targets.len(),
        cache_hits = cache_hit_count,
        evaluated = miss_count,
        flagged,
        safe,
        failed,
        elapsed_ms = batch_started.elapsed().as_millis() as u64,
        "Content filter batch completed"
    );

    Ok(target_keys
        .into_iter()
        .zip(ordered_outcomes)
        .map(|(target_key, outcome)| FilterEvaluationItemResult {
            target_key,
            outcome: outcome.unwrap_or_else(|| FilterTargetOutcome::Failed {
                error: "过滤评估未返回结果".into(),
            }),
        })
        .collect())
}

fn target_addon_id(target: &FilterEvaluationTarget) -> Option<AddonId> {
    target
        .target_key
        .strip_prefix("addon:")
        .filter(|id| !id.is_empty())
        .map(|id| AddonId(id.to_string()))
}

async fn run_deduplicated_misses(
    engine: &L4aEngine,
    app_cfg: &AppConfig,
    miss_groups: Vec<DeduplicatedMiss>,
    policy: &EvaluationPolicy,
) -> Vec<(Vec<usize>, FilterTargetOutcome)> {
    let mut pending = stream::iter(miss_groups)
        .map(|group| async move {
            let result = {
                let permit_res = engine.filter_eval_semaphore.acquire().await;
                let Ok(_permit) = permit_res else {
                    return (
                        group.indices,
                        FilterTargetOutcome::Failed {
                            error: "过滤评估并发信号量已关闭".into(),
                        },
                    );
                };
                let started = std::time::Instant::now();
                let result = evaluate_single_target(engine, app_cfg, &group.target, policy).await;
                (result, started.elapsed().as_millis() as u64)
            };
            let (result, elapsed_ms) = result;

            match result {
                Ok(verdict) => {
                    tracing::info!(
                        target_key = %group.target.target_key,
                        title = %l4a_logging::redact::truncate(&group.target.title, 80),
                        flagged = verdict.flagged,
                        source = ?verdict.decision_source,
                        score = verdict.evaluated_score,
                        complete = verdict.complete,
                        evaluated_images = verdict.evaluated_image_indices.len(),
                        sensitive_images = verdict.sensitive_image_indices.len(),
                        elapsed_ms,
                        "Content filter evaluation completed"
                    );
                    if verdict.complete {
                        persist_and_emit_verdict_if_still_valid(engine, policy, &group, &verdict);
                    }

                    (
                        group.indices,
                        FilterTargetOutcome::Completed {
                            complete: verdict.complete,
                            verdict,
                        },
                    )
                }
                Err(err) => {
                    tracing::warn!(
                        target_key = %group.target.target_key,
                        elapsed_ms,
                        error = %err,
                        "Content filter evaluation failed for item"
                    );
                    (
                        group.indices,
                        FilterTargetOutcome::Failed {
                            error: err.to_string(),
                        },
                    )
                }
            }
        })
        .buffer_unordered(EVAL_CONCURRENCY);

    let mut results = Vec::new();
    while let Some(item) = pending.next().await {
        results.push(item);
    }
    results
}

struct CachedHit<'a> {
    target: &'a FilterEvaluationTarget,
    has_local_addon: bool,
    expected_addon_sig: Option<String>,
    verdict: FilterItemVerdict,
}

fn local_addon_still_matches(
    engine: &L4aEngine,
    target: &FilterEvaluationTarget,
    has_local_addon: bool,
    expected_addon_sig: Option<&str>,
) -> bool {
    if !has_local_addon {
        return true;
    }
    target_addon_id(target)
        .and_then(|id| engine.db().get_addon(&id).ok().flatten())
        .zip(expected_addon_sig)
        .is_some_and(|(addon, sig)| compute_addon_state_sig(&addon) == sig)
}

fn emit_cached_verdicts_if_still_valid(
    engine: &L4aEngine,
    policy: &EvaluationPolicy,
    cached_hits: Vec<CachedHit<'_>>,
) {
    if cached_hits.is_empty() {
        return;
    }
    let Ok((_cache, live)) = policy.lock_current(engine) else {
        return;
    };
    let mut seen_keys = HashSet::with_capacity(cached_hits.len());
    let verdicts: Vec<FilterItemVerdict> = cached_hits
        .into_iter()
        .filter(|hit| {
            policy.still_valid_for_target(
                engine,
                &live,
                hit.target,
                hit.has_local_addon,
                hit.expected_addon_sig.as_deref(),
            ) && seen_keys.insert(hit.target.target_key.clone())
        })
        .map(|hit| hit.verdict)
        .collect();
    policy.emit_verdicts(engine, verdicts);
}

fn persist_and_emit_verdict_if_still_valid(
    engine: &L4aEngine,
    policy: &EvaluationPolicy,
    group: &DeduplicatedMiss,
    verdict: &FilterItemVerdict,
) {
    let Ok((_cache, live)) = policy.lock_current(engine) else {
        return;
    };
    if !policy.still_valid_for_target(
        engine,
        &live,
        &group.target,
        group.has_local_addon,
        group.expected_addon_sig.as_deref(),
    ) {
        return;
    }

    if group.persist_cache {
        if let Err(db_err) = engine.db().put_cached_filter_verdict(
            &group.target.target_key,
            &group.content_sig,
            group.expected_addon_sig.as_deref(),
            &policy.signature,
            &policy.signature,
            verdict,
        ) {
            tracing::warn!(
                target_key = %group.target.target_key,
                error = %db_err,
                "Failed to write filter verdict cache"
            );
        }
    }

    policy.emit_verdicts(engine, vec![verdict.clone()]);
}
