//! The pages that the agent asks to open, over the prompt.

use serde_json::json;
use xm_agents::{Asked, ElicitationAnswer};

use super::*;

const HALF_SECOND: Duration = Duration::from_millis(500);
const NO: &str = "agent-answer-0";
const CLOSE: &str = "agent-answer-1";
const OPEN: &str = "agent-answer-2";

/// The line of a prompt that has the agent ask, with `elicit` or `also-elicit`, for a page.
fn page(word: &str, url: &str) -> String {
    let params = json!({"mode": "url", "url": url, "elicitationId": "one", "message": "Sign in"});
    format!("{word} {params}")
}

impl Room<'_> {
    pub(super) fn waiting(&mut self) -> usize {
        self.cx.run_until_parked();
        self.chat(Chat::waiting).unwrap()
    }

    /// Has the agent do what `prompt` says until it waits for `count` answers, and waits until
    /// they can be given.
    pub(super) fn say_until_waiting(&mut self, prompt: &str, count: usize) {
        self.click("agent-prompt");
        self.send(prompt);
        let panel = self.panel.clone();
        wait_until(&self.workspace, "what is asked", self.cx, &|cx| {
            let chat = panel.read_with(cx, |it, _| it.chat.clone());
            chat.read_with(cx, |it, _| it.chat().map(Chat::waiting)) == Some(count)
        });
        self.cx.run_until_parked();
    }

    pub(super) fn let_pass(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.cx.run_until_parked();
    }

    /// Where an answer has this for its name, all of it.
    fn name_drawn(&mut self, name: &str) -> Option<gpui::Bounds<Pixels>> {
        self.cx.run_until_parked();
        let name = format!("agent-answer-name-{name}");
        self.cx.debug_bounds(Box::leak(name.into_boxed_str()))
    }

    /// The labels of what is shown, with what is under each, and what is to be known of it.
    fn page_shown(&mut self) -> (Vec<String>, String) {
        self.panel.read_with(self.cx, |it, _| {
            let request = it.question.as_ref().expect("a question").request();
            let quote =
                |it: &crate::agent_request::Part| format!("{}: {}", it.label, it.quotes[0].text);
            let shown = request.parts.iter().map(quote).collect();
            (shown, request.warnings.join("|"))
        })
    }
}

#[gpui::test]
fn a_page_is_opened_once_by_a_click_that_is_for_it(cx: &mut TestAppContext) {
    let mut room = open_chat("link", &[], cx);
    room.say_until_waiting(&page("elicit", "https://ex\u{430}mple.com/a"), 1);
    let address = "https://xn--exmple-4nf.com/a";
    let (shown, warnings) = room.page_shown();
    let expected = [
        "It is a page of: xn--exmple-4nf.com".to_owned(),
        format!("The whole address: {address}"),
        "In the words of the agent: Sign in".into(),
    ];
    assert_eq!(shown, expected);
    assert!(warnings.contains("Punycode"), "{warnings}");
    assert!(room.cx.debug_bounds("agent-question-warning-0").is_some());

    // Too soon, and with the keys of who writes.
    room.click(OPEN);
    room.let_pass(HALF_SECOND);
    room.cx.simulate_keystrokes("enter space");
    assert_eq!((room.waiting(), room.cx.opened_url()), (1, None));
    // The answer that opens it says of whom it is.
    assert!(room.name_drawn("xn--exmple-4nf.com").is_some());
    // On the address, which is not a button.
    room.click("agent-question-what");
    assert_eq!((room.waiting(), room.cx.opened_url()), (1, None));
    room.click(OPEN);
    assert_eq!(room.waiting(), 0);
    assert_eq!(room.cx.opened_url().as_deref(), Some(address));
    room.until(ChatState::Ready);
    assert!(room.copy_all().ends_with(r#"{"action":"accept"}"#));
}

#[gpui::test]
fn the_end_of_a_long_name_of_a_server_is_in_view(cx: &mut TestAppContext) {
    let mut room = open_chat("link-host", &[], cx);
    let label = "a".repeat(40);
    let host = format!("github.com.login.{0}.{0}.{0}.{0}.evil.example", label);
    room.say_until_waiting(&page("elicit", &format!("http://bank@{host}:81/")), 1);
    let (shown, _) = room.page_shown();
    assert_eq!(shown[0], format!("It is a page of: {host}"));
    let end = room.panel.read_with(room.cx, |it, _| {
        let request = it.question.as_ref().unwrap().request();
        request.end.clone()
    });
    let ends = "Server: \u{2026}aaaaaaa.evil.example";
    assert_eq!(end.as_deref(), Some(ends));
    // All of it is on the answer, in as many lines as it takes.
    let its = room.name_drawn(&host).expect("its whole name");
    let answer = room.cx.debug_bounds(OPEN).unwrap();
    assert!(its.size.height > px(60.0) && its.bottom() <= answer.bottom());
    assert!(room.cx.debug_bounds("agent-answer-cut-2").is_none());
    // How it ends is seen without scrolling where it is low, and narrow: letters are wider here
    // than on a screen.
    for (height, width) in [
        (900.0, 300.0),
        (640.0, 220.0),
        (639.0, 300.0),
        (420.0, 220.0),
    ] {
        room.workspace.update(room.cx, |it, cx| {
            it.secondary_dock.resize(px(width));
            cx.notify();
        });
        room.cx.simulate_resize(gpui::size(px(1200.0), px(height)));
        room.cx.run_until_parked();
        let [end, what, answers] = [
            "agent-question-end",
            "agent-question-what",
            "agent-question-answers",
        ]
        .map(|it| room.cx.debug_bounds(it).unwrap());
        // It is not cut: it takes more than a line where that is too narrow.
        assert!(width > 220.0 || end.size.height > px(30.0), "{end:?}");
        if height < 640.0 {
            assert!(
                end.top() >= what.top() && end.bottom() <= what.bottom(),
                "{end:?} {what:?}"
            );
        } else {
            assert!(end.top() >= what.bottom() && end.bottom() <= answers.top());
        }
        let prompt = room.cx.debug_bounds("agent-prompt").unwrap();
        assert!(answers.bottom() <= prompt.top() && prompt.bottom() <= px(height));
    }
}

#[gpui::test]
fn a_page_is_opened_with_the_keyboard_once_that_is_chosen(cx: &mut TestAppContext) {
    let mut room = open_chat("link-keys", &[], cx);
    let asks = page("elicit", "https://example.com/a");
    // Either arrow starts at the one that says no.
    for arrow in ["down", "up"] {
        room.say_until_waiting(&asks, 1);
        room.let_pass(HALF_SECOND);
        room.cx.dispatch_action(ShowAgents);
        room.cx.simulate_keystrokes(&format!("{arrow} enter"));
        room.until(ChatState::Ready);
        assert!(room.copy_all().ends_with(r#"{"action":"decline"}"#));
    }
    room.cx.update(|window, _| window.activate_window());
    room.say_until_waiting(&asks, 1);
    room.cx.dispatch_action(ShowAgents);
    // Too soon.
    room.cx.simulate_keystrokes("down down down enter");
    assert_eq!((room.waiting(), room.cx.opened_url()), (1, None));
    room.let_pass(HALF_SECOND);
    // With a key that is held.
    room.cx.simulate_event(gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse("enter").unwrap(),
        is_held: true,
    });
    assert_eq!((room.waiting(), room.cx.opened_url()), (1, None));
    // The choice is forgotten with the keyboard, and with the window.
    room.cx.simulate_keystrokes("escape");
    room.cx.dispatch_action(ShowAgents);
    room.cx.simulate_keystrokes("enter down down down");
    room.cx.deactivate_window();
    room.cx.update(|window, _| window.activate_window());
    room.cx.run_until_parked();
    room.cx.dispatch_action(ShowAgents);
    room.cx.simulate_keystrokes("enter");
    assert_eq!((room.waiting(), room.cx.opened_url()), (1, None));

    room.cx.simulate_keystrokes("down down down enter enter");
    assert_eq!(room.waiting(), 0);
    let opened = room.cx.opened_url();
    assert_eq!(opened.as_deref(), Some("https://example.com/a"));
    room.until(ChatState::Ready);
    assert!(room.copy_all().ends_with(r#"{"action":"accept"}"#));
}

#[gpui::test]
fn a_page_that_is_withdrawn_is_gone_and_is_not_opened(cx: &mut TestAppContext) {
    let mut room = open_chat("link-withdrawn", &[], cx);
    let script = [
        page("also-elicit", "https://example.com"),
        "withdraw".into(),
        "say on".into(),
        "hold".into(),
    ];
    room.click("agent-prompt");
    room.send(&script.join("\n"));
    let panel = room.panel.clone();
    wait_until(&room.workspace, "its answer", room.cx, &|cx| {
        let chat = panel.read_with(cx, |it, _| it.chat.clone());
        chat.read_with(cx, |it, _| {
            let session = it.chat().unwrap().session().unwrap();
            format!("{:?}", session.conversation().entries()).contains("cancel")
        })
    });
    assert_eq!(room.waiting(), 0);
    assert!(room.panel.read_with(room.cx, |it, _| it.question.is_none()));
    // One that goes just before it is drawn without it, with another in its place.
    let both = [
        page("also-elicit", "https://a.example"),
        page("also-elicit", "https://b.example"),
    ];
    room.click("agent-stop");
    room.until(ChatState::Ready);
    room.say_until_waiting(&format!("{}\nhold", both.join("\n")), 2);
    room.let_pass(HALF_SECOND);
    room.panel.update(room.cx, |it, cx| {
        it.chat.update(cx, |chat, cx| {
            let Some(Asked::Elicitation(first)) = chat.chat().unwrap().asked_first() else {
                panic!("no page");
            };
            let id = first.id;
            assert!(chat.answer_elicitation(id, ElicitationAnswer::Cancel, cx));
        });
        it.answer_question(it.questions, 2, cx);
    });
    assert_eq!((room.waiting(), room.cx.opened_url()), (1, None));
}

#[gpui::test]
fn a_page_is_not_opened_by_the_other_answers_nor_when_it_is_put_away(cx: &mut TestAppContext) {
    let mut room = open_chat("no-link", &[], cx);
    let asks = page("elicit", "https://example.com");
    for (key, answer, action) in [("down", NO, "decline"), ("down down", CLOSE, "cancel")] {
        room.say_until_waiting(&asks, 1);
        room.let_pass(HALF_SECOND);
        room.click(answer);
        room.until(ChatState::Ready);
        room.say_until_waiting(&asks, 1);
        room.let_pass(HALF_SECOND);
        room.cx.dispatch_action(ShowAgents);
        room.cx.simulate_keystrokes(&format!("{key} enter"));
        room.until(ChatState::Ready);
        let said = room.copy_all();
        assert_eq!(said.matches(&format!("\"{action}\"")).count(), 2, "{said}");
    }
    // Finished elsewhere, stopped and left.
    let script = format!(
        "{}\ncomplete one\nsay on",
        page("also-elicit", "https://a.example")
    );
    room.click("agent-prompt");
    room.send(&script);
    room.until(ChatState::Ready);
    assert!(room.panel.read_with(room.cx, |it, _| it.question.is_none()));
    room.say_until_waiting(&asks, 1);
    room.let_pass(HALF_SECOND);
    room.click("agent-stop");
    room.until(ChatState::Ready);
    assert_eq!(room.copy_all().matches(r#""cancel""#).count(), 4);
    room.say_until_waiting(&asks, 1);
    room.click("agent-leave");
    assert!(room.panel.read_with(room.cx, |it, _| it.question.is_none()));
    assert_eq!(room.cx.opened_url(), None);
}

#[gpui::test]
fn pages_and_permissions_wait_in_one_line(cx: &mut TestAppContext) {
    let mut room = open_chat("line", &[], cx);
    let permission = json!({"toolCallId": "a", "title": "Run a"});
    let script = [
        page("also-elicit", "https://bank.com@evil.example:8443/"),
        format!("also {permission}"),
        page("also-elicit", "file:///etc/\u{200b}passwd"),
        "hold".into(),
    ];
    room.say_until_waiting(&script.join("\n"), 3);
    let (shown, warnings) = room.page_shown();
    assert_eq!(shown[0], "It is a page of: evil.example");
    assert!(
        warnings.contains('@') && warnings.contains("8443"),
        "{warnings}"
    );
    room.let_pass(HALF_SECOND);
    room.click(OPEN);
    assert_eq!(room.waiting(), 2);
    let opened = room.cx.opened_url();
    assert_eq!(
        opened.as_deref(),
        Some("https://bank.com@evil.example:8443/")
    );
    // What was over the page is now over another question.
    room.click(OPEN);
    assert_eq!(room.waiting(), 2);
    assert_eq!(room.page_shown().0, ["In the words of the agent: Run a"]);
    room.let_pass(HALF_SECOND);
    room.click(OPEN);
    assert_eq!(room.waiting(), 1);

    // One that is not of the web is shown, and has nothing that opens it.
    let (shown, warnings) = room.page_shown();
    assert_eq!(shown[0], "The whole address: file:///etc/\u{fffd}passwd");
    assert!(warnings.starts_with("It cannot be opened"), "{warnings}");
    assert!(warnings.ends_with("that are not seen"), "{warnings}");
    room.let_pass(HALF_SECOND);
    room.panel
        .update(room.cx, |it, cx| it.answer_question(it.questions, 2, cx));
    assert_eq!(room.waiting(), 1);
    room.click(NO);
    assert_eq!(room.waiting(), 0);
    assert_eq!(room.cx.opened_url(), opened);
}
