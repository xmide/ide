//! Decorations: looks features give to stretches of a document's text.
//!
//! The editor does not know what a decoration means. A feature, its *owner*, gives the
//! document the ranges it wants styled ([`Document::set_range_decorations`]): a colour for
//! the text, one behind it, a line under it. Like the gutter's markers they belong to the
//! document and follow its text as it is edited, so they stay right between the moment the
//! text changes and the moment their owner has worked them out again. The editors showing
//! the document draw them over the syntax colours, for the lines on screen only.

use std::collections::BTreeMap;
use std::ops::Range;

use gpui::{Context, Hsla, SharedString};
use xm_text::SyntaxKind;
use xm_theme::ThemeColors;

use crate::display::{line_parts, merged_runs};
use crate::document::{Change, Document, DocumentEvent};
use crate::markers::line_start_after;

/// A feature that decorates text. Where two owners style the same text, the one that is
/// later by `order`, then by `name`, is drawn over the other.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DecorationOwner {
    pub order: u8,
    pub name: SharedString,
}

/// A colour of a decoration: one the theme has, which changes with the theme, or one given.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DecorationColor {
    /// The colour the theme gives a kind of code.
    Syntax(SyntaxKind),
    Color(Hsla),
}

impl DecorationColor {
    pub(crate) fn resolve(self, colors: &ThemeColors) -> Hsla {
        match self {
            Self::Syntax(kind) => colors.syntax.color(kind),
            Self::Color(color) => color,
        }
    }
}

/// How decorated text looks. What is `None` is left as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RangeStyle {
    /// The colour of the text.
    pub foreground: Option<DecorationColor>,
    /// The colour behind the text. Selected text shows the selection instead.
    pub background: Option<DecorationColor>,
    /// A straight line under the text.
    pub underline: Option<DecorationColor>,
}

impl RangeStyle {
    /// This style with `over` laid on it: what `over` says wins.
    fn under(self, over: Self) -> Self {
        Self {
            foreground: over.foreground.or(self.foreground),
            background: over.background.or(self.background),
            underline: over.underline.or(self.underline),
        }
    }
}

/// A stretch of a document's text and how to draw it. `range` is in buffer offsets (bytes).
#[derive(Clone, Debug, PartialEq)]
pub struct RangeDecoration {
    pub range: Range<usize>,
    pub style: RangeStyle,
}

/// The decorations of a document, by owner, each owner's sorted by where they start.
#[derive(Default)]
pub(crate) struct Decorations {
    sets: BTreeMap<DecorationOwner, Vec<RangeDecoration>>,
}

impl Decorations {
    pub(crate) fn is_empty(&self) -> bool {
        self.sets.is_empty()
    }

    /// Moves every decoration to where its text went: `changes` were made one after
    /// another. Text typed at the start of a decoration stays outside it, as does text
    /// typed at its end; text put inside it is part of it. One whose text is all gone is
    /// dropped.
    pub(crate) fn follow(&mut self, changes: &[Change]) {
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
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, UnderlineStyle, VisualTestContext, px, rgb};
    use xm_text::Selection;

    use super::*;
    use crate::Editor;
    use crate::editor::tests::open_editor;

    fn owner(order: u8, name: &'static str) -> DecorationOwner {
        DecorationOwner {
            order,
            name: name.into(),
        }
    }

    fn colour(hex: u32) -> Option<DecorationColor> {
        Some(DecorationColor::Color(rgb(hex).into()))
    }

    fn decoration(range: Range<usize>, style: RangeStyle) -> RangeDecoration {
        RangeDecoration { range, style }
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

        // Typed before: both move. Typed at the start or the end of `two`: outside it.
        decorations.follow(&[change(0..0, 2)]);
        assert_eq!(ranges(&decorations, &marks), [6..9, 10..15]);
        decorations.follow(&[change(6..6, 1), change(10..10, 1)]);
        assert_eq!(ranges(&decorations, &marks), [7..10, 12..17]);
        // Typed inside: part of it. Several changes are followed one after another.
        decorations.follow(&[change(8..8, 3), change(0..3, 0)]);
        assert_eq!(ranges(&decorations, &marks), [4..10, 12..17]);
        // Part of it deleted: what is left. All of it deleted: gone, with an owner that
        // has nothing left.
        decorations.follow(&[change(8..14, 0)]);
        assert_eq!(ranges(&decorations, &marks), [4..8, 8..11]);
        decorations.follow(&[change(2..8, 1)]);
        assert_eq!(ranges(&decorations, &marks), [Range { start: 3, end: 6 }]);
        assert!(!decorations.sets.contains_key(&others));
        decorations.follow(&[change(0..9, 0)]);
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
            underline: Some(DecorationColor::Syntax(SyntaxKind::Comment)),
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
        // `two` red on blue, `four` in the colour of comments, underlined.
        let on_blue = RangeStyle {
            foreground: colour(0xff0000),
            background: colour(0x0000ff),
            underline: None,
        };
        let comment = Some(DecorationColor::Syntax(SyntaxKind::Comment));
        let as_comment = RangeStyle {
            foreground: comment,
            background: None,
            underline: comment,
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
        let comment_colour = cx.update(|_, cx| xm_theme::colors(cx).syntax.comment);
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
                Some(comment_colour),
                None,
                Some(line(comment_colour))
            )]
        );

        // A theme's colour follows the theme.
        cx.update(|_, cx| xm_theme::set_theme(xm_theme::Theme::light(), cx));
        let light = xm_theme::Theme::light().colors.syntax.comment;
        assert_ne!(light, comment_colour);
        assert_eq!(drawn(&editor, 1, cx)[0].1, Some(light));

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
}
