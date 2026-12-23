//! Folding ranges: the blocks of a document that its server says can be folded.

use std::cmp::Reverse;
use std::ops::RangeInclusive;

use lsp_types::{FoldingRange, FoldingRangeProviderCapability, ServerCapabilities};
use serde_json::Value;

/// Whether a server answers `textDocument/foldingRange`.
pub fn provides_folding_ranges(capabilities: &ServerCapabilities) -> bool {
    use FoldingRangeProviderCapability::Simple;
    !matches!(
        capabilities.folding_range_provider,
        None | Some(Simple(false))
    )
}

/// The ranges of an answer to `textDocument/foldingRange`, as the lines of each, from the
/// one that stays in sight to the last that is hidden: this client folds whole lines, as
/// it says ([`client_capabilities`](crate::client_capabilities)). In the order of their
/// first line, which no two share: of those that begin at the same line, the longest.
/// Those of one line are left out. Empty for no answer or something that is not one.
pub fn folding_ranges(result: Value) -> Vec<RangeInclusive<usize>> {
    let ranges: Vec<FoldingRange> = serde_json::from_value(result).unwrap_or_default();
    let lines = |range: FoldingRange| (range.start_line as usize, range.end_line as usize);
    let mut ranges: Vec<(usize, usize)> = ranges.into_iter().map(lines).collect();
    ranges.retain(|(first, last)| last > first);
    ranges.sort_by_key(|(first, last)| (*first, Reverse(*last)));
    ranges.dedup_by_key(|(first, _)| *first);
    ranges
        .into_iter()
        .map(|(first, last)| first..=last)
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_answer_is_read_in_the_order_of_the_text() {
        let answer = json!([
            {"startLine": 4, "endLine": 9, "kind": "region"},
            {"startLine": 0, "endLine": 2, "startCharacter": 7, "endCharacter": 1},
            {"startLine": 4, "endLine": 12},
            {"startLine": 3, "endLine": 3},
            {"startLine": 5, "endLine": 6, "collapsedText": "..."},
        ]);
        assert_eq!(folding_ranges(answer), [0..=2, 4..=12, 5..=6]);
        // Nothing to fold, and what is no answer.
        assert!(folding_ranges(Value::Null).is_empty());
        assert!(folding_ranges(json!([])).is_empty());
        assert!(folding_ranges(json!({"what": 1})).is_empty());
    }

    #[test]
    fn a_server_says_whether_it_gives_folding_ranges() {
        let provides = |capabilities: Value| {
            provides_folding_ranges(&serde_json::from_value(capabilities).unwrap())
        };
        assert!(provides(json!({"foldingRangeProvider": true})));
        assert!(provides(
            json!({"foldingRangeProvider": {"workDoneProgress": true}})
        ));
        assert!(!provides(json!({"foldingRangeProvider": false})));
        assert!(!provides(json!({})));
        // And this client says that it folds whole lines.
        let client = serde_json::to_value(crate::client_capabilities()).unwrap();
        assert_eq!(
            client["textDocument"]["foldingRange"]["lineFoldingOnly"],
            true
        );
    }
}
