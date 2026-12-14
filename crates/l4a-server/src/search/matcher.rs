use super::text::TokenizedText;
use super::{ParsedQuery, QueryTerm, Token, MAX_COMPACT_LEN, MAX_COMPACT_SPAN, MIN_PREFIX_LEN};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TermMatch {
    Exact,
    Prefix,
}

pub(super) fn find_contiguous_query_match(
    query: &ParsedQuery,
    text: &TokenizedText,
) -> Option<(usize, TermMatch)> {
    let tokens = &text.tokens;
    // 1. Check whole-query compact match at token boundaries first for single-word queries
    //    (e.g. "DayBreak" / "daybreak" against ["day", "break", "v2"]).
    if query.terms.len() == 1 {
        return match &query.terms[0] {
            QueryTerm::Cjk(chars) => {
                find_cjk_seq_in_tokens(chars, tokens).map(|pos| (pos, TermMatch::Exact))
            }
            QueryTerm::Word {
                compact,
                sub_tokens,
                exact_only,
            } => {
                let mut best = find_word_in_tokens(compact, tokens, *exact_only, MIN_PREFIX_LEN);
                if best == Some((0, TermMatch::Exact)) {
                    return best;
                }
                if let Some(hit) = find_compact_in_tokens(
                    compact,
                    text,
                    *exact_only,
                    super::MIN_COMPACT_PREFIX_LEN,
                ) {
                    best = pick_better_pos_match(best, hit);
                }
                if sub_tokens.len() >= 2 {
                    if let Some(hit) = find_word_seq_in_tokens(sub_tokens, tokens, *exact_only) {
                        best = pick_better_pos_match(best, hit);
                    }
                }
                best
            }
        };
    }

    // 2. Multi-term contiguous sequence match (e.g. "Early Days", "Chernobyl Part 2", "广州 增城")
    let mut flat_exact_or_prefix = Vec::new();
    for term in &query.terms {
        match term {
            QueryTerm::Cjk(chars) => {
                for &c in chars {
                    flat_exact_or_prefix.push((Token::Cjk(c), true));
                }
            }
            QueryTerm::Word {
                sub_tokens,
                exact_only,
                ..
            } => {
                for sub in sub_tokens {
                    flat_exact_or_prefix.push((Token::Word(sub.clone()), *exact_only));
                }
            }
        }
    }

    if flat_exact_or_prefix.is_empty() || flat_exact_or_prefix.len() > tokens.len() {
        return None;
    }

    let mut best: Option<(usize, TermMatch)> = None;
    for start in 0..=(tokens.len() - flat_exact_or_prefix.len()) {
        let mut kind = TermMatch::Exact;
        let mut ok = true;
        for (offset, (qtok, exact_only)) in flat_exact_or_prefix.iter().enumerate() {
            let dtok = &tokens[start + offset];
            let is_last = offset + 1 == flat_exact_or_prefix.len();
            match (qtok, dtok) {
                (Token::Cjk(qc), Token::Cjk(dc)) if qc == dc => {}
                (Token::Word(qw), Token::Word(dw)) if qw == dw => {}
                (Token::Word(qw), Token::Word(dw))
                    if is_last
                        && !*exact_only
                        && qw.chars().count() >= MIN_PREFIX_LEN
                        && dw.starts_with(qw.as_str()) =>
                {
                    kind = TermMatch::Prefix;
                }
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            best = pick_better_pos_match(best, (start, kind));
            if start == 0 && kind == TermMatch::Exact {
                break;
            }
        }
    }
    best
}

fn pick_better_pos_match(
    current: Option<(usize, TermMatch)>,
    candidate: (usize, TermMatch),
) -> Option<(usize, TermMatch)> {
    let rank = |(pos, kind): (usize, TermMatch)| {
        (
            if pos == 0 { 0u8 } else { 1u8 },
            if kind == TermMatch::Exact { 0u8 } else { 1u8 },
            pos,
        )
    };
    match current {
        Some(cur) if rank(cur) <= rank(candidate) => Some(cur),
        _ => Some(candidate),
    }
}

pub(super) fn matches_all_terms_in_tokens(
    query: &ParsedQuery,
    tokens: &TokenizedText,
    min_prefix_len: usize,
) -> Option<TermMatch> {
    if query.terms.is_empty() {
        return None;
    }
    let mut overall = TermMatch::Exact;
    for term in &query.terms {
        match match_term_in_tokens(term, tokens, min_prefix_len)? {
            TermMatch::Exact => {}
            TermMatch::Prefix => overall = TermMatch::Prefix,
        }
    }
    Some(overall)
}

pub(super) fn match_term_in_tokens(
    term: &QueryTerm,
    text: &TokenizedText,
    min_prefix_len: usize,
) -> Option<TermMatch> {
    let tokens = &text.tokens;
    match term {
        QueryTerm::Cjk(chars) => find_cjk_seq_in_tokens(chars, tokens).map(|_| TermMatch::Exact),
        QueryTerm::Word {
            compact,
            sub_tokens,
            exact_only,
        } => {
            if let Some((_, kind)) =
                find_word_in_tokens(compact, tokens, *exact_only, min_prefix_len)
            {
                if kind == TermMatch::Exact {
                    return Some(TermMatch::Exact);
                }
                if find_compact_in_tokens(compact, text, *exact_only, super::MIN_COMPACT_PREFIX_LEN)
                    .is_some_and(|(_, k)| k == TermMatch::Exact)
                {
                    return Some(TermMatch::Exact);
                }
                return Some(TermMatch::Prefix);
            }

            if let Some((_, kind)) =
                find_compact_in_tokens(compact, text, *exact_only, super::MIN_COMPACT_PREFIX_LEN)
            {
                return Some(kind);
            }

            if sub_tokens.len() >= 2 {
                let mut kind = TermMatch::Exact;
                for (idx, sub) in sub_tokens.iter().enumerate() {
                    let sub_exact = *exact_only || idx + 1 < sub_tokens.len();
                    match find_word_in_tokens(sub, tokens, sub_exact, min_prefix_len) {
                        Some((_, TermMatch::Exact)) => {}
                        Some((_, TermMatch::Prefix)) => kind = TermMatch::Prefix,
                        None => return None,
                    }
                }
                return Some(kind);
            }

            None
        }
    }
}

fn find_cjk_seq_in_tokens(needle: &[char], tokens: &[Token]) -> Option<usize> {
    if needle.is_empty() || needle.len() > tokens.len() {
        return None;
    }
    (0..=(tokens.len() - needle.len())).find(|&start| {
        needle
            .iter()
            .enumerate()
            .all(|(i, &c)| tokens[start + i].as_cjk() == Some(c))
    })
}

fn find_word_in_tokens(
    needle: &str,
    tokens: &[Token],
    exact_only: bool,
    min_prefix_len: usize,
) -> Option<(usize, TermMatch)> {
    let allow_prefix = !exact_only && needle.chars().count() >= min_prefix_len;
    let mut best: Option<(usize, TermMatch)> = None;
    for (idx, tok) in tokens.iter().enumerate() {
        let Some(word) = tok.as_word() else {
            continue;
        };
        if word == needle {
            best = pick_better_pos_match(best, (idx, TermMatch::Exact));
            if idx == 0 {
                break;
            }
        } else if allow_prefix && word.starts_with(needle) {
            best = pick_better_pos_match(best, (idx, TermMatch::Prefix));
        }
    }
    best
}

fn find_word_seq_in_tokens(
    seq: &[String],
    tokens: &[Token],
    exact_only: bool,
) -> Option<(usize, TermMatch)> {
    if seq.is_empty() || seq.len() > tokens.len() {
        return None;
    }
    let mut best: Option<(usize, TermMatch)> = None;
    for start in 0..=(tokens.len() - seq.len()) {
        let mut kind = TermMatch::Exact;
        let mut ok = true;
        for (off, q) in seq.iter().enumerate() {
            let Some(dw) = tokens[start + off].as_word() else {
                ok = false;
                break;
            };
            let is_last = off + 1 == seq.len();
            if dw == q {
                continue;
            }
            if is_last && !exact_only && q.chars().count() >= MIN_PREFIX_LEN && dw.starts_with(q) {
                kind = TermMatch::Prefix;
                continue;
            }
            ok = false;
            break;
        }
        if ok {
            best = pick_better_pos_match(best, (start, kind));
        }
    }
    best
}

/// Matches an original word or a bounded span of adjacent word tokens.
pub(super) fn find_compact_in_tokens(
    needle: &str,
    text: &TokenizedText,
    exact_only: bool,
    min_prefix_len: usize,
) -> Option<(usize, TermMatch)> {
    let allow_prefix = !exact_only && needle.chars().count() >= min_prefix_len;
    let mut best = None;
    for (start, word) in &text.unsplit_words {
        if word == needle {
            best = pick_better_pos_match(best, (*start, TermMatch::Exact));
            if *start == 0 {
                return best;
            }
        } else if allow_prefix && word.starts_with(needle) {
            best = pick_better_pos_match(best, (*start, TermMatch::Prefix));
        }
    }

    let tokens = &text.tokens;
    for start in 0..tokens.len() {
        let mut remaining = needle;
        let mut joined_len = 0;
        let max_end = (start + MAX_COMPACT_SPAN).min(tokens.len());
        for tok in &tokens[start..max_end] {
            let Some(w) = tok.as_word() else {
                break;
            };
            joined_len += w.len();
            if joined_len > MAX_COMPACT_LEN {
                break;
            }
            let Some(rest) = remaining.strip_prefix(w) else {
                if allow_prefix && w.starts_with(remaining) {
                    best = pick_better_pos_match(best, (start, TermMatch::Prefix));
                }
                break;
            };
            if rest.is_empty() {
                best = pick_better_pos_match(best, (start, TermMatch::Exact));
                if start == 0 {
                    return best;
                }
                break;
            }
            remaining = rest;
        }
    }

    best
}

pub(super) fn tokens_match_compact_all(tokens: &[Token], mut compact: &str) -> bool {
    for tok in tokens {
        let remainder = match tok {
            Token::Word(w) => compact.strip_prefix(w.as_str()),
            Token::Cjk(c) => compact.strip_prefix(*c),
        };
        let Some(remainder) = remainder else {
            return false;
        };
        compact = remainder;
    }
    compact.is_empty()
}
