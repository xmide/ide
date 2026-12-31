//! What an agent asks permission for, and the answers it gives to choose from, in the Agents
//! panel (decision-131). It is over the box of the prompt and not in the list with the tool call,
//! which says that it waits: there it would move under the pointer as the agent goes on, or be
//! out of view. One is shown at a time, in the order they came.
//!
//! A page that the agent asks to open (`agent_link.rs`) is a question as those are, in the same
//! line and with the same guards. The answer that opens it is the last, away from where the keys
//! start. So is a form that it asks to fill in (`agent_form.rs`), which can have the keyboard in
//! its fields too.
//!
//! What xmide itself asks before one of its tools does something (`agent_deed.rs`) is in that line
//! too, with a sign and an edge of its own: no word there is of the agent. A yes to that does nothing
//! before the end of what will be done was in view for a moment, and goes on to it until then.
//!
//! It stands between the agent and the machine of the user:
//! - What will be done is what the agent said of it (`agent_request.rs`), quoted apart from what
//!   xmide says. It is said when some of it is left out, and when there is more to scroll to.
//! - What is drawn and what is answered are one request ([`Permission`]), which has its own copy
//!   of what it is about: another for the same tool call is another question.
//! - Nothing answers it in the first half second, nor does the rest of a double click, a click
//!   that brings the window to the front or a key that is held: those were for something else.
//!   When the agent reports something else of what it asks, that is added under it, it is said
//!   beside the answers, and that time starts again: what was asked stays as it was.
//! - It does not take the keyboard. With it, no answer is chosen until the arrows do; Enter gives
//!   the one that is chosen, and Escape goes back to the prompt and answers nothing. The choice
//!   is forgotten when the keyboard goes, or the window is not in front any more.
//! - When it goes without an answer of the user, the keys that come next were for it: the
//!   keyboard goes to the panel, where none sends or answers something. After an answer it goes
//!   to the next question or to the prompt, which does not take the Enter that is still held.
//! - One of a subagent is as those of the chat, in the order they came. It says whose it is, and
//!   where that one works if it is not in the folder of the chat; its answer is for it alone.
//! - The answers are in the words of the agent, and what each does, by its kind, in those of
//!   xmide, before them. Those that the agent will remember are apart. Nothing is remembered
//!   here.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Focusable, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, ScrollHandle, SharedString, Stateful, Subscription, Window, WindowId,
    canvas, div, point, prelude::*, px,
};
use xm_actions::{Keymap, display_keystrokes};
use xm_agents::{
    Asked, ElicitationAnswer, ElicitationId, PermissionId, PermissionKind, PermissionOption,
    SessionKey, ToolRequestId, Wanted,
};
use xm_editor::{InsertTab, Outdent};
use xm_icons::{Icon, icon};
use xm_theme::{OneLine, ThemeColors};

use crate::Workspace;
use crate::agent_chat::{AgentChat, Chat};
use crate::agent_deed::{self, DeedAnswer};
use crate::agent_form::{self, Filling};
use crate::agent_link::{self, Page};
use crate::agent_request::{Part, Quote, Request, is_turned, one_line};
use crate::agents_panel::AgentsPanel;

/// How long what is asked is there before anything answers it.
const NOT_YET: Duration = Duration::from_millis(500);
/// A key that is held comes again sooner than this, however slow the system is set to repeat it.
const REPEATED: Duration = Duration::from_secs(2);
/// How high what will be done is at most, and the answers; and at least, in a low panel. What
/// does not fit scrolls.
const WHAT_HEIGHT: [Pixels; 2] = [px(260.0), px(44.0)];
/// The same of a form, which is worked in.
const FORM_HEIGHT: [Pixels; 2] = [px(420.0), px(60.0)];
const ANSWERS_HEIGHT: [Pixels; 2] = [px(230.0), px(48.0)];
/// A window lower than this has no room beside the answers for what is to be known of a request.
pub(crate) const LOW: Pixels = px(640.0);
/// What is said under each when there is more of it, with a name for the tests.
const WHAT: (&str, &str) = (
    "agent-question-more",
    "There is more of what it will do: scroll down",
);
/// Said of what xmide asks: until then a yes only goes on to it.
const TO_READ: &str = "Read to its end before a yes: scroll down";
const ANSWERS: (&str, &str) = ("agent-answers-more", "More answers: scroll down");
/// How much of the name of an answer is shown, in letters.
const NAME_LENGTH: usize = 80;

/// What is asked now, as it is drawn.
pub(crate) struct Question {
    /// The chat, what is asked in it, and the revision of what that is about that is shown.
    chat: u64,
    id: AskedId,
    revision: u64,
    request: Request,
    /// The subagent that asks, if it is one, and where it works, if what it asks is done there.
    asker: Option<SessionKey>,
    folder: Option<PathBuf>,
    pub(crate) answers_to: AnswersTo,
    rows: Vec<Row>,
    /// Its own among those that were shown: a button pressed on one and released on the next is
    /// of neither.
    pub(crate) number: usize,
    since: Instant,
    /// When the end of what will be done was in view first.
    read: Option<Instant>,
    /// Whether the button of the mouse went down when it could be answered.
    is_pressed: bool,
    /// Whether the user answered it.
    is_answered: bool,
    /// The answer that Enter gives, by its row.
    pub(crate) chosen: Option<usize>,
    /// The window it is in, and what tells when that is not in front any more: one that is
    /// covered is not drawn.
    window: (WindowId, Subscription),
    pub(crate) what: ScrollHandle,
    answers: ScrollHandle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AskedId {
    Permission(PermissionId),
    Elicitation(ElicitationId),
    Tool(ToolRequestId),
}

/// What the answers are to, with what giving one needs.
pub(crate) enum AnswersTo {
    /// The entry of the tool call, and the answers there are.
    Permission(usize, Vec<PermissionOption>),
    /// The answers are those of [`agent_link::ANSWERS`].
    Page(Page),
    /// And here those of [`agent_form::ANSWERS`].
    Form(Box<Filling>),
    /// Those of [`agent_deed::ANSWERS`], with what is to be known.
    Deed([String; 2]),
}

/// A row of the answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    /// Over those that the agent remembers.
    Remembered,
    /// Over those that nobody knows.
    Unknown,
    /// An answer, by its place.
    Answer(usize),
}

/// The answers as they are shown: those for this time, those that the agent remembers, and those
/// that xmide does not know. In each, in the order of the agent.
fn rows(options: &[PermissionOption]) -> Vec<Row> {
    let of = |kinds: [PermissionKind; 2]| {
        let all = options.iter().enumerate();
        let its = all.filter(move |(_, it)| kinds.contains(&it.kind));
        its.map(|(at, _)| Row::Answer(at)).collect::<Vec<_>>()
    };
    let mut rows = of([PermissionKind::AllowOnce, PermissionKind::RejectOnce]);
    let remembered = of([PermissionKind::AllowAlways, PermissionKind::RejectAlways]);
    if !remembered.is_empty() {
        rows.push(Row::Remembered);
        rows.extend(remembered);
    }
    let unknown = of([PermissionKind::Other; 2]);
    if !unknown.is_empty() {
        rows.push(Row::Unknown);
        rows.extend(unknown);
    }
    rows
}

/// What an answer does, in the words of xmide.
fn meaning(kind: PermissionKind) -> (&'static str, Icon) {
    match kind {
        PermissionKind::AllowOnce => ("Yes, this time", Icon::Check),
        PermissionKind::RejectOnce => ("No, this time", Icon::X),
        PermissionKind::AllowAlways => ("Yes, and do not ask again", Icon::Check),
        PermissionKind::RejectAlways => ("No, and do not ask again", Icon::X),
        PermissionKind::Other => ("It may be a yes, or a no", Icon::TriangleAlert),
    }
}

/// Which question `asked` in `chat` is, and its revision.
fn id_of(chat: &Chat, asked: Asked<'_>) -> (AskedId, u64) {
    match asked {
        Asked::Permission(it) => (AskedId::Permission(it.id), it.revision),
        // Nothing changes it.
        Asked::Elicitation(it) => (AskedId::Elicitation(it.id), 0),
        Asked::Tool(it) => {
            let id = it.request().id;
            (AskedId::Tool(id), chat.deed_revision(id))
        }
    }
}

/// Whether what `scroll` has does not fit, and whether some of it is under what is in view.
pub(crate) fn overflow(scroll: &ScrollHandle) -> (bool, bool) {
    let most = scroll.max_offset().height;
    (most > px(1.0), most + scroll.offset().y > px(1.0))
}

impl Question {
    /// Goes so many pages down in what will be done.
    fn scroll(&self, pages: f32) {
        let (offset, most) = (self.what.offset(), self.what.max_offset().height);
        let y = offset.y - self.what.bounds().size.height * pages;
        let y = y.clamp(-most, px(0.0));
        self.what.set_offset(point(offset.x, y));
    }

    #[cfg(test)]
    pub fn request(&self) -> &Request {
        &self.request
    }

    /// Whether there is more under what is in view of what will be done, and of the answers.
    #[cfg(test)]
    pub fn has_more(&self) -> [bool; 2] {
        [&self.what, &self.answers].map(|it| overflow(it).1)
    }
}

impl AgentsPanel {
    /// Has what the agent asks now, if it does.
    pub(crate) fn follow_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_keyboard = self.question_focus.is_focused(window);
        // Also in a field of a form.
        let is_in_it = self.question_focus.contains_focused(window, cx);
        // In one that goes by itself, or while something is put in a form: the keys that come next
        // are for what is not there any more. They are for nothing then: neither for the prompt,
        // where Enter sends them, nor for the answers of another question.
        let is_loose = self.question.as_ref().is_some_and(|it| !it.is_answered)
            || self.filling().is_some_and(|it| it.is_in_field(window, cx));
        let id = window.window_handle().window_id();
        let chat = self.chat.read(cx).chat();
        let Some((chat, asked)) = chat.zip(chat.and_then(Chat::asked_first)) else {
            if self.question.take().is_some() && is_in_it {
                // Else it goes back to where the user writes.
                window.focus(&match is_loose {
                    true => self.focus_handle.clone(),
                    false => self.prompt.focus_handle(cx),
                });
            }
            return;
        };
        let (number, (asked_id, revision)) = (chat.number, id_of(chat, asked));
        let known = self.question.as_mut();
        let known = known.filter(|it| (it.chat, it.id) == (number, asked_id));
        let is_another = known.is_none();
        let asker = chat.asker(asked);
        let is_done = matches!(asked, Asked::Permission(_));
        let folder = asker.map(|(_, it)| it.folder()).filter(|_| is_done);
        if let Some(known) = known {
            // What was chosen a while ago is not what Enter is for now.
            if !has_keyboard {
                known.chosen = None;
                if let AnswersTo::Form(filling) = &mut known.answers_to {
                    filling.leave_list();
                }
            }
            if known.window.0 != id {
                known.window = (id, Self::forget_when_behind(window, cx));
            }
            if known.revision == revision && known.folder.as_deref() == folder {
                return;
            }
        }
        let (asker, folder) = (asker.map(|it| it.0), folder.map(Path::to_owned));
        let (request, rows, answers_to) = match asked {
            Asked::Permission(it) => (
                Request::of(chat, it, folder.as_deref()),
                rows(&it.options),
                AnswersTo::Permission(it.entry, it.options.clone()),
            ),
            Asked::Elicitation(it) => {
                let name = chat.name.clone();
                let (request, is_open, answers_to) = match &it.wanted {
                    Wanted::Page { url, .. } => {
                        let (page, request) = Page::of(&name, &it.message, url);
                        (request, page.address.is_some(), AnswersTo::Page(page))
                    }
                    Wanted::Form(form) => {
                        let (message, form) = (it.message.clone(), form.clone());
                        let (filling, request) = Filling::of(name, &message, form, window, cx);
                        let is_open = filling.is_open();
                        (request, is_open, AnswersTo::Form(Box::new(filling)))
                    }
                };
                // Without what opens or sends it if it cannot be.
                let count = agent_link::ANSWERS.len() - usize::from(!is_open);
                let rows = (0..count).map(Row::Answer);
                (request, rows.collect(), answers_to)
            }
            Asked::Tool(it) => {
                let Some(request) = chat.deed_in_words(it.request().id) else {
                    return;
                };
                let rows = (0..agent_deed::ANSWERS.len()).map(Row::Answer);
                let facts = agent_deed::facts(&chat.name);
                (request, rows.collect(), AnswersTo::Deed(facts))
            }
        };
        self.questions += 1;
        // What was read is, also when something else is said beside it now.
        let known = self.question.as_ref().filter(|_| !is_another);
        let known = known.filter(|it| it.request.parts == request.parts);
        let read = known.and_then(|it| it.read);
        // It is not where the one before was. More that is said of the same one leaves it there.
        if is_in_it && is_another {
            window.focus(match is_loose {
                true => &self.focus_handle,
                false => &self.question_focus,
            });
        }
        self.question = Some(Question {
            chat: number,
            id: asked_id,
            revision,
            request,
            asker,
            folder,
            rows,
            answers_to,
            number: self.questions,
            since: cx.background_executor().now(),
            read,
            is_pressed: false,
            is_answered: false,
            chosen: None,
            window: (id, Self::forget_when_behind(window, cx)),
            what: ScrollHandle::new(),
            answers: ScrollHandle::new(),
        });
    }

    /// Forgets the answer that is chosen when `window` is not in front any more.
    fn forget_when_behind(window: &mut Window, cx: &Context<Self>) -> Subscription {
        cx.observe_window_activation(window, |this, window, cx| {
            if let Some(question) = this.question.as_mut()
                && !window.is_window_active()
            {
                question.chosen = None;
                cx.notify();
            }
        })
    }

    /// What is asked was out of view until now: nothing that comes in the next half second is for
    /// it.
    pub(crate) fn ask_anew(&mut self, cx: &App) {
        if let Some(question) = &mut self.question {
            question.since = cx.background_executor().now();
            (question.is_pressed, question.chosen) = (false, None);
        }
    }

    /// Whether the question that is drawn can be answered now: it has been there for long enough,
    /// and it is still what the agent asks.
    pub(crate) fn can_answer(&self, cx: &App) -> bool {
        let chat = self.chat.read(cx).chat();
        let asked = chat.and_then(|it| Some((it.number, id_of(it, it.asked_first()?))));
        self.question.as_ref().is_some_and(|it| {
            let now = cx.background_executor().now();
            now.duration_since(it.since) >= NOT_YET
                && asked == Some((it.chat, (it.id, it.revision)))
        })
    }

    /// Gives the answer at this place to the question with this number: nothing if another is
    /// drawn now.
    pub(crate) fn answer_question(&mut self, number: usize, option: usize, cx: &mut Context<Self>) {
        let can_answer = self.can_answer(cx);
        let question = self.question.as_mut().filter(|it| it.number == number);
        let Some(question) = question.filter(|_| can_answer) else {
            return;
        };
        match (question.id, &mut question.answers_to) {
            (AskedId::Permission(id), AnswersTo::Permission(entry, _)) => {
                self.messages.measure_entry(*entry);
                self.chat.update(cx, |it, cx| it.answer(id, option, cx));
                question.is_answered = true;
            }
            (AskedId::Elicitation(id), AnswersTo::Page(page)) => {
                let answer = agent_link::ANSWERS[option].0;
                let is_open = answer == ElicitationAnswer::Accept;
                let address = page.address.clone().filter(|_| is_open);
                if is_open && address.is_none() {
                    return;
                }
                let chat = self.chat.clone();
                let was_asked = chat.update(cx, |it, cx| it.answer_elicitation(id, answer, cx));
                question.is_answered = was_asked;
                if let Some(address) = address.filter(|_| was_asked) {
                    cx.open_url(&address);
                }
            }
            (AskedId::Elicitation(id), AnswersTo::Form(filling)) => {
                let answer = agent_form::ANSWERS[option].0;
                if answer != ElicitationAnswer::Accept {
                    self.chat
                        .update(cx, |it, cx| it.answer_elicitation(id, answer, cx));
                    question.is_answered = true;
                } else if let Some(filled) = filling.fill(cx) {
                    self.chat.update(cx, |it, cx| it.send_form(id, filled, cx));
                    question.is_answered = true;
                }
                cx.notify();
            }
            (AskedId::Tool(id), AnswersTo::Deed(_)) => {
                let answer = agent_deed::ANSWERS[option].0;
                let now = cx.background_executor().now();
                let read = question.read.map(|it| now.duration_since(it));
                if answer != DeedAnswer::No && read.is_none_or(|it| it < NOT_YET) {
                    question.scroll(0.8);
                    return cx.notify();
                }
                self.chat
                    .update(cx, |it, cx| it.answer_deed(id, answer, cx));
                question.is_answered = true;
            }
            _ => {}
        }
    }

    /// Whether the Enter that comes now, to the prompt, was pressed on a question and is held
    /// since: GPUI does not say that of a key that is an action. The panel hears when it is up,
    /// unless it was let go elsewhere, as in the browser that an answer opened.
    pub(crate) fn is_enter_held(&mut self, cx: &App) -> bool {
        let now = cx.background_executor().now();
        let last = self.enter_down.take();
        let is_held = last.is_some_and(|it| now.duration_since(it) < REPEATED);
        self.enter_down = is_held.then_some(now);
        is_held
    }

    fn question_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.form_key(event, window, cx) {
            cx.stop_propagation();
            return cx.notify();
        }
        let Some(question) = &mut self.question else {
            return;
        };
        let is_answer = |at: &usize| matches!(question.rows[*at], Row::Answer(_));
        let mut answers = (0..question.rows.len()).filter(is_answer);
        let (first, last) = (answers.clone().next(), answers.clone().next_back());
        let chosen = question.chosen;
        match event.keystroke.key.as_str() {
            "down" => {
                let next = answers.find(|it| chosen.is_none_or(|chosen| *it > chosen));
                question.chosen = next.or(last);
            }
            "up" => {
                // Without one, the first: the last is often one that the agent remembers.
                let before = answers.rfind(|it| chosen.is_some_and(|chosen| *it < chosen));
                question.chosen = before.or(first);
            }
            "pagedown" => question.scroll(0.8),
            "pageup" => question.scroll(-0.8),
            "escape" => {
                question.chosen = None;
                window.focus(&self.prompt.focus_handle(cx));
            }
            "enter" => {
                self.enter_down = Some(cx.background_executor().now());
                let row = chosen
                    .filter(|_| !event.is_held)
                    .map(|it| question.rows[it]);
                let number = question.number;
                if let Some(Row::Answer(option)) = row {
                    self.answer_question(number, option, cx);
                    self.go_to_wrong(window, cx);
                }
            }
            _ => return,
        }
        if let Some(question) = &self.question
            && let Some(chosen) = question.chosen.filter(|it| Some(*it) != chosen)
        {
            question.answers.scroll_to_item(chosen);
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// What is asked and its answers, if the agent asks something.
    pub(crate) fn render_question(
        &self,
        name: &SharedString,
        colors: &ThemeColors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let question = self.question.as_ref()?;
        let request = &question.request;
        let is_of_xmide = matches!(question.answers_to, AnswersTo::Deed(_));
        let warning =
            |text: SharedString| div().text_color(colors.notification_warning).child(text);
        let waiting = self.chat.read(cx).waiting();
        // In a low window the answers need the room.
        let is_low = window.viewport_size().height < LOW;
        let facts = match &question.answers_to {
            AnswersTo::Deed(facts) => Some(facts),
            _ => None,
        };
        let asks = div().flex_1().min_w_0().font_weight(FontWeight::SEMIBOLD);
        let title = div()
            .flex_none()
            .flex()
            .gap_2()
            .child(match facts {
                // An agent can be called so too, but none of its questions has this.
                Some(_) => div()
                    .debug_selector(|| "agent-question-of-xmide".into())
                    .flex_none()
                    .px_1()
                    .rounded(xm_theme::CONTROL_RADIUS)
                    .bg(colors.button_background)
                    .text_color(colors.button_foreground)
                    .child("xmide asks")
                    .into_any_element(),
                None => {
                    let color = colors.notification_warning;
                    icon(Icon::TriangleAlert, px(14.0), color).into_any_element()
                }
            })
            .child(match is_low {
                true => asks.one_line(request.asks.clone()),
                false => asks.child(request.asks.clone()),
            })
            .when(waiting > 1, |it| {
                it.child(div().flex_none().child(format!("1 of {waiting}")))
            });
        let asker = question.asker.zip(self.chat.read(cx).chat());
        let asker = asker.map(|(key, chat)| {
            let heading = chat.asked_by(key);
            self.render_link("agent-question-asker".into(), heading, !is_low, cx)
                .flex_none()
        });
        let parts = request.parts.iter().map(|it| self.render_part(it, colors));
        let nothing = "It did not say what it will do.";
        let tool = |tool: &Option<SharedString>| {
            tool.clone().map(|tool| {
                let its = div().flex_1().min_w_0();
                let its = its.font_family(self.code_font.clone()).one_line(tool);
                let line = div().mb_1().flex().gap_1().text_color(colors.text_muted);
                line.child("With the tool").child(its)
            })
        };
        let since = request.since.as_ref().map(|since| {
            let its = since.parts.iter().map(|it| self.render_part(it, colors));
            div()
                .debug_selector(|| "agent-question-since".into())
                .pt_2()
                .border_t_1()
                .border_color(colors.notification_warning)
                .child(warning("It has said since:".into()))
                .children(since.asks.clone())
                .children(tool(&since.tool))
                .children(its)
        });
        // Letters from right to left are drawn as they are read, which is how a system draws them.
        let options = match &question.answers_to {
            AnswersTo::Permission(_, options) => &options[..],
            _ => &[],
        };
        let is_tool = !options.is_empty() || facts.is_some();
        let mut options = options.iter();
        let is_turned = request.is_turned || options.any(|it| is_turned(&it.name));
        let (cut, more) = match is_tool {
            false => (
                "Not all of what it says is shown",
                "There is more: scroll down",
            ),
            true if is_of_xmide => ("", TO_READ),
            true => ("Not all of what it will do is shown", WHAT.1),
        };
        let filling = self.filling();
        let notes = [
            (
                request.since.is_some(),
                "agent-question-has-since",
                "It has said more since: see the end",
            ),
            (request.is_cut, "agent-question-cut", cut),
            (
                is_turned,
                "agent-question-turned",
                "Letters from right to left: mind the order",
            ),
            (
                filling.is_some_and(Filling::is_wrong),
                "agent-question-wrong",
                "Not sent: an answer is not right yet",
            ),
        ];
        // One line for each, however narrow the panel is.
        let notes = notes.into_iter().filter(|it| it.0).map(|(_, name, text)| {
            let line = div().flex_none().debug_selector(|| name.into());
            let line = line.text_color(colors.notification_warning);
            line.one_line(text).into_any_element()
        });
        let warnings = request.warnings.iter().enumerate();
        let warnings = warnings.map(|(at, it)| {
            let line = div()
                .flex_none()
                .debug_selector(|| format!("agent-question-warning-{at}"));
            let line = line.text_color(colors.notification_warning);
            // Whole: it is why something cannot be answered.
            line.child(it.clone()).into_any_element()
        });
        // First, and not cut: that much is in view without scrolling in a low window too.
        let end = request.end.iter().map(|it| {
            let line = div()
                .flex_none()
                .debug_selector(|| "agent-question-end".into());
            let line = line.text_color(colors.notification_warning);
            line.child(it.clone()).into_any_element()
        });
        let facts = facts.map(|facts| {
            let facts = facts.iter().map(|it| div().flex_none().child(it.clone()));
            let facts = facts.collect::<Vec<_>>();
            let mut all = div()
                .id(("agent-question-facts", question.number))
                .debug_selector(|| "agent-question-facts".into())
                .min_h(px(18.0))
                .overflow_y_scroll()
                .text_color(colors.text_muted);
            // After what will be done, and before the answers.
            all.style().flex_shrink = Some(100.0);
            all.flex().flex_col().gap_1().children(facts)
        });
        let notes = end.chain(warnings).chain(notes);
        // Beside the answers, or where they would push those out of view first of all, and what is
        // so of each last.
        let (first, last, beside, facts) = match is_low {
            true => (notes.collect(), facts, Vec::new(), None),
            false => (Vec::new(), None, notes.collect(), facts),
        };
        // What is over the fields in what scrolls.
        let over = first.len() + request.parts.len() + usize::from(request.tool.is_some());
        let fields = self.render_form(question, over, colors, window, cx);
        let [most, least] = match filling.is_some_and(Filling::is_open) {
            true => FORM_HEIGHT,
            // It is read to its end, so as much as there is room for.
            false if is_of_xmide => [FORM_HEIGHT[0], WHAT_HEIGHT[1]],
            false => WHAT_HEIGHT,
        };
        let mut what = div()
            .id(("agent-question-what", question.number))
            .debug_selector(|| "agent-question-what".into())
            .max_h(most)
            .min_h(least)
            .overflow_y_scroll()
            .track_scroll(&question.what)
            .children(first)
            .children(tool(&request.tool))
            .children(parts)
            .children(request.is_empty().then(|| warning(nothing.into())))
            .children(fields)
            .children(since)
            .children(last);
        if filling.is_some() && !is_low || is_of_xmide {
            // The answers to xmide are all in view.
            // What is to be known before a form is sent is at the end of the answers: its fields
            // get lower first, and the answers only where a long prompt leaves no more room.
            what.style().flex_shrink = Some(10_000.0);
        }
        let rows = question.rows.iter().enumerate();
        let over = |text: String| {
            let line = div().flex_none().pt_1().text_color(colors.text_muted);
            line.child(text)
        };
        let rows = rows.map(|(at, row)| match row {
            Row::Remembered if question.asker.is_some() => over(format!(
                "{name} remembers these, not xmide, and may do so for more than this subagent:"
            ))
            .debug_selector(|| "agent-question-for-whom".into())
            .into_any_element(),
            Row::Remembered => {
                over(format!("{name} remembers these, not xmide:")).into_any_element()
            }
            Row::Unknown => over("Of a kind that xmide does not know:".into()).into_any_element(),
            Row::Answer(option) => self
                .render_answer(question, at, *option, colors, cx)
                .into_any_element(),
        });
        let answers = div()
            .id(("agent-question-answers", question.number))
            .debug_selector(|| "agent-question-answers".into())
            .max_h(ANSWERS_HEIGHT[0])
            .min_h(ANSWERS_HEIGHT[1])
            .overflow_y_scroll()
            .track_scroll(&question.answers)
            .flex()
            .flex_col()
            .gap_1()
            .children(rows);
        let has_keyboard = self.question_focus.contains_focused(window, cx);
        let keys = match has_keyboard {
            true => {
                let of_form = self.keys_of_form(window, cx);
                let keys = of_form.unwrap_or("Up and Down choose, Enter answers, Escape goes back");
                keys.to_owned()
            }
            false => {
                let keymap = cx.try_global::<Keymap>();
                let keys = keymap.and_then(|it| it.keystrokes_for("workspace.show_agents"));
                let keys = keys.map(|it| format!(" ({})", display_keystrokes(it)));
                format!(
                    "Show Agents{} to answer with the keyboard",
                    keys.unwrap_or_default()
                )
            }
        };
        Some(
            div()
                .debug_selector(|| "agent-question".into())
                .track_focus(&self.question_focus)
                .on_key_down(cx.listener(Self::question_key))
                // The box of a text would take them.
                .capture_action(cx.listener(|this, _: &InsertTab, window, cx| {
                    this.tab_in_form(false, window, cx);
                }))
                .capture_action(cx.listener(|this, _: &Outdent, window, cx| {
                    this.tab_in_form(true, window, cx);
                }))
                // The keyboard stays where the user writes.
                .on_any_mouse_down(|_, window, _| window.prevent_default())
                .min_h_0()
                .overflow_hidden()
                .mx_3()
                .mt_2()
                .p_2()
                .flex()
                .flex_col()
                .gap_2()
                .rounded(xm_theme::CONTROL_RADIUS)
                .border_1()
                .border_color(match has_keyboard {
                    true => colors.accent,
                    false if is_of_xmide => colors.notification_info,
                    false => colors.notification_warning,
                })
                .child(title)
                .children(asker)
                .child(what)
                .children(self.render_more((WHAT.0, more), &question.what, colors, cx))
                .children(beside)
                .children(facts)
                .child(answers)
                .children(self.render_more(ANSWERS, &question.answers, colors, cx))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(11.0))
                        .text_color(colors.text_muted)
                        .one_line(keys),
                ),
        )
    }

    /// Under something that scrolls and does not fit: whether there is more under it. It is there
    /// also when there is not, so that nothing moves; and looks at the size that was just drawn.
    fn render_more(
        &self,
        (name, more): (&'static str, &'static str),
        scroll: &ScrollHandle,
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let drawn = overflow(scroll);
        let (panel, scroll) = (cx.weak_entity(), scroll.clone());
        let unread = self.question.as_ref().filter(|it| it.read.is_none());
        let unread = unread.filter(|_| name == WHAT.0).map(|it| it.number);
        let look = canvas(
            move |_, _, cx| {
                let now = overflow(&scroll);
                let read = unread.filter(|_| !now.1);
                if now != drawn || read.is_some() {
                    let look = move |this: &mut Self, cx: &mut Context<Self>| {
                        let question = this.question.as_mut();
                        if let Some(question) = question.filter(|it| Some(it.number) == read) {
                            question.read = Some(cx.background_executor().now());
                        }
                        cx.notify();
                    };
                    cx.defer(move |cx| drop(panel.update(cx, look)));
                }
            },
            |_, (), _, _| {},
        );
        // Out of the flow: it takes no gap.
        let mut all = vec![look.absolute().into_any_element()];
        let (is_over, is_under) = drawn;
        if is_over {
            let (text, color) = match is_under {
                true => (more, colors.notification_warning),
                false => ("This is its end", colors.text_muted),
            };
            let more = div()
                .debug_selector(|| format!("{name}-{is_under}"))
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .text_color(color)
                .when(is_under, |it| {
                    it.child(icon(Icon::ChevronDown, px(12.0), color))
                })
                .child(text);
            all.push(more.into_any_element());
        }
        all
    }

    /// What the agent said, quoted under what it is.
    fn render_part(&self, part: &Part, colors: &ThemeColors) -> Div {
        // Only what the agent said is in the font of code.
        let its = |text: &SharedString| {
            let its = div().font_family(self.code_font.clone());
            its.child(text.clone())
        };
        let quote = |quote: &Quote| {
            let name = (!quote.name.is_empty()).then(|| its(&quote.name));
            let text = (!quote.text.is_empty()).then(|| its(&quote.text));
            let rest = quote.rest.as_ref().map(|(said, end)| {
                let said = div().child(said.clone());
                let said = said.text_color(colors.notification_warning);
                div().child(said).child(its(end))
            });
            div()
                .children(name.map(|it| it.text_color(colors.text_muted)))
                .children(text)
                .children(rest)
        };
        let quotes = div()
            .mt_1()
            .mb_2()
            .p_2()
            .flex()
            .flex_col()
            .gap_1()
            .rounded(xm_theme::CONTROL_RADIUS)
            .bg(colors.input_background)
            .children(part.quotes.iter().map(quote));
        div().child(part.label).child(quotes)
    }

    fn render_answer(
        &self,
        question: &Question,
        row: usize,
        option: usize,
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (name, kind, (does, sign)) = match &question.answers_to {
            AnswersTo::Permission(_, options) => {
                let PermissionOption { name, kind, .. } = &options[option];
                (&**name, Some(*kind), meaning(*kind))
            }
            AnswersTo::Page(page) => {
                let (answer, does, sign) = agent_link::ANSWERS[option];
                let is_open = answer == ElicitationAnswer::Accept;
                (if is_open { &page.host } else { "" }, None, (does, sign))
            }
            AnswersTo::Form(filling) => {
                let (answer, does, sign) = agent_form::ANSWERS[option];
                let is_sent = answer == ElicitationAnswer::Accept;
                let name = if is_sent { &filling.agent } else { "" };
                (name, None, (does, sign))
            }
            AnswersTo::Deed(_) => {
                let (_, does, sign) = agent_deed::ANSWERS[option];
                ("", None, (does, sign))
            }
        };
        let is_accept = option == agent_form::ANSWERS.len() - 1;
        let secret = self.filling().filter(|_| is_accept);
        let secret = secret.and_then(Filling::says_of_secrets);
        let secret = secret.map(|(says, is_warning)| {
            let line = match is_warning {
                true => div()
                    .text_color(colors.notification_warning)
                    .debug_selector(|| "agent-answer-secret".into()),
                false => div()
                    .text_color(colors.text_muted)
                    .debug_selector(|| "agent-answer-no-secret".into()),
            };
            line.child(says)
        });
        let color = match kind {
            Some(PermissionKind::Other) => colors.notification_warning,
            _ => colors.text_muted,
        };
        let is_remembered = matches!(
            kind,
            Some(PermissionKind::AllowAlways | PermissionKind::RejectAlways)
        );
        // The name of a server is whole: its end says whose it is.
        let (name, is_cut) = match kind {
            Some(_) => one_line(name, NAME_LENGTH),
            None => (name.to_owned(), false),
        };
        let is_cut = is_cut.then(|| {
            let line = div().text_color(colors.notification_warning);
            let line = line.debug_selector(|| format!("agent-answer-cut-{option}"));
            line.child("Its name is longer than this")
        });
        let is_too_soon = matches!(question.answers_to, AnswersTo::Deed(_))
            && agent_deed::ANSWERS[option].0 != DeedAnswer::No
            && question.read.is_none();
        let number = question.number;
        let hovered = colors.list_selection_background;
        div()
            .id(("agent-answer", number * 1000 + option))
            .debug_selector(|| format!("agent-answer-{option}"))
            .flex_none()
            .px_2()
            .py_1()
            .flex()
            .gap_2()
            .rounded(xm_theme::CONTROL_RADIUS)
            .border_1()
            .border_color(match question.chosen == Some(row) {
                true => colors.accent,
                false => colors.surface_border,
            })
            .when(question.chosen == Some(row), |it| it.bg(hovered))
            .when(is_too_soon, |it| it.opacity(0.5))
            .cursor_pointer()
            .hover(move |it| it.bg(hovered))
            .child(
                div()
                    .flex_none()
                    .pt(px(2.0))
                    .child(icon(sign, px(13.0), color))
                    // For good, and not once.
                    .when(is_remembered, |it| it.child(icon(sign, px(13.0), color))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .debug_selector(|| format!("agent-answer-does-{option}"))
                            .text_color(color)
                            .child(does),
                    )
                    .when(!name.is_empty() || kind.is_some(), |it| {
                        let its = div().debug_selector(|| format!("agent-answer-name-{name}"));
                        it.child(its.font_family(self.code_font.clone()).child(name))
                    })
                    .children(is_cut)
                    .children(secret),
            )
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press_question))
            .on_click(cx.listener(move |this, click, window, cx| {
                if this.is_click(number, click) {
                    this.answer_question(number, option, cx);
                    this.go_to_wrong(window, cx);
                }
            }))
    }

    /// The button goes down on something of the question.
    pub(crate) fn press_question(
        &mut self,
        event: &MouseDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A click that brings the window to the front is only for that.
        let can_answer = self.can_answer(cx) && !event.first_mouse;
        if let Some(question) = &mut self.question {
            question.is_pressed = can_answer;
        }
    }

    /// Whether a click is for the question with this number, and not for what was there before.
    pub(crate) fn is_click(&self, number: usize, click: &ClickEvent) -> bool {
        let question = self.question.as_ref().filter(|it| it.number == number);
        question.is_some_and(|it| it.is_pressed) && click.click_count() == 1
    }
}

impl AgentChat {
    /// How many answers the agent waits for.
    fn waiting(&self) -> usize {
        self.chat().map_or(0, Chat::waiting)
    }

    /// The same, with that of what waits for the agent.
    pub(crate) fn needs_user(&self) -> usize {
        self.waiting() + usize::from(self.is_message_asked)
    }
}

impl Workspace {
    /// How many answers the agents of this window, and what waits for them, need: the count on the
    /// tab of the panel.
    pub(crate) fn agent_questions(&self, cx: &App) -> usize {
        let chats = self.agent_chats.as_ref();
        chats.map_or(0, |it| it.read(cx).needs_user())
    }

    /// Who waits for an answer of the user, if somebody does.
    pub(crate) fn who_asks(&self, cx: &App) -> Option<String> {
        self.agent_chats.as_ref()?.read(cx).who_asks()
    }

    /// In the status bar while an agent, or what waited for one, waits for an answer, wherever
    /// its panel is and whichever chat is shown: a click shows it, the next one if several do.
    pub(crate) fn render_agent_status(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let says = self.who_asks(cx)?;
        let color = xm_theme::colors(cx).frame_text;
        let status = div()
            .id("agent-status")
            .debug_selector(|| "agent-status".into())
            .flex()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                // Also when a subagent is read there.
                let show = |it: &mut AgentsPanel, window: &mut Window, cx: &mut Context<_>| {
                    window.focus(&it.focus_handle(cx));
                };
                this.turn_to_asking_chat(this.is_agent_chat_seen(cx), window, cx);
                this.in_agents_panel(show, window, cx);
            }))
            .child(icon(Icon::TriangleAlert, px(13.0), color))
            .child(says);
        Some(status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answers_the_agent_remembers_and_the_unknown_ones_are_apart() {
        let option = |kind| PermissionOption {
            id: String::new(),
            name: String::new(),
            kind,
        };
        let kinds = [
            PermissionKind::Other,
            PermissionKind::AllowAlways,
            PermissionKind::RejectOnce,
            PermissionKind::RejectAlways,
            PermissionKind::AllowOnce,
        ];
        let expected = [
            Row::Answer(2),
            Row::Answer(4),
            Row::Remembered,
            Row::Answer(1),
            Row::Answer(3),
            Row::Unknown,
            Row::Answer(0),
        ];
        assert_eq!(rows(&kinds.map(option)), expected);
        let no = [option(PermissionKind::RejectOnce)];
        assert_eq!(rows(&no), [Row::Answer(0)]);
    }
}
