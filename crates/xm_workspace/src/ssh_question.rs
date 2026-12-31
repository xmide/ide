//! What ssh asks while it connects to another machine, asked in the window that connects:
//! a password, the passphrase of a key, a code; or whether to trust a machine it does not
//! know (decision-54, `xm_ssh::Asker`). And what a process of a plugin asks, as git does
//! (decision-107); and whether agents may work in a folder (`agent_trust.rs`).
//!
//! After an answer the same process often asks again, as for the password after the name, and who
//! knows that types it at once. So the question stays for a while in which it takes nothing, and
//! says so ([`SshQuestion::waits`]): what is typed ahead reaches no text, prompt or terminal, and
//! is not kept for a question that the user has not seen.
//!
//! What is typed is shown as dots. It is in a text of this view only, not in an editor
//! with an undo history, and leaves the view when it is given to ssh: nothing keeps it.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use gpui::{
    App, ClickEvent, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, MouseButton,
    ScrollHandle, SharedString, Subscription, Window, canvas, div, prelude::*, px,
};
use xm_icons::{Icon, icon};
use xm_ssh::{Question, QuestionKind};
use xm_theme::OneLine;

use crate::Workspace;
use crate::agent_question::overflow;
use crate::folder_window::workspaces;
use crate::nowhere::{ANOTHER, Keys, WERE_WRITING, nobodys, writes};
use crate::said::{LineLook, Said};
use crate::shown_folder::ShownFolder;

/// How wide the question is.
const WIDTH: f32 = 460.0;
/// How high its words are at most: a program may say as much as it likes.
const WORDS_HEIGHT: f32 = 240.0;
/// Those of xmide are as long as they need to be, and are seen whole where there is room: they can
/// quote what is to be read before a yes, as what a command installs besides.
const OWN_WORDS_HEIGHT: f32 = 440.0;
/// How far from the top of the window it is, where there is room.
const FROM_TOP: f32 = 120.0;
/// And from its edges, where there is not.
const MARGIN: f32 = 4.0;
/// How long a question is there before a click says yes: whoever clicks sooner was clicking on
/// something else, as the button of the question before.
const NOT_YET: Duration = Duration::from_millis(500);

/// How long more may be asked after a name or a yes, which are seldom the last: a server may be
/// slow. It ends sooner with the process.
const AFTER_NAME: Duration = Duration::from_secs(10);
/// And after a secret, which mostly is. It is counted from the last key, so that nobody is let go
/// in the middle of what they type ahead.
const AFTER_SECRET: Duration = Duration::from_secs(2);
/// But no longer than this after a secret, however they type: they went on with their work, and
/// who asked may run on for long, as a push does.
const AT_MOST: Duration = Duration::from_secs(5);
/// Nor than this once who asked ended: nothing more can be asked, and only the rest of a word
/// that was typed ahead is kept from the text.
const AFTER_END: Duration = Duration::from_secs(2);
/// How often it is seen whether that is over.
const LOOK_EVERY: Duration = Duration::from_millis(250);
/// Said meanwhile. True as well when who asked has ended.
const WAITS: &str = "What you type goes nowhere for a moment, as it may be meant for another \
                     question. Press Escape or click where you want to write.";

/// How many were shown so far.
static SHOWN: AtomicUsize = AtomicUsize::new(0);
/// The number of the next connection.
static CONNECTIONS: AtomicUsize = AtomicUsize::new(1);

/// Something that a process of a plugin asks the user (decision-107).
#[derive(Clone, Debug)]
pub struct ProcessQuestion {
    /// To take it away with.
    pub id: u64,
    /// The same for all that one process asks, and for no other.
    pub process: u64,
    /// Who asks.
    pub title: SharedString,
    /// In the words of the process.
    pub text: SharedString,
    pub kind: QuestionKind,
}

/// Who asks. A connection is made meanwhile, so it asks at once; the others wait for what is
/// asked already.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AskedBy {
    /// With its number, or 0 for what is asked before there is one.
    Connection(usize),
    /// A process of a plugin, with the id of its question.
    Process {
        id: u64,
        process: u64,
    },
    Xmide,
}

impl AskedBy {
    /// Whether who asked this asks that too.
    fn asks_too(self, other: Self) -> bool {
        match (self, other) {
            (Self::Process { process, .. }, Self::Process { process: its, .. }) => process == its,
            (Self::Connection(one), Self::Connection(two)) => one == two || one == 0 || two == 0,
            _ => self == other,
        }
    }
}

/// What a question says.
pub(crate) struct Words {
    pub title: SharedString,
    /// The folder it is about, or what somebody else says of it, drawn apart: those words are not
    /// xmide's to choose.
    pub folder: Option<ShownFolder>,
    /// What a yes does cannot be undone, so that it is not drawn as the answer that is expected.
    pub is_for_good: bool,
    pub text: Said,
}

pub(crate) struct Asked {
    words: Words,
    kind: QuestionKind,
    /// What the buttons that answer `no` and `yes` say.
    no_or_yes: [&'static str; 2],
    /// Where the answer goes. Dropped without one, there is none.
    answer: Sender<Option<String>>,
    by: AskedBy,
    /// Hears that the window closes.
    _closed: Option<Subscription>,
}

impl Asked {
    /// How long whoever asked may ask more after `answer`.
    fn more_after(&self, answer: Option<&str>) -> Option<Duration> {
        let is_no = self.kind == QuestionKind::YesOrNo && answer == Some("no");
        match self.kind {
            _ if answer.is_none() || is_no || self.by == AskedBy::Xmide => None,
            QuestionKind::Secret => Some(AFTER_SECRET),
            _ => Some(AFTER_NAME),
        }
    }
}

/// A question while it is shown.
pub(crate) struct SshQuestion {
    asked: Asked,
    /// Which it is of all that were shown: a button pressed on one and released on the next is
    /// of neither.
    number: usize,
    /// Since when it is shown; or the last key, while it waits.
    since: Instant,
    /// It was answered, and is there for so long as more may be asked.
    waits: Option<Duration>,
    /// When that is over also if they type on.
    until: Option<Instant>,
    /// What was typed so far.
    typed: String,
    /// Where its words are scrolled to.
    scroll: ScrollHandle,
    /// Whose is what is typed: the user may be typing still in the question before this one, or
    /// in a text.
    pub(crate) keys: Keys,
    pub(crate) focus_handle: FocusHandle,
    /// What had the keyboard, to give it back.
    pub(crate) before: Option<FocusHandle>,
}

impl SshQuestion {
    pub(crate) fn waits(&self) -> bool {
        self.waits.is_some()
    }
}

/// Beside the buttons, whether there are more words under those in view: nothing else says it where a line
/// ends just there. It is of the size that was drawn last, which is looked at again.
fn render_more(scroll: &ScrollHandle, cx: &Context<Workspace>) -> Div {
    let (_, drawn) = overflow(scroll);
    let (workspace, scroll) = (cx.weak_entity(), scroll.clone());
    let look = canvas(
        move |_, _, cx| {
            if overflow(&scroll).1 != drawn {
                cx.defer(move |cx| drop(workspace.update(cx, |_, cx| cx.notify())));
            }
        },
        |_, (), _, _| {},
    );
    let color = xm_theme::colors(cx).notification_warning;
    let more = drawn.then(|| {
        div()
            .debug_selector(|| "ssh-question-more".into())
            .flex()
            .items_center()
            .gap_1()
            .text_xs()
            .text_color(color)
            .child(icon(Icon::ChevronDown, px(12.0), color))
            .child("Scroll to read the rest")
    });
    div().flex_1().child(look.absolute()).children(more)
}

/// Whether the answer is typed.
fn is_typed(kind: QuestionKind) -> bool {
    matches!(kind, QuestionKind::Secret | QuestionKind::Text)
}

/// Asks what a process of a plugin wants to know, over the window in use, after what is asked
/// there already. What comes back is what the user answers: `None` if they give up, also by
/// closing the window, and nothing if it is withdrawn or there is no window. To a question of
/// yes or no the answer is `yes` or `no`.
pub fn ask_for_process(question: ProcessQuestion, cx: &mut App) -> Receiver<Option<String>> {
    let Some((workspace, _)) = workspaces(cx).into_iter().next() else {
        return async_channel::bounded(1).1;
    };
    let words = Words {
        title: question.title,
        folder: None,
        is_for_good: false,
        text: question.text.into(),
    };
    let by = AskedBy::Process {
        id: question.id,
        process: question.process,
    };
    ask_in(&workspace, words, question.kind, ["No", "Yes"], by, cx)
}

/// [`ask_for_process`], over the main window of `workspace`. `no_or_yes` is what the buttons
/// that answer that say.
pub(crate) fn ask_in(
    workspace: &Entity<Workspace>,
    words: Words,
    kind: QuestionKind,
    no_or_yes: [&'static str; 2],
    by: AskedBy,
    cx: &mut App,
) -> Receiver<Option<String>> {
    let (answer, answered) = async_channel::bounded(1);
    // It is drawn over the main window, whichever of its windows is in use.
    let main = workspace.read(cx).main_area().window;
    let is_in_use = cx.active_window() == Some(main);
    let nobodys = nobodys(main, cx);
    let its = workspace.downgrade();
    let closed = cx.on_window_closed(move |cx| {
        if cx.windows().contains(&main) {
            return;
        }
        if let Some(workspace) = its.upgrade() {
            workspace.update(cx, |it, _| {
                it.ssh_question = None;
                it.waiting_questions.clear();
            });
        }
    });
    let asked = Asked {
        words,
        kind,
        no_or_yes,
        answer,
        by,
        _closed: Some(closed),
    };
    // Fails if the window is closing: the question goes, with no answer.
    let _ = main.update(cx, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let nobodys = nobodys.or(workspace.leave_wait(Some(by), window, cx));
            let is_shown = workspace.ssh_question.is_none();
            // The user closes or leaves something, and sees what is asked before that.
            if !is_in_use && (is_shown || by == AskedBy::Xmide) {
                window.activate_window();
            }
            if !is_shown {
                return workspace.waiting_questions.push_back(asked);
            }
            workspace.show_asked(asked, nobodys, window, cx);
        });
    });
    answered
}

/// The question `id` of a process is not asked any more: nobody is left to hear the answer.
pub fn withdraw_process_question(id: u64, cx: &mut App) {
    withdraw(
        |it| matches!(it.by, AskedBy::Process { id: its, .. } if its == id),
        cx,
    );
}

/// Takes away the questions whose answer is not heard any more, as who asked closed what
/// [`ask_in`] gave them.
pub(crate) fn withdraw_unheard(cx: &mut App) {
    withdraw(|it| it.answer.is_closed(), cx);
}

/// The question of xmide called `title`, which is heard still, says this from now on. Its buttons stay
/// as they are, and so does since when it is there.
pub(crate) fn say_instead(title: &str, text: &Said, cx: &mut App) {
    for (workspace, _) in workspaces(cx) {
        workspace.update(cx, |it, cx| {
            let shown = it.ssh_question.iter_mut().map(|it| &mut it.asked);
            let its = shown.chain(&mut it.waiting_questions).find(|it| {
                it.by == AskedBy::Xmide && it.words.title == title && !it.answer.is_closed()
            });
            if let Some(its) = its {
                its.words.text = text.clone();
                cx.notify();
            }
        });
    }
}

fn withdraw(is_it: impl Fn(&Asked) -> bool, cx: &mut App) {
    for (workspace, _) in workspaces(cx) {
        let its = workspace.read(cx);
        let is_shown = |it: &SshQuestion| !it.waits() && is_it(&it.asked);
        let is_shown = its.ssh_question.as_ref().is_some_and(is_shown);
        let main = its.main_area().window;
        workspace.update(cx, |it, _| {
            it.waiting_questions.retain(|it| !is_it(it));
        });
        if is_shown {
            let _ = main.update(cx, |_, window, cx| {
                workspace.update(cx, |it, cx| {
                    if let Some(shown) = it.leave_shown(window) {
                        let _ = shown.answer.try_send(None);
                    }
                    it.show_next(None, window, cx);
                });
            });
        }
    }
}

/// `process`, which asked something, ended.
pub fn process_asks_no_more(process: u64, cx: &mut App) {
    let by = AskedBy::Process { id: 0, process };
    for (workspace, _) in workspaces(cx) {
        let main = workspace.read(cx).main_area().window;
        let _ = main.update(cx, |_, window, cx| {
            workspace.update(cx, |it, cx| it.asks_no_more(by, window, cx));
        });
    }
}

impl Workspace {
    /// Shows a question of ssh over the window, and takes the keyboard for it. What comes
    /// back is what the user answers: `None` if they give up, also by closing the window.
    /// To a question of yes or no the answer is `yes` or `no`.
    pub fn ask_ssh(
        &mut self,
        question: Question,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Receiver<Option<String>> {
        self.ask_to_connect(question, "Trust and Connect", window, cx)
    }

    /// [`Self::ask_ssh`], for a question of yes or no whose yes is not about trust: the
    /// button says `yes`.
    pub(crate) fn ask_to_connect(
        &mut self,
        question: Question,
        yes: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Receiver<Option<String>> {
        self.ask_by(AskedBy::Connection(0), question, yes, window, cx)
    }

    fn ask_by(
        &mut self,
        by: AskedBy,
        question: Question,
        yes: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Receiver<Option<String>> {
        let nobodys = self.leave_wait(Some(by), window, cx);
        // One at a time: ssh asks the next when it has the answer to this one. That of somebody
        // else waits until this is answered.
        if let Some(shown) = self.leave_shown(window) {
            match shown.by {
                AskedBy::Connection(_) => drop(shown.answer.try_send(None)),
                _ => self.waiting_questions.push_front(shown),
            }
        }
        let (answer, answered) = async_channel::bounded(1);
        let asked = Asked {
            words: Words {
                title: format!("Connecting to {}", question.machine).into(),
                folder: None,
                is_for_good: false,
                text: question.text.into(),
            },
            kind: question.kind,
            no_or_yes: ["Don't Connect", yes],
            answer,
            by,
            _closed: None,
        };
        self.show_asked(asked, nobodys, window, cx);
        answered
    }

    /// Takes away the question that is shown, which the user did not answer. What is typed on is
    /// for nobody then, unless it is for the text they write.
    fn leave_shown(&mut self, window: &mut Window) -> Option<Asked> {
        let shown = self.ssh_question.take()?;
        if shown.keys != Keys::OfText {
            self.leave_keyboard(shown.before, window);
        }
        Some(shown.asked)
    }

    fn show_asked(
        &mut self,
        asked: Asked,
        nobodys: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // That of a plugin goes without an answer when this has the keyboard.
        let keys = match self.keys_for_question(nobodys, window, cx) {
            // Who types what is asked without looking would have it in the text, and Enter sends
            // it: a word that is lost, which is said, is less than a secret in a chat. A name
            // may be one too, as a token that is given for it.
            Keys::OfText if is_typed(asked.kind) => Keys::Nobodys(WERE_WRITING),
            keys => keys,
        };
        let before = self.has_keyboard(window, cx);
        let focus_handle = cx.focus_handle();
        if keys != Keys::OfText {
            focus_handle.focus(window);
            self.nowhere.is_typed_in();
        }
        self.ssh_question = Some(SshQuestion {
            asked,
            number: SHOWN.fetch_add(1, Ordering::Relaxed),
            since: cx.background_executor().now(),
            waits: None,
            until: None,
            typed: String::new(),
            scroll: ScrollHandle::new(),
            keys,
            focus_handle,
            before,
        });
        cx.notify();
    }

    /// More may be asked `by` who has the answer to a question called `title`, for so `long`.
    fn wait_for_more(
        &mut self,
        (title, by): (SharedString, AskedBy),
        long: Duration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let asked = Asked {
            words: Words {
                title,
                folder: None,
                is_for_good: false,
                text: WAITS.into(),
            },
            kind: QuestionKind::Nothing,
            no_or_yes: [""; 2],
            answer: async_channel::bounded(1).0,
            by,
            _closed: None,
        };
        self.show_asked(asked, None, window, cx);
        let Some(shown) = &mut self.ssh_question else {
            return;
        };
        shown.waits = Some(long);
        shown.until = (long == AFTER_SECRET).then(|| shown.since + AT_MOST);
        let number = shown.number;
        cx.spawn_in(window, async move |this, cx| {
            let mut is_there = true;
            while is_there {
                cx.background_executor().timer(LOOK_EVERY).await;
                let looked = this.update_in(cx, |this, window, cx| {
                    let now = cx.background_executor().now();
                    let shown = this.ssh_question.as_ref().filter(|it| it.number == number);
                    let Some(shown) = shown else {
                        return false;
                    };
                    let is_done = Some(now.duration_since(shown.since)) >= shown.waits;
                    let is_over = is_done || shown.until.is_some_and(|until| now >= until);
                    if is_over {
                        this.leave_wait(None, window, cx);
                    }
                    // In a file it sends nothing, and is a new line.
                    let file = this.active_editor(cx);
                    let is_file = file.is_some_and(|it| it.focus_handle(cx).is_focused(window));
                    if is_over && !is_done && !is_file {
                        this.wait_for_enter_of_word(cx);
                    }
                    !is_over
                });
                is_there = looked.unwrap_or_default();
            }
        })
        .detach();
    }

    /// Nothing waits for more any more, and the keyboard is back where it was. If it is as `by`
    /// asks something now, says why what is typed is not for that, if it is not.
    pub(crate) fn leave_wait(
        &mut self,
        by: Option<AskedBy>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<&'static str> {
        let shown = self.ssh_question.take_if(|it| it.waits())?;
        self.give_back(shown.before, &self.focus_handle, window, cx);
        cx.notify();
        let is_more = by.is_some_and(|by| by.asks_too(shown.asked.by));
        match writes(cx) {
            true => Some(WERE_WRITING),
            false => (!is_more).then_some(ANOTHER),
        }
    }

    /// `by` ended: there is nothing to wait for, once the user is done with what they type.
    fn asks_no_more(&mut self, by: AskedBy, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.ssh_question.as_mut();
        match shown.filter(|it| it.waits() && it.asked.by.asks_too(by)) {
            Some(shown) if writes(cx) => {
                shown.waits = Some(AFTER_SECRET);
                let end = cx.background_executor().now() + AFTER_END;
                shown.until = Some(shown.until.map_or(end, |until| until.min(end)));
            }
            Some(_) => drop(self.leave_wait(None, window, cx)),
            None => {}
        }
    }

    /// The user goes to the question that is shown: what is typed is for it.
    pub(crate) fn go_to_ssh_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.nowhere.is_typed_in();
        let focused = window.focused(cx);
        if let Some(shown) = &mut self.ssh_question {
            if shown.keys == Keys::OfText && focused.as_ref() != Some(&shown.focus_handle) {
                shown.before = focused;
            }
            shown.keys = Keys::Its;
            shown.focus_handle.focus(window);
        }
        cx.notify();
    }

    /// Who answers the questions of ssh for a connection made from this window, to be
    /// called from the thread that connects (`xm_ssh::Asker::answer`): it shows the
    /// question here and waits for the user. Once the window is closed it gives up.
    pub fn ssh_answers(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl FnMut(&Question) -> Option<String> + Send + 'static + use<> {
        let (ask, asked) = async_channel::unbounded::<(Question, Sender<Option<String>>)>();
        // The window is closed: what is asked is given up, and nothing more is asked. The
        // workspace may outlive its window, so it does not tell by itself.
        let (handle, questions, workspace) =
            (window.window_handle(), asked.clone(), cx.weak_entity());
        let closed = cx.on_window_closed(move |cx| {
            if cx.windows().contains(&handle) {
                return;
            }
            questions.close();
            if let Some(workspace) = workspace.upgrade() {
                workspace.update(cx, |workspace, _| workspace.ssh_question = None);
            }
        });
        let by = AskedBy::Connection(CONNECTIONS.fetch_add(1, Ordering::Relaxed));
        cx.spawn_in(window, async move |this, cx| {
            // Watched for as long as questions may come.
            let _closed = closed;
            while let Ok((question, reply)) = asked.recv().await {
                let shown = this.update_in(cx, |this, window, cx| {
                    this.ask_by(by, question, "Trust and Connect", window, cx)
                });
                let Ok(answered) = shown else {
                    return;
                };
                let answer = answered.recv().await.ok().flatten();
                let _ = reply.send(answer).await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.asks_no_more(by, window, cx);
            });
        })
        .detach();
        move |question| {
            let (reply, answer) = async_channel::bounded(1);
            ask.send_blocking((question.clone(), reply)).ok()?;
            answer.recv_blocking().ok().flatten()
        }
    }

    /// The question that is shown gets its answer, or none, and goes. The next is shown.
    fn answer_ssh(&mut self, answer: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.ssh_question.take() else {
            return;
        };
        let more = shown.asked.more_after(answer.as_deref());
        // Nobody waits for it if the connection was given up meanwhile.
        let _ = shown.asked.answer.try_send(answer);
        self.nowhere.is_answered(cx);
        self.give_back(shown.before, &self.focus_handle, window, cx);
        match more {
            // The next is of somebody else, and not what may be typed ahead.
            _ if !self.waiting_questions.is_empty() => {
                self.show_next(more.map(|_| ANOTHER), window, cx);
            }
            Some(long) => {
                let whose = (shown.asked.words.title, shown.asked.by);
                self.wait_for_more(whose, long, window, cx);
            }
            None => {}
        }
        cx.notify();
    }

    fn show_next(
        &mut self,
        nobodys: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(next) = self.waiting_questions.pop_front() {
            self.show_asked(next, nobodys, window, cx);
        }
        cx.notify();
    }

    /// A key while a question is shown: typed into the secret, or an answer.
    fn ssh_question_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shown) = &mut self.ssh_question else {
            return;
        };
        // Nothing of this is for what is behind.
        cx.stop_propagation();
        if shown.waits() {
            shown.since = cx.background_executor().now();
        }
        let is_typed = is_typed(shown.asked.kind);
        let keystroke = &event.keystroke;
        let command = keystroke.modifiers.platform || keystroke.modifiers.control;
        match keystroke.key.as_str() {
            // It went down for something else.
            "escape" | "enter" if event.is_held => {}
            "escape" => self.answer_ssh(None, window, cx),
            "tab" if shown.keys != Keys::Its => self.go_to_ssh_question(window, cx),
            _ if shown.keys != Keys::Its => {}
            "enter" if is_typed => {
                let typed = std::mem::take(&mut shown.typed);
                self.wait_for_enter_up(cx);
                self.answer_ssh(Some(typed), window, cx);
            }
            "backspace" if is_typed => {
                shown.typed.pop();
                cx.notify();
            }
            "v" if is_typed && command => {
                let pasted = cx.read_from_clipboard().and_then(|item| item.text());
                let pasted = pasted.unwrap_or_default();
                shown
                    .typed
                    .extend(pasted.chars().filter(|it| !it.is_control()));
                cx.notify();
            }
            _ if is_typed && !command => {
                let typed = keystroke.key_char.as_deref().unwrap_or_default();
                shown
                    .typed
                    .extend(typed.chars().filter(|it| !it.is_control()));
                cx.notify();
            }
            _ => {}
        }
    }

    /// The question over the window, and behind it what keeps clicks from the rest.
    pub(crate) fn render_ssh_question(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let shown = self.ssh_question.as_ref()?;
        let asked = &shown.asked;
        let colors = xm_theme::colors(cx);
        let is_typed = is_typed(asked.kind);
        let [no, yes] = asked.no_or_yes;
        let button = |name: &'static str, label: &'static str, main: bool, answer: Option<&str>| {
            let answer = answer.map(str::to_owned);
            xm_theme::button(main && !asked.words.is_for_good, cx)
                .id(name)
                .debug_selector(|| name.into())
                .hover(|this| this.opacity(0.85))
                .child(label)
                .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                    // The rest of a double click is not for this question, but for the one
                    // that was here.
                    let now = cx.background_executor().now();
                    let is_new = |it: &SshQuestion| now.duration_since(it.since) < NOT_YET;
                    let is_new = main && this.ssh_question.as_ref().is_some_and(is_new);
                    // Nor is one that brings the window to the front.
                    let is_new = is_new || (main && click.first_focus());
                    if is_new || click.click_count() > 1 {
                        return;
                    }
                    let answer = match (&answer, &mut this.ssh_question) {
                        // The button of what is typed gives that.
                        (Some(answer), Some(shown)) if answer.is_empty() => {
                            Some(std::mem::take(&mut shown.typed))
                        }
                        (answer, _) => answer.clone(),
                    };
                    this.answer_ssh(answer, window, cx);
                }))
        };
        let cancel = || button("ssh-cancel", "Cancel", false, None);
        let buttons = match asked.kind {
            _ if shown.waits() => Vec::new(),
            QuestionKind::Nothing => vec![cancel()],
            QuestionKind::Secret | QuestionKind::Text => {
                vec![cancel(), button("ssh-ok", "OK", true, Some(""))]
            }
            QuestionKind::YesOrNo => vec![
                button("ssh-no", no, false, Some("no")),
                button("ssh-yes", yes, true, Some("yes")),
            ],
        };
        // One dot for each character typed of a secret, and never the characters.
        let typed: SharedString = match asked.kind {
            QuestionKind::Text => shown.typed.clone().into(),
            _ => "•".repeat(shown.typed.chars().count()).into(),
        };
        let field = xm_theme::field(cx)
            .debug_selector(|| "ssh-secret".into())
            .overflow_hidden()
            .child(typed)
            .children(
                (shown.keys == Keys::Its).then(|| div().w(px(1.0)).h(px(14.0)).bg(colors.text)),
            );
        let is_aside = shown.keys == Keys::OfText;
        // No key says yes or no.
        let whose = match is_aside {
            true => Some("You can go on writing.".into()),
            false => shown.keys.said(cx).filter(|_| is_typed),
        };
        let whose = whose.map(|said| {
            let name = if is_aside { "ssh-aside" } else { "ssh-another" };
            let whose = div().debug_selector(|| name.into());
            whose.text_xs().child(said)
        });
        let title = asked.words.title.clone();
        let folder = asked.words.folder.as_ref();
        let folder = folder.map(|it| it.render(window.window_handle().window_id(), cx));
        // The words of ssh, line by line: for a machine it does not know, they have the
        // fingerprint of its key.
        let words = asked.words.text.lines().map(|(look, line)| {
            let is_gap = line.trim().is_empty();
            let line = SharedString::from(line.to_owned());
            let shown = div().flex_none();
            match look {
                _ if is_gap => shown.h(px(8.0)),
                LineLook::Plain => shown.child(line),
                LineLook::Label => shown.text_color(colors.text).child(line),
                LineLook::Small => shown.text_size(px(11.0)).child(line),
            }
        });
        // In a low window it is higher up, and its words scroll: its buttons are always seen.
        let height = f32::from(window.viewport_size().height);
        let from_top = (height - 2.0 * WORDS_HEIGHT).clamp(MARGIN, FROM_TOP);
        let (above, between) = match from_top < FROM_TOP {
            true => (px(8.0), px(6.0)),
            false => (px(16.0), px(10.0)),
        };
        let question = xm_theme::popup(cx)
            .id(("ssh-question", shown.number))
            .debug_selector(|| "ssh-question".into())
            .track_focus(&shown.focus_handle)
            .on_key_down(cx.listener(Self::ssh_question_key))
            // A press inside is not one on what is behind.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.go_to_ssh_question(window, cx);
                }),
            )
            .occlude()
            .w(px(WIDTH))
            .max_h(px(height - from_top - MARGIN))
            .px(px(16.0))
            .py(above)
            .flex()
            .flex_col()
            .gap(between)
            .text_sm()
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .one_line(title),
            )
            .children(folder)
            .child(
                div()
                    .id("ssh-question-words")
                    .debug_selector(|| "ssh-question-words".into())
                    .max_h(px(match asked.by {
                        AskedBy::Xmide => OWN_WORDS_HEIGHT,
                        _ => WORDS_HEIGHT,
                    }))
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&shown.scroll)
                    .flex()
                    .flex_col()
                    .text_xs()
                    .text_color(colors.text_muted)
                    .children(words)
                    // Tests find whether all of them are seen.
                    .child(div().debug_selector(|| "ssh-question-end".into())),
            )
            .children(is_typed.then_some(field))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .child(render_more(&shown.scroll, cx))
                    .children(buttons),
            )
            // The last: it goes with the press on a button, which is not to move away.
            .children(whose);
        let behind = div()
            .absolute()
            .inset_0()
            // The text that the user writes is not kept from them.
            .when(!is_aside && !shown.waits(), |it| it.occlude())
            .flex()
            .justify_center()
            .items_start()
            .pt(px(from_top));
        Some(behind.child(question))
    }

    /// What the question on screen says and how many characters were typed, for the tests.
    #[cfg(test)]
    pub(crate) fn ssh_question_shown(&self) -> Option<(String, usize)> {
        let shown = self.ssh_question.as_ref().filter(|it| !it.waits())?;
        Some((
            shown.asked.words.text.to_string(),
            shown.typed.chars().count(),
        ))
    }

    /// Whether there are more words under those in view, for the tests.
    #[cfg(test)]
    pub(crate) fn question_has_more(&self) -> bool {
        let shown = self.ssh_question.as_ref();
        shown.is_some_and(|it| overflow(&it.scroll).1)
    }

    /// The title of the question on screen, for the tests.
    #[cfg(test)]
    pub(crate) fn question_title_shown(&self) -> Option<SharedString> {
        Some(self.ssh_question.as_ref()?.asked.words.title.clone())
    }

    /// The lines of the folder that the question on screen is about, for the tests.
    #[cfg(test)]
    pub(crate) fn question_folder_shown(&self) -> Vec<String> {
        let shown = self.ssh_question.as_ref();
        let folder = shown.and_then(|it| it.asked.words.folder.as_ref());
        let lines = folder.map_or(&[][..], ShownFolder::lines).iter();
        lines.map(ToString::to_string).collect()
    }
}
