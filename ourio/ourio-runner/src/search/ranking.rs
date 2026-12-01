//! Deterministic Unicode-aware prefix, substring, and fuzzy subsequence ranking.

use std::cmp::Ordering;

use crate::search::types::RunnerResult;

/// Deterministic sort comparator: score descending, kind priority ascending, title ascending, id ascending.
pub(crate) fn compare_results(a: &RunnerResult, b: &RunnerResult) -> Ordering {
    b.score
        .cmp(&a.score)
        .then_with(|| a.kind.priority_rank().cmp(&b.kind.priority_rank()))
        .then_with(|| a.title.cmp(&b.title))
        .then_with(|| a.id.cmp(&b.id))
}

/// Scores a candidate against a pre-lowercased Unicode query.
///
/// Returns `Some(score)` when matched, or `None` when not matched.
pub(crate) fn score_candidate(query_lower: &str, title: &str, subtitle: &str) -> Option<u32> {
    if query_lower.is_empty() {
        return Some(100);
    }

    let title_lower = title.to_lowercase();
    if let Some(title_score) = score_field(query_lower, &title_lower) {
        return Some(title_score.saturating_add(100));
    }

    let subtitle_lower = subtitle.to_lowercase();
    score_field(query_lower, &subtitle_lower)
}

/// Computes exact > prefix > substring > fuzzy subsequence score for a single lowercase field.
fn score_field(query: &str, haystack: &str) -> Option<u32> {
    if haystack == query {
        return Some(1000);
    }
    if haystack.starts_with(query) {
        let len_penalty = u32::try_from(haystack.len().saturating_sub(query.len())).unwrap_or(50);
        return Some(750u32.saturating_sub(len_penalty.min(100)));
    }
    if let Some(pos) = haystack.find(query) {
        let word_boundary = pos == 0
            || haystack
                .get(..pos)
                .and_then(|prefix| prefix.chars().next_back())
                .is_some_and(|ch| !ch.is_alphanumeric());
        let bonus = if word_boundary { 80 } else { 0 };
        let pos_penalty = u32::try_from(pos).unwrap_or(50).min(50);
        return Some(500u32.saturating_add(bonus).saturating_sub(pos_penalty));
    }

    fuzzy_subsequence_score(query, haystack)
}

/// Scores an ordered fuzzy subsequence match with consecutive-character and word-start bonuses.
fn fuzzy_subsequence_score(query: &str, haystack: &str) -> Option<u32> {
    let q_chars: Vec<char> = query.chars().collect();
    if q_chars.is_empty() {
        return Some(100);
    }

    let mut q_idx = 0usize;
    let mut score: u32 = 200;
    let mut prev_match_pos: Option<usize> = None;
    let mut prev_char_is_sep = true;

    for (pos, ch) in haystack.chars().enumerate() {
        if q_chars.get(q_idx) == Some(&ch) {
            if let Some(prev) = prev_match_pos {
                if pos == prev + 1 {
                    score = score.saturating_add(25);
                } else {
                    let gap = u32::try_from(pos.saturating_sub(prev + 1))
                        .unwrap_or(10)
                        .min(10);
                    score = score.saturating_sub(gap);
                }
            }
            if prev_char_is_sep {
                score = score.saturating_add(15);
            }
            prev_match_pos = Some(pos);
            q_idx += 1;
            if q_idx == q_chars.len() {
                return Some(score.max(1));
            }
        }
        prev_char_is_sep = !ch.is_alphanumeric();
    }

    None
}
