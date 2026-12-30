//! The chats of before, in the Agents panel: the agent that keeps them lists them.
//!
//! Each agent that can be started has a line for them where one is chosen, which is there before
//! any runs. It starts the agent, as a new chat does, and the list is in the place of the
//! conversation until one is opened. What there is to know in place of rows is said: that the
//! agent is started or asked, cannot list, or has none.
//!
//! The titles are the agent's, and in the font of code. Without one nothing else is in its place,
//! as what the agent calls a chat is for the agent. When it was last used is what the agent says.

use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Entity, EntityId, EntityInputHandler, FocusHandle,
    Focusable, KeyDownEvent, Pixels, ScrollStrategy, SharedString, UniformListScrollHandle, Window,
    div, prelude::*, px, uniform_list,
};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use xm_agents::{PastAbilities, PastSession};
use xm_editor::Editor;
use xm_icons::Icon;
use xm_text::Selection;
use xm_theme::ThemeColors;

use super::AgentsPanel;
use super::children::Whole;
use super::choice::{Choice, link};
use crate::agent_chat::{
    AgentChat, Aim, Chat, ChatState, InTerminal, Name, PastRow, Problem, title_of,
};
use crate::agent_terminal::tell;
use crate::agents::shown_name;
use crate::icon_button::{Tooltip, row_button, sign_row_button};
use crate::shown_folder::folder_name;
use crate::user_gave_command;
use crate::{AgentKey, Agents, NotificationLevel};

const ROW_HEIGHT: Pixels = px(26.0);
/// How much of a title is shown beside the pointer, in letters.
const WHOLE_LENGTH: usize = 300;
/// As much as is read of a name that an agent says, in letters.
const LONGEST_NAME: usize = 1000;
/// Two small buttons, which are in the place of when it was used; and one more, for a terminal.
const BUTTONS_WIDTH: Pixels = px(44.0);
const BUTTON_WIDTH: Pixels = px(22.0);
/// The pointer on a row.
const GROUP: &str = "agent-past-row";
/// How long after the rows moved a click is still for what was there.
const NOT_YET: Duration = Duration::from_millis(500);

/// What the panel has of the list.
pub(super) struct Past {
    pub(super) focus: FocusHandle,
    /// The row that Enter opens.
    pub(super) chosen: usize,
    /// Or what is under them is, which asks for more of them.
    pub(super) is_more: bool,
    scroll: UniformListScrollHandle,
    /// Those that were drawn last, and when one was in another place than before.
    rows: Vec<u64>,
    moved: Option<Instant>,
    /// When a row was chosen as what was chosen is gone, or the user was brought to the list.
    fell: Option<Instant>,
    /// The one that is being renamed, and the field with its name.
    pub(super) naming: Option<(PastSession, Entity<Editor>)>,
}

impl Past {
    pub fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle(),
            chosen: 0,
            is_more: false,
            scroll: UniformListScrollHandle::new(),
            rows: Vec::new(),
            moved: None,
            fell: None,
            naming: None,
        }
    }

    pub(super) fn is_chosen(&self, at: usize) -> bool {
        self.chosen == at && !self.is_more
    }

    /// The first row that is seen and is still there stays where it is, by its name. At the start of
    /// the list it is the start that stays, so that what is new is seen.
    fn keep_scroll(&self, rows: &[u64]) {
        let scroll = self.scroll.0.borrow().base_handle.clone();
        let mut offset = scroll.offset();
        if offset.y >= px(0.0) {
            return;
        }
        let first = (-offset.y / ROW_HEIGHT) as usize;
        let seen = self.rows.iter().enumerate().skip(first);
        let mut found =
            seen.filter_map(|(at, it)| Some((at, rows.iter().position(|its| its == it)?)));
        if let Some((before, now)) = found.next() {
            offset.y -= ROW_HEIGHT * (now as f32 - before as f32);
            scroll.set_offset(offset);
        }
    }

    #[cfg(test)]
    pub fn scrolled(&self) -> Pixels {
        self.scroll.0.borrow().base_handle.offset().y
    }

    /// Whether that was so recently that what comes may be meant for what was there before.
    fn is_new(since: Option<Instant>, cx: &App) -> bool {
        let now = cx.background_executor().now();
        since.is_some_and(|it| now.duration_since(it) < NOT_YET)
    }
}

/// When a chat was last used, as the user counts time: in a word for the row, and whole. `None` if
/// the agent does not say, or says what cannot be: a day to come, or a clock that starts.
pub(super) fn when(at: Option<Timestamp>, now: Timestamp, zone: &TimeZone) -> Option<[String; 2]> {
    let at = at.filter(|it| it.as_second() > 0)?;
    let day = |it: Timestamp| it.to_zoned_datetime(zone.clone());
    let (at, today) = (day(at), day(now).date());
    let days = (today - at.date()).get_days();
    let word = match days {
        ..0 => return None,
        0 => at.strftime("%H:%M").to_string(),
        1 => "Yesterday".into(),
        2..=6 => at.strftime("%A").to_string(),
        _ if at.year() == today.year() => at.strftime("%-d %b").to_string(),
        _ => at.strftime("%-d %b %Y").to_string(),
    };
    Some([word, at.strftime("%-d %b %Y %H:%M").to_string()])
}

/// When it was last used, in a word and whole.
fn used(past: &PastSession, now: &(Timestamp, TimeZone)) -> [String; 2] {
    match when(past.updated(), now.0, &now.1) {
        Some([word, whole]) => [word, format!("Last used: {whole}")],
        None => ["", "The agent does not say when it was last used."].map(String::from),
    }
}

/// What is said in the place of the rows, when there are none.
pub(super) fn nothing_in_words(chat: &Chat) -> String {
    let name = shown_name(&chat.name);
    let (Some(can), Some(past)) = (chat.past_abilities(), chat.past()) else {
        return match chat.state() {
            ChatState::Asking => "You are asked whether agents may work in this folder.".into(),
            _ => format!("{name} has them, and is being started\u{2026}"),
        };
    };
    if !can.list {
        return format!("{name} cannot list its past chats.");
    }
    if past.is_asking() || past.folder().is_none() {
        return format!("Asking {name} for them\u{2026}");
    }
    match (past.failure().is_some(), past.has_more()) {
        (true, _) => String::new(),
        (_, true) => "None so far, and there may be more.".into(),
        _ => format!(
            "{name} has no past chats in {}.",
            folder_name(chat.folder.as_path())
        ),
    }
}

/// What is to be known of the list, under it.
pub(super) fn notes(chat: &Chat) -> Vec<String> {
    let (Some(can), Some(past)) = (chat.past_abilities(), chat.past()) else {
        return Vec::new();
    };
    let cannot = !chat.past_rows().is_empty() && !can.load && !can.resume;
    let cannot = cannot.then(|| {
        let name = shown_name(&chat.name);
        format!("{name} lists its chats, and cannot open them again.")
    });
    let more = past
        .leaves_out()
        .then(|| "There may be others, which cannot be listed.".into());
    let elsewhere = match past.elsewhere() {
        0 => None,
        1 => Some("1 is of another folder, and is not shown.".into()),
        many => Some(format!("{many} are of other folders, and are not shown.")),
    };
    [cannot, more, elsewhere].into_iter().flatten().collect()
}

/// What asks for the list again, and whether it can now. Not while its first or next part is asked
/// for, or did not come: that is tried again then.
fn again(chat: &Chat) -> Option<(&'static str, bool)> {
    let can = chat.can_look_again() && chat.past()?.failure().is_none();
    match chat.is_looking_again() {
        true => Some(("Looking again\u{2026}", false)),
        false => can.then_some(("Look Again", true)),
    }
}

/// What asks for more of the list, or for it if it did not come, and whether it can now. With no rows
/// and no more it is what asks for them again.
fn more(chat: &Chat) -> Option<(&'static str, bool)> {
    let past = chat.past()?;
    let can = !chat.is_looking_again();
    match (past.is_asking(), past.failure().is_some()) {
        (true, _) if !chat.past_rows().is_empty() => Some(("Asking for more\u{2026}", false)),
        (false, true) => Some(("Try Again", can)),
        (false, false) if past.has_more() => Some(("Show More", can)),
        _ if chat.past_rows().is_empty() => again(chat),
        _ => None,
    }
}

/// What the row of one says of it beside its name.
pub(super) struct PastState {
    pub(super) word: String,
    pub(super) whole: Problem,
    /// Whether it can be renamed or deleted.
    is_free: bool,
    is_wrong: bool,
}

/// As one line, no longer than is read of a name.
fn in_one_line(name: Option<&str>) -> String {
    let words: Vec<_> = name.unwrap_or_default().split_whitespace().collect();
    words.join(" ").chars().take(LONGEST_NAME).collect()
}

impl AgentsPanel {
    fn past_rows<'a>(&self, cx: &'a App) -> &'a [PastRow] {
        self.chat.read(cx).chat().map_or(&[], Chat::past_rows)
    }

    pub(crate) fn is_listing(&self, cx: &App) -> bool {
        self.chat.read(cx).chat().is_some_and(Chat::is_listing)
    }

    /// Starts the agent for its list.
    pub(super) fn render_past_link(&self, key: &AgentKey, cx: &Context<Self>) -> Div {
        let id = format!("agent-past-{}-{}", key.owner, key.id);
        let key = key.clone();
        let is_chosen = self.is_chosen(&Choice::Past(key.clone()));
        let link = link(is_chosen, &xm_theme::colors(cx))
            .id(SharedString::from(id.clone()))
            .debug_selector(|| id)
            .text_color(xm_theme::colors(cx).text_muted)
            .cursor_pointer()
            .hover(|it| it.underline())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.start(key.clone(), Aim::Past, window, cx);
            }))
            .child("Past Chats");
        // Beside the words is a new chat.
        let line = div().pl(px(24.0)).flex().flex_wrap().gap_x_4();
        line.child(link)
    }

    /// Has the keyboard in the list while that is in the place of the prompt, and not after.
    pub(super) fn follow_past(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.past_rows(cx).iter().map(|it| it.past.number());
        let rows: Vec<_> = rows.collect();
        let has_more = self.chat.read(cx).chat().and_then(more).is_some();
        let past = &mut self.past;
        let now = cx.background_executor().now();
        let is_moved = !rows.is_empty() && !rows.starts_with(&past.rows);
        if is_moved {
            past.moved = Some(now);
            past.keep_scroll(&rows);
        }
        if rows.is_empty() {
            // Those of a new list are where nothing was. What asks for them is all there is.
            (past.chosen, past.moved, past.fell) = (0, None, None);
            past.is_more |= has_more;
        } else if past.is_more && (!has_more || past.rows.is_empty()) {
            // The first of those that came.
            past.chosen = past.rows.len().min(rows.len() - 1);
            (past.is_more, past.fell) = (false, Some(now));
        } else if is_moved {
            // The chosen one stays so, wherever it is now.
            let chosen = past.rows.get(past.chosen);
            let at = chosen.and_then(|it| rows.iter().position(|its| its == it));
            past.chosen = at.unwrap_or(past.chosen.min(rows.len() - 1));
            if at.is_none() {
                past.fell = Some(now);
            }
        }
        if let Some((its, editor)) = &past.naming {
            // A click elsewhere gives up, and a name is not given to one that is gone.
            let has_keyboard = editor.focus_handle(cx).is_focused(window);
            if !has_keyboard || !rows.contains(&its.number()) {
                past.naming = None;
                if has_keyboard {
                    window.focus(&past.focus);
                }
            }
        }
        past.rows = rows;
        let not_there = match self.is_listing(cx) {
            true => self.prompt.focus_handle(cx),
            false => {
                // Where the next one starts.
                (self.past.chosen, self.past.is_more) = (0, false);
                self.past.scroll.scroll_to_item(0, ScrollStrategy::Top);
                self.past.focus.clone()
            }
        };
        if not_there.contains_focused(window, cx) {
            window.focus(&self.focus_handle(cx));
        }
    }

    /// Opens the one at this place, or goes to the chat of this window that has it open.
    pub(super) fn open_past(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        (self.past.chosen, self.past.is_more) = (at, false);
        let (own, chat) = (self.chat.entity_id(), self.chat.read(cx));
        let past = self.past_rows(cx).get(at).map(|it| &it.past);
        if let Some(there) = past.and_then(|it| chat.open_here(own, it, cx)) {
            return self.go_to_open(there.entity_id(), window, cx);
        }
        let agent = chat.chat().map(|it| &it.agent);
        let there = agent.zip(past);
        if let Some(its) = there.and_then(|(agent, it)| InTerminal::of(agent, it, cx)) {
            return its.show(cx);
        }
        self.chat.update(cx, |it, cx| it.open_past(at, cx));
        window.focus(&self.focus_handle(cx));
        cx.notify();
    }

    /// To that chat. The list is left: it was only to choose one.
    pub(super) fn go_to_open(
        &mut self,
        there: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (workspace, list) = (self.workspace.clone(), self.chat.clone());
        // This panel is being updated.
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |it, cx| {
                it.go_to_agent_chat(there, window, cx);
                let shown = it
                    .agent_chats
                    .as_ref()
                    .map(|it| it.read(cx).panel().clone());
                if let Some(panel) = shown {
                    // A second Enter was for the list, and not for what is written there.
                    panel.update(cx, |it, cx| {
                        let now = Some(cx.background_executor().now());
                        (it.waiting.came_back, it.past.fell) = (now, now);
                    });
                }
            });
            list.update(cx, |it, cx| it.leave(cx));
            if let Some(notice) = list.read(cx).notice.clone() {
                tell(NotificationLevel::Warning, notice, cx);
            }
        });
    }

    /// The place of the one with this number, if a click on its row is for it: not if rows just
    /// moved, nor the second of two, which was for what was there before.
    fn clicked_past(&self, number: u64, click: &ClickEvent, cx: &App) -> Option<usize> {
        if Past::is_new(self.past.moved, cx) || click.click_count() > 1 {
            return None;
        }
        let mut rows = self.past_rows(cx).iter();
        rows.position(|it| it.past.number() == number)
    }

    /// Asks whether to open the one at this place in a terminal.
    fn open_past_in_terminal(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        (self.past.chosen, self.past.is_more) = (at, false);
        self.chat
            .update(cx, |it, cx| it.ask_to_open_in_terminal(at, window, cx));
        cx.notify();
    }

    /// Whether the agent of the list can open one of them in its own interface.
    fn can_open_in_terminal(&self, cx: &mut Context<Self>) -> bool {
        let agents = Agents::global(cx).read(cx);
        let chat = self.chat.read(cx).chat();
        chat.is_some_and(|it| agents.past_interface(&it.agent, "").is_ok())
    }

    /// Asks whether to delete the one at this place.
    fn delete_past(&mut self, at: usize, cx: &mut Context<Self>) {
        (self.past.chosen, self.past.is_more) = (at, false);
        let now = (Timestamp::now(), TimeZone::system());
        let Some([_, used]) = self.past_rows(cx).get(at).map(|it| used(&it.past, &now)) else {
            return;
        };
        self.chat
            .update(cx, |it, cx| it.ask_to_delete_past(at, &used, cx));
        cx.notify();
    }

    /// Shows a field with the name of the one at this place, all of it selected.
    fn name_past(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        (self.past.chosen, self.past.is_more) = (at, false);
        cx.notify();
        let can = self.chat.update(cx, |it, cx| it.can_rename_past(at, cx));
        let Some(past) = self.past_rows(cx).get(at).filter(|_| can) else {
            return;
        };
        let (past, name) = (past.past.clone(), in_one_line(past.past.title()));
        let editor = cx.new(|cx| Editor::single_line(window, cx));
        let document = editor.read(cx).document().clone();
        document.update(cx, |document, cx| document.reload(&name, cx));
        // After the editor has taken the name, which moves its selection.
        let its = editor.clone();
        cx.defer(move |cx| {
            its.update(cx, |it, cx| {
                it.set_selections(Selection::new(0, name.len()).into(), cx)
            })
        });
        editor.focus_handle(cx).focus(window);
        self.past.naming = Some((past, editor));
    }

    /// The keys of the field that it does not use: Enter gives the name, unless it is empty or as
    /// it was, and Escape gives up.
    fn naming_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let Some((past, editor)) = self.past.naming.clone() else {
            return;
        };
        // What is being composed is the input method's.
        let is_composing = editor.update(cx, |it, cx| it.marked_text_range(window, cx).is_some());
        if is_composing || !matches!(key, "enter" | "escape") {
            return;
        }
        cx.stop_propagation();
        if event.is_held {
            return;
        }
        let name = in_one_line(Some(&editor.read(cx).buffer().text()));
        let is_new = !name.is_empty() && name != in_one_line(past.title());
        let at = self.past_rows(cx).iter().position(|it| it.past.is(&past));
        if let Some(at) = at.filter(|_| key == "enter" && is_new) {
            self.chat.update(cx, |it, cx| it.rename_past(at, &name, cx));
        }
        self.past.naming = None;
        window.focus(&self.past.focus);
        cx.notify();
    }

    fn past_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.past.naming.is_some() {
            return self.naming_key(event, window, cx);
        }
        let count = self.past_rows(cx).len();
        let more = self.chat.read(cx).chat().and_then(more);
        if event.keystroke.key == "r" && event.keystroke.modifiers.secondary() {
            if !event.is_held {
                self.chat.update(cx, |it, cx| it.look_again(cx));
            }
            return cx.stop_propagation();
        }
        let last = (count + usize::from(more.is_some())).saturating_sub(1);
        let at = if self.past.is_more {
            count
        } else {
            self.past.chosen
        };
        let at = at.min(last);
        let to = match event.keystroke.key.as_str() {
            "down" => (at + 1).min(last),
            "up" => at.saturating_sub(1),
            "home" => 0,
            "end" => last,
            "enter" => {
                // Not the one that is held since it was for something else, and held on it does
                // not send what is in the box of the chat that is opened.
                if !event.is_held && !Past::is_new(self.past.fell, cx) {
                    self.enter_down = Some(cx.background_executor().now());
                    match more {
                        Some((_, true)) if at == count => {
                            self.chat.update(cx, |it, cx| it.list_more(cx));
                        }
                        _ if at == count => {}
                        _ if event.keystroke.modifiers.shift && self.can_open_in_terminal(cx) => {
                            self.open_past_in_terminal(at, window, cx);
                        }
                        _ => self.open_past(at, window, cx),
                    }
                }
                return cx.stop_propagation();
            }
            // As its cross does.
            "escape" if !event.is_held => {
                self.leave(window, cx);
                return cx.stop_propagation();
            }
            // They ask, and the answer is not a key.
            "delete" | "backspace" | "f2" => {
                match event.keystroke.key.as_str() {
                    _ if event.is_held || at == count => {}
                    // As with Enter: it was for the one that is gone.
                    _ if Past::is_new(self.past.fell, cx) => {}
                    "f2" => self.name_past(at, window, cx),
                    // Not something that is written: the question has the keyboard then.
                    _ => {
                        user_gave_command(cx);
                        self.delete_past(at, cx);
                    }
                }
                return cx.stop_propagation();
            }
            _ => return,
        };
        self.past.is_more = to == count;
        self.past.chosen = to.min(count.saturating_sub(1));
        self.past.scroll.scroll_to_item(to, ScrollStrategy::Top);
        cx.stop_propagation();
        cx.notify();
    }

    /// What is said of one beside its name.
    pub(super) fn past_state(
        &self,
        past: &PastSession,
        now: &(Timestamp, TimeZone),
        cx: &App,
    ) -> PastState {
        let chat = self.chat.read(cx);
        let state = |word, whole: Problem, is_free, is_wrong| PastState {
            word,
            whole,
            is_free,
            is_wrong,
        };
        if let Some((word, whole, is_wrong)) = chat.chat().and_then(|it| it.past_work(past)) {
            // What failed can be tried again.
            return state(word.into(), whole, is_wrong, is_wrong);
        }
        let in_use = chat.in_use(self.chat.entity_id(), past, cx);
        let is_free = in_use.is_none();
        let [word, whole] = in_use.map_or_else(|| used(past, now), |it| it.map(String::from));
        state(word, whole.into(), is_free, false)
    }

    /// The buttons of a row, under the pointer.
    fn render_past_buttons(
        &self,
        (at, number): (usize, u64),
        (can, in_terminal): (PastAbilities, bool),
        cx: &Context<Self>,
    ) -> Div {
        type Does = fn(&mut AgentsPanel, usize, &mut Window, &mut Context<AgentsPanel>);
        let on_click = |does: Does| {
            cx.listener(move |this, click: &ClickEvent, window, cx| {
                // Not one on the row too.
                cx.stop_propagation();
                if let Some(at) = this.clicked_past(number, click, cx) {
                    does(this, at, window, cx);
                }
            })
        };
        let title = "Open in a Terminal\u{2026} (Shift-Enter)".into();
        let terminal = in_terminal.then(|| {
            let id = format!("agent-past-terminal-{at}");
            let button = row_button(id, title, Icon::Terminal, cx);
            button.on_click(on_click(Self::open_past_in_terminal))
        });
        let title = "Rename (F2)".into();
        let rename = can.rename.then(|| {
            let button = sign_row_button(format!("agent-past-rename-{at}"), title, "\u{270e}", cx);
            button.on_click(on_click(Self::name_past))
        });
        let title = "Delete\u{2026} (Backspace)".into();
        let delete = can.delete.then(|| {
            let button = row_button(format!("agent-past-delete-{at}"), title, Icon::Trash2, cx);
            button.on_click(on_click(|this, at, _, cx| this.delete_past(at, cx)))
        });
        let buttons = div().absolute().right_1().flex().gap_1();
        buttons.children(terminal).children(rename).children(delete)
    }

    /// `in_terminal` is whether one can be opened there.
    fn render_past_rows(
        &self,
        range: Range<usize>,
        in_terminal: bool,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = xm_theme::colors(cx);
        let Some(chat) = self.chat.read(cx).chat() else {
            return Vec::new();
        };
        let (first, now) = (range.start, (Timestamp::now(), TimeZone::system()));
        let rows = self.past_rows(cx).get(range).unwrap_or_default().iter();
        let rows = rows.enumerate().map(|(at, it)| {
            let at = first + at;
            let number = it.past.number();
            let row = xm_theme::popup_row(self.past.is_chosen(at), cx)
                .id(("agent-past", number))
                .debug_selector(|| format!("agent-past-{at}"))
                .w_full()
                .h(ROW_HEIGHT)
                .gap_2();
            let naming = self.past.naming.as_ref();
            if let Some((_, editor)) = naming.filter(|(its, _)| its.is(&it.past)) {
                let field = xm_theme::field(cx)
                    .debug_selector(|| "agent-past-name".into())
                    .h(ROW_HEIGHT - px(4.0))
                    .flex_1()
                    .min_w_0()
                    .px_1()
                    .border_color(colors.accent)
                    .child(div().flex_1().min_w_0().child(editor.clone()));
                return row.px_1().child(field).into_any_element();
            }
            let state = self.past_state(&it.past, &now, cx);
            let can = chat.past_abilities().filter(|_| state.is_free);
            let can = can.filter(|it| it.rename || it.delete || in_terminal);
            let color = match state.is_wrong {
                true => colors.notification_error,
                false => colors.text_muted,
            };
            let whole = Whole {
                name: Name {
                    text: match it.name.is_its {
                        true => title_of(&it.past, WHOLE_LENGTH),
                        false => it.name.text.clone(),
                    },
                    ..it.name.clone()
                },
                over: None,
                said: [state.whole.said.map(Into::into), None],
                state: state.whole.text,
                code_font: self.code_font.clone(),
            };
            let when = div().debug_selector(|| format!("agent-past-when-{at}"));
            let when = when.flex_none().text_color(color).child(state.word);
            let when = when.when(can.is_some(), |it| {
                let more = if in_terminal { BUTTON_WIDTH } else { px(0.0) };
                let it = it.min_w(BUTTONS_WIDTH + more).flex().justify_end();
                it.group_hover(GROUP, |it| it.invisible())
            });
            let buttons = can.map(|can| {
                let buttons = self.render_past_buttons((at, number), (can, in_terminal), cx);
                buttons.invisible().group_hover(GROUP, |it| it.visible())
            });
            row.group(GROUP)
                .hover(move |it| it.bg(colors.list_selection_background))
                .child(self.render_name(it.name.clone(), &colors).flex_1())
                .child(when)
                .children(buttons)
                .tooltip(move |_, cx| cx.new(|_| whole.clone()).into())
                .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                    if let Some(at) = this.clicked_past(number, click, cx) {
                        this.open_past(at, window, cx);
                    }
                }))
                .into_any_element()
        });
        rows.collect()
    }

    /// The list, in the place of the conversation and of the box.
    pub(super) fn render_past(&self, colors: &ThemeColors, cx: &Context<Self>) -> Option<Div> {
        let chat = self.chat.read(cx).chat()?;
        let count = chat.past_rows().len();
        let problem = |id: &'static str, it: Problem| {
            let said = it.said.map(|it| self.quoted(colors).child(it));
            let text = div().text_color(colors.notification_error);
            let problem = div().debug_selector(|| id.into());
            problem.child(text.child(it.text)).children(said)
        };
        // Why the chosen one is as it was: the row has only a word for it.
        let chosen = chat.past_rows().get(self.past.chosen);
        let undone = match chosen.and_then(|it| chat.past_work(&it.past)) {
            Some((_, it, true)) => Some(problem("agent-past-undone", it)),
            _ => None,
        };
        let failed = chat.past_problem();
        let problem = failed.map(|it| problem("agent-past-problem", it));
        type Does = fn(&mut AgentChat, &mut Context<AgentChat>);
        let asks = |id: &'static str, is_chosen, (text, can): (&'static str, bool), does: Does| {
            let link = link(is_chosen, colors).id(id).child(text);
            link.debug_selector(|| id.into()).when(can, |it| {
                it.text_color(colors.accent)
                    .cursor_pointer()
                    .hover(|it| it.underline())
                    .on_click(cx.listener(move |this, _, _, cx| this.chat.update(cx, does)))
            })
        };
        let (more, again) = (more(chat), again(chat));
        // Without rows it is there already.
        let again = again.filter(|_| again != more);
        let links = div().flex().gap_4();
        let links = links
            .children(more.map(|it| {
                asks(
                    "agent-past-more",
                    self.past.is_more,
                    it,
                    AgentChat::list_more,
                )
            }))
            .children(again.map(|it| {
                let key = match cfg!(target_os = "macos") {
                    true => "\u{2318}R",
                    false => "Ctrl+R",
                };
                let title = SharedString::from(format!("Look Again ({key})"));
                let again = asks("agent-past-again", false, it, AgentChat::look_again);
                again.tooltip(move |_, cx| cx.new(|_| Tooltip(title.clone())).into())
            }));
        let lacks = self.chat.read(cx).lacks_open(self.chat.entity_id(), cx);
        let lacks = lacks.then(|| "A chat that is open is not in the list.".to_owned());
        let notes = notes(chat).into_iter().chain(lacks);
        let notes = notes.map(|it| div().child(it));
        let rows = cx.processor(|this, range, _, cx| {
            let in_terminal = this.can_open_in_terminal(cx);
            this.render_past_rows(range, in_terminal, cx)
        });
        let rows = uniform_list("agent-past-rows", count, rows)
            .track_scroll(self.past.scroll.clone())
            .size_full();
        let nothing = div().px_3().py_2().text_color(colors.text_muted);
        let foot = div().flex_none().px_3().py_2().flex().flex_col().gap_1();
        let foot = foot.text_color(colors.text_muted).children(undone);
        let foot = foot.children(problem);
        let root = div()
            .debug_selector(|| "agent-past".into())
            .track_focus(&self.past.focus)
            .on_key_down(cx.listener(Self::past_key))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(div().px_3().pt_2().child("Past chats"))
            .child(match count {
                0 => nothing.child(nothing_in_words(chat)).into_any_element(),
                // As high as they are, so that what is under them is by them, and no higher than
                // there is room for.
                _ => div()
                    .h(ROW_HEIGHT * count as f32 + px(8.0))
                    .min_h_0()
                    .p_1()
                    .child(rows)
                    .into_any_element(),
            })
            .child(foot.child(links).children(notes));
        Some(root)
    }
}
