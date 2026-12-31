//! Draws the blocks of a text, and finds what is under a point of them.

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, AnyView, App, Bounds, Context, Font, FontStyle, FontWeight, Global, Hsla, Pixels,
    Point, SharedString, StrikethroughStyle, StyledText, TextLayout, TextRun, UnderlineStyle,
    Window, div, font, point, prelude::*, px,
};
use xm_text::HighlightSpan;
use xm_theme::ThemeColors;
use xm_unseen::is_unseen;

use crate::read::{
    Block, BlockKind, Level, Place, Style, read, read_plain, read_up_to, table_len, text_between,
};
use crate::table::{Cell, Table};

/// How much larger than the text around them headings are, by their level.
const HEADING_SIZES: [f32; 6] = [1.7, 1.4, 1.2, 1.1, 1.0, 1.0];
/// How far in the text of a list item starts.
const ITEM_INDENT: Pixels = px(22.0);
/// Lists and quotes further in than this are drawn as deep as this.
const MAX_LEVELS: usize = 12;

/// Says what the pieces of a code are. On any thread: a long code takes a while.
pub type Highlight = Arc<dyn Fn(&str) -> Vec<HighlightSpan> + Send + Sync>;

/// Gives what says the pieces of a code in the language with this name, or `None` if it does
/// not know the language, or not yet: it may start finding out. A GPUI global, set
/// by whoever knows languages, and set again when the answers may be others: what shows a
/// [`Markdown`] observes it, and then calls [`Markdown::highlight_again`]. Without it, blocks
/// of code have one colour.
pub struct CodeHighlighter(pub fn(&str, &mut App) -> Option<Highlight>);

impl Global for CodeHighlighter {}

/// What a text is drawn with.
pub struct Look<'a> {
    /// The font of the text around it.
    pub font: &'a Font,
    /// The family of the font of code.
    pub code_font: SharedString,
    /// The size of a paragraph. Headings are larger.
    pub size: Pixels,
    pub colors: &'a ThemeColors,
}

/// A text that was read, to be drawn as many times as needed. Cheap to clone.
#[derive(Clone, PartialEq)]
pub struct Markdown {
    blocks: Rc<[Block]>,
}

impl Markdown {
    /// Reads `source`. Its blocks of code are highlighted if [`CodeHighlighter`] knows their
    /// language.
    pub fn new(source: &str, cx: &mut App) -> Self {
        let blocks = read_highlighted(source, cx).into();
        Self { blocks }
    }

    /// The same, or `None` if it has more than `most` blocks, each cell of a table being one:
    /// all are drawn, and a few letters can make a great many.
    pub fn up_to(most: usize, source: &str, cx: &mut App) -> Option<Self> {
        let mut blocks = read_up_to(source, most)?;
        highlight(&mut blocks, cx);
        let blocks = blocks.into();
        Some(Self { blocks })
    }

    /// A text that is not Markdown, drawn and selected as one that is: a paragraph, with its
    /// lines as they are.
    pub fn plain(text: &str) -> Self {
        let blocks = read_plain(text).into();
        Self { blocks }
    }

    /// Highlights the blocks of code as [`CodeHighlighter`] says now. Returns whether any of
    /// them changed. The text and the places in it are the same.
    pub fn highlight_again(&mut self, cx: &mut App) -> bool {
        if self.blocks.iter().all(|block| block.language.is_none()) {
            return false;
        }
        let mut blocks = self.blocks.to_vec();
        highlight(&mut blocks, cx);
        let is_changed = *blocks != *self.blocks;
        if is_changed {
            self.blocks = blocks.into();
        }
        is_changed
    }

    /// The end of the text; it starts at `(0, 0)`. `None` if there is no text.
    pub fn end(&self) -> Option<Place> {
        let last = self.blocks.last()?;
        Some((self.blocks.len() - 1, last.text.len()))
    }

    /// The place of this text that is nearest to one of another version of it. `None` if there
    /// is no text.
    pub fn nearest(&self, place: Place) -> Option<Place> {
        let end = self.end()?;
        let (block, mut at) = place.min(end);
        let text = &self.blocks[block].text;
        at = at.min(text.len());
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        Some((block, at))
    }

    /// How many letters are before a place, without the white space, which is not the same when
    /// a text is read in parts. `None` if the place is not in it.
    pub fn letters_before(&self, place: Place) -> Option<usize> {
        let part = self.blocks.get(place.0)?.text.get(..place.1)?;
        let before = self.blocks[..place.0].iter().map(|it| letters(&it.text));
        Some(before.sum::<usize>() + letters(part))
    }

    /// The place with so many letters before it: right after the last of them, or with
    /// `is_first` right before the next one. If it is not in this text, how many this has.
    pub fn place_after(&self, count: usize, is_first: bool) -> Result<Place, usize> {
        let mut before = 0;
        for (index, block) in self.blocks.iter().enumerate() {
            for (at, it) in block.text.char_indices() {
                if it.is_whitespace() {
                    continue;
                }
                if is_first && before == count {
                    return Ok((index, at));
                }
                before += 1;
                if !is_first && before >= count {
                    let end = at + it.len_utf8();
                    return Ok((index, if count == 0 { at } else { end }));
                }
            }
        }
        Err(before)
    }

    /// The links, from the first to the last.
    pub fn links(&self) -> Vec<Link> {
        let mut links: Vec<Link> = Vec::new();
        for (block, it) in self.blocks.iter().enumerate() {
            for (range, style) in &it.pieces {
                let Some(target) = &style.link else {
                    continue;
                };
                match links.last_mut() {
                    // A piece of it looks otherwise.
                    Some(last)
                        if (last.block, last.range.end) == (block, range.start)
                            && Arc::ptr_eq(&last.target, target) =>
                    {
                        last.range.end = range.end;
                    }
                    _ => links.push(Link {
                        block,
                        range: range.clone(),
                        target: target.clone(),
                    }),
                }
            }
        }
        links
    }

    /// The text between two places, the first one first, as it is copied: plain, with the
    /// bullets of the items that start in it, if there is more than one block.
    pub fn text_between(&self, from: Place, to: Place) -> String {
        text_between(&self.blocks, from, to)
    }

    /// The blocks, to go one under the other, with the text between two places marked as
    /// selected, the first one first. And what finds the text under a point, once they have
    /// been drawn.
    pub fn draw(&self, selected: Option<(Place, Place)>, look: &Look) -> (Vec<AnyElement>, Shown) {
        let mut layouts = Vec::with_capacity(self.blocks.len());
        let mut text_of = |index: usize| {
            let block: &Block = &self.blocks[index];
            let selected = selected.and_then(|(from, to)| {
                let start = if index == from.0 { from.1 } else { 0 };
                let end = if index == to.0 {
                    to.1
                } else {
                    block.text.len()
                };
                (from.0 <= index && index <= to.0).then_some(start..end)
            });
            let runs = runs(block, selected, look);
            let text = StyledText::new(block.text.clone()).with_runs(runs.clone());
            layouts.push(text.layout().clone());
            (text, runs)
        };
        let mut drawn = Vec::with_capacity(self.blocks.len());
        let mut index = 0;
        while let Some(block) = self.blocks.get(index) {
            let cells = index..index + table_len(&self.blocks[index..]);
            if !cells.is_empty() {
                index = cells.end;
                let cell = |index: usize| {
                    let (text, runs) = text_of(index);
                    Cell::new(&self.blocks[index], text, runs)
                };
                let table = Table {
                    cells: cells.map(cell).collect(),
                    size: look.size,
                    border: look.colors.border,
                    header: code_background(look.colors),
                };
                drawn.push(draw_in_levels(block, table, px(9.0), look));
                continue;
            }
            let (text, _) = text_of(index);
            index += 1;
            let next = self.blocks.get(index).map(|next| next.kind);
            let is_close = (block.kind, next) == (BlockKind::Tight, Some(BlockKind::Tight));
            let space = if is_close { px(3.0) } else { px(9.0) };
            drawn.push(draw_block(block, text, space, look));
        }
        let blocks = self.blocks.clone();
        (drawn, Shown { blocks, layouts })
    }
}

fn letters(text: &str) -> usize {
    text.chars().filter(|it| !it.is_whitespace()).count()
}

/// The blocks of a text, with those of code highlighted if their language is known.
fn read_highlighted(source: &str, cx: &mut App) -> Vec<Block> {
    let mut blocks = read(source);
    highlight(&mut blocks, cx);
    blocks
}

/// Highlights the blocks of code whose language is known, and leaves the others plain.
fn highlight(blocks: &mut [Block], cx: &mut App) {
    let highlighter = cx.try_global::<CodeHighlighter>().map(|it| it.0);
    for block in blocks {
        if let Some(language) = &block.language {
            let highlight = highlighter.and_then(|highlighter| highlighter(language, cx));
            let spans = highlight.map(|highlight| highlight(&block.text));
            block.highlight(&spans.unwrap_or_default());
        }
    }
}

/// A block that is not of a table.
fn draw_block(block: &Block, text: StyledText, space: Pixels, look: &Look) -> AnyElement {
    let colors = look.colors;
    let content = match block.kind {
        BlockKind::Rule => {
            // Its text, which is empty, keeps the place of the block in the selection.
            let line = div().absolute().top_1_2().left_0().right_0().h(px(1.0));
            let place = div().relative().child(text);
            place.child(line.bg(colors.border))
        }
        BlockKind::Code => div()
            .px_2()
            .py_1()
            .rounded(xm_theme::CONTROL_RADIUS)
            .bg(code_background(colors))
            .child(text),
        _ => div().child(text),
    };
    draw_in_levels(block, content, space, look)
}

/// What is drawn of a block, with the bars of the quotes and the bullets of the lists it is
/// in. The `space` after it is inside it, so the bar of a quote has no gaps.
fn draw_in_levels(
    block: &Block,
    content: impl IntoElement,
    space: Pixels,
    look: &Look,
) -> AnyElement {
    let colors = look.colors;
    let size = match block.kind {
        BlockKind::Heading(level) => HEADING_SIZES[usize::from(level) - 1],
        _ => 1.0,
    };
    let levels = block.levels.iter().take(MAX_LEVELS).map(|level| {
        let level_of = div().flex_none();
        match level {
            Level::Quote => level_of.w(px(3.0)).mr(px(10.0)).bg(colors.border),
            Level::Item(marker) => level_of
                .min_w(ITEM_INDENT)
                .pr(px(6.0))
                .text_color(colors.text_muted)
                .children(marker.clone()),
        }
    });
    div()
        .flex()
        .flex_row()
        .min_w_0()
        .text_size(look.size * size)
        .children(levels)
        // A column, so that the content is as wide as the row: as a plain child it was laid
        // out wider in a popup, whose width comes from its longest line.
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .pb(space)
                .child(content),
        )
        .into_any_element()
}

/// A link, and where its text is.
pub struct Link {
    block: usize,
    range: Range<usize>,
    pub target: Arc<str>,
}

/// A text as it is on screen, to find what is under the pointer.
pub struct Shown {
    blocks: Rc<[Block]>,
    layouts: Vec<TextLayout>,
}

impl Shown {
    /// The place in the text nearest to a point.
    pub fn place_at(&self, point: Point<Pixels>) -> Option<Place> {
        let below = |layout: &TextLayout| point.y < layout.bounds().bottom();
        let Some(index) = self.layouts.iter().position(below) else {
            let last = self.blocks.len().checked_sub(1)?;
            return Some((last, self.blocks[last].text.len()));
        };
        let index = self.nearest_of_row(index, point.x);
        let (layout, text) = (&self.layouts[index], &self.blocks[index].text);
        let at = match layout.index_for_position(point) {
            Err(nearest) => nearest.min(text.len()),
            // The side of the character that is nearer.
            Ok(at) => {
                let next = at + text[at..].chars().next().map_or(0, char::len_utf8);
                let sides = [at, next].map(|side| layout.position_for_index(side));
                match sides {
                    [Some(left), Some(right)]
                        if left.y == right.y && point.x > (left.x + right.x) / 2.0 =>
                    {
                        next
                    }
                    _ => at,
                }
            }
        };
        Some((index, at))
    }

    /// The cell nearest to `x` in the row of the cell at `index`. Any other block is alone.
    fn nearest_of_row(&self, index: usize, x: Pixels) -> usize {
        let row_of = |index: usize| match self.blocks.get(index)?.kind {
            BlockKind::Cell { row, column, .. } => Some((row, column)),
            _ => None,
        };
        let Some((row, column)) = row_of(index) else {
            return index;
        };
        let first = index - column;
        let cells = (first..).take_while(|at| row_of(*at) == Some((row, at - first)));
        let away = |index: &usize| {
            let bounds = self.layouts[*index].bounds();
            (bounds.left() - x).max(x - bounds.right()).max(px(0.0))
        };
        let nearest = cells.min_by_key(away);
        nearest.unwrap_or(index)
    }

    /// Where a link is, line by line.
    pub fn lines_of(&self, link: &Link) -> Vec<Bounds<Pixels>> {
        let (layout, text) = (&self.layouts[link.block], &self.blocks[link.block].text);
        let mut lines: Vec<Bounds<Pixels>> = Vec::new();
        for (at, it) in text[link.range.clone()].char_indices() {
            let from = link.range.start + at;
            let ends = [from, from + it.len_utf8()].map(|it| layout.position_for_index(it));
            let [Some(mut from), Some(to)] = ends else {
                continue;
            };
            if from.y != to.y {
                // The first letter of a line is said to be after the last of the one before.
                from = point(layout.bounds().left(), to.y);
            }
            let to = point(to.x, to.y + layout.line_height());
            match lines.last_mut().filter(|it| it.top() == from.y) {
                Some(line) => *line = Bounds::from_corners(line.origin, to),
                None => lines.push(Bounds::from_corners(from, to)),
            }
        }
        lines
    }

    /// The link whose text is at a point.
    pub fn link_at(&self, point: Point<Pixels>) -> Option<Arc<str>> {
        let mut blocks = self.blocks.iter().zip(&self.layouts);
        let (block, layout) = blocks.find(|(_, layout)| layout.bounds().contains(&point))?;
        let at = layout.index_for_position(point).ok()?;
        let mut pieces = block.pieces.iter();
        pieces
            .find(|(range, _)| range.contains(&at))?
            .1
            .link
            .clone()
    }
}

/// Shows where a link leads.
struct LinkTarget(SharedString);

impl Render for LinkTarget {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        xm_theme::tooltip(cx)
            .max_w(px(480.0))
            .text_sm()
            .debug_selector(|| format!("link-target-{}", self.0))
            .child(self.0.clone())
    }
}

/// How much of where a link leads is shown, in letters. No address that is meant to be read is
/// longer.
const TARGET_LENGTH: usize = 1000;

/// Where a link leads, as it is shown: with a sign for each character that is not seen, as an
/// address with one is not the one it reads as.
pub fn shown_target(target: &str) -> SharedString {
    let letters = target.chars().take(TARGET_LENGTH);
    let letters = letters.map(|it| if is_unseen(it) { '\u{fffd}' } else { it });
    let more = target.chars().nth(TARGET_LENGTH).map(|_| '\u{2026}');
    letters.chain(more).collect::<String>().into()
}

/// The tooltip of a link: where it leads, as its text can say anything.
pub fn link_tooltip(target: Arc<str>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let target = shown_target(&target);
    move |_, cx| cx.new(|_| LinkTarget(target.clone())).into()
}

/// Whether a link is one the system opens. Any other is for whoever shows the text: it may
/// come from anywhere, and other schemes can start other programs.
pub fn is_for_the_system(target: &str) -> bool {
    let scheme = target.split_once(':').map(|(scheme, _)| scheme);
    let known = ["http", "https", "mailto"];
    scheme.is_some_and(|scheme| known.iter().any(|known| scheme.eq_ignore_ascii_case(known)))
}

/// Behind code. Seen on any background of the theme, which a view can be on several of.
fn code_background(colors: &ThemeColors) -> Hsla {
    colors.text.opacity(0.1)
}

/// How each piece of a block's text is drawn, with the selected part marked.
fn runs(block: &Block, selected: Option<Range<usize>>, look: &Look) -> Vec<TextRun> {
    let colors = look.colors;
    let is_code = block.kind == BlockKind::Code;
    let is_quote = block.levels.contains(&Level::Quote);
    let selected = selected.unwrap_or(0..0);
    let mut runs = Vec::new();
    for (range, style) in &block.pieces {
        let Style {
            strong,
            emphasis,
            strikethrough,
            code,
            link,
            syntax,
        } = style;
        let color = match (link, syntax) {
            (Some(_), _) => colors.accent,
            (None, Some(kind)) => colors.syntax.color(*kind),
            (None, None) if is_quote => colors.text_muted,
            (None, None) => colors.text,
        };
        let mut font = match is_code || *code {
            true => font(look.code_font.clone()),
            false => look.font.clone(),
        };
        let bold = matches!(
            block.kind,
            BlockKind::Heading(_) | BlockKind::Cell { row: 0, .. }
        );
        if *strong || bold {
            font.weight = FontWeight::BOLD;
        }
        if *emphasis {
            font.style = FontStyle::Italic;
        }
        let cut = |at: usize| at.clamp(range.start, range.end);
        let (from, to) = (cut(selected.start), cut(selected.end));
        for (part, is_selected) in [
            (range.start..from, false),
            (from..to, true),
            (to..range.end, false),
        ] {
            if part.is_empty() {
                continue;
            }
            let background = code.then_some(code_background(colors));
            runs.push(TextRun {
                len: part.len(),
                font: font.clone(),
                color,
                background_color: match is_selected {
                    true => Some(colors.editor_selection),
                    false => background,
                },
                underline: link.is_some().then_some(UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(color),
                    wavy: false,
                }),
                strikethrough: strikethrough.then_some(StrikethroughStyle {
                    thickness: px(1.0),
                    color: Some(color),
                }),
            });
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use xm_text::SyntaxKind;

    use super::*;

    fn look<'a>(font: &'a Font, colors: &'a ThemeColors) -> Look<'a> {
        Look {
            font,
            code_font: "Code".into(),
            size: px(16.0),
            colors,
        }
    }

    #[test]
    fn the_target_of_a_link_is_shown_without_hidden_characters_and_not_all_if_long() {
        let hidden = [
            "\u{200b}",
            "\u{ad}",
            "\u{2028}",
            "\u{200e}",
            "\u{61c}",
            "\u{e0041}",
        ];
        for it in hidden
            .into_iter()
            .chain(["\u{202e}", "\u{200d}", "\u{7}", "\n", "\u{a0}"])
        {
            let shown = shown_target(&format!("https://a{it}.example"));
            assert_eq!(shown, "https://a\u{fffd}.example", "{it:?}");
        }
        let whole = "https://\u{e9}.example/a?b=c#d";
        assert_eq!(shown_target(whole), whole);
        let whole = "\u{e9}".repeat(TARGET_LENGTH);
        assert_eq!(shown_target(&whole), whole);
        assert_eq!(
            shown_target(&format!("{whole}ab")),
            format!("{whole}\u{2026}")
        );
    }

    #[gpui::test]
    fn a_text_with_too_many_blocks_is_not_read(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let table = "|a|b|\n|-|-|\n|c|d|\n";
            assert!(Markdown::up_to(4, table, cx) == Some(Markdown::new(table, cx)));
            assert!(Markdown::up_to(3, table, cx).is_none());
            assert!(Markdown::up_to(0, "a", cx).is_none());
        });
    }

    #[gpui::test]
    fn pieces_are_drawn_in_the_colours_of_the_theme(cx: &mut TestAppContext) {
        cx.update(xm_theme::init);
        let colors = cx.update(|cx| xm_theme::colors(cx));
        let drawn = |source: &str, selected| {
            runs(&read(source)[0], selected, &look(&font("Base"), &colors))
        };
        let heading = drawn("# Title", None);
        assert_eq!(heading[0].font.weight, FontWeight::BOLD);
        assert_eq!(heading[0].color, colors.text);
        let link = &drawn("[a](b)", None)[0];
        assert_eq!(
            (link.color, link.underline.is_some()),
            (colors.accent, true)
        );
        assert_eq!(drawn("> said", None)[0].color, colors.text_muted);
        let code = &drawn("`a`", None)[0];
        assert_eq!(code.font.family, "Code");
        assert_eq!(code.background_color, Some(code_background(&colors)));
        assert_eq!(drawn("```\na\n```", None)[0].font.family, "Code");
        // Code in a language that is known, in the colours of the editor.
        cx.update(|cx| {
            cx.set_global(CodeHighlighter(|language, _| {
                let all_but_one = |code: &str| 0..code.len() - 1;
                (language == "known").then(|| -> Highlight {
                    Arc::new(move |code| {
                        vec![HighlightSpan::new(all_but_one(code), SyntaxKind::Keyword)]
                    })
                })
            }));
        });
        let code = |language: &str| {
            let source = format!("> ```{language}\n> abc\n> ```");
            let blocks = cx.update(|cx| read_highlighted(&source, cx));
            let runs = runs(&blocks[0], Some(0..1), &look(&font("Base"), &colors));
            let part = |run: &TextRun| (run.len, run.color, run.background_color.is_some());
            assert!(runs.iter().all(|run| run.font.family == "Code"));
            runs.iter().map(part).collect::<Vec<_>>()
        };
        let (keyword, rest) = (colors.syntax.color(SyntaxKind::Keyword), colors.text_muted);
        let expected = [(1, keyword, true), (1, keyword, false), (1, rest, false)];
        assert_eq!(code("known"), expected);
        for other in ["other", ""] {
            assert_eq!(code(other), [(1, rest, true), (2, rest, false)]);
        }
        // The same text, when what is known of languages is another.
        cx.update(|cx| {
            let source = "a\n\n```late\nabc\n```\n\n```\nabc\n```";
            let mut text = Markdown::new(source, cx);
            let plain = text.clone();
            assert!(*plain.blocks == *read(source));
            assert!(!text.highlight_again(cx) && text == plain);
            cx.set_global(CodeHighlighter(|language, _| {
                (language == "late").then(|| -> Highlight {
                    Arc::new(|_| vec![HighlightSpan::new(0..1, SyntaxKind::Keyword)])
                })
            }));
            assert!(text.highlight_again(cx) && text != plain);
            assert_eq!(text.end(), plain.end());
            assert!(!text.highlight_again(cx));
            cx.remove_global::<CodeHighlighter>();
            assert!(text.highlight_again(cx) && text == plain);
        });
        // A place in what was there before, in what is there now.
        let text = cx.update(|cx| Markdown::new("ab\n\nc\u{e9}", cx));
        let nearest = |place| text.nearest(place).unwrap();
        let places = [(0, 1), (0, 9), (1, 2), (1, 9), (7, 0)].map(nearest);
        assert_eq!(places, [(0, 1), (0, 2), (1, 1), (1, 3), (1, 3)]);
        // Of `ab`, `c` and an e with an accent.
        let letters = [(0, 0), (0, 2), (1, 1), (1, 3)].map(|it| text.letters_before(it));
        assert_eq!(letters, [Some(0), Some(2), Some(3), Some(4)]);
        assert_eq!(text.letters_before((7, 0)), None);
        assert_eq!(text.place_after(2, true), Ok((1, 0)));
        assert_eq!(text.place_after(2, false), Ok((0, 2)));
        assert_eq!(text.place_after(4, false), Ok((1, 3)));
        assert_eq!(text.place_after(4, true), Err(4));
        // What is selected, across two pieces.
        let parts = drawn("ab*cd*", Some(1..3));
        let parts = parts.iter().map(|run| (run.len, run.background_color));
        let marked = Some(colors.editor_selection);
        let expected = [(1, None), (1, marked), (1, marked), (1, None)];
        assert_eq!(parts.collect::<Vec<_>>(), expected);
    }
}
