//! What is typed on when a question over the window goes without an answer of the user, with the
//! keyboard before it in the prompt, in a file and in a terminal.

use xm_ssh::QuestionKind;

use super::*;
use crate::tests::let_go_of_enter;
use crate::{Answer, MoveTabToNewWindow, NewTerminal, ProcessQuestion, Question};

type Answered = async_channel::Receiver<Option<String>>;

const PLACES: [&str; 3] = ["prompt", "file", "terminal"];

impl Room<'_> {
    /// Has the keyboard there, as the user has it.
    fn write_in(&mut self, place: &str) {
        match place {
            "prompt" => self.cx.dispatch_action(ShowAgents),
            "file" => self.workspace.update_in(self.cx, |it, window, cx| {
                it.focus_active_tab(window, cx);
            }),
            _ => self.cx.dispatch_action(NewTerminal),
        }
        self.cx.run_until_parked();
    }

    /// The user begins to type the answer to the question of a process.
    fn ask_for_secret(&mut self) -> Answered {
        let answered = ask(1, QuestionKind::Secret, self.cx);
        self.cx.simulate_input("s3c");
        assert_eq!(shown(&self.workspace, self.cx), Some(("1".into(), 3)));
        answered
    }

    fn entries(&mut self) -> usize {
        let entries = |it: &Chat| it.session().unwrap().conversation().entries().len();
        self.chat(entries).unwrap()
    }
}

fn ask(id: u64, kind: QuestionKind, cx: &mut VisualTestContext) -> Answered {
    let question = ProcessQuestion {
        id,
        title: "Cards: sh asks".into(),
        text: id.to_string().into(),
        kind,
    };
    let answered = cx.cx.update(|cx| crate::ask_for_process(question, cx));
    cx.run_until_parked();
    answered
}

fn withdraw(id: u64, cx: &mut VisualTestContext) {
    cx.cx.update(|cx| crate::withdraw_process_question(id, cx));
    cx.run_until_parked();
}

/// What the question over the window says, and how much is typed in it.
fn shown(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<(String, usize)> {
    cx.run_until_parked();
    workspace.read_with(cx, |it, _| it.ssh_question_shown())
}

/// Enter or Escape comes again, as it is held.
fn hold(key: &str, cx: &mut VisualTestContext) {
    cx.simulate_event(gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse(key).unwrap(),
        is_held: true,
    });
}

/// Whether the keyboard of the window at hand is for nobody.
fn is_nowhere(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    cx.run_until_parked();
    cx.update(|window, cx| workspace.read(cx).nowhere.has_keyboard(window))
}

/// Whether that was drawn, now or before: what is gone is still told.
fn is_drawn(name: &'static str, cx: &mut VisualTestContext) -> bool {
    cx.run_until_parked();
    cx.debug_bounds(name).is_some()
}

#[gpui::test]
fn the_rest_of_a_secret_goes_nowhere_when_its_question_is_withdrawn(cx: &mut TestAppContext) {
    let mut room = open_chat("over-window", &[], cx);
    install::with_terminals("/bin/cat".into(), &mut room);
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.open_file(room.folder.0.join("work/a.txt"), window, cx);
    });
    room.write_in("prompt");
    room.cx.simulate_input("a draft");
    for place in PLACES {
        room.write_in(place);
        let answered = room.ask_for_secret();
        withdraw(1, room.cx);
        assert_eq!(answered.try_recv(), Ok(None));
        // It is said, for as long as it is so.
        assert!(is_nowhere(&room.workspace, room.cx), "{place}");
        room.cx.simulate_input("ret");
        room.cx.simulate_keystrokes("enter");
        assert!(is_nowhere(&room.workspace, room.cx), "{place}");
        // It is given back with Escape.
        room.cx.simulate_keystrokes("escape");
        assert!(!is_nowhere(&room.workspace, room.cx), "{place}");
        room.cx.simulate_input("!");
        room.cx.run_until_parked();
    }
    room.until_printed("!");
    let printed = room.terminal(TerminalPanel::text).unwrap();
    assert_eq!(printed.trim(), "!");
    assert_eq!(
        (room.written(), text_of(&room.workspace, room.cx)),
        ("a draft!".into(), "!".into())
    );
    assert_eq!((room.state(), room.entries()), (Some(ChatState::Ready), 0));

    // Or with a click, and a command.
    room.ask_for_secret();
    withdraw(1, room.cx);
    room.click("agent-prompt");
    assert!(!is_nowhere(&room.workspace, room.cx));
    room.ask_for_secret();
    withdraw(1, room.cx);
    room.cx.dispatch_action(ShowAgents);
    assert!(!is_nowhere(&room.workspace, room.cx));
    room.cx.simulate_input("?");
    assert_eq!(room.written(), "a draft!?");
}

#[gpui::test]
fn an_enter_that_is_held_since_a_secret_does_not_send_the_prompt(cx: &mut TestAppContext) {
    let mut room = open_chat("over-window-held", &[], cx);
    room.cx.simulate_input("a draft");
    let elsewhere = |cx: &mut VisualTestContext| {
        cx.executor().advance_clock(Duration::from_secs(2));
    };
    let another = |cx: &mut VisualTestContext| cx.simulate_keystrokes("x backspace");
    // Nobody heard it, and it is pressed again: that one is lost, and no more.
    let again = |cx: &mut VisualTestContext| cx.simulate_keystrokes("enter");
    let ways: [&dyn Fn(&mut VisualTestContext); 4] =
        [&let_go_of_enter, &elsewhere, &another, &again];
    for (at, is_over) in ways.into_iter().enumerate() {
        let answered = room.ask_for_secret();
        room.cx.simulate_keystrokes("enter");
        assert_eq!(answered.try_recv(), Ok(Some("s3c".into())));
        for _ in 0..4 {
            room.let_pass(Duration::from_millis(1800));
            hold("enter", room.cx);
            assert_eq!((room.written(), room.entries()), ("a draft".into(), at * 2));
        }
        is_over(room.cx);
        room.cx.simulate_keystrokes("enter");
        room.until(ChatState::Ready);
        assert_eq!(room.written(), "", "{at}");
        room.cx.simulate_input("a draft");
    }
}

#[gpui::test]
fn the_next_question_does_not_take_what_is_typed_for_the_one_before(cx: &mut TestAppContext) {
    use QuestionKind::{Secret, Text, YesOrNo};
    let (workspace, cx) = open_workspace(cx);
    // Said only where it is so, and something is typed.
    let _asked = [(1, Secret), (2, YesOrNo)].map(|(id, kind)| ask(id, kind, cx));
    assert!(!is_drawn("ssh-another", cx));
    withdraw(1, cx);
    assert_eq!(shown(&workspace, cx), Some(("2".into(), 0)));
    assert!(!is_drawn("ssh-another", cx) && !is_drawn("keyboard-nowhere", cx));
    cx.simulate_keystrokes("escape");
    let connect = |cx: &mut VisualTestContext| {
        let question = xm_ssh::Question {
            text: "ssh".into(),
            machine: xm_ssh::Destination::parse("ana@build").unwrap(),
            kind: Secret,
        };
        workspace.update_in(cx, |it, window, cx| it.ask_ssh(question, window, cx))
    };
    // All that may be of the one before, and then what is for this one.
    let answer = |says: &str, way: &str, answered: &Answered, cx: &mut VisualTestContext| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("pasted".into()));
        cx.simulate_input("ret");
        cx.simulate_keystrokes("backspace cmd-v enter");
        assert_eq!(shown(&workspace, cx), Some((says.into(), 0)));
        assert!(answered.try_recv().is_err() && is_drawn("ssh-another", cx));
        match way {
            "tab" => cx.simulate_keystrokes("tab"),
            _ => {
                let field = cx.debug_bounds("ssh-secret").unwrap().center();
                cx.simulate_click(field, Modifiers::default());
            }
        }
        cx.simulate_input("ana");
        cx.simulate_keystrokes("enter");
        assert_eq!(answered.try_recv(), Ok(Some("ana".into())));
    };
    for way in ["tab", "click"] {
        // The one that waited.
        let (_first, second) = (ask(1, Secret, cx), ask(2, Text, cx));
        cx.simulate_input("s3c");
        withdraw(1, cx);
        answer("2", way, &second, cx);

        // One that comes when there is none.
        ask(1, Secret, cx);
        withdraw(1, cx);
        let later = ask(2, Text, cx);
        answer("2", way, &later, cx);

        // Those of a connection do not wait. What was put off comes back empty, after an
        // answer of the user, and is for what is typed then.
        let first = ask(1, Secret, cx);
        cx.simulate_input("s3c");
        let given_up = connect(cx);
        let connection = connect(cx);
        assert_eq!(given_up.try_recv(), Ok(None));
        answer("ssh", way, &connection, cx);
        assert_eq!(shown(&workspace, cx), Some(("1".into(), 0)));
        cx.simulate_input("x");
        cx.simulate_keystrokes("enter");
        assert_eq!(first.try_recv(), Ok(Some("x".into())));
        assert_eq!(shown(&workspace, cx), None);
    }
    // The keyboard is back where it was before all of them.
    cx.simulate_input("!");
    assert_eq!(text_of(&workspace, cx), "!");

    // A key that went down for something else does not answer.
    let answered = ask(1, Secret, cx);
    hold("enter", cx);
    hold("escape", cx);
    assert!(answered.try_recv().is_err());
    // Escape gives up also one that takes nothing yet.
    withdraw(1, cx);
    let answered = ask(2, Secret, cx);
    cx.simulate_keystrokes("escape");
    assert_eq!(answered.try_recv(), Ok(None));
    cx.simulate_input("?");
    assert_eq!(text_of(&workspace, cx), "!?");
}

fn text_of(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    workspace.read_with(cx, |it, cx| {
        let view = it.area.pane.read(cx).active_view().unwrap().clone();
        let editor = view.downcast::<Editor>().unwrap();
        editor.read(cx).buffer().text()
    })
}

#[gpui::test]
fn the_keyboard_goes_back_to_the_prompt_after_all_that_was_asked(cx: &mut TestAppContext) {
    let mut room = open_chat("over-window-back", &[], cx);
    let told = Told::default();
    let close = |popup, cx: &mut VisualTestContext| {
        cx.cx.update(|cx| crate::close_question(&popup, cx));
        cx.run_until_parked();
    };
    // The next one is answered, or goes too.
    for (is_answered, wanted) in [(true, "1"), (false, "12")] {
        room.write_in("prompt");
        let _asked = [1, 2].map(|id| ask(id, QuestionKind::Secret, room.cx));
        withdraw(1, room.cx);
        match is_answered {
            true => room.cx.simulate_keystrokes("tab x enter"),
            false => {
                withdraw(2, room.cx);
                room.cx.simulate_keystrokes("escape");
            }
        }
        room.cx.simulate_input(&wanted[wanted.len() - 1..]);
        assert_eq!(room.written(), wanted);
    }
    // What a plugin asked, one in the place of another.
    plugin_asks(&told, room.cx);
    let second = plugin_asks(&told, room.cx);
    close(second, room.cx);
    room.cx.simulate_keystrokes("escape");
    room.cx.simulate_input("3");
    assert_eq!(room.written(), "123");
    // And a secret over that.
    plugin_asks(&told, room.cx);
    ask(1, QuestionKind::Secret, room.cx);
    withdraw(1, room.cx);
    room.cx.simulate_keystrokes("escape");
    room.cx.simulate_input("4");
    assert_eq!(room.written(), "1234");
}

/// What a plugin asks in the place of the command palette, and the answers to it.
type Told = std::rc::Rc<std::cell::RefCell<Vec<String>>>;

fn plugin_asks(told: &Told, cx: &mut VisualTestContext) -> WeakEntity<crate::QuestionPopup> {
    let question = Question::Type {
        title: "The name".into(),
        value: String::new(),
        placeholder: "".into(),
    };
    let (typed, answered) = (told.clone(), told.clone());
    let typed = move |text: &str, _: &mut App| typed.borrow_mut().push(text.into());
    let answered = move |answer: Answer, _: &mut App| {
        answered.borrow_mut().push(format!("{answer:?}"));
    };
    let popup = cx
        .cx
        .update(|cx| crate::ask_user(question, typed, answered, cx));
    cx.run_until_parked();
    popup.unwrap()
}

#[gpui::test]
fn what_a_plugin_asks_does_not_take_what_is_typed_for_the_one_before(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    let told = Told::default();
    let take = |told: &Told| std::mem::take(&mut *told.borrow_mut());
    plugin_asks(&told, cx);
    assert!(!is_drawn("question-another", cx));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    take(&told);
    for way in ["tab", "click"] {
        for before in ["secret", "plugin"] {
            match before {
                "secret" => {
                    ask(1, QuestionKind::Secret, cx);
                    cx.simulate_input("s3c");
                    withdraw(1, cx);
                }
                _ => {
                    plugin_asks(&told, cx);
                    cx.simulate_input("s");
                    assert_eq!(take(&told), ["s"]);
                }
            }
            plugin_asks(&told, cx);
            take(&told);
            cx.simulate_input("ret");
            cx.simulate_keystrokes("enter");
            assert_eq!(take(&told), [""; 0], "{way} {before}");
            assert!(is_drawn("question-another", cx));
            match way {
                "tab" => cx.simulate_keystrokes("tab"),
                _ => {
                    let line = cx.debug_bounds("question-another").unwrap().center();
                    cx.simulate_click(line, Modifiers::default());
                }
            }
            cx.simulate_input("a");
            // It was down since something else.
            hold("enter", cx);
            assert_eq!(take(&told), ["a"], "{way} {before}");
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
            assert_eq!(take(&told), ["Text(\"a\")"], "{way} {before}");
        }
    }
    // One of ssh that comes over it.
    plugin_asks(&told, cx);
    cx.simulate_input("s");
    ask(1, QuestionKind::Secret, cx);
    cx.simulate_input("ret");
    assert_eq!(shown(&workspace, cx), Some(("1".into(), 0)));
    cx.simulate_keystrokes("escape");

    // Its plugin takes it away.
    let popup = plugin_asks(&told, cx);
    cx.simulate_input("s");
    cx.cx.update(|cx| crate::close_question(&popup, cx));
    assert!(is_nowhere(&workspace, cx));
    // Nothing behind what says it is clicked.
    let said = cx.debug_bounds("keyboard-nowhere").unwrap().center();
    cx.simulate_click(said, Modifiers::default());
    assert!(is_nowhere(&workspace, cx));
    cx.simulate_input("ret");
    cx.simulate_keystrokes("enter escape");
    cx.simulate_input("!");
    assert_eq!(text_of(&workspace, cx), "!");
}

#[gpui::test]
fn the_keyboard_is_nowhere_in_the_window_of_the_question(cx: &mut TestAppContext) {
    let (workspace, main) = open_workspace(cx);
    let main_window = main.update(|window, _| window.window_handle());
    workspace.update_in(main, |it, window, cx| it.open_untitled_tab(window, cx));
    main.dispatch_action(MoveTabToNewWindow);
    main.run_until_parked();
    let detached = main.update(|_, cx| *cx.windows().last().unwrap());
    assert!(detached != main_window);
    let mut other = VisualTestContext::from_window(detached, main);
    let mut main = VisualTestContext::from_window(main_window, &other);

    // One over the main window, for whoever is in the other.
    other.update(|window, _| window.activate_window());
    ask(1, QuestionKind::Secret, &mut other);
    withdraw(1, &mut other);
    assert!(is_nowhere(&workspace, &mut main));
    assert!(is_drawn("keyboard-nowhere", &mut main));
    assert!(!is_nowhere(&workspace, &mut other));
    main.simulate_input("ret");

    // And one in the other: each says it, until there is a place in it.
    other.update(|window, _| window.activate_window());
    other.run_until_parked();
    let popup = plugin_asks(&Told::default(), &mut other);
    other.cx.update(|cx| crate::close_question(&popup, cx));
    assert!(is_nowhere(&workspace, &mut other));
    assert!(is_drawn("keyboard-nowhere", &mut other));
    other.simulate_input("ret");
    // What had the keyboard there is not in this window: it goes to the tab in use.
    main.simulate_keystrokes("escape");
    main.run_until_parked();
    assert!(!is_nowhere(&workspace, &mut other));
    other.simulate_input("!");
    assert_eq!(text_of(&workspace, &mut other), "!");
}

#[gpui::test]
fn a_question_comes_over_another_window_than_the_one_typed_in(cx: &mut TestAppContext) {
    let (workspace, main) = open_workspace(cx);
    let main_window = main.update(|window, _| window.window_handle());
    workspace.update_in(main, |it, window, cx| it.open_untitled_tab(window, cx));
    main.dispatch_action(MoveTabToNewWindow);
    main.run_until_parked();
    let detached = main.update(|_, cx| *cx.windows().last().unwrap());
    let mut other = VisualTestContext::from_window(detached, main);
    let mut main = VisualTestContext::from_window(main_window, &other);
    let told = Told::default();

    // That of a process is over the main one.
    other.update(|window, _| window.activate_window());
    other.run_until_parked();
    let popup = plugin_asks(&told, &mut other);
    other.cx.update(|cx| crate::close_question(&popup, cx));
    assert!(is_nowhere(&workspace, &mut other));
    let answered = ask(1, QuestionKind::Text, &mut other);
    assert!(main.update(|_, cx| cx.active_window()) == Some(main_window));
    main.simulate_input("ret");
    main.simulate_keystrokes("enter");
    assert_eq!(shown(&workspace, &mut main), Some(("1".into(), 0)));
    assert!(answered.try_recv().is_err());

    // That of a plugin over the one with the editors in use.
    withdraw(1, &mut main);
    assert!(is_nowhere(&workspace, &mut main));
    workspace.update(&mut main, |it, cx| {
        let area = it.areas().find(|area| area.window == detached);
        let pane = area.unwrap().pane.clone();
        it.activate_pane(&pane, cx);
    });
    told.borrow_mut().clear();
    assert!(is_nowhere(&workspace, &mut main));
    plugin_asks(&told, &mut main);
    assert!(main.update(|_, cx| cx.active_window()) == Some(detached));
    other.simulate_input("ret");
    other.simulate_keystrokes("enter");
    assert_eq!(*told.borrow(), [""; 0]);
    other.simulate_keystrokes("tab");
    other.simulate_input("a");
    assert_eq!(*told.borrow(), ["a"]);

    // An Enter that answered there is heard there when it is up.
    other.simulate_keystrokes("enter");
    other.run_until_parked();
    hold("enter", &mut other);
    assert_eq!(text_of(&workspace, &mut other), "");
    let_go_of_enter(&mut other);
    other.simulate_keystrokes("enter");
    assert_eq!(text_of(&workspace, &mut other), "\n");
}

#[gpui::test]
fn who_asks_again_when_it_is_answered_is_answered_at_once(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    let told = Told::default();
    let question = || Question::Type {
        title: "The name".into(),
        value: String::new(),
        placeholder: "".into(),
    };
    let (first, second) = (told.clone(), told.clone());
    cx.cx.update(|cx| {
        let again = move |answer: Answer, cx: &mut App| {
            first.borrow_mut().push(format!("{answer:?}"));
            let told = move |answer: Answer, _: &mut App| {
                second.borrow_mut().push(format!("{answer:?}"));
            };
            crate::ask_user(question(), |_, _| {}, told, cx);
        };
        crate::ask_user(question(), |_, _| {}, again, cx)
    });
    cx.run_until_parked();
    cx.simulate_input("a");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.simulate_input("b");
    // It is held since the first.
    hold("enter", cx);
    assert_eq!(*told.borrow(), ["Text(\"a\")"]);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(*told.borrow(), ["Text(\"a\")", "Text(\"b\")"]);
    // And over what is behind.
    hold("enter", cx);
    assert_eq!(text_of(&workspace, cx), "");
}

#[gpui::test]
fn the_window_of_a_dock_hears_that_an_enter_is_up(cx: &mut TestAppContext) {
    let machine = crate::agents::tests::machine("over-window-dock");
    let shell = machine.join("shell");
    let script = "while read line; do echo got; done";
    crate::agents::tests::write_program(&shell, script);
    let mut room = open("over-window-dock", &[], cx);
    install::with_terminals(shell, &mut room);
    room.cx.dispatch_action(NewTerminal);
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.pop_out_bottom_dock(window, cx);
    });
    room.cx.run_until_parked();
    let dock = room.cx.update(|_, cx| *cx.windows().last().unwrap());
    let mut dock = VisualTestContext::from_window(dock, room.cx);

    plugin_asks(&Told::default(), room.cx);
    room.cx.simulate_keystrokes("enter");
    // The keyboard is in the terminal by the time it is up.
    dock.update(|window, _| window.activate_window());
    let panel = room
        .workspace
        .read_with(&dock, |it, _| it.terminal_panel())
        .unwrap();
    dock.update(|window, cx| {
        TerminalPanel::focus()(&panel.into(), window, cx);
    });
    let_go_of_enter(&mut dock);
    dock.simulate_keystrokes("enter");
    room.until_printed("got");
    crate::agents::tests::remove_machine(&machine);
}
