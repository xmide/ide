//! The subagents of the chat, in the Agents panel. Without one there is nothing of this.
//!
//! One line over the conversation says how many there are, how many need the user and how many run.
//! It opens the list of them, each under the one that started it, with how it goes in a word.
//!
//! One that is chosen there, or where the agent speaks of it, is read in the place of the chat,
//! with its name over it and whose it is. The box of the prompt is not there then, as nobody writes to a
//! subagent, nor is what the agent asks in the chat: a line says that it waits. Escape and the
//! button go to the chat, from whichever subagent, to where that was read.
//!
//! The names are the agent's, and in the font of code. Those that read the same have a number.

use std::fmt::Display;

use gpui::{
    AnyElement, App, ClickEvent, Context, Corner, Div, EntityId, FocusHandle, Focusable,
    KeyDownEvent, Pixels, Render, ScrollStrategy, SharedString, Stateful, Subscription,
    UniformListScrollHandle, Window, anchored, deferred, div, point, prelude::*, px, uniform_list,
};
use xm_agents::{ActivityKind, SessionKey};
use xm_icons::{Icon, icon};
use xm_theme::{OneLine, ThemeColors};

use super::AgentsPanel;
use crate::Workspace;
use crate::activity_bar::PanelDock;
use crate::agent_chat::{AgentChat, Chat, ChatState, FAILED, Heading, Name, Subagent};
use crate::agent_messages::{Messages, Of, SMALL_SIZE};
use crate::agent_plan::progress_line;
use crate::agents::shown_name;
use crate::icon_button::{Tooltip, row_button};

const ROW_HEIGHT: Pixels = px(24.0);
const LIST_WIDTH: Pixels = px(320.0);
/// How wide what is said of one beside the pointer is at most: two long texts are as high as most
/// windows then, and not higher.
const WHOLE_WIDTH: Pixels = px(480.0);
const LIST_HEIGHT: Pixels = px(340.0);
/// How far in a row starts for each that is over it, and for how many.
const INDENT: Pixels = px(12.0);
const MOST_INDENTS: usize = 5;
/// How wide a name is at least, beside how far a plan is. With more, the numbers of a plan have no
/// room in a row that is far in.
const NAME_WIDTH: Pixels = px(64.0);

/// What the panel has of the subagents of the chat.
#[derive(Default)]
pub(super) struct Children {
    pub(super) list: Option<List>,
    /// The messages of the chat as they were read, while a subagent is.
    pub(super) aside: Option<Messages>,
}

/// The list, while it is open.
pub(super) struct List {
    pub(super) chosen: Option<SessionKey>,
    focus: FocusHandle,
    /// What had the keyboard, and the question that it is of, if it is of one.
    before: Option<FocusHandle>,
    question: Option<usize>,
    scroll: UniformListScrollHandle,
    _left: [Subscription; 2],
}

/// The whole of what is said of one, beside the pointer.
#[derive(Clone)]
pub(crate) struct Whole {
    pub name: Name,
    /// Whose subagent it is, where that is not seen.
    pub over: Option<Name>,
    /// What it was given to do, and what it was told last if that is another thing.
    pub said: [Option<SharedString>; 2],
    pub state: String,
    pub code_font: SharedString,
}

impl Render for Whole {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let its = |text: SharedString| div().font_family(self.code_font.clone()).child(text);
        let colors = xm_theme::colors(cx);
        let name = div().min_w_0().child(self.name.text.clone());
        let [first, last] = self.said.clone();
        let last = last.map(|it| {
            let last = div().debug_selector(|| "agent-whole-last".into());
            last.child("Told last:").child(its(it))
        });
        let over = self.over.clone().map(|it| {
            let over = div().flex().gap_1().child("Subagent of");
            over.debug_selector(|| "agent-whole-over".into())
                .child(name_in_line(it, &self.code_font, &colors))
        });
        xm_theme::tooltip(cx)
            .debug_selector(|| "agent-whole".into())
            .max_w(WHOLE_WIDTH.min(window.viewport_size().width - px(16.0)))
            .text_xs()
            .child(with_number(
                name,
                self.name.clone(),
                &self.code_font,
                &colors,
            ))
            .children(over)
            // Before the texts: in a low window the end of those is not in view.
            .child(self.state.clone())
            .children(first.map(its))
            .children(last)
    }
}

/// What is said of a plan beside the pointer, after how its agent goes.
pub(crate) fn plan_beside(progress: Option<&String>) -> String {
    progress.map_or_else(String::new, |it| format!(" Its plan: {it}."))
}

fn color_of(state: &str, colors: &ThemeColors) -> gpui::Hsla {
    match state {
        "Needs you" => colors.notification_warning,
        FAILED => colors.notification_error,
        "Done" => colors.test_passed,
        _ => colors.text_muted,
    }
}

/// A name in one line, as much of it as there is room for, and its number.
pub(crate) fn name_in_line(name: Name, code_font: &SharedString, colors: &ThemeColors) -> Div {
    let text = div().min_w_0().one_line(name.text.clone());
    with_number(text, name, code_font, colors)
}

fn with_number(text: Div, name: Name, code_font: &SharedString, colors: &ThemeColors) -> Div {
    let text = text.when(name.is_its, |it| it.font_family(code_font.clone()));
    let nth = name.nth.map(|nth| {
        let nth = div().flex_none().child(format!("#{nth}"));
        nth.text_color(colors.text_muted)
    });
    div().min_w_0().flex().gap_1().child(text).children(nth)
}

/// How one goes, in a word and with a sign. Tests find it as `id`.
pub(crate) fn state_in_word(
    id: impl Display,
    (word, sign): (&'static str, Icon),
    colors: &ThemeColors,
) -> Div {
    let color = color_of(word, colors);
    let line = div().flex_none().flex().items_center().gap_1();
    line.debug_selector(|| id.to_string())
        .text_color(color)
        .child(icon(sign, px(11.0), color))
        .child(word)
}

/// What there is to know of those that are not there: that some were let go, and that there are
/// more.
pub(crate) fn not_there(chats: &[&Chat]) -> [Option<String>; 2] {
    let let_go = match chats.iter().map(|it| it.subagents_let_go()).sum() {
        0 => None,
        1 => Some("1 older one, with nothing left to do, is not kept".to_owned()),
        many => Some(format!(
            "{many} older ones, with nothing left to do, are not kept"
        )),
    };
    let more = "There are more, which are not followed".to_owned();
    let is_more = chats.iter().any(|it| it.leaves_out_subagents());
    [let_go, is_more.then_some(more)]
}

/// How one goes, in the word that its card and its row say, and the sign of that.
pub(crate) type State = (&'static str, Icon);

pub(crate) const NEEDS_YOU: &str = "Needs you";
const AT_WORK: [&str; 3] = ["Running", "Refused", "Stopping"];

/// How many there are of each state that there is: first those that need the user, then those that
/// are at work or failed. `also` is among them if there is none.
pub(crate) fn in_states(
    all: impl Iterator<Item = State>,
    also: Option<State>,
) -> Vec<(State, usize)> {
    let mut counts: Vec<_> = also.into_iter().map(|it| (it, 0)).collect();
    for it in all {
        match counts.iter_mut().find(|(state, _)| state.0 == it.0) {
            Some((_, count)) => *count += 1,
            None => counts.push((it, 1)),
        }
    }
    let place = |word: &str| {
        let mut first = [NEEDS_YOU].into_iter().chain(AT_WORK).chain([FAILED]);
        first.position(|it| it == word).unwrap_or(usize::MAX)
    };
    counts.sort_by_key(|((word, _), _)| (place(word), *word));
    counts
}

fn count_in_words((word, _): State, count: usize) -> String {
    match (word, count) {
        (NEEDS_YOU, 2..) => format!("{count} need you"),
        _ => format!("{count} {}", word.to_lowercase()),
    }
}

/// How many there are of one state, with its sign.
pub(crate) fn state_in_count(state: State, count: usize, colors: &ThemeColors) -> Div {
    let color = color_of(state.0, colors);
    let line = div().flex().items_center().gap_1().text_color(color);
    line.child(icon(state.1, px(11.0), color))
        .child(count_in_words(state, count))
}

/// Of these how many need the user, and of the others how many there are of each state.
pub(crate) fn asking_and_others(states: Vec<(State, usize)>) -> [Option<String>; 2] {
    let words = |it: &[(State, usize)]| {
        let words: Vec<_> = it.iter().map(|it| count_in_words(it.0, it.1)).collect();
        (!words.is_empty()).then(|| words.join(", "))
    };
    // They are the first.
    let asking = states.iter().take_while(|it| it.0.0 == NEEDS_YOU).count();
    let (asking, others) = states.split_at(asking);
    [words(asking), words(others)]
}

/// How these go: how many need the user, and how many there are of each other state.
pub(crate) fn how_they_go(rows: &[Subagent]) -> [Option<String>; 2] {
    asking_and_others(in_states(rows.iter().map(|it| it.state), None))
}

/// How many there are, how many need the user and how many are at work: nothing of what there is
/// none of.
pub(crate) fn in_words(chats: &[&Chat]) -> [Option<String>; 3] {
    let rows = || chats.iter().flat_map(|it| it.subagents());
    let let_go: usize = chats.iter().map(|it| it.subagents_let_go()).sum();
    let all = match rows().count() + let_go {
        count if chats.iter().any(|it| it.leaves_out_subagents()) => {
            format!("More than {count} subagents")
        }
        1 => "1 subagent".into(),
        count => format!("{count} subagents"),
    };
    let mut states = in_states(rows().map(|it| it.state), None);
    states.retain(|((word, _), _)| *word == NEEDS_YOU || AT_WORK.contains(word));
    let [asking, at_work] = asking_and_others(states);
    [rows().next().map(|_| all), asking, at_work]
}

impl AgentsPanel {
    pub(super) fn rows<'a>(&self, cx: &'a App) -> &'a [Subagent] {
        self.chat.read(cx).chat().map_or(&[], Chat::subagents)
    }

    pub(super) fn has_subagents_at_work(&self, cx: &App) -> bool {
        let chat = self.chat.read(cx).chat();
        chat.is_some_and(Chat::has_subagents_at_work)
    }

    /// Whether the agent went on after it answered the prompt.
    pub(super) fn may_go_on(&self, cx: &App) -> bool {
        self.chat.read(cx).chat().is_some_and(Chat::may_go_on)
    }

    /// Whether Stop is there though the prompt was answered: for the subagents, or for what the
    /// agent does with what they bring.
    pub(super) fn can_stop_subagents(&self, cx: &App) -> bool {
        let chat = self.chat.read(cx).chat();
        chat.is_some_and(|it| it.can_stop() && it.state() == ChatState::Ready)
    }

    /// The messages of this conversation, if it is read or was before the subagent that is.
    pub(crate) fn messages_of(&mut self, of: Of) -> Option<&mut Messages> {
        let mut all = std::iter::once(&mut self.messages).chain(&mut self.children.aside);
        all.find(|it| it.of() == of)
    }

    /// Closes the list when there is nothing to list any more, as in another chat, and has the
    /// messages of the conversation that is seen.
    pub(super) fn follow_subagents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut is_lost = false;
        if self.rows(cx).is_empty()
            && let Some(list) = self.children.list.take()
        {
            is_lost = list.focus.contains_focused(window, cx);
        }
        let (chat, read) = (self.chat.read(cx).chat(), self.messages.of());
        let of = chat.map(|it| (it.number, it.open_subagent().map(|it| it.key)));
        if of.is_none_or(|it| it.0 != read.0) {
            self.children.aside = None;
            is_lost |= of.is_none() && self.messages.focus().contains_focused(window, cx);
        } else if let Some(of) = of.filter(|it| *it != read) {
            is_lost |= self.messages.focus().contains_focused(window, cx);
            let aside = self.children.aside.take_if(|it| it.of() == of);
            let next = aside.unwrap_or_else(|| Messages::new_of(of, cx));
            let before = std::mem::replace(&mut self.messages, next);
            if read.1.is_none() {
                self.children.aside = Some(before);
            }
            // However the chat came in view again.
            if of.1.is_none() {
                self.ask_anew(cx);
            }
        }
        // The keys that come next are for what is not there any more. Nor is the prompt while a
        // subagent is read, or a question, whoever gives them the keyboard.
        let unseen = [self.prompt.focus_handle(cx), self.question_focus.clone()];
        let is_unseen = |it: &FocusHandle| it.contains_focused(window, cx);
        if of.is_some_and(|it| it.1.is_some()) && (is_lost || unseen.iter().any(is_unseen)) {
            window.focus(self.messages.focus());
        } else if is_lost {
            window.focus(&self.focus_handle);
        }
    }

    /// Goes to a session of the chat: a subagent, or the chat itself.
    pub(super) fn go_to_session(
        &mut self,
        key: SessionKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.children.list = None;
        self.chat
            .update(cx, |it, cx| it.open_subagent(Some(key), cx));
        let chat = self.chat.read(cx).chat();
        if chat.is_none_or(|it| it.open_subagent().is_none()) {
            // And one that is not there is not opened when it comes later.
            return self.back_to_chat(window, cx);
        }
        self.follow_subagents(window, cx);
        window.focus(self.messages.focus());
    }

    /// To where it was read. The keyboard is not given to a question: the key that comes next was
    /// for the subagent.
    fn back_to_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chat.update(cx, |it, cx| it.open_subagent(None, cx));
        self.follow_subagents(window, cx);
        window.focus(&self.prompt.focus_handle(cx));
        cx.notify();
    }

    /// Before something is done that is of the chat, and would not be seen.
    pub(crate) fn leave_subagent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_reading() {
            self.back_to_chat(window, cx);
        }
    }

    pub(crate) fn is_reading(&self) -> bool {
        self.messages.of().1.is_some()
    }

    /// Reads all texts again, also those that are not in view now.
    pub(super) fn read_again(&mut self) {
        let all = std::iter::once(&mut self.messages).chain(&mut self.children.aside);
        all.for_each(Messages::read_again);
    }

    /// The keys that nothing in the panel took, while a subagent is read.
    pub(super) fn reading_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // One that is held closed the list. On macOS GPUI gives it as new ones: there it goes on,
        // to the chat.
        if self.is_reading() && event.keystroke.key == "escape" && !event.is_held {
            self.back_to_chat(window, cx);
            cx.stop_propagation();
        }
    }

    /// Opens the list, at the one that is read or else the first that needs the user.
    pub(crate) fn open_subagents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        let needs_user = |it: &Subagent| it.kind == ActivityKind::Waiting;
        let open = self.messages.of().1;
        let at = rows.iter().position(|it| Some(it.key) == open);
        let at = at.or_else(|| rows.iter().position(needs_user)).unwrap_or(0);
        let Some(chosen) = rows.get(at).map(|it| it.key) else {
            return;
        };
        let (focus, scroll) = (cx.focus_handle(), UniformListScrollHandle::new());
        scroll.scroll_to_item(at, ScrollStrategy::Top);
        let before = self.children.list.take().map(|it| (it.before, it.question));
        let (before, question) = before.unwrap_or_else(|| {
            let is_in_it = self.question_focus.contains_focused(window, cx);
            let question = self.question.as_ref().filter(|_| is_in_it);
            (window.focused(cx), question.map(|it| it.number))
        });
        // The keyboard went elsewhere, and stays there. This is heard while the window is drawn.
        let left = [
            cx.on_focus_out(&focus, window, |this, _, _, cx| {
                this.children.list = None;
                let panel = cx.weak_entity();
                cx.defer(move |cx| drop(panel.update(cx, |_, cx| cx.notify())));
            }),
            // To another window: it stays in the panel, where the shortcuts work, as with the
            // options (`agent_options.rs`).
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() && this.children.list.take().is_some() {
                    window.focus(&this.focus_handle);
                    cx.notify();
                }
            }),
        ];
        self.children.list = Some(List {
            chosen: Some(chosen),
            before,
            question,
            scroll,
            _left: left,
            focus: focus.clone(),
        });
        window.focus(&focus);
        cx.notify();
    }

    fn close_subagents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(list) = self.children.list.take() {
            // One that came meanwhile does not get it, nor one that is in the place of another.
            let now = self.question.as_ref().map(|it| it.number);
            let is_there = list.question.is_none() || list.question == now;
            let before = list.before.filter(|_| is_there);
            window.focus(&before.unwrap_or_else(|| self.prompt.focus_handle(cx)));
            cx.notify();
        }
    }

    fn list_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        let Some(list) = &mut self.children.list else {
            return;
        };
        let last = rows.len().saturating_sub(1);
        let at = rows.iter().position(|it| Some(it.key) == list.chosen);
        let to = match event.keystroke.key.as_str() {
            "down" => at.map_or(0, |it| (it + 1).min(last)),
            "up" => at.map_or(last, |it| it.saturating_sub(1)),
            "home" => 0,
            "end" => last,
            "escape" => {
                if !event.is_held {
                    self.close_subagents(window, cx);
                }
                return cx.stop_propagation();
            }
            "enter" => {
                // Not the one that is held since it opened the list.
                if let Some(at) = at.filter(|_| !event.is_held) {
                    let key = rows[at].key;
                    self.go_to_session(key, window, cx);
                }
                return cx.stop_propagation();
            }
            _ => return,
        };
        list.chosen = rows.get(to).map(|it| it.key);
        list.scroll.scroll_to_item(to, ScrollStrategy::Top);
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn render_name(&self, name: Name, colors: &ThemeColors) -> Div {
        name_in_line(name, &self.code_font, colors)
    }

    /// What is over the one that is read: the way back, all of its name, how it goes and whose it
    /// is.
    fn render_read(&self, colors: &ThemeColors, cx: &Context<Self>) -> Option<Div> {
        let chat = self.chat.read(cx).chat()?;
        let (it, name) = (chat.open_subagent()?, chat.whole_name()?);
        let text = div().min_w_0().child(name.text.clone());
        let name = with_number(text, name, &self.code_font, colors).flex_1();
        let back = "Back to the Chat".to_owned();
        let back = row_button("agent-back".into(), back, Icon::ArrowLeft, cx);
        let back = back.on_click(cx.listener(|this, _, window, cx| this.back_to_chat(window, cx)));
        let line = div().flex().gap_1().child(back).child(name);
        let state = state_in_word("agent-subagent-state-read", it.state, colors);
        let hovered = colors.list_selection_background;
        let stop = chat.can_stop_read().then(|| {
            div()
                .id("agent-read-stop")
                .debug_selector(|| "agent-read-stop".into())
                .flex_none()
                .px_2()
                .rounded(xm_theme::CONTROL_RADIUS)
                .border_1()
                .border_color(colors.surface_border)
                .text_color(colors.text)
                .cursor_pointer()
                .hover(move |it| it.bg(hovered))
                .child("Stop")
                .tooltip(|_, cx| {
                    let it = "Stop this subagent, and those under it".into();
                    cx.new(|_| Tooltip(it)).into()
                })
                .on_click(cx.listener(|this, click: &ClickEvent, _, cx| {
                    // The second of two was for the list, where this was opened.
                    if click.click_count() == 1 {
                        this.chat.update(cx, AgentChat::stop_read);
                    }
                }))
        });
        let whose = div()
            .flex()
            .items_center()
            .gap_1()
            .pl(px(24.0))
            .text_size(px(11.0))
            .text_color(colors.text_muted)
            .child(div().flex_none().child("Subagent of"))
            .child(self.render_name(chat.name_of(it.parent), colors).flex_1());
        let root = div().debug_selector(|| "agent-read".into()).px_2().pb_1();
        Some(root.child(line.child(state)).child(whose.children(stop)))
    }

    /// The line that says how many there are, and what is over the one that is read.
    pub(super) fn render_subagents(
        &self,
        colors: &ThemeColors,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let [all, waiting, running] = in_words(&[self.chat.read(cx).chat()?]);
        let all = all?;
        let waiting = waiting.map(|waiting| {
            let color = colors.notification_warning;
            let line = div().debug_selector(|| "agent-subagents-waiting".into());
            let line = line.flex().items_center().gap_1().text_color(color);
            line.child(icon(Icon::TriangleAlert, px(12.0), color))
                .child(waiting)
        });
        let hovered = colors.list_selection_background;
        let line = div()
            .id("agent-subagents")
            .debug_selector(|| "agent-subagents".into())
            .px_3()
            .py_1()
            .flex()
            .items_center()
            .text_color(colors.text_muted)
            .cursor_pointer()
            .hover(move |it| it.bg(hovered))
            // The keyboard goes from where the user is to the list, and back there.
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, window, cx| this.open_subagents(window, cx)))
            .child(
                // What does not fit goes under it, whole.
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .gap_x_2()
                    .child(all)
                    .children(waiting)
                    .children(running.map(|it| {
                        // With many states it is longer than the line.
                        let line = div().max_w_full().child(it);
                        line.debug_selector(|| "agent-subagents-running".into())
                    })),
            )
            .child(icon(Icon::ChevronDown, px(12.0), colors.text_muted));
        let list = self.children.list.as_ref().map(|list| {
            let list = self.render_subagent_list(list, colors, window, cx);
            let place = anchored()
                .anchor(Corner::TopLeft)
                .snap_to_window_with_margin(px(8.0))
                .offset(point(px(0.0), px(2.0)));
            let start = div().absolute().bottom_0().left_2();
            start.child(deferred(place.child(list)).with_priority(1))
        });
        let tree = div()
            .id("agent-tree-open")
            .debug_selector(|| "agent-tree-open".into())
            .flex_none()
            .px_3()
            .py_1()
            .text_color(colors.text_muted)
            .cursor_pointer()
            .hover(move |it| it.bg(hovered))
            .tooltip(|_, cx| {
                cx.new(|_| Tooltip("Show them as a tree of cards".into()))
                    .into()
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.in_main_window(cx, Workspace::show_agent_tree);
            }))
            .child("Tree");
        let line = div().flex().child(line.flex_1().min_w_0()).child(tree);
        // In columns: in a block the line was laid out as narrow as its longest part.
        let line = div().relative().flex().flex_col().child(line);
        let line = line.children(list);
        let root = div().flex_none().flex().flex_col();
        let root = root.border_b_1().border_color(colors.border);
        Some(root.child(line).children(self.render_read(colors, cx)))
    }

    fn render_subagent_list(
        &self,
        list: &List,
        colors: &ThemeColors,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let count = self.rows(cx).len();
        let chat = self.chat.read(cx).chat();
        let [let_go, left_out] = chat.map_or([None, None], |it| not_there(&[it]));
        let height = (ROW_HEIGHT * count as f32)
            .min(LIST_HEIGHT)
            .min(window.viewport_size().height * 0.5);
        let rows = cx.processor(|this, range, _, cx| this.render_rows(range, cx));
        let rows = uniform_list("agent-subagent-rows", count, rows);
        xm_theme::popup(cx)
            .id("agent-subagent-list")
            .debug_selector(|| "agent-subagent-list".into())
            .track_focus(&list.focus)
            .on_key_down(cx.listener(Self::list_key))
            .occlude()
            // It is for closing the list, and for nothing that is there.
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.close_subagents(window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }))
            .on_any_mouse_down(|_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .w(LIST_WIDTH.min(window.viewport_size().width - px(16.0)))
            .p(xm_theme::POPUP_PADDING)
            .text_size(SMALL_SIZE)
            .child(rows.track_scroll(list.scroll.clone()).h(height))
            .children(let_go.map(|text| {
                let note = div().debug_selector(|| "agent-subagents-let-go".into());
                let note = note.px(px(10.0)).text_color(colors.text_muted);
                note.child(text)
            }))
            .children(left_out.map(|text| {
                let note = div().debug_selector(|| "agent-subagents-left-out".into());
                let note = note.px(px(10.0)).text_color(colors.notification_warning);
                note.child(text)
            }))
    }

    fn render_rows(&self, range: std::ops::Range<usize>, cx: &Context<Self>) -> Vec<AnyElement> {
        let colors = xm_theme::colors(cx);
        let chosen = self.children.list.as_ref().and_then(|it| it.chosen);
        let first = range.start;
        let chat = self.chat.read(cx).chat();
        let rows = self.rows(cx).get(range).unwrap_or_default().iter();
        let rows = rows.enumerate().map(|(at, it)| {
            let at = first + at;
            let (key, name) = (it.key, it.name());
            let (whole, said) = (name.clone(), it.description.clone());
            let plan = chat.and_then(|chat| chat.plan_of(Some(it)));
            let how = format!("{}. {}{}", it.state.0, it.why, plan_beside(plan.as_ref()));
            let code_font = self.code_font.clone();
            let state = format!("agent-subagent-state-{at}");
            let state = state_in_word(state, it.state, &colors);
            xm_theme::popup_row(chosen == Some(key), cx)
                .id(SharedString::from(format!("{key:?}")))
                .debug_selector(|| format!("agent-subagent-{at}"))
                .w_full()
                .h(ROW_HEIGHT)
                .gap_2()
                .pl(px(10.0) + INDENT * it.depth.min(MOST_INDENTS) as f32)
                .child(self.render_name(name, &colors).flex_1().min_w(NAME_WIDTH))
                .children(plan.map(|it| {
                    let plan = div().debug_selector(|| format!("agent-subagent-plan-{at}"));
                    plan.min_w_0()
                        .text_color(colors.text_muted)
                        .child(progress_line(&it))
                }))
                .child(state)
                .tooltip(move |_, cx| {
                    let whole = Whole {
                        name: whole.clone(),
                        over: None,
                        said: [said.clone(), None],
                        state: how.clone(),
                        code_font: code_font.clone(),
                    };
                    cx.new(|_| whole).into()
                })
                // It is of this one, wherever the row is when the button goes up.
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.go_to_session(key, window, cx);
                }))
                .into_any_element()
        });
        rows.collect()
    }

    /// What is in the place of the prompt while a subagent is read.
    pub(super) fn render_reading(
        &self,
        agent: &SharedString,
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let chat = self.chat.read(cx).chat()?;
        chat.open_subagent()?;
        let problem = chat.subagent_problem().map(|it| {
            let said = it.said.map(|it| {
                let said = div().font_family(self.code_font.clone()).child(it);
                said.text_color(colors.text_muted)
            });
            let problem = div().debug_selector(|| "agent-read-problem".into());
            let problem = problem.text_color(colors.notification_error);
            problem.child(it.text).children(said)
        });
        let asks = match self.chat.read(cx).is_message_asked {
            _ if chat.waiting() > 0 => Some(format!("{} asks you in the chat", shown_name(agent))),
            true => Some("Your message waits for your answer in the chat".to_owned()),
            false => None,
        };
        let asks = asks.map(|asks| {
            let color = colors.notification_warning;
            div()
                .id("agent-chat-asks")
                .debug_selector(|| "agent-chat-asks".into())
                .flex()
                .items_center()
                .gap_1()
                .text_color(color)
                .cursor_pointer()
                .hover(|it| it.underline())
                .child(icon(Icon::TriangleAlert, px(12.0), color))
                // In a narrow panel it goes on under it.
                .child({
                    let text = div().flex_1().min_w_0();
                    text.child(asks)
                })
                .on_click(cx.listener(|this, _, window, cx| this.back_to_chat(window, cx)))
        });
        let note = div().text_color(colors.text_muted);
        let note = note.child("You can only read this. Escape goes back to the chat.");
        let root = div().flex_none().px_3().py_2().flex().flex_col().gap_1();
        Some(root.children(problem).children(asks).child(note))
    }

    /// The words before the name of a session, which is opened by a click. The name is cut, or whole
    /// under the words if it does not fit beside them.
    pub(crate) fn render_link(
        &self,
        id: String,
        it: Heading,
        is_whole: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let colors = xm_theme::colors(cx);
        let line = div()
            .flex()
            .gap_1()
            .text_size(SMALL_SIZE)
            .text_color(colors.text_muted);
        let Some((to, name)) = it.other else {
            let line = line
                .id(SharedString::from(id.clone()))
                .debug_selector(|| id);
            return line.child(div().min_w_0().child(it.words));
        };
        let name = match is_whole {
            true => {
                let text = div().min_w_0().child(name.text.clone());
                with_number(text, name, &self.code_font, &colors)
            }
            false => self.render_name(name, &colors),
        };
        // A long name leaves the words whole.
        let line = line
            .child(div().flex_none().child(it.words))
            .child(name.text_color(colors.text))
            .when(is_whole, Styled::flex_wrap)
            .hover(|it| it.underline());
        self.thing(id, line, cx, move |this, click, window, cx| {
            // The second of two is not for what the first one brought under the pointer.
            if click.click_count() == 1 {
                this.go_to_session(to, window, cx);
            }
        })
    }

    /// The line over what a session said to another: whom it is from, or for.
    pub(crate) fn render_heading(&self, entry: usize, it: Heading, cx: &Context<Self>) -> Div {
        let nothing = it.is_empty.then(|| {
            let nothing = div().debug_selector(|| format!("agent-heading-empty-{entry}"));
            let nothing = nothing.text_color(xm_theme::colors(cx).text_muted);
            nothing.child("The agent does not say what was told.")
        });
        let line = self.render_link(format!("agent-heading-{entry}"), it, false, cx);
        div().child(line).children(nothing)
    }

    /// The session that a content of a tool call is, by the entry and its place there.
    pub(crate) fn render_linked(
        &self,
        [entry, content]: [usize; 2],
        id: &str,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let it = self.chat.read(cx).chat()?.linked(id);
        Some(self.render_link(format!("agent-linked-{entry}-{content}"), it, false, cx))
    }
}

impl Workspace {
    /// Whether the agent of this window has subagents.
    pub(crate) fn has_subagents(&self, cx: &App) -> bool {
        let chat = self.agent_chat(cx).and_then(|it| it.read(cx).chat());
        chat.is_some_and(|it| !it.subagents().is_empty())
    }

    /// Whether a subagent is read in the place of the chat.
    pub(crate) fn is_subagent_read(&self, cx: &App) -> bool {
        let chat = self.agent_chat(cx).and_then(|it| it.read(cx).chat());
        chat.is_some_and(|it| it.open_subagent().is_some())
    }

    /// Shows the Agents panel, with the list of the subagents of the chat open.
    pub fn show_subagents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dock = PanelDock::Secondary;
        self.select_secondary_panel(&AgentsPanel::ID.into(), cx);
        let show = |it: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            it.show_subagents(window, cx);
        };
        if self.in_dock_window(dock, window, cx, show) {
            return;
        }
        if let Some(panel) = self.shown_agents_panel(window, cx) {
            panel.update(cx, |it, cx| it.open_subagents(window, cx));
        }
    }

    /// Shows the Agents panel, in the window it is in, with the conversation of a subagent of this
    /// chat or, without one, with that of the chat.
    pub(crate) fn show_session(
        &mut self,
        chat: EntityId,
        key: Option<SessionKey>,
        by_enter: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dock = PanelDock::Secondary;
        self.select_secondary_panel(&AgentsPanel::ID.into(), cx);
        let its = self.dock_window(dock).unwrap_or(self.main_window);
        if its != window.window_handle() {
            let this = cx.entity();
            cx.defer(move |cx| {
                let _ = its.update(cx, |_, window, cx| {
                    window.activate_window();
                    this.update(cx, |it, cx| {
                        it.show_session(chat, key, by_enter, window, cx)
                    });
                });
            });
            return;
        }
        if self.agent_chat(cx).map(|it| it.entity_id()) != Some(chat) {
            self.go_to_agent_chat(chat, window, cx);
        }
        if let Some(panel) = self.shown_agents_panel(window, cx) {
            panel.update(cx, |it, cx| match key {
                Some(key) => it.go_to_session(key, window, cx),
                None => {
                    it.children.list = None;
                    it.back_to_chat(window, cx);
                    // Held on, it does not send what is written there.
                    it.enter_down = by_enter.then(|| cx.background_executor().now());
                }
            });
        }
    }
}
