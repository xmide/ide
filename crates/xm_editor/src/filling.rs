//! Filling in a snippet (`snippet.rs`): it is written at every cursor, and Tab goes through
//! its stops.
//!
//! [`Editor::insert_snippet`] writes it as one undo step and selects its first stop, with
//! its placeholder: what is typed takes its place, in every place the stop has. Tab goes
//! to the next stop and Shift-Tab back. At the last one, where the snippet ends, it is
//! over, and Tab indents again.
//!
//! It is also over when something else happens: Escape, a cursor that goes out of the
//! stop it is in, an edit outside it, an undo, or a change made in another editor of the
//! document. The stops follow what is written in them, so the ones after are where they
//! should be.

use std::ops::Range;

use gpui::Context;
use xm_text::{Selection, Selections};

use crate::editor::Editor;
use crate::snippet;

/// A snippet that is being filled in.
pub(crate) struct Filling {
    /// The version of the text the stops are for. In any other they are of no use:
    /// something other than this editor's typing changed it.
    version: u64,
    /// In the order Tab goes through them: the places of each, in the order of the text.
    stops: Vec<Vec<Range<usize>>>,
    /// The stop the cursors are in.
    current: usize,
}

impl Filling {
    /// Whether every cursor of `selections` is in the current stop, in the text of
    /// `version`.
    fn holds(&self, selections: &Selections, version: u64) -> bool {
        let places = &self.stops[self.current];
        let inside = |selection: Selection| {
            let range = selection.range();
            let around =
                |place: &Range<usize>| place.start <= range.start && range.end <= place.end;
            places.iter().any(around)
        };
        self.version == version && selections.iter().all(inside)
    }

    /// The text of version `from` became that of version `to` with `edits`, which are in
    /// order and in offsets of the old one. `false` if that is the end of it: an edit that
    /// is not inside the current stop.
    fn follow(&mut self, edits: &[(Range<usize>, &str)], from: u64, to: u64) -> bool {
        if self.version != from {
            return false;
        }
        self.version = to;
        // From the last: each leaves the ones before it where they were.
        for (range, text) in edits.iter().rev() {
            let moved = |offset: usize| offset - range.len() + text.len();
            let mut is_inside = false;
            for (index, places) in self.stops.iter_mut().enumerate() {
                let current = index == self.current;
                places.retain_mut(|place| {
                    let around = place.start <= range.start && range.end <= place.end;
                    // At the edge of another stop it is beside it, not in it.
                    let at_edge = range.is_empty()
                        && (range.start == place.start || range.start == place.end);
                    if around && (current || !at_edge) {
                        is_inside |= current;
                        place.end = moved(place.end);
                    } else if range.end <= place.start {
                        *place = moved(place.start)..moved(place.end);
                    } else if range.start < place.end {
                        // Replaced, or a part of it: it is no place to go to any more.
                        return false;
                    }
                    true
                });
            }
            if !is_inside {
                return false;
            }
        }
        true
    }
}

impl Editor {
    /// Writes the snippet `source` (see `snippet.rs` for what it can have) at every
    /// cursor, in place of what is selected, as one undo step, and selects its first stop.
    /// The snippets that write the name of the file have it from [`Self::set_file_name`].
    pub fn insert_snippet(&mut self, source: &str, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let ranges: Vec<_> = self.selections.iter().map(|it| it.range()).collect();
        let snippets = ranges
            .iter()
            .map(|range| self.snippet_at(source, range.clone(), cx));
        let snippets: Vec<_> = snippets.collect();
        let texts = snippets.iter().map(|it| it.text.as_str());
        let edits: Vec<_> = ranges.into_iter().zip(texts).collect();
        // Where each begins in the new text: after what the ones before it changed.
        let mut starts = Vec::with_capacity(edits.len());
        let mut grown = 0isize;
        for (range, text) in &edits {
            starts.push((range.start as isize + grown) as usize);
            grown += text.len() as isize - range.len() as isize;
        }
        self.close_undo_group(cx);
        self.replace_each(edits, cx);
        self.fill(snippets.into_iter().zip(starts).collect(), cx);
        self.close_undo_group(cx);
    }

    /// The name of the file the text is of, without its folders, for the snippets that
    /// write it. The editor does not know it otherwise.
    pub fn set_file_name(&mut self, name: Option<String>) {
        self.file_name = name;
    }

    /// The snippet `source` as it is written in place of `range` of the text: indented
    /// as the line it begins in, with the variables as they are there.
    pub(crate) fn snippet_at(
        &self,
        source: &str,
        range: Range<usize>,
        cx: &Context<Self>,
    ) -> snippet::Snippet {
        let point = self.buffer.offset_to_point(range.start).unwrap_or_default();
        let line = self.buffer.line_text(point.line).unwrap_or_default();
        let before = &line[..point.column.min(line.len())];
        let indent = &before[..before.len() - before.trim_start_matches([' ', '\t']).len()];
        let file_name = self.file_name.as_deref();
        let variable = |name: &str| match name {
            "TM_SELECTED_TEXT" if !range.is_empty() => {
                Some(self.buffer.text_in_range(range.clone()))
            }
            "TM_CURRENT_LINE" => Some(line.clone()),
            "TM_FILENAME" => file_name.map(str::to_owned),
            "TM_FILENAME_BASE" => file_name.map(|name| match name.rsplit_once('.') {
                Some((base, _)) if !base.is_empty() => base.to_owned(),
                _ => name.to_owned(),
            }),
            _ => None,
        };
        // A text field has one line.
        match self.single_line {
            true => snippet::parse(source, &variable),
            false => {
                let level = self.level_text(cx);
                snippet::parse(&snippet::indented(source, indent, &level), &variable)
            }
        }
    }

    /// These snippets were just written, each beginning at its offset of the text, in
    /// the order of the text: their first stop is selected, to be filled in.
    pub(crate) fn fill(&mut self, written: Vec<(snippet::Snippet, usize)>, cx: &mut Context<Self>) {
        // A text field has nothing to go through.
        if self.single_line || written.is_empty() {
            return;
        }
        // The stops of all of them: the last of each is where it ends, the others go by
        // their order.
        let numbered = |it: &(snippet::Snippet, usize)| it.0.stops.len() - 1;
        let most = written.iter().map(numbered).max().unwrap_or(0);
        let mut stops = vec![Vec::new(); most + 1];
        for (snippet, start) in &written {
            let last = snippet.stops.len() - 1;
            for (index, places) in snippet.stops.iter().enumerate() {
                let stop = if index == last { most } else { index };
                let places = places.iter().map(|it| start + it.start..start + it.end);
                stops[stop].extend(places);
            }
        }
        self.filling = Some(Filling {
            version: self.document_version,
            stops,
            current: 0,
        });
        self.go_to_stop(0, cx);
    }

    /// Whether a snippet is being filled in.
    pub fn fills_snippet(&self) -> bool {
        self.filling.is_some()
    }

    /// Selects the stop at `index`. At the last one the snippet is over.
    fn go_to_stop(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(filling) = &mut self.filling else {
            return;
        };
        filling.current = index;
        let places = filling.stops[index].iter();
        let selections = places.map(|place| Selection::new(place.start, place.end));
        let selections = Selections::from_all(selections, 0);
        if index + 1 == filling.stops.len() {
            self.filling = None;
        }
        if let Some(selections) = selections {
            self.set_selection(selections, cx);
        }
    }

    /// The snippet is over if the cursors are no longer in the stop they were put in.
    pub(crate) fn keep_filling(&mut self) {
        let holds = |filling: &Filling| filling.holds(&self.selections, self.document_version);
        if !self.filling.as_ref().is_some_and(holds) {
            self.filling = None;
        }
    }

    /// As [`Self::keep_filling`], after `edits` made the text of version `from`.
    pub(crate) fn fill_with(&mut self, edits: &[(Range<usize>, &str)], from: u64) {
        let to = self.document_version;
        if !self
            .filling
            .as_mut()
            .is_some_and(|it| it.follow(edits, from, to))
        {
            self.filling = None;
        }
    }

    /// Tab and Shift-Tab: to the next stop of the snippet that is being filled in, or
    /// `back` to the one before; `otherwise` when there is none.
    pub(crate) fn go_to_stop_or(
        &mut self,
        back: bool,
        otherwise: impl FnOnce(&mut Self, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) {
        self.keep_filling();
        let to = self.filling.as_ref().and_then(|filling| {
            // One with no place left (it was written over) is passed.
            let has_places = |index: &usize| !filling.stops[*index].is_empty();
            match back {
                true => (0..filling.current).rev().find(has_places),
                false => (filling.current + 1..filling.stops.len()).find(has_places),
            }
        });
        match to {
            Some(index) => self.go_to_stop(index, cx),
            None if back && self.filling.is_some() => {}
            None => {
                self.filling = None;
                otherwise(self, cx);
            }
        }
    }

    /// Escape: the snippet is left as it is.
    pub(crate) fn stop_filling(&mut self, cx: &mut Context<Self>) {
        self.filling = None;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use xm_text::Selections;

    use super::*;
    use crate::editor::tests::{click_in_the_editor, open_editor};
    use crate::indent::tests::state;

    /// Puts cursors at `offsets` and writes `source` there.
    fn insert(
        source: &str,
        offsets: &[usize],
        editor: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) {
        editor.update(cx, |editor, cx| {
            let cursors = Selections::cursors(offsets.iter().copied(), 0).unwrap();
            editor.set_selection(cursors, cx);
            editor.set_file_name(Some("deck.card".into()));
            editor.insert_snippet(source, cx);
        });
    }

    fn after(keys: &str, editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
        cx.simulate_keystrokes(keys);
        state(editor, cx)
    }

    fn typed(text: &str, editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
        cx.simulate_input(text);
        state(editor, cx)
    }

    fn fills(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> bool {
        editor.read_with(cx, |editor, _| editor.fills_snippet())
    }

    #[gpui::test]
    fn a_snippet_is_written_indented_and_tab_goes_through_its_stops(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("a {\n\t\n}\n", cx);
        click_in_the_editor(cx);
        insert("if ${1:cond} {\n\t${2:todo}\n}", &[5], &editor, cx);
        // Its lines are indented as the one it is in, and the first stop is selected.
        assert_eq!(state(&editor, cx), "a {\n\tif [cond> {\n\t\ttodo\n\t}\n}\n");
        // What is typed takes the place of the placeholder; the next stop follows it.
        assert_eq!(
            typed("ok", &editor, cx),
            "a {\n\tif ok| {\n\t\ttodo\n\t}\n}\n"
        );
        assert_eq!(
            after("tab", &editor, cx),
            "a {\n\tif ok {\n\t\t[todo>\n\t}\n}\n"
        );
        assert_eq!(
            after("shift-tab", &editor, cx),
            "a {\n\tif [ok> {\n\t\ttodo\n\t}\n}\n"
        );
        // Back at the first there is none before it: nothing happens.
        assert_eq!(
            after("shift-tab", &editor, cx),
            "a {\n\tif [ok> {\n\t\ttodo\n\t}\n}\n"
        );
        assert_eq!(
            after("tab", &editor, cx),
            "a {\n\tif ok {\n\t\t[todo>\n\t}\n}\n"
        );
        assert!(fills(&editor, cx));
        // After the last it ends at the end of the snippet, and Tab indents again.
        assert_eq!(
            after("tab", &editor, cx),
            "a {\n\tif ok {\n\t\ttodo\n\t}|\n}\n"
        );
        assert!(!fills(&editor, cx));
        assert_eq!(
            after("tab", &editor, cx),
            "a {\n\tif ok {\n\t\ttodo\n\t}\t|\n}\n"
        );
    }

    #[gpui::test]
    fn stops_with_the_same_number_are_written_together(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("", cx);
        click_in_the_editor(cx);
        insert("for ${1:i} in $2 { $1 }$0;", &[0], &editor, cx);
        assert_eq!(state(&editor, cx), "for [i> in  { [i> };");
        assert_eq!(typed("n", &editor, cx), "for n| in  { n| };");
        assert_eq!(typed("o", &editor, cx), "for no| in  { no| };");
        assert_eq!(after("tab", &editor, cx), "for no in | { no };");
        assert_eq!(typed("xs", &editor, cx), "for no in xs| { no };");
        // Back: what was written is the stop now.
        assert_eq!(after("shift-tab", &editor, cx), "for [no> in xs { [no> };");
        assert_eq!(after("tab tab", &editor, cx), "for no in xs { no }|;");
        assert!(!fills(&editor, cx));
    }

    #[gpui::test]
    fn a_snippet_is_written_at_every_cursor_with_its_variables(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("one\ntwo\n", cx);
        click_in_the_editor(cx);
        insert("<${1:x}>", &[0, 4], &editor, cx);
        assert_eq!(state(&editor, cx), "<[x>>one\n<[x>>two\n");
        assert_eq!(typed("y", &editor, cx), "<y|>one\n<y|>two\n");
        assert_eq!(after("tab", &editor, cx), "<y>|one\n<y>|two\n");

        // What is selected, the line, and the name of the file; one without a value has
        // its default, or nothing.
        let (editor, cx) = open_editor("abc def", cx);
        click_in_the_editor(cx);
        editor.update(cx, |editor, cx| {
            editor.set_selection(Selection::new(4, 7), cx);
            let source = "${TM_SELECTED_TEXT:none}/$TM_CURRENT_LINE/$TM_FILENAME/\
                          ${TM_FILENAME_BASE}/${NOTHING:${1:other}}/$NOTHING";
            editor.set_file_name(Some("deck.card".into()));
            editor.insert_snippet(source, cx);
        });
        let written = "abc def/abc def/deck.card/deck/[other>/";
        assert_eq!(state(&editor, cx), written);
        editor.update(cx, |editor, cx| {
            editor.select_all(cx);
            editor.set_file_name(None);
            editor.insert_snippet("${TM_SELECTED_TEXT:none}|$TM_FILENAME|", cx);
        });
        assert_eq!(
            state(&editor, cx),
            format!("{}||", written.replace(['[', '>'], "")) + "|"
        );
    }

    #[gpui::test]
    fn leaving_a_snippet_ends_it(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("", cx);
        click_in_the_editor(cx);
        let source = "a(${1:one}, ${2:two})";
        // Escape: Tab indents again.
        insert(source, &[0], &editor, cx);
        assert!(fills(&editor, cx));
        assert_eq!(after("escape", &editor, cx), "a([one>, two)");
        assert!(!fills(&editor, cx));
        assert_eq!(after("tab", &editor, cx), "a(\t|, two)");

        // One undo takes the whole snippet away, and it is over.
        assert_eq!(after("cmd-z cmd-z", &editor, cx), "|");
        insert(source, &[0], &editor, cx);
        assert_eq!(after("cmd-z", &editor, cx), "|");
        assert!(!fills(&editor, cx));
        assert_eq!(after("tab", &editor, cx), "\t|");
        cx.simulate_keystrokes("cmd-z");

        // The cursor moves inside the stop: it goes on. Out of it: it is over.
        insert(source, &[0], &editor, cx);
        assert_eq!(after("right left", &editor, cx), "a(on|e, two)");
        assert_eq!(typed("-", &editor, cx), "a(on-|e, two)");
        assert_eq!(after("tab", &editor, cx), "a(on-e, [two>)");
        assert_eq!(after("right right", &editor, cx), "a(on-e, two)|");
        assert!(!fills(&editor, cx));

        // Something written outside the stop ends it too.
        editor.update(cx, |editor, cx| {
            editor.select_all(cx);
            editor.insert_snippet(source, cx);
            assert!(editor.fills_snippet());
            editor.replace_each(vec![(0..1, "b")], cx);
            assert!(!editor.fills_snippet());
        });
    }
}
