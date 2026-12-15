//! Reads markdown into what is drawn of it (decision-42): a flat list of blocks of text, each
//! with the lists and quotes it is in. [`crate::markdown_view`] draws them.

use std::ops::Range;
use std::sync::Arc;

use gpui::SharedString;
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// How a piece of the text of a block looks, and where it leads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Style {
    pub strong: bool,
    pub emphasis: bool,
    pub strikethrough: bool,
    pub code: bool,
    pub link: Option<Arc<str>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlockKind {
    Paragraph,
    /// The text of a list item with nothing between it and the next.
    Tight,
    /// From 1, the largest, to 6.
    Heading(u8),
    Code,
    /// A line across, without text.
    Rule,
}

/// What a block is inside of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Level {
    Quote,
    /// A list item, with its bullet or number in the first block of it.
    Item(Option<SharedString>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Block {
    pub kind: BlockKind,
    /// From the outside in.
    pub levels: Vec<Level>,
    pub text: SharedString,
    /// Pieces that follow each other and cover the text.
    pub pieces: Vec<(Range<usize>, Style)>,
}

/// A place in the text: a block, and a byte of its text.
pub(crate) type Place = (usize, usize);

#[derive(Default)]
struct Reader {
    blocks: Vec<Block>,
    levels: Vec<Level>,
    /// The number the next item has, for each list being read. `None` for bullets.
    lists: Vec<Option<u64>>,
    /// The block being read.
    kind: Option<BlockKind>,
    text: String,
    pieces: Vec<(Range<usize>, Style)>,
    /// How the text read next looks: one for each mark it is inside of, the last in force.
    styles: Vec<Style>,
}

impl Reader {
    /// The block being read is over.
    fn end_block(&mut self) {
        let text = std::mem::take(&mut self.text);
        let mut pieces = std::mem::take(&mut self.pieces);
        let Some(kind) = self.kind.take() else {
            return;
        };
        // Code and HTML end with the end of their last line.
        let text = text.trim_end_matches('\n');
        pieces.retain(|(range, _)| range.start < text.len());
        if let Some((range, _)) = pieces.last_mut() {
            range.end = range.end.min(text.len());
        }
        self.blocks.push(Block {
            kind,
            levels: self.levels.clone(),
            text: SharedString::from(text.to_owned()),
            pieces,
        });
        for level in &mut self.levels {
            if let Level::Item(marker) = level {
                *marker = None;
            }
        }
    }

    fn start_block(&mut self, kind: BlockKind) {
        self.end_block();
        self.kind = Some(kind);
    }

    fn add(&mut self, text: &str, style: Style) {
        // Text without a block of its own is that of an item of a tight list.
        self.kind.get_or_insert(BlockKind::Tight);
        let start = self.text.len();
        self.text.push_str(text);
        let end = self.text.len();
        match self.pieces.last_mut() {
            Some((range, last)) if *last == style => range.end = end,
            _ if start == end => {}
            _ => self.pieces.push((start..end, style)),
        }
    }

    fn style(&self) -> Style {
        self.styles.last().cloned().unwrap_or_default()
    }

    /// The text read next looks as it did, with a change.
    fn mark(&mut self, change: impl FnOnce(&mut Style)) {
        let mut style = self.style();
        change(&mut style);
        self.styles.push(style);
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph | Tag::HtmlBlock => self.start_block(BlockKind::Paragraph),
            Tag::Heading { level, .. } => self.start_block(BlockKind::Heading(match level {
                HeadingLevel::H1 => 1,
                HeadingLevel::H2 => 2,
                HeadingLevel::H3 => 3,
                HeadingLevel::H4 => 4,
                HeadingLevel::H5 => 5,
                HeadingLevel::H6 => 6,
            })),
            Tag::CodeBlock(_) => self.start_block(BlockKind::Code),
            Tag::BlockQuote(_) => {
                self.end_block();
                self.levels.push(Level::Quote);
            }
            Tag::List(first) => {
                self.end_block();
                self.lists.push(first);
            }
            Tag::Item => {
                self.end_block();
                let marker = match self.lists.last_mut() {
                    Some(Some(number)) => {
                        *number += 1;
                        format!("{}.", *number - 1).into()
                    }
                    _ => "•".into(),
                };
                self.levels.push(Level::Item(Some(marker)));
            }
            Tag::Strong => self.mark(|style| style.strong = true),
            // An image is not fetched: its alternative text is in its place.
            Tag::Emphasis | Tag::Image { .. } => self.mark(|style| style.emphasis = true),
            Tag::Strikethrough => self.mark(|style| style.strikethrough = true),
            Tag::Link { dest_url, .. } => self.mark(|style| {
                style.link = (!dest_url.is_empty()).then(|| Arc::from(&*dest_url));
            }),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::HtmlBlock | TagEnd::Heading(_) | TagEnd::CodeBlock => {
                self.end_block();
            }
            TagEnd::List(_) => {
                self.end_block();
                self.lists.pop();
            }
            TagEnd::BlockQuote(_) => {
                self.end_block();
                self.levels.pop();
            }
            TagEnd::Item => {
                // One with nothing in it still has its bullet.
                if matches!(self.levels.last(), Some(Level::Item(Some(_)))) {
                    self.kind.get_or_insert(BlockKind::Tight);
                }
                self.end_block();
                self.levels.pop();
            }
            TagEnd::Strong
            | TagEnd::Emphasis
            | TagEnd::Image
            | TagEnd::Strikethrough
            | TagEnd::Link => {
                self.styles.pop();
            }
            _ => {}
        }
    }
}

pub(crate) fn read(source: &str) -> Vec<Block> {
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES;
    let mut reader = Reader::default();
    let mut events = Parser::new_ext(source, options).into_offset_iter();
    while let Some((event, range)) = events.next() {
        match event {
            // As it is written.
            Event::Start(Tag::Table(_)) => {
                reader.start_block(BlockKind::Code);
                reader.add(&source[range], Style::default());
                reader.end_block();
                events.find(|(event, _)| matches!(event, Event::End(TagEnd::Table)));
            }
            Event::Start(tag) => reader.start(tag),
            Event::End(tag) => reader.end(tag),
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                reader.add(&text, reader.style());
            }
            Event::Code(text) => {
                let code = true;
                let style = Style {
                    code,
                    ..reader.style()
                };
                reader.add(&text, style);
            }
            Event::SoftBreak => reader.add(" ", reader.style()),
            Event::HardBreak => reader.add("\n", reader.style()),
            Event::Rule => {
                reader.start_block(BlockKind::Rule);
                reader.end_block();
            }
            Event::TaskListMarker(done) => {
                if let Some(Level::Item(marker)) = reader.levels.last_mut() {
                    *marker = Some(if done { "☑" } else { "☐" }.into());
                }
            }
            _ => {}
        }
    }
    reader.end_block();
    reader.blocks
}

/// The text between two places, the first one first, as it is copied: plain, with the bullets
/// of the items that start in it, if there is more than one block.
pub(crate) fn text_between(blocks: &[Block], from: Place, to: Place) -> String {
    let mut copied = String::new();
    for (index, block) in blocks.iter().enumerate().take(to.0 + 1).skip(from.0) {
        let start = if index == from.0 { from.1 } else { 0 };
        let end = if index == to.0 {
            to.1
        } else {
            block.text.len()
        };
        if index > from.0 {
            let tight = [&blocks[index - 1], block].map(|block| block.kind == BlockKind::Tight);
            copied.push_str(if tight == [true, true] { "\n" } else { "\n\n" });
        }
        if from.0 != to.0 && start == 0 {
            for level in &block.levels {
                match level {
                    Level::Quote => {}
                    Level::Item(None) => copied.push_str("  "),
                    Level::Item(Some(marker)) => {
                        copied.push_str(marker);
                        copied.push(' ');
                    }
                }
            }
        }
        copied.push_str(&block.text[start..end]);
    }
    copied
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The blocks, each as a line: its kind, what it is in, and its text.
    fn outline(source: &str) -> Vec<String> {
        let level = |level: &Level| match level {
            Level::Quote => "> ".to_owned(),
            Level::Item(None) => "_ ".to_owned(),
            Level::Item(Some(marker)) => format!("{marker} "),
        };
        let line = |block: &Block| {
            let levels: String = block.levels.iter().map(level).collect();
            format!("{:?} {levels}{}", block.kind, block.text)
        };
        read(source).iter().map(line).collect()
    }

    #[test]
    fn blocks_are_read_with_the_lists_and_quotes_they_are_in() {
        let source = "# Title\n\nOne\nline\\\nand another\n\n- a\n  1. b\n  2. c\n- [x] done\n-\n\n\
                      > quoted\n>\n> - in it\n\n---\n\n```rust\nfn f() {}\n\n// end\n```\n\n\
                      3. loose\n\n   more\n\n4. next\n";
        assert_eq!(
            outline(source),
            [
                "Heading(1) Title",
                "Paragraph One line\nand another",
                "Tight • a",
                "Tight _ 1. b",
                "Tight _ 2. c",
                "Tight ☑ done",
                "Tight • ",
                "Paragraph > quoted",
                "Tight > • in it",
                "Rule ",
                "Code fn f() {}\n\n// end",
                "Paragraph 3. loose",
                "Paragraph _ more",
                "Paragraph 4. next",
            ]
        );
    }

    #[test]
    fn marks_inside_a_text_give_its_pieces() {
        let blocks = read("a **b *c*** ~~d~~ `e` [f **g**](x.md)");
        let pieces = blocks[0].pieces.iter().map(|(range, style)| {
            let Style {
                strong,
                emphasis,
                strikethrough,
                code,
                link,
            } = style;
            let marks = [
                (*strong, 's'),
                (*emphasis, 'e'),
                (*strikethrough, 'd'),
                (*code, 'c'),
            ];
            let marks: String = marks
                .iter()
                .filter(|mark| mark.0)
                .map(|mark| mark.1)
                .collect();
            let link = link.as_deref().unwrap_or_default();
            format!("{}|{marks}|{link}", &blocks[0].text[range.clone()])
        });
        assert_eq!(
            pieces.collect::<Vec<_>>(),
            [
                "a ||", "b |s|", "c|se|", " ||", "d|d|", " ||", "e|c|", " ||", "f ||x.md",
                "g|s|x.md"
            ]
        );
    }

    #[test]
    fn html_images_and_tables_are_text() {
        assert_eq!(
            outline(
                "<b>x</b> ![a plot](p.png)\n\n<script>\nf()\n</script>\n\n| a | b |\n|--|--|\n| 1 | 2 |"
            ),
            [
                "Paragraph <b>x</b> a plot",
                "Paragraph <script>\nf()\n</script>",
                "Code | a | b |\n|--|--|\n| 1 | 2 |",
            ]
        );
        assert_eq!(read(""), []);
    }

    #[test]
    fn the_text_is_copied_plain_with_the_bullets_of_whole_items() {
        let blocks = read("Some **bold** text\n\n- one\n- two\n  - three\n\nEnd");
        assert_eq!(text_between(&blocks, (0, 5), (0, 9)), "bold");
        assert_eq!(text_between(&blocks, (1, 0), (1, 3)), "one");
        assert_eq!(
            text_between(&blocks, (0, 10), (4, 3)),
            "text\n\n• one\n• two\n  • three\n\nEnd"
        );
    }
}
