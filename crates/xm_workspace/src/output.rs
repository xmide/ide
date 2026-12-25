//! Output: what running things print, kept in channels, and the panel of the bottom dock
//! that shows them.
//!
//! [`OutputChannels`] is a GPUI global. Whoever runs something (a language server, a plugin's
//! process, a run configuration) opens a channel for it and appends what it prints; the
//! channel stays, with its text, until it is removed, so it can still be read after its
//! source ended. Only the end of a long output is kept.
//!
//! [`OutputPanel`] lists the channels and shows the text of one in a read-only editor, so it
//! can be selected and copied, following its end while the view is at the end.

use std::collections::VecDeque;

use gpui::{
    AnyElement, AnyView, App, Context, Entity, Global, MouseButton, SharedString, Subscription,
    WeakEntity, Window, div, prelude::*, px,
};
use xm_editor::Editor;
use xm_text::{Buffer, Selections};

use crate::Workspace;
use crate::activity_bar::PanelDock;

/// How much text a channel keeps, in bytes. Past it the oldest lines are dropped.
pub const MAX_CHANNEL_SIZE: usize = 1024 * 1024;

/// One source's output.
struct Channel {
    id: SharedString,
    title: SharedString,
    /// The text, split at its line ends, which are not kept. The last one is the line being
    /// written: it has no end yet, and is empty right after one. Never empty.
    lines: VecDeque<SharedString>,
    /// The bytes of `lines`, a line end counted with each but the last.
    size: usize,
    limit: usize,
    /// Goes up whenever the text changes.
    revision: u64,
}

impl Channel {
    fn new(id: SharedString, title: SharedString) -> Self {
        Self {
            id,
            title,
            lines: VecDeque::from([SharedString::default()]),
            size: 0,
            limit: MAX_CHANNEL_SIZE,
            revision: 0,
        }
    }

    fn append(&mut self, text: &str) {
        // First of all: what is taken off below may be of this text.
        self.size += text.len();
        let mut pieces = text.split('\n');
        // The first piece goes on with the line being written.
        if let (Some(piece), Some(open)) = (pieces.next(), self.lines.back_mut()) {
            *open = format!("{open}{piece}").into();
        }
        for piece in pieces {
            // The line before this piece is now whole: a `\r` at its end was its line end's.
            if let Some(whole) = self.lines.back_mut()
                && let Some(without) = whole.strip_suffix('\r')
            {
                self.size -= 1;
                *whole = without.to_owned().into();
            }
            self.lines.push_back(piece.to_owned().into());
        }
        self.revision += 1;
        while self.size > self.limit && self.lines.len() > 1 {
            let dropped = self.lines.pop_front().map_or(0, |line| line.len() + 1);
            self.size -= dropped;
        }
        // One line without an end: its last half goes on, so that not each text cuts it.
        if let Some(open) = self.lines.back_mut().filter(|_| self.size > self.limit) {
            let from = open.ceil_char_boundary(open.len() - self.limit / 2);
            *open = open[from..].to_owned().into();
            self.size = open.len();
        }
    }

    fn end_line(&mut self) {
        if self.lines.back().is_some_and(|open| !open.is_empty()) {
            self.append("\n");
        }
    }

    fn clear(&mut self) {
        self.lines = VecDeque::from([SharedString::default()]);
        self.size = 0;
        self.revision += 1;
    }

    fn text(&self) -> String {
        let lines: Vec<&str> = self.lines.iter().map(AsRef::as_ref).collect();
        lines.join("\n")
    }
}

/// The output channels, in the order they were opened.
#[derive(Default)]
pub struct OutputChannels {
    channels: Vec<Channel>,
}

impl Global for OutputChannels {}

impl OutputChannels {
    /// Makes sure there is a channel with this id, empty if it is new, and gives it this
    /// title. The id is the source's own: nothing else should open the same one.
    pub fn open(&mut self, id: impl Into<SharedString>, title: impl Into<SharedString>) {
        let (id, title) = (id.into(), title.into());
        match self.find(&id) {
            Some(channel) => channel.title = title,
            None => self.channels.push(Channel::new(id, title)),
        }
    }

    /// Adds text at the end of a channel. Lines end at `\n` or `\r\n`; text without one at
    /// its end is continued by the next. Returns whether there is such a channel.
    pub fn append(&mut self, id: &str, text: &str) -> bool {
        self.find(id).map(|channel| channel.append(text)).is_some()
    }

    /// Ends the line being written in a channel, if there is something in it: what is added
    /// next starts a line. Returns whether there is such a channel.
    pub fn end_line(&mut self, id: &str) -> bool {
        self.find(id).map(Channel::end_line).is_some()
    }

    /// Empties a channel. Returns whether there is such a channel.
    pub fn clear(&mut self, id: &str) -> bool {
        self.find(id).map(Channel::clear).is_some()
    }

    /// Removes a channel with its text. Returns whether there was one.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.channels.len();
        self.channels.retain(|channel| channel.id.as_ref() != id);
        self.channels.len() != before
    }

    /// The id and the title of each channel.
    pub fn iter(&self) -> impl Iterator<Item = (&SharedString, &SharedString)> {
        let channels = self.channels.iter();
        channels.map(|channel| (&channel.id, &channel.title))
    }

    /// What a channel keeps of its text, its lines ended by `\n`.
    pub fn text(&self, id: &str) -> Option<String> {
        self.get(id).map(Channel::text)
    }

    fn get(&self, id: &str) -> Option<&Channel> {
        self.channels
            .iter()
            .find(|channel| channel.id.as_ref() == id)
    }

    fn find(&mut self, id: &str) -> Option<&mut Channel> {
        let mut channels = self.channels.iter_mut();
        channels.find(|channel| channel.id.as_ref() == id)
    }
}

/// The Output panel of the bottom dock: the channels on the left, the text of the chosen
/// one on the right.
pub struct OutputPanel {
    /// The channel the user chose. While there is none, or it is gone, the first one shows.
    chosen: Option<SharedString>,
    /// Shows the text. Read-only: the panel writes it through its document.
    editor: Entity<Editor>,
    /// The channel the editor has the text of, and at which revision.
    written: Option<(SharedString, u64)>,
    _channels: Subscription,
}

impl Workspace {
    /// Shows what is printed to `channel`, in the Output panel, for something the user just
    /// started. The keyboard stays where it is, unless it was in the panel this one takes
    /// the place of.
    pub(crate) fn show_output(&mut self, channel: SharedString, cx: &mut Context<Self>) {
        let window = self.dock_window(PanelDock::Bottom);
        let window = window.unwrap_or(self.main_window);
        let this = cx.weak_entity();
        // After whatever is going on now: what starts something may not have the window.
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    let id = SharedString::from(OutputPanel::ID);
                    match this.bottom_dock_focus.contains_focused(window, cx) {
                        true => this.show_bottom_panel(&id, window, cx),
                        false => drop(this.reveal_bottom_panel(&id, window, cx)),
                    }
                    this.choose_output(channel, cx);
                });
            });
        });
    }

    /// Has the Output panel, if it was ever shown, show `channel`.
    pub(crate) fn choose_output(&mut self, channel: SharedString, cx: &mut Context<Self>) {
        let view = self.bottom_panel_views.get(OutputPanel::ID);
        let panel = view.and_then(|(_, view)| view.clone().downcast::<OutputPanel>().ok());
        if let Some(panel) = panel {
            panel.update(cx, |panel, cx| panel.choose(channel, cx));
        }
    }
}

impl OutputPanel {
    /// The id the panel is registered under.
    pub const ID: &'static str = "output";

    /// What to give [`SidePanelRegistry::register`](crate::SidePanelRegistry::register).
    pub fn build() -> impl Fn(WeakEntity<Workspace>, &mut Window, &mut App) -> AnyView + 'static {
        |_workspace, window, cx| cx.new(|cx| Self::new(window, cx)).into()
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            let mut editor = Editor::new(Buffer::new(), window, cx);
            editor.set_read_only(true);
            editor
        });
        let mut panel = Self {
            chosen: None,
            editor,
            written: None,
            _channels: cx.observe_global::<OutputChannels>(|panel, cx| panel.write_text(cx)),
        };
        panel.write_text(cx);
        panel
    }

    /// The editor the text shows in.
    pub fn editor(&self) -> &Entity<Editor> {
        &self.editor
    }

    /// The channel whose text shows: the chosen one, or the first while that is not there.
    pub fn shown(&self, cx: &App) -> Option<SharedString> {
        let channels = cx.try_global::<OutputChannels>()?;
        let chosen = self.chosen.as_ref();
        let chosen = chosen.filter(|id| channels.get(id).is_some());
        let first = channels.channels.first().map(|channel| &channel.id);
        chosen.or(first).cloned()
    }

    /// Shows a channel's text.
    pub fn choose(&mut self, id: SharedString, cx: &mut Context<Self>) {
        self.chosen = Some(id);
        self.write_text(cx);
    }

    /// Empties the channel whose text shows.
    pub fn clear_shown(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.shown(cx) {
            cx.update_global::<OutputChannels, _>(|channels, _| channels.clear(&id));
        }
    }

    /// Gives the editor the text of the channel to show, if it does not have it. The end is
    /// followed while the view is there, and another channel starts at its end, with
    /// nothing selected.
    fn write_text(&mut self, cx: &mut Context<Self>) {
        let shown = self.shown(cx);
        let channels = cx.try_global::<OutputChannels>();
        let channel = shown.as_ref().and_then(|id| channels?.get(id));
        let state = channel.map(|channel| (channel.id.clone(), channel.revision));
        if state == self.written {
            return;
        }
        let text = channel.map(Channel::text).unwrap_or_default();
        let written = self.written.as_ref().map(|(id, _)| id);
        let another = written != shown.as_ref();
        self.written = state;
        self.editor.update(cx, |editor, cx| {
            let follows = another || editor.shows_end();
            let document = editor.document().clone();
            // What it has in common with the text before stays selected, if it was.
            document.update(cx, |document, cx| document.reload(&text, cx));
            if another {
                editor.set_selections(Selections::default(), cx);
            }
            if follows {
                editor.scroll_to_end(cx);
            }
        });
        cx.notify();
    }

    fn render_channels(&self, shown: Option<&SharedString>, cx: &mut Context<Self>) -> AnyElement {
        let colors = xm_theme::colors(cx);
        let channels = cx.try_global::<OutputChannels>();
        let channels: Vec<_> = channels.into_iter().flat_map(|all| all.iter()).collect();
        let rows = channels.into_iter().map(|(id, title)| {
            let chosen = id.clone();
            div()
                .id(SharedString::from(format!("output-channel-{id}")))
                .debug_selector(|| format!("output-channel-{id}"))
                .px_2()
                .py_0p5()
                .overflow_hidden()
                .whitespace_nowrap()
                .when(shown == Some(id), |row| {
                    row.bg(colors.list_selection_background)
                        .text_color(colors.text)
                })
                .hover(|row| row.bg(colors.list_selection_background))
                .on_click(cx.listener(move |this, _, _, cx| this.choose(chosen.clone(), cx)))
                .child(title.clone())
        });
        div()
            .id("output-channels")
            .w(px(200.0))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(colors.border)
            .text_xs()
            .text_color(colors.text_muted)
            .children(rows)
            .into_any_element()
    }
}

impl Render for OutputPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let shown = self.shown(cx);
        let channels = cx.try_global::<OutputChannels>();
        let channel = shown.as_ref().and_then(|id| channels?.get(id));
        let title = channel.map(|channel| channel.title.clone());
        let title = title.unwrap_or_default();

        let clear = div()
            .id("output-clear")
            .debug_selector(|| "output-clear".into())
            .px_2()
            .rounded_sm()
            .hover(|button| button.bg(colors.list_selection_background))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| this.clear_shown(cx)))
            .child("Clear");
        let header = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_0p5()
            .text_xs()
            .text_color(colors.text_muted)
            .whitespace_nowrap()
            .child(div().flex_1().overflow_hidden().child(title))
            .when(shown.is_some(), |header| header.child(clear));
        let text = shown.is_some().then(|| {
            let text = div().flex_1().min_h_0().flex();
            text.child(self.editor.clone())
        });
        let empty = shown.is_none().then(|| {
            let message = div().p_2().text_xs().text_color(colors.text_muted);
            message.child("Nothing has printed anything yet.")
        });

        div()
            .size_full()
            .flex()
            .children(
                shown
                    .is_some()
                    .then(|| self.render_channels(shown.as_ref(), cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(header)
                    .children(text)
                    .children(empty),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Modifiers, TestAppContext};

    #[test]
    fn a_channel_keeps_its_text_by_lines() {
        let mut channels = OutputChannels::default();
        channels.open("build", "Build");
        channels.open("server", "Server");
        assert!(!channels.append("gone", "nothing"));

        // Text is continued until its line ends; `\r\n` ends a line too, split anywhere.
        assert!(channels.append("build", "Compi"));
        assert!(channels.append("build", "ling\nfini"));
        assert!(channels.append("build", "shed\r"));
        assert!(channels.append("build", "\nwarning: \r kept\n"));
        let text = "Compiling\nfinished\nwarning: \r kept\n";
        assert_eq!(channels.text("build").as_deref(), Some(text));
        assert_eq!(channels.get("build").unwrap().size, text.len());
        assert_eq!(channels.text("server").as_deref(), Some(""));

        // Opened again: the same channel, with its text, under another title.
        channels.open("build", "Build (done)");
        let titles: Vec<_> = channels
            .iter()
            .map(|(_, title)| title.to_string())
            .collect();
        assert_eq!(titles, ["Build (done)", "Server"]);
        assert_eq!(channels.text("build").as_deref(), Some(text));

        assert!(channels.clear("build"));
        assert_eq!(channels.text("build").as_deref(), Some(""));
        assert_eq!(channels.get("build").unwrap().size, 0);

        // `\r\n` in the first text of a channel: new, or just emptied.
        for id in ["server", "build"] {
            assert!(channels.append(id, "7\r\n\r\n"));
            assert_eq!(channels.text(id).as_deref(), Some("7\n\n"));
            assert_eq!(channels.get(id).unwrap().size, 3);
        }
        assert!(channels.remove("build"));
        assert!(!channels.remove("build"));
        assert_eq!(channels.text("build"), None);
        assert!(!channels.clear("build"));
    }

    #[test]
    fn past_its_limit_a_channel_drops_its_oldest_lines() {
        let mut channel = Channel::new("log".into(), "Log".into());
        channel.limit = 12;
        channel.append("one\ntwo\nthree\n");
        // "one\n" went: 14 bytes were 2 too many.
        let text = |channel: &Channel| Vec::from_iter(channel.lines.iter().cloned()).join("\n");
        assert_eq!(text(&channel), "two\nthree\n");
        assert_eq!(channel.size, 10);
        channel.append("four");
        assert_eq!(text(&channel), "three\nfour");
        assert_eq!(channel.size, 10);
        // Of a line that is longer by itself the end is kept, by whole letters.
        channel.append(" and a lot more than the limít");
        assert_eq!(text(&channel), "limít");
        channel.append("\n");
        assert_eq!(text(&channel), "limít\n");
        assert_eq!(channel.size, 7);
    }

    #[gpui::test]
    fn the_panel_lists_the_channels_and_shows_and_clears_one(cx: &mut TestAppContext) {
        cx.update(xm_theme::init);
        let (panel, cx) = cx.add_window_view(OutputPanel::new);
        let shown = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            panel.read_with(cx, |panel, cx| panel.shown(cx).map(|id| id.to_string()))
        };
        let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
            let at = cx.debug_bounds(selector).expect("drawn").center();
            cx.simulate_click(at, Modifiers::default());
        };
        let text = |id: &'static str, cx: &mut gpui::VisualTestContext| {
            cx.read(|cx| cx.global::<OutputChannels>().text(id))
        };
        let change = |cx: &mut gpui::VisualTestContext, change: fn(&mut OutputChannels)| {
            cx.update(|_, cx| change(cx.default_global::<OutputChannels>()));
        };

        // No channel: nothing to choose or to clear.
        assert_eq!(shown(cx), None);
        assert!(cx.debug_bounds("output-clear").is_none());

        // The first channel shows until another is chosen.
        change(cx, |channels| {
            channels.open("server", "rust-analyzer");
            channels.open("build", "cargo build");
            channels.append("server", "indexing\n");
            channels.append("build", "Compiling\n");
        });
        assert_eq!(shown(cx).as_deref(), Some("server"));
        let (server, build) = ("output-channel-server", "output-channel-build");
        assert!(cx.debug_bounds(server).unwrap().bottom() <= cx.debug_bounds(build).unwrap().top());
        click(build, cx);
        assert_eq!(shown(cx).as_deref(), Some("build"));

        // Clear empties the one shown, and only it; it goes on taking text.
        click("output-clear", cx);
        assert_eq!(shown(cx).as_deref(), Some("build"));
        assert_eq!(text("build", cx).as_deref(), Some(""));
        assert_eq!(text("server", cx).as_deref(), Some("indexing\n"));
        change(cx, |channels| assert!(channels.append("build", "again\n")));
        assert_eq!(text("build", cx).as_deref(), Some("again\n"));

        // The chosen channel removed: the first one shows again.
        change(cx, |channels| assert!(channels.remove("build")));
        assert_eq!(shown(cx).as_deref(), Some("server"));
    }

    #[gpui::test]
    fn the_text_is_in_a_read_only_editor_that_follows_its_end(cx: &mut TestAppContext) {
        cx.update(xm_theme::init);
        let (panel, cx) = cx.add_window_view(OutputPanel::new);
        let editor = panel.read_with(cx, |panel, _| panel.editor().clone());
        let lines = |from: usize, to: usize| {
            let lines = (from..to).map(|line| format!("line {line}\n"));
            lines.collect::<String>()
        };
        let append = |id: &'static str, text: String, cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                let channels = cx.default_global::<OutputChannels>();
                channels.open(id, id);
                channels.append(id, &text);
            });
            cx.run_until_parked();
        };
        // (whether the end is in view, whether the text is as long as `lines(0, count)`)
        let state = |count: usize, cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| {
                let whole = editor.buffer().text() == lines(0, count);
                (editor.shows_end(), whole)
            })
        };
        let scroll_up = |cx: &mut gpui::VisualTestContext| {
            let at = cx.debug_bounds("output-clear").unwrap().center();
            cx.simulate_event(gpui::ScrollWheelEvent {
                position: at + gpui::point(px(-100.0), px(100.0)),
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(2000.0))),
                ..Default::default()
            });
        };

        // More than fits: the view is at the end, and stays there as more arrives.
        append("log", lines(0, 500), cx);
        assert_eq!(state(500, cx), (true, true));
        assert!(editor.read_with(cx, |editor, _| editor.is_read_only()));
        append("log", lines(500, 600), cx);
        assert_eq!(state(600, cx), (true, true));

        // Scrolled back by the user, it stays where it was put.
        scroll_up(cx);
        assert_eq!(state(600, cx), (false, true));
        append("log", lines(600, 700), cx);
        assert_eq!(state(700, cx), (false, true));

        // Another channel starts at its end, and the first one too when it is shown again.
        append("other", lines(0, 300), cx);
        panel.update(cx, |panel, cx| panel.choose("other".into(), cx));
        assert_eq!(state(300, cx), (true, true));
        panel.update(cx, |panel, cx| panel.choose("log".into(), cx));
        assert_eq!(state(700, cx), (true, true));

        // Cleared, the editor is empty.
        panel.update(cx, |panel, cx| panel.clear_shown(cx));
        assert_eq!(state(0, cx), (true, true));
    }
}
