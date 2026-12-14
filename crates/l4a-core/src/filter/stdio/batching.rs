use l4a_protocol::FilterProbabilities;

pub(crate) const MAX_RAW_PREDICT_IMAGE_BATCH_BYTES: usize = 30 * 1024 * 1024;

pub(crate) fn split_images_by_raw_budget(
    images_base64: &[String],
    max_raw_bytes: usize,
) -> Vec<Vec<String>> {
    if images_base64.is_empty() {
        return vec![Vec::new()];
    }
    let mut batches: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let mut current_bytes: usize = 0;

    for img in images_base64 {
        let est_raw = img.len().saturating_mul(3) / 4;
        if !current.is_empty() && current_bytes.saturating_add(est_raw) > max_raw_bytes {
            batches.push(std::mem::take(&mut current));
            current_bytes = 0;
        }
        current_bytes = current_bytes.saturating_add(est_raw);
        current.push(img.clone());
    }
    if !current.is_empty() {
        batches.push(current);
    }
    batches
}

// A raw endpoint owns its calibration and exposes no raw gallery rows.
pub(crate) fn merge_raw_max(parts: Vec<(usize, FilterProbabilities)>) -> FilterProbabilities {
    let mut parts = parts.into_iter();
    let Some((count, mut merged)) = parts.next() else {
        return FilterProbabilities::default();
    };
    merged.corpse_image_indices.retain(|&index| index < count);
    if parts.len() == 0 {
        return merged;
    }
    let mut aligned = count == merged.per_image_probs.len();
    let max_optional = |a: Option<f32>, b: Option<f32>| match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    let mut fusion_prob = merged.fusion_score();
    let mut offset = count;
    for (count, part) in parts {
        fusion_prob = fusion_prob.max(part.fusion_score());
        merged.merge_corpse_scores(&part, offset, count);
        offset += count;
        merged.gore_prob = merged.gore_prob.max(part.gore_prob);
        merged.nsfw_prob = merged.nsfw_prob.max(part.nsfw_prob);
        merged.image_prob = max_optional(merged.image_prob, part.image_prob);
        merged.image_gore_prob = max_optional(merged.image_gore_prob, part.image_gore_prob);
        merged.image_nsfw_prob = max_optional(merged.image_nsfw_prob, part.image_nsfw_prob);
        aligned &= count == part.per_image_probs.len();
        merged.per_image_probs.extend(part.per_image_probs);
    }
    if !aligned {
        merged.per_image_probs.clear();
    }
    merged.set_fusion_score(fusion_prob);
    merged
}
