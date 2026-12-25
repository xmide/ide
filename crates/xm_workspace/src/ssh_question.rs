//! What ssh asks while it connects to another machine, asked in the window that connects:
//! a password, the passphrase of a key, a code; or whether to trust a machine it does not
//! know (decision-54, `xm_ssh::Asker`). And what a process of a plugin asks, as git does
//! (decision-107).
//!
//! What is typed is shown as dots. It is in a text of this view only, not in an editor
//! with an undo history, and leaves the view when it is given to ssh: nothing keeps it.

use async_channel::{Receiver, Sender};
use gpui::{
    App, Context, Div, FocusHandle, KeyDownEvent, MouseButton, SharedString, Subscription, Window,
    div, prelude::*, px,
};
use xm_ssh::{Question, QuestionKind};
use xm_theme::OneLine;

use crate::Workspace;
use crate::folder_window::workspaces;

/// How wide the question is.
const WIDTH: f32 = 460.0;
/// How high its words are at most: a program may say as much as it likes.
const WORDS_HEIGHT: f32 = 240.0;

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

pub(crate) struct Asked {
    title: SharedString,
    text: SharedString,
    kind: QuestionKind,
    /// What the buttons that answer `no` and `yes` say.
    no_or_yes: [&'static str; 2],
    /// Where the answer goes. Dropped without one, there is none.
    answer: Sender<Option<String>>,
    /// Its id, if it is of a process of a plugin. Those wait for one another.
    of: Option<u64>,
    /// Hears that the window closes.
    _closed: Option<Subscription>,
}

/// A question while it is shown.
pub(crate) struct SshQuestion {
    asked: Asked,
    /// What was typed so far.
    typed: String,
    focus_handle: FocusHandle,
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
    let (answer, answered) = async_channel::bounded(1);
    let Some((workspace, _)) = workspaces(cx).into_iter().next() else {
        return answered;
    };
    // It is drawn over the main window, whichever of its windows is in use.
    let main = workspace.read(cx).main_area().window;
    let is_in_use = cx.active_window() == Some(main);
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
        title: question.title,
        text: question.text,
        kind: question.kind,
        no_or_yes: ["No", "Yes"],
        answer,
        of: Some(question.id),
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
            let before = window.focused(cx);
            workspace.show_asked(asked, before, window, cx);
        });
    });
    answered
}

/// The question `id` of a process is not asked any more: nobody is left to hear the answer.
pub fn withdraw_process_question(id: u64, cx: &mut App) {
    for (workspace, _) in workspaces(cx) {
        let its = workspace.read(cx);
        let is_shown = |it: &SshQuestion| it.asked.of == Some(id);
        let is_shown = its.ssh_question.as_ref().is_some_and(is_shown);
        let main = its.main_area().window;
        workspace.update(cx, |it, _| {
            it.waiting_questions.retain(|it| it.of != Some(id));
        });
        if is_shown {
            let _ = main.update(cx, |_, window, cx| {
                workspace.update(cx, |it, cx| it.answer_ssh(None, window, cx));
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
        // One at a time: ssh asks the next when it has the answer to this one. That of a process
        // waits until this is answered.
        let of_process = |it: &mut SshQuestion| it.asked.of.is_some();
        let before = match self.ssh_question.take_if(of_process) {
            Some(shown) => {
                self.waiting_questions.push_front(shown.asked);
                shown.before
            }
            None => {
                self.end_question(None, window, cx);
                window.focused(cx)
            }
        };
        let (answer, answered) = async_channel::bounded(1);
        let asked = Asked {
            title: format!("Connecting to {}", question.machine).into(),
            text: question.text.into(),
            kind: question.kind,
            no_or_yes: ["Don't Connect", yes],
            answer,
            of: None,
            _closed: None,
        };
        self.show_asked(asked, before, window, cx);
        answered
    }

    fn show_asked(
        &mut self,
        asked: Asked,
        before: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window);
        self.ssh_question = Some(SshQuestion {
            asked,
            typed: String::new(),
            focus_handle,
            before,
        });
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
        self.end_question(answer, window, cx);
        if let Some(next) = self.waiting_questions.pop_front() {
            let before = window.focused(cx);
            self.show_asked(next, before, window, cx);
        }
    }

    fn end_question(
        &mut self,
        answer: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shown) = self.ssh_question.take() else {
            return;
        };
        // Nobody waits for it if the connection was given up meanwhile.
        let _ = shown.asked.answer.try_send(answer);
        match shown.before {
            Some(before) => before.focus(window),
            None => self.focus_active_tab(window, cx),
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
            "escape" => self.answer_ssh(None, window, cx),
            "enter" if is_typed => {
                let typed = std::mem::take(&mut shown.typed);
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
        let shown = self.ssh_question.as_mut()?;
        // Whatever takes the keyboard meanwhile, as the debugger where it stops, has it after
        // this: it would get the rest of the password.
        if !shown.focus_handle.is_focused(window) {
            shown.before = window.focused(cx);
            shown.focus_handle.focus(window);
        }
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
                .on_click(cx.listener(move |this, _, window, cx| {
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
            .child(div().w(px(1.0)).h(px(14.0)).bg(colors.text));
        let title = asked.title.clone();
        // The words of ssh, line by line: for a machine it does not know, they have the
        // fingerprint of its key.
        let words = asked.text.trim().lines();
        let words = words.map(|line| div().child(SharedString::from(line.to_owned())));
        let question = xm_theme::popup(cx)
            .id("ssh-question")
            .debug_selector(|| "ssh-question".into())
            .track_focus(&shown.focus_handle)
            .on_key_down(cx.listener(Self::ssh_question_key))
            // A press inside is not one on what is behind.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .occlude()
            .w(px(WIDTH))
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .text_sm()
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .one_line(title),
            )
            .child(
                div()
                    .id("ssh-question-words")
                    .max_h(px(WORDS_HEIGHT))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .text_xs()
                    .text_color(colors.text_muted)
                    .children(words),
            )
            .children(is_typed.then_some(field))
            .child(div().flex().justify_end().gap(px(8.0)).children(buttons));
        let behind = div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(120.0));
        Some(behind.child(question))
    }

    /// What the question on screen says and how many characters were typed, for the tests.
    #[cfg(test)]
    pub(crate) fn ssh_question_shown(&self) -> Option<(String, usize)> {
        let shown = self.ssh_question.as_ref()?;
        Some((shown.asked.text.to_string(), shown.typed.chars().count()))
    }
}
