//! Fuzzy matching: "tgsb" finds "Toggle Side Bar".

/// How well `query` matches `candidate`, or `None` if it does not match at all.
///
/// The query matches when its characters appear in the candidate in the same order, not
/// necessarily next to each other, ignoring case. Higher scores are better matches:
/// characters at the start of a word and runs of adjacent characters count more.
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<u32> {
    let mut wanted = query.chars().filter(|c| !c.is_whitespace()).peekable();
    let mut score = 0;
    let mut previous: Option<char> = None;
    let mut previous_matched = false;

    for current in candidate.chars() {
        let Some(&next) = wanted.peek() else { break };
        let matched = current.to_lowercase().eq(next.to_lowercase());
        if matched {
            let at_word_start = previous.is_none_or(|p| !p.is_alphanumeric());
            score += 1;
            if at_word_start {
                score += 3;
            }
            if previous_matched {
                score += 2;
            }
            wanted.next();
        }
        previous_matched = matched;
        previous = Some(current);
    }

    wanted.peek().is_none().then_some(score)
}

/// Indices of the candidates matching `query`, best match first. Equal scores keep the
/// candidates' original order, and an empty query keeps everything.
pub fn fuzzy_filter<'a>(query: &str, candidates: impl IntoIterator<Item = &'a str>) -> Vec<usize> {
    let mut scored: Vec<(usize, u32)> = candidates
        .into_iter()
        .enumerate()
        .filter_map(|(index, candidate)| Some((index, fuzzy_score(query, candidate)?)))
        .collect();
    // `sort_by_key` is stable, which is what keeps the original order for equal scores.
    scored.sort_by_key(|&(_, score)| std::cmp::Reverse(score));
    scored.into_iter().map(|(index, _)| index).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_characters_in_order_ignoring_case() {
        assert!(fuzzy_score("tsb", "Toggle Side Bar").is_some());
        assert!(fuzzy_score("TOGGLE", "Toggle Side Bar").is_some());
        assert!(fuzzy_score("bst", "Toggle Side Bar").is_none());
        assert!(fuzzy_score("xyz", "Toggle Side Bar").is_none());
    }

    #[test]
    fn empty_query_matches_everything() {
        assert_eq!(fuzzy_score("", "Anything"), Some(0));
        assert_eq!(fuzzy_filter("", ["b", "a"]), [0, 1]);
    }

    #[test]
    fn spaces_in_the_query_are_ignored() {
        assert_eq!(
            fuzzy_score("side bar", "Toggle Side Bar"),
            fuzzy_score("sidebar", "Toggle Side Bar")
        );
    }

    #[test]
    fn word_starts_and_runs_score_higher() {
        let score = |query, candidate| fuzzy_score(query, candidate).unwrap();
        // The same letter counts more at the start of a word than inside one...
        assert!(score("s", "Toggle Side") > score("s", "Toggles"));
        // ...and adjacent letters count more than scattered ones.
        assert!(score("og", "Toggle") > score("og", "Too Big"));
    }

    #[test]
    fn filter_orders_best_match_first_and_drops_non_matches() {
        let titles = ["Quit xmide", "Toggle Side Bar", "Toggle Panel"];
        assert_eq!(fuzzy_filter("panel", titles), [2]);
        assert_eq!(fuzzy_filter("toggle", titles), [1, 2]);
        // "t" starts a word in the toggles, but is in the middle of "Quit".
        assert_eq!(fuzzy_filter("t", titles), [1, 2, 0]);
    }
}
