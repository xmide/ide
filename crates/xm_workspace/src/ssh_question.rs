//! What ssh asks while it connects to another machine, asked in the window that connects:
//! a password, the passphrase of a key, a code; or whether to trust a machine it does not
//! know (decision-54, `xm_ssh::Asker`). And what a process of a plugin asks, as git does
//! (decision-107); and whether agents may work in a folder (`agent_trust.rs`).
//!
//! What is typed is shown as dots. It is in a text of this view only, not in an editor
//! with an undo history, and leaves the view when it is given to ssh: nothing keeps it.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use gpui::{
    App, ClickEvent, Context, Div, Entity, FocusHandle, KeyDownEvent, MouseButton, SharedString,
    Subscription, Window, div, prelude::*, px,
};
use xm_ssh::{Question, QuestionKind};
use xm_theme::OneLine;

use crate::Workspace;
use crate::folder_window::workspaces;
use crate::nowhere::{Keys, WERE_WRITING, nobodys};
use crate::shown_folder::ShownFolder;

/// How wide the question is.
const WIDTH: f32 = 460.0;
/// How high its words are at most: a program may say as much as it likes.
const WORDS_HEIGHT: f32 = 240.0;
/// How far from the top of the window it is, where there is room.
const FROM_TOP: f32 = 120.0;
/// And from its edges, where there is not.
const MARGIN: f32 = 4.0;
/// How long a question is there before a click says yes: whoever clicks sooner was clicking on
/// something else, as the button of the question before.
const NOT_YET: Duration = Duration::from_millis(500);

/// How many were shown so far.
static SHOWN: AtomicUsize = AtomicUsize::new(0);

/// Something that a process of a plugin asks the user (decision-107).
#[derive(Clone, Debug)]
pub struct ProcessQuestion {
    /// To take it away with.
    pub id: u64,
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
    Connection,
    /// A process of a plugin, with the id of its question.
    Process(u64),
    Xmide,
}

/// What a question says.
pub(crate) struct Words {
    pub title: SharedString,
    /// The folder it is about, drawn apart: its name is not xmide's to choose.
    pub folder: Option<ShownFolder>,
    pub text: SharedString,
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

/// A question while it is shown.
pub(crate) struct SshQuestion {
    asked: Asked,
    /// Which it is of all that were shown: a button pressed on one and released on the next is
    /// of neither.
    number: usize,
    /// Since when it is shown.
    since: Instant,
    /// What was typed so far.
    typed: String,
    /// Whose is what is typed: the user may be typing still in the question before this one, or
    /// in a text.
    pub(crate) keys: Keys,
    pub(crate) focus_handle: FocusHandle,
    /// What had the keyboard, to give it back.
    pub(crate) before: Option<FocusHandle>,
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
        text: question.text,
    };
    let by = AskedBy::Process(question.id);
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
            if workspace.ssh_question.is_some() {
                return workspace.waiting_questions.push_back(asked);
            }
            if !is_in_use {
                window.activate_window();
            }
            workspace.show_asked(asked, nobodys, window, cx);
        });
    });
    answered
}

/// The question `id` of a process is not asked any more: nobody is left to hear the answer.
pub fn withdraw_process_question(id: u64, cx: &mut App) {
    for (workspace, _) in workspaces(cx) {
        let its = workspace.read(cx);
        let is_shown = |it: &SshQuestion| it.asked.by == AskedBy::Process(id);
        let is_shown = its.ssh_question.as_ref().is_some_and(is_shown);
        let main = its.main_area().window;
        workspace.update(cx, |it, _| {
            it.waiting_questions
                .retain(|it| it.by != AskedBy::Process(id));
        });
        if is_shown {
            let _ = main.update(cx, |_, window, cx| {
                workspace.update(cx, |it, cx| {
                    if let Some(shown) = it.leave_shown(window) {
                        let _ = shown.answer.try_send(None);
                    }
                    it.show_next(window, cx);
                });
            });
        }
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
        // One at a time: ssh asks the next when it has the answer to this one. That of somebody
        // else waits until this is answered.
        if let Some(shown) = self.leave_shown(window) {
            match shown.by {
                AskedBy::Connection => drop(shown.answer.try_send(None)),
                _ => self.waiting_questions.push_front(shown),
            }
        }
        let (answer, answered) = async_channel::bounded(1);
        let asked = Asked {
            words: Words {
                title: format!("Connecting to {}", question.machine).into(),
                folder: None,
                text: question.text.into(),
            },
            kind: question.kind,
            no_or_yes: ["Don't Connect", yes],
            answer,
            by: AskedBy::Connection,
            _closed: None,
        };
        self.show_asked(asked, None, window, cx);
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
            typed: String::new(),
            keys,
            focus_handle,
            before,
        });
        cx.notify();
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
        cx.spawn_in(window, async move |this, cx| {
            // Watched for as long as questions may come.
            let _closed = closed;
            while let Ok((question, reply)) = asked.recv().await {
                let shown =
                    this.update_in(cx, |this, window, cx| this.ask_ssh(question, window, cx));
                let Ok(answered) = shown else {
                    return;
                };
                let answer = answered.recv().await.ok().flatten();
                let _ = reply.send(answer).await;
            }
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
        // Nobody waits for it if the connection was given up meanwhile.
        let _ = shown.asked.answer.try_send(answer);
        self.nowhere.is_answered(cx);
        self.give_back(shown.before, &self.focus_handle, window, cx);
        self.show_next(window, cx);
    }

    fn show_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(next) = self.waiting_questions.pop_front() {
            self.show_asked(next, None, window, cx);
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
            xm_theme::button(main, cx)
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
        let words = asked.words.text.trim().lines();
        let words = words.map(|line| match line.trim().is_empty() {
            true => div().flex_none().h(px(8.0)),
            false => div().flex_none().child(SharedString::from(line.to_owned())),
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
                    .max_h(px(WORDS_HEIGHT))
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .text_xs()
                    .text_color(colors.text_muted)
                    .children(words)
                    // Tests find whether all of them are seen.
                    .child(div().debug_selector(|| "ssh-question-end".into())),
            )
            .children(is_typed.then_some(field))
            .child(div().flex().justify_end().gap(px(8.0)).children(buttons))
            // The last: it goes with the press on a button, which is not to move away.
            .children(whose);
        let behind = div()
            .absolute()
            .inset_0()
            // The text that the user writes is not kept from them.
            .when(!is_aside, |it| it.occlude())
            .flex()
            .justify_center()
            .items_start()
            .pt(px(from_top));
        Some(behind.child(question))
    }

    /// What the question on screen says and how many characters were typed, for the tests.
    #[cfg(test)]
    pub(crate) fn ssh_question_shown(&self) -> Option<(String, usize)> {
        let shown = self.ssh_question.as_ref()?;
        Some((
            shown.asked.words.text.to_string(),
            shown.typed.chars().count(),
        ))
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
