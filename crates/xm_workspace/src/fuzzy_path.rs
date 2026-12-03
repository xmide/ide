//! Fuzzy matching of file paths: "wsLib" finds "workspace/lib.rs".
//!
//! A query matches a path when its characters appear in the path in the same order, ignoring
//! case. There are usually several ways to lay the query over the path; the one that counts
//! is the one a person would mean, so each way is scored and the best is kept:
//!
//! - a character at the start of the file name, of a directory, of a word (`foo_bar`,
//!   `foo.rs`) or of a camel-case hump (`fooBar`) counts more than one in the middle;
//! - a character right after the previous matched one counts more than one further on;
//! - a character in the file name counts more than one in the directories before it.
//!
//! The command palette's matcher (`fuzzy.rs`) takes the first way it finds, which is enough
//! for a few dozen short titles. Paths need the best one, both to rank thousands of files
//! and to highlight the characters the user would expect.

// Nothing calls this yet. `expect` complains once something does, which is when this line
// is to go.
#![cfg_attr(
    not(test),
    expect(dead_code, reason = "first used by the Go to File popup, task 38.4")
)]

/// How a query matched a path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathMatch {
    /// Higher is a better match. Only comparable between matches of the same query.
    pub score: u32,
    /// Where each character of the query is in the path, as byte offsets, in order.
    pub positions: Vec<usize>,
}

/// Points for a matched character, on top of the one every match gets.
const AT_NAME_START: i32 = 8;
const AT_SEGMENT_START: i32 = 6;
const AT_WORD_START: i32 = 5;
const AFTER_A_MATCH: i32 = 6;
const IN_THE_NAME: i32 = 2;
const SAME_CASE_CAPITAL: i32 = 1;

/// A score no real one reaches: this character of the query cannot be here.
const IMPOSSIBLE: i32 = i32::MIN / 2;

/// The best way `query` matches `path`, or `None` if it does not. Spaces in the query are
/// ignored. Directories in `path` are separated with `/`.
pub fn match_path(query: &str, path: &str) -> Option<PathMatch> {
    let query: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).collect();
    let path: Vec<(usize, char)> = path.char_indices().collect();
    let same = |wanted: char, (_, found): (usize, char)| {
        wanted == found || wanted.to_lowercase().eq(found.to_lowercase())
    };
    // Most paths do not match most queries: find that out the cheap way.
    let mut wanted = query.iter().peekable();
    for &found in &path {
        if wanted.peek().is_some_and(|&&wanted| same(wanted, found)) {
            wanted.next();
        }
    }
    if wanted.peek().is_some() {
        return None;
    }
    let (rows, columns) = (query.len(), path.len());
    if rows == 0 {
        return Some(PathMatch {
            score: 0,
            positions: Vec::new(),
        });
    }

    // What a match is worth at each place of the path, whatever is matched there.
    let name_start = path
        .iter()
        .rposition(|&(_, c)| c == '/')
        .map_or(0, |at| at + 1);
    let worth: Vec<i32> = (0..columns)
        .map(|at| {
            let current = path[at].1;
            let start = match at.checked_sub(1).map(|before| path[before].1) {
                _ if at == name_start => AT_NAME_START,
                None | Some('/') => AT_SEGMENT_START,
                Some(before) if !before.is_alphanumeric() && current.is_alphanumeric() => {
                    AT_WORD_START
                }
                Some(before) if before.is_lowercase() && current.is_uppercase() => AT_WORD_START,
                _ => 0,
            };
            1 + start + if at >= name_start { IN_THE_NAME } else { 0 }
        })
        .collect();

    // `best[row][column]`: the best score of the first `row + 1` characters of the query
    // with the last of them at `column`. `before[row][column]`: where the one before it
    // is in that best way. Each row is filled from the one above.
    let mut best = vec![IMPOSSIBLE; rows * columns];
    let mut before = vec![0; rows * columns];
    for row in 0..rows {
        // The best place for the previous character that is not right before this column.
        let (mut apart, mut apart_at) = (IMPOSSIBLE, 0);
        for column in row..columns {
            if row > 0 && column >= 2 && best[(row - 1) * columns + column - 2] > apart {
                apart = best[(row - 1) * columns + column - 2];
                apart_at = column - 2;
            }
            if !same(query[row], path[column]) {
                continue;
            }
            let capital = query[row].is_uppercase() && query[row] == path[column].1;
            let own = worth[column] + if capital { SAME_CASE_CAPITAL } else { 0 };
            let cell = row * columns + column;
            if row == 0 {
                best[cell] = own;
                continue;
            }
            let adjacent = best[(row - 1) * columns + column - 1] + AFTER_A_MATCH;
            let (previous, previous_at) = match adjacent >= apart {
                true => (adjacent, column - 1),
                false => (apart, apart_at),
            };
            if previous > 0 {
                best[cell] = previous + own;
                before[cell] = previous_at;
            }
        }
    }

    // The best place for the last character, and back from there.
    let last_row = &best[(rows - 1) * columns..];
    let (mut column, &score) = last_row
        .iter()
        .enumerate()
        .max_by_key(|&(_, score)| score)?;
    let mut positions = vec![0; rows];
    for row in (0..rows).rev() {
        positions[row] = path[column].0;
        column = before[row * columns + column];
    }
    Some(PathMatch {
        score: score.max(0) as u32,
        positions,
    })
}

/// The paths that match `query`, best first, each with its index in `paths` and how it
/// matched. Among equal scores the shorter path comes first, then the one given first. An
/// empty query keeps every path, in the order given.
pub fn filter_paths<'a>(
    query: &str,
    paths: impl IntoIterator<Item = &'a str>,
) -> Vec<(usize, PathMatch)> {
    let matching =
        |(index, path): (usize, &str)| Some((index, path.len(), match_path(query, path)?));
    let mut matches: Vec<_> = paths.into_iter().enumerate().filter_map(matching).collect();
    let empty = query.chars().all(char::is_whitespace);
    if !empty {
        // Stable: paths that tie on both keep the order they were given in.
        matches.sort_by_key(|(_, len, found)| (std::cmp::Reverse(found.score), *len));
    }
    let matches = matches.into_iter();
    matches.map(|(index, _, found)| (index, found)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn positions(query: &str, path: &str) -> Option<Vec<usize>> {
        match_path(query, path).map(|found| found.positions)
    }

    fn score(query: &str, path: &str) -> u32 {
        match_path(query, path).unwrap().score
    }

    #[test]
    fn characters_match_in_order_ignoring_case() {
        assert_eq!(positions("main", "src/main.rs"), Some(vec![4, 5, 6, 7]));
        assert_eq!(positions("MAIN", "src/main.rs"), Some(vec![4, 5, 6, 7]));
        assert_eq!(positions("s m", "src/main.rs"), Some(vec![0, 4]));
        assert_eq!(positions("niam", "src/main.rs"), None);
        assert_eq!(positions("mainx", "src/main.rs"), None);
        assert_eq!(positions("", "src/main.rs"), Some(vec![]));
        assert_eq!(positions("a", ""), None);
        // Positions are byte offsets: `é` is two bytes.
        assert_eq!(positions("éc", "café/école.md"), Some(vec![6, 8]));
    }

    #[test]
    fn abbreviations_of_segments_and_humps_match() {
        // The example of the task: letters of a directory, then the start of the name.
        let found = positions("wsLib", "crates/workspace/lib.rs");
        assert_eq!(found, Some(vec![7, 11, 17, 18, 19]));
        // First letters of each segment.
        assert_eq!(
            positions("cxwl", "crates/xm_workspace/src/lib.rs"),
            Some(vec![0, 7, 10, 24])
        );
        // Humps and words of the file name.
        assert_eq!(positions("CP", "src/CommandPalette.rs"), Some(vec![4, 11]));
        assert_eq!(
            positions("fute", "src/file_utils_test.rs"),
            Some(vec![4, 9, 15, 16])
        );
        // A path typed with its slash.
        assert_eq!(
            positions("src/lib", "crates/src/lib.rs"),
            Some(vec![7, 8, 9, 10, 11, 12, 13])
        );
    }

    #[test]
    fn the_best_way_is_taken_not_the_first() {
        // The first `lib` is in the directory; the one meant is the file.
        assert_eq!(positions("lib", "library/lib.rs"), Some(vec![8, 9, 10]));
        // The first `t` is in `data`; the start of `test` is the better one.
        assert_eq!(positions("tes", "data/test.rs"), Some(vec![5, 6, 7]));
        // `s` and `r` could be `src`, but `.rs` right after `main` is what was typed.
        assert_eq!(
            positions("mainrs", "src/main.rs"),
            Some(vec![4, 5, 6, 7, 9, 10])
        );
    }

    #[test]
    fn starts_runs_and_the_file_name_score_higher() {
        // The start of a word or of a hump, against the middle of a word.
        assert!(score("fb", "foo_bar.rs") > score("fb", "foobar.rs"));
        assert!(score("fb", "FooBar.rs") > score("fb", "foobar.rs"));
        // Adjacent characters, against the same ones apart.
        assert!(score("og", "toggle.rs") > score("og", "to_big.rs"));
        assert!(score("ab", "ab.rs") > score("ab", "a_b.rs"));
        // In the file name, against in a directory.
        assert!(score("main", "src/main.rs") > score("main", "main/src.rs"));
        // A capital in the query prefers a capital in the path.
        assert!(score("B", "Bar.rs") > score("B", "bar.rs"));
        assert_eq!(score("b", "Bar.rs"), score("b", "bar.rs"));
    }

    #[test]
    fn paths_are_filtered_and_ordered_best_first() {
        let paths = [
            "docs/library.md",
            "crates/xm_text/src/lib.rs",
            "src/lib.rs",
            "src/main.rs",
            "src/label.rs",
        ];
        let found = |query| -> Vec<usize> {
            let matches = filter_paths(query, paths);
            matches.into_iter().map(|(index, _)| index).collect()
        };
        // All three have `lib` at the start of the name: the shorter path first. `label`
        // has no `i`.
        assert_eq!(found("lib"), [2, 0, 1]);
        // `.rs` right after it leaves the two that are `lib.rs`.
        assert_eq!(found("librs"), [2, 1]);
        assert_eq!(found("zzz"), [] as [usize; 0]);
        // Nothing typed: everything, as given.
        assert_eq!(found(" "), [0, 1, 2, 3, 4]);
        let (index, first) = &filter_paths("main", paths)[0];
        assert_eq!((*index, first.positions.as_slice()), (3, &[4, 5, 6, 7][..]));
    }
}
