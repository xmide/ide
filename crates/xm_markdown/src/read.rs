//! Reads markdown into what is drawn of it (decision-42): a flat list of blocks of text, each
//! with the lists and quotes it is in. [`crate::draw`] draws them.

use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

use gpui::SharedString;
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use xm_text::{HighlightSpan, SyntaxKind};

/// How a piece of the text of a block looks, and where it leads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Style {
    pub strong: bool,
    pub emphasis: bool,
    pub strikethrough: bool,
    pub code: bool,
    pub link: Option<Arc<str>>,
    /// What it is in the language of a block of code.
    pub syntax: Option<SyntaxKind>,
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
    /// One cell of a table. Those of a table follow each other, row by row from its header,
    /// which is row 0, and every row has the same columns.
    Cell {
        row: usize,
        column: usize,
        side: Side,
    },
}

/// The side of its column the text of a cell is at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Center,
    Right,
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
    /// What a block of code says it is written in.
    pub language: Option<SharedString>,
}

impl Block {
    /// Makes the pieces of a block of code those of its `spans`, which are in order and do
    /// not overlap, and what is between them.
    pub(crate) fn highlight(&mut self, spans: &[HighlightSpan]) {
        self.pieces.clear();
        let mut at = 0;
        let end = (self.text.len()..self.text.len(), None);
        let spans = spans
            .iter()
            .map(|span| (span.range.clone(), Some(span.kind)));
        for (range, syntax) in spans.chain([end]) {
            if at < range.start {
                self.pieces.push((at..range.start, Style::default()));
            }
            at = range.end;
            if !range.is_empty() {
                let style = Style {
                    syntax,
                    ..Style::default()
                };
                self.pieces.push((range, style));
            }
        }
    }
}

/// How many blocks, from the first of `blocks`, are the cells of one table.
pub(crate) fn table_len(blocks: &[Block]) -> usize {
    let mut cells = blocks.iter().map(|block| block.kind);
    if !matches!(cells.next(), Some(BlockKind::Cell { .. })) {
        return 0;
    }
    // Another table can come right after.
    let same = |kind: &BlockKind| match kind {
        BlockKind::Cell { row, column, .. } => (*row, *column) != (0, 0),
        _ => false,
    };
    1 + cells.take_while(same).count()
}

/// The language named after the fence of a block of code: the first word, up to what some
/// tools write after it (`rust,ignore`, `python {cmd=true}`).
fn language_of(kind: &CodeBlockKind) -> Option<SharedString> {
    let CodeBlockKind::Fenced(info) = kind else {
        return None;
    };
    let ends = |c: char| c.is_whitespace() || c == ',' || c == '{';
    let name = info.trim_start().split(ends).next()?;
    (!name.is_empty()).then(|| name.to_owned().into())
}

/// A place in the text: a block, and a byte of its text.
pub type Place = (usize, usize);

#[derive(Default)]
struct Reader {
    blocks: Vec<Block>,
    levels: Vec<Level>,
    /// The number the next item has, for each list being read. `None` for bullets.
    lists: Vec<Option<u64>>,
    /// The block being read.
    kind: Option<BlockKind>,
    language: Option<SharedString>,
    /// The table being read: the side of each column, and the next row and column.
    table: (Vec<Side>, usize, usize),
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
        let language = self.language.take();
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
            language,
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
        self.text.push_str(&harmless(text));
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
            Tag::CodeBlock(kind) => {
                self.start_block(BlockKind::Code);
                self.language = language_of(&kind);
            }
            Tag::Table(sides) => {
                let side = |side: &Alignment| match side {
                    Alignment::None | Alignment::Left => Side::Left,
                    Alignment::Center => Side::Center,
                    Alignment::Right => Side::Right,
                };
                self.table = (sides.iter().map(side).collect(), 0, 0);
            }
            Tag::TableCell => {
                let (sides, row, column) = &mut self.table;
                let cell = BlockKind::Cell {
                    row: *row,
                    column: *column,
                    side: sides.get(*column).copied().unwrap_or(Side::Left),
                };
                *column += 1;
                self.start_block(cell);
            }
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
            TagEnd::Paragraph
            | TagEnd::HtmlBlock
            | TagEnd::Heading(_)
            | TagEnd::CodeBlock
            | TagEnd::TableCell => self.end_block(),
            TagEnd::TableHead | TagEnd::TableRow => {
                let (_, row, column) = &mut self.table;
                (*row, *column) = (*row + 1, 0);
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

/// `text` with a sign for each character that is not drawn but does something: the controls, as
/// those a terminal obeys when the text is pasted there, and those that turn the direction of
/// what follows, with which a text reads as another one. The text may come from anywhere.
pub fn harmless(text: &str) -> Cow<'_, str> {
    let does = |it: char| {
        (it.is_control() && it != '\n' && it != '\t')
            || matches!(it, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    match text.contains(does) {
        true => text.replace("\r\n", "\n").replace(does, "\u{fffd}").into(),
        false => text.into(),
    }
}

/// Whether `it` is not seen, or changes how the characters around it are. As the check of
/// manifests has it (`is_hidden` in `xm_plugin_api`), with the controls and an empty Braille
/// sign.
pub fn is_hidden(it: char) -> bool {
    it.is_control()
        || matches!(
            it,
            // Joiners, fillers and the soft hyphen.
            '\u{ad}' | '\u{34f}' | '\u{115f}' | '\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{ffa0}'
            // Zero width, and those of Mongolian and Khmer.
            | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200d}'
            | '\u{2060}'..='\u{2065}' | '\u{feff}'
            // The direction of the text.
            | '\u{61c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{206f}'
            // The separators of lines and paragraphs, and those of notes in a text.
            | '\u{2028}'..='\u{2029}' | '\u{fff9}'..='\u{fffb}'
            // Variants of the character before, and tags.
            | '\u{fe00}'..='\u{fe0f}' | '\u{e0000}'..='\u{e0fff}'
        )
}

/// A text that is not Markdown, as one block.
pub(crate) fn read_plain(text: &str) -> Vec<Block> {
    let mut reader = Reader::default();
    reader.start_block(BlockKind::Paragraph);
    reader.add(text, Style::default());
    reader.end_block();
    reader.blocks
}

/// What is read beside what every Markdown has.
pub(crate) fn options() -> Options {
    Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES
}

pub(crate) fn read(source: &str) -> Vec<Block> {
    read_up_to(source, usize::MAX).unwrap_or_default()
}

/// The same, or `None` as soon as there are more than `most` blocks.
pub(crate) fn read_up_to(source: &str, most: usize) -> Option<Vec<Block>> {
    let mut reader = Reader::default();
    for event in Parser::new_ext(source, options()) {
        if reader.blocks.len() > most {
            return None;
        }
        match event {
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
    (reader.blocks.len() <= most).then_some(reader.blocks)
}

/// The text between two places, the first one first, as it is copied: plain, with the bullets
/// of the items that start in it, if there is more than one block. The cells of a table are
/// as a spreadsheet takes them: a tab between those of a row, and each row on a line.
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
            copied.push_str(match (blocks[index - 1].kind, block.kind) {
                (BlockKind::Tight, BlockKind::Tight) => "\n",
                (BlockKind::Cell { .. }, BlockKind::Cell { column, .. }) if column > 0 => "\t",
                (BlockKind::Cell { .. }, BlockKind::Cell { row, .. }) if row > 0 => "\n",
                _ => "\n\n",
            });
        }
        let in_row = matches!(block.kind, BlockKind::Cell { column, .. } if column > 0);
        if from.0 != to.0 && start == 0 && !in_row {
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
                syntax: _,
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
    fn a_block_of_code_says_its_language_and_is_cut_in_its_spans() {
        let language = |source: &str| read(source)[0].language.as_ref().map(ToString::to_string);
        for source in ["```rust\na\n```", "~~~ rust,ignore\na", "```rust {x=1}\na"] {
            assert_eq!(language(source).as_deref(), Some("rust"), "{source}");
        }
        for source in ["```\na\n```", "    a", "```{x=1}\na", "rust", "|a|\n|-|"] {
            assert_eq!(language(source), None, "{source}");
        }
        // It is not that of the next block.
        assert_eq!(read("```rust\n```\na")[1].language, None);

        let mut block = read("```rust\nlet a = 1;\n```").remove(0);
        let cut = |block: &Block| {
            let piece = |(range, style): &(Range<usize>, Style)| {
                (block.text[range.clone()].to_owned(), style.syntax)
            };
            block.pieces.iter().map(piece).collect::<Vec<_>>()
        };
        let piece = |text: &str, syntax| (text.to_owned(), syntax);
        let (keyword, number) = (SyntaxKind::Keyword, SyntaxKind::Number);
        let spans = [
            HighlightSpan::new(0..3, keyword),
            HighlightSpan::new(8..9, number),
        ];
        block.highlight(&spans);
        assert_eq!(
            cut(&block),
            [
                piece("let", Some(keyword)),
                piece(" a = ", None),
                piece("1", Some(number)),
                piece(";", None)
            ]
        );
        block.highlight(&[]);
        assert_eq!(cut(&block), [piece("let a = 1;", None)]);
    }

    #[test]
    fn html_and_images_are_text() {
        assert_eq!(
            outline("<b>x</b> ![a plot](p.png)\n\n<script>\nf()\n</script>"),
            [
                "Paragraph <b>x</b> a plot",
                "Paragraph <script>\nf()\n</script>",
            ]
        );
        assert_eq!(read(""), []);
    }

    #[test]
    fn what_does_something_without_being_drawn_is_a_sign() {
        // Also when it is written as an entity.
        let source = "a\u{1b}[2J &#x202e;b `c\0`\n\n```\n\td\u{7}\n```";
        assert_eq!(
            outline(source),
            [
                "Paragraph a\u{fffd}[2J \u{fffd}b c\u{fffd}",
                "Code \td\u{fffd}"
            ]
        );
        // What is written with several characters stays.
        let whole = "e\u{301} \u{1f469}\u{200d}\u{1f4bb} \u{5e9}\u{200f}";
        assert_eq!(harmless(whole), whole);
    }

    #[test]
    fn a_text_that_is_not_markdown_is_one_block_as_it_is() {
        let blocks = read_plain("# a\r\n\n- `b`\u{202e}\n");
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].text.as_ref(), "# a\n\n- `b`\u{fffd}");
        assert_eq!(blocks[0].pieces, [(0..13, Style::default())]);
        assert_eq!(read_plain("").len(), 1);
    }

    #[test]
    fn a_table_is_read_and_copied_by_its_cells() {
        let table = "| a | *b* | c |\n|---|:-:|--:|\n| `1` | [2](x) |\n| | x \\| y | 3 | 4 |\n";
        let blocks = read(&format!(
            "- in\n\n  {}\n{table}\nEnd",
            table.replace('\n', "\n  ")
        ));
        // Every row has the columns of the header, with nothing in those that are missing.
        assert_eq!([1, 10].map(|at| table_len(&blocks[at..])), [9, 9]);
        assert_eq!([0, 19, 20].map(|at| table_len(&blocks[at..])), [0; 3]);
        let cells = blocks[10..19].iter().map(|block| match block.kind {
            BlockKind::Cell { row, column, side } => (row, column, side, block.text.as_ref()),
            other => panic!("{other:?}"),
        });
        use Side::*;
        assert_eq!(
            cells.collect::<Vec<_>>(),
            [
                (0, 0, Left, "a"),
                (0, 1, Center, "b"),
                (0, 2, Right, "c"),
                (1, 0, Left, "1"),
                (1, 1, Center, "2"),
                (1, 2, Right, ""),
                (2, 0, Left, ""),
                (2, 1, Center, "x | y"),
                (2, 2, Right, "3"),
            ]
        );
        assert!(blocks[11].pieces[0].1.emphasis && blocks[13].pieces[0].1.code);
        assert_eq!(blocks[14].pieces[0].1.link.as_deref(), Some("x"));

        // From inside a row to inside another, and all of it, with the list one is in.
        assert_eq!(text_between(&blocks, (11, 0), (14, 1)), "b\tc\n1\t2");
        let copied = "a\tb\tc\n1\t2\t\n\tx | y\t3";
        assert_eq!(
            text_between(&blocks, (0, 0), (19, 3)),
            format!(
                "• in\n\n  {}\n\n{copied}\n\nEnd",
                copied.replace('\n', "\n  ")
            )
        );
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
