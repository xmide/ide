//! What can be chosen in the session: the buttons under the prompt, and their lists.

use serde_json::{Value, json};

use super::*;
use crate::ChangeAgentOptions;

mod role;

const HALF_SECOND: Duration = Duration::from_millis(500);

fn list(id: &str, name: &str, current: &str, values: &[(&str, &str)]) -> Value {
    let values = values
        .iter()
        .map(|(id, name)| json!({"value": id, "name": name}));
    let values: Vec<_> = values.collect();
    json!({"id": id, "name": name, "type": "select", "currentValue": current, "options": values})
}

fn model(current: &str) -> Value {
    list("model", "Model", current, &[("s", "Small"), ("b", "Big")])
}

/// A mode that asks, one that plans and one that does not ask.
fn mode(current: &str) -> Value {
    let values = [
        ("ask", "Ask"),
        ("plan", "Plan"),
        ("all", "Bypass permissions"),
    ];
    let mut mode = list("mode", "Mode", current, &values);
    mode["category"] = "mode".into();
    mode
}

fn told(options: &[Value]) -> String {
    let update = json!({"sessionUpdate": "config_option_update", "configOptions": options});
    format!("update {update}")
}

fn open_with<'a>(
    name: &str,
    options: &Value,
    more: &[&str],
    cx: &'a mut TestAppContext,
) -> Room<'a> {
    let options = format!("--options={options}");
    let args: Vec<_> = [&*options]
        .into_iter()
        .chain(more.iter().copied())
        .collect();
    // Its folder has this name, and two tests must not have the same one.
    let room = open_chat(&format!("options-{name}"), &args, cx);
    room.cx.update(|_, cx| {
        let context = Some(AgentsPanel::PROMPT_KEY_CONTEXT);
        let editor = Some("Editor");
        cx.bind_keys([
            KeyBinding::new("cmd-.", ChangeAgentOptions, context),
            KeyBinding::new("tab", xm_editor::InsertTab, editor),
            KeyBinding::new("shift-tab", xm_editor::Outdent, editor),
        ]);
    });
    room
}

impl Room<'_> {
    fn buttons(&mut self) -> String {
        self.cx.run_until_parked();
        self.panel
            .read_with(self.cx, |it, _| it.selectors.read().join(", "))
    }

    fn until_buttons(&mut self, expected: &str) {
        let panel = self.panel.clone();
        wait_until(&self.workspace, expected, self.cx, &|cx| {
            panel.read_with(cx, |it, _| it.selectors.read().join(", ") == expected)
        });
    }

    /// The values of the list that is open, and the one that Enter takes.
    fn open_list(&mut self) -> Option<(Vec<String>, Option<String>)> {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, _| {
            let open = it.selectors.choosing.as_ref();
            open.map(|it| (it.names(), it.chosen.clone()))
        })
    }

    fn chosen(&mut self) -> Option<String> {
        self.open_list().expect("a list is open").1
    }

    fn pass(&mut self) {
        self.cx.executor().advance_clock(HALF_SECOND);
        self.cx.run_until_parked();
    }

    /// Whether the user writes in the prompt.
    fn is_writing(&mut self) -> bool {
        self.panel.update_in(self.cx, |it, window, cx| {
            it.prompt.focus_handle(cx).is_focused(window)
        })
    }

    fn drawn_at(&mut self, name: &'static str) -> gpui::Bounds<Pixels> {
        self.cx.run_until_parked();
        let bounds = self.cx.debug_bounds(name);
        bounds.unwrap_or_else(|| panic!("no {name}"))
    }

    /// Waits until the agent asks something, and it is drawn.
    fn until_question(&mut self) {
        let panel = self.panel.clone();
        wait_until(&self.workspace, "what it asks", self.cx, &|cx| {
            panel.read_with(cx, |it, _| it.question.is_some())
        });
        self.cx.run_until_parked();
    }

    /// Answers what the agent asks, which goes on with its script. It can say other things before it
    /// asks.
    fn let_go_on(&mut self) {
        self.until_chat("what it asks", |it| !it.asked().is_empty());
        let chat = self.panel.read_with(self.cx, |it, _| it.chat.clone());
        chat.update(self.cx, |it, cx| {
            let id = it.chat().unwrap().asked()[0].id;
            it.answer(id, 0, cx);
        });
    }

    fn news(&mut self) -> usize {
        let news = self.chat(|it| {
            let options = it.options().unwrap();
            options.news().len() + usize::from(options.refusal().is_some())
        });
        news.unwrap()
    }

    fn press(&mut self, name: &'static str, count: usize, first_mouse: bool) {
        let position = self.cx.debug_bounds(name).unwrap().center();
        self.cx.simulate_event(gpui::MouseDownEvent {
            position,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: count,
            first_mouse,
        });
        self.cx.simulate_event(gpui::MouseUpEvent {
            position,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: count,
        });
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn an_agent_that_gives_nothing_to_choose_has_nothing_there(cx: &mut TestAppContext) {
    let mut room = open_with("no-options", &json!({}), &[], cx);
    room.cx.simulate_keystrokes("cmd-.");
    room.cx.dispatch_action(ChangeAgentOptions);
    assert_eq!((&*room.buttons(), room.open_list()), ("", None));
    assert!(room.cx.debug_bounds("agent-options").is_none());
    assert!(room.is_writing());
}

#[gpui::test]
fn a_value_is_chosen_by_a_click_that_is_for_it_and_shown_when_the_agent_says_so(
    cx: &mut TestAppContext,
) {
    let fast = json!({"id": "fast", "name": "Fast", "type": "boolean", "currentValue": false});
    let options = json!({"configOptions": [model("s"), fast, mode("ask")]});
    let mut room = open_with("choose", &options, &["--set=hold"], cx);
    // The mode is first, and the others in the order of the agent.
    assert_eq!(room.buttons(), "Mode: Ask, Model: Small, Fast: Off");
    room.cx.simulate_input("a draft");
    room.click("agent-option-1");
    let small = |chosen: Option<&str>| {
        let names = vec!["Small".into(), "Big".into()];
        Some((names, chosen.map(str::to_string)))
    };
    assert_eq!(room.open_list(), small(None));
    // Too soon, though the button goes up later; the rest of a double click; and the click that
    // brings the window to the front.
    room.press("agent-value-1", 1, false);
    room.pass();
    room.press("agent-value-1", 2, false);
    room.press("agent-value-1", 1, true);
    assert_eq!(room.open_list(), small(None));
    room.press("agent-value-1", 1, false);
    assert_eq!(room.open_list(), None);
    // It is still what the agent said, and the user goes on writing.
    assert_eq!(room.buttons(), "Mode: Ask, Model: Small ..., Fast: Off");
    assert!(room.is_writing());
    assert_eq!(room.written(), "a draft");

    // A switch is a list too: nothing is changed by its button.
    room.click("agent-option-2");
    let names = room.open_list().unwrap().0;
    assert_eq!(names, ["On", "Off"]);
    assert_eq!(room.buttons(), "Mode: Ask, Model: Small ..., Fast: Off");
    // A press outside closes the list, and does nothing else.
    room.pass();
    room.click("agent-send");
    assert_eq!((room.open_list(), room.written()), (None, "a draft".into()));
    room.click("agent-option-2");
    room.pass();
    room.click("agent-option-2");
    assert_eq!(room.open_list(), None);

    room.panel.update(room.cx, |it, cx| {
        let document = it.prompt.read(cx).document().clone();
        document.update(cx, |document, cx| document.reload("", cx));
    });
    room.run("settle");
    assert_eq!(room.buttons(), "Mode: Ask, Model: Big, Fast: Off");
    assert_eq!(room.news(), 0);
}

#[gpui::test]
fn the_keyboard_chooses_and_a_held_enter_does_not(cx: &mut TestAppContext) {
    let options = json!({"configOptions": [mode("ask"), model("s")]});
    let mut room = open_with("keys", &options, &[], cx);
    room.cx.simulate_input("a draft");
    room.cx.simulate_keystrokes("cmd-.");
    room.pass();
    // None is chosen before the arrows do, and they start at what it is.
    let hold = |room: &mut Room| {
        room.cx.simulate_event(KeyDownEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
            is_held: true,
        });
        room.cx.run_until_parked();
    };
    hold(&mut room);
    room.cx.simulate_keystrokes("enter");
    assert_eq!(room.chosen(), None);
    room.cx.simulate_keystrokes("down");
    assert_eq!(room.chosen().as_deref(), Some("ask"));
    room.cx.simulate_keystrokes("up up down down down");
    assert_eq!(room.chosen().as_deref(), Some("all"));
    hold(&mut room);
    assert_eq!(room.chosen().as_deref(), Some("all"));
    room.cx.simulate_keystrokes("escape");
    assert_eq!((room.open_list(), room.is_writing()), (None, true));

    // Tab goes round the options, and the time starts again.
    room.cx.simulate_keystrokes("cmd-. tab");
    assert_eq!(room.open_list().unwrap().0, ["Small", "Big"]);
    room.cx.simulate_keystrokes("tab shift-tab down down enter");
    assert_eq!(room.chosen().as_deref(), Some("b"));
    room.pass();
    room.cx.simulate_keystrokes("enter");
    room.until_buttons("Mode: Ask, Model: Big");
    // The Enter that is held since does not send the prompt.
    hold(&mut room);
    assert_eq!(
        (room.is_writing(), room.written()),
        (true, "a draft".into())
    );
    assert_eq!(room.state(), Some(ChatState::Ready));

    // The one that does not ask is in the colour of a warning, for as long as it is on.
    room.cx.simulate_keystrokes("cmd-. down down down");
    room.pass();
    room.cx.simulate_keystrokes("enter");
    room.until_buttons("! Mode: Bypass permissions, Model: Big");
}

#[gpui::test]
fn what_the_agent_changes_or_refuses_is_said_until_the_next_prompt(cx: &mut TestAppContext) {
    let options = json!({"configOptions": [mode("ask"), model("s")]});
    let mut room = open_with("news", &options, &["--set=refuse"], cx);
    room.run(&told(&[mode("all"), model("s")]));
    assert_eq!(room.buttons(), "! Mode: Bypass permissions, Model: Small");
    assert_eq!(room.news(), 1);
    assert!(room.cx.debug_bounds("agent-option-news").is_some());
    room.click("agent-option-news-seen");
    assert_eq!(room.news(), 0);

    room.click("agent-option-1");
    room.pass();
    room.click("agent-value-1");
    room.until_buttons("! Mode: Bypass permissions, Model: Small");
    assert_eq!(room.news(), 1);
    assert!(room.cx.debug_bounds("agent-option-why").is_some());
    room.run("say hi");
    assert_eq!(room.news(), 0);
    // It is on also when the agent does not give it any more as a mode.
    let mut other = mode("all");
    other["category"] = Value::Null;
    room.run(&told(&[model("s"), other]));
    assert_eq!(room.buttons(), "! Mode: Bypass permissions, Model: Small");
}

#[gpui::test]
fn a_list_that_changes_while_it_is_open_is_as_the_agent_says_now(cx: &mut TestAppContext) {
    let options = json!({"configOptions": [mode("ask"), model("s")]});
    let mut room = open_with("changes-open", &options, &[], cx);
    let other = list(
        "model",
        "Model",
        "b",
        &[("b", "Big"), ("s", "Small"), ("h", "Huge")],
    );
    // The agent goes on when what it asks is answered.
    let ask = format!("ask {}", json!({"toolCallId": "a", "title": "Go on"}));
    let script = [
        ask.clone(),
        told(&[other]),
        ask,
        told(&[mode("ask")]),
        "hold".into(),
    ];
    room.send(&script.join("\n"));
    room.until_question();
    room.cx.simulate_input("a draft");
    room.cx.simulate_keystrokes("cmd-. tab down down");
    room.pass();
    let go_on = |room: &mut Room, expected: &str| {
        room.let_go_on();
        room.until_buttons(expected);
    };
    go_on(&mut room, "Model: Big");
    let names = vec!["Big".into(), "Small".into(), "Huge".into()];
    assert_eq!(room.open_list(), Some((names, Some("b".into()))));
    // The time starts again.
    room.cx.simulate_keystrokes("down enter");
    room.press("agent-value-2", 1, false);
    assert_eq!(room.chosen().as_deref(), Some("s"));
    // It is not there any more: what is typed on is for nobody.
    go_on(&mut room, "Mode: Ask");
    assert_eq!(room.open_list(), None);
    room.pass();
    room.cx.simulate_keystrokes("down enter z");
    assert_eq!(
        (room.written(), room.is_writing()),
        ("a draft".into(), false)
    );
}

#[gpui::test]
fn a_long_list_is_searched_and_names_that_read_the_same_are_told_apart(cx: &mut TestAppContext) {
    let mut values: Vec<_> = (0..400)
        .map(|at| (format!("m{at}"), format!("Model {at}")))
        .collect();
    values.push(("x-1".into(), "Twin\u{202e}".into()));
    values.push(("x-2".into(), "Twin\u{200b}".into()));
    values.push(("yolo".into(), format!("Zz {}", "long ".repeat(100))));
    let pairs: Vec<_> = values.iter().map(|(id, name)| (&**id, &**name)).collect();
    let options = json!({"configOptions": [list("model", "Model", "x-2", &pairs)]});
    let mut room = open_with("long", &options, &[], cx);
    assert_eq!(room.buttons(), "Model: Twin\u{fffd} (x-2)");
    room.cx.simulate_keystrokes("cmd-.");
    assert_eq!(room.open_list().unwrap().0.len(), 300);
    assert_eq!(room.chosen(), None);
    room.cx.simulate_input("Model 377");
    let (names, chosen) = room.open_list().unwrap();
    assert_eq!((&*names[0], chosen.as_deref()), ("Model 377", Some("m377")));
    // One that seems not to ask is not chosen by what is typed.
    room.cx.simulate_keystrokes("cmd-a");
    room.cx
        .simulate_keystrokes("backspace backspace backspace backspace backspace");
    room.cx
        .simulate_keystrokes("backspace backspace backspace backspace");
    room.cx.simulate_input("yolo");
    let (names, chosen) = room.open_list().unwrap();
    assert_eq!((names.len(), chosen), (1, None));
    assert!(names[0].chars().count() <= 80, "{names:?}");
    room.pass();
    room.cx.simulate_keystrokes("enter down enter");
    room.until_buttons(&format!("! Model: {}", names[0]));
}

#[gpui::test]
fn it_is_there_while_the_agent_works_and_asks_and_not_after_its_end(cx: &mut TestAppContext) {
    let options = json!({"configOptions": [model("s")], "modes": {"currentModeId": "ask",
        "availableModes": [{"id": "ask", "name": "Ask"}, {"id": "all", "name": "Full access"}]}});
    let mut room = open_with("works", &options, &[], cx);
    assert_eq!(room.buttons(), "Mode: Ask, Model: Small");
    room.cx.simulate_resize(gpui::size(px(700.0), px(420.0)));
    let ask = json!({"toolCallId": "a", "title": "Run it"});
    room.send(&format!("ask {ask}\nexit"));
    room.until_question();
    room.pass();
    // In a low window the mode is in view beside the question, and takes nothing from it: what is
    // asked is as high as with an agent that has no options.
    let view = room.cx.update(|window, _| window.viewport_size().height);
    let mode = room.drawn_at("agent-option-0");
    let stop = room.drawn_at("agent-stop");
    assert!(mode.top() >= stop.top() - px(4.0) && mode.bottom() <= stop.bottom() + px(4.0));
    assert!(mode.right() <= stop.left() && stop.bottom() < view);
    let question = room.drawn_at("agent-question");
    let answers = room.drawn_at("agent-question-answers");
    assert!(answers.bottom() <= question.bottom() && question.bottom() < stop.top());
    // The mode can be changed, which answers nothing; nor does the press that closes the list.
    room.click("agent-option-0");
    room.pass();
    let list = room.cx.debug_bounds("agent-option-list").unwrap();
    assert!(list.top() >= px(0.0) && list.bottom() <= view);
    room.click("agent-value-1");
    room.until_buttons("! Mode: Full access, Model: Small");
    room.cx.simulate_resize(gpui::size(px(1200.0), px(900.0)));
    room.click("agent-option-1");
    room.pass();
    // It closes the list, and stops nothing.
    room.click("agent-stop");
    assert_eq!(room.open_list(), None);
    assert_eq!(room.chat(|it| it.asked().len()), Some(1));
    room.click("agent-answer-0");
    room.until(ChatState::Over);
    assert_eq!(room.buttons(), "");
    // What the user chose does not come back by itself.
    room.click("agent-start-again");
    room.until_buttons("Mode: Ask, Model: Small");
}

/// What the agent asks for in a low window with the panel as narrow as this.
fn ask_in_a_low_window(room: &mut Room, width: f32) {
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.resize(px(width));
        cx.notify();
    });
    room.cx.simulate_resize(gpui::size(px(1100.0), px(420.0)));
    let ask = json!({"toolCallId": "a", "title": "Run it"});
    room.send(&format!("ask {ask}"));
    room.until_question();
}

#[gpui::test]
fn the_mode_that_is_on_is_in_view_whatever_comes_before_it(cx: &mut TestAppContext) {
    let may = |id: &str, current: &str| {
        let values = [("no", "No"), ("yolo", "Yolo")];
        list(id, id, current, &values)
    };
    let harmless = |name: &str, current: &str, values: &[(&str, &str)]| {
        let mut mode = list("how", name, current, values);
        mode["category"] = "mode".into();
        mode
    };
    let long = "How much the agent does by itself before it asks you";
    let values = [("lesen", "Lesen"), ("alles", "Alles erlauben")];
    let options = json!({"configOptions": [model("s"), may("one", "no"), may("two", "no"),
        may("three", "no"), harmless(long, "alles", &values), may("four", "yolo")]});
    let mut room = open_with("in-view", &options, &[], cx);
    let expected =
        format!("! four: Yolo, {long}: Alles erlauben, Model: Small, one: No, two: No, three: No");
    assert_eq!(room.buttons(), expected);
    ask_in_a_low_window(&mut room, 220.0);
    let stop = room.drawn_at("agent-stop");
    let panel = room.drawn_at("agent-options");
    for name in ["agent-option-at-0", "agent-option-at-1"] {
        let value = room.drawn_at(name);
        assert!(value.right() <= stop.left(), "{name}");
        assert!(value.top() >= panel.top() && value.bottom() <= panel.bottom());
        // The name of the option has what the value leaves it.
        assert!(value.size.width > px(15.0), "{name}: {value:?}");
    }
    let shown = room.drawn_at("agent-option-at-1").size.width;
    assert!(shown > px(65.0), "{shown:?}");

    // As many as are in view do not ask, and the mode is one of them all the same.
    let mode = harmless("Mode", "lesen", &values);
    let all = ["a", "b", "c", "d"].map(|it| may(it, "yolo"));
    let mut all: Vec<_> = all.into_iter().chain([mode]).collect();
    room.let_go_on();
    room.until(ChatState::Ready);
    room.click("agent-prompt");
    room.run(&told(&all));
    let expected = "! a: Yolo, ! b: Yolo, Mode: Lesen, ! c: Yolo, ! d: Yolo";
    assert_eq!(room.buttons(), expected);
    // Of those for which there is no room while something is asked, it says how many.
    assert!(room.cx.debug_bounds("agent-options-out").is_none());
    room.send(&format!(
        "ask {}",
        json!({"toolCallId": "b", "title": "Again"})
    ));
    room.until_question();
    let (more, stop) = (
        room.drawn_at("agent-options-out"),
        room.drawn_at("agent-stop"),
    );
    assert!(more.right() <= stop.left());
    room.let_go_on();
    room.until(ChatState::Ready);

    // What has nothing to read in its name has its id.
    all = vec![harmless(" ", "x", &[("x", ""), ("y", "\n")])];
    room.run(&told(&all));
    assert_eq!(room.buttons(), "how: x");
    room.click("agent-option-0");
    assert_eq!(room.open_list().unwrap().0, ["x", "y"]);
}

#[gpui::test]
fn a_list_that_is_left_is_closed_and_enter_sends_nothing(cx: &mut TestAppContext) {
    let options = json!({"configOptions": [mode("ask"), model("s")]});
    let mut room = open_with("left", &options, &[], cx);
    room.cx.update(|window, _| window.activate_window());
    room.cx.simulate_input("a draft");
    room.cx.simulate_keystrokes("cmd-.");
    room.pass();
    room.cx.simulate_keystrokes("down down");
    assert_eq!(room.chosen().as_deref(), Some("plan"));
    // To another window and back: the key was for the list.
    room.cx.deactivate_window();
    room.cx.run_until_parked();
    assert_eq!((room.open_list(), room.is_writing()), (None, false));
    // It is in the panel, where the shortcuts work, and not in the list that is gone.
    let is_in_panel = |it: &mut AgentsPanel, window: &mut Window, _: &mut Context<AgentsPanel>| {
        it.focus_handle.is_focused(window)
    };
    assert!(room.panel.update_in(room.cx, is_in_panel));
    room.cx.update(|window, _| window.activate_window());
    room.pass();
    room.cx.simulate_keystrokes("enter");
    assert_eq!(
        (room.state(), room.written()),
        (Some(ChatState::Ready), "a draft".into())
    );
    assert_eq!(room.buttons(), "Mode: Ask, Model: Small");

    // The keyboard goes elsewhere, and stays there.
    room.click("agent-option-1");
    assert!(room.open_list().is_some());
    room.panel.update_in(room.cx, |it, window, cx| {
        window.focus(&it.prompt.focus_handle(cx));
    });
    assert_eq!((room.open_list(), room.is_writing()), (None, true));
    // A list of a chat that is not there any more.
    room.click("agent-option-1");
    room.pass();
    let can = room.panel.update(room.cx, |it, cx| {
        let before = it.can_choose(cx);
        it.chat.update(cx, AgentChat::leave);
        [before, it.can_choose(cx)]
    });
    assert_eq!(can, [true, false]);
}

#[gpui::test]
fn the_list_of_a_mode_says_what_is_known_and_typing_chooses_nothing_in_it(cx: &mut TestAppContext) {
    let many: Vec<_> = (0..10)
        .map(|at| (format!("m{at}"), format!("Modus {at}")))
        .collect();
    let mut values: Vec<_> = many.iter().map(|(id, name)| (&**id, &**name)).collect();
    values.push(("alles", "Alles erlauben"));
    values.push(("yolo", "Yolo"));
    let model = list("model", "Model", "m1", &values);
    let mut mode = list("mode", "Modus", "m3", &values);
    mode["category"] = "mode".into();
    let options = json!({"configOptions": [model, mode]});
    let mut room = open_with("of-mode", &options, &[], cx);
    room.cx.simulate_input("a draft");
    // Of a model the best that is found is chosen.
    room.click("agent-option-1");
    room.cx.simulate_input("al");
    assert_eq!(room.chosen().as_deref(), Some("alles"));
    assert!(room.cx.debug_bounds("agent-option-of-mode").is_none());
    // Tab goes on from the field, and back.
    room.cx.simulate_keystrokes("tab");
    room.pass();
    room.cx.simulate_input("al");
    let names = vec!["Alles erlauben".to_owned()];
    assert_eq!(room.open_list(), Some((names, None)));
    assert!(room.cx.debug_bounds("agent-option-of-mode").is_some());
    room.cx.simulate_keystrokes("enter");
    assert_eq!(room.chosen(), None);
    room.cx.simulate_keystrokes("shift-tab");
    room.cx.simulate_input("yo");
    assert_eq!(room.open_list().unwrap(), (vec!["Yolo".into()], None));
    assert!(room.cx.debug_bounds("agent-value-unasked-0").is_some());
    room.cx.simulate_keystrokes("escape");
    assert_eq!(room.written(), "a draft");
    // With the arrows it is.
    room.cx.simulate_keystrokes("cmd-.");
    room.cx.simulate_input("al");
    room.pass();
    room.cx.simulate_keystrokes("down enter");
    room.until_buttons("Modus: Alles erlauben, Model: Modus 1");
}

#[gpui::test]
fn a_press_is_forgotten_when_the_list_changes_and_the_whole_name_is_by_the_pointer(
    cx: &mut TestAppContext,
) {
    let mut room = open_with("press", &json!({"configOptions": [model("s")]}), &[], cx);
    let at = room.drawn_at("agent-option-0").center();
    room.cx.simulate_mouse_move(at, None, Modifiers::default());
    room.pass();
    assert!(room.cx.debug_bounds("agent-option-whole").is_some());

    let ask = json!({"toolCallId": "a", "title": "Go on"});
    room.send(&format!("ask {ask}\n{}\nhold", told(&[model("b")])));
    room.until_question();
    room.click("agent-option-0");
    room.pass();
    let at = room.drawn_at("agent-value-0").center();
    let (left, none) = (MouseButton::Left, Modifiers::default());
    room.cx.simulate_mouse_down(at, left, none);
    room.let_go_on();
    room.until_buttons("Model: Big");
    room.pass();
    room.cx.simulate_mouse_up(at, left, none);
    assert!(room.open_list().is_some());
    assert_eq!(room.buttons(), "Model: Big");
}

#[gpui::test]
fn the_options_are_changed_in_a_window_of_the_panel_too(cx: &mut TestAppContext) {
    let options = json!({"configOptions": [mode("ask"), model("s")]});
    let mut room = open_with("own-window", &options, &[], cx);
    room.click("secondary-dock-pop-out");
    let handle = *room.cx.windows().last().unwrap();
    // From the main window.
    room.cx.dispatch_action(ChangeAgentOptions);
    room.pass();
    let panel = room.panel.clone();
    let mut own = VisualTestContext::from_window(handle, room.cx);
    let is_open = |own: &mut VisualTestContext| {
        own.run_until_parked();
        panel.read_with(own, |it, _| it.selectors.choosing.is_some())
    };
    assert!(is_open(&mut own));
    own.simulate_keystrokes("down down enter");
    assert!(!is_open(&mut own));
    room.until_buttons("Mode: Plan, Model: Small");
    // And from that one, where the prompt has the keyboard again.
    own.dispatch_action(ChangeAgentOptions);
    assert!(is_open(&mut own));
    own.simulate_keystrokes("escape");
    assert!(!is_open(&mut own));
    let is_writing = panel.update_in(&mut own, |it, window, cx| {
        it.prompt.focus_handle(cx).is_focused(window)
    });
    assert!(is_writing);
}

#[gpui::test]
fn a_mode_that_is_not_in_the_list_is_shown_and_can_be_left(cx: &mut TestAppContext) {
    let options = json!({"configOptions": [mode("ask"), model("s")]});
    let mut room = open_with("not-listed", &options, &[], cx);
    let bypass = json!({"sessionUpdate": "current_mode_update",
        "currentModeId": "bypassPermissions"});
    room.run(&format!("update {bypass}"));
    room.run("say on");
    assert_eq!(room.buttons(), "! Mode: bypassPermissions, Model: Small");
    room.click("agent-option-0");
    room.pass();
    room.click("agent-value-0");
    room.until_buttons("Mode: Ask, Model: Small");
}

/// Codex and Claude Code begin so.
#[gpui::test]
fn a_chat_that_begins_in_auto_has_the_warning_and_no_news(cx: &mut TestAppContext) {
    let values = [("read-only", "Read-only"), ("agent", "Auto review")];
    let mut mode = list("mode", "Mode", "agent", &values);
    mode["category"] = "mode".into();
    let efforts = [("auto", "Auto"), ("high", "High")];
    let models = [("auto", "Auto"), ("b", "Big")];
    let options = json!({"configOptions": [list("model", "Model", "auto", &models), mode,
        list("effort", "Effort", "auto", &efforts)]});
    let mut room = open_with("auto", &options, &[], cx);
    // The same word is no warning of a model.
    let shown = "! Mode: Auto review, Model: Auto, Effort: Auto";
    assert_eq!(room.buttons(), shown);
    room.run("say on");
    assert_eq!((room.buttons(), room.told()), (shown.into(), String::new()));
    assert!(room.cx.debug_bounds("agent-option-news").is_none());
    room.click("agent-option-0");
    assert!(room.cx.debug_bounds("agent-value-unasked-0").is_none());
    assert!(room.cx.debug_bounds("agent-value-unasked-1").is_some());
}

#[gpui::test]
fn options_that_are_left_out_are_said_also_when_there_is_no_second_row(cx: &mut TestAppContext) {
    let same = vec![mode("ask"); 60];
    let mut room = open_with("cut", &json!({"configOptions": same}), &[], cx);
    assert_eq!(room.buttons(), "Mode: Ask");
    assert!(room.cx.debug_bounds("agent-options-others").is_none());
    assert!(room.cx.debug_bounds("agent-options-cut").is_some());
}

#[gpui::test]
fn after_escape_the_keyboard_is_where_it_was_before_the_command(cx: &mut TestAppContext) {
    let options = json!({"configOptions": [mode("ask")]});
    let mut room = open_with("escape", &options, &[], cx);
    room.cx.simulate_input("a draft");
    let path = room.work().join("a.txt");
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.open_file(&path, window, cx);
    });
    room.cx.run_until_parked();
    let focused = |room: &mut Room| room.cx.update(|window, cx| window.focused(cx));
    let before = focused(&mut room);
    assert!(before.is_some() && !room.is_writing());
    room.cx.dispatch_action(ChangeAgentOptions);
    room.pass();
    assert!(room.open_list().is_some());
    room.cx.simulate_keystrokes("escape");
    assert_eq!(room.open_list(), None);
    assert!(focused(&mut room) == before);
    room.cx.simulate_keystrokes("enter");
    assert_eq!(
        (room.state(), room.written()),
        (Some(ChatState::Ready), "a draft".into())
    );
}
