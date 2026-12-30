//! What can be chosen in the session of a chat, as its model, its mode or a switch: a button for
//! each under the box of the prompt, in the Agents panel, that opens the list of its values. The
//! first are in the row of Send, always in view, and the others over it, where they can scroll.
//!
//! - A button says what the agent said last. What the user chose is asked for, and until the agent
//!   answers the button has a sign for that and still says what is.
//! - What changed without the user having asked for it, and what they asked for and did not get, is
//!   said in lines over the buttons, until they send a prompt or put them away.
//! - The names and what is said of them are of the agent, and are in the font of code, with a sign
//!   for what is not seen. Two that read the same have their id beside them, and one that reads
//!   as nothing has it in its place.
//!
//! In some modes an agent does not ask before it acts. The protocol has nothing that says which:
//! only that an option is the mode, and even that is optional. So:
//! - What guards a choice is the same for every option, and rests on no guess: no button changes
//!   anything by itself, a switch neither. In the list, a click counts that went down on the value
//!   half a second or more after the list was there as it is, and that is not the rest of a double
//!   click, nor one that brings the window to the front. No value is chosen before the arrows do,
//!   and Enter that is held chooses nothing. Something typed to look for one chooses the best that
//!   is found, but nothing in the list of the mode, whatever its words, nor a value that seems to
//!   be such a mode. A press outside the list closes it, and does nothing else. When the window is
//!   not in front any more it closes too, and the keyboard goes to nothing.
//! - The mode is in the row of Send, whatever its place in the order of the agent, also when
//!   something is asked in a low window.
//! - The words are looked at too ([`seems_unasked`]). An option that is at such a value comes
//!   first, in the colour of a warning. It is said to be a guess, and in the list of a mode that
//!   what each does is only what the agent says.
//!
//! Nothing of this is kept: a chat that is started again has what the agent starts with.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, ClickEvent, Context, Corner, Div, Entity, FocusHandle, Focusable,
    KeyDownEvent, MouseButton, MouseDownEvent, Pixels, ScrollHandle, SharedString, Stateful,
    Subscription, Window, anchored, deferred, div, point, prelude::*, px,
};
use xm_agents::{OptionId, OptionNews, OptionValue, SessionOption};
use xm_editor::{Editor, EditorEvent, InsertTab, Outdent};
use xm_icons::{Icon, icon};
use xm_markdown::is_hidden;
use xm_theme::{OneLine, ThemeColors};

mod asking;

use crate::Workspace;
use crate::activity_bar::PanelDock;
use crate::agent_chat::{AgentChat, Chat, Problem};
use crate::agent_question::LOW;
use crate::agent_request::one_line;
use crate::agents::shown_name;
use crate::agents_panel::AgentsPanel;
use crate::fuzzy::fuzzy_filter;
use crate::icon_button::row_button;

/// How long a list is there as it is before something is chosen in it.
const NOT_YET: Duration = Duration::from_millis(500);
/// With more values than these a list has a field to look for one.
const SEARCHED: usize = 8;
/// How many values are drawn. The others are found with that field.
const MOST_ROWS: usize = 300;
/// How many options are in the row of Send at most, and how high the others are: two rows, and with
/// more they scroll.
const PINNED: usize = 3;
const OTHERS_HEIGHT: Pixels = px(46.0);
const LIST_WIDTH: Pixels = px(320.0);
const LIST_HEIGHT: Pixels = px(340.0);
/// How much is shown of a name, and of what is said of something, in letters; and of what an
/// option is on its button, which may be cut further.
const NAME_LENGTH: usize = 80;
const DESCRIPTION_LENGTH: usize = 300;
const BUTTON_LENGTH: usize = 40;

/// What is said, without what is between its letters, of a mode in which an agent acts without
/// asking.
const UNASKED: [&str; 33] = [
    "bypass",
    "yolo",
    "danger",
    "unrestricted",
    "autonomous",
    "unattended",
    "autopilot",
    "fullaccess",
    "fullauto",
    "fulltrust",
    "autoapprove",
    "autoaccept",
    "automaticallyapprove",
    "automaticallyaccept",
    "allowall",
    "approveall",
    "acceptall",
    "acceptsall",
    "allpermissions",
    "handlespermission",
    "skippermission",
    "skipconfirm",
    "neverask",
    "neverprompt",
    "dontask",
    "doesntask",
    "doesnotask",
    "wontask",
    "noapproval",
    "withoutasking",
    "withoutprompt",
    "withoutconfirm",
    "withoutapproval",
];

/// Whether what an agent says of a value seems to be that it acts without asking. It is a guess:
/// other words, and other languages, are not known. The word auto alone is not here, as it is said of
/// models and efforts too: [`asking`] knows it.
pub(crate) fn seems_unasked<'a>(said: impl IntoIterator<Item = &'a str>) -> bool {
    said.into_iter().any(|said| {
        let letters = said
            .chars()
            .filter(|it| it.is_alphanumeric() && !is_hidden(*it));
        let joined = letters.flat_map(char::to_lowercase).collect::<String>();
        UNASKED.iter().any(|it| joined.contains(it))
    })
}

/// Some words, and whether they are the agent's.
pub(crate) type Said = (SharedString, bool);

pub(crate) fn ours(text: impl Into<SharedString>) -> Said {
    (text.into(), false)
}

/// A name of the agent's, or the id of what has it if there is nothing to read in it.
pub(crate) fn its(name: &str, id: &str) -> Said {
    let shown = [name, id].map(|it| one_line(it, NAME_LENGTH).0);
    let shown = shown.into_iter().find(|it| !it.trim().is_empty());
    shown.map_or_else(|| ours("(no name)"), |it| (it.into(), true))
}

fn option_name(id: &OptionId, name: Option<&str>) -> Said {
    match id {
        OptionId::Modes => ours("Mode"),
        OptionId::Config(id) => its(name.unwrap_or_default(), id),
    }
}

fn value_name(is_switch: bool, value: &OptionValue) -> Said {
    match (is_switch, &*value.id) {
        (true, SessionOption::ON) => ours("On"),
        (true, _) => ours("Off"),
        _ => its(&value.name, &value.id),
    }
}

/// A value as it is shown in its list.
struct Row {
    id: String,
    name: Said,
    /// What it is asked for by, if another reads the same.
    apart: Option<SharedString>,
    description: Option<SharedString>,
    group: Option<SharedString>,
    is_unasked: bool,
}

impl Row {
    /// Its name, with its id if another reads the same.
    fn whole(&self) -> Said {
        match &self.apart {
            Some(id) => (format!("{} ({id})", self.name.0).into(), true),
            None => self.name.clone(),
        }
    }
}

/// Whether the agent seems not to ask, or to decide itself what to ask, at this value.
fn is_unasked(option: &SessionOption, value: &OptionValue) -> bool {
    if option.is_switch {
        let said = [option.name.as_deref(), option.description.as_deref()];
        return value.id == SessionOption::ON && seems_unasked(said.into_iter().flatten());
    }
    let more = value.description.as_deref();
    seems_unasked([&*value.id, &*value.name].into_iter().chain(more))
        || asking::is_auto(option, value)
}

fn rows(option: &SessionOption) -> Vec<Row> {
    let rows = option.values.iter().map(|value| Row {
        id: value.id.clone(),
        name: value_name(option.is_switch, value),
        apart: None,
        description: value
            .description
            .as_ref()
            .map(|it| one_line(it, DESCRIPTION_LENGTH).0.into()),
        group: value
            .group
            .as_ref()
            .map(|it| one_line(it, NAME_LENGTH).0.into()),
        is_unasked: is_unasked(option, value),
    });
    let mut rows: Vec<Row> = rows.collect();
    let mut names = HashMap::<SharedString, usize>::new();
    for row in &rows {
        *names.entry(row.name.0.clone()).or_default() += 1;
    }
    for row in &mut rows {
        if names[&row.name.0] > 1 {
            row.apart = Some(one_line(&row.id, NAME_LENGTH).0.into());
        }
    }
    rows
}

/// An option as its button has it.
struct Button {
    id: OptionId,
    name: Said,
    value: Said,
    is_asked: bool,
    is_mode: bool,
    /// Whether it is at a value that seems not to ask.
    is_unasked: bool,
}

impl Button {
    fn of(option: &SessionOption, is_asked: bool) -> Self {
        let rows = rows(option);
        let current = rows.iter().find(|it| it.id == option.current);
        let value = current.map_or_else(|| its("", &option.current), Row::whole);
        // One that is not among them says no more than its id.
        let unknown = || OptionValue {
            id: option.current.clone(),
            name: String::new(),
            description: None,
            group: None,
        };
        let is_known = current.map(|it| it.is_unasked);
        Self {
            id: option.id.clone(),
            name: option_name(&option.id, option.name.as_deref()),
            value,
            is_asked,
            is_mode: option.is_mode,
            is_unasked: is_known.unwrap_or_else(|| is_unasked(option, &unknown())),
        }
    }
}

/// What the agent said of an option, in one sentence.
fn in_words(agent: &str, news: &OptionNews, is_switch: bool) -> Vec<Said> {
    let name = option_name(&news.id, news.name.as_deref());
    let value = |it: &OptionValue| value_name(is_switch, it);
    match (&news.to, &news.meanwhile) {
        (None, _) => vec![
            ours(format!("{agent} does not give")),
            name,
            ours("any more. It was"),
            value(&news.from),
        ],
        (Some(to), Some(meanwhile)) => vec![
            ours(format!("{agent} said that")),
            name,
            ours("was"),
            value(meanwhile),
            ours("and then that it changed it to"),
            value(to),
        ],
        (Some(to), None) => vec![
            ours(format!("{agent} changed")),
            name,
            ours("from"),
            value(&news.from),
            ours("to"),
            value(to),
        ],
    }
}

/// Whether it seems that the agent does more without asking with `one` than with `other`.
fn asks_less(one: &SessionOption, other: &SessionOption) -> bool {
    asking::asks_less(one, other).unwrap_or_else(|| {
        let [one, other] = [one, other].map(|it| Button::of(it, false).is_unasked);
        one && !other
    })
}

/// Whether what was chosen (`was`) can be asked for again, with nobody asked, where the agent is at
/// another value `now`, which the user may have chosen in a terminal. How much it asks may not
/// become less, nor be something of which that is not known.
pub(crate) fn may_be_set_back(was: &SessionOption, now: &SessionOption) -> bool {
    asking::surely_asks(was, now).unwrap_or_else(|| !asks_less(was, now))
}

/// What a chat is compared with.
#[derive(Clone, Copy)]
pub(crate) enum Before {
    OtherChat,
    /// The same chat, before it went to a terminal.
    Terminal,
}

/// What is not as it was in the chat that another goes on from, one sentence for each: how it was,
/// and is. Those that may not ask any more are the first: there may be no room for all.
pub(crate) fn not_as_before(
    all: &[(&SessionOption, Option<&SessionOption>)],
    before: Before,
) -> Vec<Vec<Said>> {
    let (where_, was_there) = match before {
        Before::OtherChat => ("Not as in the other chat:", "there."),
        Before::Terminal => ("Not as before the terminal:", "then."),
    };
    let said = all.iter().map(|(was, now)| {
        let asks = !now.is_some_and(|now| asks_less(now, was));
        let was = Button::of(was, false);
        let now = now.map(|it| Button::of(it, false));
        let mut said = vec![ours(where_), was.name];
        match now {
            None => said.extend([ours("was"), was.value, ours("there, and is not here.")]),
            Some(now) => {
                said.extend([ours("is"), now.value, ours("here, and was"), was.value]);
                said.push(ours(was_there));
                if !asks {
                    said.push(ours(
                        "By its words it may do things here without asking you. xmide only guesses \
                         that.",
                    ));
                }
            }
        }
        (asks, said)
    });
    let mut said: Vec<_> = said.collect();
    said.sort_by_key(|it| it.0);
    said.into_iter().map(|it| it.1).collect()
}

/// What is as it was there again, though the agent began in another way: at least one.
pub(crate) fn as_before_again(all: &[&SessionOption], before: Before) -> Vec<Said> {
    let where_ = match before {
        Before::OtherChat => "As in the other chat again:",
        Before::Terminal => "As before the terminal again:",
    };
    let options = all.iter().enumerate().flat_map(|(at, it)| {
        let Button { name, value, .. } = Button::of(it, false);
        let end = if at + 1 == all.len() { "." } else { "," };
        [name, (format!("{}{end}", value.0).into(), value.1)]
    });
    [ours(where_)].into_iter().chain(options).collect()
}

/// The whole of a name and of a value, beside the pointer, and the font of code.
#[derive(Clone)]
struct Whole([Said; 2], SharedString);

impl Render for Whole {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lines = self.0.iter().map(|(text, is_its)| {
            let line = div().child(text.clone());
            line.when(*is_its, |it| it.font_family(self.1.clone()))
        });
        let block = xm_theme::tooltip(cx).debug_selector(|| "agent-option-whole".into());
        block.max_w(LIST_WIDTH).text_xs().children(lines)
    }
}

/// The options of the chat as they are drawn.
#[derive(Default)]
pub(crate) struct Selectors {
    /// The chat and the revision of its options that the buttons are of.
    known: Option<(u64, u64)>,
    buttons: Vec<Button>,
    pub(crate) choosing: Option<Choosing>,
}

/// The list of the values of an option, while it is open.
pub(crate) struct Choosing {
    chat: u64,
    /// As it is drawn, and since when.
    pub(crate) option: SessionOption,
    since: Instant,
    rows: Vec<Row>,
    /// Those that have what is looked for, by their places in the rows.
    found: Vec<usize>,
    search: Option<Entity<Editor>>,
    /// The value that Enter takes.
    pub(crate) chosen: Option<String>,
    /// The one the button of the mouse went down on when it could be chosen.
    pressed: Option<String>,
    pub(crate) focus: FocusHandle,
    /// What had the keyboard.
    before: Option<FocusHandle>,
    scroll: ScrollHandle,
    _changed: Vec<Subscription>,
}

impl Selectors {
    /// The buttons as they read: with a sign for one that is asked for, and for a warning.
    #[cfg(test)]
    pub(crate) fn read(&self) -> Vec<String> {
        let read = |it: &Button| {
            let warns = if it.is_unasked { "! " } else { "" };
            let asked = if it.is_asked { " ..." } else { "" };
            format!("{warns}{}: {}{asked}", it.name.0, it.value.0)
        };
        self.buttons.iter().map(read).collect()
    }
}

impl Choosing {
    /// Finds what is written in the field. The best is chosen, as somebody looks for it; not in the
    /// list of the mode, where that may be one in which the agent does not ask, nor if it seems to
    /// be so.
    fn look(&mut self, cx: &App) {
        let written = self
            .search
            .as_ref()
            .map(|it| it.read(cx).buffer().text())
            .unwrap_or_default();
        let texts = self.option.values.iter();
        let texts: Vec<_> = texts.map(|it| format!("{} {}", it.name, it.id)).collect();
        self.found = fuzzy_filter(written.trim(), texts.iter().map(String::as_str));
        let is_looked_for = !written.trim().is_empty() && !self.option.is_mode;
        let first = self.found.first().filter(|_| is_looked_for);
        let first = first.map(|it| &self.rows[*it]);
        self.chosen = first.filter(|it| !it.is_unasked).map(|it| it.id.clone());
    }

    /// Those that are drawn, by their places in the rows.
    fn drawn(&self) -> &[usize] {
        &self.found[..self.found.len().min(MOST_ROWS)]
    }

    #[cfg(test)]
    pub(crate) fn names(&self) -> Vec<String> {
        let rows = self.drawn().iter().map(|it| &self.rows[*it]);
        rows.map(|it| it.name.0.to_string()).collect()
    }
}

impl AgentsPanel {
    /// Has the options as the agent said them last. A list that is open goes on with what is there
    /// now, or closes if its option is not there any more.
    pub(crate) fn follow_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chat = self.chat.read(cx).chat();
        let options = chat.and_then(|it| Some((it.number, it.options()?)));
        let known = options.map(|(number, it)| (number, it.revision()));
        if self.selectors.known == known {
            return;
        }
        self.selectors.known = known;
        let all = options.iter().flat_map(|(_, options)| {
            let button = |it| Button::of(it, options.asked(&it.id).is_some());
            options.iter().map(button)
        });
        let mut buttons: Vec<_> = all.collect();
        // Those that seem not to ask, whatever comes before them, and the mode. The others stay in
        // the order of the agent.
        buttons.sort_by_key(|it| (!it.is_unasked, !it.is_mode));
        if let Some(at) = buttons.iter().position(|it| it.is_mode)
            && at >= PINNED
        {
            buttons[PINNED - 1..=at].rotate_right(1);
        }
        self.selectors.buttons = buttons;
        let Some(choosing) = &mut self.selectors.choosing else {
            return;
        };
        let now = options.filter(|it| it.0 == choosing.chat);
        let now = now.and_then(|(_, it)| it.get(&choosing.option.id));
        match now {
            Some(now) if *now == choosing.option => {}
            Some(now) => {
                choosing.option = now.clone();
                choosing.rows = rows(now);
                choosing.since = cx.background_executor().now();
                choosing.pressed = None;
                let chosen = choosing.chosen.take();
                choosing.look(cx);
                choosing.chosen = chosen
                    .filter(|id| choosing.found.iter().any(|it| choosing.rows[*it].id == *id));
            }
            None => {
                // The keys that come next are for what is not there any more.
                let is_in_it = choosing.focus.contains_focused(window, cx);
                self.selectors.choosing = None;
                if is_in_it {
                    window.focus(&self.focus_handle);
                }
            }
        }
    }

    /// Opens the list of an option, or that of the first one, and gives it the keyboard.
    pub(crate) fn open_option(
        &mut self,
        id: Option<&OptionId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.follow_options(window, cx);
        let first = self.selectors.buttons.first().map(|it| &it.id);
        let chat = self.chat.read(cx).chat();
        let option = id.or(first).zip(chat).and_then(|(id, chat)| {
            let option = chat.options()?.get(id)?.clone();
            Some((chat.number, option))
        });
        let Some((chat, option)) = option else {
            return;
        };
        let open = self.selectors.choosing.take();
        let before = open.map_or_else(|| window.focused(cx), |it| it.before);
        let focus = cx.focus_handle();
        let search = (option.values.len() > SEARCHED).then(|| {
            cx.new(|cx| {
                let mut editor = Editor::single_line(window, cx);
                editor.set_placeholder("Search");
                editor
            })
        });
        window.focus(&match &search {
            Some(search) => search.focus_handle(cx),
            None => focus.clone(),
        });
        let mut changed = vec![
            // The keyboard went elsewhere, and stays there. This is heard while the window is drawn,
            // when nothing can be told to be drawn again.
            cx.on_focus_out(&focus, window, |this, _, _, cx| {
                this.selectors.choosing = None;
                let panel = cx.weak_entity();
                cx.defer(move |cx| drop(panel.update(cx, |_, cx| cx.notify())));
            }),
            // The key that comes when the user is back is for the list, which they see no more: it
            // is for nothing, and not for the prompt, which it would send.
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() && this.selectors.choosing.take().is_some() {
                    window.focus(&this.focus_handle);
                    cx.notify();
                }
            }),
        ];
        changed.extend(search.as_ref().map(|search| {
            cx.subscribe(search, |this, _, event, cx| {
                if matches!(event, EditorEvent::Edited)
                    && let Some(choosing) = &mut this.selectors.choosing
                {
                    choosing.look(cx);
                    choosing.scroll.scroll_to_item(0);
                    cx.notify();
                }
            })
        }));
        let mut choosing = Choosing {
            chat,
            since: cx.background_executor().now(),
            rows: rows(&option),
            found: Vec::new(),
            option,
            search,
            chosen: None,
            pressed: None,
            focus,
            before,
            scroll: ScrollHandle::new(),
            _changed: changed,
        };
        choosing.look(cx);
        self.selectors.choosing = Some(choosing);
        cx.notify();
    }

    /// Closes the list, and gives the keyboard back.
    fn close_option(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(choosing) = self.selectors.choosing.take() {
            let prompt = || self.prompt.focus_handle(cx);
            window.focus(&choosing.before.unwrap_or_else(prompt));
            cx.notify();
        }
    }

    /// The list of the option after the one that is open, or before it.
    fn next_option(&mut self, is_back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.selectors.choosing else {
            return;
        };
        let buttons = &self.selectors.buttons;
        let at = buttons.iter().position(|it| it.id == open.option.id);
        let step = if is_back { buttons.len() - 1 } else { 1 };
        if let Some(at) = at {
            let next = buttons[(at + step) % buttons.len()].id.clone();
            self.open_option(Some(&next), window, cx);
        }
    }

    /// Whether something can be chosen in the list that is open now.
    pub(crate) fn can_choose(&self, cx: &App) -> bool {
        let options = self.chat.read(cx).chat().and_then(Chat::options);
        self.selectors.choosing.as_ref().is_some_and(|it| {
            let now = cx.background_executor().now();
            now.duration_since(it.since) >= NOT_YET
                && options.and_then(|options| options.get(&it.option.id)) == Some(&it.option)
        })
    }

    fn choose_value(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(choosing) = &self.selectors.choosing else {
            return;
        };
        let (number, id) = (choosing.chat, choosing.option.id.clone());
        self.close_option(window, cx);
        self.chat
            .update(cx, |it, cx| it.set_option(number, &id, value, cx));
    }

    fn option_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let can_choose = self.can_choose(cx);
        let Some(choosing) = &mut self.selectors.choosing else {
            return;
        };
        let place = |id: &str| {
            let mut drawn = choosing.drawn().iter();
            drawn.position(|it| choosing.rows[*it].id == id)
        };
        let to = match event.keystroke.key.as_str() {
            "escape" => {
                self.close_option(window, cx);
                None
            }
            "enter" => {
                // Held on, it does not send the prompt.
                self.enter_down = Some(cx.background_executor().now());
                let chosen = choosing.chosen.clone();
                if let Some(chosen) = chosen.filter(|_| can_choose && !event.is_held) {
                    self.choose_value(&chosen, window, cx);
                }
                None
            }
            "tab" => {
                self.next_option(event.keystroke.modifiers.shift, window, cx);
                None
            }
            key @ ("up" | "down") => {
                let last = choosing.drawn().len().saturating_sub(1);
                let chosen = choosing.chosen.as_deref().and_then(place);
                Some(match (chosen, key) {
                    // What it is now, which changes nothing.
                    (None, _) => place(&choosing.option.current).unwrap_or(0),
                    (Some(at), "up") => at.saturating_sub(1),
                    (Some(at), _) => (at + 1).min(last),
                })
            }
            _ => return,
        };
        if let Some(to) = to
            && let Some(choosing) = &mut self.selectors.choosing
            && let Some(row) = choosing.drawn().get(to).copied()
        {
            choosing.chosen = Some(choosing.rows[row].id.clone());
            choosing.scroll.scroll_to_item(to);
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Whether something is asked in a low window: only what says how the agent works is beside it,
    /// so that the answers are in view.
    pub(crate) fn is_tight(&self, window: &Window) -> bool {
        self.question.is_some() && window.viewport_size().height < LOW
    }

    /// Some words of xmide and some of the agent's, apart, as many lines as they need.
    pub(crate) fn sentence(&self, said: impl IntoIterator<Item = Said>) -> Div {
        let said = said.into_iter().map(|(text, is_its)| {
            let words = div().max_w_full().child(text);
            words.when(is_its, |it| it.font_family(self.code_font.clone()))
        });
        div().flex().flex_wrap().gap_x_1().children(said)
    }

    /// What changed without having been asked for, and what was asked for and is not so.
    pub(crate) fn render_option_news(
        &self,
        name: &SharedString,
        colors: &ThemeColors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if self.is_tight(window) {
            return None;
        }
        let options = self.chat.read(cx).chat()?.options()?;
        let agent = shown_name(name);
        let is_switch = |id: &OptionId| options.get(id).is_some_and(|it| it.is_switch);
        let news = options.news().iter();
        let news = news.map(|it| self.sentence(in_words(&agent, it, is_switch(&it.id))));
        let refusal = options.refusal().map(|it| {
            let why = it.error.as_ref().map(|it| it.to_string());
            let why = why.and_then(|it| Problem::said(String::new(), &it).said);
            let why = why.map(|it| {
                let why = div().debug_selector(|| "agent-option-why".into());
                why.font_family(self.code_font.clone()).child(it)
            });
            div()
                .child(self.sentence([
                    ours(format!("{agent} did not change")),
                    option_name(&it.id, it.name.as_deref()),
                    ours("to"),
                    value_name(is_switch(&it.id), &it.value),
                ]))
                .children(why)
        });
        let lines: Vec<_> = news.chain(refusal).collect();
        if lines.is_empty() {
            return None;
        }
        let lines = div()
            .id("agent-option-news")
            .debug_selector(|| "agent-option-news".into())
            .flex_1()
            .min_w_0()
            .max_h(px(90.0))
            .overflow_y_scroll()
            .children(lines);
        let id = "agent-option-news-seen";
        let hide = row_button(id.into(), "Hide This".into(), Icon::X, cx);
        let hide = hide.on_click(cx.listener(|this, _, _, cx| {
            this.chat.update(cx, AgentChat::forget_option_news);
        }));
        let line = div().id("agent-option-news-line").flex().gap_1();
        let line = line.text_color(colors.notification_warning);
        // The keyboard stays where the user writes.
        let line = line.on_any_mouse_down(|_, window, _| window.prevent_default());
        Some(line.child(lines).child(hide))
    }

    /// The buttons: those that are in the row of Send, and the others, if there are.
    pub(crate) fn render_options(
        &self,
        name: &SharedString,
        colors: &ThemeColors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> [Option<Stateful<Div>>; 2] {
        let buttons = self.selectors.buttons.iter().enumerate();
        let mut first: Vec<_> = buttons
            .map(|(at, it)| self.render_option(at, it, name, colors, window, cx))
            .collect();
        let its = self.selectors.buttons.iter().take(PINNED);
        let its = its.take_while(|it| it.is_mode || it.is_unasked);
        let others = first.split_off(its.count());
        // There is no room for the others then, but the user knows of one that seems not to ask.
        let is_tight = self.is_tight(window);
        let out = self.selectors.buttons[first.len()..].iter();
        let out = out.filter(|it| is_tight && it.is_unasked).count();
        first.extend((out > 0).then(|| {
            let more = div().debug_selector(|| "agent-options-out".into());
            let more = more.text_color(colors.notification_warning);
            more.child(format!("{out} more"))
        }));
        let options = self.chat.read(cx).chat().and_then(Chat::options);
        let cut = options.filter(|it| it.is_cut()).map(|_| {
            let line = div().text_color(colors.notification_warning);
            let line = line.debug_selector(|| "agent-options-cut".into());
            line.child("It has more options than these")
        });
        let row = |id: &'static str, its: Vec<Div>| {
            let row = div().id(id).debug_selector(|| id.into()).min_w_0();
            let row = row.text_size(px(11.0)).flex().flex_wrap().gap_1();
            (!its.is_empty()).then(|| row.children(its))
        };
        let others = row("agent-options-others", others)
            .filter(|_| !is_tight)
            .map(|it| it.max_h(OTHERS_HEIGHT).overflow_y_scroll());
        let others = (others.is_some() || cut.is_some()).then(|| {
            div()
                .id("agent-options-more")
                .children(others)
                .children(cut)
        });
        [row("agent-options", first), others]
    }

    fn render_option(
        &self,
        at: usize,
        button: &Button,
        name: &SharedString,
        colors: &ThemeColors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let choosing = self.selectors.choosing.as_ref();
        let open = choosing.filter(|it| it.option.id == button.id);
        let (color, border) = match button.is_unasked {
            true => (colors.notification_warning, colors.notification_warning),
            false => (colors.text, colors.surface_border),
        };
        let code = self.code_font.clone();
        let words = |(text, is_its): &Said, shrink: f32| {
            let text = one_line(text, BUTTON_LENGTH).0;
            let mut words = div().min_w_0().one_line(text);
            words.style().flex_shrink = Some(shrink);
            words.when(*is_its, |it| it.font_family(code.clone()))
        };
        // The name gets shorter first, to nothing: what it is at stays.
        let name_drawn = words(&button.name, 1000.0)
            .debug_selector(|| format!("agent-option-name-{at}"))
            .text_color(colors.text_muted);
        let value_drawn = words(&button.value, 1.0)
            .debug_selector(|| format!("agent-option-at-{at}"))
            .text_color(color);
        let whole = Whole(
            [&button.name, &button.value].map(Clone::clone),
            code.clone(),
        );
        let (id, hovered) = (button.id.clone(), colors.list_selection_background);
        let drawn = div()
            .id(("agent-option", at))
            .debug_selector(|| format!("agent-option-{at}"))
            .max_w_full()
            .h(px(20.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .gap_1()
            .rounded(xm_theme::CONTROL_RADIUS)
            .border_1()
            .border_color(border)
            .when(open.is_some(), |it| it.bg(hovered))
            .cursor_pointer()
            .hover(move |it| it.bg(hovered))
            .when(button.is_unasked, |it| {
                it.child(icon(Icon::TriangleAlert, px(11.0), color))
            })
            .child(name_drawn)
            .child(value_drawn)
            .when(button.is_asked, |it| {
                it.child(div().flex_none().child("\u{2026}"))
            })
            .child(icon(Icon::ChevronDown, px(11.0), colors.text_muted))
            .tooltip(move |_, cx| cx.new(|_| whole.clone()).into())
            // The keyboard goes from where the user writes to the list, and back there.
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.open_option(Some(&id), window, cx);
            }));
        let list = open.map(|it| {
            let list = self.render_choosing(it, name, colors, window, cx);
            let place = anchored()
                .anchor(Corner::BottomLeft)
                .offset(point(px(0.0), px(-4.0)))
                .snap_to_window_with_margin(px(8.0));
            // Where the button starts, so that it goes with it.
            let start = div().absolute().top_0().left_0();
            start.child(deferred(place.child(list)).with_priority(1))
        });
        div().relative().max_w_full().child(drawn).children(list)
    }

    /// The list, over everything else.
    fn render_choosing(
        &self,
        choosing: &Choosing,
        name: &SharedString,
        colors: &ThemeColors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let option = &choosing.option;
        let muted = || div().text_color(colors.text_muted);
        let (title, is_its) = option_name(&option.id, option.name.as_deref());
        let title = div().one_line(title);
        let title = title.when(is_its, |it| it.font_family(self.code_font.clone()));
        let description = option.description.as_ref().map(|it| {
            let said = one_line(it, DESCRIPTION_LENGTH).0;
            muted().font_family(self.code_font.clone()).child(said)
        });
        let mut group = None;
        let rows = choosing.drawn().iter().enumerate().map(|(at, row)| {
            let row = &choosing.rows[*row];
            // Not again for each of the group.
            let over = row.group.as_ref().filter(|it| group != Some(*it));
            group = row.group.as_ref();
            let over = over.map(|it| {
                let over = muted().px(px(10.0)).pt_1().text_size(px(11.0));
                over.font_family(self.code_font.clone())
                    .one_line(it.clone())
            });
            let drawn = self.render_value(choosing, at, row, colors, cx);
            div().flex_none().children(over).child(drawn)
        });
        let rows: Vec<AnyElement> = rows.map(IntoElement::into_any_element).collect();
        let nothing = rows
            .is_empty()
            .then(|| muted().px(px(10.0)).child("Nothing matches"));
        let more = choosing.found.len() - choosing.drawn().len();
        let agent = shown_name(name);
        let notes = [
            (more > 0).then(|| format!("{more} more: write some of the name to find them")),
            (option.left_out > 0)
                .then(|| format!("There are {} more that cannot be shown", option.left_out)),
        ];
        let mode = option.is_mode.then(|| {
            let note = div().debug_selector(|| "agent-option-of-mode".into());
            note.child(format!(
                "What each does is what {agent} says of it, and xmide cannot check it. In some \
                 modes an agent does not ask before it acts."
            ))
        });
        let has_others = self.selectors.buttons.len() > 1;
        let keys = match has_others {
            true => "Up, Down and Enter, Tab for the next one",
            false => "Up, Down and Enter",
        };
        let high = window.viewport_size().height;
        xm_theme::popup(cx)
            .id("agent-option-list")
            .debug_selector(|| "agent-option-list".into())
            .track_focus(&choosing.focus)
            .on_key_down(cx.listener(Self::option_key))
            // The field would take them.
            .capture_action(cx.listener(|this, _: &InsertTab, window, cx| {
                this.next_option(false, window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &Outdent, window, cx| {
                this.next_option(true, window, cx);
                cx.stop_propagation();
            }))
            .occlude()
            // It is for closing the list, and for nothing that is there.
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.close_option(window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }))
            .on_any_mouse_down(|_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .w(LIST_WIDTH.min(window.viewport_size().width - px(16.0)))
            .p(xm_theme::POPUP_PADDING)
            .flex()
            .flex_col()
            .gap_1()
            .text_size(px(12.0))
            .child(div().px(px(10.0)).pt_1().child(title).children(description))
            .children(choosing.search.as_ref().map(|it| {
                let field = div().flex_1().min_w_0().child(it.clone());
                xm_theme::field(cx).child(field)
            }))
            .child(
                div()
                    .id("agent-option-values")
                    .max_h(LIST_HEIGHT.min(high * 0.5))
                    .overflow_y_scroll()
                    .track_scroll(&choosing.scroll)
                    .flex()
                    .flex_col()
                    .children(rows)
                    .children(nothing),
            )
            .child(
                muted()
                    .px(px(10.0))
                    .pb_1()
                    .text_size(px(11.0))
                    .children(notes.into_iter().flatten().map(|it| div().child(it)))
                    .children(mode)
                    .child(div().one_line(keys)),
            )
    }

    fn render_value(
        &self,
        choosing: &Choosing,
        at: usize,
        row: &Row,
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let is_current = row.id == choosing.option.current;
        let code = self.code_font.clone();
        let (name, is_its) = row.name.clone();
        let sign = is_current.then(|| icon(Icon::Check, px(13.0), colors.text));
        let quoted = |text: &SharedString| {
            let quoted = div().text_size(px(11.0)).text_color(colors.text_muted);
            quoted.font_family(code.clone()).child(text.clone())
        };
        let unasked = row.is_unasked.then(|| {
            let note = div().debug_selector(|| format!("agent-value-unasked-{at}"));
            let note = note
                .text_size(px(11.0))
                .text_color(colors.notification_warning);
            note.child("By its words it may not ask you before it acts")
        });
        let id = row.id.clone();
        let hovered = colors.list_selection_background;
        xm_theme::popup_row(choosing.chosen.as_ref() == Some(&row.id), cx)
            .id(("agent-option-value", at))
            .debug_selector(|| format!("agent-value-{at}"))
            .items_start()
            .whitespace_normal()
            .py_1()
            .gap_2()
            .hover(move |it| it.bg(hovered))
            .child(div().flex_none().w(px(13.0)).pt(px(2.0)).children(sign))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .when(is_its, |it| it.font_family(code.clone()))
                            .child(name),
                    )
                    .children(row.apart.as_ref().map(quoted))
                    .children(row.description.as_ref().map(quoted))
                    .children(unasked),
            )
            .on_mouse_down(MouseButton::Left, {
                let id = id.clone();
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let can_choose = this.can_choose(cx) && !event.first_mouse;
                    if let Some(choosing) = &mut this.selectors.choosing {
                        choosing.pressed = can_choose.then(|| id.clone());
                    }
                })
            })
            .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                let choosing = this.selectors.choosing.as_mut();
                let pressed = choosing.and_then(|it| it.pressed.take());
                if pressed.as_ref() == Some(&id) && click.click_count() == 1 {
                    this.choose_value(&id, window, cx);
                }
            }))
    }
}

impl Workspace {
    /// Whether the agent of this window gives something to choose.
    pub(crate) fn has_agent_options(&self, cx: &App) -> bool {
        let chat = self.agent_chat(cx).and_then(|it| it.read(cx).chat());
        let options = chat.and_then(Chat::options);
        options.is_some_and(|it| it.iter().next().is_some())
    }

    /// Shows the Agents panel, with the list of the first of the options of the chat open.
    pub fn change_agent_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.in_agents_panel(
            |it, window, cx| it.open_option(None, window, cx),
            window,
            cx,
        );
    }

    /// Shows the Agents panel, where it is, with the chat, and does something there.
    pub(crate) fn in_agents_panel(
        &mut self,
        act: fn(&mut AgentsPanel, &mut Window, &mut Context<AgentsPanel>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dock = PanelDock::Secondary;
        self.select_secondary_panel(&AgentsPanel::ID.into(), cx);
        let open = move |it: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            it.in_agents_panel(act, window, cx);
        };
        if self.in_dock_window(dock, window, cx, open) {
            return;
        }
        if let Some(panel) = self.shown_agents_panel(window, cx) {
            let is_out = self.is_dock_out(dock);
            panel.update(cx, |it, cx| {
                // It has the keyboard from then on, also when the list is closed.
                if is_out && !it.focus_handle.contains_focused(window, cx) {
                    window.focus(&it.focus_handle(cx));
                }
                it.leave_subagent(window, cx);
                act(it, window, cx);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_acts_without_asking_is_known_by_its_words() {
        for said in [
            "bypassPermissions",
            "Accepts all permissions",
            "YOLO",
            "y\u{200b}olo",
            "agent-full-access",
            "Skip confirmation prompts and act autonomously",
            "Claude handles permission decisions",
            "Runs commands without asking",
            "Automatically approve tool calls",
            "Automatically accepts edits",
            "Never prompts",
            "Works without prompting",
            "It won\u{2019}t ask",
            "Doesn't ask",
            "No approvals",
        ] {
            assert!(seems_unasked([said]), "{said}");
        }
        for said in [
            "ask",
            "Always ask before making changes",
            "Create a plan before making changes",
            "Requires approval to edit files and access the internet.",
            "Request permission before making any changes",
            "Claude Opus",
            "",
        ] {
            assert!(!seems_unasked([said]), "{said}");
        }
    }

    #[test]
    fn what_the_agent_said_of_an_option_is_one_sentence() {
        let value = |id: &str| OptionValue {
            id: id.into(),
            name: id.to_uppercase(),
            description: None,
            group: None,
        };
        let mut news = OptionNews {
            id: OptionId::Modes,
            name: None,
            from: value("ask"),
            meanwhile: None,
            to: Some(value("plan")),
        };
        let said = |news: &OptionNews| {
            let said = in_words("Fox", news, false).into_iter();
            // What is the agent's is apart.
            let said = said.map(|(it, is_its)| if is_its { format!("<{it}>") } else { it.into() });
            said.collect::<Vec<_>>().join(" ")
        };
        assert_eq!(said(&news), "Fox changed Mode from <ASK> to <PLAN>");
        news.meanwhile = Some(value("code"));
        let expected = "Fox said that Mode was <CODE> and then that it changed it to <PLAN>";
        assert_eq!(said(&news), expected);
        news.to = None;
        (news.id, news.name) = (OptionId::Config("how".into()), Some(" ".into()));
        let expected = "Fox does not give <how> any more. It was <ASK>";
        assert_eq!(said(&news), expected);
    }
}
