//! Decorations: looks features give to stretches of a document's text.
//!
//! The editor does not know what a decoration means. A feature, its *owner*, gives the
//! document the ranges it wants styled ([`Document::set_range_decorations`]): a colour for
//! the text, one behind it, a line under it. Like the gutter's markers they belong to the
//! document and follow its text as it is edited, so they stay right between the moment the
//! text changes and the moment their owner has worked them out again. The editors showing
//! the document draw them over the syntax colours, for the lines on screen only.
//!
//! An owner can also put text after the end of lines ([`Document::set_line_texts`]): what
//! a line's author was, what a variable holds. That text is drawn, not written: it is not
//! in the buffer, so the cursor cannot go into it and nothing that reads the text (a
//! selection, a copy, a search, the line numbers) knows of it. It follows its line.
//! The same goes for text put inside a line ([`Document::set_inline_texts`]), such as the
//! type of a variable after its name: what comes after it on the line is drawn further
//! right, and it stays in front of the character it was put before.
//!
//! And an owner can put texts above a line ([`Document::set_texts_above`]), such as how
//! many times a function is used: they are drawn in a row of their own before the line's,
//! which is no row of the text. The cursor passes over it, and the line numbers, the
//! selections and the gutter leave it empty.
//!
//! A decoration can say something about itself, its `hover`, shown in the hover popup
//! while the pointer rests on it. A text can also have an `action`: a click on it then
//! does not place the cursor but tells whoever listens to the editor, with the owner and
//! that action ([`DecorationClicked`]).

use std::collections::BTreeMap;
use std::ops::Range;

use gpui::{Context, SharedString};
use xm_text::Buffer;
use xm_theme::Color;

use crate::display::{line_parts, merged_runs};
use crate::document::{Change, Document, DocumentEvent};
use crate::editor::Editor;
use crate::line_changes::lines_after;
use crate::markers::line_start_after;

/// A feature that decorates text. Where two owners style the same text, the one that is
/// later by `order`, then by `name`, is drawn over the other.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DecorationOwner {
    pub order: u8,
    pub name: SharedString,
}

/// How decorated text looks, in colours that follow the theme. What is `None` is left as it
/// is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RangeStyle {
    /// The colour of the text.
    pub foreground: Option<Color>,
    /// The colour behind the text. Selected text shows the selection instead.
    pub background: Option<Color>,
    /// A straight line under the text.
    pub underline: Option<Color>,
    /// A line through the text.
    pub struck: bool,
    /// Behind the whole of each line that some of the text is on, to the right side of the
    /// editor, also of one that is empty. It should let through what is behind.
    pub line_background: Option<Color>,
}

impl RangeStyle {
    /// This style with `over` laid on it: what `over` says wins.
    pub(crate) fn under(self, over: Self) -> Self {
        Self {
            foreground: over.foreground.or(self.foreground),
            background: over.background.or(self.background),
            underline: over.underline.or(self.underline),
            struck: over.struck || self.struck,
            line_background: over.line_background.or(self.line_background),
        }
    }
}

/// A stretch of a document's text and how to draw it. `range` is in buffer offsets (bytes).
#[derive(Clone, Debug, PartialEq)]
pub struct RangeDecoration {
    pub range: Range<usize>,
    pub style: RangeStyle,
    /// Shown, with what else is known about the place, while the pointer rests on a word
    /// of the range.
    pub hover: Option<SharedString>,
}

/// A text drawn after the end of a line (the first line is 0), which is not part of the
/// document's text.
#[derive(Clone, Debug, PartialEq)]
pub struct LineText {
    pub line: usize,
    pub text: SharedString,
    /// Its colour; without one it is drawn muted.
    pub color: Option<Color>,
    /// Shown while the pointer rests on the text.
    pub hover: Option<SharedString>,
    /// Makes the text something to click: see [`DecorationClicked`].
    pub action: Option<SharedString>,
    pub shown: ShownAt,
}

/// Where a text after a line is drawn. Each editor of the document goes by its own cursors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShownAt {
    #[default]
    EveryLine,
    /// Only while a cursor is on its line.
    Cursor,
    /// Only while a cursor is on its line and nothing is selected there.
    BareCursor,
}

/// A text drawn inside a line, before the character at `offset` (in bytes of the buffer),
/// which is not part of the document's text. A cursor at `offset` is on its left.
#[derive(Clone, Debug, PartialEq)]
pub struct InlineText {
    pub offset: usize,
    pub text: SharedString,
    /// Its colour; without one it is drawn muted.
    pub color: Option<Color>,
    /// Shown while the pointer rests on the text.
    pub hover: Option<SharedString>,
    /// Makes the text something to click: see [`DecorationClicked`].
    pub action: Option<SharedString>,
}

/// A text drawn above a line (the first line is 0), in a row of its own, which is not part
/// of the document's text. Those of one line are drawn one after another.
#[derive(Clone, Debug, PartialEq)]
pub struct TextAbove {
    pub line: usize,
    pub text: SharedString,
    /// Makes the text something to click: see [`DecorationClicked`].
    pub action: Option<SharedString>,
}

/// What an editor tells whoever subscribed to it when a text with an action, after a line,
/// inside one or above one, is clicked: whose it is and the action it was given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecorationClicked {
    pub owner: DecorationOwner,
    pub action: SharedString,
}

/// The decorations of a document, by owner, each owner's sorted by where they start.
#[derive(Default)]
pub(crate) struct Decorations {
    sets: BTreeMap<DecorationOwner, Vec<RangeDecoration>>,
    /// The texts after the end of lines, each owner's sorted by line, one per line.
    line_texts: BTreeMap<DecorationOwner, Vec<LineText>>,
    /// The texts inside lines, each owner's sorted by where they are.
    inline_texts: BTreeMap<DecorationOwner, Vec<InlineText>>,
    /// The texts above lines, each owner's sorted by line, those of a line as given.
    texts_above: BTreeMap<DecorationOwner, Vec<TextAbove>>,
}

impl Decorations {
    pub(crate) fn is_empty(&self) -> bool {
        let texts = self.line_texts.is_empty() && self.inline_texts.is_empty();
        self.sets.is_empty() && texts && self.texts_above.is_empty()
    }

    /// The texts after lines that are always shown, in no order.
    pub(crate) fn all_after(&self) -> impl Iterator<Item = &LineText> {
        let texts = self.line_texts.values().flatten();
        texts.filter(|text| text.shown == ShownAt::EveryLine)
    }

    /// The lines that have texts above them, in order.
    pub(crate) fn lines_above(&self) -> Vec<usize> {
        let lines = self.texts_above.values().flatten().map(|text| text.line);
        let mut lines: Vec<usize> = lines.collect();
        lines.sort_unstable();
        lines.dedup();
        lines
    }

    /// The texts above `line`, in the owners' order and each owner's as given, each with
    /// its owner.
    pub(crate) fn above(
        &self,
        line: usize,
    ) -> impl Iterator<Item = (&DecorationOwner, &TextAbove)> {
        self.texts_above.iter().flat_map(move |(owner, texts)| {
            let from = texts.partition_point(|text| text.line < line);
            let of_line = texts[from..]
                .iter()
                .take_while(move |text| text.line == line);
            of_line.map(move |text| (owner, text))
        })
    }

    /// What is behind whole lines somewhere in `range`, from the one drawn last to the
    /// first, each with the text it is for.
    pub(crate) fn line_backgrounds(&self, range: Range<usize>) -> Vec<(Range<usize>, Color)> {
        let ranges = self.sets.values().rev().flatten();
        let ranges = ranges.filter_map(|it| Some((it.range.clone(), it.style.line_background?)));
        ranges
            .filter(|(its, _)| its.start <= range.end && its.end > range.start)
            .collect()
    }

    /// Every text put inside a line, in no order.
    pub(crate) fn all_inline(&self) -> impl Iterator<Item = &InlineText> {
        self.inline_texts.values().flatten()
    }

    /// Whether some line has text put inside it.
    pub(crate) fn has_inline(&self) -> bool {
        !self.inline_texts.is_empty()
    }

    /// The texts inside the line that starts at `line_start` and is `len` bytes long, its
    /// end included, in the order they are drawn: by place, then by owner.
    pub(crate) fn inline_in(&self, line_start: usize, len: usize) -> Vec<&InlineText> {
        let owned = self.inline_owned_in(line_start, len).into_iter();
        owned.map(|(_, text)| text).collect()
    }

    /// [`Self::inline_in`], each text with its owner.
    pub(crate) fn inline_owned_in(
        &self,
        line_start: usize,
        len: usize,
    ) -> Vec<(&DecorationOwner, &InlineText)> {
        let mut texts = Vec::new();
        for (owner, of_owner) in &self.inline_texts {
            let from = of_owner.partition_point(|text| text.offset < line_start);
            let on_line = of_owner[from..].iter();
            let on_line = on_line.take_while(|text| text.offset <= line_start + len);
            texts.extend(on_line.map(|text| (owner, text)));
        }
        texts.sort_by_key(|(_, text)| text.offset);
        texts
    }

    /// What the decorations say about the character at `offset`: the hovers of the ranges
    /// it is in, in the owners' order.
    pub(crate) fn hovers_at(&self, offset: usize) -> impl Iterator<Item = &SharedString> {
        self.sets.values().flat_map(move |decorations| {
            let until = decorations.partition_point(|d| d.range.start <= offset);
            let around = decorations[..until].iter();
            let around = around.filter(move |decoration| decoration.range.end > offset);
            around.filter_map(|decoration| decoration.hover.as_ref())
        })
    }

    /// Whether some text is styled: an editor has nothing to work out for its lines if not.
    pub(crate) fn has_ranges(&self) -> bool {
        !self.sets.is_empty()
    }

    /// The texts after the end of `line`, one per owner, in the owners' order, each with its
    /// owner. What an editor draws of them: [`Editor::texts_after`].
    pub(crate) fn texts_after(
        &self,
        line: usize,
    ) -> impl Iterator<Item = (&DecorationOwner, &LineText)> {
        self.line_texts.iter().filter_map(move |(owner, texts)| {
            let at = texts.partition_point(|text| text.line < line);
            let text = texts.get(at).filter(|text| text.line == line);
            text.map(|text| (owner, text))
        })
    }

    /// Moves every decoration to where its text went: `changes` were made one after
    /// another. Text typed at the start of a decoration stays outside it, as does text
    /// typed at its end; text put inside it is part of it. One whose text is all gone is
    /// dropped.
    ///
    /// A text after a line goes with the start of its line, as a marker in the gutter
    /// does; where the lines of two texts of one owner became one, the first is kept.
    ///
    /// A text inside a line stays in front of the character it was put before: what is
    /// typed at its place goes before it. It is dropped when the text around its place is
    /// deleted or replaced.
    pub(crate) fn follow(&mut self, old: &Buffer, changes: &[Change], new: &Buffer) {
        for texts in self.inline_texts.values_mut() {
            texts.retain_mut(|text| {
                let moved = changes.iter().try_fold(text.offset, |offset, change| {
                    let around = change.range.start < offset && offset < change.range.end;
                    (!around).then(|| line_start_after(offset, change))
                });
                moved.map(|offset| text.offset = offset).is_some()
            });
        }
        self.inline_texts.retain(|_, texts| !texts.is_empty());
        if !self.texts_above.is_empty() || !self.line_texts.is_empty() {
            let line_after = lines_after(old, changes, new);
            // A text above a line goes with the start of its line too; those of lines that
            // became one are all above it.
            for texts in self.texts_above.values_mut() {
                for text in texts.iter_mut() {
                    text.line = line_after(text.line);
                }
            }
            for texts in self.line_texts.values_mut() {
                for text in texts.iter_mut() {
                    text.line = line_after(text.line);
                }
                texts.dedup_by_key(|text| text.line);
            }
        }
        for decorations in self.sets.values_mut() {
            for decoration in decorations.iter_mut() {
                let Range { start, end } = decoration.range;
                let start = changes.iter().fold(start, line_start_after);
                let end = changes.iter().fold(end, |end, change| change.moved(end));
                decoration.range = start..end;
            }
            decorations.retain(|decoration| decoration.range.start < decoration.range.end);
        }
        self.sets.retain(|_, decorations| !decorations.is_empty());
    }

    /// How the decorations style one line: runs of the line as it is drawn (see
    /// [`line_parts`]), in order and not overlapping, each with the styles of every owner
    /// laid over each other. `line` is the line's text and `line_start` its offset.
    pub(crate) fn line_styles(
        &self,
        line: &str,
        line_start: usize,
        tab_size: usize,
    ) -> Vec<(Range<usize>, RangeStyle)> {
        let line_end = line_start + line.len();
        let mut styles: Vec<(Range<usize>, RangeStyle)> = Vec::new();
        for decorations in self.sets.values() {
            // Sorted by start: those that begin after the line cannot touch it.
            let until = decorations.partition_point(|d| d.range.start < line_end);
            let on_line = decorations[..until].iter();
            let on_line = on_line.filter(|decoration| decoration.range.end > line_start);
            let spans = on_line.map(|decoration| (decoration.range.clone(), decoration.style));
            let parts = line_parts(line, line_start, spans, tab_size);
            if parts.is_empty() {
                continue;
            }
            let merged = merged_runs(&styles, &parts).into_iter();
            let laid = merged.map(|(range, under, over)| {
                let under = under.unwrap_or_default();
                (range, under.under(over.unwrap_or_default()))
            });
            styles = laid.collect();
        }
        styles
    }
}

impl Editor {
    /// The texts of `decorations` to draw after the end of `line` in this editor, in their
    /// order, each with its owner.
    pub(crate) fn texts_after<'a>(
        &self,
        decorations: &'a Decorations,
        line: usize,
    ) -> impl Iterator<Item = (&'a DecorationOwner, &'a LineText)> {
        let buffer = self.buffer();
        let start = buffer.point_to_offset(xm_text::Point { line, column: 0 });
        let (start, end) = match (start, buffer.line_len(line)) {
            (Ok(start), Ok(len)) => (start, start + len),
            _ => (1, 0),
        };
        // Whether a cursor is on the line, and whether something is selected there. By the
        // bytes: there may be thousands of them.
        let has_cursor = move || {
            let mut heads = self.selections.iter().map(|it| it.head());
            heads.any(|head| start <= head && head <= end)
        };
        let has_selected = move || {
            let mut selections = self.selections.iter().map(|it| it.range());
            selections.any(|it| !it.is_empty() && it.start <= end && it.end >= start)
        };
        let texts = decorations.texts_after(line);
        texts.filter(move |(_, text)| match text.shown {
            ShownAt::EveryLine => true,
            ShownAt::Cursor => has_cursor(),
            ShownAt::BareCursor => has_cursor() && !has_selected(),
        })
    }
}

impl Document {
    /// The ranges `owner` has decorated, sorted by where they start, where they are now:
    /// they have followed every edit when [`DocumentEvent::Changed`] is heard.
    pub fn range_decorations(&self, owner: &DecorationOwner) -> &[RangeDecoration] {
        self.decorations.sets.get(owner).map_or(&[], Vec::as_slice)
    }

    /// Replaces the ranges `owner` has decorated; none takes them away. Ranges that are
    /// empty are left out. Where two of one owner overlap, the first is drawn.
    pub fn set_range_decorations(
        &mut self,
        owner: DecorationOwner,
        mut decorations: Vec<RangeDecoration>,
        cx: &mut Context<Self>,
    ) {
        decorations.retain(|decoration| decoration.range.start < decoration.range.end);
        decorations.sort_by_key(|decoration| decoration.range.start);
        if self.range_decorations(&owner) == decorations {
            return;
        }
        match decorations.is_empty() {
            true => drop(self.decorations.sets.remove(&owner)),
            false => drop(self.decorations.sets.insert(owner, decorations)),
        }
        cx.emit(DocumentEvent::DecorationsChanged);
    }

    /// The texts `owner` has put inside lines, sorted by place, where they are now.
    pub fn inline_texts(&self, owner: &DecorationOwner) -> &[InlineText] {
        let texts = self.decorations.inline_texts.get(owner);
        texts.map_or(&[], Vec::as_slice)
    }

    /// Replaces the texts `owner` has put inside lines; none takes them away. Several can
    /// be at one place: they are drawn in the order given. A place past the end of the
    /// text is its end, and one inside a character the start of that character.
    pub fn set_inline_texts(
        &mut self,
        owner: DecorationOwner,
        mut texts: Vec<InlineText>,
        cx: &mut Context<Self>,
    ) {
        let buffer = self.buffer();
        texts
            .iter_mut()
            .for_each(|text| text.offset = buffer.clip_offset(text.offset));
        texts.retain(|text| !text.text.is_empty());
        texts.sort_by_key(|text| text.offset);
        if self.inline_texts(&owner) == texts {
            return;
        }
        match texts.is_empty() {
            true => drop(self.decorations.inline_texts.remove(&owner)),
            false => drop(self.decorations.inline_texts.insert(owner, texts)),
        }
        cx.emit(DocumentEvent::DecorationsChanged);
    }

    /// The texts `owner` has put above lines, sorted by line, on the lines they are above
    /// now.
    pub fn texts_above(&self, owner: &DecorationOwner) -> &[TextAbove] {
        let texts = self.decorations.texts_above.get(owner);
        texts.map_or(&[], Vec::as_slice)
    }

    /// Replaces the texts `owner` has put above lines; none takes them away. Those of one
    /// line are drawn in the order given; one past the last line goes to the last.
    pub fn set_texts_above(
        &mut self,
        owner: DecorationOwner,
        mut texts: Vec<TextAbove>,
        cx: &mut Context<Self>,
    ) {
        let last = self.buffer().line_count() - 1;
        texts
            .iter_mut()
            .for_each(|text| text.line = text.line.min(last));
        texts.retain(|text| !text.text.is_empty());
        texts.sort_by_key(|text| text.line);
        if self.texts_above(&owner) == texts {
            return;
        }
        match texts.is_empty() {
            true => drop(self.decorations.texts_above.remove(&owner)),
            false => drop(self.decorations.texts_above.insert(owner, texts)),
        }
        cx.emit(DocumentEvent::DecorationsChanged);
    }

    /// The texts `owner` has put after the end of lines, sorted by line, on the lines they
    /// are on now.
    pub fn line_texts(&self, owner: &DecorationOwner) -> &[LineText] {
        let texts = self.decorations.line_texts.get(owner);
        texts.map_or(&[], Vec::as_slice)
    }

    /// Replaces the texts `owner` has put after the end of lines; none takes them away.
    /// Of two on one line the first is kept; one past the last line goes to the last.
    pub fn set_line_texts(
        &mut self,
        owner: DecorationOwner,
        mut texts: Vec<LineText>,
        cx: &mut Context<Self>,
    ) {
        let last = self.buffer().line_count() - 1;
        texts
            .iter_mut()
            .for_each(|text| text.line = text.line.min(last));
        texts.sort_by_key(|text| text.line);
        texts.dedup_by_key(|text| text.line);
        if self.line_texts(&owner) == texts {
            return;
        }
        match texts.is_empty() {
            true => drop(self.decorations.line_texts.remove(&owner)),
            false => drop(self.decorations.line_texts.insert(owner, texts)),
        }
        cx.emit(DocumentEvent::DecorationsChanged);
    }
}

#[cfg(test)]
mod tests {
    use gpui::{
        AppContext, Focusable, Hsla, TestAppContext, UnderlineStyle, VisualTestContext, px, rgb,
    };
    use xm_text::{Selection, SyntaxKind};

    use super::*;
    use crate::Editor;
    use crate::editor::tests::open_editor;

    fn owner(order: u8, name: &'static str) -> DecorationOwner {
        DecorationOwner {
            order,
            name: name.into(),
        }
    }

    fn colour(hex: u32) -> Option<Color> {
        Some(Color::Rgba(hex << 8 | 0xff))
    }

    fn decoration(range: Range<usize>, style: RangeStyle) -> RangeDecoration {
        RangeDecoration {
            range,
            style,
            hover: None,
        }
    }

    fn ranges(decorations: &Decorations, owner: &DecorationOwner) -> Vec<Range<usize>> {
        let of_owner = decorations.sets.get(owner).into_iter().flatten();
        of_owner
            .map(|decoration| decoration.range.clone())
            .collect()
    }

    #[test]
    fn decorations_follow_edits_and_go_with_their_text() {
        let style = RangeStyle::default();
        let (marks, others) = (owner(0, "marks"), owner(1, "others"));
        let mut decorations = Decorations::default();
        // "one two three": `two` and `three`.
        let set = vec![decoration(4..7, style), decoration(8..13, style)];
        decorations.sets.insert(marks.clone(), set);
        decorations
            .sets
            .insert(others.clone(), vec![decoration(4..7, style)]);
        let change = |range, new_len| Change { range, new_len };
        // The texts themselves do not matter to where ranges go.
        let follow = |decorations: &mut Decorations, changes: &[Change]| {
            let text = Buffer::from("");
            decorations.follow(&text, changes, &text)
        };

        // Typed before: both move. Typed at the start or the end of `two`: outside it.
        follow(&mut decorations, &[change(0..0, 2)]);
        assert_eq!(ranges(&decorations, &marks), [6..9, 10..15]);
        follow(&mut decorations, &[change(6..6, 1), change(10..10, 1)]);
        assert_eq!(ranges(&decorations, &marks), [7..10, 12..17]);
        // Typed inside: part of it. Several changes are followed one after another.
        follow(&mut decorations, &[change(8..8, 3), change(0..3, 0)]);
        assert_eq!(ranges(&decorations, &marks), [4..10, 12..17]);
        // Part of it deleted: what is left. All of it deleted: gone, with an owner that
        // has nothing left.
        follow(&mut decorations, &[change(8..14, 0)]);
        assert_eq!(ranges(&decorations, &marks), [4..8, 8..11]);
        follow(&mut decorations, &[change(2..8, 1)]);
        assert_eq!(ranges(&decorations, &marks), [Range { start: 3, end: 6 }]);
        assert!(!decorations.sets.contains_key(&others));
        follow(&mut decorations, &[change(0..9, 0)]);
        assert!(decorations.is_empty());
    }

    #[test]
    fn the_styles_of_a_line_are_those_of_every_owner_laid_over_each_other() {
        let red = RangeStyle {
            foreground: colour(0xff0000),
            ..RangeStyle::default()
        };
        let on_blue = RangeStyle {
            background: colour(0x0000ff),
            ..RangeStyle::default()
        };
        let green_lined = RangeStyle {
            foreground: colour(0x00ff00),
            underline: Some(Color::Syntax(SyntaxKind::Comment)),
            ..RangeStyle::default()
        };
        let mut decorations = Decorations::default();
        // The line "\tab cd" is at offset 10: the tab is drawn as four spaces.
        let first = vec![decoration(0..12, red), decoration(11..13, on_blue)];
        decorations.sets.insert(owner(0, "first"), first);
        let second = vec![decoration(12..15, green_lined), decoration(40..50, red)];
        decorations.sets.insert(owner(1, "second"), second);

        let styles = decorations.line_styles("\tab cd", 10, 4);
        let both = RangeStyle {
            background: on_blue.background,
            ..green_lined
        };
        // The second of an owner starts where the first ends; a later owner wins what it
        // says and leaves the rest.
        assert_eq!(styles, [(0..5, red), (5..6, both), (6..8, green_lined)]);
        assert_eq!(decorations.line_styles("next", 17, 4), []);
    }

    /// How the editor last drew a line: each styled run with the colour of its text, the
    /// colour behind it and its underline.
    type Drawn = Vec<(
        Range<usize>,
        Option<Hsla>,
        Option<Hsla>,
        Option<UnderlineStyle>,
    )>;

    fn drawn(editor: &gpui::Entity<Editor>, line: usize, cx: &mut VisualTestContext) -> Drawn {
        cx.run_until_parked();
        editor.read_with(cx, |editor, _| {
            let styles = editor.drawn_styles.borrow();
            let runs = styles.get(&line).cloned().unwrap_or_default().into_iter();
            runs.map(|(range, style)| (range, style.color, style.background_color, style.underline))
                .collect()
        })
    }

    #[gpui::test]
    fn an_editor_draws_the_decorations_of_its_document_where_the_text_now_is(
        cx: &mut TestAppContext,
    ) {
        let (editor, cx) = open_editor("one two\nthree four\n", cx);
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        let (red, blue): (Hsla, Hsla) = (rgb(0xff0000).into(), rgb(0x0000ff).into());
        let marks = owner(0, "marks");
        // `two` red on blue, `four` in the colour of comments, underlined in that of warnings.
        let on_blue = RangeStyle {
            foreground: colour(0xff0000),
            background: colour(0x0000ff),
            underline: None,
            ..RangeStyle::default()
        };
        let comment = Some(Color::Syntax(SyntaxKind::Comment));
        let as_comment = RangeStyle {
            foreground: comment,
            background: None,
            underline: Some(Color::Warning),
            ..RangeStyle::default()
        };
        document.update(cx, |document, cx| {
            let set = vec![
                decoration(14..18, as_comment),
                decoration(4..7, on_blue),
                decoration(9..9, on_blue),
            ];
            document.set_range_decorations(marks.clone(), set, cx);
            // Kept sorted, without the empty one.
            let kept = document.range_decorations(&marks).iter();
            let kept: Vec<_> = kept.map(|decoration| decoration.range.clone()).collect();
            assert_eq!(kept, [4..7, 14..18]);
        });
        let dark = xm_theme::Theme::dark().colors;
        let line = |color| UnderlineStyle {
            thickness: px(1.0),
            color: Some(color),
            wavy: false,
        };
        assert_eq!(drawn(&editor, 0, cx), [(4..7, Some(red), Some(blue), None)]);
        assert_eq!(
            drawn(&editor, 1, cx),
            [(
                6..10,
                Some(dark.syntax.comment),
                None,
                Some(line(dark.notification_warning))
            )]
        );

        // The theme's colours follow the theme.
        cx.update(|_, cx| xm_theme::set_theme(xm_theme::Theme::light(), cx));
        let light = xm_theme::Theme::light().colors;
        assert_ne!(light.syntax.comment, dark.syntax.comment);
        assert_ne!(light.notification_warning, dark.notification_warning);
        let (_, text, _, underline) = drawn(&editor, 1, cx)[0].clone();
        assert_eq!(text, Some(light.syntax.comment));
        assert_eq!(underline, Some(line(light.notification_warning)));

        // Text put in before moves them; undo and redo too, though they do not say what changed.
        document.update(cx, |document, cx| document.replace(&[(0..0, "a ")], cx));
        assert_eq!(drawn(&editor, 0, cx)[0].0, 6..9);
        let ranges = |cx: &mut VisualTestContext| {
            document.read_with(cx, |document, _| {
                let kept = document.range_decorations(&marks).iter();
                kept.map(|decoration| decoration.range.clone())
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(ranges(cx), [6..9, 16..20]);
        document.update(cx, |document, cx| document.undo(cx));
        assert_eq!(ranges(cx), [4..7, 14..18]);
        document.update(cx, |document, cx| document.redo(cx));
        assert_eq!(ranges(cx), [6..9, 16..20]);

        // Selected text shows the selection: `a one tw` loses what is behind it.
        editor.update(cx, |editor, cx| {
            editor.set_selections(Selection::new(0, 8).into(), cx)
        });
        assert_eq!(
            drawn(&editor, 0, cx),
            [
                (6..8, Some(red), None, None),
                (8..9, Some(red), Some(blue), None)
            ]
        );

        // An empty set takes them away.
        document.update(cx, |document, cx| {
            document.set_range_decorations(marks.clone(), Vec::new(), cx);
            assert!(document.decorations.is_empty());
        });
        assert_eq!(drawn(&editor, 0, cx), []);
    }

    #[gpui::test]
    fn texts_after_lines_follow_their_lines_and_are_not_part_of_the_text(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("one\ntwo\nthree\n", cx);
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        let (blame, values) = (owner(0, "blame"), owner(1, "values"));
        let text = |line, text: &'static str| LineText {
            line,
            text: text.into(),
            color: None,
            hover: None,
            action: None,
            shown: ShownAt::EveryLine,
        };
        document.update(cx, |document, cx| {
            // Sorted, one per line, and none past the last line.
            let set = vec![text(2, "Bea"), text(0, "Ana"), text(0, "again")];
            document.set_line_texts(blame.clone(), set, cx);
            document.set_line_texts(values.clone(), vec![text(0, "x = 1"), text(99, "end")], cx);
            assert_eq!(
                document.line_texts(&blame),
                [text(0, "Ana"), text(2, "Bea")]
            );
            assert_eq!(
                document.line_texts(&values),
                [text(0, "x = 1"), text(3, "end")]
            );
        });
        // What is drawn after each line: every owner's, in their order.
        let drawn = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| {
                let drawn = editor.drawn_line_texts.borrow();
                let mut drawn: Vec<_> = drawn
                    .iter()
                    .filter(|(_, texts)| !texts.is_empty())
                    .collect();
                drawn.sort();
                let texts = drawn
                    .into_iter()
                    .map(|(line, texts)| (*line, texts.join(" | ")));
                texts.collect::<Vec<_>>()
            })
        };
        let at = |line, texts: &str| (line, texts.to_owned());
        assert_eq!(
            drawn(cx),
            [at(0, "Ana | x = 1"), at(2, "Bea"), at(3, "end")]
        );

        // They are not in the text: the cursor goes from the end of a line to the next
        // line, and what is selected and copied is the text alone.
        cx.update(|window, cx| window.focus(&editor.read(cx).focus_handle(cx)));
        cx.simulate_keystrokes("end");
        assert_eq!(
            editor.read_with(cx, |editor, _| editor.selection().head()),
            3
        );
        cx.simulate_keystrokes("right");
        assert_eq!(
            editor.read_with(cx, |editor, _| editor.selection().head()),
            4
        );
        cx.simulate_keystrokes("cmd-a cmd-c");
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some("one\ntwo\nthree\n"));
        // A click on one puts the cursor at the end of its line.
        let on_text = editor.read_with(cx, |editor, _| {
            editor.text_origin + gpui::point(editor.char_width * 8.0, px(4.0))
        });
        cx.simulate_click(on_text, gpui::Modifiers::default());
        assert_eq!(
            editor.read_with(cx, |editor, _| editor.selection().head()),
            3
        );
        assert_eq!(
            document.read_with(cx, |document, _| document.buffer().text()),
            "one\ntwo\nthree\n"
        );

        // A line typed above moves them down with their lines; typing in a line leaves
        // its text after it.
        document.update(cx, |document, cx| {
            document.replace(&[(0..0, "zero\n"), (3..3, "!")], cx)
        });
        assert_eq!(
            drawn(cx),
            [at(1, "Ana | x = 1"), at(3, "Bea"), at(4, "end")]
        );
        // Lines joined into one: the first text of an owner stays. Undo brings the lines
        // back, not the text that was dropped.
        document.update(cx, |document, cx| document.replace(&[(5..15, "")], cx));
        assert_eq!(drawn(cx), [at(1, "Ana | x = 1"), at(2, "end")]);
        document.update(cx, |document, cx| document.undo(cx));
        assert_eq!(
            document.read_with(cx, |document, _| document.line_texts(&blame).len()),
            1
        );

        document.update(cx, |document, cx| {
            document.set_line_texts(blame.clone(), Vec::new(), cx);
            document.set_line_texts(values.clone(), Vec::new(), cx);
            assert!(document.decorations.is_empty());
        });
        assert_eq!(drawn(cx), []);
    }

    #[gpui::test]
    fn a_text_for_the_line_of_the_cursor_is_drawn_where_that_editor_has_it(
        cx: &mut TestAppContext,
    ) {
        let (editor, cx) = open_editor("one\ntwo\nthree", cx);
        let text = |line: usize| LineText {
            line,
            text: format!("about {line}").into(),
            color: None,
            hover: None,
            action: None,
            // Line 1 has one for any cursor.
            shown: match line {
                1 => ShownAt::EveryLine,
                _ => ShownAt::Cursor,
            },
        };
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        document.update(cx, |document, cx| {
            document.set_line_texts(owner(0, "problems"), (0..3).map(text).collect(), cx)
        });
        let drawn = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| {
                let drawn = editor.drawn_line_texts.borrow();
                let lines = (0..3).filter(|line| drawn.get(line).is_some_and(|it| !it.is_empty()));
                lines.collect::<Vec<_>>()
            })
        };
        assert_eq!(drawn(cx), [0, 1]);
        let select = |selections: xm_text::Selections, cx: &mut VisualTestContext| {
            editor.update(cx, |editor, cx| editor.set_selections(selections, cx));
        };
        let from = |tail, head| xm_text::Selections::from(xm_text::Selection::new(tail, head));
        // Of a selection it is the end that moves; of several cursors, each.
        select(from(13, 5), cx);
        assert_eq!(drawn(cx), [1]);
        let mut several = from(0, 0);
        several.add(xm_text::Selection::new(9, 9));
        select(several, cx);
        assert_eq!(drawn(cx), [0, 1, 2]);
        // Another editor of the document goes by its own cursor.
        select(from(13, 13), cx);
        let other =
            cx.update(|window, cx| cx.new(|cx| Editor::for_document(document.clone(), window, cx)));
        let lines = |editor: &gpui::Entity<Editor>, cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, cx| {
                let decorations = &document.read(cx).decorations;
                let has = |line: &usize| editor.texts_after(decorations, *line).count() > 0;
                (0..3).filter(has).collect::<Vec<_>>()
            })
        };
        assert_eq!(lines(&editor, cx), [1, 2]);
        assert_eq!(lines(&other, cx), [0, 1]);

        // One that is only for a cursor with which nothing is selected.
        document.update(cx, |document, cx| {
            let texts = (0..3).map(|line| LineText {
                shown: ShownAt::BareCursor,
                ..text(line)
            });
            document.set_line_texts(owner(0, "problems"), texts.collect(), cx)
        });
        assert_eq!(drawn(cx), [2]);
        select(from(9, 13), cx);
        assert!(drawn(cx).is_empty());
        let mut several = from(0, 2);
        several.add(xm_text::Selection::new(5, 5));
        select(several, cx);
        assert_eq!(drawn(cx), [1]);
        // Nor where another cursor has something selected.
        let mut several = from(0, 2);
        several.add(xm_text::Selection::new(3, 3));
        select(several, cx);
        assert!(drawn(cx).is_empty());
    }

    fn inline(offset: usize, text: &'static str) -> InlineText {
        InlineText {
            offset,
            text: text.into(),
            color: None,
            hover: None,
            action: None,
        }
    }

    #[test]
    fn texts_inside_lines_stay_before_their_character_and_go_with_it() {
        let hints = owner(0, "hints");
        let mut decorations = Decorations::default();
        // "let x = 1;": one after `x`, one before `1`.
        let texts = vec![inline(5, ": i32"), inline(8, "n: ")];
        decorations.inline_texts.insert(hints.clone(), texts);
        let change = |range, new_len| Change { range, new_len };
        let text = Buffer::from("");
        let mut follow = |changes: &[Change]| {
            decorations.follow(&text, changes, &text);
            let texts = decorations.inline_texts.get(&hints).into_iter().flatten();
            texts.map(|text| text.offset).collect::<Vec<_>>()
        };
        // Typed before, and at the very place: what is typed there goes before the text.
        assert_eq!(follow(&[change(0..0, 2)]), [7, 10]);
        assert_eq!(follow(&[change(7..7, 1)]), [8, 11]);
        // The character before or after it deleted: it stays with what is left.
        assert_eq!(follow(&[change(7..8, 0), change(7..8, 0)]), [7, 9]);
        // The text around it replaced: gone, and so is an owner with nothing left.
        assert_eq!(follow(&[change(6..8, 3)]), [10]);
        assert!(follow(&[change(0..20, 0)]).is_empty());
        assert!(decorations.is_empty());
    }

    #[gpui::test]
    fn texts_inside_a_line_are_drawn_in_it_and_everything_else_works_on_the_text(
        cx: &mut TestAppContext,
    ) {
        let (editor, cx) = open_editor("let x = 1;\n\tab\n", cx);
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        let (hints, more) = (owner(0, "hints"), owner(1, "more"));
        document.update(cx, |document, cx| {
            // Sorted; one without text is left out, one past the end is at the end.
            let texts = vec![inline(12, "\u{ab}"), inline(5, ": i32"), inline(3, "")];
            document.set_inline_texts(hints.clone(), texts, cx);
            document.set_inline_texts(more.clone(), vec![inline(5, "!"), inline(99, "end")], cx);
            let offsets = |owner| {
                let texts = document.inline_texts(owner).iter();
                texts.map(|text| text.offset).collect::<Vec<_>>()
            };
            assert_eq!(
                (offsets(&hints), offsets(&more)),
                (vec![5, 12], vec![5, 15])
            );
        });
        let drawn = |line: usize, cx: &mut VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| {
                editor.drawn_inlaid.borrow().get(&line).cloned()
            })
        };
        // At one place, every owner's in their order; a tab is as wide as without them.
        assert_eq!(drawn(0, cx).as_deref(), Some("let x: i32! = 1;"));
        assert_eq!(drawn(1, cx).as_deref(), Some("    \u{ab}ab"));
        assert_eq!(drawn(2, cx).as_deref(), Some("end"));

        // Where a position of the first line is drawn, in cells: one at the texts' place is
        // on their left, those after it are further right by their width.
        let cells = |column: usize, cx: &mut VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                let width = editor.char_width;
                let measure = editor.measure_line(0, "let x = 1;", width, window, cx);
                (
                    (measure.x(column) / width).round(),
                    (measure.width() / width).round(),
                )
            })
        };
        assert_eq!(cells(4, cx), (4.0, 16.0));
        assert_eq!(cells(5, cx), (5.0, 16.0));
        assert_eq!(cells(6, cx), (12.0, 16.0));

        // A click before them, on them, and after them: on them is the place they are at.
        let click = |cell: f32, cx: &mut VisualTestContext| {
            let position = editor.read_with(cx, |editor, _| {
                editor.text_origin + gpui::point(editor.char_width * cell, px(4.0))
            });
            cx.simulate_click(position, gpui::Modifiers::default());
            editor.read_with(cx, |editor, _| editor.selection().head())
        };
        assert_eq!(click(3.2, cx), 3);
        assert_eq!(click(5.4, cx), 5);
        assert_eq!(click(8.0, cx), 5);
        assert_eq!(click(10.8, cx), 5);
        assert_eq!(click(11.8, cx), 6);
        assert_eq!(click(13.2, cx), 7);
        assert_eq!(click(40.0, cx), 10);

        // The cursor steps over them, and what is selected and copied is the text alone.
        click(5.4, cx);
        cx.simulate_keystrokes("right");
        assert_eq!(
            editor.read_with(cx, |editor, _| editor.selection().head()),
            6
        );
        cx.simulate_keystrokes("cmd-a cmd-c");
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some("let x = 1;\n\tab\n"));

        // Typing at their place puts the text before them.
        click(5.4, cx);
        cx.simulate_input("y");
        assert_eq!(drawn(0, cx).as_deref(), Some("let xy: i32! = 1;"));

        document.update(cx, |document, cx| {
            document.set_inline_texts(hints.clone(), Vec::new(), cx);
            document.set_inline_texts(more.clone(), Vec::new(), cx);
            assert!(document.decorations.is_empty());
        });
        assert_eq!(drawn(0, cx), None);
    }
    #[gpui::test]
    fn decorations_say_what_they_are_and_texts_with_an_action_are_clicked(cx: &mut TestAppContext) {
        use std::{cell::RefCell, rc::Rc};

        use crate::hover::HOVER_DELAY;
        use crate::settings::LINE_HEIGHT;
        use gpui::{Modifiers, point};

        // Drawn as `let value: i32 = 1;   Ana` and `next   run`.
        let (editor, cx) = open_editor("let value = 1;\nnext", cx);
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        let (hints, blame) = (owner(0, "hints"), owner(1, "blame"));
        let said = |text: &'static str| Some(SharedString::from(text));
        document.update(cx, |document, cx| {
            let mut mark = decoration(4..9, RangeStyle::default());
            mark.hover = said("a mark");
            document.set_range_decorations(hints.clone(), vec![mark], cx);
            let mut kind = inline(9, ": i32");
            (kind.hover, kind.action) = (said("its type"), said("pin"));
            document.set_inline_texts(hints.clone(), vec![kind], cx);
            let after = |line, text: &'static str, hover, action| LineText {
                line,
                text: text.into(),
                color: None,
                hover,
                action,
                shown: ShownAt::EveryLine,
            };
            let texts = vec![
                after(0, "Ana", said("3 days ago"), None),
                after(1, "run", None, said("run:1")),
            ];
            document.set_line_texts(blame.clone(), texts, cx);
        });
        cx.run_until_parked();
        let (asked, clicked) = (Rc::new(RefCell::new(0)), Rc::new(RefCell::new(Vec::new())));
        cx.update(|_, cx| {
            let asked = asked.clone();
            cx.subscribe(&editor, move |_, event: &crate::EditorEvent, _| {
                if matches!(event, crate::EditorEvent::HoverRequested(_)) {
                    *asked.borrow_mut() += 1;
                }
            })
            .detach();
            let clicked = clicked.clone();
            cx.subscribe(&editor, move |_, event: &DecorationClicked, _| {
                clicked.borrow_mut().push(event.clone());
            })
            .detach();
        });
        let at = |line: usize, cells: f32, cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, _| {
                let down = LINE_HEIGHT * (line as f32 + 0.5);
                editor.text_origin + point(editor.char_width * cells, down)
            })
        };
        let rest = |line: usize, cells: f32, cx: &mut VisualTestContext| {
            let position = at(line, cells, cx);
            cx.simulate_mouse_move(position, None, Modifiers::default());
            cx.executor().advance_clock(HOVER_DELAY * 2);
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| {
                let text = editor.hover_text();
                (editor.hover_place(), text)
            })
        };

        // A text inside the line and one after it say their own, with nothing asked, and
        // take no answer; the gap between the line and its text says nothing.
        assert_eq!(rest(0, 10.5, cx), (Some(9), Some("its type".into())));
        assert!(!editor.update(cx, |editor, cx| editor.show_hover(9, "late", cx)));
        assert_eq!(rest(0, 23.0, cx), (Some(14), Some("3 days ago".into())));
        assert_eq!(rest(0, 20.5, cx), (None, None));
        // A text without a hover says nothing either.
        assert_eq!(rest(1, 8.0, cx), (None, None));
        assert_eq!(*asked.borrow(), 0);
        // One that can be clicked has a hand over it, and one inside the line, which is
        // drawn with it, is told apart from the others.
        let hand = |line: usize, cells: f32, cx: &mut VisualTestContext| {
            rest(line, cells, cx);
            editor.read_with(cx, |editor, _| {
                (editor.on_clickable(), editor.on_clickable_inside(&hints, 9))
            })
        };
        assert_eq!(hand(0, 10.5, cx), (true, true));
        assert_eq!(hand(0, 23.0, cx), (false, false));
        assert_eq!(hand(1, 8.0, cx), (true, false));
        assert_eq!(hand(1, 2.0, cx), (false, false));
        *asked.borrow_mut() = 0;
        // A word of a decorated range: asked about as any word, and what the decoration
        // says is there at once, with the answers after it.
        assert_eq!(rest(0, 5.5, cx), (Some(5), Some("a mark".into())));
        assert_eq!(*asked.borrow(), 1);
        assert!(editor.update(cx, |editor, cx| editor.show_hover(5, "a variable", cx)));
        let text = editor.read_with(cx, |editor, _| editor.hover_text());
        assert_eq!(text.unwrap(), "a mark\n\na variable");

        // A click on a text with an action is told with its owner and does not move the
        // cursor; on one without, it is a click past the end of the line.
        let head = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, _| editor.selection().head())
        };
        let click = |line: usize, cells: f32, cx: &mut VisualTestContext| {
            let position = at(line, cells, cx);
            cx.simulate_click(position, Modifiers::default());
        };
        // (The pointer leaves the word first: its popup is over the line.)
        assert_eq!(rest(1, 30.0, cx), (None, None));
        click(0, 10.5, cx);
        assert_eq!(head(cx), 0);
        click(0, 23.0, cx);
        assert_eq!(head(cx), 14);
        click(1, 8.0, cx);
        assert_eq!(head(cx), 14);
        let told = |owner: &DecorationOwner, action: &'static str| DecorationClicked {
            owner: owner.clone(),
            action: action.into(),
        };
        assert_eq!(
            *clicked.borrow(),
            [told(&hints, "pin"), told(&blame, "run:1")]
        );
    }

    #[gpui::test]
    fn texts_above_a_line_have_a_row_that_is_not_of_the_text(cx: &mut TestAppContext) {
        use std::{cell::RefCell, rc::Rc};

        use crate::settings::LINE_HEIGHT;
        use gpui::{Modifiers, point};

        let (editor, cx) = open_editor("one\n  two\nthree\nfour", cx);
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        let (lenses, other) = (owner(0, "lenses"), owner(1, "other"));
        let above = |line, text: &'static str, action: Option<&'static str>| TextAbove {
            line,
            text: text.into(),
            action: action.map(Into::into),
        };
        document.update(cx, |document, cx| {
            let texts = vec![
                above(1, "2 uses", Some("uses")),
                above(1, "Run", Some("run")),
                above(3, "last", None),
                above(9, "", None),
            ];
            document.set_texts_above(lenses.clone(), texts, cx);
            document.set_texts_above(other.clone(), vec![above(1, "more", None)], cx);
        });
        cx.run_until_parked();
        let rows = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| editor.drawn_rows.borrow().clone())
        };
        // Each line that has some has a row before its own, with all of them: every
        // owner's, in their order. An empty one is none.
        let drawn = [
            "one",
            "^ 2 uses | Run | more",
            "  two",
            "three",
            "^ last",
            "four",
        ];
        assert_eq!(rows(cx), drawn);
        let lines = |cx: &mut VisualTestContext| {
            document.read_with(cx, |document, _| {
                let texts = document.texts_above(&lenses);
                texts.iter().map(|text| text.line).collect::<Vec<_>>()
            })
        };
        assert_eq!(lines(cx), [1, 1, 3]);

        // The cursor goes from a line to the next as if the row were not there, both ways,
        // and a selection made over it is of the text alone.
        let head = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, _| editor.selection().head())
        };
        cx.update(|window, cx| editor.focus_handle(cx).focus(window));
        cx.simulate_keystrokes("cmd-up right down");
        assert_eq!(head(cx), 5);
        cx.simulate_keystrokes("down down");
        assert_eq!(head(cx), 17);
        cx.simulate_keystrokes("up up up");
        assert_eq!(head(cx), 1);
        cx.simulate_keystrokes("shift-down shift-down");
        let selected = editor.read_with(cx, |editor, _| {
            editor.buffer().text_in_range(editor.selection().range())
        });
        assert_eq!(selected, "ne\n  two\nt");

        // A click on a text with an action is told, with its owner, and moves no cursor.
        // One on a text without, or beside them, is a click on the line under it.
        let clicked = Rc::new(RefCell::new(Vec::new()));
        cx.update(|_, cx| {
            let clicked = clicked.clone();
            cx.subscribe(&editor, move |_, event: &DecorationClicked, _| {
                clicked.borrow_mut().push(event.clone());
            })
            .detach();
        });
        let click = |row: usize, cells: f32, cx: &mut VisualTestContext| {
            let position = editor.read_with(cx, |editor, _| {
                let down = LINE_HEIGHT * (row as f32 + 0.5);
                editor.text_origin + point(editor.char_width * cells, down)
            });
            cx.simulate_click(position, Modifiers::default());
        };
        // The hand is there over those with an action only, though all are at one place.
        let hand = |cells: f32, cx: &mut VisualTestContext| {
            let position = editor.read_with(cx, |editor, _| {
                editor.text_origin + point(editor.char_width * cells, LINE_HEIGHT * 1.5)
            });
            cx.simulate_mouse_move(position, None, Modifiers::default());
            editor.read_with(cx, |editor, _| editor.on_clickable())
        };
        let hands = [3.5, 9.5, 12.5, 18.5, 3.5, 18.5].map(|cells| hand(cells, cx));
        assert_eq!(hands, [true, false, true, false, true, false]);
        cx.simulate_keystrokes("cmd-up");
        // The row starts where the line does: after two cells. `2 uses | Run | more`.
        click(1, 3.5, cx);
        click(1, 12.5, cx);
        assert_eq!(head(cx), 0);
        let told = |action: &'static str| DecorationClicked {
            owner: lenses.clone(),
            action: action.into(),
        };
        assert_eq!(*clicked.borrow(), [told("uses"), told("run")]);
        // On the separator, on a text without an action (both past the end of the line
        // under them), and before them all.
        click(1, 9.5, cx);
        assert_eq!(head(cx), 9);
        cx.simulate_keystrokes("cmd-up");
        click(1, 18.5, cx);
        assert_eq!(head(cx), 9);
        click(1, 0.2, cx);
        assert_eq!(head(cx), 4);
        assert_eq!(clicked.borrow().len(), 2);
        // The rows under it are where they are drawn: a click on `three`.
        click(3, 1.2, cx);
        assert_eq!(head(cx), 11);

        // They follow their lines through edits: a line typed over them moves them down,
        // and joining two lines puts the texts of both above the one they became.
        cx.simulate_keystrokes("cmd-up");
        cx.simulate_input("zero\n");
        let moved = [
            "zero",
            "one",
            "^ 2 uses | Run | more",
            "  two",
            "three",
            "^ last",
            "four",
        ];
        assert_eq!(rows(cx), moved);
        assert_eq!(lines(cx), [2, 2, 4]);
        // Others take their place; with none the rows are those of the text again.
        document.update(cx, |document, cx| {
            document.set_texts_above(other.clone(), Vec::new(), cx);
            document.set_texts_above(lenses.clone(), vec![above(0, "first", None)], cx);
        });
        assert_eq!(
            rows(cx),
            ["^ first", "zero", "one", "  two", "three", "four"]
        );
        document.update(cx, |document, cx| {
            document.set_texts_above(lenses.clone(), Vec::new(), cx);
        });
        assert_eq!(rows(cx), ["zero", "one", "  two", "three", "four"]);
    }

    #[gpui::test]
    fn a_decoration_can_strike_its_text_through_under_what_others_give_it(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("one two three\n", cx);
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        let struck = RangeStyle {
            struck: true,
            ..RangeStyle::default()
        };
        let marked = RangeStyle {
            background: Some(Color::Accent),
            ..RangeStyle::default()
        };
        document.update(cx, |document, cx| {
            document.set_range_decorations(owner(0, "old"), vec![decoration(4..13, struck)], cx);
            document.set_range_decorations(owner(1, "mark"), vec![decoration(0..7, marked)], cx);
        });
        cx.run_until_parked();
        let through = editor.read_with(cx, |editor, _| {
            let styles = editor.drawn_styles.borrow();
            let runs = styles.get(&0).cloned().unwrap_or_default().into_iter();
            let lined = |(range, style): (Range<usize>, gpui::HighlightStyle)| {
                (
                    range,
                    style.strikethrough.is_some(),
                    style.background_color.is_some(),
                )
            };
            runs.map(lined)
                .filter(|run| run.1 || run.2)
                .collect::<Vec<_>>()
        });
        // Where another lays its own style over it, the line stays.
        assert_eq!(
            through,
            [
                (0..4, false, true),
                (4..7, true, true),
                (7..13, true, false)
            ]
        );
    }

    #[gpui::test]
    fn wrapped_lines_break_counting_the_texts_put_inside_them(cx: &mut TestAppContext) {
        use crate::editor::tests::{at, click_in_the_editor};
        let long = "word ".repeat(200);
        let text = format!("{long}\nshort\n{}", "more\n".repeat(300));
        let (editor, cx) = open_editor(&text, cx);
        click_in_the_editor(cx);
        cx.simulate_keystrokes("alt-z");
        cx.run_until_parked();
        let hints = owner(0, "hints");
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        let width = editor.read_with(cx, |editor, _| editor.wrap_width.unwrap());
        let state = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| {
                let rows = editor.drawn_rows.borrow().clone();
                (rows, editor.rows.rows_of(0), editor.lines_wrapped)
            })
        };
        let (rows, of_long, wrapped) = state(cx);
        assert!(rows[0].len() <= width && rows[0].len() > width - 5);

        // A text put in the first row, as long as a third of it: no row is wider than
        // the editor, the text is whole in one of them, and only that line was looked at.
        let hint: &'static str = Box::leak("h".repeat(width / 3).into_boxed_str());
        document.update(cx, |document, cx| {
            document.set_inline_texts(hints.clone(), vec![inline(10, hint)], cx);
        });
        let (rows, with_one, again) = state(cx);
        assert_eq!(again, wrapped + 1);
        assert!(rows.iter().all(|row| row.len() <= width), "{rows:?}");
        assert!(rows[0].starts_with(&format!("word word {hint}word ")));
        assert!(with_one >= of_long);
        // In a short line it makes a row more.
        let end = long.len() + 1 + 5;
        document.update(cx, |document, cx| {
            let texts = vec![
                inline(10, hint),
                inline(end, hint),
                inline(end, hint),
                inline(end, hint),
            ];
            document.set_inline_texts(hints.clone(), texts, cx);
        });
        let (rows, _, again) = state(cx);
        assert_eq!(again, wrapped + 2);
        let short = with_one;
        // Those at one place stay together.
        assert_eq!(rows[short], "short");
        assert_eq!(rows[short + 1], format!("{hint}{hint}{hint}"));
        assert_eq!(rows[short + 2], "more");

        // A click at the start of the second row of the long line is where the line
        // breaks with the text in it, which is before where it did without.
        let breaks = editor.read_with(cx, |editor, _| editor.breaks_of(0, &long));
        assert!(breaks[0] < width - 5 && breaks[0] % 5 == 0, "{breaks:?}");
        let second_row = at(1, 0.2, &editor, cx);
        cx.simulate_click(second_row, gpui::Modifiers::default());
        let head = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, _| editor.selection().head())
        };
        assert_eq!(head(cx), breaks[0]);
        // And the keys go by those rows: down is the start of the third.
        cx.simulate_keystrokes("down");
        assert_eq!(head(cx), breaks[1]);

        // Texts that come while another part of the file is in sight do not move it:
        // the line at the top stays there, though there are more rows above it.
        let top = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| {
                let row = (editor.scroll.y / f32::from(editor.options.line_height)) as usize;
                (editor.rows.line_at(row).0, row)
            })
        };
        editor.update(cx, |editor, cx| {
            editor.jump_to(Selection::cursor(text.len() - 5 * 150), cx)
        });
        let (line, row) = top(cx);
        assert!(line > 100);
        document.update(cx, |document, cx| {
            let texts = (1..40).map(|at| inline(at * 5, hint)).collect();
            document.set_inline_texts(hints.clone(), texts, cx);
        });
        let (after, row_after) = top(cx);
        assert_eq!(after, line);
        assert!(row_after > row + 5, "{row} {row_after}");
    }

    #[gpui::test]
    fn a_text_after_a_wrapped_line_has_a_row_of_its_own_if_it_does_not_fit(
        cx: &mut TestAppContext,
    ) {
        use crate::editor::tests::{at, click_in_the_editor};
        let (editor, cx) = open_editor("one\ntwo\nthree\nfour", cx);
        click_in_the_editor(cx);
        let width = editor.read_with(cx, |editor, _| {
            (f32::from(editor.text_area.width) / f32::from(editor.char_width)) as usize
        });
        let long: &'static str = Box::leak("m".repeat(width).into_boxed_str());
        let text = |line: usize, text: &'static str, at_cursor: bool| LineText {
            line,
            text: text.into(),
            color: None,
            hover: Some("more about it".into()),
            action: None,
            shown: match at_cursor {
                true => ShownAt::Cursor,
                false => ShownAt::EveryLine,
            },
        };
        let problems = owner(0, "problems");
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        document.update(cx, |document, cx| {
            // One that fits, one that does not, and one that does not but is shown only
            // where the cursor is.
            let texts = vec![
                text(0, "fits", false),
                text(1, long, false),
                text(3, long, true),
            ];
            document.set_line_texts(problems.clone(), texts, cx);
        });
        let rows = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| editor.drawn_rows.borrow().clone())
        };
        // Not wrapped, a row is a line: what is after it is scrolled to.
        assert_eq!(rows(cx), ["one", "two", "three", "four"]);
        cx.simulate_keystrokes("alt-z");
        let own = format!("> {long}");
        assert_eq!(rows(cx), ["one", "two", own.as_str(), "three", "four"]);

        // The keys go past that row, both ways, and a click in it is the end of its line.
        let head = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, _| editor.selection().head())
        };
        editor.update(cx, |editor, cx| editor.jump_to(Selection::cursor(5), cx));
        cx.simulate_keystrokes("down");
        assert_eq!(head(cx), 9);
        cx.simulate_keystrokes("up");
        assert_eq!(head(cx), 5);
        let in_it = at(2, 30.0, &editor, cx);
        cx.simulate_click(in_it, gpui::Modifiers::default());
        assert_eq!(head(cx), 7);
        // The text is under the pointer there, from the start of the row.
        let said = editor.update_in(cx, |editor, window, cx| {
            let under = editor.drawn_text_under(in_it, window, cx);
            under.and_then(|under| under.hover)
        });
        assert_eq!(said, Some("more about it".into()));

        // The cursor on the last line shows its text, which makes no row: it is cut.
        cx.simulate_keystrokes("cmd-down");
        assert_eq!(rows(cx), ["one", "two", own.as_str(), "three", "four"]);
        // Gone with its text.
        document.update(cx, |document, cx| {
            document.set_line_texts(problems.clone(), Vec::new(), cx);
        });
        assert_eq!(rows(cx), ["one", "two", "three", "four"]);
    }
}
