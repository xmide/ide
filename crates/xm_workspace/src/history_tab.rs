//! The Local History tab of a file: its versions on the left, the newest first, and on the
//! right what is different between the chosen one and the file as it is now, or the version
//! before it. A version is restored into the file's editor, as an edit that can be undone.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use gpui::{
    AnyElement, App, AppContext, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent,
    ScrollStrategy, SharedString, Stateful, Subscription, Task, UniformListScrollHandle,
    WeakEntity, Window, div, prelude::*, px, uniform_list,
};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use xm_editor::{Document, DocumentEvent, Editor, same_lines};
use xm_project::{History, HistoryFile, LineEnding, OpenError, OwnFiles, Version, VersionKind};
use xm_text::Buffer;
use xm_theme::OneLine;

use crate::compared_text::{ComparedText, LineKind, Side};
use crate::custom_editors::CustomEditorView;
use crate::file_tab::tab_title;
use crate::local_history::LocalHistory;
use crate::{GrammarRegistry, SessionStore, Workspace};

/// How long after an edit of the file it is compared again.
const EDITED: Duration = Duration::from_millis(300);

const ROW_HEIGHT: gpui::Pixels = px(44.0);
const LIST_WIDTH: gpui::Pixels = px(230.0);

/// What the chosen version is compared with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Against {
    /// The file: what changed since the version.
    Now,
    /// The version before it: what changed with it.
    Before,
}

pub(crate) struct HistoryTab {
    workspace: WeakEntity<Workspace>,
    /// The file as this window has it, and as the history does.
    path: PathBuf,
    of: HistoryFile,
    /// The same, as the history tells of it, once it is known.
    real: Option<HistoryFile>,
    /// Whether it is one of the IDE itself, of which nothing is kept.
    is_own: bool,
    pub(crate) versions: Vec<Version>,
    pub(crate) chosen: Option<Version>,
    pub(crate) against: Against,
    /// The text of the chosen version, once it was read.
    text: Option<String>,
    /// How many lines were added and removed, and what is left out at the end.
    counts: (usize, usize, usize),
    /// What there is to say in place of the differences.
    pub(crate) message: Option<SharedString>,
    pub(crate) editor: Entity<Editor>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// Reading the versions, and comparing them. Dropping one gives it up.
    _reading: Task<()>,
    _comparing: Task<()>,
    /// The document of the file, if it is open.
    edited: Option<(WeakEntity<Document>, Subscription)>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for HistoryTab {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl HistoryTab {
    /// The file it is of.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    fn new(
        (workspace, of): (WeakEntity<Workspace>, HistoryFile),
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = cx.new(|cx| {
            let mut editor = Editor::new(Buffer::new(), window, cx);
            editor.set_read_only(true);
            editor
        });
        let subscriptions = vec![
            // The history says so each time that it keeps something.
            cx.observe_global::<LocalHistory>(|this, cx| {
                let history = cx.try_global::<LocalHistory>();
                let kept = history.and_then(LocalHistory::kept);
                let real = this.real.as_ref();
                let is_its = real.zip(kept).is_none_or(|(real, kept)| {
                    real.machine == kept.machine && real.path.starts_with(&kept.path)
                });
                if is_its {
                    this.read(cx);
                }
            }),
            // The colours of its language may be there now.
            cx.observe_global::<GrammarRegistry>(Self::compare),
        ];
        let mut this = Self {
            workspace,
            of,
            real: None,
            path,
            is_own: false,
            versions: Vec::new(),
            chosen: None,
            against: Against::Now,
            text: None,
            counts: (0, 0, 0),
            message: Some("Reading…".into()),
            editor,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            _reading: Task::ready(()),
            _comparing: Task::ready(()),
            edited: None,
            _subscriptions: subscriptions,
        };
        this.read(cx);
        this
    }

    /// Reads the versions again. The chosen one stays, if it is still there: another of the
    /// same moment is it, as one seen changed that turned out to be saved. If not, and at
    /// first, the newest is chosen.
    fn read(&mut self, cx: &mut Context<Self>) {
        let Some(history) = cx.try_global::<LocalHistory>().map(LocalHistory::folder) else {
            return;
        };
        let (of, sessions) = (self.of.clone(), SessionStore::folder(cx));
        let reading = cx.background_spawn(async move {
            let versions = History::new(history).versions(&of);
            let own = || OwnFiles::new(sessions.as_deref());
            let is_own = of.machine.is_none() && own().has(&of.path);
            (History::real(&of), is_own, versions)
        });
        self._reading = cx.spawn(async move |this, cx| {
            let (real, is_own, versions) = reading.await;
            let _ = this.update(cx, |this, cx| {
                let is_it = |it: &&Version| Some(it.at) == this.chosen.map(|chosen| chosen.at);
                let chosen = versions.iter().find(is_it).or(versions.first()).copied();
                (this.real, this.is_own) = (Some(real), is_own);
                this.versions = versions;
                if this.chosen != chosen {
                    (this.chosen, this.text) = (chosen, None);
                }
                this.compare(cx);
            });
        });
    }

    pub(crate) fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(version) = self.versions.get(index) else {
            return;
        };
        self.scroll.scroll_to_item(index, ScrollStrategy::Top);
        if self.chosen != Some(*version) {
            (self.chosen, self.text) = (Some(*version), None);
            self.compare(cx);
        }
    }

    pub(crate) fn compare_with(&mut self, against: Against, cx: &mut Context<Self>) {
        self.against = against;
        self.compare(cx);
    }

    fn chosen_index(&self) -> Option<usize> {
        let chosen = self.chosen?;
        self.versions.iter().position(|it| *it == chosen)
    }

    /// Works out what is different, away from this thread. What was shown stays until then.
    /// Not to be called while the workspace is updated: it is read.
    fn compare(&mut self, cx: &mut Context<Self>) {
        // The versions are being read for the first time.
        if self.real.is_none() {
            return;
        }
        cx.notify();
        let Some((chosen, index)) = self.chosen.zip(self.chosen_index()) else {
            let nothing = match self.is_own {
                true => "No versions are kept of the files of xmide itself: they can have secrets.",
                false => {
                    "No versions of this file are kept yet: one is with each save, and when \
                     another program changes it."
                }
            };
            return self.show(Err(nothing.into()), cx);
        };
        let Some((history, workspace)) = cx
            .try_global::<LocalHistory>()
            .map(LocalHistory::folder)
            .zip(self.workspace.upgrade())
        else {
            return;
        };
        let (of, path, against) = (self.of.clone(), self.path.clone(), self.against);
        let before = self.versions.get(index + 1).copied();
        // What the file has now: with what was not saved, if it is open.
        let document = workspace.read(cx).document_at(&path, cx);
        self.follow(document.as_ref(), cx);
        let open = document.map(|document| document.read(cx).buffer().clone());
        let files = workspace.read(cx).files();
        let language = crate::grammars::wanted_language(&path, cx);

        let work = cx.background_spawn(async move {
            let history = History::new(history);
            let text = |version| {
                let text = history.text(&of, version);
                text.map_err(|_| SharedString::from("This version is not kept any more."))
            };
            let chosen = text(chosen)?;
            let sides = match against {
                Against::Before => match before.map(text) {
                    Some(before) => before.map(|before| (before, chosen.clone())),
                    None => Err("There is no version before this one.".into()),
                },
                Against::Now => {
                    let now = match open {
                        Some(buffer) => Ok(buffer.text()),
                        None => match files.read_text(&path).await {
                            Ok(file) => Ok(file.text),
                            // It is gone: everything was removed since.
                            Err(OpenError::Io(error)) if error.kind() == ErrorKind::NotFound => {
                                Ok(String::new())
                            }
                            Err(error) => Err(SharedString::from(error.to_string())),
                        },
                    };
                    now.map(|now| (chosen.clone(), now.replace("\r\n", "\n")))
                }
            };
            let side = |text: String| {
                // Alone it ends a line in the editor, and not in what is compared.
                let text = text.replace('\r', " ");
                let language = language.as_ref();
                let spans = language.map(|language| xm_syntax::highlight(language, &text));
                let spans = spans.unwrap_or_default();
                Side { text, spans }
            };
            let compared = sides.map(|(old, new)| ComparedText::new(&side(old), &side(new)));
            Ok((chosen, compared))
        });
        self._comparing = cx.spawn(async move |this, cx| {
            let compared = work.await;
            let _ = this.update(cx, |this, cx| {
                let (text, compared) = match compared {
                    Ok((text, compared)) => (Some(text), compared),
                    Err(why) => (None, Err(why)),
                };
                this.text = text;
                this.show(compared, cx);
            });
        });
    }

    /// Whether `document` is the one the file had when it was last compared.
    fn follows(&self, document: Option<&Entity<Document>>) -> bool {
        let followed = self.edited.as_ref().map(|(it, _)| it.entity_id());
        followed == document.map(Entity::entity_id)
    }

    /// Compares again when `document`, that of the file, is edited.
    fn follow(&mut self, document: Option<&Entity<Document>>, cx: &mut Context<Self>) {
        if self.follows(document) {
            return;
        }
        self.edited = document.map(|document| {
            let edited = cx.subscribe(document, |this, _, event, cx| {
                if !matches!(event, DocumentEvent::Changed(_)) || this.against != Against::Now {
                    return;
                }
                this._comparing = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(EDITED).await;
                    let _ = this.update(cx, |this, cx| this.compare(cx));
                });
            });
            (document.downgrade(), edited)
        });
    }

    /// Shows what was found, or says why there is nothing to show.
    fn show(&mut self, compared: Result<ComparedText, SharedString>, cx: &mut Context<Self>) {
        let (compared, message) = match compared {
            Ok(compared) => {
                let message = compared.is_empty().then(|| match self.against {
                    Against::Now => "The file has the same text now.".into(),
                    Against::Before => "The version before it has the same text.".into(),
                });
                (compared, message)
            }
            Err(why) => (ComparedText::default(), Some(why)),
        };
        self.message = message;
        self.counts = (
            compared.count(LineKind::Added),
            compared.count(LineKind::Removed),
            compared.left_out_after,
        );
        self.editor.update(cx, |editor, cx| {
            let document = editor.document().clone();
            // What was folded was of another comparison.
            editor.unfold_all(cx);
            document.update(cx, |document, cx| {
                // Before the text: they do not have to follow it.
                ComparedText::default().decorate(document, cx);
                document.reload(&compared.text, cx);
                compared.decorate(document, cx);
            });
            editor.set_line_labels(Some(compared.labels()), cx);
            editor.set_highlights(compared.spans, cx);
        });
        cx.notify();
    }

    /// Whether the text of the chosen version was read.
    pub(crate) fn can_restore(&self) -> bool {
        self.text.is_some()
    }

    /// Puts the text of the chosen version in the file's editor.
    pub(crate) fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.text.clone() {
            let path = self.path.clone();
            let _ = self.workspace.update(cx, |workspace, cx| {
                workspace.restore_version(path, text, window, cx);
            });
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(chosen) = self.chosen_index() else {
            return;
        };
        if event.keystroke.modifiers.modified() {
            return;
        }
        let next = match event.keystroke.key.as_str() {
            "up" => chosen.saturating_sub(1),
            "down" => (chosen + 1).min(self.versions.len() - 1),
            "home" => 0,
            "end" => self.versions.len() - 1,
            _ => return,
        };
        cx.stop_propagation();
        self.choose(next, cx);
    }

    fn render_version(
        &self,
        index: usize,
        now: &(TimeZone, Date),
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let colors = xm_theme::colors(cx);
        let version = *self.versions.get(index)?;
        let from = match version.kind {
            VersionKind::Before => "Before a change",
            VersionKind::Saved => "Saved",
            VersionKind::Changed => "Changed by another program",
        };
        let is_chosen = self.chosen == Some(version);
        let when = when(version.time(), &now.0, now.1);
        let row = div()
            .id(("history-version", index))
            .debug_selector(move || format!("history-version-{index}"))
            .w_full()
            .h(ROW_HEIGHT)
            .px_3()
            .flex()
            .flex_col()
            .justify_center()
            .when(is_chosen, |row| row.bg(colors.list_selection_background))
            .hover(|row| row.bg(colors.list_selection_background))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus.focus(window);
                this.choose(index, cx);
            }))
            .child(div().one_line(when))
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(colors.text_muted)
                    .one_line(from),
            );
        Some(row)
    }

    fn render_header(&self, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let choice = |name: &'static str, against: Against, cx: &mut Context<Self>| {
            let is_chosen = self.against == against;
            div()
                .id(name)
                .debug_selector(move || format!("history-{name}"))
                .px_2()
                .py(px(3.0))
                .rounded(px(5.0))
                .cursor_pointer()
                .when(is_chosen, |it| it.bg(colors.list_selection_background))
                .when(!is_chosen, |it| it.text_color(colors.text_muted))
                .on_click(cx.listener(move |this, _, _, cx| this.compare_with(against, cx)))
                .child(name)
        };
        let choices = div()
            .flex()
            .gap_1()
            .child(choice("Changes Since", Against::Now, cx))
            .child(choice("Changes Made", Against::Before, cx));
        let (added, removed, _) = self.counts;
        let counts = self.message.is_none().then(|| {
            let counts = div().flex().gap_2();
            let counts = counts.child(
                div()
                    .text_color(colors.test_passed)
                    .child(format!("+{added}")),
            );
            counts.child(
                div()
                    .text_color(colors.test_failed)
                    .child(format!("−{removed}")),
            )
        });
        let restore = self.can_restore().then(|| {
            xm_theme::button(true, cx)
                .id("history-restore")
                .debug_selector(|| "history-restore".into())
                .on_click(cx.listener(|this, _, window, cx| this.restore(window, cx)))
                .child("Restore")
        });
        div()
            .flex_none()
            .h(px(40.0))
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .border_b_1()
            .border_color(colors.surface_border)
            .child(choices)
            .children(counts)
            .child(div().flex_1())
            .children(restore)
    }

    fn render_compared(&self, cx: &App) -> AnyElement {
        let colors = xm_theme::colors(cx);
        let note = |text: SharedString| {
            div()
                .flex_none()
                .px_3()
                .py_1()
                .text_color(colors.text_muted)
                .child(text)
        };
        if let Some(message) = self.message.clone() {
            return note(message).p_3().into_any_element();
        }
        let rest = self.counts.2;
        let rest = (rest > 0).then(|| note(same_lines(rest).into()));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(self.editor.clone()))
            .children(rest)
            .into_any_element()
    }
}

/// When a version was kept, as the user counts time: the day, if it is not today, and the
/// time.
fn when(time: SystemTime, zone: &TimeZone, today: Date) -> SharedString {
    let since = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let Ok(at) = Timestamp::from_second(i64::try_from(since.as_secs()).unwrap_or(i64::MAX)) else {
        return SharedString::default();
    };
    let at = at.to_zoned_datetime(zone.clone());
    let clock = at.strftime("%H:%M:%S");
    if at.date() == today {
        return format!("Today {clock}").into();
    }
    if Some(at.date()) == today.yesterday().ok() {
        return format!("Yesterday {clock}").into();
    }
    format!("{} {clock}", at.strftime("%-d %b %Y")).into()
}

impl Render for HistoryTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let count = self.versions.len();
        let rows = cx.processor(|this: &mut Self, range: std::ops::Range<usize>, _, cx| {
            let zone = TimeZone::system();
            let today = Timestamp::now().to_zoned_datetime(zone.clone()).date();
            let now = (zone, today);
            let rows = range.filter_map(|index| this.render_version(index, &now, cx));
            rows.collect::<Vec<_>>()
        });
        let versions = uniform_list("history-versions", count, rows)
            .track_scroll(self.scroll.clone())
            .size_full();
        div()
            .size_full()
            .flex()
            .bg(colors.editor_background)
            .text_color(colors.text)
            .text_size(px(13.0))
            .child(
                div()
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::key_down))
                    .flex_none()
                    .w(LIST_WIDTH)
                    .h_full()
                    .border_r_1()
                    .border_color(colors.surface_border)
                    .child(versions),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(self.render_header(cx))
                    .child(self.render_compared(cx)),
            )
    }
}

impl Workspace {
    /// Local History of Active File: goes to the tab with the versions of the file of the
    /// active tab. Nothing happens if it shows no file.
    pub(crate) fn show_history_of_active_file(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active = self.area.pane.read(cx).active_id();
        let Some(active) = active else {
            return;
        };
        let file = self
            .open_files
            .iter()
            .find(|file| file.views.contains(&active));
        if let Some(path) = file.map(|file| file.path.clone()) {
            self.show_history(&path, window, cx);
        }
    }

    /// Goes to the tab with the versions of the file at `path`, opened first if there is
    /// none.
    pub fn show_history(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.history_tabs.retain(|tab| tab.upgrade().is_some());
        let open = self.history_tabs.iter().filter_map(WeakEntity::upgrade);
        let whose = (cx.weak_entity(), self.history_file(path));
        let mut open = open.filter(|tab| {
            let tab = tab.read(cx);
            tab.path == path && tab.of == whose.1
        });
        let open = open.find(|tab| self.pane_of(tab.entity_id(), cx).is_some());
        if let Some(tab) = open {
            self.show_tab(tab.entity_id(), window, cx);
            // The file may have been written since, if nothing of it was kept.
            return cx.defer(move |cx| tab.update(cx, |tab, cx| tab.compare(cx)));
        }
        self.learn_real_path(path, cx);
        let tab = cx.new(|cx| HistoryTab::new(whose, path.to_path_buf(), window, cx));
        self.history_tabs.push(tab.downgrade());
        self.open_view_tab(
            history_title(path),
            CustomEditorView::new(tab, cx),
            window,
            cx,
        );
    }

    /// Goes to the editor of the file at `path` and puts `text` in it, as one edit that can
    /// be undone and is not saved. If the file is gone, in a new tab without a file.
    fn restore_version(
        &mut self,
        path: PathBuf,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_open = self.document_at(&path, cx).is_some();
        let stamp = self.files.stamp(&path);
        let then = move |this: &mut Self,
                         stamp: Option<xm_project::FileStamp>,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
            let text = std::rc::Rc::new(text);
            if is_open || stamp.is_some() {
                this.open_file(&path, window, cx);
                if let Some(document) = this.document_at(&path, cx) {
                    return document.update(cx, |document, cx| put_text(document, &text, cx));
                }
                let read = text.clone();
                let is_put = this.in_active_editor(cx, move |_, editor, cx| {
                    let document = editor.read(cx).document().clone();
                    document.update(cx, |document, cx| put_text(document, &read, cx));
                });
                if is_put || this.is_reading_active_file(cx) {
                    return;
                }
            }
            // It is gone, or is not a text now.
            this.open_untitled_tab(window, cx);
            this.in_active_editor(cx, move |_, editor, cx| {
                let document = editor.read(cx).document().clone();
                document.update(cx, |document, cx| put_text(document, &text, cx));
            });
        };
        self.after_files(stamp, window, cx, then).detach();
    }

    /// The document of the file at `path`, however its tab spells it.
    pub(crate) fn document_at(&self, path: &Path, cx: &App) -> Option<Entity<Document>> {
        let mut files = self.open_files.iter();
        let file = files.find(|file| self.same_file(&file.path, path))?;
        file.views.iter().find_map(|view| {
            self.pane_of(*view, cx)?;
            self.view_document(*view, cx)
        })
    }

    /// A tab was opened or closed: the files of the histories may have another text now, that
    /// of an editor or that of the disk.
    pub(crate) fn look_for_histories(&mut self, cx: &mut Context<Self>) {
        for tab in self.history_tabs.iter().filter_map(WeakEntity::upgrade) {
            let its = tab.read(cx);
            let document = self.document_at(&its.path, cx);
            if its.against == Against::Now && !its.follows(document.as_ref()) {
                // Once the workspace can be read.
                cx.defer(move |cx| tab.update(cx, |tab, cx| tab.compare(cx)));
            }
        }
    }

    /// The tabs with the history of the file at `from`, or of those in it, go on with the file
    /// at `to`. What was kept of it goes there with [`Keeper::renamed`], said before.
    pub(crate) fn move_histories(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        for tab in self
            .history_tabs
            .clone()
            .iter()
            .filter_map(WeakEntity::upgrade)
        {
            let Ok(inside) = tab.read(cx).path.strip_prefix(from).map(Path::to_path_buf) else {
                continue;
            };
            let path = match inside.as_os_str().is_empty() {
                true => to.to_path_buf(),
                false => to.join(inside),
            };
            if let Some(history) = cx.try_global::<LocalHistory>() {
                history.tell(self.history_file(&path));
            }
            self.set_tab_title(tab.entity_id(), history_title(&path), cx);
            let of = self.history_file(&path);
            // Read again when they are there: what is shown stays until then.
            tab.update(cx, |tab, _| {
                (tab.path, tab.of, tab.real) = (path, of, None);
                tab._reading = Task::ready(());
            });
        }
    }
}

fn history_title(path: &Path) -> String {
    format!("History: {}", tab_title(path))
}

/// Makes `text`, whose line breaks are all `\n`, that of the document, which keeps its own:
/// only what is different is changed.
fn put_text(document: &mut Document, text: &str, cx: &mut Context<Document>) {
    let now = document.buffer().text();
    let text = match LineEnding::detect(&now) {
        LineEnding::Lf => text.to_owned(),
        LineEnding::CrLf => text.replace('\n', "\r\n"),
    };
    if let Some((range, put)) = xm_lsp::difference(&now, &text) {
        // Refused if it starts or ends inside a line break, where the text has both kinds.
        if !document.replace(&[(range, put)], cx) {
            document.replace(&[(0..now.len(), &text)], cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn when_a_version_was_kept_is_said_as_the_user_counts_time() {
        let zone = TimeZone::fixed(jiff::tz::offset(2));
        let today = jiff::civil::date(2026, 12, 25);
        let said = |time: &str| {
            let at: Timestamp = time.parse().unwrap();
            let since = Duration::from_secs(u64::try_from(at.as_second()).unwrap());
            when(SystemTime::UNIX_EPOCH + since, &zone, today).to_string()
        };
        assert_eq!(said("2026-12-25T08:04:05Z"), "Today 10:04:05");
        // Before midnight there, and after it here.
        assert_eq!(said("2026-12-24T22:30:00Z"), "Today 00:30:00");
        assert_eq!(said("2026-12-24T21:59:59Z"), "Yesterday 23:59:59");
        assert_eq!(said("2026-03-02T10:00:00Z"), "2 Mar 2026 12:00:00");
    }
}
