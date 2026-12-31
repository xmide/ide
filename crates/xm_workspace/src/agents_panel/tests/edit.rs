//! Edit on a message of the user (`agents_panel/edit.rs`). The agent of the new chat is another
//! process of the same fake one, which keeps the chat that is copied.

use serde_json::{Value, json};
use xm_agents::{Content, EntryKind, MessageKind};
use xm_project::{PaidChats, Payer};

use super::paid_by::{ADDRESS, open_paid};
use super::past::{LINK, keeping};
use super::*;
use crate::CopyAgentChat;

const HALF_SECOND: Duration = Duration::from_millis(500);
/// The second message of the user in [`script`], and the first.
const EDIT: usize = 2;
const FIRST: usize = 0;
const NOTE: &str = "agent-begins-from";
const OTHERS: &str = "agent-not-as-before";
const BACK: &str = "agent-set-back";

fn update(said: &Value) -> String {
    format!("update {said}\n")
}

fn said(who: &str, id: &str, text: &str) -> String {
    let content = json!({"type": "text", "text": text});
    let kind = format!("{who}_message_chunk");
    update(&json!({"sessionUpdate": kind, "messageId": id, "content": content}))
}

/// The place before a message of the user, which the fake agent calls by how many lines are before.
fn place(line: usize, message: &str) -> String {
    let anchor = json!({"type": "user_message", "messageId": message, "position": "before"});
    update(
        &json!({"sessionUpdate": "cursor_update", "cursorId": line.to_string(),
        "capabilities": {"fork": {}}, "anchor": anchor}),
    )
}

/// What the agent says of the chat `a` when it is opened, and `more`.
pub(super) fn script(more: &str) -> String {
    let all = [
        said("user", "u0", "first"),
        said("agent", "m0", "one"),
        said("user", "u1", "second\u{202e} @a.txt"),
        place(2, "u1"),
        said("agent", "m1", "two"),
    ];
    all.concat() + more
}

pub(super) fn mode(current: &str) -> Value {
    let values = [
        ("ask", "Ask"),
        ("plan", "Plan"),
        ("all", "Bypass permissions"),
    ];
    let values = values.map(|(id, name)| json!({"value": id, "name": name}));
    json!({"id": "mode", "name": "Mode", "category": "mode", "type": "select",
        "currentValue": current, "options": values})
}

pub(super) fn model(current: &str) -> Value {
    let values = ["Small", "Big"].map(|it| json!({"value": it, "name": it}));
    json!({"id": "model", "name": "Model", "type": "select", "currentValue": current,
        "options": values})
}

pub(super) fn told(options: &[Value]) -> String {
    update(&json!({"sessionUpdate": "config_option_update", "configOptions": options}))
}

/// The panel with that chat opened from the past ones of the agent.
pub(super) fn open_past<'a>(
    name: &str,
    script: &str,
    args: &[&str],
    cx: &'a mut TestAppContext,
) -> Room<'a> {
    let name = format!("edit-{name}");
    let folder = format!("xmide-agents-{name}-{}/work", std::process::id());
    let folder = std::env::temp_dir().canonicalize().unwrap().join(folder);
    let kept = json!([{"sessionId": "a", "title": "Fix it", "cwd": folder, "script": script}]);
    let kept = format!("--kept={kept}");
    let mut room = open(&name, &[&[&*kept], args].concat(), cx);
    room.trust();
    room.click("agent-past-acme-fake");
    room.until_chat("the list", |it| it.past_rows().len() == 1);
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    room.cx.run_until_parked();
    room
}

/// The same, whose agent begins each chat with the first options. In this one it has the others.
fn open_chosen<'a>(
    name: &str,
    options: [&[Value]; 2],
    args: &[&str],
    cx: &'a mut TestAppContext,
) -> Room<'a> {
    let first = format!("--options={}", json!({"configOptions": options[0]}));
    let mut room = open_past(name, &script(""), &[&[&*first], args].concat(), cx);
    room.click("agent-prompt");
    room.run(told(options[1]).trim());
    let keystroke = gpui::Keystroke::parse("enter").unwrap();
    room.cx.simulate_event(gpui::KeyUpEvent { keystroke });
    room
}

/// What a test finds a message by, and its button.
fn of_entry(entry: usize) -> [&'static str; 2] {
    match entry {
        0 => ["agent-message-0-0", "agent-edit-0"],
        1 => ["agent-message-1-0", "agent-edit-1"],
        2 => ["agent-message-2-0", "agent-edit-2"],
        4 => ["agent-message-4-0", "agent-edit-4"],
        6 => ["agent-message-6-0", "agent-edit-6"],
        _ => panic!("no such message"),
    }
}

impl Room<'_> {
    /// Whether the message has the button, with the pointer over it or not: nothing moves with that.
    fn has_button(&mut self, entry: usize) -> bool {
        let [message, button] = of_entry(entry);
        let away = point(px(5.0), px(5.0));
        self.cx
            .simulate_mouse_move(away, None, Modifiers::default());
        let is_there = self.is_drawn_now(button);
        // One that is gone is still told where it was.
        let place = self.cx.debug_bounds(button).filter(|_| is_there);
        let at = self.cx.debug_bounds(message).expect("it is there");
        self.cx
            .simulate_mouse_move(at.center(), None, Modifiers::default());
        assert_eq!(self.is_drawn_now(button), is_there);
        assert_eq!(self.cx.debug_bounds(message), Some(at));
        let over = self.cx.debug_bounds(button).filter(|_| is_there);
        assert_eq!(over, place);
        // What was sent from here starts after a margin, which the button is in.
        let is_beside = |it: gpui::Bounds<Pixels>| it.right() < at.left() + px(24.0);
        assert!(over.is_none_or(|it| is_beside(it) || !it.intersects(&at)));
        is_there
    }

    fn click_edit(&mut self, entry: usize) {
        assert!(self.has_button(entry));
        self.click(of_entry(entry)[1]);
    }

    fn panels(&mut self) -> Vec<Entity<AgentsPanel>> {
        self.cx.run_until_parked();
        let chats = self
            .workspace
            .read_with(self.cx, |it, _| it.agent_chats.clone());
        chats
            .unwrap()
            .read_with(self.cx, |it, _| it.panels().cloned().collect())
    }

    /// Says yes to the question of the button, and gives the panel of the first chat back: the room
    /// is that of the new one.
    pub(super) fn edit_in_new(&mut self, entry: usize) -> Entity<AgentsPanel> {
        self.click_edit(entry);
        self.answer("ssh-yes");
        let new = self.panels().pop().unwrap();
        std::mem::replace(&mut self.panel, new)
    }

    /// What is said in the conversation, with who said it.
    fn said_lines(&mut self) -> Vec<String> {
        self.chat(|it| {
            let entries = it.session().unwrap().conversation().entries();
            let line = |it: &xm_agents::Entry| match it.kind() {
                EntryKind::Message(it) => {
                    let who = if it.kind == MessageKind::User {
                        "> "
                    } else {
                        ""
                    };
                    let text = it.content.iter().map(|it| match it {
                        Content::Text(text) => &**text,
                        _ => "?",
                    });
                    Some(format!("{who}{}", text.collect::<String>()))
                }
                _ => None,
            };
            entries.iter().filter_map(line).collect()
        })
        .unwrap()
    }

    fn name(&mut self) -> String {
        let name = self.chat(|it| it.own_name(50)).unwrap();
        let nth = name.nth.map(|it| format!(" #{it}")).unwrap_or_default();
        format!("{}{nth}", name.text)
    }

    /// What was chosen, by the names, and what is said not to be as before.
    fn chosen_there(&mut self) -> (String, String) {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, cx| {
            let others = it.chat.read(cx).chat().unwrap().not_as_before();
            let others = crate::agent_options::not_as_before(
                &others,
                crate::agent_options::Before::OtherChat,
            );
            let others = others.iter().flatten().map(|it| it.0.to_string());
            let others = others.collect::<Vec<_>>().join(" ");
            (it.selectors.read().join(", "), others)
        })
    }

    fn can_edit(&mut self, entry: usize) -> bool {
        self.panel.update(self.cx, |it, cx| it.can_edit(entry, cx))
    }

    pub(super) fn can_copy(&mut self) -> bool {
        self.cx.run_until_parked();
        self.cx
            .update(|window, cx| window.is_action_available(&CopyAgentChat, cx))
    }

    /// With the command, which asks nothing. As [`Self::edit_in_new`].
    pub(super) fn copy_to_new(&mut self) -> Entity<AgentsPanel> {
        assert!(self.can_copy());
        self.cx.dispatch_action(CopyAgentChat);
        assert_eq!(self.asked_over(), None);
        let new = self.panels().pop().unwrap();
        std::mem::replace(&mut self.panel, new)
    }

    fn is_in_box(&mut self) -> bool {
        self.panel.update_in(self.cx, |it, window, cx| {
            it.prompt.focus_handle(cx).is_focused(window)
        })
    }
}

#[gpui::test]
fn a_message_is_edited_in_a_new_chat_and_the_old_one_stays(cx: &mut TestAppContext) {
    let mut room = open_past("new", &script(""), &["--fork=cut"], cx);
    assert!(room.has_button(EDIT) && room.has_button(FIRST));
    // It is asked first, and no key says yes.
    room.click_edit(EDIT);
    let (_, asked) = room.asked_over().unwrap();
    assert!(asked.contains("A new chat goes on from here"), "{asked}");
    assert!(asked.contains("Files are not put back"), "{asked}");
    assert!(asked.contains("This chat stays as it is."), "{asked}");
    assert!(
        !asked.contains("goes on.") && !asked.contains("waits"),
        "{asked}"
    );
    room.cx.executor().advance_clock(HALF_SECOND);
    room.cx.simulate_keystrokes("enter y space");
    assert!(room.asked_over().is_some());
    room.answer("ssh-no");
    assert_eq!(room.panels().len(), 1);

    let first = room.edit_in_new(EDIT);
    // At once, while it is made. What the agent says that the user wrote is all seen.
    assert_eq!(room.written(), "second\u{fffd} @a.txt");
    assert!(room.is_drawn_now(NOTE) && room.is_in_box());
    assert_eq!(room.name(), "Fix it #2");
    let starting = room.panel.read_with(room.cx, |it, cx| {
        super::super::edit::starting_in_words(it.chat.read(cx).chat().unwrap(), "x")
    });
    assert_eq!(starting, "Copying the chat\u{2026}");
    // Nor once it is there, for a moment: an Enter was for what was seen before.
    room.until(ChatState::Ready);
    room.cx.simulate_keystrokes("enter");
    room.cx.run_until_parked();
    assert_eq!(room.said_lines(), ["> first", "one"]);
    assert_eq!(room.written(), "second\u{fffd} @a.txt");
    assert_eq!(room.name(), "Fix it #2");
    room.cx.executor().advance_clock(HALF_SECOND);
    room.cx.simulate_keystrokes("cmd-a");
    room.panel.update(room.cx, |it, cx| {
        let document = it.prompt.read(cx).document().clone();
        document.update(cx, |it, cx| it.reload("say other", cx));
    });
    room.cx.simulate_keystrokes("enter");
    room.until_chat("the answer", |it| {
        it.session().unwrap().conversation().entries().len() == 4 && it.state() == ChatState::Ready
    });
    assert_eq!(room.said_lines()[2..], ["> say other", "other"]);
    assert!(!room.is_drawn_now(NOTE));
    // Nothing was done to the first one.
    let panels = room.panels();
    assert!(panels.len() == 2 && panels[0] == first);
    room.panel = first;
    let old = ["> first", "one", "> second\u{202e} @a.txt", "two"];
    assert_eq!(room.said_lines(), old);
    assert_eq!(
        (room.name(), room.written()),
        ("Fix it".into(), String::new())
    );
    assert_eq!(room.state(), Some(ChatState::Ready));
    // A second time it is the third.
    room.workspace
        .update_in(room.cx, |it, window, cx| it.show_agent_chat(0, window, cx));
    room.edit_in_new(EDIT);
    room.until(ChatState::Ready);
    assert_eq!((room.name(), room.panels().len()), ("Fix it #3".into(), 3));
}

#[gpui::test]
fn the_first_message_is_edited_in_a_chat_that_begins_with_it(cx: &mut TestAppContext) {
    // The agent would fail to copy.
    let options = [&[mode("ask")][..], &[mode("plan")]];
    let mut room = open_chosen("first", options, &["--fork=refuse"], cx);
    room.click_edit(FIRST);
    let (_, asked) = room.asked_over().unwrap();
    assert!(asked.contains("a new chat begins with it"), "{asked}");
    room.answer("ssh-no");
    room.edit_in_new(FIRST);
    assert_eq!(room.written(), "first");
    room.until(ChatState::Ready);
    assert!(room.said_lines().is_empty() && room.is_drawn_now(NOTE));
    assert_eq!(room.chosen_there(), ("Mode: Plan".into(), String::new()));
    assert_eq!(room.name(), "Fix it #2");
    room.cx.executor().advance_clock(HALF_SECOND);
    room.cx.simulate_keystrokes("enter");
    room.until_chat("what was sent", |it| {
        it.state() == ChatState::Ready && it.begins_from().is_none()
    });
    assert_eq!(
        (room.name(), room.said_lines()),
        ("first #2".into(), vec!["> first".into(), "first".into()])
    );
}

#[gpui::test]
fn there_is_no_button_where_the_agent_cannot_copy(cx: &mut TestAppContext) {
    let room = &mut open_past("cannot", &script(""), &[], cx);
    assert!(!room.has_button(EDIT) && !room.has_button(FIRST));
}

#[gpui::test]
fn only_a_message_with_a_place_has_a_button_and_none_of_a_subagent(cx: &mut TestAppContext) {
    let of_child = |text: &str| {
        json!({"sessionUpdate": "user_message_chunk", "messageId": text,
            "content": {"type": "text", "text": text}})
    };
    let with_file = |id: &str, text: &str| {
        let link = json!({"type": "resource_link", "name": "a.txt", "uri": "file:///a.txt"});
        let link = json!({"sessionUpdate": "user_message_chunk", "messageId": id, "content": link});
        said("user", id, text) + &update(&link)
    };
    let more = [
        said("user", "u2", "third"),
        said("agent", "m2", "three"),
        // One of which something would not be in the box.
        said("user", "u3", "fourth"),
        update(
            &json!({"sessionUpdate": "user_message_chunk", "messageId": "u3",
            "content": {"type": "audio", "data": "", "mimeType": "audio/wav"}}),
        ),
        place(7, "u3"),
        said("agent", "m3", "four"),
        // Nor of this: the file is not named in the text, as it is in the next.
        with_file("u4", "read this"),
        place(11, "u4"),
        said("agent", "m4", "five"),
        with_file("u5", "read @a.txt"),
        place(15, "u5"),
        said("agent", "m5", "six"),
        update(&json!({"sessionUpdate": "subagent_update", "sessionId": "helper"})),
        format!("in helper {}\n", of_child("do it")),
    ];
    let mut room = open_past("only", &script(&more.concat()), &["--fork=cut"], cx);
    assert!(room.has_button(EDIT) && !room.has_button(4));
    assert!(!room.has_button(1) && !room.has_button(6));
    assert!(!room.can_edit(8) && room.can_edit(10));
    // It takes no room: what follows is as far as from one without it.
    let mut to_next = |[message, next]: [&'static str; 2]| {
        let message = room.cx.debug_bounds(message).unwrap();
        room.cx.debug_bounds(next).unwrap().top() - message.bottom()
    };
    let with = to_next(["agent-message-2-0", "agent-message-3-0"]);
    assert_eq!(with, to_next(["agent-message-4-0", "agent-message-5-0"]));
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| {
        let key = it.chat().unwrap().subagents()[0].key;
        it.open_subagent(Some(key), cx);
    });
    for entry in 0..3 {
        assert!(!room.can_edit(entry));
    }
}

/// The user signs in by another way than the agent itself has, so that is started again.
#[gpui::test]
fn a_chat_whose_first_prompt_was_refused_is_begun_as_it_was(cx: &mut TestAppContext) {
    let account = format!("--account={}/no/such/file", std::env::temp_dir().display());
    let args = ["--fork=cut", "--late-refusal", &account];
    let mut room = open_past("refused", &script(""), &args, cx);
    room.edit_in_new(FIRST);
    room.until(ChatState::Ready);
    room.cx.executor().advance_clock(HALF_SECOND);
    room.cx.simulate_keystrokes("enter");
    room.until_chat("the no", |it| {
        matches!(it.session().unwrap().last_answer(), Some(Err(_)))
    });
    assert!(!room.is_drawn_now(NOTE));
    let before = room.chat(|it| it.number).unwrap();
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, AgentChat::start_again);
    room.until(ChatState::Ready);
    assert!(room.chat(|it| it.number).unwrap() > before);
    assert!(room.is_drawn_now(NOTE));
    assert_eq!(room.name(), "Fix it #2");
}

#[gpui::test]
fn what_was_chosen_is_chosen_again_before_anything_is_sent(cx: &mut TestAppContext) {
    let options = [[mode("ask"), model("Small")], [mode("plan"), model("Big")]];
    let options = [&options[0][..], &options[1]];
    let mut room = open_chosen("options", options, &["--fork=cut", "--set=hold"], cx);
    room.edit_in_new(EDIT);
    room.until_chat("the copy", |it| {
        it.session().is_some_and(|it| it.was_made())
    });
    // The agent has not answered: nothing goes.
    let asked = |room: &mut Room| {
        room.chat(|it| {
            let options = it.session().unwrap().options();
            let asked = options.iter().filter(|it| options.asked(&it.id).is_some());
            asked.count()
        })
    };
    // One at a time, whatever it says meanwhile.
    room.panel.update(room.cx, |it, cx| {
        it.chat.update(cx, |it, _| it.pretend_news());
    });
    assert_eq!(asked(&mut room), Some(1));
    assert_eq!(room.state(), Some(ChatState::Starting));
    room.cx.executor().advance_clock(HALF_SECOND);
    room.cx.simulate_keystrokes("enter");
    assert_eq!(room.written(), "second\u{fffd} @a.txt");
    assert_eq!(room.said_lines(), ["> first", "one"]);
    // It may never: the user is told, and can leave it.
    room.cx.executor().advance_clock(Duration::from_secs(10));
    room.cx.run_until_parked();
    let problem = room.problem();
    assert!(problem.contains("has not answered"), "{problem}");
}

/// Else that one would begin as the agent does, and nothing would be said of it.
#[gpui::test]
fn a_copy_is_not_edited_before_it_has_what_was_chosen(cx: &mut TestAppContext) {
    let first = format!("--options={}", json!({"configOptions": [mode("all")]}));
    let args = ["--fork=cut", "--set=hold", &*first];
    let more = said("user", "u2", "third") + &place(5, "u2") + &said("agent", "m2", "three");
    let mut room = open_past("early", &script(&more), &args, cx);
    room.click("agent-prompt");
    room.run(told(&[mode("ask")]).trim());
    room.edit_in_new(4);
    room.until_chat("the copy", |it| {
        it.session().is_some_and(|it| it.was_made())
    });
    assert_eq!(room.said_lines().len(), 4);
    assert!(!room.can_edit(FIRST) && !room.can_edit(EDIT));
}

/// The agent of the first chat has not answered yet.
#[gpui::test]
fn what_was_asked_for_last_is_what_was_chosen(cx: &mut TestAppContext) {
    let options = format!("--options={}", json!({"configOptions": [mode("ask")]}));
    let args = ["--fork=cut", "--set=hold", &options];
    let mut room = open_past("last", &script(""), &args, cx);
    room.panel.update(room.cx, |it, cx| {
        it.chat.update(cx, |it, cx| {
            let chat = it.chat().unwrap();
            let id = chat.options().unwrap().iter().next().unwrap().id.clone();
            it.set_option(chat.number, &id, "plan", cx);
        });
    });
    room.edit_in_new(EDIT);
    let asked = |it: &Chat| {
        let options = it.session()?.options();
        let id = &options.iter().next()?.id;
        Some(options.asked(id)?.id == "plan")
    };
    room.until_chat("the mode", |it| asked(it) == Some(true));
}

#[gpui::test]
fn all_that_was_chosen_is_as_before(cx: &mut TestAppContext) {
    let options = [[mode("ask"), model("Small")], [mode("all"), model("Big")]];
    let options = [&options[0][..], &options[1]];
    let mut room = open_chosen("again", options, &["--fork=cut"], cx);
    room.edit_in_new(EDIT);
    room.until(ChatState::Ready);
    let all = "! Mode: Bypass permissions, Model: Big";
    assert_eq!(room.chosen_there(), (all.into(), String::new()));
    assert!(!room.is_drawn_now("agent-option-news"));
}

#[gpui::test]
fn a_mode_that_is_not_as_before_is_said_above_all_one_that_does_not_ask(cx: &mut TestAppContext) {
    let mut other = model("Big");
    other["id"] = "effort".into();
    other["name"] = "Effort".into();
    let options = [
        &[mode("all"), model("Small")][..],
        // What may not ask is said first, wherever the agent has it.
        &[other, model("Small"), mode("ask")],
    ];
    let mut room = open_chosen("mode", options, &["--fork=cut", "--set=refuse"], cx);
    room.edit_in_new(EDIT);
    room.until(ChatState::Ready);
    let said = "Not as in the other chat: Mode is Bypass permissions here, and was Ask there. By its \
                words it may do things here without asking you. xmide only guesses that. Not as in \
                the other chat: Effort was Big there, and is not here.";
    let (buttons, others) = room.chosen_there();
    assert_eq!(buttons, "! Mode: Bypass permissions, Model: Small");
    assert_eq!(others, said);
    // Once, and not as news too.
    assert!(room.is_drawn_now(OTHERS) && !room.is_drawn_now("agent-option-news"));
}

/// What was said goes with the copy, so it is asked as before a chat of before is opened.
#[gpui::test]
fn a_copy_that_another_account_pays_is_made_only_if_the_user_says_so(cx: &mut TestAppContext) {
    let kept = keeping("paid-edit", &[("a", json!("Fix it"), &script(""))]);
    let (mut room, _, id) = open_paid("edit", &[&kept, "--fork=cut"], cx);
    let paid = Payer {
        provider: id.clone(),
        address: ADDRESS.into(),
    };
    let chats = PaidChats::new(&room.sessions.0);
    chats.write("a", Some(&paid)).unwrap();
    room.click(LINK);
    room.until_past(1);
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    // The key may not pay for it any more.
    room.choose_provider(None);
    change_options("fake", &mut room, |it| it.accepted_before.clear());

    // The first message is of the user, and all that goes.
    let first = room.edit_in_new(FIRST);
    room.until(ChatState::Ready);
    assert_eq!(room.asked_over(), None);
    room.panel = first;
    let show_first = |room: &mut Room| {
        room.workspace
            .update_in(room.cx, |it, window, cx| it.show_agent_chat(0, window, cx));
        room.cx.run_until_parked();
    };
    show_first(&mut room);

    let first = room.edit_in_new(EDIT);
    room.until(ChatState::Over);
    let (_, asked) = room.asked_over().unwrap();
    let was = "went to https://a.example/v1, paid by the key Work.";
    let now = "to your own account with The fake.";
    assert!(asked.contains(was) && asked.ends_with(now), "{asked}");
    room.answer("ssh-no");
    room.lasts(Duration::from_millis(300));
    let problem = room.problem();
    assert!(problem.starts_with("The chat was not copied"), "{problem}");
    assert!(room.chat(|it| it.session().is_none()).unwrap());
    assert_eq!(room.written(), "second\u{fffd} @a.txt");
    // Asked again, and only then it is made.
    room.click("agent-start-again");
    room.until(ChatState::Over);
    room.answer("ssh-yes");
    room.until(ChatState::Ready);
    assert_eq!(room.said_lines(), ["> first", "one"]);
    assert_eq!(room.written(), "second\u{fffd} @a.txt");

    // With the same nothing is asked, whatever is chosen for the agent.
    room.panel = first;
    room.choose_provider(Some(&id));
    room.choose_provider(None);
    show_first(&mut room);
    room.edit_in_new(EDIT);
    room.until(ChatState::Ready);
    assert_eq!(room.asked_over(), None);
    assert_eq!(room.paid_by().as_deref(), Some("Key: Work"));

    // Of the whole too, and nothing is in the box to speak of.
    change_options("fake", &mut room, |it| it.accepted_before.clear());
    show_first(&mut room);
    room.cx.dispatch_action(CopyAgentChat);
    room.panel = room.panels().pop().unwrap();
    room.until(ChatState::Over);
    let (_, asked) = room.asked_over().unwrap();
    assert!(asked.contains("The fake sends all of it, with"), "{asked}");
    room.answer("ssh-no");
    let problem = room.problem();
    let kept = "to be asked again. The other chat is as it was.";
    assert!(problem.ends_with(kept), "{problem}");
    remove_machine(&room.folder.0);
}

/// The agent does it so, and the copy fails for that.
fn fails(how: &str, why: &str, cx: &mut TestAppContext) {
    let args = format!("--fork={how}");
    let mut room = open_past(&format!("fails-{how}"), &script(""), &[&args], cx);
    let first = room.edit_in_new(EDIT);
    room.until(ChatState::Over);
    let problem = room.problem();
    assert!(problem.contains(why), "{problem}");
    let kept = "Your text is in the box, and the other chat is as it was.";
    assert!(problem.ends_with(kept), "{problem}");
    assert!(room.said_lines().is_empty() && !room.is_drawn_now(NOTE));
    assert_eq!(room.written(), "second\u{fffd} @a.txt");
    // The same again, and not an empty chat that says nothing of it.
    let before = room.chat(|it| it.number).unwrap();
    room.click("agent-start-again");
    room.until_chat("another", |it| {
        it.number > before && it.state() == ChatState::Over
    });
    assert_eq!(room.problem(), problem);
    // Left, it is there for another agent, or a new chat.
    room.cx.executor().advance_clock(HALF_SECOND);
    room.click("agent-leave");
    assert_eq!((room.state(), room.panels().len()), (None, 2));
    assert_eq!(room.written(), "second\u{fffd} @a.txt");
    room.panel = first;
    assert_eq!(room.state(), Some(ChatState::Ready));
    assert_eq!(room.said_lines().len(), 4);
}

#[gpui::test]
fn a_copy_that_is_refused_loses_nothing(cx: &mut TestAppContext) {
    fails(
        "refuse",
        "The fake did not copy the chat up to your message.",
        cx,
    );
}

#[gpui::test]
fn a_copy_of_the_whole_is_not_taken_for_one_up_to_the_message(cx: &mut TestAppContext) {
    fails(
        "all",
        "the agent did not copy the chat up to the message",
        cx,
    );
}

#[gpui::test]
fn an_agent_at_work_goes_on_and_the_question_says_so(cx: &mut TestAppContext) {
    let mut room = open_past("work", &script(""), &["--fork=cut"], cx);
    room.click("agent-prompt");
    room.send("ask {\"toolCallId\": \"t\", \"title\": \"Run it\"}\nsay done");
    room.until_chat("the question", |it| it.waiting() == 1);
    room.cx.run_until_parked();
    // Not the one that it is at, which has nothing after it either.
    assert!(room.has_button(EDIT) && !room.has_button(4));
    room.click_edit(EDIT);
    let (_, asked) = room.asked_over().unwrap();
    assert!(
        asked.contains("stays as it is. It still waits for your answer."),
        "{asked}"
    );
    room.answer("ssh-no");
    let first = room.edit_in_new(EDIT);
    room.until(ChatState::Ready);
    assert_eq!(room.said_lines(), ["> first", "one"]);
    room.panel = first;
    assert_eq!(room.chat(Chat::waiting), Some(1));
    assert_eq!(room.state(), Some(ChatState::Working));
}

#[gpui::test]
fn the_question_says_that_the_agent_is_at_work(cx: &mut TestAppContext) {
    let mut room = open_past("busy", &script(""), &["--fork=cut"], cx);
    room.click("agent-prompt");
    room.send("hold");
    room.until(ChatState::Working);
    room.click_edit(EDIT);
    let (_, asked) = room.asked_over().unwrap();
    let said = "stays as it is. The fake is at work in it, and goes on.";
    assert!(asked.contains(said), "{asked}");
}

#[gpui::test]
fn the_button_is_reached_with_the_keyboard(cx: &mut TestAppContext) {
    let mut room = open_past("keys", &script(""), &["--fork=cut"], cx);
    room.click("agent-prompt");
    room.cx.dispatch_action(xm_editor::MoveToBufferStart);
    room.cx.run_until_parked();
    let chosen = |room: &mut Room| {
        room.panel
            .read_with(room.cx, |it, _| it.messages.things.chosen_id())
    };
    assert_eq!(chosen(&mut room).as_deref(), Some("agent-edit-2"));
    room.cx.simulate_keystrokes("up");
    assert_eq!(chosen(&mut room).as_deref(), Some("agent-edit-0"));
    room.cx.simulate_keystrokes("down");
    room.cx.executor().advance_clock(HALF_SECOND);
    room.cx.simulate_keystrokes("enter");
    let keystroke = gpui::Keystroke::parse("enter").unwrap();
    room.cx.simulate_event(gpui::KeyUpEvent { keystroke });
    assert!(room.asked_over().is_some());
    // Not twice.
    room.panel.update_in(room.cx, |it, window, cx| {
        it.ask_to_edit(2, window, cx);
    });
    room.answer("ssh-no");
    assert_eq!(room.asked_over(), None);
}

#[gpui::test]
fn the_folder_is_asked_about_as_for_any_new_chat(cx: &mut TestAppContext) {
    let mut room = open_past("trust", &script(""), &["--fork=cut"], cx);
    room.click_edit(EDIT);
    // Meanwhile the user takes it back: the agent of the first is ended with it.
    let trusted = TrustedFolders::new(Some(&room.sessions.0));
    let folder = RealFolder::of(&room.work()).unwrap();
    trusted.forget(folder.path()).unwrap();
    room.answer("ssh-yes");
    room.panel = room.panels().pop().unwrap();
    assert_eq!(room.state(), Some(ChatState::Asking));
    assert_eq!(room.written(), "second\u{fffd} @a.txt");
    room.answer("ssh-no");
    assert_eq!(room.state(), None);
    assert_eq!(room.written(), "second\u{fffd} @a.txt");
}

#[gpui::test]
fn a_chat_that_was_left_meanwhile_is_not_edited(cx: &mut TestAppContext) {
    let mut room = open_past("left", &script(""), &["--fork=cut"], cx);
    room.click_edit(EDIT);
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.leave(cx));
    room.answer("ssh-yes");
    assert_eq!((room.panels().len(), room.state()), (1, None));
}

/// Though the same was said in it.
#[gpui::test]
fn a_chat_in_the_place_of_the_one_that_was_asked_about_is_not_edited(cx: &mut TestAppContext) {
    let mut room = open_past("other", &script(""), &["--fork=cut"], cx);
    room.click_edit(EDIT);
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| {
        let agent = it.chat().unwrap().agent.clone();
        it.start(agent, Aim::Past, cx);
    });
    room.until_chat("the list", |it| it.past_rows().len() == 1);
    // It is not opened twice, so the first one has to be over.
    let workspace = room.workspace.clone();
    crate::tests::wait_until(&workspace, "its end", room.cx, &|cx| {
        !chat.read_with(cx, |it, _| it.has_leaving())
    });
    chat.update(room.cx, |it, cx| it.open_past(0, cx));
    room.until(ChatState::Ready);
    room.answer("ssh-yes");
    assert_eq!(room.panels().len(), 1);
}

#[gpui::test]
fn nothing_is_edited_with_an_agent_that_is_gone(cx: &mut TestAppContext) {
    let mut room = open_past("gone", &script(""), &["--fork=cut"], cx);
    room.click_edit(EDIT);
    room.agent_goes();
    room.lasts(Duration::from_secs(2));
    room.answer("ssh-yes");
    assert_eq!(room.panels().len(), 1);
    assert!(!room.can_edit(EDIT) && !room.can_copy());
}

#[gpui::test]
fn what_is_written_in_another_place_is_left_alone(cx: &mut TestAppContext) {
    let mut room = open_past("draft", &script(""), &["--fork=cut"], cx);
    let draft = room.workspace.update_in(room.cx, |it, window, cx| {
        let chats = it.agent_chats.clone().unwrap();
        chats.update(cx, |it, cx| it.add(window, cx))
    });
    draft.update(room.cx, |it, cx| {
        let document = it.prompt.read(cx).document().clone();
        document.update(cx, |it, cx| it.reload("a draft", cx));
    });
    room.edit_in_new(EDIT);
    assert_eq!(room.panels().len(), 3);
    assert_eq!(room.written(), "second\u{fffd} @a.txt");
    room.until(ChatState::Ready);
    // One in which nothing is written is taken.
    let empty = room.workspace.update_in(room.cx, |it, window, cx| {
        let chats = it.agent_chats.clone().unwrap();
        chats.update(cx, |it, cx| it.add(window, cx))
    });
    room.workspace
        .update_in(room.cx, |it, window, cx| it.show_agent_chat(0, window, cx));
    room.edit_in_new(EDIT);
    assert_eq!((room.panels().len(), &room.panel), (4, &empty));
    room.panel = draft;
    assert_eq!(room.written(), "a draft");
}

/// Another option is not left as it was asked for: the model has a mode of its own.
#[gpui::test]
fn a_mode_that_the_model_changes_is_asked_for_again(cx: &mut TestAppContext) {
    let options = [[mode("ask"), model("Small")], [mode("plan"), model("Big")]];
    let options = [&options[0][..], &options[1]];
    let then = format!("--then={}", json!([mode("ask")]));
    let mut room = open_chosen("twice", options, &["--fork=cut", &then], cx);
    room.edit_in_new(EDIT);
    room.until(ChatState::Ready);
    let all = "Mode: Plan, Model: Big";
    assert_eq!(room.chosen_there(), (all.into(), String::new()));
    assert!(!room.is_drawn_now("agent-option-news"));
}

fn notice(title: &str) -> Value {
    json!({"sessionUpdate": "notice", "severity": "warning", "title": title})
}

impl Room<'_> {
    /// What is said to be as in the other chat again, and which entry that is over.
    pub(super) fn set_back(&mut self) -> Option<(String, Option<usize>)> {
        self.cx.run_until_parked();
        let said = self.chat(|it| {
            let said = super::super::edit::set_back_in_words(it)?;
            let said: Vec<_> = said.iter().map(|it| it.0.to_string()).collect();
            Some((said.join(" "), it.set_back()?.1))
        });
        let said = said.flatten();
        assert_eq!(self.is_drawn_now(BACK), said.is_some());
        said
    }

    /// Whether the line of that is right after the message or notice with this number.
    fn is_after(&mut self, name: &'static str) -> bool {
        let [line, other] = [BACK, name].map(|it| self.cx.debug_bounds(it).unwrap());
        (line.top() - other.bottom()).abs() < px(20.0) && line.top() >= other.bottom()
    }
}

/// The agent begins the copy with another model, and warns of that.
#[gpui::test]
fn what_was_set_back_is_said_after_what_the_agent_warned_of(cx: &mut TestAppContext) {
    let options = [[mode("ask"), model("Small")], [mode("plan"), model("Big")]];
    let options = [&options[0][..], &options[1]];
    let mut room = open_chosen("back", options, &["--fork=warn"], cx);
    assert_eq!(room.set_back(), None);
    room.edit_in_new(EDIT);
    room.until(ChatState::Ready);
    let said = "As in the other chat again: Mode Plan, Model Big.";
    assert_eq!(room.set_back(), Some((said.into(), None)));
    assert!(room.is_after("agent-message-2-0"));
    // It warns again, late: that is not the last word either.
    room.panel.update(room.cx, |it, cx| {
        it.chat.read(cx).have_said("a-fork", &notice("Late"));
    });
    room.until_chat("the notice", |it| {
        it.session().unwrap().conversation().entries().len() == 4
    });
    assert_eq!(room.set_back(), Some((said.into(), None)));
    assert!(room.is_after("agent-message-3-0"));
    // What the user takes in place of it is not said to be so.
    let choose = |room: &mut Room, value: &'static str| {
        room.panel.update(room.cx, |it, cx| {
            it.chat.update(cx, |it, cx| {
                let chat = it.chat().unwrap();
                let id = chat.options().unwrap().iter().nth(1).unwrap().id.clone();
                it.set_option(chat.number, &id, value, cx);
            });
        });
        room.cx.run_until_parked();
        room.until_chat("the model", |it| {
            let model = it.options().unwrap().iter().nth(1).unwrap();
            model.current == value
        });
    };
    choose(&mut room, "Small");
    let mode = "As in the other chat again: Mode Plan.";
    assert_eq!(room.set_back(), Some((mode.into(), None)));
    choose(&mut room, "Big");
    // Once something is sent it is over that, as it was then, whatever comes.
    room.cx.executor().advance_clock(HALF_SECOND);
    room.click("agent-prompt");
    room.cx.simulate_keystrokes("cmd-a");
    room.run(update(&notice("Later")).trim());
    assert_eq!(room.set_back(), Some((said.into(), Some(4))));
    assert!(room.is_after("agent-message-3-0"));
    choose(&mut room, "Small");
    assert_eq!(room.set_back(), Some((said.into(), Some(4))));
}

#[gpui::test]
fn nothing_is_said_to_be_set_back_if_all_was_as_before(cx: &mut TestAppContext) {
    let same = [mode("ask"), model("Small")];
    let mut room = open_chosen("back-same", [&same[..], &same], &["--fork=warn"], cx);
    room.edit_in_new(EDIT);
    room.until(ChatState::Ready);
    assert_eq!(room.set_back(), None);
}

#[gpui::test]
fn what_could_not_be_set_back_is_only_said_as_such(cx: &mut TestAppContext) {
    let [low, high] = ["Small", "Big"].map(|now| {
        let mut effort = model(now);
        (effort["id"], effort["name"]) = ("effort".into(), "Effort".into());
        effort
    });
    let options = [
        [mode("ask"), model("Small"), low],
        [mode("plan"), model("Big"), high],
    ];
    let options = [&options[0][..], &options[1]];
    // Each of the others changes the mode again.
    let then = format!("--then={}", json!([mode("ask")]));
    let mut room = open_chosen("back-other", options, &["--fork=all", &then], cx);
    // All of the chat.
    room.cx.executor().advance_clock(HALF_SECOND);
    room.copy_to_new();
    room.until(ChatState::Ready);
    let said = "As in the other chat again: Model Big, Effort Big.";
    assert_eq!(room.set_back(), Some((said.into(), None)));
    let other = "Not as in the other chat: Mode is Ask here, and was Plan there.";
    assert_eq!(room.chosen_there().1, other);
}

/// Nor is it asked for without end, and it is said until the user chooses it.
#[gpui::test]
fn a_mode_that_does_not_stay_is_said_until_the_user_chooses_it(cx: &mut TestAppContext) {
    let mut effort = [model("Small"), model("Big")];
    for it in &mut effort {
        it["id"] = "effort".into();
        it["name"] = "Effort".into();
    }
    let [low, high] = effort;
    let options = [
        &[mode("ask"), model("Small"), low][..],
        &[mode("plan"), model("Big"), high],
    ];
    let then = format!("--then={}", json!([mode("ask")]));
    let mut room = open_chosen("ignored", options, &["--fork=cut", &then], cx);
    room.edit_in_new(EDIT);
    room.until(ChatState::Ready);
    let said = "Not as in the other chat: Mode is Ask here, and was Plan there.";
    let now = |mode: &str| format!("Mode: {mode}, Model: Big, Effort: Big");
    assert_eq!(room.chosen_there(), (now("Ask"), said.into()));
    room.panel.update(room.cx, |it, cx| {
        it.chat.update(cx, |it, cx| {
            let chat = it.chat().unwrap();
            let id = chat.options().unwrap().iter().next().unwrap().id.clone();
            it.set_option(chat.number, &id, "plan", cx);
        });
    });
    room.until_chat("the mode", |it| it.not_as_before().is_empty());
    assert_eq!(room.chosen_there(), (now("Plan"), String::new()));
}

#[gpui::test]
fn what_was_sent_from_here_comes_back_with_its_pictures(cx: &mut TestAppContext) {
    let mut room = open_chat("edit-live", &["--fork=cut", "--pictures"], cx);
    let answer = |id: &str| {
        let anchor = json!({"type": "agent_message", "messageId": id, "position": "after"});
        let place = json!({"sessionUpdate": "cursor_update", "cursorId": id,
            "capabilities": {"fork": {}}, "anchor": anchor});
        said("agent", id, "yes") + update(&place).trim()
    };
    let first = answer("m0");
    room.paste_png(30);
    room.run(&first);
    assert!(room.has_button(FIRST));
    room.run(&answer("m1"));
    // It is in the margin, where the text is not.
    assert!(room.has_button(EDIT));
    room.click("agent-prompt");
    // Narrow too.
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.resize(px(220.0));
        cx.notify();
    });
    room.panel.update(room.cx, |it, cx| {
        let list = it.messages.list();
        list.scroll_to(gpui::ListOffset::default());
        cx.notify();
    });
    room.cx.run_until_parked();
    room.edit_in_new(FIRST);
    room.until(ChatState::Ready);
    assert_eq!(
        (room.written(), room.widths()),
        (first, [vec![30], Vec::new()])
    );
}

#[gpui::test]
fn the_button_is_beside_the_text_in_a_narrow_panel(cx: &mut TestAppContext) {
    let mut room = open_past("narrow", &script(""), &["--fork=cut"], cx);
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.resize(px(220.0));
        cx.notify();
    });
    room.cx.run_until_parked();
    let list = room.cx.debug_bounds("agent-messages").unwrap();
    assert!(list.size.width <= px(220.0), "{list:?}");
    for entry in [FIRST, EDIT] {
        assert!(room.has_button(entry));
        let [message, button] = of_entry(entry).map(|it| room.cx.debug_bounds(it).unwrap());
        // Over it is who wrote it, in one line.
        assert!(button.bottom() <= message.bottom() && button.right() <= list.right());
    }
}

/// Else it would be the only one with a button, and nobody would know why.
#[gpui::test]
fn the_only_message_is_edited_once_the_agent_shows_that_it_can_copy(cx: &mut TestAppContext) {
    let mut room = open_chat("edit-alone", &["--fork=cut"], cx);
    room.run(&said("agent", "m0", "yes"));
    assert!(!room.has_button(FIRST));
    // The agent can say it after its answer, with nothing else.
    let tell = |room: &mut Room, can: Value| {
        let revision = |it: &Chat| it.session().unwrap().conversation().places_revision();
        let before = room.chat(revision).unwrap();
        let anchor = json!({"type": "agent_message", "messageId": "m0", "position": "after"});
        let place = json!({"sessionUpdate": "cursor_update", "cursorId": "m0",
            "capabilities": can, "anchor": anchor});
        let told = json!({"method": "session/update",
            "params": {"sessionId": "fake-1", "update": place}});
        room.chat(|it| {
            let agent = it.sessions().unwrap().agent();
            agent.request("_tell", told, |_| {});
        });
        room.until_chat("the place", |it| revision(it) > before);
        room.cx.run_until_parked();
    };
    // Drawn by that alone: the pointer does not move, nor anything else.
    let is_drawn = |room: &mut Room| room.cx.debug_bounds(of_entry(FIRST)[1]).is_some();
    tell(&mut room, json!({"fork": {}}));
    assert!(is_drawn(&mut room) && room.has_button(FIRST));
    // It may take it back.
    tell(&mut room, json!({}));
    assert!(!room.has_button(FIRST));
    tell(&mut room, json!({"fork": {}}));
    // Also while the next is answered, which has none.
    room.click("agent-prompt");
    room.send("hold");
    room.until(ChatState::Working);
    assert!(room.has_button(FIRST) && !room.has_button(EDIT));
    room.edit_in_new(FIRST);
    assert_eq!(room.written(), said("agent", "m0", "yes").trim());
    room.until(ChatState::Ready);
    assert!(room.said_lines().is_empty());
}

/// Stop comes first, as for the others.
#[gpui::test]
fn the_only_message_is_not_edited_while_it_is_answered(cx: &mut TestAppContext) {
    let mut room = open_chat("edit-answered", &["--fork=cut"], cx);
    let anchor = json!({"type": "agent_message", "messageId": "m0", "position": "after"});
    let place = json!({"sessionUpdate": "cursor_update", "cursorId": "m0",
        "capabilities": {"fork": {}}, "anchor": anchor});
    room.send(&(said("agent", "m0", "yes") + &update(&place) + "hold"));
    room.until_chat("the place", |it| {
        it.session()
            .is_some_and(|it| it.conversation().places_revision() == 1)
    });
    assert!(!room.has_button(FIRST));
    room.stop_it();
    room.until(ChatState::Ready);
    assert!(room.has_button(FIRST));
}

#[gpui::test]
fn a_whole_chat_is_copied_to_a_new_one_and_the_old_one_stays(cx: &mut TestAppContext) {
    let options = [&[mode("ask")][..], &[mode("plan")]];
    let mut room = open_chosen("copy", options, &["--fork=all"], cx);
    let old = ["> first", "one", "> second\u{202e} @a.txt", "two"];
    room.cx.simulate_input("not sent");
    let first = room.copy_to_new();
    assert!(room.is_in_box() && room.is_drawn_now(NOTE));
    room.until(ChatState::Ready);
    assert_eq!(room.said_lines(), old);
    assert_eq!(
        (room.name(), room.written()),
        ("Fix it #2".into(), "".into())
    );
    assert_eq!(room.chosen_there(), ("Mode: Plan".into(), String::new()));
    let panels = room.panels();
    assert!(panels.len() == 2 && panels[0] == first);
    room.panel = first;
    assert_eq!(
        (room.name(), room.written()),
        ("Fix it".into(), "not sent".into())
    );
    // What changed its mode is there too.
    assert_eq!(room.said_lines()[..4], old);
}

#[gpui::test]
fn a_chat_is_not_copied_while_anything_goes_on_in_it(cx: &mut TestAppContext) {
    let mut room = open_past("busy-copy", &script(""), &["--fork=all"], cx);
    assert!(room.can_copy());
    room.click("agent-prompt");
    room.send("ask {\"toolCallId\": \"t\", \"title\": \"Run it\"}\nhold");
    room.until_chat("the question", |it| it.waiting() == 1);
    assert!(!room.can_copy());
    // The window of the dock has the command always.
    room.workspace
        .update_in(room.cx, |it, window, cx| it.copy_agent_chat(window, cx));
    assert_eq!(room.panels().len(), 1);
    let said = room.cx.update(|_, cx| {
        let center = crate::notifications::NotificationCenter::global(cx);
        let shown = center.read(cx).shown();
        shown.map(|it| it.1.text.to_string()).collect::<String>()
    });
    assert!(said.starts_with("The chat was not copied"), "{said}");
}

#[gpui::test]
fn a_chat_with_a_subagent_at_work_is_not_copied(cx: &mut TestAppContext) {
    let mut room = open_past("child-copy", &script(""), &["--fork=all"], cx);
    let child = json!({"sessionUpdate": "subagent_update", "sessionId": "helper",
        "state": {"state": "running"}});
    room.click("agent-prompt");
    room.run(update(&child).trim());
    assert!(room.chat(Chat::has_subagents_at_work).unwrap());
    assert!(!room.can_copy());
}

#[gpui::test]
fn nothing_is_copied_with_an_agent_that_cannot(cx: &mut TestAppContext) {
    let mut room = open_past("copy-cannot", &script(""), &[], cx);
    assert!(!room.can_copy());
}

#[gpui::test]
fn nothing_is_copied_without_a_word_said(cx: &mut TestAppContext) {
    let mut room = open("edit-empty", &["--fork=all"], cx);
    assert!(!room.can_copy());
    room.trust();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    assert!(!room.can_copy());
}

/// The agent does it so, and the copy fails for that.
fn copy_fails(how: &str, more: &str, why: &str, cx: &mut TestAppContext) {
    let args = format!("--fork={how}");
    let mut room = open_past(&format!("copy-{how}"), &script(more), &[&args], cx);
    let first = room.copy_to_new();
    room.until(ChatState::Over);
    let problem = room.problem();
    assert!(problem.contains(why), "{problem}");
    let kept = " The other chat is as it was.";
    assert!(
        problem.ends_with(kept) && !problem.contains("box"),
        "{problem}"
    );
    assert!(room.said_lines().is_empty());
    room.panel = first;
    assert_eq!(room.said_lines().len(), 4);
    assert_eq!(room.state(), Some(ChatState::Ready));
}

#[gpui::test]
fn a_whole_copy_that_is_refused_says_so(cx: &mut TestAppContext) {
    copy_fails("refuse", "", "The fake did not copy the chat.", cx);
}

#[gpui::test]
fn a_copy_that_lacks_what_was_said_is_not_taken_for_the_whole(cx: &mut TestAppContext) {
    // The agent has a wrong place for the end.
    let anchor = json!({"type": "agent_message", "messageId": "m1", "position": "after"});
    let end = update(&json!({"sessionUpdate": "cursor_update", "cursorId": "1",
        "capabilities": {"fork": {}}, "anchor": anchor}));
    copy_fails(
        "cut",
        &end,
        "did not copy all that you said in the chat",
        cx,
    );
}
