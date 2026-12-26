//! What an agent asks permission for, and the answers it gives to choose from, in the Agents
//! panel (decision-131). It is over the box of the prompt and not in the list with the tool call,
//! which says that it waits: there it would move under the pointer as the agent goes on, or be
//! out of view. One is shown at a time, in the order they came.
//!
//! A page that the agent asks to open (`agent_link.rs`) is a question as those are, in the same
//! line and with the same guards. The answer that opens it is the last, away from where the keys
//! start.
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
//! - The answers are in the words of the agent, and what each does, by its kind, in those of
//!   xmide, before them. Those that the agent will remember are apart. Nothing is remembered
//!   here.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Focusable, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, ScrollHandle, SharedString, Stateful, Subscription, Window, WindowId,
    canvas, div, point, prelude::*, px,
};
use xm_actions::{Keymap, display_keystrokes};
use xm_agents::{
    Asked, ElicitationAnswer, ElicitationId, PermissionId, PermissionKind, PermissionOption,
};
use xm_icons::{Icon, icon};
use xm_theme::{OneLine, ThemeColors};

use crate::Workspace;
use crate::agent_chat::{AgentChat, Chat};
use crate::agent_link::{self, Page};
use crate::agent_request::{Part, Quote, Request, is_turned, one_line};
use crate::agents_panel::AgentsPanel;

/// How long what is asked is there before anything answers it.
const NOT_YET: Duration = Duration::from_millis(500);
/// How high what will be done is at most, and the answers; and at least, in a low panel. What
/// does not fit scrolls.
const WHAT_HEIGHT: [Pixels; 2] = [px(260.0), px(44.0)];
const ANSWERS_HEIGHT: [Pixels; 2] = [px(230.0), px(48.0)];
/// A window lower than this has no room beside the answers for what is to be known of a request.
const LOW: Pixels = px(640.0);
/// What is said under each when there is more of it, with a name for the tests.
const WHAT: (&str, &str) = (
    "agent-question-more",
    "There is more of what it will do: scroll down",
);
const ANSWERS: (&str, &str) = ("agent-answers-more", "There are more answers: scroll down");
/// How much of the name of an answer is shown, in letters.
const NAME_LENGTH: usize = 80;

/// What is asked now, as it is drawn.
pub(crate) struct Question {
    /// The chat, what is asked in it, and the revision of what that is about that is shown.
    chat: u64,
    id: AskedId,
    revision: u64,
    request: Request,
    answers_to: AnswersTo,
    rows: Vec<Row>,
    /// Its own among those that were shown: a button pressed on one and released on the next is
    /// of neither.
    number: usize,
    since: Instant,
    /// Whether the button of the mouse went down when it could be answered.
    is_pressed: bool,
    /// The answer that Enter gives, by its row.
    chosen: Option<usize>,
    /// The window it is in, and what tells when that is not in front any more: one that is
    /// covered is not drawn.
    window: (WindowId, Subscription),
    what: ScrollHandle,
    answers: ScrollHandle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AskedId {
    Permission(PermissionId),
    Page(ElicitationId),
}

/// What the answers are to, with what giving one needs.
enum AnswersTo {
    /// The entry of the tool call, and the answers there are.
    Permission(usize, Vec<PermissionOption>),
    /// The answers are those of [`agent_link::ANSWERS`].
    Page(Page),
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

/// Which question `asked` is, and its revision.
fn id_of(asked: Asked<'_>) -> (AskedId, u64) {
    match asked {
        Asked::Permission(it) => (AskedId::Permission(it.id), it.revision),
        // Nothing changes it.
        Asked::Elicitation(it) => (AskedId::Page(it.id), 0),
    }
}

/// Whether what `scroll` has does not fit, and whether some of it is under what is in view.
fn overflow(scroll: &ScrollHandle) -> (bool, bool) {
    let most = scroll.max_offset().height;
    (most > px(1.0), most + scroll.offset().y > px(1.0))
}

impl Question {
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
        let id = window.window_handle().window_id();
        let chat = self.chat.read(cx).chat();
        let Some((chat, asked)) = chat.zip(chat.and_then(Chat::asked_first)) else {
            // The keyboard goes back to where the user writes.
            if self.question.take().is_some() && has_keyboard {
                window.focus(&self.prompt.focus_handle(cx));
            }
            return;
        };
        let (asked_id, revision) = id_of(asked);
        let known = self.question.as_mut();
        let known = known.filter(|it| (it.chat, it.id) == (chat.number, asked_id));
        if let Some(known) = known {
            // What was chosen a while ago is not what Enter is for now.
            if !has_keyboard {
                known.chosen = None;
            }
            if known.window.0 != id {
                known.window = (id, Self::forget_when_behind(window, cx));
            }
            if known.revision == revision {
                return;
            }
        }
        let (request, rows, answers_to) = match asked {
            Asked::Permission(it) => (
                Request::of(chat, it),
                rows(&it.options),
                AnswersTo::Permission(it.entry, it.options.clone()),
            ),
            Asked::Elicitation(it) => {
                let (page, request) = Page::of(&chat.name, it);
                // Without what opens it if it cannot be.
                let count = agent_link::ANSWERS.len() - usize::from(page.address.is_none());
                let rows = (0..count).map(Row::Answer);
                (request, rows.collect(), AnswersTo::Page(page))
            }
        };
        self.questions += 1;
        self.question = Some(Question {
            chat: chat.number,
            id: asked_id,
            revision,
            request,
            rows,
            answers_to,
            number: self.questions,
            since: cx.background_executor().now(),
            is_pressed: false,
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

    /// Whether the question that is drawn can be answered now: it has been there for long enough,
    /// and it is still what the agent asks.
    pub(crate) fn can_answer(&self, cx: &App) -> bool {
        let chat = self.chat.read(cx).chat();
        let asked = chat.and_then(|it| Some((it.number, id_of(it.asked_first()?))));
        self.question.as_ref().is_some_and(|it| {
            let now = cx.background_executor().now();
            now.duration_since(it.since) >= NOT_YET
                && asked == Some((it.chat, (it.id, it.revision)))
        })
    }

    /// Gives the answer at this place to the question with this number: nothing if another is
    /// drawn now.
    pub(crate) fn answer_question(&mut self, number: usize, option: usize, cx: &mut Context<Self>) {
        let question = self.question.as_ref().filter(|it| it.number == number);
        let Some(question) = question.filter(|_| self.can_answer(cx)) else {
            return;
        };
        match (question.id, &question.answers_to) {
            (AskedId::Permission(id), AnswersTo::Permission(entry, _)) => {
                self.messages.measure_entry(*entry);
                self.chat.update(cx, |it, cx| it.answer(id, option, cx));
            }
            (AskedId::Page(id), AnswersTo::Page(page)) => {
                let answer = agent_link::ANSWERS[option].0;
                let is_open = answer == ElicitationAnswer::Accept;
                let address = page.address.clone().filter(|_| is_open);
                if is_open && address.is_none() {
                    return;
                }
                let chat = self.chat.clone();
                let was_asked = chat.update(cx, |it, cx| it.answer_page(id, answer, cx));
                if let Some(address) = address.filter(|_| was_asked) {
                    cx.open_url(&address);
                }
            }
            _ => {}
        }
    }

    fn question_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(question) = &mut self.question else {
            return;
        };
        let is_answer = |at: &usize| matches!(question.rows[*at], Row::Answer(_));
        let mut answers = (0..question.rows.len()).filter(is_answer);
        let (first, last) = (answers.clone().next(), answers.clone().next_back());
        let chosen = question.chosen;
        let scroll = |pages: f32| {
            let (offset, most) = (question.what.offset(), question.what.max_offset().height);
            let y = offset.y - question.what.bounds().size.height * pages;
            question
                .what
                .set_offset(point(offset.x, y.clamp(-most, px(0.0))));
        };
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
            "pagedown" => scroll(0.8),
            "pageup" => scroll(-0.8),
            "escape" => {
                question.chosen = None;
                window.focus(&self.prompt.focus_handle(cx));
            }
            "enter" => {
                let row = chosen
                    .filter(|_| !event.is_held)
                    .map(|it| question.rows[it]);
                let number = question.number;
                if let Some(Row::Answer(option)) = row {
                    self.answer_question(number, option, cx);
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
        let warning =
            |text: SharedString| div().text_color(colors.notification_warning).child(text);
        let waiting = self.chat.read(cx).waiting();
        let title = div()
            .flex_none()
            .flex()
            .gap_2()
            .child(icon(
                Icon::TriangleAlert,
                px(14.0),
                colors.notification_warning,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .one_line(request.asks.clone()),
            )
            .when(waiting > 1, |it| {
                it.child(div().flex_none().child(format!("1 of {waiting}")))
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
        let (is_page, options) = match &question.answers_to {
            AnswersTo::Permission(_, options) => (false, &options[..]),
            AnswersTo::Page(_) => (true, &[][..]),
        };
        let mut options = options.iter();
        let is_turned = request.is_turned || options.any(|it| is_turned(&it.name));
        let (cut, more) = match is_page {
            true => (
                "Not all of what it says is shown",
                "There is more: scroll down",
            ),
            false => ("Not all of what it will do is shown", WHAT.1),
        };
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
            line.one_line(it.clone()).into_any_element()
        });
        // First, and not cut: that much is in view without scrolling in a low window too.
        let end = request.end.iter().map(|it| {
            let line = div()
                .flex_none()
                .debug_selector(|| "agent-question-end".into());
            let line = line.text_color(colors.notification_warning);
            line.child(it.clone()).into_any_element()
        });
        let notes: Vec<_> = end.chain(warnings).chain(notes).collect();
        // Beside the answers, or first of all where they would push those out of view.
        let is_low = window.viewport_size().height < LOW;
        let (first, beside) = match is_low {
            true => (notes, Vec::new()),
            false => (Vec::new(), notes),
        };
        let what = div()
            .id(("agent-question-what", question.number))
            .debug_selector(|| "agent-question-what".into())
            .max_h(WHAT_HEIGHT[0])
            .min_h(WHAT_HEIGHT[1])
            .overflow_y_scroll()
            .track_scroll(&question.what)
            .children(first)
            .children(tool(&request.tool))
            .children(parts)
            .children(request.is_empty().then(|| warning(nothing.into())))
            .children(since);
        let rows = question.rows.iter().enumerate();
        let over = |text: String| {
            let line = div().flex_none().pt_1().text_color(colors.text_muted);
            line.child(text).into_any_element()
        };
        let rows = rows.map(|(at, row)| match row {
            Row::Remembered => over(format!("{name} remembers these, not xmide:")),
            Row::Unknown => over("Of a kind that xmide does not know:".into()),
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
        let has_keyboard = self.question_focus.is_focused(window);
        let keys = match has_keyboard {
            true => "Up and Down choose, Enter answers, Escape goes back".to_owned(),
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
                    false => colors.notification_warning,
                })
                .child(title)
                .child(what)
                .children(self.render_more((WHAT.0, more), &question.what, colors, cx))
                .children(beside)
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
        let look = canvas(
            move |_, _, cx| {
                if overflow(&scroll) != drawn {
                    cx.defer(move |cx| drop(panel.update(cx, |_, cx| cx.notify())));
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
        };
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
                    .children(is_cut),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    // A click that brings the window to the front is only for that.
                    let can_answer = this.can_answer(cx) && !event.first_mouse;
                    if let Some(question) = &mut this.question {
                        question.is_pressed = can_answer;
                    }
                }),
            )
            .on_click(cx.listener(move |this, click: &ClickEvent, _, cx| {
                let is_pressed = this.question.as_ref().is_some_and(|it| it.is_pressed);
                if is_pressed && click.click_count() == 1 {
                    this.answer_question(number, option, cx);
                }
            }))
    }
}

impl AgentChat {
    /// How many answers the agent waits for.
    fn waiting(&self) -> usize {
        self.chat().map_or(0, Chat::waiting)
    }
}

impl Workspace {
    /// How many answers the agent of this window waits for: the count on the tab of the panel.
    pub(crate) fn agent_questions(&self, cx: &App) -> usize {
        let chat = self.agent_chat.as_ref();
        chat.map_or(0, |it| it.read(cx).waiting())
    }

    /// In the status bar while the agent waits for an answer, wherever its panel is: a click
    /// shows it.
    pub(crate) fn render_agent_status(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let chat = self.agent_chat.as_ref()?.read(cx);
        let name = chat.chat().filter(|_| chat.waiting() > 0)?.name.clone();
        let color = xm_theme::colors(cx).frame_text;
        let status = div()
            .id("agent-status")
            .debug_selector(|| "agent-status".into())
            .flex()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| this.show_agents(window, cx)))
            .child(icon(Icon::TriangleAlert, px(13.0), color))
            .child(format!("{name} waits for your answer"));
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
