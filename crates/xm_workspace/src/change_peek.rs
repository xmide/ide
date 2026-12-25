//! What changed at some lines of a file since its last version, shown under them: the lines as
//! they were and as they are, with buttons that go to the other changes of the file and one
//! that puts the lines back. A click on the mark that the lines have in the gutter opens it
//! (`changed_lines.rs`).
//!
//! It stays open while the file is edited, and is of the same change as long as there is one.

use std::ops::Range;
use std::sync::Arc;

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Pixels, Render,
    SharedString, Subscription, Task, WeakEntity, Window, div, prelude::*, px,
};
use xm_diff::Block;
use xm_editor::{Document, Editor};
use xm_text::{Buffer, Point, Selection};
use xm_theme::OneLine;

use crate::Workspace;
use crate::changed_lines::KnownChanges;
use crate::compared_text::{AROUND, ComparedText, Lines, Side};
use crate::line_actions::{ActOnLines, LineAction};

/// How high what is over the text is, and how many lines of it are shown before it scrolls.
const HEADER: Pixels = px(28.0);
const MOST_LINES: usize = 14;

/// What the user wants, with a button or a key.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PeekEvent {
    Step {
        forward: bool,
    },
    Revert,
    /// One of what its provider can do.
    Act(SharedString),
    Close,
}

struct ChangePeek {
    title: SharedString,
    /// The two versions of the lines.
    text: Entity<Editor>,
    lines: usize,
    /// What it is of: the block, the version before, and the new lines with those around.
    of: Option<(Block, Arc<str>, String)>,
    can_revert: bool,
    /// What the provider of the repository can do to it.
    actions: Vec<LineAction>,
    /// Finds the colours of the text.
    _reading: Task<()>,
}

impl EventEmitter<PeekEvent> for ChangePeek {}

impl Focusable for ChangePeek {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.text.focus_handle(cx)
    }
}

/// The one that is open.
pub(crate) struct OpenPeek {
    /// It goes with its tab.
    host: WeakEntity<Editor>,
    peek: Entity<ChangePeek>,
    /// Which of the changes of the file it is of.
    index: usize,
    _wants: Subscription,
}

impl ChangePeek {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = cx.new(|cx| {
            let mut editor = Editor::new(Buffer::new(), window, cx);
            editor.set_read_only(true);
            editor.show_only_text();
            editor
        });
        Self {
            title: SharedString::default(),
            text,
            lines: 0,
            of: None,
            can_revert: false,
            actions: Vec::new(),
            _reading: Task::ready(()),
        }
    }

    /// Shows the change at `index`; `new` is the text as it is now. Its colours come later:
    /// until then it has those it had.
    fn show(&mut self, of: &KnownChanges, new: String, index: usize, cx: &mut Context<Self>) {
        let side = |text: &str| Side {
            // Alone it ends a line in the editor, and not in what was compared.
            text: text.replace('\r', " "),
            spans: Vec::new(),
        };
        let mut sides = [side(&of.old), side(&new)];
        let compared = ComparedText::of_block(&sides[0], &sides[1], &of.blocks, index);
        self.lines = compared.kinds.len();
        self.text.update(cx, |editor, cx| {
            let document = editor.document().clone();
            document.update(cx, |document, cx| {
                // Before the text: they do not have to follow it.
                ComparedText::default().decorate(document, cx);
                document.reload(&compared.text, cx);
                compared.decorate(document, cx);
            });
            editor.set_line_labels(Some(compared.labels()), cx);
        });
        cx.notify();
        let Some(language) = crate::grammars::wanted_language(&of.path, cx) else {
            self._reading = Task::ready(());
            return;
        };
        let blocks = of.blocks.clone();
        let reading = cx.background_spawn(async move {
            for side in &mut sides {
                side.spans = xm_syntax::highlight(&language, &side.text);
            }
            ComparedText::of_block(&sides[0], &sides[1], &blocks, index).spans
        });
        self._reading = cx.spawn(async move |this, cx| {
            let spans = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.text.update(cx, |it, cx| it.set_highlights(spans, cx));
            });
        });
    }

    fn text_height(&self, cx: &App) -> Pixels {
        let line = self.text.read(cx).options().line_height;
        line * self.lines.clamp(1, MOST_LINES) as f32
    }

    /// With its border.
    fn height(&self, cx: &App) -> Pixels {
        HEADER + self.text_height(cx) + px(2.0)
    }
}

impl Render for ChangePeek {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let button = |id: &str, label: SharedString, event: PeekEvent| {
            let id = SharedString::from(format!("change-peek-{id}"));
            let button = div()
                .id(id.clone())
                .debug_selector(|| id.into())
                .flex_none();
            let button = button.px_1p5().rounded_sm().cursor_pointer();
            let button = button
                .hover(|it| it.bg(colors.list_selection_background))
                .child(label);
            button.on_click(cx.listener(move |_, _, _, cx| cx.emit(event.clone())))
        };
        let step = |forward| PeekEvent::Step { forward };
        let revert = button("revert", "Revert".into(), PeekEvent::Revert);
        let actions = self.actions.iter().map(|it| {
            let act = PeekEvent::Act(it.id.clone());
            button(&format!("act-{}", it.id), it.title.clone(), act)
        });
        let header = div()
            .h(HEADER)
            .flex_none()
            .px_2()
            .flex()
            .items_center()
            .gap_1()
            .text_color(colors.text_muted)
            .child(div().flex_1().min_w_0().one_line(self.title.clone()))
            .children(actions)
            .children(self.can_revert.then_some(revert))
            .child(button("previous", "↑".into(), step(false)))
            .child(button("next", "↓".into(), step(true)))
            .child(button("close", "×".into(), PeekEvent::Close));
        div()
            // Before the text of the two versions, which has uses of its own for the key.
            .capture_action(
                cx.listener(|_, _: &xm_editor::RemoveSecondaryCursors, _, cx| {
                    cx.emit(PeekEvent::Close);
                    cx.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(PeekEvent::Close);
                    cx.stop_propagation();
                }
            }))
            .h(self.height(cx))
            .flex()
            .flex_col()
            .border_y_1()
            .border_color(colors.accent)
            .bg(colors.elevated_background)
            .child(header)
            .child(div().h(self.text_height(cx)).child(self.text.clone()))
    }
}

/// What to replace in the text `new`, and with what, so that the lines of `block` are again
/// those of `old`.
fn reverting(old: &str, new: &str, block: &Block) -> (Range<usize>, String) {
    let (before, after) = (Lines::new(old, &[]), Lines::new(new, &[]));
    let lines = &old[before.ranges(&block.before)];
    let is_last = block.after.end == after.count();
    let (mut range, mut lines) = match (block.before.is_empty(), block.after.is_empty()) {
        (false, false) => (after.ranges(&block.after), lines.to_owned()),
        // With the line break before them, if there is none after.
        (true, _) if is_last => {
            let start = after.start(block.after.start).saturating_sub(1);
            (start..new.len(), String::new())
        }
        (true, _) => {
            let (start, end) = (after.start(block.after.start), after.start(block.after.end));
            (start..end, String::new())
        }
        (_, true) if is_last => (new.len()..new.len(), format!("\n{lines}")),
        (_, true) => {
            let at = after.start(block.after.start);
            (at..at, format!("{lines}\n"))
        }
    };
    // A line break of two characters is one: it is replaced whole.
    let is_inside = |at: usize| new[..at].ends_with('\r') && new[at..].starts_with('\n');
    if is_inside(range.end) {
        range.end += 1;
        lines.push('\n');
    }
    if is_inside(range.start) {
        range.start -= 1;
        lines.insert(0, '\r');
    }
    (range, lines)
}

/// The new lines of a block and those shown around them.
fn lines_near(editor: &Editor, block: &Block) -> String {
    let buffer = editor.buffer();
    let start = |line: usize| buffer.point_to_offset(Point::new(line, 0));
    let from = start(block.after.start.saturating_sub(AROUND)).unwrap_or(0);
    let to = start(block.after.end + AROUND).unwrap_or(buffer.len());
    buffer.text_in_range(from..to)
}

impl Workspace {
    /// The mark of the change at `index` was clicked: it is shown, or no longer if it was.
    pub(crate) fn click_line_change(
        &mut self,
        editor: &Entity<Editor>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = self.pane_of(editor.entity_id(), cx) {
            self.activate_pane(&pane, cx);
        }
        let open = self.change_peek.as_ref();
        if open.is_some_and(|it| it.index == index && it.host == *editor) {
            return self.leave_change_peek(window, cx);
        }
        self.show_change_peek(editor, index, window, cx);
    }

    /// Shows the change the cursor is in, or the first one after it.
    pub(crate) fn show_change_at_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor(cx) else {
            return;
        };
        let line = line_of_cursor(editor.read(cx));
        let document = editor.read(cx).document().read(cx);
        let changes = document.line_changes();
        // Those that were removed after the last line are at it.
        let index = changes
            .iter()
            .position(|it| it.lines.end > line || it.lines.start >= line);
        let last = changes.len().saturating_sub(1);
        self.show_change_peek(&editor, index.unwrap_or(last), window, cx);
    }

    /// Nothing happens if it is not known what changed: the text was edited a moment ago.
    fn show_change_peek(
        &mut self,
        editor: &Entity<Editor>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let document = editor.read(cx).document().clone();
        let Some(known) = self.known_changes(&document, cx) else {
            return;
        };
        if index >= known.blocks.len() {
            return;
        }
        // There is one view at a time under the lines of an editor.
        self.close_breakpoint_field(cx);
        self.close_rename_field(cx);
        self.close_change_peek(cx);
        let peek = cx.new(|cx| ChangePeek::new(window, cx));
        let wants = cx.subscribe_in(&peek, window, |this, peek, event, window, cx| {
            if this.change_peek.as_ref().is_none_or(|it| it.peek != *peek) {
                return;
            }
            match event {
                PeekEvent::Step { forward } => {
                    let host = this.change_peek.as_ref().and_then(|it| it.host.upgrade());
                    if let Some(host) = host {
                        this.step_changes_of(&host, *forward, window, cx);
                    }
                }
                PeekEvent::Revert => this.revert_peeked_change(window, cx),
                PeekEvent::Act(id) => this.act_on_peeked_change(id.clone(), window, cx),
                PeekEvent::Close => this.leave_change_peek(window, cx),
            }
        });
        peek.focus_handle(cx).focus(window);
        self.change_peek = Some(OpenPeek {
            host: editor.downgrade(),
            peek,
            index,
            _wants: wants,
        });
        self.fill_change_peek(&known, index, true, cx);
    }

    /// The open one is of the change at `index` now.
    fn fill_change_peek(
        &mut self,
        known: &KnownChanges,
        index: usize,
        makes_room: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = &mut self.change_peek else {
            return;
        };
        let Some(host) = open.host.upgrade() else {
            self.change_peek = None;
            return;
        };
        open.index = index;
        let peek = open.peek.clone();
        host.update(cx, |host, cx| {
            let block = &known.blocks[index];
            let height = peek.update(cx, |peek, cx| {
                peek.can_revert = !host.is_read_only();
                peek.title = format!("Change {} of {}", index + 1, known.blocks.len()).into();
                cx.notify();
                let of = (block.clone(), known.old.clone(), lines_near(host, block));
                let is_same = peek
                    .of
                    .as_ref()
                    .is_some_and(|it| it.0 == of.0 && Arc::ptr_eq(&it.1, &of.1) && it.2 == of.2);
                // Most of what is typed is somewhere else.
                if !is_same {
                    peek.of = Some(of);
                    peek.show(known, host.buffer().text(), index, cx);
                }
                peek.height(cx)
            });
            // Under the last of its lines, or the one after which they were removed.
            let line = block.after.end.saturating_sub(1);
            host.show_under_line(line, peek, cx);
            if makes_room {
                host.make_room_under(line, height, cx);
            }
        });
        self.offer_peeked_actions(cx);
    }

    /// The provider said something of a repository, or is about to be asked: what it can do to
    /// the change that is open may be other things.
    pub(crate) fn offer_peeked_actions(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.change_peek else {
            return;
        };
        let (peek, host) = (open.peek.clone(), open.host.upgrade());
        let document = host.map(|host| host.read(cx).document().clone());
        let actions = document.map(|it| self.line_actions_of_marks(&it, cx));
        let actions = actions.unwrap_or_default();
        peek.update(cx, |peek, cx| {
            if peek.actions != actions {
                peek.actions = actions;
                cx.notify();
            }
        });
    }

    /// Has the provider do its action to the change that is open.
    fn act_on_peeked_change(
        &mut self,
        action: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.change_peek.as_ref();
        let Some((host, index)) = open.and_then(|it| Some((it.host.upgrade()?, it.index))) else {
            return;
        };
        let document = host.read(cx).document().clone();
        let known = self.known_changes(&document, cx);
        let block = known.and_then(|it| it.blocks.get(index).cloned());
        if let Some((block, change)) = block.zip(self.change_of_marks(&document, cx)) {
            let version = document.read(cx).version();
            let wanted = ActOnLines {
                action,
                blocks: vec![[block.before, block.after]],
                document: Some((document, version)),
            };
            self.act_on_lines(change, wanted, window, cx);
        }
    }

    /// Takes it away, if it is open.
    pub(crate) fn close_change_peek(&mut self, cx: &mut Context<Self>) {
        let host = self.change_peek.take().and_then(|it| it.host.upgrade());
        if let Some(host) = host {
            host.update(cx, |host, cx| host.hide_under_line(cx));
        }
    }

    /// The user is done with it.
    fn leave_change_peek(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.change_peek.as_ref().and_then(|it| it.host.upgrade());
        self.close_change_peek(cx);
        if let Some(host) = host {
            host.focus_handle(cx).focus(window);
        }
    }

    /// Takes it away if it is of `document`, of which nothing is known any more.
    pub(crate) fn close_peek_of(&mut self, document: &Entity<Document>, cx: &mut Context<Self>) {
        if self.peeked_lines(document, cx).is_some() {
            self.close_change_peek(cx);
        }
    }

    /// Where the lines of the open one are now, if it is of `document`: they go with the marks,
    /// until there are others.
    pub(crate) fn peeked_lines(
        &self,
        document: &Entity<Document>,
        cx: &App,
    ) -> Option<Range<usize>> {
        let open = self.change_peek.as_ref()?;
        let host = open.host.upgrade()?;
        if host.read(cx).document() != document {
            return None;
        }
        let its = document.read(cx).line_changes().get(open.index);
        Some(its.map_or(0..0, |it| it.lines.clone()))
    }

    /// What changed in the file was found again: what is shown of it is what is at `lines`,
    /// or the nearest to them.
    pub(crate) fn follow_change_peek(&mut self, lines: Range<usize>, cx: &mut Context<Self>) {
        let open = self.change_peek.as_ref();
        let host = open.and_then(|it| it.host.upgrade());
        let document = host.map(|it| it.read(cx).document().clone());
        let known = document.and_then(|it| self.known_changes(&it, cx));
        let Some(known) = known else {
            return self.close_change_peek(cx);
        };
        let far = |it: &Block| {
            let after = it.after.start.saturating_sub(lines.end);
            after.max(lines.start.saturating_sub(it.after.end))
        };
        let nearest = (0..known.blocks.len()).min_by_key(|at| far(&known.blocks[*at]));
        if let Some(index) = nearest {
            self.fill_change_peek(&known, index, false, cx);
        }
    }

    /// Next Change and Previous Change in the file of the active tab.
    pub(crate) fn step_changed_lines(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = self.active_editor(cx) {
            self.step_changes_of(&editor, forward, window, cx);
        }
    }

    /// The cursor of `editor` goes to the next change or the one before, around and around,
    /// and what is shown under its lines, if something is, too.
    fn step_changes_of(
        &mut self,
        editor: &Entity<Editor>,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.change_peek.as_ref();
        let open = open.filter(|it| it.host == *editor).map(|it| it.index);
        let last = editor.read(cx).buffer().line_count() - 1;
        let changes = editor.read(cx).document().read(cx).line_changes();
        let starts: Vec<_> = changes.iter().map(|it| it.lines.start.min(last)).collect();
        if starts.is_empty() {
            return;
        }
        let count = starts.len();
        let line = line_of_cursor(editor.read(cx));
        let index = match (open, forward) {
            (Some(index), true) => (index + 1) % count,
            (Some(index), false) => (index + count - 1) % count,
            (None, true) => starts.iter().position(|it| *it > line).unwrap_or(0),
            (None, false) => starts
                .iter()
                .rposition(|it| *it < line)
                .unwrap_or(count - 1),
        };
        // Over what is shown, which is under the last of the lines: they may be many.
        let line = match open {
            Some(_) => starts[index].max(changes[index].lines.end.saturating_sub(1)),
            None => starts[index],
        };
        editor.update(cx, |editor, cx| {
            let at = editor.buffer().point_to_offset(Point::new(line, 0));
            editor.jump_to(Selection::cursor(at.unwrap_or(0)), cx);
        });
        if open.is_some() {
            self.show_change_peek(editor, index, window, cx);
        }
    }

    /// The title and the text of the open one.
    #[cfg(test)]
    pub(crate) fn peeked_change(&self, cx: &App) -> Option<String> {
        let peek = self.change_peek.as_ref()?.peek.read(cx);
        let text = peek.text.read(cx).buffer().text();
        Some(format!("{}\n{text}", peek.title))
    }

    /// Puts the lines back as they were, as one step of undo.
    fn revert_peeked_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.change_peek.as_ref();
        let Some((host, index)) = open.and_then(|it| Some((it.host.upgrade()?, it.index))) else {
            return;
        };
        let document = host.read(cx).document().clone();
        let known = self.known_changes(&document, cx);
        let Some(known) = known.filter(|_| !host.read(cx).is_read_only()) else {
            return;
        };
        self.leave_change_peek(window, cx);
        let text = document.read(cx).buffer().text();
        let (range, lines) = reverting(&known.old, &text, &known.blocks[index]);
        document.update(cx, |it, cx| it.replace(&[(range, &lines)], cx));
    }
}

fn line_of_cursor(editor: &Editor) -> usize {
    let head = editor.buffer().clip_offset(editor.selection().head());
    let at = editor.buffer().offset_to_point(head);
    at.map_or(0, |at| at.line)
}

#[cfg(test)]
mod tests {
    use xm_diff::{WhiteSpace, compare};

    use super::*;

    #[test]
    fn each_change_can_be_put_back() {
        let versions = [
            "a\nb\nc\n",
            "",
            "a",
            "a\nb",
            "b\nc",
            "a\nx\nc\n",
            "a\nc\n",
            "x\na\nb\nc\n\ny",
            "c\n",
            "a\r\nb\r\nc\r\n",
            "a\r\nx\r\ny\r\nc",
            "a\r\nb",
            "a\r",
        ];
        for old in versions {
            for new in versions {
                let mut text = Buffer::from(new);
                let count = compare(old, new, WhiteSpace::Counts).len();
                for _ in 0..count {
                    let now = text.text();
                    let blocks = compare(old, &now, WhiteSpace::Counts);
                    let (range, lines) = reverting(old, &now, &blocks[blocks.len() - 1]);
                    text.edit(range, &lines).unwrap();
                }
                assert_eq!(text.text(), old, "from {new:?}");
            }
        }
    }
}
