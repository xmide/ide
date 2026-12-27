//! A question to the user, in the place of the command palette: to choose from a list, or to
//! type a text (decision-96). Plugins ask them; whoever asks gets one answer, also when the
//! user closes it, another takes its place or the window goes.
//!
//! The list is filtered as the user types and drawn only where it is seen, so it may have
//! thousands of rows. With several to choose, Tab and a click tick a row and Enter takes
//! those that are ticked.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use gpui::{
    AnyElement, AnyWindowHandle, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable,
    KeyDownEvent, MouseButton, MouseDownEvent, Pixels, ScrollStrategy, SharedString, Subscription,
    UniformListScrollHandle, WeakEntity, WeakFocusHandle, Window, div, prelude::*, px,
    uniform_list,
};
use xm_editor::{Editor, EditorEvent, InsertTab};
use xm_icons::{Icon, icon};
use xm_text::Selection;

use crate::fuzzy::fuzzy_filter;
use crate::nowhere::{Keys, WERE_WRITING, nobodys};
use crate::{NotificationLevel, Workspace};

/// The rows shown at once, of one line and of two.
const MAX_ROWS: usize = 12;
const MAX_TALL_ROWS: usize = 8;
const ROW_HEIGHT: Pixels = px(28.0);
const TALL_ROW_HEIGHT: Pixels = px(44.0);

/// One of the things to choose from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    /// What the answer names it by.
    pub id: SharedString,
    pub label: SharedString,
    /// Dimmed, after the label. What the user types is looked for in both.
    pub note: Option<SharedString>,
    /// A second line.
    pub detail: Option<SharedString>,
    pub icon: Option<Icon>,
    /// Ticked from the start, where several can be.
    pub is_chosen: bool,
}

pub enum Question {
    Choose {
        /// What the choice is for, said in the empty field.
        title: SharedString,
        choices: Vec<Choice>,
        several: bool,
    },
    Type {
        /// What the text is for.
        title: SharedString,
        /// What is in the field at first, selected.
        value: String,
        /// Said in the field while it is empty.
        placeholder: SharedString,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// The user closed it, or it was taken away.
    None,
    /// The ids of what was chosen, in the order of the list: one, if several were not allowed.
    Chosen(Vec<SharedString>),
    Text(String),
}

/// Whoever asked is told what is typed, of a text, and the answer.
type Typed = Box<dyn Fn(&str, &mut App)>;
type Answered = Box<dyn FnOnce(Answer, &mut App)>;

/// The question was answered, or is not to be shown any more.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuestionOver {
    Closed,
    /// Answered with Enter, which may be held.
    Entered,
    /// Whoever asked took it away.
    Withdrawn,
    /// The keyboard is elsewhere, and stays there.
    Left,
}

pub struct QuestionPopup {
    question: Question,
    /// What is typed is looked for in these: one for each choice.
    looked_in: Vec<String>,
    /// Whether any of them has an icon, and whether any has a second line.
    has_icons: bool,
    is_tall: bool,
    field: Entity<Editor>,
    /// Has the field in it, and the keyboard itself while what is typed may be for the question
    /// before this one.
    focus: FocusHandle,
    pub(crate) keys: Keys,
    /// Where it is asked, and stays.
    pub(crate) window: AnyWindowHandle,
    /// What had the keyboard before it, and before those in whose place it came.
    before: Option<WeakFocusHandle>,
    /// What is in it, as last known.
    text: String,
    /// The choices that match, best first.
    matches: Vec<usize>,
    /// The highlighted one of those.
    selected: usize,
    ticked: HashSet<usize>,
    /// Under the field of a text.
    message: Option<(NotificationLevel, SharedString)>,
    scroll: UniformListScrollHandle,
    typed: Typed,
    /// `None` once it was told.
    answered: Option<Answered>,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<QuestionOver> for QuestionPopup {}

impl Focusable for QuestionPopup {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl QuestionPopup {
    fn new(
        question: Question,
        typed: Typed,
        answered: Answered,
        keys: Keys,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (value, placeholder) = match &question {
            Question::Choose { title, .. } => ("", title),
            Question::Type {
                value, placeholder, ..
            } => (value.as_str(), placeholder),
        };
        let field = cx.new(|cx| {
            let mut field = Editor::single_line(window, cx);
            field.set_placeholder(placeholder.clone());
            field
        });
        // One line: the field has no other.
        let value = value.lines().next().unwrap_or_default().to_owned();
        if !value.is_empty() {
            let document = field.read(cx).document().clone();
            document.update(cx, |document, cx| document.reload(&value, cx));
            // After the field has taken the text, which moves its cursor.
            let (all, field) = (Selection::new(0, value.len()), field.downgrade());
            cx.defer(move |cx| {
                let _ = field.update(cx, |field, cx| field.jump_to(all, cx));
            });
        }
        let focus = cx.focus_handle();
        match keys {
            Keys::Its => field.focus_handle(cx).focus(window),
            Keys::Nobodys(_) => focus.focus(window),
            Keys::OfText => {}
        }
        let subscriptions = [
            cx.subscribe(&field, |this, _, event, cx| {
                if matches!(event, EditorEvent::Edited) {
                    this.edited(cx);
                }
            }),
            // Another popup was opened over it, or a command took the keyboard elsewhere:
            // nobody is answering any more. The window losing it is no reason.
            cx.on_focus_out(&focus, window, |_, _, window, cx| {
                if window.is_window_active() {
                    cx.emit(QuestionOver::Left);
                }
            }),
        ];
        let choices = question.choices();
        let looked_in = choices.iter().map(|choice| match &choice.note {
            Some(note) => format!("{} {note}", choice.label),
            None => choice.label.to_string(),
        });
        let looked_in = looked_in.collect();
        let ticked = choices.iter().enumerate();
        let ticked = ticked.filter(|(_, choice)| choice.is_chosen && question.is_several());
        let ticked = ticked.map(|(at, _)| at).collect();
        Self {
            matches: (0..choices.len()).collect(),
            looked_in,
            focus,
            keys,
            window: window.window_handle(),
            before: None,
            has_icons: choices.iter().any(|choice| choice.icon.is_some()),
            is_tall: choices.iter().any(|choice| choice.detail.is_some()),
            field,
            text: value,
            selected: 0,
            ticked,
            message: None,
            scroll: UniformListScrollHandle::new(),
            typed,
            answered: Some(answered),
            question,
            _subscriptions: subscriptions,
        }
    }

    /// Says something under the field of a text, or nothing any more. With an error the text
    /// cannot be given as the answer.
    pub fn set_message(
        &mut self,
        message: Option<(NotificationLevel, SharedString)>,
        cx: &mut Context<Self>,
    ) {
        self.message = message;
        cx.notify();
    }

    /// The labels of the choices that match what is typed, best first.
    pub fn rows(&self) -> impl Iterator<Item = &SharedString> {
        let choices = self.question.choices();
        self.matches.iter().map(|at| &choices[*at].label)
    }

    /// The field the user types in.
    pub fn field(&self) -> &Entity<Editor> {
        &self.field
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        let text = self.field.read(cx).buffer().text();
        if text == self.text {
            return;
        }
        self.text.clone_from(&text);
        match &self.question {
            Question::Choose { .. } => {
                let all = self.looked_in.iter().map(String::as_str);
                self.matches = fuzzy_filter(text.trim(), all);
                self.select(0);
            }
            Question::Type { .. } => (self.typed)(&text, cx),
        }
        cx.notify();
    }

    fn select(&mut self, row: usize) {
        let row = row.min(self.matches.len().saturating_sub(1));
        // One row at a time, whichever way.
        let side = match row > self.selected {
            true => ScrollStrategy::Bottom,
            false => ScrollStrategy::Top,
        };
        self.selected = row;
        self.scroll.scroll_to_item(row, side);
    }

    fn tick(&mut self, row: usize) {
        if let Some(&choice) = self.matches.get(row)
            && !self.ticked.remove(&choice)
        {
            self.ticked.insert(choice);
        }
        self.selected = row;
    }

    /// Enter, or a click on `row` where one is chosen.
    fn take(&mut self, row: usize, over: QuestionOver, cx: &mut Context<Self>) {
        let answer = match &self.question {
            Question::Choose {
                choices, several, ..
            } => {
                let mut chosen: Vec<usize> = match several {
                    true => self.ticked.iter().copied().collect(),
                    false => self.matches.get(row).copied().into_iter().collect(),
                };
                if chosen.is_empty() && !several {
                    return;
                }
                chosen.sort_unstable();
                let ids = chosen.into_iter().map(|at| choices[at].id.clone());
                Answer::Chosen(ids.collect())
            }
            Question::Type { .. } => {
                if let Some((NotificationLevel::Error, _)) = &self.message {
                    return;
                }
                Answer::Text(self.text.clone())
            }
        };
        self.answer(answer, cx);
        cx.emit(over);
    }

    /// Tells whoever asked, the first time, and later: they may ask something else then.
    fn answer(&mut self, answer: Answer, cx: &mut App) {
        if let Some(answered) = self.answered.take() {
            cx.defer(move |cx| answered(answer, cx));
        }
    }

    /// The user says that what is typed is for this one.
    pub(crate) fn take_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.keys == Keys::OfText {
            self.before = window.focused(cx).map(|it| it.downgrade());
        }
        self.keys = Keys::Its;
        self.field.focus_handle(cx).focus(window);
        cx.notify();
    }

    /// What has the keyboard while it is asked.
    pub(crate) fn keeper(&self, cx: &App) -> FocusHandle {
        match self.keys {
            Keys::Its => self.field.focus_handle(cx),
            _ => self.focus.clone(),
        }
    }

    /// The keys the field does not handle.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => cx.emit(QuestionOver::Closed),
            "tab" if self.keys != Keys::Its => self.take_keyboard(window, cx),
            _ if self.keys != Keys::Its => {}
            // It went down for something else, as the question before.
            "enter" if event.is_held => {}
            "enter" => self.take(self.selected, QuestionOver::Entered, cx),
            "down" => self.select(self.selected + 1),
            "up" => self.select(self.selected.saturating_sub(1)),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn render_row(&self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let colors = xm_theme::colors(cx);
        let at = self.matches[row];
        let choices = self.question.choices();
        let choice = &choices[at];
        let several = self.question.is_several();
        let muted = |text: &SharedString| {
            let text = div().min_w_0().overflow_hidden().child(text.clone());
            text.text_color(colors.text_muted)
        };
        let is_ticked = self.ticked.contains(&at);
        let tick = several.then(|| {
            let mark = div().size(px(14.0)).flex_none().flex();
            let mark = mark.items_center().justify_center().text_size(px(11.0));
            mark.rounded(px(3.0))
                .border_1()
                .border_color(colors.text_muted)
                .when(is_ticked, |mark| mark.child("✓"))
        });
        // The labels are under each other, whichever have an icon.
        let sign = self.has_icons.then(|| {
            let sign = choice.icon.map(|it| icon(it, px(14.0), colors.text_muted));
            div().size(px(14.0)).flex_none().children(sign)
        });
        // No ellipsis: this deep GPUI 0.2 asks how wide a text is in no room at all, and a text
        // that may be shortened stays so.
        let label = div().flex_none().max_w_full().overflow_hidden();
        let first = div().flex().gap_2().min_w_0();
        let first = first.child(label.child(choice.label.clone()));
        let texts = div().flex_1().min_w_0().flex().flex_col();
        let texts = texts
            .child(first.children(choice.note.as_ref().map(muted)))
            .children(
                choice
                    .detail
                    .as_ref()
                    .map(|it| muted(it).text_size(px(11.5))),
            );
        xm_theme::popup_row(row == self.selected, cx)
            .debug_selector(|| format!("question-row-{row}"))
            .h(self.row_height())
            .w_full()
            .gap_2()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    match this.question.is_several() {
                        true => this.tick(row),
                        false => this.take(row, QuestionOver::Closed, cx),
                    }
                    cx.notify();
                }),
            )
            .children(tick)
            .children(sign)
            .child(texts)
            .into_any_element()
    }

    fn row_height(&self) -> Pixels {
        if self.is_tall {
            TALL_ROW_HEIGHT
        } else {
            ROW_HEIGHT
        }
    }

    fn render_rows(&self, cx: &mut Context<Self>) -> Div {
        let most = if self.is_tall {
            MAX_TALL_ROWS
        } else {
            MAX_ROWS
        };
        let count = self.matches.len();
        if count == 0 {
            return self.render_line("Nothing matches".into(), cx);
        }
        let rows = cx.processor(
            move |this: &mut Self, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|row| this.render_row(row, cx))
                    .collect::<Vec<_>>()
            },
        );
        let rows = uniform_list("question-rows", count, rows);
        let rows = rows.track_scroll(self.scroll.clone()).size_full();
        div()
            .h(self.row_height() * count.min(most) as f32)
            .child(rows)
    }

    fn render_line(&self, text: SharedString, cx: &App) -> Div {
        let color = xm_theme::colors(cx).text_muted;
        div().px(px(10.0)).py_1().text_color(color).child(text)
    }
}

impl Question {
    fn choices(&self) -> &[Choice] {
        match self {
            Self::Choose { choices, .. } => choices,
            Self::Type { .. } => &[],
        }
    }

    fn is_several(&self) -> bool {
        matches!(self, Self::Choose { several: true, .. })
    }
}

impl Render for QuestionPopup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let input = xm_theme::field(cx)
            .mb(px(4.0))
            .child(div().flex_1().min_w_0().child(self.field.clone()));
        let popup = xm_theme::popup(cx)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            // The popup would have it itself.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.take_keyboard(window, cx);
                    window.prevent_default();
                }),
            )
            .on_action(cx.listener(|this, _: &InsertTab, _, cx| {
                if this.question.is_several() {
                    this.tick(this.selected);
                    cx.notify();
                }
            }))
            .w_full()
            .flex()
            .flex_col()
            .p(xm_theme::POPUP_PADDING);
        let another = self.keys.said(cx).map(|said| {
            let line = self.render_line(said, cx);
            let name = match self.keys {
                Keys::OfText => "question-aside",
                _ => "question-another",
            };
            line.debug_selector(|| name.into())
        });
        match &self.question {
            Question::Type { title, .. } => {
                let message = self.message.as_ref().map(|(level, text)| {
                    let color = match level {
                        NotificationLevel::Info => colors.text_muted,
                        NotificationLevel::Warning => colors.notification_warning,
                        NotificationLevel::Error => colors.notification_error,
                    };
                    let line = self.render_line(text.clone(), cx).text_color(color);
                    line.debug_selector(|| "question-message".into())
                });
                let title = self.render_line(title.clone(), cx);
                let popup = popup.child(title).child(input);
                popup.children(another).children(message)
            }
            Question::Choose { several, .. } => {
                let keys = several.then(|| {
                    let ticked = self.ticked.len();
                    let keys = format!("{ticked} chosen. Tab or a click chooses, Enter is done.");
                    self.render_line(keys.into(), cx)
                });
                let rows = self.render_rows(cx);
                let popup = popup.child(input).children(another);
                popup.child(rows).children(keys)
            }
        }
    }
}

/// Asks the user something, in the window they are in, or that of the project if they are in
/// one with a dock of it: `typed` is told a text as it is typed, and `answered` the answer,
/// once and later. A question that was there is taken away. The answer is [`Answer::None`] if
/// it cannot be asked: with no window, or while a window is being updated or has a question
/// of ssh.
pub fn ask_user(
    question: Question,
    typed: impl Fn(&str, &mut App) + 'static,
    answered: impl FnOnce(Answer, &mut App) + 'static,
    cx: &mut App,
) -> Option<WeakEntity<QuestionPopup>> {
    let asked = crate::folder_window::workspaces(cx).into_iter().next();
    ask_over(asked, question, typed, answered, cx)
}

/// [`ask_user`], in the window of `workspace`, which comes to the front: for what the user began
/// there, when another may be in front by now.
pub(crate) fn ask_user_in(
    workspace: &WeakEntity<Workspace>,
    question: Question,
    answered: impl FnOnce(Answer, &mut App) + 'static,
    cx: &mut App,
) {
    let mut all = crate::folder_window::workspaces(cx).into_iter();
    let asked = all.find(|(it, _)| it == workspace);
    ask_over(asked, question, |_, _| {}, answered, cx);
}

fn ask_over(
    asked: Option<(Entity<Workspace>, gpui::AnyWindowHandle)>,
    question: Question,
    typed: impl Fn(&str, &mut App) + 'static,
    answered: impl FnOnce(Answer, &mut App) + 'static,
    cx: &mut App,
) -> Option<WeakEntity<QuestionPopup>> {
    let active = cx.active_window();
    // Answered here if there is no popup to do it.
    let answered = Rc::new(Cell::new(Some(answered)));
    let by_popup = answered.clone();
    let by_popup = move |answer, cx: &mut App| {
        if let Some(answered) = by_popup.take() {
            answered(answer, cx);
        }
    };
    let popup = asked.and_then(|(workspace, asked_in)| {
        let nobodys = nobodys(asked_in, cx);
        let popup = asked_in.update(cx, |_, window, cx| {
            if active.is_some_and(|active| active != asked_in) {
                window.activate_window();
            }
            workspace.update(cx, |workspace, cx| {
                let (typed, answered) = (Box::new(typed), Box::new(by_popup));
                workspace.show_question(question, typed, answered, nobodys, window, cx)
            })
        });
        popup.ok().flatten()
    });
    if popup.is_none()
        && let Some(answered) = answered.take()
    {
        cx.defer(move |cx| answered(Answer::None, cx));
    }
    popup
}

/// Takes a question away that was asked with [`ask_user`], if it is still there. Whoever
/// asked is not told any more.
pub fn close_question(popup: &WeakEntity<QuestionPopup>, cx: &mut App) {
    let _ = popup.update(cx, |popup, cx| {
        popup.answered = None;
        cx.emit(QuestionOver::Withdrawn);
    });
}

impl Workspace {
    fn show_question(
        &mut self,
        question: Question,
        typed: Typed,
        answered: Answered,
        nobodys: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<WeakEntity<QuestionPopup>> {
        // That one is drawn over it, and what the user is typing there may be a secret.
        let nobodys = nobodys.or(self.leave_wait(None, window, cx));
        if self.ssh_question.is_some() {
            return None;
        }
        let keys = match self.keys_for_question(nobodys, window, cx) {
            // They write in what this comes in the place of.
            Keys::OfText if self.has_popup() => Keys::Nobodys(WERE_WRITING),
            keys => keys,
        };
        let has_keyboard = |it: &QuestionPopup| it.keys != Keys::OfText;
        let before = match &self.question {
            Some((popup, _)) if has_keyboard(popup.read(cx)) => popup.read(cx).before.clone(),
            _ => self.has_keyboard(window, cx).map(|it| it.downgrade()),
        };
        // In the place of another it keeps where the keyboard was before that.
        if !self.leave_question(cx) {
            self.keep_focus_inside_tab(window, cx);
        }
        self.command_palette = None;
        self.palette_from = None;
        self.file_finder = None;
        self.search_everywhere = None;
        if keys != Keys::OfText {
            self.nowhere.is_typed_in();
        }
        let popup = cx.new(|cx| QuestionPopup::new(question, typed, answered, keys, window, cx));
        popup.update(cx, |popup, _| popup.before = before);
        // It may also go with the workspace, which then does not say so.
        App::observe_release(cx, &popup, |popup, cx| popup.answer(Answer::None, cx)).detach();
        let over = cx.subscribe_in(&popup, window, |this, popup, over, window, cx| {
            let is_shown = this.question.as_ref().is_some_and(|(it, _)| it == popup);
            match over {
                _ if !is_shown => {}
                // The keyboard was never here.
                _ if popup.read(cx).keys == Keys::OfText => {
                    this.leave_question(cx);
                    cx.notify();
                }
                QuestionOver::Closed => {
                    this.nowhere.is_answered(cx);
                    this.close_command_palette(window, cx);
                }
                QuestionOver::Entered => {
                    this.nowhere.is_answered(cx);
                    this.close_command_palette(window, cx);
                    this.wait_for_enter_up(cx);
                }
                QuestionOver::Withdrawn => {
                    this.close_command_palette(window, cx);
                    let before = popup.read(cx).before.as_ref();
                    this.leave_keyboard(before.and_then(WeakFocusHandle::upgrade), window);
                }
                QuestionOver::Left => {
                    this.leave_question(cx);
                    cx.notify();
                }
            }
        });
        let weak = popup.downgrade();
        self.question = Some((popup, over));
        cx.notify();
        Some(weak)
    }

    /// Whether a question has the keyboard that the user did not answer yet.
    pub(crate) fn is_question_open(&self, cx: &App) -> bool {
        let shown = self.question.as_ref();
        let shown = shown.map(|(popup, _)| popup.read(cx));
        shown.is_some_and(|it| it.answered.is_some() && it.keys != Keys::OfText)
    }

    /// The question that is asked, if there is one, is not any more. Whether there was one.
    pub(crate) fn leave_question(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((popup, _)) = self.question.take() else {
            return false;
        };
        popup.update(cx, |popup, cx| popup.answer(Answer::None, cx));
        let its = [popup.focus_handle(cx), popup.read(cx).focus.clone()];
        // What would give the keyboard back to it gives it to what had it before it.
        if let Some(asked) = &mut self.ssh_question
            && asked
                .before
                .take_if(|before| its.contains(before))
                .is_some()
        {
            let before = popup.read(cx).before.as_ref();
            asked.before = before.and_then(WeakFocusHandle::upgrade);
        }
        // Or to the tab in front.
        if let Some(shown) = &mut self.status_popup {
            shown.before.take_if(|before| its.contains(before));
        }
        true
    }
}
