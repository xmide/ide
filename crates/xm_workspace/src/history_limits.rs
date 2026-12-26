//! What limits the history that the History tab shows (decision-108): words, an author, names
//! that point at commits, and a file. A row of the tab, under its header.

use std::fmt::Write as _;
use std::ops::Range;
use std::time::Duration;

use gpui::{
    Context, Div, Entity, Focusable, KeyDownEvent, SharedString, Subscription, Task, Window, div,
    prelude::*, px,
};
use xm_editor::{Editor, EditorEvent};
use xm_scm::{CommitName, HistoryQuery, NameKind};
use xm_theme::OneLine;

use crate::commits_tab::CommitsTab;
use crate::icon_button::Tooltip;
use crate::{CommandPalette, Notification, NotificationLevel, PaletteEvent, notify, read_names};

/// How long nothing is typed before it is looked for: the provider is not told that an answer
/// is not wanted any more.
const PAUSE: Duration = Duration::from_millis(400);

/// What the user limits a history to.
#[derive(Default)]
pub(crate) struct Limits {
    names: Vec<CommitName>,
    /// From the folder of the repository, with `/`.
    file: Option<String>,
    /// Lines of it, as it is in the base of the repository.
    lines: Option<Range<u32>>,
    /// Where the words and the author are typed, once the row was drawn.
    boxes: Option<[(Entity<Editor>, Subscription); 2]>,
    /// The pause after what was typed.
    typing: Option<Task<()>>,
    /// The names there are, that were asked for.
    asking: Option<Task<()>>,
}

impl Limits {
    pub(crate) fn query(&self, cx: &gpui::App) -> HistoryQuery {
        let typed = |at: usize| {
            let (editor, _) = &self.boxes.as_ref()?[at];
            // The editor learns later of what is not typed in it.
            let text = editor.read(cx).document().read(cx).buffer().text();
            Some(text.trim().to_owned()).filter(|it| !it.is_empty())
        };
        HistoryQuery {
            names: self.names.iter().map(|it| it.id.clone()).collect(),
            file: self.file.clone(),
            lines: self.lines.clone(),
            author: typed(1),
            text: typed(0),
        }
    }

    /// Those that are of one repository.
    pub(crate) fn forget_repository(&mut self) {
        (self.names, self.asking) = (Vec::new(), None);
        (self.file, self.lines) = (None, None);
    }

    /// All but the names, that is, what leaves out commits between others.
    pub(crate) fn clear_gaps(&mut self, cx: &mut gpui::App) {
        (self.file, self.lines) = (None, None);
        for (editor, _) in self.boxes.iter().flatten() {
            clear(editor, cx);
        }
    }

    /// The box that has the keyboard.
    fn focused(&self, window: &Window, cx: &gpui::App) -> Option<Entity<Editor>> {
        let mut all = self.boxes.iter().flatten();
        let its = all.find(|(it, _)| it.focus_handle(cx).is_focused(window))?;
        Some(its.0.clone())
    }
}

fn clear(editor: &Entity<Editor>, cx: &mut gpui::App) {
    let document = editor.read(cx).document().clone();
    let all = 0..document.read(cx).buffer().len();
    if !all.is_empty() {
        document.update(cx, |document, cx| document.replace(&[(all, "")], cx));
    }
}

fn kind(name: &CommitName) -> &'static str {
    match name.kind {
        NameKind::Branch => "Branch",
        NameKind::RemoteBranch => "Remote Branch",
        NameKind::Tag => "Tag",
        NameKind::Other => "",
    }
}

impl CommitsTab {
    /// Reads the history that the limits are for, if it is another.
    pub(crate) fn limit(&mut self, cx: &mut Context<Self>) {
        self.limits.typing = None;
        let query = self.limits.query(cx);
        let Some(history) = self.shown_history() else {
            return;
        };
        let before = history.read(cx).query().clone();
        if before == query {
            return;
        }
        // One that was gone to and not found yet is not looked for in what is found.
        if query.leaves_gaps() {
            self.stop_seeking();
        }
        // From what was looked for to what is around it.
        if before.leaves_gaps() && !query.leaves_gaps() {
            self.seek_chosen();
        }
        self.forget_place();
        history.update(cx, |history, cx| history.set_query(query, cx));
        cx.notify();
    }

    /// Not only the commits of a file.
    pub(crate) fn limit_to_no_file(&mut self, cx: &mut Context<Self>) {
        (self.limits.file, self.limits.lines) = (None, None);
        self.limit(cx);
    }

    /// Only the commits that changed a file, or some lines of it.
    pub(crate) fn limit_to_file(
        &mut self,
        file: String,
        lines: Option<Range<u32>>,
        cx: &mut Context<Self>,
    ) {
        self.limits.forget_repository();
        self.limits.clear_gaps(cx);
        (self.limits.file, self.limits.lines) = (Some(file), lines);
        self.limit(cx);
    }

    pub(crate) fn limit_to_name(&mut self, name: CommitName, cx: &mut Context<Self>) {
        if self.limits.names.iter().all(|it| it.id != name.id) {
            self.limits.names.push(name);
            self.limit(cx);
        }
    }

    /// Asks the provider for the names there are, and the user for one of them.
    fn choose_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(history) = self.shown_history().filter(|_| self.is_there(cx)) else {
            return;
        };
        let names = read_names(history.read(cx).repository(), cx);
        self.limits.asking = Some(cx.spawn_in(window, async move |this, cx| {
            let names = names.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.limits.asking = None;
                match names {
                    Ok(names) => this.offer_names(names, window, cx),
                    Err(error) => {
                        let text = format!("The branches cannot be read: {error}");
                        notify(
                            Notification::new(NotificationLevel::Error, "History", text),
                            cx,
                        );
                    }
                }
            });
        }));
    }

    fn offer_names(
        &mut self,
        mut names: Vec<CommitName>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        names.retain(|it| self.limits.names.iter().all(|chosen| chosen.id != it.id));
        let row = |(at, it): (usize, &CommitName)| {
            let (id, title) = (at.to_string(), it.title.clone());
            (id.into(), title.into(), kind(it).into())
        };
        let rows: Vec<(SharedString, SharedString, SharedString)> =
            names.iter().enumerate().map(row).collect();
        let (tab, id) = (cx.weak_entity(), cx.entity_id());
        let _ = self.workspace().clone().update(cx, |workspace, cx| {
            // The user may be somewhere else by now, and is not to be taken from there.
            let is_here = workspace.area.pane.read(cx).active_id() == Some(id);
            if !is_here || workspace.has_popup() {
                return;
            }
            let placeholder = "Only the commits of a branch or a tag";
            let picker =
                cx.new(|cx| CommandPalette::pick_with_details(rows, placeholder, window, cx));
            let chosen = cx.subscribe_in(&picker, window, {
                move |workspace, _, event: &PaletteEvent, window, cx| {
                    workspace.close_command_palette(window, cx);
                    let PaletteEvent::Confirmed(at) = event else {
                        return;
                    };
                    let name = at.parse().ok().and_then(|at: usize| names.get(at));
                    if let Some(name) = name.cloned() {
                        let _ = tab.update(cx, |tab, cx| tab.limit_to_name(name, cx));
                    }
                }
            });
            workspace.show_picker(picker, chosen, cx);
        });
    }

    /// What is typed in one of the boxes and is not for its text. Whether one has the keyboard.
    pub(crate) fn on_key_in_limits(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(editor) = self.limits.focused(window, cx) else {
            return false;
        };
        let is_empty = editor.read(cx).buffer().text().is_empty();
        match event.keystroke.key.as_str() {
            "enter" => self.limit(cx),
            "escape" if !is_empty => {
                clear(&editor, cx);
                self.limit(cx);
            }
            "escape" | "down" => self.focus_handle(cx).focus(window),
            _ => return true,
        }
        cx.stop_propagation();
        true
    }

    fn make_box(
        words: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<Editor>, Subscription) {
        let editor = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder(words);
            editor
        });
        let edited = cx.subscribe(&editor, |this, _, event, cx| {
            if matches!(event, EditorEvent::Edited) {
                this.limits.typing = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(PAUSE).await;
                    let _ = this.update(cx, |this, cx| this.limit(cx));
                }));
            }
        });
        (editor, edited)
    }

    pub(crate) fn render_limits(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let boxes = self.limits.boxes.get_or_insert_with(|| {
            ["Search messages, authors and ids", "Author"]
                .map(|words| Self::make_box(words, window, cx))
        });
        let [words, author] = boxes.each_ref().map(|(editor, _)| {
            let editor = div().flex_1().min_w_0().child(editor.clone());
            xm_theme::field(cx).min_w_0().child(editor)
        });
        let words = words.debug_selector(|| "history-words".into()).flex_1();
        let author = author.debug_selector(|| "history-author".into());
        let chip = |id: String, title: String, full: &str| {
            let selector = id.clone();
            let title = div().max_w(px(220.0)).one_line(title);
            let end = div().text_color(colors.text_muted).child("×");
            let says = SharedString::from(format!("Do not limit to {full}"));
            div()
                .id(SharedString::from(id))
                .debug_selector(|| selector)
                .tooltip(move |_, cx| cx.new(|_| Tooltip(says.clone())).into())
                .flex_none()
                .px_2()
                .py(px(3.0))
                .flex()
                .items_center()
                .gap_1()
                .rounded(px(5.0))
                .cursor_pointer()
                .bg(colors.list_selection_background)
                .child(title)
                .child(end)
        };
        let mut chips = Vec::new();
        for (at, name) in self.limits.names.iter().enumerate() {
            let id = name.id.clone();
            let chip = chip(
                format!("history-name-{at}"),
                name.title.clone(),
                &name.title,
            );
            chips.push(chip.on_click(cx.listener(move |this, _, _, cx| {
                this.limits.names.retain(|it| it.id != id);
                this.limit(cx);
            })));
        }
        if let Some(file) = &self.limits.file {
            // Its name says more than the folders it is in.
            let mut name = file.rsplit('/').next().unwrap_or(file).to_owned();
            match &self.limits.lines {
                Some(lines) if lines.len() > 1 => {
                    let _ = write!(name, ", lines {} to {}", lines.start + 1, lines.end);
                }
                Some(lines) => {
                    let _ = write!(name, ", line {}", lines.start + 1);
                }
                None => {}
            }
            let chip = chip("history-file".into(), name, file);
            chips.push(chip.on_click(cx.listener(|this, _, _, cx| {
                this.limit_to_no_file(cx);
            })));
        }
        let branch = xm_theme::button(false, cx)
            .id("history-branch")
            .debug_selector(|| "history-branch".into())
            .flex_none()
            .on_click(cx.listener(|this, _, window, cx| this.choose_name(window, cx)))
            .child("Branch…");
        // On a line of their own: the button stays where it was for the next one.
        let chips = (!chips.is_empty()).then(|| div().flex().flex_wrap().gap_1().children(chips));
        let line = div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex().flex_1().min_w_0().child(words))
            .child(div().flex().w(px(150.0)).child(author.flex_1()))
            .child(branch);
        div()
            .flex_none()
            .px_2()
            .py(px(5.0))
            .flex()
            .flex_col()
            .gap(px(5.0))
            .border_b_1()
            .border_color(colors.surface_border)
            .child(line)
            .children(chips)
    }
}
