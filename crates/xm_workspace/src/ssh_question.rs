//! What ssh asks while it connects to another machine, asked in the window that connects:
//! a password, the passphrase of a key, a code; or whether to trust a machine it does not
//! know (decision-54, `xm_ssh::Asker`).
//!
//! What is typed is shown as dots. It is in a text of this view only, not in an editor
//! with an undo history, and leaves the view when it is given to ssh: nothing keeps it.

use async_channel::{Receiver, Sender};
use gpui::{
    Context, Div, FocusHandle, KeyDownEvent, MouseButton, SharedString, Window, div, prelude::*, px,
};
use xm_ssh::{Question, QuestionKind};

use crate::Workspace;

/// How wide the question is.
const WIDTH: f32 = 460.0;

/// A question while it is shown.
pub(crate) struct SshQuestion {
    question: Question,
    /// What was typed so far, for a secret.
    typed: String,
    focus_handle: FocusHandle,
    /// What had the keyboard, to give it back.
    pub(crate) before: Option<FocusHandle>,
    /// Where the answer goes. Dropped without one, the connection is given up.
    answer: Sender<Option<String>>,
    /// What the button that answers `yes` says.
    yes: &'static str,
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
        // One at a time: ssh asks the next when it has the answer to this one.
        self.answer_ssh(None, window, cx);
        let (answer, answered) = async_channel::bounded(1);
        let before = window.focused(cx);
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window);
        self.ssh_question = Some(SshQuestion {
            question,
            typed: String::new(),
            focus_handle,
            before,
            answer,
            yes,
        });
        cx.notify();
        answered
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

    /// The question that is shown gets its answer, or none, and goes.
    fn answer_ssh(&mut self, answer: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asked) = self.ssh_question.take() else {
            return;
        };
        // Nobody waits for it if the connection was given up meanwhile.
        let _ = asked.answer.try_send(answer);
        match asked.before {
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
        let Some(asked) = &mut self.ssh_question else {
            return;
        };
        // Nothing of this is for what is behind.
        cx.stop_propagation();
        let secret = asked.question.kind == QuestionKind::Secret;
        let keystroke = &event.keystroke;
        let command = keystroke.modifiers.platform || keystroke.modifiers.control;
        match keystroke.key.as_str() {
            "escape" => self.answer_ssh(None, window, cx),
            "enter" if secret => {
                let typed = std::mem::take(&mut asked.typed);
                self.answer_ssh(Some(typed), window, cx);
            }
            "backspace" if secret => {
                asked.typed.pop();
                cx.notify();
            }
            "v" if secret && command => {
                let pasted = cx.read_from_clipboard().and_then(|item| item.text());
                let pasted = pasted.unwrap_or_default();
                asked
                    .typed
                    .extend(pasted.chars().filter(|it| !it.is_control()));
                cx.notify();
            }
            _ if secret && !command => {
                let typed = keystroke.key_char.as_deref().unwrap_or_default();
                asked
                    .typed
                    .extend(typed.chars().filter(|it| !it.is_control()));
                cx.notify();
            }
            _ => {}
        }
    }

    /// The question over the window, and behind it what keeps clicks from the rest.
    pub(crate) fn render_ssh_question(&self, cx: &mut Context<Self>) -> Option<Div> {
        let asked = self.ssh_question.as_ref()?;
        let colors = xm_theme::colors(cx);
        let secret = asked.question.kind == QuestionKind::Secret;
        let button = |name: &'static str, label: &'static str, main: bool, answer: Option<&str>| {
            let answer = answer.map(str::to_owned);
            xm_theme::button(main, cx)
                .id(name)
                .debug_selector(|| name.into())
                .hover(|this| this.opacity(0.85))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let answer = match (&answer, &mut this.ssh_question) {
                        // The button of a secret gives what was typed.
                        (Some(answer), Some(asked)) if answer.is_empty() => {
                            Some(std::mem::take(&mut asked.typed))
                        }
                        (answer, _) => answer.clone(),
                    };
                    this.answer_ssh(answer, window, cx);
                }))
        };
        let buttons = match secret {
            true => [
                button("ssh-cancel", "Cancel", false, None),
                button("ssh-ok", "OK", true, Some("")),
            ],
            false => [
                button("ssh-no", "Don't Connect", false, Some("no")),
                button("ssh-yes", asked.yes, true, Some("yes")),
            ],
        };
        // One dot for each character typed, and never the characters.
        let dots: SharedString = "•".repeat(asked.typed.chars().count()).into();
        let field = xm_theme::field(cx)
            .debug_selector(|| "ssh-secret".into())
            .overflow_hidden()
            .child(dots)
            .child(div().w(px(1.0)).h(px(14.0)).bg(colors.text));
        let title: SharedString = format!("Connecting to {}", asked.question.machine).into();
        // The words of ssh, line by line: for a machine it does not know, they have the
        // fingerprint of its key.
        let words = asked.question.text.trim().lines();
        let words = words.map(|line| div().child(SharedString::from(line.to_owned())));
        let question = xm_theme::popup(cx)
            .id("ssh-question")
            .debug_selector(|| "ssh-question".into())
            .track_focus(&asked.focus_handle)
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
            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .text_xs()
                    .text_color(colors.text_muted)
                    .children(words),
            )
            .children(secret.then_some(field))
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
        let asked = self.ssh_question.as_ref()?;
        Some((asked.question.text.clone(), asked.typed.chars().count()))
    }
}
