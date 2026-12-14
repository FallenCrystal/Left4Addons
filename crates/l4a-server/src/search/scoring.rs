use super::matcher::{
    find_compact_in_tokens, find_contiguous_query_match, match_term_in_tokens,
    matches_all_terms_in_tokens, tokens_match_compact_all, TermMatch,
};
use super::pinyin::{collect_han_pinyin_spans, match_pinyin_string, match_term_in_pinyin};
use super::text::{
    fold_text, is_cjk_split_char, is_pure_ascii_alpha, strip_bbcode_and_urls,
    tokenize_with_aliases, TokenizedText,
};
use super::{
    MatchRank, ParsedQuery, MIN_COMPACT_PREFIX_LEN, MIN_CREATOR_PREFIX_LEN, MIN_PINYIN_LEN,
    MIN_PREFIX_LEN,
};

const fn rank(tier: u8, sub_rank: u8) -> MatchRank {
    MatchRank { tier, sub_rank }
}

pub fn score_primary_candidate(
    query: &ParsedQuery,
    workshop_id: u64,
    title: &str,
    creator_name: Option<&str>,
) -> Option<MatchRank> {
    if query.exact_workshop_id == Some(workshop_id) {
        return Some(rank(0, 0));
    }
    if query.terms.is_empty() {
        return query
            .exact_workshop_id
            .is_none()
            .then(|| score_symbol_only_title(query, title))
            .flatten();
    }

    let title_tokens = match score_title_with_tokens(query, title) {
        Ok(r) => return Some(r),
        Err(tokens) => tokens,
    };

    if query
        .numeric_prefix
        .as_deref()
        .is_some_and(|prefix| workshop_id.to_string().starts_with(prefix))
    {
        return Some(rank(5, 0));
    }

    let creator = creator_name?;
    let creator_folded = fold_text(creator);
    if !query.contains_required_literals(&creator_folded) {
        return None;
    }
    if creator_folded == query.raw_folded {
        return Some(rank(5, 1));
    }
    let creator_tokens = tokenize_with_aliases(creator);
    if matches_all_terms_in_tokens(query, &creator_tokens, MIN_CREATOR_PREFIX_LEN).is_some()
        || query.whole_compact.as_deref().is_some_and(|wc| {
            find_compact_in_tokens(wc, &creator_tokens, false, MIN_CREATOR_PREFIX_LEN).is_some()
        })
    {
        return Some(rank(5, 2));
    }

    // Cross-field author + title query (e.g. "perfect_buddy early")
    if query.terms.len() >= 2 && query.literal_substrings.is_empty() {
        let mut pinyin_spans = None;
        let all_matched = query.terms.iter().all(|term| {
            if match_term_in_tokens(term, &title_tokens, MIN_PREFIX_LEN).is_some()
                || match_term_in_tokens(term, &creator_tokens, MIN_CREATOR_PREFIX_LEN).is_some()
            {
                return true;
            }
            if !query.can_match_pinyin || title.is_ascii() {
                return false;
            }
            let spans = pinyin_spans.get_or_insert_with(|| collect_han_pinyin_spans(title));
            match_term_in_pinyin(term, spans).is_some()
        });
        if all_matched {
            return Some(rank(5, 3));
        }
    }

    None
}

pub fn score_title_only_candidate(query: &ParsedQuery, title: &str) -> Option<MatchRank> {
    if query.terms.is_empty() {
        return score_symbol_only_title(query, title);
    }
    score_title_with_tokens(query, title).ok()
}

fn score_title_with_tokens(query: &ParsedQuery, title: &str) -> Result<MatchRank, TokenizedText> {
    let title_folded = fold_text(title);
    if title_folded == query.raw_folded {
        return Ok(rank(0, 1));
    }

    let title_tokens = tokenize_with_aliases(title);
    if query.contains_required_literals(&title_folded) {
        if let Some(r) = score_title_direct(query, &title_folded, &title_tokens)
            .or_else(|| score_title_pinyin(query, title, &title_tokens))
        {
            return Ok(r);
        }
    }
    Err(title_tokens)
}

pub fn score_symbol_only_title(query: &ParsedQuery, title: &str) -> Option<MatchRank> {
    let title = fold_text(title);
    if title == query.raw_folded {
        Some(rank(0, 1))
    } else if title.starts_with(&query.raw_folded) {
        Some(rank(1, 0))
    } else if title.contains(&query.raw_folded) {
        Some(rank(2, 0))
    } else {
        None
    }
}

pub fn score_symbol_only_desc(query: &ParsedQuery, description: &str) -> Option<MatchRank> {
    let cleaned = strip_bbcode_and_urls(description);
    fold_text(&cleaned)
        .contains(&query.raw_folded)
        .then_some(rank(6, 0))
}

pub fn score_desc_candidate(query: &ParsedQuery, description: &str) -> Option<MatchRank> {
    if query.terms.is_empty() {
        return score_symbol_only_desc(query, description);
    }

    let cleaned = strip_bbcode_and_urls(description);
    if !query.literal_substrings.is_empty()
        && !query.contains_required_literals(&fold_text(&cleaned))
    {
        return None;
    }

    let desc_tokens = tokenize_with_aliases(&cleaned);
    if let Some((_, kind)) = find_contiguous_query_match(query, &desc_tokens) {
        return Some(rank(6, u8::from(kind != TermMatch::Exact)));
    }
    if let Some(kind) = matches_all_terms_in_tokens(query, &desc_tokens, MIN_PREFIX_LEN) {
        return Some(rank(6, if kind == TermMatch::Exact { 1 } else { 2 }));
    }
    query
        .whole_compact
        .as_deref()
        .and_then(|wc| find_compact_in_tokens(wc, &desc_tokens, false, MIN_COMPACT_PREFIX_LEN))
        .map(|_| rank(6, 1))
}

fn score_title_direct(
    query: &ParsedQuery,
    title_folded: &str,
    title_tokens: &TokenizedText,
) -> Option<MatchRank> {
    if tokens_match_compact_all(&title_tokens.tokens, &query.compact_all) {
        return Some(rank(0, 2));
    }

    if let Some(rest) = title_folded.strip_prefix(&query.raw_folded) {
        let is_sep = |c: char| is_cjk_split_char(c) || !c.is_alphanumeric();
        if query.raw_folded.chars().next_back().is_some_and(is_sep)
            || rest.chars().next().is_none_or(is_sep)
        {
            return Some(rank(1, 0));
        }
    }

    if let Some((start, kind)) = find_contiguous_query_match(query, title_tokens) {
        if start == 0 {
            return Some(rank(1, if kind == TermMatch::Exact { 1 } else { 2 }));
        }
        if kind == TermMatch::Exact {
            return Some(rank(2, 0));
        }
    }

    if let Some(ref wc) = query.whole_compact {
        if let Some((start, kind)) =
            find_compact_in_tokens(wc, title_tokens, false, MIN_COMPACT_PREFIX_LEN)
        {
            if start == 0 {
                return Some(rank(1, if kind == TermMatch::Exact { 1 } else { 2 }));
            }
            if kind == TermMatch::Exact {
                return Some(rank(2, 1));
            }
        }
    }

    if let Some(kind) = matches_all_terms_in_tokens(query, title_tokens, MIN_PREFIX_LEN) {
        return Some(rank(3, u8::from(kind != TermMatch::Exact)));
    }

    query
        .whole_compact
        .as_deref()
        .and_then(|wc| find_compact_in_tokens(wc, title_tokens, false, MIN_COMPACT_PREFIX_LEN))
        .map(|_| rank(3, 1))
}

fn score_title_pinyin(
    query: &ParsedQuery,
    title: &str,
    title_tokens: &TokenizedText,
) -> Option<MatchRank> {
    if !query.can_match_pinyin || title.is_ascii() || !query.literal_substrings.is_empty() {
        return None;
    }

    let pinyin_spans = collect_han_pinyin_spans(title);
    if pinyin_spans.is_empty() {
        return None;
    }

    if let Some(ref wc) = query.whole_compact {
        if is_pure_ascii_alpha(wc) && wc.len() >= MIN_PINYIN_LEN {
            if let Some(starts_title) = match_pinyin_string(wc, &pinyin_spans) {
                return Some(rank(4, u8::from(!starts_title)));
            }
        }
    }

    if query.terms.len() == 1 {
        return match_term_in_pinyin(&query.terms[0], &pinyin_spans)
            .map(|starts_title| rank(4, u8::from(!starts_title)));
    }

    let mut used_pinyin = false;
    let mut starts_title = false;
    for (idx, term) in query.terms.iter().enumerate() {
        if match_term_in_tokens(term, title_tokens, MIN_PREFIX_LEN).is_some() {
            continue;
        }
        let at_start = match_term_in_pinyin(term, &pinyin_spans)?;
        used_pinyin = true;
        if idx == 0 && at_start {
            starts_title = true;
        }
    }

    used_pinyin.then(|| rank(4, u8::from(!starts_title)))
}
