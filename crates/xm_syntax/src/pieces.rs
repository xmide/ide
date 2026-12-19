//! The pieces of a text that are written in another language.

use std::ops::Range;

use tree_sitter::{Query, QueryCursor, StreamingIterator, Tree};

/// An injection query: patterns over the syntax tree that say which pieces are in another
/// language (`@injection.content`), and in which: the same for all that a pattern matches
/// (`#set! injection.language "css"`), or what a part of the match says
/// (`@injection.language`, as the word after the fence of a block of code).
pub(crate) struct PieceQuery {
    query: Query,
    content: Option<u32>,
    language: Option<u32>,
}

impl PieceQuery {
    pub(crate) fn new(query: Query) -> Self {
        let content = query.capture_index_for_name("injection.content");
        let language = query.capture_index_for_name("injection.language");
        Self {
            query,
            content,
            language,
        }
    }

    /// The pieces of `text`, whose tree is `tree`: where each is and what its language is
    /// called. In order and without overlaps: of two that do, the one that starts first, or
    /// else the longer one.
    pub(crate) fn find(&self, tree: &Tree, text: &str) -> Vec<(Range<usize>, String)> {
        let mut found = Vec::new();
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(&self.query, tree.root_node(), text.as_bytes());
        while let Some(matched) = matches.next() {
            let said = matched
                .captures()
                .iter()
                .find(|it| Some(it.index) == self.language);
            let said = said.map(|it| text[it.node.byte_range()].trim());
            let set = || {
                let mut settings = self.query.property_settings(matched.pattern_index).iter();
                let language = settings.find(|it| &*it.key == "injection.language")?;
                language.value.as_deref()
            };
            let Some(language) = said.or_else(set).filter(|it| !it.is_empty()) else {
                continue;
            };
            for capture in matched.captures() {
                let range = capture.node.byte_range();
                if Some(capture.index) == self.content && !range.is_empty() {
                    found.push((range, language.to_owned()));
                }
            }
        }
        found.sort_by_key(|(range, _)| (range.start, std::cmp::Reverse(range.end)));
        let mut end = 0;
        found.retain(|(range, _)| {
            let is_free = range.start >= end;
            if is_free {
                end = range.end;
            }
            is_free
        });
        found
    }
}
