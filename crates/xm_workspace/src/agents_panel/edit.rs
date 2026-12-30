//! Edit, on a message of the user: a new chat goes on from there, with its text in the box
//! (`agent_chat/edit.rs`).
//!
//! - The button is only where the agent can copy the chat up to a message. It is beside the message,
//!   where there is room already. It is always seen, as else nobody finds it, and is clear once the
//!   pointer is over the message or the keyboard chose it.
//! - The user is asked first, over the window and with a click only, as before a chat is left. What
//!   the agent did to files is not undone, and that is said there and over the box of the new chat,
//!   until something is sent.
//! - What is written is in that box from the start, so that nothing is lost if the agent cannot do
//!   it.
//!
//! A command copies all of a chat to a new one, while nothing goes on in it. It has no button, as the
//! head of the chat has no room for one, and it asks nothing: the new chat can be left, and the other
//! one stays.

use std::collections::HashMap;

use gpui::{App, AsyncApp, Context, Div, Entity, Stateful, Window, div, prelude::*, px};
use xm_ssh::QuestionKind;
use xm_theme::ThemeColors;

use super::AgentsPanel;
use crate::agent_chat::{Chat, ChatState, Edit, ToEdit};
use crate::agent_messages::{Of, SMALL_SIZE, Voice};
use crate::agent_options::{Before, Said, as_before_again, not_as_before};
use crate::agent_terminal::tell;
use crate::agents::shown_name;
use crate::files::in_open_window;
use crate::icon_button::sign_row_button;
use crate::ssh_question::{AskedBy, ask_in};
use crate::{NotificationLevel, Workspace};

/// What the names of the buttons start with.
pub(crate) const EDIT: &str = "agent-edit-";

const COPIED: &str = "This chat is a copy of another one, which stays as it is. Both chats work on \
                      the same files.";

/// Which messages can be edited, as far as they were looked at.
#[derive(Default)]
pub(super) struct Edits {
    /// The conversation, how long it was, what was said of its places and how the chat went: with
    /// another it is looked at again.
    of: Option<(Of, [usize; 2], ChatState)>,
    known: HashMap<usize, bool>,
    /// Whether the user is asked.
    is_asked: bool,
    /// The number of the chat that goes on from a message and takes a prompt since it was seen last.
    ready: Option<u64>,
}

impl AgentsPanel {
    /// Whether there is a button to edit this entry.
    pub(crate) fn can_edit(&mut self, entry: usize, cx: &Context<Self>) -> bool {
        let chat = self.chat.read(cx).chat();
        let chat = chat.filter(|it| !it.is_agent_gone());
        let Some((chat, session)) = chat.and_then(|it| Some((it, it.seen()?))) else {
            return false;
        };
        let its = session.conversation();
        let its = [its.entries().len(), its.places_revision()];
        let now = Some((self.messages.of(), its, chat.state()));
        if self.edits.of != now {
            (self.edits.of, self.edits.known) = (now, HashMap::new());
        }
        let known = self.edits.known.entry(entry);
        *known.or_insert_with(|| chat.place_to_edit(entry).is_some())
    }

    /// Whether the row at this place has that button.
    pub(crate) fn is_edited_at(&mut self, index: usize, cx: &Context<Self>) -> bool {
        let row = self.messages.rows().get(index).copied();
        row.is_some_and(|row| row.1 == 0 && self.can_edit(row.0, cx))
    }

    /// The button, in the margin of what was sent from here, or at the end of the line that is over
    /// another. It is clear with the pointer over `group`.
    pub(crate) fn render_edit(
        &self,
        entry: usize,
        voice: Voice,
        group: String,
        cx: &Context<Self>,
    ) -> Div {
        let id = format!("{EDIT}{entry}");
        let is_chosen = self.messages.things.is_chosen(&id);
        let title = "Edit in a New Chat".into();
        let text = xm_theme::colors(cx).text;
        let sign = sign_row_button(format!("{id}-sign"), title, "\u{270e}", cx);
        let sign = match is_chosen {
            true => sign.text_color(text),
            false => sign.group_hover(group, move |it| it.text_color(text)),
        };
        let button = self.thing(id, div().child(sign), cx, move |this, _, window, cx| {
            this.ask_to_edit(entry, window, cx);
        });
        let place = div().absolute().top(px(6.0));
        let place = match voice {
            Voice::You => place.left(px(10.0)),
            _ => place.right(px(8.0)),
        };
        place.child(button)
    }

    pub(super) fn ask_to_edit(
        &mut self,
        entry: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // It may be another by now.
        self.edits.of = None;
        cx.notify();
        let chat = self.chat.read(cx).chat();
        let asks = chat.and_then(|it| Some((it.number, it.edit_in_words(entry)?)));
        // Asked once, however many times the button is pressed.
        let Some((number, words)) = asks.filter(|_| !self.edits.is_asked) else {
            return;
        };
        self.edits.is_asked = true;
        let (panel, workspace) = (cx.entity(), self.workspace.clone());
        cx.spawn_in(window, async move |_, cx| {
            // Without a window: the question is over the main one, which may be this.
            let app: &mut AsyncApp = cx;
            let answered = app.update(|cx| {
                let (kind, buttons) = (QuestionKind::YesOrNo, ["Cancel", "Edit in New Chat"]);
                let workspace = workspace.upgrade()?;
                Some(ask_in(&workspace, words, kind, buttons, AskedBy::Xmide, cx))
            });
            let answer = match answered {
                Ok(Some(answered)) => answered.recv().await.ok().flatten(),
                _ => None,
            };
            let _ = panel.update(app, |it, _| it.edits.is_asked = false);
            if answer.as_deref() == Some("yes") {
                in_open_window(&workspace, cx, |it, window, cx| {
                    it.edit_message(&panel, (number, entry), window, cx);
                });
            }
        })
        .detach();
    }

    /// Once a chat that goes on from a message, or that came back from a terminal, takes a prompt, Enter sends nothing for a moment: it
    /// may say only now that it is not all as in the other one.
    pub(super) fn follow_edit(&mut self, cx: &Context<Self>) {
        let chat = self.chat.read(cx).chat();
        let chat = chat.filter(|it| it.is_unused_since() && it.state() == ChatState::Ready);
        let ready = chat.map(|it| it.number);
        if ready.is_some() && self.edits.ready != ready {
            self.waiting.came_back = Some(cx.background_executor().now());
        }
        self.edits.ready = ready;
    }

    /// That files are as they are now, and what the agent was asked for and is not as in the other
    /// chat.
    pub(super) fn render_begins_from(
        &self,
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let chat = self.chat.read(cx).chat();
        let chat = chat.filter(|it| it.state() != ChatState::Over)?;
        let agent = shown_name(&chat.name);
        let edit = chat.begins_from()?;
        let begins = match edit.is_copy() {
            true => {
                "This chat goes on from an earlier message of another one, which stays as it is."
            }
            false => {
                "This chat begins with the first message of another one, which stays as it is."
            }
        };
        let said = match edit.is_whole() {
            true => COPIED.to_owned(),
            false => format!("{begins} Files are not put back: they are as {agent} left them."),
        };
        let others = not_as_before(&chat.not_as_before(), Before::OtherChat);
        let others = others.into_iter().map(|it: Vec<Said>| self.sentence(it));
        let others = div()
            .debug_selector(|| "agent-not-as-before".into())
            .text_color(colors.notification_warning)
            .children(others);
        let note = div().id("agent-begins-from");
        let note = note.debug_selector(|| "agent-begins-from".into());
        // What is under it stays in view. A line cut in half shows that there is more.
        let note = note.max_h(px(154.0)).min_h_0().overflow_y_scroll();
        let note = note.px_3().pt_2().text_color(colors.text_muted);
        Some(note.child(others).child(said))
    }
}

/// What xmide set back in a chat that goes on from another, or came back from a terminal.
pub(super) fn set_back_in_words(chat: &Chat) -> Option<Vec<Said>> {
    let before = match chat.is_back() {
        true => Before::Terminal,
        false => Before::OtherChat,
    };
    Some(as_before_again(&chat.set_back()?.0, before))
}

impl AgentsPanel {
    /// The line in the conversation that says it.
    pub(crate) fn render_set_back(&self, colors: &ThemeColors, cx: &App) -> Option<Div> {
        let said = set_back_in_words(self.chat.read(cx).chat()?)?;
        let line = div().debug_selector(|| "agent-set-back".into());
        let line = line.px_3().pt_2().text_size(SMALL_SIZE);
        Some(
            line.text_color(colors.text_muted)
                .child(self.sentence(said)),
        )
    }
}

/// What is said while the agent makes the session.
pub(super) fn starting_in_words(chat: &Chat, name: &str) -> String {
    match chat.begins_from().map(Edit::is_copy) {
        Some(true) => "Copying the chat\u{2026}".into(),
        None if chat.is_of_before() => "Opening the chat\u{2026}".into(),
        _ => format!("Starting {name}\u{2026}"),
    }
}

impl Workspace {
    /// The user said yes, maybe long after they were asked.
    fn edit_message(
        &mut self,
        panel: &Entity<AgentsPanel>,
        (number, entry): (u64, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chat = panel.read(cx).chat.read(cx).chat();
        let chat = chat.filter(|it| it.number == number);
        let edited = chat.and_then(|it| it.to_edit(entry));
        let Some(edited) = edited else {
            let text = "No chat was begun: the other one was left, or its agent cannot copy it up to \
                        that message any more.";
            return tell(NotificationLevel::Info, text.into(), cx);
        };
        self.go_on_in_new(edited, window, cx);
    }

    /// Whether the chat that is shown may be copied.
    pub(crate) fn can_copy_agent_chat(&self, cx: &App) -> bool {
        let chat = self.agent_chat(cx).and_then(|it| it.read(cx).chat());
        chat.is_some_and(Chat::can_copy)
    }

    /// Copies all of the chat that is shown to a new one, and shows that.
    pub fn copy_agent_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chat = self.agent_chat(cx).and_then(|it| it.read(cx).chat());
        let Some(copy) = chat.and_then(Chat::to_copy) else {
            let text = "The chat was not copied: that can be done only while nothing goes on in it, \
                        and with an agent that can do it and answered in it.";
            return tell(NotificationLevel::Info, text.into(), cx);
        };
        self.go_on_in_new(copy, window, cx);
    }

    fn go_on_in_new(&mut self, edited: ToEdit, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chats) = self.agent_chats.clone() else {
            return;
        };
        let (its, nth) = chats.update(cx, |it, cx| {
            let nth = it.next_number(edited.name(), cx);
            (it.unused_place(window, cx), nth)
        });
        let chat = its.read(cx).chat.clone();
        self.go_to_agent_chat(chat.entity_id(), window, cx);
        // It asks this about the folder.
        window.defer(cx, move |window, cx| {
            its.update(cx, |it, cx| {
                it.begin(window, cx, |chat, cx| chat.start_edit(edited, nth, cx));
            });
        });
    }
}
