//! The commands of the agent, in the list over the prompt.

use serde_json::{Value, json};
use xm_agents::{Content, EntryKind};

use super::*;

const HALF_SECOND: Duration = Duration::from_millis(500);

fn command(name: &str, hint: Option<&str>) -> Value {
    let input = hint.map(|it| json!({"hint": it}));
    json!({"name": name, "description": format!("What {name} does"), "input": input})
}

/// What the agent has at first: one takes something.
fn some() -> [Value; 4] {
    [
        command("web", Some("what to look for")),
        command("review", None),
        command("rename", None),
        command("test", None),
    ]
}

fn told(commands: &[Value]) -> String {
    let update =
        json!({"sessionUpdate": "available_commands_update", "availableCommands": commands});
    format!("update {update}")
}

/// A chat whose agent has these commands. Two tests must not have the same name.
fn open_with<'a>(name: &str, commands: &[Value], cx: &'a mut TestAppContext) -> Room<'a> {
    let mut room = open_chat(&format!("commands-{name}"), &[], cx);
    room.tell(commands);
    room.pass_time();
    room
}

impl Room<'_> {
    /// The agent says that it has these commands. The prompt stays as it is.
    pub(super) fn tell(&mut self, commands: &[Value]) {
        self.say_and_leave(&told(commands));
        self.until(ChatState::Ready);
        self.cx.run_until_parked();
    }

    pub(super) fn pass_time(&mut self) {
        self.cx.executor().advance_clock(HALF_SECOND);
        self.cx.run_until_parked();
    }

    /// The commands in the list, with the one that Enter writes in brackets.
    fn offered(&mut self) -> String {
        self.cx.run_until_parked();
        let is_drawn = self.cx.debug_bounds("agent-commands").is_some();
        let offered = self.panel.read_with(self.cx, |it, _| it.commands.read());
        assert!(offered.is_empty() || is_drawn);
        offered
    }

    fn type_keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    /// Writes this in place of all there is, and returns what is offered.
    pub(super) fn write(&mut self, text: &str) -> String {
        self.type_keys("cmd-a backspace");
        self.cx.simulate_input(text);
        self.offered()
    }

    /// Enter as it is pressed: it is up again after.
    pub(super) fn enter(&mut self) {
        self.type_keys("enter");
        self.cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
    }

    /// Whether what is written goes to the agent with Enter, and what is.
    fn sends(&mut self, text: &str) {
        self.enter();
        assert_eq!(self.written(), "");
        self.until(ChatState::Ready);
        let sent = self.chat(|it| {
            let entries = it.session().unwrap().conversation().entries();
            let mut sent = entries.iter().rev().filter_map(|it| match it.kind() {
                EntryKind::Message(it) if it.sent => Some(it.content.clone()),
                _ => None,
            });
            sent.next()
        });
        assert_eq!(sent.flatten(), Some(vec![Content::Text(text.into())]));
    }
}

#[gpui::test]
fn a_command_is_written_by_enter_and_sent_by_the_next(cx: &mut TestAppContext) {
    let mut room = open_with("written", &some(), cx);
    assert_eq!(room.write("/"), "[web] review rename test");
    // Those that start with it come first.
    assert_eq!(room.write("/E"), "[web] review rename test");
    assert_eq!(room.write("/re"), "[review] rename");
    room.type_keys("down down");
    assert_eq!(room.offered(), "review [rename]");
    room.type_keys("up up down");
    // Held on, it sends nothing.
    room.type_keys("enter enter enter");
    assert_eq!(
        (room.written(), room.offered()),
        ("/rename".into(), String::new())
    );
    room.pass_time();
    room.type_keys("enter");
    assert_eq!(room.written(), "/rename");
    room.cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").unwrap(),
    });
    room.sends("/rename");

    // Tab does the same, and undo gives back what was written, and the list: Enter does not send it.
    room.write("/rev");
    room.type_keys("tab");
    assert_eq!(
        (room.written(), room.offered()),
        ("/review".into(), String::new())
    );
    room.type_keys("cmd-z");
    assert_eq!(
        (room.written(), room.offered()),
        ("/rev".into(), "[review]".into())
    );
    room.enter();
    assert_eq!(
        (room.written(), room.state()),
        ("/review".into(), Some(ChatState::Ready))
    );
    // What it is for stays after it, also when it is written in the middle.
    room.write("/we now");
    room.type_keys("left left left left");
    assert_eq!(room.offered(), "", "the cursor only went there");
    room.cx.simulate_input("b");
    assert_eq!(room.offered(), "[web]");
    room.enter();
    assert_eq!(room.written(), "/web now");
    room.sends("/web now");
    // With the pointer, but not when another list has just come under it.
    room.write("/re");
    room.tell(&[command("remove", None), command("rename", None)]);
    room.click("agent-command-1");
    assert_eq!(room.written(), "/re");
    room.pass_time();
    room.click("agent-command-1");
    assert_eq!(
        (room.written(), room.state()),
        ("/rename".into(), Some(ChatState::Ready))
    );
}

#[gpui::test]
fn a_prompt_that_is_no_command_is_sent_as_it_is(cx: &mut TestAppContext) {
    let mut room = open_with("no-command", &some(), cx);
    for text in [
        "/usr/bin is full",
        "/ 2",
        "/nothing",
        "a /re",
        "see\u{a0}/re",
    ] {
        assert_eq!(room.write(text), "", "{text}");
        room.sends(text);
    }
    // Pasted with what is after it, or on another line.
    for text in ["/web is what I typed", "one\n/re"] {
        room.panel.update(room.cx, |it, cx| {
            it.prompt
                .update(cx, |it, cx| it.replace_selection(text, cx));
        });
        assert_eq!(room.offered(), "", "{text}");
        room.sends(text);
    }
    // Escape leaves what is written, and there is no list until the `/` is another.
    room.write("/");
    room.type_keys("escape");
    room.cx.simulate_input("r");
    assert_eq!(
        (room.written(), room.offered()),
        ("/r".into(), String::new())
    );
    room.write("/re");
    room.type_keys("escape");
    assert_eq!(
        (room.written(), room.offered()),
        ("/re".into(), String::new())
    );
    room.cx.simulate_input("n");
    assert_eq!(room.offered(), "");
    room.sends("/ren");
    // Nor when the cursor is back in it, or the keyboard.
    assert_eq!(room.write("/ren"), "[rename]");
    room.type_keys("left left left left");
    assert_eq!(room.offered(), "");
    room.type_keys("right");
    assert_eq!(room.offered(), "");
    room.write("/ren");
    room.panel
        .update_in(room.cx, |it, window, _| window.focus(&it.focus_handle));
    assert_eq!(room.offered(), "");
    room.click("agent-prompt");
    assert_eq!(room.offered(), "");
    room.sends("/ren");
    // A prompt that comes back, as it was refused, is to be sent again.
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| {
        it.unsent = Some(("/re".into(), Vec::new()));
        cx.notify();
    });
    assert_eq!(room.offered(), "");
    room.sends("/re");

    // Without a list the keys are those of the text.
    room.write("a\tb");
    room.type_keys("tab");
    assert!(room.written().len() > 3);
    room.write("ab");
    room.cx.simulate_keystrokes("shift-enter c up d");
    assert_eq!(room.written(), "adb\nc");
    room.type_keys("down e");
    assert!(room.written().contains('e') && room.written().starts_with("adb\n"));
}

#[gpui::test]
fn a_list_that_changes_under_the_keyboard_takes_and_sends_nothing(cx: &mut TestAppContext) {
    let mut room = open_with("changes", &some(), cx);
    room.write("/re");
    room.type_keys("down");
    // Another list comes under the finger, then none.
    room.tell(&[command("remove", None), command("rename", None)]);
    assert_eq!(room.offered(), "remove [rename]", "what was chosen stays");
    room.enter();
    assert_eq!(
        (room.written(), room.state()),
        ("/re".into(), Some(ChatState::Ready))
    );
    room.tell(&[]);
    assert_eq!(room.offered(), "");
    // Held from then on neither.
    room.type_keys("enter enter");
    room.pass_time();
    room.type_keys("enter");
    assert_eq!(
        (room.written(), room.state()),
        ("/re".into(), Some(ChatState::Ready))
    );
    // And one comes where none was.
    room.tell(&some());
    room.enter();
    assert_eq!(room.written(), "/re");
    room.pass_time();
    room.enter();
    assert_eq!(room.written(), "/review");
    // The same again is no change.
    room.write("/re");
    room.tell(&some());
    room.enter();
    assert_eq!(room.written(), "/review");
}

#[gpui::test]
fn a_command_is_written_as_it_is_shown_or_not_offered(cx: &mut TestAppContext) {
    let long = "n".repeat(80);
    let names = [
        "two words",
        "a\nb",
        "hid\u{200b}den",
        "",
        " ",
        "\u{202e}x",
        &"n".repeat(81),
        "a\u{a0}b",
        "same",
        "same",
        &long,
        "mcp:server/tool",
        "/slash",
        "A\u{f1}o",
    ];
    let commands: Vec<_> = names.iter().map(|it| command(it, None)).collect();
    let mut room = open_with("names", &commands, cx);
    let expected = format!("[same] {long} mcp:server/tool /slash A\u{f1}o");
    assert_eq!(room.write("/"), expected);
    let left_out = room.panel.read_with(room.cx, |it, _| it.commands.left_out);
    assert_eq!(left_out, [8, 1]);
    room.write("/mcp");
    room.enter();
    room.sends("/mcp:server/tool");
    room.write("/a\u{f1}");
    room.enter();
    assert_eq!(room.written(), "/A\u{f1}o");

    let many: Vec<_> = (0..500)
        .map(|it| command(&format!("c{it}"), None))
        .collect();
    room.tell(&many);
    room.pass_time();
    room.write("/");
    assert!(room.cx.debug_bounds("agent-command-99").is_some());
    assert!(room.cx.debug_bounds("agent-command-100").is_none());
    assert_eq!(room.write("/c377"), "[c377]");
    // What Enter writes is in view, also when it is far down now.
    room.tell(&[command("c377", None)]);
    room.write("/c");
    room.type_keys("down");
    room.tell(&many);
    assert!(room.offered().starts_with("[c0] c1 "));
}

#[gpui::test]
fn what_a_command_takes_is_said_and_never_sent(cx: &mut TestAppContext) {
    let hint = "agent-command-hint";
    let is_said = |room: &mut Room| {
        room.cx.run_until_parked();
        room.panel
            .update_in(room.cx, |it, window, cx| it.hint(window, cx).is_some())
    };
    let mut room = open_with("hint", &some(), cx);
    room.write("/we");
    assert!(room.cx.debug_bounds(hint).is_none());
    room.enter();
    assert_eq!(room.written(), "/web ");
    assert!(is_said(&mut room) && room.cx.debug_bounds(hint).is_some());
    room.cx.simulate_input("x");
    assert!(!is_said(&mut room));
    room.type_keys("backspace");
    assert!(is_said(&mut room));
    room.type_keys("escape");
    assert!(!is_said(&mut room));
    room.sends("/web ");
    room.write("/review ");
    assert!(!is_said(&mut room), "it takes nothing");
}

#[gpui::test]
fn the_list_is_there_while_the_agent_works_and_not_over_what_it_asks(cx: &mut TestAppContext) {
    let more = (0..40).map(|it| command(&format!("of-many-{it}"), None));
    let commands: Vec<_> = some().into_iter().chain(more).collect();
    let mut room = open_with("works", &commands, cx);
    let ask = json!({"toolCallId": "a", "title": "Go on"});
    room.say_and_leave(&format!("hold\nask {ask}\nhold\nexit"));
    room.until(ChatState::Working);
    // The next one is written meanwhile.
    room.write("/re");
    room.enter();
    assert_eq!(
        (room.written(), room.state()),
        ("/review".into(), Some(ChatState::Working))
    );
    assert_eq!(room.write("/re"), "[review] rename");
    room.write("/");
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.resize(px(220.0));
        cx.notify();
    });
    for height in [900.0, 420.0, 300.0] {
        room.cx.simulate_resize(gpui::size(px(1100.0), px(height)));
        room.cx.run_until_parked();
        let [list, prompt] =
            ["agent-commands", "agent-prompt"].map(|it| room.cx.debug_bounds(it).unwrap());
        assert!(
            list.top() >= px(0.0) && list.bottom() <= prompt.top(),
            "{list:?} {prompt:?}"
        );
    }
}

#[gpui::test]
fn a_question_and_the_end_close_the_list(cx: &mut TestAppContext) {
    let mut room = open_with("question", &some(), cx);
    let ask = json!({"toolCallId": "a", "title": "Go on"});
    room.write("/re");
    room.say_and_leave(&format!("ask {ask}\nexit"));
    let panel = room.panel.clone();
    wait_until(&room.workspace, "what it asks", room.cx, &|cx| {
        panel.read_with(cx, |it, _| it.question.is_some())
    });
    assert_eq!(room.offered(), "");
    room.enter();
    assert_eq!(
        (room.written(), room.chat(|it| it.asked().len())),
        ("/re".into(), Some(1))
    );
    // What a command takes is not said over it.
    room.write("/web ");
    let is_said = room
        .panel
        .update_in(room.cx, |it, window, cx| it.hint(window, cx).is_some());
    assert!(!is_said);
    // Who goes on writing has it again.
    room.write("/rev");
    assert_eq!(room.offered(), "[review]");
    room.pass_time();
    room.click("agent-answer-0");
    room.until(ChatState::Over);
    assert_eq!(room.offered(), "");
    assert_eq!(room.written(), "/rev");
    // Another session has said nothing yet.
    room.click("agent-start-again");
    room.until(ChatState::Ready);
    assert_eq!(room.write("/"), "");
}

#[gpui::test]
fn a_command_is_written_in_a_window_of_the_panel_too(cx: &mut TestAppContext) {
    let mut room = open_with("own-window", &some(), cx);
    room.click("secondary-dock-pop-out");
    let handle = *room.cx.windows().last().unwrap();
    let panel = room.panel.clone();
    let mut own = VisualTestContext::from_window(handle, room.cx);
    panel.update_in(&mut own, |it, window, cx| {
        window.focus(&it.prompt.focus_handle(cx));
    });
    own.simulate_input("/te");
    own.run_until_parked();
    assert!(own.debug_bounds("agent-command-0").is_some());
    own.simulate_keystrokes("enter");
    own.run_until_parked();
    assert_eq!(room.written(), "/test");
    assert_eq!(room.state(), Some(ChatState::Ready));
}

#[gpui::test]
fn the_best_for_what_is_written_is_first_and_a_whole_name_is_sent(cx: &mut TestAppContext) {
    let names = ["preview", "review-pr", "review", "rename"];
    let mut commands: Vec<_> = names.iter().map(|it| command(it, None)).collect();
    commands.push(command("compact", Some("what to keep")));
    let mut room = open_with("best", &commands, cx);
    assert_eq!(room.write("/re"), "[review-pr] review rename preview");
    // The rest, letter by letter: that very name is first.
    room.cx.simulate_input("view");
    assert_eq!(room.offered(), "[review] review-pr preview");
    // It is there already, so one Enter sends it, but not when the list is another just now.
    commands.push(command("review-all", None));
    room.tell(&commands);
    room.type_keys("enter enter");
    room.pass_time();
    room.type_keys("enter");
    assert_eq!(
        (room.written(), room.state()),
        ("/review".into(), Some(ChatState::Ready))
    );
    room.cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").unwrap(),
    });
    room.sends("/review");
    // One in other letters is written first, and one that takes something too.
    room.write("/REVIEW");
    room.enter();
    assert_eq!(room.written(), "/review");
    room.write("/compact");
    room.enter();
    assert_eq!(room.written(), "/compact ");
    room.sends("/compact ");
    // One that the user went to stays chosen when the agent gives another list, but not when they
    // write on.
    assert_eq!(room.write("/rev"), "[review-pr] review review-all preview");
    room.type_keys("down");
    commands.insert(0, command("revert", None));
    room.tell(&commands);
    let kept = "revert review-pr [review] review-all preview";
    assert_eq!(room.offered(), kept);
    room.type_keys("up");
    room.cx.simulate_input("iew");
    assert_eq!(room.offered(), "[review] review-pr review-all preview");
    // The best is chosen also when the agent gives it later.
    room.tell(&[command("review-pr", None)]);
    assert_eq!(room.write("/review"), "[review-pr]");
    room.tell(&commands);
    assert_eq!(room.offered(), "[review] review-pr review-all preview");
}

#[gpui::test]
fn a_command_that_does_something_else_now_is_not_sent_at_once(cx: &mut TestAppContext) {
    let takes = command("compact", Some("what to keep"));
    let mut room = open_with("another", &[takes], cx);
    room.write("/compact");
    let does = |what: &str| json!({"name": "compact", "description": what});
    // It takes nothing any more, and then it does something else.
    for now in [does("Makes it shorter"), does("Deletes everything")] {
        room.tell(&[now]);
        room.enter();
        assert_eq!(room.written(), "/compact");
        room.pass_time();
    }
    room.sends("/compact");
    // Of two that differ by their capitals, the one that is written.
    room.tell(&[command("Compact", None), command("compact", None)]);
    room.pass_time();
    assert_eq!(room.write("/compact"), "[compact] Compact");
}

#[gpui::test]
fn it_is_said_when_no_command_can_be_offered(cx: &mut TestAppContext) {
    let mut room = open_with("none", &[command("two words", None)], cx);
    let is_said = |room: &mut Room| {
        room.cx.run_until_parked();
        room.panel
            .read_with(room.cx, |it, _| it.commands.has_none_to_offer())
    };
    assert_eq!(room.write("/"), "");
    assert!(is_said(&mut room) && room.cx.debug_bounds("agent-commands-none").is_some());
    room.type_keys("escape");
    assert!(!is_said(&mut room));
    room.write("/t");
    assert!(!is_said(&mut room));
    room.sends("/t");
}
