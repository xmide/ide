//! What can be used in the conversation, with the keyboard (`agent_things.rs`).

use gpui::EntityInputHandler;
use serde_json::{Value, json};

use super::*;

const HALF_SECOND: Duration = Duration::from_millis(500);
const LINE: &str = "agent-things";

/// The line of a prompt that has the agent say this.
fn update(kind: &str, more: Value) -> String {
    let mut update = json!({"sessionUpdate": kind});
    update
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    format!("update {update}\n")
}

fn thought(text: &str) -> String {
    update(
        "agent_thought_chunk",
        json!({"content": {"type": "text", "text": text}}),
    )
}

fn says(text: &str) -> String {
    update(
        "agent_message_chunk",
        json!({"content": {"type": "text", "text": text}}),
    )
}

/// So many texts, each an entry of its own.
fn texts(count: usize) -> String {
    let one = |it: usize| {
        let text = format!(
            "Text {it}. {}",
            "It has `code` and *more* to read. ".repeat(12)
        );
        says(&text)
            + &update(
                "notice",
                json!({"severity": "info", "title": format!("n{it}")}),
            )
    };
    (0..count.div_ceil(2)).map(one).collect()
}

impl Room<'_> {
    fn thing(&mut self) -> Option<String> {
        self.cx.run_until_parked();
        self.panel
            .read_with(self.cx, |it, _| it.messages.things.chosen_id())
    }

    /// Lets half a second pass, and what is made of tools be made.
    fn go_by_things(&mut self) {
        for _ in 0..5 {
            self.cx.executor().advance_clock(HALF_SECOND / 5);
            self.cx.run_until_parked();
        }
    }

    /// Puts the keyboard in the box, and goes from there to the conversation.
    fn goes_in(&mut self) {
        self.click("agent-prompt");
        for _ in 0..2 {
            self.cx.dispatch_action(xm_editor::MoveToBufferStart);
        }
        self.cx.run_until_parked();
    }

    /// The key goes down, and not up.
    fn key_down(&mut self, key: &str, is_held: bool) {
        self.cx.simulate_event(KeyDownEvent {
            keystroke: gpui::Keystroke::parse(key).unwrap(),
            is_held,
        });
        self.cx.run_until_parked();
    }

    fn key_up(&mut self, key: &str) {
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        self.cx.simulate_event(gpui::KeyUpEvent { keystroke });
        self.cx.run_until_parked();
    }

    fn goes(&mut self, keys: &str) -> Option<String> {
        for key in keys.split(' ') {
            self.cx.simulate_keystrokes(key);
            self.key_up(key);
        }
        self.thing()
    }
}

#[gpui::test]
fn each_thing_is_reached_and_enter_does_what_a_click_does(cx: &mut TestAppContext) {
    let mut room = open_chat("things", &[], cx);
    std::fs::write(room.work().join("a.txt"), "one\nnew\n").unwrap();
    let steps: Vec<Value> = (0..20)
        .map(|it| json!({"content": format!("s{it}"), "priority": "medium", "status": "pending"}))
        .collect();
    let printed: String = (0..60).map(|it| format!("line {it}\n")).collect();
    let content = json!([
        {"type": "diff", "path": "a.txt", "oldText": "one\nold\n", "newText": "one\nnew\n"},
        {"type": "content", "content": {"type": "text", "text": printed}},
    ]);
    let tool = json!({"toolCallId": "t", "title": "t", "kind": "edit", "status": "completed",
        "content": content});
    let script = thought("why")
        + &update("plan", json!({"entries": steps}))
        + &update("tool_call", tool)
        + &says("Done.")
        + "hold";
    room.say_and_leave(&script);
    room.until_chat("its text", |it| {
        it.seen().unwrap().conversation().entries().len() == 5
    });
    room.go_by_things();
    let [thought, plan, file, fold] = [
        "agent-thought-1",
        "agent-plan-fold-2",
        "agent-file-3-0",
        "agent-fold-end-3-1",
    ]
    .map(|it| Some(it.to_owned()));
    // From the box, at its start only.
    room.click("agent-prompt");
    room.cx.simulate_input("draft");
    room.cx.dispatch_action(xm_editor::MoveToBufferStart);
    assert_eq!(room.thing(), None);
    room.cx.dispatch_action(xm_editor::MoveToBufferStart);
    assert_eq!(room.thing(), fold);
    assert!(room.is_drawn_now(LINE));
    // Not out of a word that is being composed.
    room.goes("escape");
    let prompt = room.panel.read_with(room.cx, |it, _| it.prompt.clone());
    prompt.update_in(room.cx, |it, window, cx| {
        it.replace_and_mark_text_in_range(Some(0..0), "ni", Some(0..0), window, cx);
    });
    room.cx.dispatch_action(xm_editor::MoveToBufferStart);
    assert_eq!(room.thing(), None);
    prompt.update_in(room.cx, |it, window, cx| {
        it.replace_text_in_range(Some(0..2), "", window, cx);
    });
    assert_eq!(room.written(), "draft");
    room.cx.dispatch_action(xm_editor::MoveToBufferStart);
    assert_eq!(room.thing(), fold);
    let up = [&file, &plan, &thought];
    for it in up {
        assert_eq!(room.goes("up"), *it);
    }
    // The line of the plan is over all of them, with the edited files on its right.
    let line = Some("agent-plan-line".to_owned());
    let edited = Some("agent-edited".to_owned());
    assert_eq!(room.goes("up"), edited);
    assert_eq!(room.goes("up"), line);
    assert_eq!(room.goes("up"), line);
    assert_eq!(room.goes("down"), edited);
    // From there to what is in view.
    assert_eq!(room.goes("down"), thought);
    assert_eq!(room.goes("home"), thought);
    assert_eq!(room.goes("end"), fold);
    assert_eq!(room.goes("down"), fold);
    assert_eq!(room.goes("shift-tab"), file);
    assert_eq!(room.goes("tab"), fold);

    // Enter and Space do what a click does, and nothing was written or sent.
    let rows = room.count_rows();
    assert_eq!(room.goes("home home space"), thought);
    assert_eq!(room.count_rows(), rows + 1);
    assert_eq!(room.goes("down enter"), plan);
    assert!(room.count_rows() > rows + 1);
    assert_eq!(room.goes("z a"), plan);
    assert_eq!(room.goes("down down enter"), fold);
    room.go_by_things();
    assert!(room.panel.read_with(room.cx, |it, _| {
        it.messages.tool(3).unwrap().parts[1].is_open
    }));
    assert_eq!(room.written(), "draft");
    // With another key they are for nobody.
    room.goes("up down");
    let before = room.thing();
    assert_eq!(
        room.goes("shift-up alt-up ctrl-home shift-enter alt-enter"),
        before
    );
    // One that is held uses nothing twice, also where macOS says that it is a new one.
    let rows = room.count_rows();
    room.goes("home home");
    room.key_down("enter", false);
    room.key_down("enter", false);
    room.key_down("enter", true);
    assert_eq!(room.count_rows(), rows);
    room.key_up("enter");
    room.key_up("enter");
    assert_eq!(room.count_rows(), rows - 1);
    // Nor what it did not go down on, or another one, or when it was let go in another program.
    let rows = room.count_rows();
    room.key_up("enter");
    room.key_down("enter", false);
    room.goes("tab shift-tab");
    room.key_up("enter");
    room.key_down("enter", false);
    room.cx.executor().advance_clock(HALF_SECOND * 5);
    room.key_up("enter");
    assert_eq!(room.count_rows(), rows);
    // However long it is held.
    room.key_down("enter", false);
    for _ in 0..6 {
        room.cx.executor().advance_clock(HALF_SECOND);
        room.key_down("enter", true);
    }
    room.key_up("enter");
    assert_eq!(room.count_rows(), rows + 1);
    room.goes("enter");
    room.key_down("escape", true);
    assert!(room.thing().is_some());
    // Escape goes back, and what is typed is for the box then.
    room.cx.simulate_keystrokes("escape");
    assert_eq!((room.thing(), room.is_drawn_now(LINE)), (None, false));
    room.cx.simulate_input("a ");
    assert_eq!(room.written(), "a draft");
    // The file is opened where the click opens it.
    room.goes_in();
    room.goes("home home");
    let mut all = std::iter::repeat_with(|| room.goes("down")).take(9);
    assert!(all.any(|it| it == file));
    // Held on, the key writes nothing in it.
    room.cx.update(|_, cx| {
        cx.bind_keys([KeyBinding::new("enter", xm_editor::Newline, Some("Editor"))]);
    });
    room.key_down("enter", false);
    room.key_down("enter", true);
    room.key_up("enter");
    let text = room.workspace.read_with(room.cx, |it, cx| {
        let editor = it.active_editor(cx)?;
        Some(editor.read(cx).buffer().text())
    });
    assert_eq!(text.as_deref(), Some("one\nnew\n"));
}

#[gpui::test]
fn the_choice_stays_while_the_agent_writes_and_the_view_too(cx: &mut TestAppContext) {
    let mut room = open_chat("things-stay", &[], cx);
    room.say_and_leave(&(thought("first") + &texts(30) + &thought("last")));
    room.until(ChatState::Ready);
    room.goes_in();
    let last = room.thing();
    assert_eq!(last.as_deref(), Some("agent-thought-32"));
    let at = |room: &mut Room| {
        room.cx.run_until_parked();
        room.panel
            .read_with(room.cx, |it, _| it.messages.things.drawn())
            .expect("it is in view")
    };
    let before = at(&mut room);
    room.say_and_leave(&texts(30));
    room.until(ChatState::Ready);
    assert_eq!((room.thing(), at(&mut room)), (last, before));
    // Far away: found and brought in view.
    assert_eq!(room.goes("up").as_deref(), Some("agent-thought-1"));
    let view = room
        .panel
        .read_with(room.cx, |it, _| it.messages.list().viewport_bounds());
    let its = room.cx.debug_bounds("agent-thought-1").unwrap();
    assert!(its.top() >= view.top() && its.bottom() <= view.bottom());

    // Out of view it is not used: Enter brings it back, and the next key begins at what is seen.
    let rows = room.count_rows();
    for (key, comes) in [("enter", "agent-thought-1"), ("up", "agent-thought-32")] {
        for _ in 0..20 {
            room.goes(if key == "up" { "pagedown" } else { "pageup" });
        }
        room.goes(if key == "up" {
            "pageup"
        } else {
            "pagedown pagedown pagedown"
        });
        assert_eq!(room.goes(key).as_deref(), Some(comes));
        assert_eq!(room.count_rows(), rows, "{key}");
    }
    assert_eq!(room.goes("up enter").as_deref(), Some("agent-thought-1"));
    assert_eq!(room.count_rows(), rows + 1);
    // Nor is it brought back when the user scrolls with the pointer, and then it is not used.
    let rows = room.count_rows();
    room.key_down("enter", false);
    room.scroll(-60.0);
    let drawn = |it: &AgentsPanel| it.messages.things.drawn();
    assert_eq!(room.panel.read_with(room.cx, |it, _| drawn(it)), None);
    room.key_up("enter");
    assert_eq!(room.count_rows(), rows);
    // The end was followed before, and is again.
    assert!(!room.is_at_end());
    room.goes("escape");
    assert!(room.is_at_end());
    room.say_and_leave(&texts(4));
    room.until(ChatState::Ready);
    assert!(room.is_at_end());
}

#[gpui::test]
fn one_that_was_never_drawn_is_brought_in_view(cx: &mut TestAppContext) {
    let mut room = open_chat("things-slow", &[], cx);
    room.say_and_leave(thought("first").trim_end());
    room.until(ChatState::Ready);
    room.goes_in();
    // As it is drawn now: GPUI still tells of what it drew before.
    let seen = |room: &mut Room, name: &str| {
        let is_it = room.thing().as_deref() == Some(name);
        let its = room
            .panel
            .read_with(room.cx, |it, _| it.messages.things.drawn());
        let view = room.cx.debug_bounds("agent-messages").unwrap();
        is_it && its.is_some_and(|it| it.0 >= view.top() && it.1 <= view.bottom())
    };
    assert!(seen(&mut room, "agent-thought-1"));
    // All there is was in view, and what comes is under it.
    room.say_and_leave(&(texts(40) + thought("last").trim_end()));
    room.until(ChatState::Ready);
    assert!(seen(&mut room, "agent-thought-1"));
    // The nearest that is under it.
    room.goes("down");
    // It is as far down as was never drawn.
    let last = room.thing().unwrap();
    assert!(
        last != "agent-thought-1" && seen(&mut room, &last),
        "{last}"
    );
    // The pointer selects text: nothing is chosen then.
    let text = room
        .panel
        .read_with(room.cx, |it, _| it.messages.list().viewport_bounds());
    room.cx.simulate_click(text.center(), Modifiers::default());
    assert_eq!((room.thing(), room.is_drawn_now(LINE)), (None, false));
}

#[gpui::test]
fn in_the_place_of_one_that_goes_the_nearest_is_chosen_and_not_used_at_once(
    cx: &mut TestAppContext,
) {
    let mut room = open_chat("things-gone", &[], cx);
    let plan = |count: usize| {
        let step =
            |it| json!({"content": format!("s{it}"), "priority": "low", "status": "pending"});
        update(
            "plan",
            json!({"entries": (0..count).map(step).collect::<Vec<_>>()}),
        )
    };
    let script = thought("why")
        + &plan(20)
        + "ask {\"toolCallId\": \"t\", \"title\": \"t\"}\n"
        + &plan(3)
        + "hold";
    room.say_until_waiting(&script, 1);
    room.goes_in();
    let id = room.chat(|it| it.asked()[0].id).unwrap();
    assert_eq!(room.goes("home home").as_deref(), Some("agent-thought-1"));
    assert_eq!(room.goes("down").as_deref(), Some("agent-plan-fold-2"));
    room.key_down("enter", false);
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.answer(id, 0, cx));
    room.until_chat("the shorter plan", |it| {
        let conversation = it.seen().unwrap().conversation();
        conversation
            .plan_of_turn()
            .is_some_and(|it| it.1.len() == 3)
    });
    assert_eq!(room.thing().as_deref(), Some("agent-thought-1"));
    let rows = room.count_rows();
    room.goes("enter");
    assert_eq!(room.count_rows(), rows);
    // Nor by the key that was down on the other.
    room.go_by_things();
    room.key_up("enter");
    assert_eq!(room.count_rows(), rows);
    room.goes("enter");
    assert_eq!(room.count_rows(), rows + 1);
    // The chat is left: nothing is chosen.
    room.leave_anyway();
    assert_eq!(room.thing(), None);
}

#[gpui::test]
fn no_key_answers_what_comes_meanwhile(cx: &mut TestAppContext) {
    let mut room = open_chat("things-asked", &[], cx);
    room.say_and_leave(&thought("why"));
    room.until(ChatState::Ready);
    room.goes_in();
    room.say_and_leave("ask {\"toolCallId\": \"t\", \"title\": \"Run it\"}");
    room.until_chat("its question", |it| it.waiting() == 1);
    room.go_by_things();
    let line = |room: &mut Room| room.cx.debug_bounds(LINE).unwrap().size.height;
    let high = line(&mut room);
    // Through all that there is, with each key.
    for key in [
        "down", "tab", "end", "enter", "space", "home", "up", "pageup", "y", "1",
    ] {
        room.goes(key);
        assert_eq!(room.waiting(), 1, "{key}");
        assert!(
            room.thing()
                .is_none_or(|it| it.starts_with("agent-thought")),
            "{key}"
        );
    }
    // Escape goes to the question, and answers nothing.
    room.cx.simulate_keystrokes("escape");
    let is_there = room.panel.update_in(room.cx, |it, window, _| {
        it.question_focus.is_focused(window)
    });
    assert!(is_there && high > px(30.0), "{high:?}");
    room.cx.simulate_keystrokes("escape enter");
    assert_eq!(room.waiting(), 1);
}

#[gpui::test]
fn a_picture_and_a_subagent_are_opened_and_left_again(cx: &mut TestAppContext) {
    let mut room = open_chat("things-opened", &[], cx);
    let child = json!({"sessionUpdate": "subagent_update", "sessionId": "a", "title": "a"});
    let to = json!({"sessionUpdate": "session_message", "messageId": "m",
        "senderSessionId": "fake-1", "recipientSessionId": "a",
        "content": [{"type": "text", "text": "Go"}]});
    let picture = pictures::message(&pictures::png(300, 100));
    room.show_pictures(&format!("update {child}\n{picture}update {to}\n"));
    // The command goes there too, from anywhere.
    room.cx.dispatch_action(crate::ShowAgentConversation);
    room.go_by_things();
    let heading = room.thing().unwrap();
    assert!(heading.starts_with("agent-heading-"), "{heading}");
    let picture = room.goes("up").unwrap();
    assert!(picture.starts_with("agent-picture-"), "{picture}");
    room.goes("enter");
    let is_large = |room: &mut Room| {
        room.cx.run_until_parked();
        room.panel
            .read_with(room.cx, |it, _| it.pictures.large.is_some())
    };
    assert!(is_large(&mut room));
    room.cx.simulate_keystrokes("escape");
    room.cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("escape").unwrap(),
    });
    // The keyboard is where it was.
    assert!(!is_large(&mut room));
    assert_eq!(room.thing(), Some(picture));
    let is_read = |room: &mut Room| {
        room.cx.run_until_parked();
        room.panel
            .read_with(room.cx, |it, _| it.messages.of().1.is_some())
    };
    assert_eq!(room.goes("down"), Some(heading));
    room.goes("enter");
    assert!(is_read(&mut room));
    // Escape goes to the chat then, as it did before.
    room.goes("down escape");
    assert!(!is_read(&mut room));
    assert_eq!(room.thing(), None);
}

#[gpui::test]
fn a_link_says_where_it_leads_before_it_is_opened(cx: &mut TestAppContext) {
    let mut room = open_chat("things-links", &[], cx);
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.resize(px(220.0));
        cx.notify();
    });
    let long = "Some words. ".repeat(200);
    let links = "See [one](https://one.example) and [**two** more words than a line has room \
                 for](HTTPS://two.example/a), not [this](file:///etc/hosts) or [that](run:me).";
    room.say_and_leave(says(&format!("{links} {long}{links}")).trim_end());
    room.until(ChatState::Ready);
    room.goes_in();
    let mut seen = Vec::new();
    for _ in 0..4 {
        let id = room.thing().unwrap();
        let (target, frame) = room.panel.read_with(room.cx, |it, _| {
            let things = &it.messages.things;
            (things.target(), things.drawn())
        });
        // All of it is in view, over the line that says where it leads.
        let (top, bottom) = frame.unwrap();
        let messages = room.cx.debug_bounds("agent-messages").unwrap();
        assert!(
            top >= messages.top() && bottom <= messages.bottom(),
            "{id}: {top} {bottom} {messages:?}"
        );
        assert!(room.cx.debug_bounds(LINE).unwrap().top() >= messages.bottom());
        seen.push((target.unwrap(), bottom - top > px(30.0)));
        room.goes("up");
    }
    let targets: Vec<_> = seen.iter().map(|it| it.0.as_str()).collect();
    let [one, two] = ["https://one.example/", "https://two.example/a"];
    assert_eq!(targets, [two, one, two, one]);
    // One that goes on in the next line is one.
    assert!(seen[0].1 && seen[2].1, "{seen:?}");
    assert_eq!(room.cx.opened_url(), None);
    room.goes("enter");
    assert_eq!(room.cx.opened_url().as_deref(), Some(one));
}

#[gpui::test]
fn what_grows_over_the_chosen_one_and_a_long_address_leave_all_in_view(cx: &mut TestAppContext) {
    let mut room = open_chat("things-grow", &["--pictures"], cx);
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.resize(px(220.0));
        cx.notify();
    });
    room.cx.simulate_resize(gpui::size(px(1200.0), px(700.0)));
    room.say_and_leave(&(thought("first") + says(&"Some words. ".repeat(200)).trim_end()));
    room.until(ChatState::Ready);
    room.goes_in();
    room.goes("home");
    // The picture is read once it is in view, and is higher then.
    let picture = pictures::message(&pictures::png(200, 200));
    room.say_and_leave(&(picture + thought("last").trim_end()));
    room.until(ChatState::Ready);
    assert_eq!(room.goes("end").as_deref(), Some("agent-thought-5"));
    room.settle_pictures();
    let is_whole = |room: &mut Room| {
        room.cx.run_until_parked();
        let view = room.cx.debug_bounds("agent-messages").unwrap();
        let things = |it: &AgentsPanel| it.messages.things.drawn();
        let its = room.panel.read_with(room.cx, |it, _| things(it));
        its.is_some_and(|it| it.0 >= view.top() && it.1 <= view.bottom())
    };
    assert!(is_whole(&mut room));

    let address = format!("https://one.example/{}", "a/".repeat(1000));
    room.say_and_leave(says(&format!("[It]({address})")).trim_end());
    room.until(ChatState::Ready);
    room.goes("end");
    assert!(is_whole(&mut room));
    let prompt = room.cx.debug_bounds("agent-prompt").unwrap();
    assert!(prompt.bottom() < px(700.0), "{prompt:?}");
    room.goes("enter");
    assert_eq!(room.cx.opened_url(), Some(address));
}

/// What macOS reads in another way than a browser, or shows in another way than it is.
#[test]
fn an_address_is_opened_as_a_browser_reads_it() {
    let address = |target: &str| crate::agent_things::address(target);
    for (target, opened) in [
        // macOS goes to two.example.
        (
            r"https://one.example\@two.example/",
            "https://one.example/@two.example/",
        ),
        ("https://one.exam\tple/\na", "https://one.example/a"),
        ("HTTPS://One.Example:443/A", "https://one.example/A"),
        ("https:one.example", "https://one.example/"),
        // The first letter is not a Latin one.
        (
            "https://\u{430}pple.example/",
            "https://xn--pple-43d.example/",
        ),
        ("https://one\u{3002}example/", "https://one.example/"),
        ("http://0x7f.1/", "http://127.0.0.1/"),
        (
            "https://[2001:DB8::1]:8443/a",
            "https://[2001:db8::1]:8443/a",
        ),
        ("mailto:one@two.example", "mailto:one@two.example"),
    ] {
        assert_eq!(address(target).as_deref(), Some(opened));
    }
    for target in [
        "file:///etc/hosts",
        "https://",
        "https://[bad/",
        "#here",
        "ht\ttps://a.example",
    ] {
        assert_eq!(address(target), None, "{target}");
    }
}

#[test]
fn the_host_is_said_where_the_address_does_not_show_it() {
    let host = |target: &str| crate::agent_things::said_host(target);
    assert_eq!(host("https://one.example/a"), None);
    assert_eq!(host("mailto:one@two.example"), None);
    let two = Some("two.example".to_string());
    assert_eq!(host("https://one.example@two.example/"), two);
    let six = host("https://one.example:443@[2001:db8::1]:8443/");
    assert_eq!(six.as_deref(), Some("[2001:db8::1]:8443"));
    let before = "a".repeat(300);
    assert_eq!(
        host(&format!("https://one.example%2F{before}@two.example/")),
        two
    );
    let long = host(&format!(
        "https://one.example.{}two.example/",
        "a.".repeat(100)
    ));
    assert!(long.is_some_and(|it| it.starts_with('\u{2026}') && it.ends_with(".two.example")));
}

#[gpui::test]
fn the_command_leaves_the_list_of_past_chats_its_keyboard(cx: &mut TestAppContext) {
    let mut room = open("things-past", &["--past"], cx);
    room.trust();
    room.click("agent-past-acme-fake");
    room.cx.run_until_parked();
    assert!(room.panel.read_with(room.cx, |it, cx| it.is_listing(cx)));
    room.cx.dispatch_action(crate::ShowAgentConversation);
    let is_there = room.panel.update_in(room.cx, |it, window, _| {
        it.messages.focus().is_focused(window)
    });
    assert!(!is_there);
}

/// Run with `--ignored --nocapture`, and `--release` for what a user has.
#[gpui::test]
#[ignore = "a measure"]
fn how_long_the_next_thing_is_looked_for(cx: &mut TestAppContext) {
    let mut room = open_chat("things-long", &[], cx);
    room.say_and_leave(&(thought("first") + &texts(5000)));
    room.until(ChatState::Ready);
    room.goes_in();
    for keys in ["up", "down"] {
        let start = Instant::now();
        room.panel.update_in(room.cx, |it, window, cx| {
            let keystroke = gpui::Keystroke::parse(keys).unwrap();
            let key = KeyDownEvent {
                keystroke,
                is_held: false,
            };
            it.thing_key(&key, window, cx);
        });
        println!("{keys}: {:?}, {:?}", start.elapsed(), room.thing());
    }
}
