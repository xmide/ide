//! Where the things of a text start, for who cuts a long one in several.

use std::ops::Range;

use pulldown_cmark::{Event, Parser, Tag};

use crate::read::options;

/// What starts at a place of a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartKind {
    /// A paragraph, a heading, a list, a quote and the like.
    Block,
    Item,
    Code,
    /// With so many columns.
    Table(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    pub kind: StartKind,
    /// All of it, in bytes of the text. It starts after what the line has of what it is in.
    pub range: Range<usize>,
    /// How many lists, items and quotes it is in.
    pub depth: usize,
}

/// What starts in `source`, in order, as [`Markdown::new`](crate::Markdown::new) reads it.
pub fn starts(source: &str) -> Vec<Start> {
    let mut starts = Vec::new();
    let mut depth = 0;
    for (event, range) in Parser::new_ext(source, options()).into_offset_iter() {
        let kind = match &event {
            Event::Start(Tag::Item) => StartKind::Item,
            Event::Start(Tag::CodeBlock(_)) => StartKind::Code,
            Event::Start(Tag::Table(columns)) => StartKind::Table(columns.len()),
            Event::Start(
                Tag::Paragraph
                | Tag::Heading { .. }
                | Tag::HtmlBlock
                | Tag::List(_)
                | Tag::BlockQuote(_),
            )
            | Event::Rule => StartKind::Block,
            Event::End(tag) => {
                use pulldown_cmark::TagEnd::{BlockQuote, Item, List};
                if matches!(tag, BlockQuote(_) | Item | List(_)) {
                    depth -= 1;
                }
                continue;
            }
            _ => continue,
        };
        starts.push(Start { kind, range, depth });
        if matches!(
            event,
            Event::Start(Tag::Item | Tag::List(_) | Tag::BlockQuote(_))
        ) {
            depth += 1;
        }
    }
    starts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_starts_is_told_with_what_it_is_in() {
        let source = "Text\n\n- a\n  ```rust\n  b\n  ```\n\n> |c|d|\n> |-|-|\n\n---\n";
        let starts = starts(source);
        let told = starts.iter().map(|it| {
            let first = source[it.range.clone()].lines().next().unwrap_or_default();
            (it.kind, it.depth, first)
        });
        let expected = [
            (StartKind::Block, 0, "Text"),
            (StartKind::Block, 0, "- a"),
            (StartKind::Item, 1, "- a"),
            (StartKind::Code, 2, "```rust"),
            (StartKind::Block, 0, "> |c|d|"),
            (StartKind::Table(2), 1, "|c|d|"),
            (StartKind::Block, 0, "---"),
        ];
        assert_eq!(told.collect::<Vec<_>>(), expected);
    }
}
