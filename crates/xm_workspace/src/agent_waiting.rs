//! What the user says while the agent works, which waits until it is done.
//!
//! ACP has nothing stable to give an agent a message in the middle of its work, so that waits
//! here: Enter takes it out of the box to over it, where it can be edited and removed.
//!
//! - There is one. What is said while one waits is added to it: what goes is what is seen, as one
//!   prompt. A command goes alone, as an agent knows one only at the start of a prompt.
//! - It goes by itself when the agent is done and nothing is wrong. If the agent was stopped,
//!   refuses, fails or ends, and if the chat is left, it is in the box again, before what is
//!   written there: the user says what is done with it, and in which chat.
//! - It goes the way of any prompt (`agent_unsaved.rs`): its files and those with unsaved changes
//!   are looked at then, and not when it was written. If the user has to be asked, it waits for
//!   that, and the status bar says so: they may be elsewhere by then.
//! - While only subagents work the agent takes a prompt, and nothing waits: what does goes when the
//!   agent answers, also if they go on. It says so.

use std::time::{Duration, Instant};

use gpui::{Context, Div, Focusable, MouseButton, SharedString, Window, div, prelude::*, px};
use xm_agents::Content;
use xm_markdown::harmless;
use xm_theme::{OneLine, ThemeColors};

use crate::agent_chat::{Chat, ChatState};
use crate::agent_files::PromptFiles;
use crate::agent_prompt_pictures::{Attached, in_words, with_text};
use crate::agents_panel::AgentsPanel;
use crate::shown_folder::shortened;

/// How long what came back to the box is there before Enter sends it.
const NOT_YET: Duration = Duration::from_millis(500);

/// How many letters of it are shown.
const SHOWN: usize = 2000;

const NOT_SENT: &str = "What waited was not sent: it is in the box again.";

/// What waits for the agent.
pub(crate) struct Message {
    /// The number of its chat.
    pub(crate) chat: u64,
    pub(crate) text: String,
    /// What is seen of it: it can be very long, and is drawn often.
    shown: SharedString,
    pub(crate) files: PromptFiles,
    pub(crate) pictures: Vec<Attached>,
}

#[derive(Default)]
pub(crate) struct Waiting {
    pub(crate) message: Option<Message>,
    /// Whether the agent worked when it was last heard of, and when it was done since.
    is_at_work: bool,
    done: Option<Instant>,
    /// When one was put back in the box, or a prompt that was refused.
    pub(crate) came_back: Option<Instant>,
    /// Whether what is in the box is on its way to the agent, and not to be sent again.
    pub(crate) is_sending: bool,
}

/// Whether the agent takes it for a command.
fn is_command(text: &str) -> bool {
    text.trim_start().starts_with('/')
}

impl AgentsPanel {
    /// Sends what is written, once the files with unsaved changes are seen to
    /// (`agent_unsaved.rs`), and it stays in the box until then. While the agent works, or
    /// something waits already, it waits.
    pub(crate) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        // Enter may have been for what the agent did until now.
        let is_new = |it: Instant| now.duration_since(it) < NOT_YET;
        let is_early = self.waiting.is_sending || self.attached.is_reading();
        if is_early || self.waiting.came_back.is_some_and(is_new) {
            return;
        }
        let state = self.chat.read(cx).chat().map(Chat::state);
        match self.waiting.message.is_some() || state == Some(ChatState::Working) {
            true => self.wait(cx),
            false => self.look_before_sending(None, window, cx),
        }
    }

    /// A click on Send. For a moment after the agent is done it was for Stop, which was in its
    /// place: then nothing goes, not what waits either.
    pub(crate) fn click_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        match self.waiting.done {
            Some(done) if now.duration_since(done) < NOT_YET => self.stop_looking(cx),
            _ => self.send(window, cx),
        }
    }

    /// What is written waits, after what does already.
    fn wait(&mut self, cx: &mut Context<Self>) {
        let mut text = self.prompt.read(cx).buffer().text();
        let Some(chat) = self.chat.read(cx).chat().map(|it| it.number) else {
            return;
        };
        if self.has_nothing_to_send(cx) {
            return;
        }
        cx.notify();
        let mut named = Vec::new();
        if let Some(before) = &self.waiting.message {
            if is_command(&before.text) || is_command(&text) {
                let why = "Not added to what waits: a command goes alone.";
                self.unsaved.not_sent = Some((chat, why.into()));
                return;
            }
            let is_one_empty = before.text.is_empty() || text.trim().is_empty();
            let joint = if is_one_empty { "" } else { "\n\n" };
            text = format!("{}{joint}{text}", before.text);
            named.clone_from(&before.files.names);
        }
        let mut files = PromptFiles::default();
        files.follow(text.clone(), self.offered_files(cx));
        // One that is gone since: it is told when it is sent.
        named.retain(|it| !files.names.contains(it));
        files.names.append(&mut named);
        let shown = shortened(&harmless(&text), SHOWN).into();
        let before = self.waiting.message.take();
        let mut pictures = before.map(|it| it.pictures).unwrap_or_default();
        pictures.append(&mut self.attached.take());
        self.waiting.message = Some(Message {
            chat,
            text,
            shown,
            files,
            pictures,
        });
        // Asked again, or looked at again, with all of it.
        self.forget_looking();
        self.unsaved.not_sent = None;
        let document = self.prompt.read(cx).document().clone();
        document.update(cx, |it, cx| it.reload("", cx));
        self.follow_waiting(cx);
    }

    /// Sends what waits when the agent is done, or puts it back in the box if that is not to be.
    pub(crate) fn follow_waiting(&mut self, cx: &mut Context<Self>) {
        let state = self.chat.read(cx).chat().map(Chat::state);
        // Also while it stops: another click for Stop may be on its way.
        let is_at_work = matches!(state, Some(ChatState::Working | ChatState::Stopping));
        if self.waiting.is_at_work && state == Some(ChatState::Ready) {
            self.waiting.done = Some(cx.background_executor().now());
        }
        self.waiting.is_at_work = is_at_work;
        let Some(message) = &self.waiting.message else {
            return;
        };
        let chat = self.chat.read(cx).chat();
        let chat = chat.filter(|it| it.number == message.chat);
        match chat.map(|it| (it.state(), it.problem().is_none())) {
            Some((ChatState::Working, _)) => {}
            Some((ChatState::Ready, true)) if !self.is_looking_or_asking() => {
                let Some(workspace) = self.workspace.upgrade() else {
                    return;
                };
                // The panel is told of the chat without a window, and may not be in one.
                let (main, this) = (workspace.read(cx).main_window, cx.weak_entity());
                cx.defer(move |cx| {
                    let _ = main.update(cx, |_, window, cx| {
                        this.update(cx, |this, cx| {
                            if this.waiting.message.is_some() {
                                this.look_before_sending(None, window, cx);
                            }
                        })
                    });
                });
            }
            Some((ChatState::Ready, true)) => {}
            _ => self.put_back(Some(NOT_SENT.into()), cx),
        }
        self.tell_asked(cx);
    }

    /// Sends what waits, with the files and pictures that go with it.
    pub(crate) fn send_waiting(&mut self, others: Vec<Content>, cx: &mut Context<Self>) {
        // Taken, so that nothing else is done with it.
        let Some(message) = self.waiting.message.take() else {
            return;
        };
        let content = with_text(&message.text, others);
        let sending = self.chat.update(cx, |chat, cx| chat.send(content, cx));
        cx.spawn(async move |this, cx| {
            if !sending.await {
                let _ = this.update(cx, |this, cx| {
                    this.waiting.message = Some(message);
                    this.put_back(Some(NOT_SENT.into()), cx);
                });
            }
        })
        .detach();
    }

    /// Writes what waits in the box again, before what is there, and says why if it is not the
    /// user who wants that.
    pub(crate) fn put_back(&mut self, why: Option<String>, cx: &mut Context<Self>) {
        let Some(mut message) = self.waiting.message.take() else {
            return;
        };
        self.attached.put_back(message.pictures.drain(..));
        self.waiting.came_back = Some(cx.background_executor().now());
        self.forget_looking();
        self.unsaved.not_sent = why.map(|it| (message.chat, it));
        self.prompt.update(cx, |prompt, cx| {
            if message.text.is_empty() {
                return;
            }
            if prompt.buffer().is_empty() {
                // The cursor is at its end.
                return prompt.replace_selection(&message.text, cx);
            }
            let text = format!("{}\n\n", message.text);
            let document = prompt.document().clone();
            document.update(cx, |it, cx| it.replace(&[(0..0, &text)], cx));
        });
        self.tell_asked(cx);
        cx.notify();
    }

    /// Tells the window whether the user is asked something before what waits is sent.
    pub(crate) fn tell_asked(&mut self, cx: &mut Context<Self>) {
        let is_asked = self.waiting.message.is_some() && self.is_asking();
        if self.chat.read(cx).is_message_asked != is_asked {
            self.chat.update(cx, |it, cx| {
                it.is_message_asked = is_asked;
                cx.notify();
            });
        }
    }

    /// What waits, over the box.
    pub(crate) fn render_waiting(
        &self,
        name: &SharedString,
        state: ChatState,
        colors: &ThemeColors,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let message = self.waiting.message.as_ref()?;
        // Two lines beside a question in a low window: the answers need the room.
        let is_tight = self.is_tight(window);
        let goes_on = self.chat.read(cx).chat();
        let goes_on = state == ChatState::Working && goes_on.is_some_and(Chat::may_subagents_go_on);
        let title = match state {
            // It takes a prompt then, as when the user writes it.
            _ if goes_on => {
                format!("Sent when {name} is done, even if its subagents are not:")
            }
            ChatState::Working => format!("Sent when {name} is done:"),
            _ => "Waits to be sent:".into(),
        };
        let button = |id: &'static str, title: &'static str| {
            div()
                .id(id)
                .debug_selector(|| id.into())
                .flex_none()
                .cursor_pointer()
                .hover(|it| it.underline())
                // The keyboard stays where it is.
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .child(title)
        };
        let edit =
            button("agent-waiting-edit", "Edit").on_click(cx.listener(|this, _, window, cx| {
                this.put_back(None, cx);
                window.focus(&this.prompt.focus_handle(cx));
            }));
        let remove =
            button("agent-waiting-remove", "Remove").on_click(cx.listener(|this, _, _, cx| {
                this.waiting.message = None;
                this.forget_looking();
                this.tell_asked(cx);
                cx.notify();
            }));
        let head = div()
            .flex()
            .when(!is_tight, Styled::flex_wrap)
            .gap_x_2()
            .text_color(colors.text_muted)
            .child(match is_tight {
                true => div().flex_1().min_w_0().one_line(title),
                false if goes_on => div()
                    .debug_selector(|| "agent-waiting-alone".into())
                    .flex_grow()
                    .max_w_full()
                    .child(title),
                false => div().flex_grow().max_w_full().one_line(title),
            })
            .child(edit)
            .child(remove);
        let text = message.shown.clone();
        let text = match is_tight {
            true => div().one_line(text.replace('\n', " ")).into_any_element(),
            false => div()
                .id("agent-waiting-text")
                .max_h(px(56.0))
                .overflow_y_scroll()
                .child(text)
                .into_any_element(),
        };
        let message = div()
            .debug_selector(|| "agent-waiting".into())
            .px_2()
            .py_1()
            .rounded(xm_theme::CONTROL_RADIUS)
            .border_1()
            .border_dashed()
            .border_color(colors.border)
            .child(head)
            .children((!message.shown.is_empty()).then_some(text))
            .children(in_words(message.pictures.len()).map(|it| {
                let line = div().debug_selector(|| "agent-waiting-pictures".into());
                line.text_color(colors.text_muted).child(it)
            }));
        Some(div().flex_none().px_3().pt_2().child(message))
    }
}
