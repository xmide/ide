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

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, FocusHandle, Focusable, KeyDownEvent, Pixels,
    ScrollStrategy, SharedString, UniformListScrollHandle, Window, div, prelude::*, px,
    uniform_list,
};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use xm_theme::ThemeColors;

use super::AgentsPanel;
use super::children::Whole;
use crate::AgentKey;
use crate::agent_chat::{Aim, Chat, ChatState, Name, PastRow, is_open_elsewhere, title_of};
use crate::agents::shown_name;
use crate::shown_folder::folder_name;

const ROW_HEIGHT: Pixels = px(26.0);
/// How much of a title is shown beside the pointer, in letters.
const WHOLE_LENGTH: usize = 300;

/// What the panel has of the list.
pub(super) struct Past {
    pub(super) focus: FocusHandle,
    /// The row that Enter opens.
    pub(super) chosen: usize,
    scroll: UniformListScrollHandle,
}

impl Past {
    pub fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle(),
            chosen: 0,
            scroll: UniformListScrollHandle::new(),
        }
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
        let link = div()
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
        div().pl(px(24.0)).flex().child(link)
    }

    /// Has the keyboard in the list while that is in the place of the prompt, and not after.
    pub(super) fn follow_past(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let not_there = match self.is_listing(cx) {
            true => self.prompt.focus_handle(cx),
            false => {
                // Where the next one starts.
                self.past.chosen = 0;
                self.past.scroll.scroll_to_item(0, ScrollStrategy::Top);
                self.past.focus.clone()
            }
        };
        if not_there.contains_focused(window, cx) {
            window.focus(&self.focus_handle(cx));
        }
    }

    fn open_past(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.past.chosen = at;
        self.chat.update(cx, |it, cx| it.open_past(at, cx));
        window.focus(&self.focus_handle(cx));
        cx.notify();
    }

    fn past_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.past_rows(cx).len().saturating_sub(1);
        let at = self.past.chosen.min(last);
        let to = match event.keystroke.key.as_str() {
            "down" => (at + 1).min(last),
            "up" => at.saturating_sub(1),
            "home" => 0,
            "end" => last,
            "enter" => {
                // Not the one that is held since it was for something else, and held on it does
                // not send what is in the box of the chat that is opened.
                if !event.is_held {
                    self.enter_down = Some(cx.background_executor().now());
                    self.open_past(at, window, cx);
                }
                return cx.stop_propagation();
            }
            _ => return,
        };
        self.past.chosen = to;
        self.past.scroll.scroll_to_item(to, ScrollStrategy::Top);
        cx.stop_propagation();
        cx.notify();
    }

    /// What is said of one beside its name, in a word and whole.
    pub(super) fn past_state(
        &self,
        agent: &AgentKey,
        it: &PastRow,
        now: &(Timestamp, TimeZone),
        cx: &App,
    ) -> [String; 2] {
        if is_open_elsewhere(self.chat.entity_id(), agent, &it.past, cx) {
            return ["Open", "It is open in another window."].map(String::from);
        }
        match when(it.past.updated(), now.0, &now.1) {
            Some([word, whole]) => [word, format!("Last used: {whole}")],
            None => ["", "The agent does not say when it was last used."].map(String::from),
        }
    }

    fn render_past_rows(&self, range: Range<usize>, cx: &Context<Self>) -> Vec<AnyElement> {
        let colors = xm_theme::colors(cx);
        let Some(chat) = self.chat.read(cx).chat() else {
            return Vec::new();
        };
        let (first, now) = (range.start, (Timestamp::now(), TimeZone::system()));
        let rows = self.past_rows(cx).get(range).unwrap_or_default().iter();
        let rows = rows.enumerate().map(|(at, it)| {
            let at = first + at;
            let [word, state] = self.past_state(&chat.agent, it, &now, cx);
            let whole = Whole {
                name: Name {
                    text: match it.name.is_its {
                        true => title_of(&it.past, WHOLE_LENGTH),
                        false => it.name.text.clone(),
                    },
                    ..it.name.clone()
                },
                said: [None, None],
                state,
                code_font: self.code_font.clone(),
            };
            let when = div().debug_selector(|| format!("agent-past-when-{at}"));
            let when = when.flex_none().text_color(colors.text_muted).child(word);
            xm_theme::popup_row(self.past.chosen == at, cx)
                .id(at)
                .debug_selector(|| format!("agent-past-{at}"))
                .w_full()
                .h(ROW_HEIGHT)
                .gap_2()
                .hover(move |it| it.bg(colors.list_selection_background))
                .child(self.render_name(it.name.clone(), &colors).flex_1())
                .child(when)
                .tooltip(move |_, cx| cx.new(|_| whole.clone()).into())
                .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                    // The second of two was for what was there before the list came.
                    if click.click_count() == 1 {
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
        let (count, past) = (chat.past_rows().len(), chat.past());
        let problem = chat.past_problem().map(|it| {
            let said = it.said.map(|it| self.quoted(colors).child(it));
            let text = div().text_color(colors.notification_error);
            let problem = div().debug_selector(|| "agent-past-problem".into());
            problem.child(text.child(it.text)).children(said)
        });
        let more = past.and_then(|it| match (it.is_asking(), it.failure().is_some()) {
            (true, _) if count > 0 => Some(("Asking for more\u{2026}", false)),
            (false, true) => Some(("Try Again", true)),
            (false, false) if it.has_more() => Some(("Show More", true)),
            _ => None,
        });
        let more = more.map(|(text, can)| {
            let more = div().id("agent-past-more").child(text);
            let more = more.debug_selector(|| "agent-past-more".into());
            let more = more.when(can, |it| {
                it.text_color(colors.accent)
                    .cursor_pointer()
                    .hover(|it| it.underline())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.chat.update(cx, |it, cx| it.list_more(cx));
                    }))
            });
            div().flex().child(more)
        });
        let notes = notes(chat).into_iter().map(|it| div().child(it));
        let rows = cx.processor(|this, range, _, cx| this.render_past_rows(range, cx));
        let rows = uniform_list("agent-past-rows", count, rows)
            .track_scroll(self.past.scroll.clone())
            .size_full();
        let nothing = div().px_3().py_2().text_color(colors.text_muted);
        let foot = div().flex_none().px_3().py_2().flex().flex_col().gap_1();
        let foot = foot.text_color(colors.text_muted);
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
            .child(foot.children(problem).children(more).children(notes));
        Some(root)
    }
}
