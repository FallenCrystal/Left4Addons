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

pub fn score_primary_candidate(
    query: &ParsedQuery,
    workshop_id: u64,
    title: &str,
    creator_name: Option<&str>,
) -> Option<MatchRank> {
    if query.exact_workshop_id == Some(workshop_id) {
        return Some(MatchRank {
            tier: 0,
            sub_rank: 0,
        });
    }

    if query.terms.is_empty() {
        return if query.exact_workshop_id.is_some() {
            None
        } else {
            score_symbol_only_title(query, title)
        };
    }

    let title_tokens = match score_title_with_tokens(query, title) {
        Ok(rank) => return Some(rank),
        Err(tokens) => tokens,
    };

    if let Some(ref prefix) = query.numeric_prefix {
        if workshop_id.to_string().starts_with(prefix) {
            return Some(MatchRank {
                tier: 5,
                sub_rank: 0,
            });
        }
    }

    if let Some(creator) = creator_name {
        let creator_folded = fold_text(creator);
        if !query.contains_required_literals(&creator_folded) {
            return None;
        }
        if creator_folded == query.raw_folded {
            return Some(MatchRank {
                tier: 5,
                sub_rank: 1,
            });
        }
        let creator_tokens = tokenize_with_aliases(creator);
        if matches_all_terms_in_tokens(query, &creator_tokens, MIN_CREATOR_PREFIX_LEN).is_some()
            || query.whole_compact.as_deref().is_some_and(|wc| {
                find_compact_in_tokens(wc, &creator_tokens, false, MIN_CREATOR_PREFIX_LEN).is_some()
            })
        {
            return Some(MatchRank {
                tier: 5,
                sub_rank: 2,
            });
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
                return Some(MatchRank {
                    tier: 5,
                    sub_rank: 3,
                });
            }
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
        return Ok(MatchRank {
            tier: 0,
            sub_rank: 1,
        });
    }

    let title_tokens = tokenize_with_aliases(title);
    if query.contains_required_literals(&title_folded) {
        if let Some(rank) = score_title_direct(query, &title_folded, &title_tokens)
            .or_else(|| score_title_pinyin(query, title, &title_tokens))
        {
            return Ok(rank);
        }
    }

    Err(title_tokens)
}

pub fn score_symbol_only_title(query: &ParsedQuery, title: &str) -> Option<MatchRank> {
    let title = fold_text(title);
    if title == query.raw_folded {
        Some(MatchRank {
            tier: 0,
            sub_rank: 1,
        })
    } else if title.starts_with(&query.raw_folded) {
        Some(MatchRank {
            tier: 1,
            sub_rank: 0,
        })
    } else if title.contains(&query.raw_folded) {
        Some(MatchRank {
            tier: 2,
            sub_rank: 0,
        })
    } else {
        None
    }
}

pub fn score_symbol_only_desc(query: &ParsedQuery, description: &str) -> Option<MatchRank> {
    let cleaned = strip_bbcode_and_urls(description);
    fold_text(&cleaned)
        .contains(&query.raw_folded)
        .then_some(MatchRank {
            tier: 6,
            sub_rank: 0,
        })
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
        return Some(MatchRank {
            tier: 6,
            sub_rank: if kind == TermMatch::Exact { 0 } else { 1 },
        });
    }

    if let Some(kind) = matches_all_terms_in_tokens(query, &desc_tokens, MIN_PREFIX_LEN) {
        return Some(MatchRank {
            tier: 6,
            sub_rank: if kind == TermMatch::Exact { 1 } else { 2 },
        });
    }

    if let Some(ref wc) = query.whole_compact {
        if find_compact_in_tokens(wc, &desc_tokens, false, MIN_COMPACT_PREFIX_LEN).is_some() {
            return Some(MatchRank {
                tier: 6,
                sub_rank: 1,
            });
        }
    }

    None
}

fn score_title_direct(
    query: &ParsedQuery,
    title_folded: &str,
    title_tokens: &TokenizedText,
) -> Option<MatchRank> {
    if tokens_match_compact_all(&title_tokens.tokens, &query.compact_all) {
        return Some(MatchRank {
            tier: 0,
            sub_rank: 2,
        });
    }

    if let Some(rest) = title_folded.strip_prefix(&query.raw_folded) {
        let last_q = query.raw_folded.chars().next_back();
        let next_t = rest.chars().next();
        let at_word_boundary = match (last_q, next_t) {
            (_, None) => true,
            (Some(q), _) if is_cjk_split_char(q) || !q.is_alphanumeric() => true,
            (_, Some(n)) if is_cjk_split_char(n) || !n.is_alphanumeric() => true,
            _ => false,
        };
        if at_word_boundary {
            return Some(MatchRank {
                tier: 1,
                sub_rank: 0,
            });
        }
    }

    if let Some((start, kind)) = find_contiguous_query_match(query, title_tokens) {
        if start == 0 {
            return Some(MatchRank {
                tier: 1,
                sub_rank: if kind == TermMatch::Exact { 1 } else { 2 },
            });
        }
        if kind == TermMatch::Exact {
            return Some(MatchRank {
                tier: 2,
                sub_rank: 0,
            });
        }
    }

    if let Some(ref wc) = query.whole_compact {
        if let Some((start, kind)) =
            find_compact_in_tokens(wc, title_tokens, false, MIN_COMPACT_PREFIX_LEN)
        {
            if start == 0 {
                return Some(MatchRank {
                    tier: 1,
                    sub_rank: if kind == TermMatch::Exact { 1 } else { 2 },
                });
            }
            if kind == TermMatch::Exact {
                return Some(MatchRank {
                    tier: 2,
                    sub_rank: 1,
                });
            }
        }
    }

    if let Some(kind) = matches_all_terms_in_tokens(query, title_tokens, MIN_PREFIX_LEN) {
        return Some(MatchRank {
            tier: 3,
            sub_rank: if kind == TermMatch::Exact { 0 } else { 1 },
        });
    }

    if let Some(ref wc) = query.whole_compact {
        if find_compact_in_tokens(wc, title_tokens, false, MIN_COMPACT_PREFIX_LEN).is_some() {
            return Some(MatchRank {
                tier: 3,
                sub_rank: 1,
            });
        }
    }

    None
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

    // Whole compact query (e.g. "guang zhou" -> "guangzhou", or single word "guangzhou")
    if let Some(ref wc) = query.whole_compact {
        if is_pure_ascii_alpha(wc) && wc.len() >= MIN_PINYIN_LEN {
            if let Some(starts_title) = match_pinyin_string(wc, &pinyin_spans) {
                return Some(MatchRank {
                    tier: 4,
                    sub_rank: if starts_title { 0 } else { 1 },
                });
            }
        }
    }

    if query.terms.len() == 1 {
        if let Some(starts_title) = match_term_in_pinyin(&query.terms[0], &pinyin_spans) {
            return Some(MatchRank {
                tier: 4,
                sub_rank: if starts_title { 0 } else { 1 },
            });
        }
        return None;
    }

    // Multi-term mixed direct + pinyin query (e.g. "guangzhou 8.06", "guangzhou zengcheng")
    let mut used_pinyin = false;
    let mut starts_title = false;
    for (idx, term) in query.terms.iter().enumerate() {
        if match_term_in_tokens(term, title_tokens, MIN_PREFIX_LEN).is_some() {
            continue;
        }
        if let Some(at_start) = match_term_in_pinyin(term, &pinyin_spans) {
            used_pinyin = true;
            if idx == 0 && at_start {
                starts_title = true;
            }
            continue;
        }
        return None;
    }

    if used_pinyin {
        Some(MatchRank {
            tier: 4,
            sub_rank: if starts_title { 0 } else { 1 },
        })
    } else {
        None
    }
}
