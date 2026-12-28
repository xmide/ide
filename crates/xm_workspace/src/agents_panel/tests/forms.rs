//! The forms that the agent asks the user to fill in, over the prompt.

use serde_json::{Value, json};

use super::*;

const HALF_SECOND: Duration = Duration::from_millis(500);
const NO: &str = "agent-answer-0";
const CLOSE: &str = "agent-answer-1";
const SEND: &str = "agent-answer-2";

/// The line of a prompt that has the agent ask, with `elicit` or `also-elicit`, for a form.
fn form(word: &str, properties: &Value, required: &[&str]) -> String {
    let schema = json!({"type": "object", "properties": properties, "required": required});
    let params = json!({"mode": "form", "message": "How shall I\u{200b} do it?",
        "requestedSchema": schema});
    format!("{word} {params}")
}

/// One with a field of each kind.
fn all_kinds() -> Value {
    let titled = json!([
        {"const": "a", "title": "One", "description": "The first"},
        {"const": "b", "title": "Two"},
        {"const": "c", "title": "Three"},
    ]);
    json!({
        "text": {"type": "string", "title": "Why", "description": "In your words"},
        "date": {"type": "string", "format": "date"},
        "real": {"type": "number", "minimum": 0.5},
        "whole": {"type": "integer", "maximum": 9, "default": 7},
        "sure": {"type": "boolean"},
        "one": {"type": "string", "oneOf": titled, "default": "b"},
        "some": {"type": "array", "items": {"anyOf": titled}, "maxItems": 2},
    })
}

impl Room<'_> {
    /// A form that can be answered, with the keys of an editor.
    fn fill(&mut self, properties: &Value, required: &[&str]) {
        self.cx.update(|_, cx| {
            let context = Some("Editor");
            cx.bind_keys([
                KeyBinding::new("tab", xm_editor::InsertTab, context),
                KeyBinding::new("shift-tab", xm_editor::Outdent, context),
                KeyBinding::new("down", xm_editor::MoveDown, context),
                KeyBinding::new("up", xm_editor::MoveUp, context),
                KeyBinding::new("enter", xm_editor::Newline, context),
                KeyBinding::new("backspace", xm_editor::DeleteBackward, context),
                KeyBinding::new("enter", SendPrompt, Some(AgentsPanel::PROMPT_KEY_CONTEXT)),
            ]);
        });
        self.say_until_waiting(&form("elicit", properties, required), 1);
        self.let_pass(HALF_SECOND);
    }

    pub(super) fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    /// What the agent was sent last, once it has it.
    fn sent(&mut self) -> Value {
        self.until(ChatState::Ready);
        let said = self.copy_all();
        let last = said.lines().last().unwrap();
        serde_json::from_str(last).unwrap_or_else(|_| panic!("{last}"))
    }

    /// What is in the form: what is written in each field, or the places of what is chosen.
    fn filled(&mut self) -> Vec<String> {
        self.panel
            .read_with(self.cx, |it, cx| it.filling().unwrap().shown(cx))
    }

    /// What is said to be wrong with each field.
    fn wrong(&mut self) -> Vec<String> {
        self.panel
            .read_with(self.cx, |it, _| it.filling().unwrap().said_wrong())
    }

    fn bounds(&mut self, name: &str) -> gpui::Bounds<Pixels> {
        self.cx.run_until_parked();
        let name: &'static str = Box::leak(name.to_owned().into_boxed_str());
        let its = self.cx.debug_bounds(name);
        its.unwrap_or_else(|| panic!("no {name}"))
    }

    /// Whether something of the form is all in view.
    fn is_in_view(&mut self, name: &str) -> bool {
        let (its, view) = (self.bounds(name), self.bounds("agent-question-what"));
        its.top() >= view.top() - px(0.5) && its.bottom() <= view.bottom() + px(0.5)
    }

    /// Clicks something of the form, scrolled to first.
    fn click_in_form(&mut self, name: &'static str) {
        let (its, view) = (self.bounds(name), self.bounds("agent-question-what"));
        let by = view.center().y - its.center().y;
        self.cx.simulate_event(ScrollWheelEvent {
            position: view.center(),
            delta: ScrollDelta::Pixels(point(px(0.0), by)),
            ..Default::default()
        });
        assert!(self.is_in_view(name), "{name}");
        self.click(name);
    }

    /// Has the agent go on, which waits for a permission that is not shown: a form is.
    fn go_on(&mut self) {
        self.panel.update(self.cx, |it, cx| {
            it.chat.update(cx, |it, cx| {
                let id = it.chat().unwrap().asked()[0].id;
                it.answer(id, 0, cx);
            });
        });
    }

    fn until_waiting(&mut self, count: usize) {
        let panel = self.panel.clone();
        wait_until(&self.workspace, "what is asked", self.cx, &|cx| {
            let chat = panel.read_with(cx, |it, _| it.chat.clone());
            chat.read_with(cx, |it, _| it.chat().map(Chat::waiting)) == Some(count)
        });
        self.cx.run_until_parked();
    }

    fn resize(&mut self, height: f32, width: f32) {
        self.workspace.update(self.cx, |it, cx| {
            it.secondary_dock.resize(px(width));
            cx.notify();
        });
        let size = gpui::size(px(1200.0), px(height));
        self.cx.simulate_resize(size);
        self.cx.run_until_parked();
    }

    /// Takes the draft away.
    fn clear(&mut self) {
        self.panel.update(self.cx, |it, cx| {
            let document = it.prompt.read(cx).document().clone();
            document.update(cx, |document, cx| document.reload("", cx));
        });
    }

    fn prompt_has_keyboard(&mut self) -> bool {
        self.panel.update_in(self.cx, |it, window, cx| {
            it.prompt.focus_handle(cx).is_focused(window)
        })
    }
}

#[gpui::test]
fn a_form_of_every_kind_is_filled_in_with_the_keyboard(cx: &mut TestAppContext) {
    let mut room = open_chat("form-keys", &[], cx);
    room.fill(&all_kinds(), &["text", "sure"]);
    room.cx.simulate_input("a draft");
    assert_eq!(room.filled(), ["", "", "", "7", "[]", "[1]", "[]"]);
    room.cx.dispatch_action(ShowAgents);
    // Enter makes a line in a text, and goes on from what has one line.
    room.keys("tab a enter b tab 2 0 2 6 - 1 2 - 3 1 enter . 7 5 tab tab");
    assert_eq!(room.wrong(), [""; 7]);
    // Up and Down move in a list, Space takes, and takes away what is not needed.
    room.keys("down space up space space tab");
    room.keys("space down space space down space tab");
    room.keys("space down space down space up space");
    let filled = ["a\nb", "2026-12-31", ".75", "7", "[0]", "[2]", "[0, 2]"];
    assert_eq!(room.filled(), filled);
    // The end of the fields is no answer, and Enter there is none either.
    room.keys("enter enter space");
    assert_eq!(room.waiting(), 1);
    // Round, and back.
    room.keys("tab c shift-tab shift-tab shift-tab shift-tab shift-tab backspace 8");
    assert_eq!(room.filled()[0], "a\nbc");
    assert_eq!(room.filled()[3], "8");
    // To write, and to come back to it as it was.
    room.keys("escape");
    assert!(room.prompt_has_keyboard());
    room.keys("space m o r e");
    assert_eq!(room.written(), "a draft more");
    // Enter there is for what is written, which waits, and answers nothing.
    room.keys("enter");
    assert_eq!((room.waiting(), room.written()), (1, String::new()));
    room.click("agent-waiting-edit");
    assert_eq!(room.written(), "a draft more");
    room.cx.dispatch_action(ShowAgents);
    room.keys("down down down enter");
    let content = json!({"text": "a\nbc", "date": "2026-12-31", "real": 0.75, "whole": 8,
        "sure": true, "one": "c", "some": ["a", "c"]});
    assert_eq!(room.sent(), json!({"action": "accept", "content": content}));
    // Its answer takes the keyboard back to where the user writes, and nothing of it is left.
    assert!(room.prompt_has_keyboard() && room.written() == "a draft more");
    assert!(room.panel.read_with(room.cx, |it, _| it.question.is_none()));
}

#[gpui::test]
fn what_is_wrong_is_said_beside_its_field_and_nothing_is_sent(cx: &mut TestAppContext) {
    let mut room = open_chat("form-wrong", &[], cx);
    room.fill(&all_kinds(), &["text", "sure", "some"]);
    // With the mouse, which leaves the keyboard where it was.
    room.click(SEND);
    let needed = "This is needed";
    assert_eq!(room.wrong(), [needed, "", "", "", needed, "", ""]);
    assert!(room.waiting() == 1 && room.prompt_has_keyboard());
    assert!(room.is_in_view("agent-field-says-0"));
    room.bounds("agent-question-wrong");
    // What is put right is said at once.
    room.click_in_form("agent-field-0");
    room.cx.simulate_input("x");
    room.click_in_form("agent-choice-4-1");
    assert_eq!(room.wrong(), [""; 7]);
    // Enter on the answer goes to the field.
    room.keys("tab n o tab 0 tab backspace 1 0");
    room.cx.dispatch_action(ShowAgents);
    room.keys("down down down enter");
    let wrong = [
        "",
        "Write a date that there is, as 2026-12-31",
        "It has to be 0.5 or more",
        "It has to be 9 or less",
        "",
        "",
        "",
    ];
    assert_eq!(
        (room.wrong(), room.waiting()),
        (wrong.map(Into::into).into(), 1)
    );
    room.keys("backspace backspace tab backspace tab backspace");
    assert_eq!(room.wrong()[1..4], ["", "", ""]);
    room.click(SEND);
    let content = json!({"text": "x", "whole": 1, "sure": false, "one": "b", "some": []});
    assert_eq!(room.sent(), json!({"action": "accept", "content": content}));
}

#[gpui::test]
fn a_form_is_not_answered_nor_changed_by_accident(cx: &mut TestAppContext) {
    let mut room = open_chat("form-accident", &[], cx);
    let fields = json!({"sure": {"type": "boolean"}});
    room.click("agent-prompt");
    room.say_until_waiting(&form("elicit", &fields, &[]), 1);
    // Too soon.
    for name in ["agent-choice-0-0", SEND] {
        room.click(name);
    }
    assert_eq!((room.waiting(), room.filled()), (1, vec!["[]".to_owned()]));
    room.let_pass(HALF_SECOND);
    // The rest of a double click, and a click that brings the window to the front.
    for name in ["agent-choice-0-0", SEND] {
        let position = room.bounds(name).center();
        for (click_count, first_mouse) in [(2, false), (1, true)] {
            room.cx.simulate_event(gpui::MouseDownEvent {
                position,
                button: MouseButton::Left,
                modifiers: Modifiers::default(),
                click_count,
                first_mouse,
            });
            room.cx.simulate_event(gpui::MouseUpEvent {
                position,
                button: MouseButton::Left,
                modifiers: Modifiers::default(),
                click_count,
            });
        }
    }
    assert_eq!((room.waiting(), room.filled()), (1, vec!["[]".to_owned()]));
    // Keys that are held.
    room.cx.dispatch_action(ShowAgents);
    room.keys("tab");
    for key in ["space", "enter"] {
        room.cx.simulate_event(gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse(key).unwrap(),
            is_held: true,
        });
    }
    room.keys("down");
    assert_eq!((room.waiting(), room.filled()), (1, vec!["[]".to_owned()]));
    room.keys("space");
    assert_eq!(room.filled(), ["[1]"]);
    // Back from the prompt, the keyboard is in no field.
    room.keys("escape");
    room.cx.dispatch_action(ShowAgents);
    room.keys("space");
    assert_eq!(room.filled(), ["[1]"]);
    // No and close are what they say, and send nothing of it.
    for (answer, action) in [(NO, "decline"), (CLOSE, "cancel")] {
        room.click(answer);
        assert_eq!(room.sent(), json!({"action": action}));
        room.fill(&fields, &[]);
        room.click_in_form("agent-choice-0-0");
    }
    room.click("agent-stop");
    assert_eq!(room.sent(), json!({"action": "cancel"}));
    // One with nothing to fill in is sent so.
    room.fill(&json!({}), &[]);
    room.click(SEND);
    assert_eq!(room.sent(), json!({"action": "accept", "content": {}}));
}

#[gpui::test]
fn what_the_agent_does_leaves_a_form_as_it_is(cx: &mut TestAppContext) {
    let mut room = open_chat("form-stays", &[], cx);
    let fields = json!({"a": {"type": "string"}, "b": {"type": "string", "enum": ["x", "y"]}});
    room.fill(&fields, &[]);
    room.click("agent-stop");
    room.until(ChatState::Ready);
    let script = [
        form("also-elicit", &fields, &[]),
        "ask {\"toolCallId\": \"s\", \"title\": \"Look\"}".into(),
        form("also-elicit", &fields, &["a"]),
        "complete a".into(),
        "pieces 50 more ".into(),
        "also {\"toolCallId\": \"t\", \"title\": \"Run\"}".into(),
        "hold".into(),
    ];
    room.say_until_waiting(&script.join("\n"), 2);
    room.let_pass(HALF_SECOND);
    room.click_in_form("agent-field-0");
    room.keys("m i n e");
    room.click_in_form("agent-choice-1-1");
    let number = |room: &mut Room| {
        room.panel
            .read_with(room.cx, |it, _| it.question.as_ref().unwrap().number)
    };
    let (first, place) = (number(&mut room), room.bounds("agent-field-0"));
    // The agent goes on, with another form and a permission.
    room.go_on();
    room.until_waiting(3);
    assert_eq!(
        (number(&mut room), room.bounds("agent-field-0")),
        (first, place)
    );
    // The keyboard too is where it was, and it stays so out of view.
    room.keys("2");
    room.workspace.update(room.cx, |it, cx| {
        it.select_secondary_panel(&OutlinePanel::ID.into(), cx);
    });
    room.click("agent-status");
    assert_eq!(room.filled(), ["mine2", "[1]"]);
    room.click(SEND);
    // The next has nothing of the first, and what is typed on is of no field.
    assert_eq!(room.waiting(), 2);
    room.keys("z enter space");
    assert_eq!(
        (room.waiting(), room.filled()),
        (2, vec!["".into(), "[]".into()])
    );
    // Trust that is taken back leaves nothing to answer.
    room.panel.update(room.cx, |it, cx| {
        let number = it.chat.read(cx).chat().unwrap().number;
        it.chat.update(cx, |it, cx| {
            it.keep_if_trusted(number, &crate::AgentTrust::No, cx)
        });
    });
    assert_eq!(room.waiting(), 0);
    let left = room.chat(|it| it.session().unwrap().waiting());
    assert_eq!(left, Some(0));
    assert!(room.panel.read_with(room.cx, |it, _| it.question.is_none()));
}

#[gpui::test]
fn a_long_form_in_a_low_and_narrow_window_has_the_keyboard_in_view(cx: &mut TestAppContext) {
    let mut room = open_chat("form-long", &[], cx);
    let mut fields = serde_json::Map::new();
    for at in 0..30 {
        let field = json!({"type": "string", "title": format!("The field {at}"),
            "description": "What it is for, in some words"});
        fields.insert(format!("f{at}"), field);
    }
    let many: Vec<_> = (0..200).map(|it| format!("choice {it}")).collect();
    fields.insert("list".into(), json!({"type": "string", "enum": many}));
    room.fill(&fields.into(), &[]);
    for (height, width) in [(900.0, 300.0), (420.0, 220.0)] {
        room.resize(height, width);
        let (answers, prompt) = (
            room.bounds("agent-question-answers"),
            room.bounds("agent-prompt"),
        );
        assert!(answers.bottom() <= prompt.top() && prompt.bottom() <= px(height));
        room.cx.dispatch_action(ShowAgents);
        for at in 0..30 {
            room.keys("tab");
            assert!(
                room.is_in_view(&format!("agent-field-{at}")),
                "{height}: {at}"
            );
        }
        // It grows with what is written in it, here at the end of what is in view.
        room.keys("a enter b enter c");
        assert!(room.is_in_view("agent-field-29"), "{height}");
        room.keys("backspace backspace backspace backspace backspace");
        room.keys("tab end");
        assert!(room.is_in_view("agent-choice-30-199"), "{height}");
        room.keys("home down");
        assert!(room.is_in_view("agent-choice-30-1"), "{height}");
        for at in (0..30).rev() {
            room.keys("shift-tab");
            assert!(
                room.is_in_view(&format!("agent-field-{at}")),
                "{height}: {at}"
            );
        }
    }
    room.keys("shift-tab shift-tab end space tab down down down enter");
    let content = json!({"list": "choice 199"});
    assert_eq!(room.sent(), json!({"action": "accept", "content": content}));
}

#[gpui::test]
fn a_form_that_cannot_be_shown_has_no_way_to_send_it(cx: &mut TestAppContext) {
    let mut room = open_chat("form-unknown", &[], cx);
    room.fill(
        &json!({"a": {"type": "string"}, "b": {"type": "_color"}}),
        &[],
    );
    let warnings = room.panel.read_with(room.cx, |it, _| {
        let request = it.question.as_ref().unwrap().request();
        request.warnings.join("|")
    });
    assert!(warnings.contains("cannot be filled in here"), "{warnings}");
    // Why is whole: it takes the lines it needs, over the answers.
    room.resize(860.0, 300.0);
    let (why, answers) = (
        room.bounds("agent-question-warning-0"),
        room.bounds("agent-question-answers"),
    );
    assert!(why.size.height > px(30.0) && why.bottom() <= answers.top());
    assert!(room.cx.debug_bounds(SEND).is_none());
    room.panel
        .update(room.cx, |it, cx| it.answer_question(it.questions, 2, cx));
    room.cx.dispatch_action(ShowAgents);
    room.keys("tab tab");
    assert_eq!(room.waiting(), 1);
    room.keys("down enter");
    assert_eq!(room.sent(), json!({"action": "decline"}));
}

#[gpui::test]
fn a_field_that_may_ask_for_a_secret_says_so_where_it_is_sent(cx: &mut TestAppContext) {
    let mut room = open_chat("form-secret", &[], cx);
    room.fill(&json!({"a": {"type": "string"}}), &[]);
    assert!(room.cx.debug_bounds("agent-answer-secret").is_none());
    // That none is to be sent is said where anything can be written.
    room.bounds("agent-answer-no-secret");
    room.click(NO);
    room.until(ChatState::Ready);
    room.fill(&json!({"a": {"type": "string", "format": "password"}}), &[]);
    room.bounds("agent-answer-secret");
    room.click(NO);
    room.until(ChatState::Ready);
    let field = json!({"type": "string", "title": "Pass\u{200b}word", "default": "a\u{202e}b"});
    room.fill(&json!({"a": field}), &[]);
    let (secret, send) = (room.bounds("agent-answer-secret"), room.bounds(SEND));
    assert!(send.contains(&secret.center()));
    // What cannot be seen as it is, is not written for the user.
    assert_eq!(room.filled(), [""]);
    // All of the answer that sends it is in view, unless the window is low.
    let is_all_in_view = |room: &mut Room, height: f32, width: f32| {
        room.resize(height, width);
        let [secret, answers, question, prompt] = [
            "agent-answer-secret",
            "agent-question-answers",
            "agent-question",
            "agent-prompt",
        ]
        .map(|it| room.bounds(it));
        let size = (height, width);
        assert!(secret.bottom() <= answers.bottom(), "{size:?}: {answers:?}");
        assert!(
            answers.bottom() <= question.bottom(),
            "{size:?}: {answers:?}"
        );
        assert!(answers.bottom() <= prompt.top() && prompt.bottom() <= px(height));
    };
    is_all_in_view(&mut room, 860.0, 340.0);
    is_all_in_view(&mut room, 640.0, 300.0);
    // With a long draft under it there is no room for all: it is in view once it is chosen.
    room.click("agent-prompt");
    room.keys(&["a"; 12].join(" shift-enter "));
    room.cx.dispatch_action(ShowAgents);
    for height in [700.0, 641.0] {
        room.resize(height, 340.0);
        room.keys("up up up down down");
        is_all_in_view(&mut room, height, 340.0);
    }
    room.keys("up up up");
    room.clear();
    room.click(NO);
    room.until(ChatState::Ready);
}

/// What is typed next is for a form that is not there any more.
#[gpui::test]
fn what_is_typed_on_when_a_form_goes_is_sent_nowhere(cx: &mut TestAppContext) {
    let mut room = open_chat("form-goes", &[], cx);
    let asks = form("also-elicit", &json!({"a": {"type": "string"}}), &[]);
    let wait = "ask {\"toolCallId\": \"s\", \"title\": \"Look\"}";
    let another = "also {\"toolCallId\": \"t\", \"title\": \"Run\"}";
    // From a field, and from the answers.
    for keys in ["tab x", "down down"] {
        for (goes, left) in [
            ("withdraw\nhold", 0),
            (&*format!("withdraw\n{another}\nhold"), 1),
            ("stop", 0),
            ("no", 1),
            ("exit", 0),
        ] {
            room.say_until_waiting(&[&asks, wait, goes].join("\n"), 2);
            room.cx.simulate_input("a draft");
            room.let_pass(HALF_SECOND);
            room.cx.dispatch_action(ShowAgents);
            room.keys(keys);
            match goes {
                "stop" => {
                    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
                    chat.update(room.cx, AgentChat::stop);
                }
                // With the mouse, while the keyboard is in the field.
                "no" => room.click(NO),
                _ => room.go_on(),
            }
            room.cx.run_until_parked();
            let panel = room.panel.clone();
            wait_until(
                &room.workspace,
                &format!("{goes} from {keys}"),
                room.cx,
                &|cx| panel.read_with(cx, |it, _| it.filling().is_none()),
            );
            room.until_waiting(left);
            assert!(!room.prompt_has_keyboard(), "{keys}: {goes}");
            room.let_pass(HALF_SECOND);
            if (keys, goes) != ("down down", "no") {
                room.keys("y down enter z enter");
            }
            assert_eq!(room.written(), "a draft", "{keys}: {goes}");
            assert_eq!(room.waiting(), left, "{keys}: {goes}");
            // It is given back with the key for that.
            room.cx.dispatch_action(ShowAgents);
            if left == 0 {
                assert!(room.prompt_has_keyboard());
            }
            room.click("agent-leave");
            room.click("agent-acme-fake");
            room.until(ChatState::Ready);
            room.clear();
        }
    }
}

#[gpui::test]
fn what_an_agent_writes_for_the_user_is_not_sent_unseen(cx: &mut TestAppContext) {
    let mut room = open_chat("form-more", &[], cx);
    let lines = |count: usize| vec!["line"; count].join("\n");
    let address = format!("https://example.com/{}", "a".repeat(200));
    let fields = json!({
        "fits": {"type": "string", "default": lines(5)},
        "long": {"type": "string", "default": lines(6)},
        "short": {"type": "string", "format": "uri", "default": "https://example.com/some/of/the/pages"},
        "wide": {"type": "string", "format": "uri", "default": address},
    });
    room.resize(860.0, 700.0);
    room.fill(&fields, &[]);
    let says = [
        "agent-field-more-0",
        "agent-field-more-1",
        "agent-field-more-2",
        "agent-field-more-3",
    ];
    let says = says.map(|it| room.cx.debug_bounds(it).is_some());
    assert_eq!(says, [false, true, false, true]);
    assert!(room.cx.debug_bounds("agent-question-turned").is_none());
    room.click(NO);
    room.until(ChatState::Ready);
    // As wide as it is drawn now.
    let its =
        json!({"type": "string", "format": "uri", "default": "https://example.com/some/of/it"});
    room.fill(&json!({"a": its}), &[]);
    let is_said = |room: &mut Room| {
        room.cx.run_until_parked();
        room.cx.debug_bounds("agent-field-more-0").is_some()
    };
    assert!(!is_said(&mut room));
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.resize(px(230.0));
        cx.notify();
    });
    assert!(is_said(&mut room));
    room.click(NO);
    room.until(ChatState::Ready);
    // Letters from right to left are told of wherever they are.
    let choice = json!([{"const": "a", "title": "\u{5d0}"}]);
    for field in [
        json!({"type": "string", "default": "\u{5d0}"}),
        json!({"type": "string", "oneOf": choice}),
    ] {
        room.fill(&json!({"a": field}), &[]);
        let is_turned = |it: &AgentsPanel| it.question.as_ref().unwrap().request().is_turned;
        assert!(
            room.panel.read_with(room.cx, |it, _| is_turned(it)),
            "{field}"
        );
        room.click(NO);
        room.until(ChatState::Ready);
    }
    // There is nothing to say of secrets where nothing is written.
    room.fill(&json!({"a": {"type": "string", "enum": ["secret"]}}), &[]);
    let request = room
        .panel
        .read_with(room.cx, |it, _| it.filling().unwrap().says_of_secrets());
    assert_eq!(request, None);
}

/// What is said beside the answers from then on leaves less room for the fields.
#[gpui::test]
fn the_field_that_is_wrong_is_in_view_with_what_is_said_of_that(cx: &mut TestAppContext) {
    let mut room = open_chat("form-less-room", &[], cx);
    let fields = ["a", "b", "c", "d"].map(|it| (it.to_owned(), json!({"type": "string"})));
    let fields = Value::from(serde_json::Map::from_iter(fields));
    room.fill(&fields, &["d"]);
    room.resize(700.0, 340.0);
    room.cx.dispatch_action(ShowAgents);
    room.keys("down down down enter");
    assert_eq!(room.wrong(), ["", "", "", "This is needed"]);
    room.bounds("agent-question-wrong");
    assert!(room.is_in_view("agent-field-3"));
}
