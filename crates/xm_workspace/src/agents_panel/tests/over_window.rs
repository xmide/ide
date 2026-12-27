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

    /// The user waits for the question of a process, and begins to type the answer.
    fn ask_for_secret(&mut self) -> Answered {
        pause(self.cx);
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
        process: id,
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

/// The user types nothing for so long that they are not in the middle of a word.
fn pause(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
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
        // answer of the user, who may type on for the connection.
        let first = ask(1, Secret, cx);
        cx.simulate_input("s3c");
        let given_up = connect(cx);
        let connection = connect(cx);
        assert_eq!(given_up.try_recv(), Ok(None));
        answer("ssh", way, &connection, cx);
        assert_eq!(shown(&workspace, cx), Some(("1".into(), 0)));
        cx.simulate_keystrokes("x enter tab x enter");
        assert_eq!(first.try_recv(), Ok(Some("x".into())));
        assert_eq!(shown(&workspace, cx), None);
        ends(1, cx);
    }
    // The keyboard is back where it was before all of them.
    cx.simulate_input("!");
    assert_eq!(text_of(&workspace, cx), "!");

    // A key that went down for something else does not answer.
    pause(cx);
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
            true => {
                room.cx.simulate_keystrokes("tab x enter");
                ends(2, room.cx);
            }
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
    // Also with another application in front.
    ask(1, QuestionKind::Secret, cx);
    withdraw(1, cx);
    cx.deactivate_window();
    plugin_asks(&told, cx);
    take(&told);
    cx.simulate_input("ret");
    assert_eq!(take(&told), [""; 0]);
    cx.simulate_keystrokes("escape");
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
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
    pause(&mut other);
    let popup = plugin_asks(&Told::default(), &mut other);
    other.cx.update(|cx| crate::close_question(&popup, cx));
    assert!(is_nowhere(&workspace, &mut other));
    assert!(is_drawn("keyboard-nowhere", &mut other));
    other.simulate_input("ret");
    // Also when a file is shown in it.
    workspace.update_in(&mut other, |it, window, cx| {
        it.open_untitled_tab(window, cx);
    });
    other.simulate_input("ret");
    assert!(is_nowhere(&workspace, &mut other));
    assert_eq!(text_of(&workspace, &mut other), "");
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
    other.update(|window, cx| {
        let pane = workspace.read(cx).area.pane.clone();
        let target = pane.read(cx).focus_target();
        target.focus(window);
    });
    assert!(!is_nowhere(&workspace, &mut other));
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

type Happens<'a> = &'a dyn Fn(&mut VisualTestContext);

/// What xmide does by itself: shows a file, as where a program stops.
fn show(name: &str, workspace: &Entity<Workspace>, folder: &Path, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |it, window, cx| {
        it.open_file(folder.join(name), window, cx);
    });
    cx.run_until_parked();
    assert!(is_shown(name, workspace, cx), "{name}");
}

fn is_shown(name: &str, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    workspace.read_with(cx, |it, cx| {
        it.area
            .pane
            .read(cx)
            .active_title()
            .is_some_and(|it| it.as_ref() == name)
    })
}

/// A room with three files, the keyboard in the prompt and terminals.
fn room_with_files<'a>(name: &str, cx: &'a mut TestAppContext) -> (Room<'a>, PathBuf) {
    let mut room = open_chat(name, &[], cx);
    install::with_terminals("/bin/cat".into(), &mut room);
    let folder = room.work();
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(folder.join(name), "").unwrap();
    }
    (room, folder)
}

#[gpui::test]
fn what_xmide_does_by_itself_does_not_get_the_keyboard_that_is_nowhere(cx: &mut TestAppContext) {
    let (mut room, folder) = room_with_files("by-itself", cx);
    let workspace = room.workspace.clone();
    room.write_in("prompt");
    room.ask_for_secret();
    withdraw(1, room.cx);
    let panel = room.panel.clone();
    let ways: [(&str, Happens); 5] = [
        ("a file", &|cx| show("a.txt", &workspace, &folder, cx)),
        ("a terminal", &|cx| {
            workspace.update_in(cx, |it, window, cx| it.new_terminal(window, cx));
        }),
        ("another file", &|cx| show("b.txt", &workspace, &folder, cx)),
        ("a tab that closes", &|cx| {
            workspace.update_in(cx, |it, window, cx| {
                let view = it.area.pane.read(cx).active_id().unwrap();
                it.close_view(view, window, cx);
            });
        }),
        ("a panel", &|cx| {
            panel.update_in(cx, |it, window, cx| {
                window.focus(&it.prompt.focus_handle(cx));
            });
        }),
    ];
    for (what, happens) in ways {
        happens(room.cx);
        room.cx.simulate_input("ret");
        room.cx.simulate_keystrokes("enter");
        assert!(is_nowhere(&workspace, room.cx), "{what}");
        assert_eq!(text_of(&workspace, room.cx), "", "{what}");
        assert_eq!((room.written(), room.entries()), ("".into(), 0), "{what}");
    }
    let printed = room.terminal(TerminalPanel::text).unwrap();
    assert_eq!(printed.trim(), "");
    // Nor does what is asked in the same moment take what is typed.
    let main = room.cx.update(|window, _| window.window_handle());
    let answered = room.cx.cx.update(|cx| {
        let _ = main.update(cx, |_, window, cx| {
            workspace.update(cx, |it, cx| {
                it.open_file(folder.join("c.txt"), window, cx);
            });
        });
        let question = ProcessQuestion {
            id: 2,
            process: 2,
            title: "Cards: sh asks".into(),
            text: "2".into(),
            kind: QuestionKind::Text,
        };
        crate::ask_for_process(question, cx)
    });
    room.cx.simulate_input("ret");
    assert_eq!(shown(&workspace, room.cx), Some(("2".into(), 0)));
    withdraw(2, room.cx);
    assert_eq!(answered.try_recv(), Ok(None));
    // Escape goes back to where the user was, whatever is shown since.
    room.cx.simulate_keystrokes("escape");
    room.cx.simulate_input("!");
    assert_eq!(room.written(), "!");

    // Or to the file that came in the place of theirs.
    show("a.txt", &workspace, &folder, room.cx);
    room.ask_for_secret();
    withdraw(1, room.cx);
    show("b.txt", &workspace, &folder, room.cx);
    room.cx.simulate_keystrokes("escape");
    room.cx.simulate_input("?");
    assert_eq!(text_of(&workspace, room.cx), "?");
}

#[gpui::test]
fn what_the_user_chooses_gets_the_keyboard_that_is_nowhere(cx: &mut TestAppContext) {
    let (mut room, folder) = room_with_files("chosen-place", cx);
    let workspace = room.workspace.clone();
    let nowhere = |room: &mut Room| {
        room.write_in("prompt");
        room.ask_for_secret();
        withdraw(1, room.cx);
        room.cx.simulate_input("ret");
    };
    // A command, by its key or not, of any kind.
    room.cx
        .update(|_, cx| cx.bind_keys([KeyBinding::new("cmd-t", crate::NewTab, None)]));
    nowhere(&mut room);
    room.cx.simulate_keystrokes("cmd-t");
    assert!(!is_nowhere(&workspace, room.cx));
    room.cx.simulate_input("1");
    assert_eq!(text_of(&workspace, room.cx), "1");
    nowhere(&mut room);
    room.cx.dispatch_action(NewTerminal);
    assert!(!is_nowhere(&workspace, room.cx));
    nowhere(&mut room);
    room.cx.dispatch_action(crate::OpenAgents);
    assert!(!is_nowhere(&workspace, room.cx));

    // What it asked for comes later, as a file of another machine: it is meant.
    nowhere(&mut room);
    room.cx.dispatch_action(crate::ToggleBottomDock);
    assert!(is_nowhere(&workspace, room.cx));
    show("a.txt", &workspace, &folder, room.cx);
    assert!(!is_nowhere(&workspace, room.cx));
    // But not if the user types on.
    nowhere(&mut room);
    room.cx.dispatch_action(crate::ToggleBottomDock);
    room.cx.simulate_input("r");
    show("b.txt", &workspace, &folder, room.cx);
    room.cx.simulate_input("et");
    assert!(is_nowhere(&workspace, room.cx));
    assert_eq!(text_of(&workspace, room.cx), "");
    // A click where nothing takes the keyboard is a choice too.
    let said = room.cx.debug_bounds("keyboard-nowhere").unwrap().center();
    room.cx.simulate_click(said, Modifiers::default());
    show("c.txt", &workspace, &folder, room.cx);
    assert!(!is_nowhere(&workspace, room.cx));

    // Once it was somewhere, what comes by itself has it as before.
    room.write_in("prompt");
    show("a.txt", &workspace, &folder, room.cx);
    room.cx.simulate_input("22");
    assert_eq!(text_of(&workspace, room.cx), "22");
    // So it is after the question that came meanwhile.
    let told = Told::default();
    for way in ["secret", "plugin", "plugin given up"] {
        nowhere(&mut room);
        match way {
            "secret" => {
                ask(2, QuestionKind::Secret, room.cx);
                room.cx.simulate_keystrokes("tab x enter");
            }
            "plugin" => {
                plugin_asks(&told, room.cx);
                room.cx.simulate_keystrokes("tab x enter");
            }
            _ => {
                plugin_asks(&told, room.cx);
                room.cx.simulate_keystrokes("escape");
            }
        }
        room.cx.run_until_parked();
        show("b.txt", &workspace, &folder, room.cx);
        assert!(!is_nowhere(&workspace, room.cx), "{way}");
        let_go_of_enter(room.cx);
    }
    room.cx.simulate_input("3");
    assert_eq!(text_of(&workspace, room.cx), "3");
}

#[gpui::test]
fn a_question_stays_with_the_keyboard_when_a_file_is_shown(cx: &mut TestAppContext) {
    let (mut room, folder) = room_with_files("question-stays", cx);
    let workspace = room.workspace.clone();
    let told = Told::default();
    room.write_in("prompt");
    plugin_asks(&told, room.cx);
    room.cx.simulate_input("s");
    show("a.txt", &workspace, &folder, room.cx);
    room.cx.simulate_input("t");
    assert_eq!(*told.borrow(), ["s", "st"]);
    // Also one that takes nothing yet.
    plugin_asks(&told, room.cx);
    show("b.txt", &workspace, &folder, room.cx);
    room.cx.simulate_input("ret");
    room.cx.simulate_keystrokes("enter tab");
    room.cx.simulate_input("u");
    room.cx.simulate_keystrokes("enter");
    room.cx.run_until_parked();
    let all = ["s", "st", "None", "u", "Text(\"u\")"];
    assert_eq!(*told.borrow(), all);
    let_go_of_enter(room.cx);

    // A click before it was asked, or on it, is no choice of the file.
    let click = |name: &'static str, cx: &mut VisualTestContext| {
        let at = cx.debug_bounds(name).unwrap().center();
        cx.simulate_click(at, Modifiers::default());
    };
    room.cx.update(|window, _| window.activate_window());
    click("agent-prompt", room.cx);
    plugin_asks(&told, room.cx);
    show("a.txt", &workspace, &folder, room.cx);
    room.cx.simulate_input("v");
    assert_eq!(told.borrow().last().unwrap(), "v");
    room.cx.simulate_keystrokes("escape");
    click("agent-prompt", room.cx);
    room.ask_for_secret();
    room.cx.simulate_keystrokes("escape");
    click("agent-prompt", room.cx);
    ask(1, QuestionKind::Secret, room.cx);
    show("b.txt", &workspace, &folder, room.cx);
    room.cx.simulate_keystrokes("escape w");
    assert_eq!(room.written(), "w");
    room.cx.simulate_keystrokes("backspace");
    ask(1, QuestionKind::Secret, room.cx);
    click("ssh-secret", room.cx);
    withdraw(1, room.cx);
    show("a.txt", &workspace, &folder, room.cx);
    assert!(is_nowhere(&workspace, room.cx));

    // A command takes it from it, as before; and so does what one gives to choose from, which
    // is in its place.
    room.cx.update(|window, _| window.activate_window());
    room.cx.run_until_parked();
    let picker = |cx: &mut VisualTestContext| {
        workspace.update_in(cx, |it, window, cx| {
            let rows = [("one".into(), "One".into())];
            let picker = cx.new(|cx| crate::CommandPalette::pick(rows, "Which", window, cx));
            let told = told.clone();
            let chosen = cx.subscribe(&picker, move |_, _, event: &crate::PaletteEvent, _| {
                if let crate::PaletteEvent::Confirmed(id) = event {
                    told.borrow_mut().push(id.to_string());
                }
            });
            it.show_picker(picker, chosen, cx);
        });
        cx.run_until_parked();
    };
    room.write_in("prompt");
    let close = |cx: &mut VisualTestContext| {
        workspace.update_in(cx, |it, window, cx| it.close_command_palette(window, cx));
    };
    plugin_asks(&told, room.cx);
    picker(room.cx);
    assert_eq!(told.borrow().last().unwrap(), "None");
    close(room.cx);
    // Also with another application in front.
    plugin_asks(&told, room.cx);
    room.cx.deactivate_window();
    picker(room.cx);
    room.cx.simulate_keystrokes("enter");
    assert_eq!(told.borrow().last().unwrap(), "one");
    close(room.cx);
    room.cx.update(|window, _| window.activate_window());
    room.cx.run_until_parked();
    told.borrow_mut().clear();
    // Which goes with the Escape of who had no keyboard.
    room.write_in("prompt");
    room.ask_for_secret();
    withdraw(1, room.cx);
    picker(room.cx);
    assert!(is_nowhere(&workspace, room.cx));
    room.cx.simulate_keystrokes("escape 0");
    assert!(!workspace.read_with(room.cx, |it, _| it.has_popup()));
    assert_eq!(room.written(), "0");
    pause(room.cx);
    plugin_asks(&told, room.cx);
    room.cx.dispatch_action(ShowAgents);
    room.cx.run_until_parked();
    assert_eq!(told.borrow().last().unwrap(), "None");
    room.cx.simulate_input("1");
    assert_eq!(room.written(), "01");

    // After a secret the keyboard is where the user was, and not in the file.
    room.ask_for_secret();
    show("a.txt", &workspace, &folder, room.cx);
    room.cx.simulate_input("ret");
    assert_eq!(shown(&workspace, room.cx), Some(("1".into(), 6)));
    room.cx.simulate_keystrokes("enter");
    ends(1, room.cx);
    room.cx.simulate_keystrokes("2");
    assert_eq!(room.written(), "012");
    // Unless they gave a command meanwhile.
    room.write_in("file");
    room.ask_for_secret();
    room.cx.dispatch_action(ShowAgents);
    assert_eq!(shown(&workspace, room.cx), Some(("1".into(), 3)));
    room.cx.simulate_keystrokes("enter");
    ends(1, room.cx);
    room.cx.simulate_keystrokes("3");
    assert_eq!(room.written(), "0123");
    assert_eq!(text_of(&workspace, room.cx), "");
}

#[gpui::test]
fn no_window_comes_to_the_front_by_itself_while_the_keyboard_is_kept(cx: &mut TestAppContext) {
    let (room, folder) = room_with_files("fronts", cx);
    let workspace = room.workspace.clone();
    let main = room.cx;
    show("a.txt", &workspace, &folder, main);
    show("b.txt", &workspace, &folder, main);
    main.dispatch_action(MoveTabToNewWindow);
    main.run_until_parked();
    let [main_window, detached] = main.update(|window, cx| {
        let detached = *cx.windows().last().unwrap();
        [window.window_handle(), detached]
    });
    let mut other = VisualTestContext::from_window(detached, main);
    workspace.update_in(main, |it, window, cx| it.pop_out_bottom_dock(window, cx));
    main.run_until_parked();
    let front = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|_, cx| cx.active_window()).unwrap()
    };
    let come_back = |cx: &mut VisualTestContext| {
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
    };
    let told = Told::default();
    let terminal = |it: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>| {
        it.new_terminal(window, cx);
    };

    for what in ["nowhere", "plugin", "secret"] {
        come_back(main);
        // Theirs are the editors of the main one.
        show("a.txt", &workspace, &folder, main);
        match what {
            "plugin" => {
                plugin_asks(&told, main);
                main.simulate_keystrokes("tab");
            }
            _ => drop(ask(1, QuestionKind::Secret, main)),
        }
        if what == "nowhere" {
            withdraw(1, main);
        }
        // The file is open in the other window.
        show("b.txt", &workspace, &folder, main);
        assert!(front(main) == main_window, "{what}");
        workspace.update_in(main, terminal);
        assert!(front(main) == main_window, "{what}");
        main.simulate_input("ret");
        assert_eq!(text_of(&workspace, &mut other), "", "{what}");
        match what {
            "nowhere" => assert!(is_nowhere(&workspace, main)),
            // It is where it was asked.
            "plugin" => {
                assert_eq!(told.borrow().last().unwrap(), "ret");
                main.simulate_keystrokes("escape");
            }
            _ => {
                assert_eq!(shown(&workspace, main), Some(("1".into(), 3)));
                main.simulate_keystrokes("escape");
            }
        }
    }

    // What the user asks for brings it, and a question of a plugin does not stay behind.
    come_back(main);
    show("a.txt", &workspace, &folder, main);
    plugin_asks(&told, main);
    main.simulate_input("s");
    assert_eq!(told.borrow().last().unwrap(), "s");
    main.dispatch_action(crate::ToggleSideDock);
    assert!(front(main) == main_window);
    assert_eq!(told.borrow().last().unwrap(), "s");
    show("b.txt", &workspace, &folder, main);
    assert_eq!(told.borrow().last().unwrap(), "None");
    assert!(front(main) == detached);
    come_back(main);
    ask(1, QuestionKind::Secret, main);
    withdraw(1, main);
    main.dispatch_action(NewTerminal);
    let dock = front(main);
    assert!(dock != main_window && dock != detached);
    // Who types somewhere else is not kept from anything.
    come_back(main);
    ask(1, QuestionKind::Secret, main);
    withdraw(1, main);
    come_back(&mut other);
    other.simulate_input("x");
    come_back(main);
    show("b.txt", &workspace, &folder, main);
    assert!(front(main) == detached);
}

#[gpui::test]
fn escape_goes_back_to_what_the_user_was_choosing_from(cx: &mut TestAppContext) {
    let (mut room, _) = room_with_files("choosing", cx);
    let workspace = room.workspace.clone();
    room.write_in("prompt");
    let has_popup = |cx: &mut VisualTestContext| workspace.read_with(cx, |it, _| it.has_popup());
    let choose: [(&str, Happens); 2] = [
        ("palette", &|cx| {
            cx.dispatch_action(crate::ToggleCommandPalette)
        }),
        ("file", &|cx| cx.dispatch_action(crate::GoToFile)),
    ];
    for (what, choose) in choose {
        choose(room.cx);
        room.cx.run_until_parked();
        let field = room.cx.update(|window, cx| window.focused(cx)).unwrap();
        room.ask_for_secret();
        withdraw(1, room.cx);
        room.cx.simulate_input("ret");
        assert!(is_nowhere(&workspace, room.cx), "{what}");
        room.cx.simulate_keystrokes("escape");
        assert!(!is_nowhere(&workspace, room.cx), "{what}");
        assert!(has_popup(room.cx), "{what}");
        assert!(
            room.cx.update(|window, _| field.is_focused(window)),
            "{what}"
        );
        // The next one closes it, as ever.
        room.cx.simulate_keystrokes("escape");
        room.cx.run_until_parked();
        assert!(!has_popup(room.cx), "{what}");
    }
}

#[gpui::test]
fn what_a_plugin_asks_goes_with_its_window(cx: &mut TestAppContext) {
    let (room, folder) = room_with_files("goes-with-window", cx);
    let workspace = room.workspace.clone();
    let main = room.cx;
    let told = Told::default();
    show("a.txt", &workspace, &folder, main);
    for way in ["window", "last tab"] {
        show("b.txt", &workspace, &folder, main);
        main.dispatch_action(MoveTabToNewWindow);
        main.run_until_parked();
        let detached = main.update(|_, cx| *cx.windows().last().unwrap());
        let mut other = VisualTestContext::from_window(detached, main);
        other.update(|window, _| window.activate_window());
        other.run_until_parked();
        plugin_asks(&told, &mut other);
        other.simulate_input("s");
        assert_eq!(told.borrow().last().unwrap(), "s", "{way}");
        match way {
            "window" => drop(other.simulate_close()),
            _ => workspace.update_in(&mut other, |it, window, cx| {
                let view = it.area.pane.read(cx).active_id().unwrap();
                it.close_view(view, window, cx);
            }),
        }
        main.run_until_parked();
        assert!(
            !main.update(|_, cx| cx.windows().contains(&detached)),
            "{way}"
        );
        assert_eq!(told.borrow().last().unwrap(), "None", "{way}");
        // The next one is not after another.
        main.update(|window, _| window.activate_window());
        pause(main);
        plugin_asks(&told, main);
        main.simulate_input("a");
        assert_eq!(told.borrow().last().unwrap(), "a", "{way}");
        main.simulate_keystrokes("escape");
        main.run_until_parked();
    }
}

#[gpui::test]
fn a_click_on_a_question_is_no_choice_of_what_is_shown_after(cx: &mut TestAppContext) {
    let (mut room, folder) = room_with_files("clicked", cx);
    let workspace = room.workspace.clone();
    let told = Told::default();
    room.write_in("prompt");
    let click = |name: &'static str, cx: &mut VisualTestContext| {
        let at = cx.debug_bounds(name).unwrap().center();
        cx.simulate_click(at, Modifiers::default());
    };
    plugin_asks(&told, room.cx);
    click("palette", room.cx);
    show("a.txt", &workspace, &folder, room.cx);
    room.cx.simulate_input("pw");
    assert_eq!(*told.borrow(), ["p", "pw"]);
    room.cx.simulate_keystrokes("escape");

    // After the one of a process the keyboard is where the user was.
    room.write_in("prompt");
    ask(1, QuestionKind::Secret, room.cx);
    click("ssh-secret", room.cx);
    show("b.txt", &workspace, &folder, room.cx);
    room.cx.simulate_input("pw");
    assert_eq!(shown(&workspace, room.cx), Some(("1".into(), 2)));
    room.cx.simulate_keystrokes("enter");
    ends(1, room.cx);
    room.cx.simulate_keystrokes("1");
    assert_eq!(room.written(), "1");
    assert_eq!(text_of(&workspace, room.cx), "");
}

#[gpui::test]
fn what_the_user_is_writing_when_a_question_comes_is_not_its_answer(cx: &mut TestAppContext) {
    let (mut room, folder) = room_with_files("writing-on", cx);
    let workspace = room.workspace.clone();
    show("a.txt", &workspace, &folder, room.cx);
    for kind in [QuestionKind::Nothing, QuestionKind::YesOrNo] {
        for place in PLACES {
            room.write_in(place);
            room.cx.simulate_input("wo");
            let answered = ask(1, kind, room.cx);
            // Seen at once, and it takes nothing.
            assert!(is_drawn("ssh-aside", room.cx), "{kind:?} {place}");
            room.cx.simulate_input("rd");
            assert_eq!(shown(&workspace, room.cx), Some(("1".into(), 0)));
            assert!(answered.try_recv().is_err(), "{kind:?} {place}");
            // Nor does it leave anything behind.
            withdraw(1, room.cx);
            assert!(!is_nowhere(&workspace, room.cx), "{kind:?} {place}");
            room.cx.simulate_input("s.");
        }
        // Each is a terminal of its own.
        room.until_printed("words.");
    }
    let all = "words.words.";
    assert_eq!(room.written(), all);
    assert_eq!(text_of(&workspace, room.cx), all);
}

#[gpui::test]
fn what_is_typed_as_an_answer_is_never_beside_the_question(cx: &mut TestAppContext) {
    let (mut room, folder) = room_with_files("secret-beside", cx);
    let workspace = room.workspace.clone();
    show("a.txt", &workspace, &folder, room.cx);
    let ways: [(&str, &str, &str, Happens); 4] = [
        ("typed ahead", "prompt", "", &|cx| {
            pause(cx);
            let name = ask(2, QuestionKind::Text, cx);
            cx.simulate_input("ana");
            cx.simulate_keystrokes("enter");
            assert_eq!(name.try_recv(), Ok(Some("ana".into())));
            let_go_of_enter(cx);
            cx.simulate_input("pa");
        }),
        ("a letter too early", "prompt", "p", &|cx| {
            pause(cx);
            cx.simulate_input("p");
            cx.executor().advance_clock(Duration::from_millis(1500));
        }),
        ("beside a draft", "prompt", "a draft", &|cx| {
            cx.simulate_input("a draft")
        }),
        ("typed ahead of a command", "terminal", "pa", &|cx| {
            cx.simulate_input("pa")
        }),
    ];
    // A name may be a secret too, as a token is.
    let kinds = [QuestionKind::Secret, QuestionKind::Text];
    let all = kinds.iter().flat_map(|kind| ways.map(|it| (*kind, it)));
    for (kind, (what, place, typed, happens)) in all {
        room.write_in(place);
        let before = room.written();
        happens(room.cx);
        let answered = ask(1, kind, room.cx);
        assert!(is_drawn("ssh-another", room.cx), "{what}");
        // They see it, or not, and type it.
        if what == "beside a draft" {
            pause(room.cx);
        }
        room.cx.simulate_input("s3cret");
        room.cx.simulate_keystrokes("enter");
        assert_eq!(shown(&workspace, room.cx), Some(("1".into(), 0)), "{what}");
        assert!(answered.try_recv().is_err(), "{what}");
        assert_eq!((room.state(), room.entries()), (Some(ChatState::Ready), 0));
        match place {
            "prompt" => assert_eq!(room.written(), before + typed, "{what}"),
            _ => {
                room.until_printed(typed);
                let printed = room.terminal(TerminalPanel::text).unwrap();
                assert_eq!(printed.trim(), typed, "{what}");
            }
        }
        room.cx.simulate_keystrokes("tab");
        room.cx.simulate_input("s3cret");
        room.cx.simulate_keystrokes("enter");
        assert_eq!(answered.try_recv(), Ok(Some("s3cret".into())), "{what}");
        let_go_of_enter(room.cx);
        ends(1, room.cx);
    }
}

#[gpui::test]
fn a_question_beside_the_text_stays_when_a_popup_goes(cx: &mut TestAppContext) {
    let (mut room, folder) = room_with_files("popup-goes", cx);
    let workspace = room.workspace.clone();
    let told = Told::default();
    let register = crate::register_actions;
    room.cx.cx.update(|cx| {
        let mut registry = xm_actions::ActionRegistry::new();
        register(&mut registry).unwrap();
        cx.set_global(registry);
    });
    show("a.txt", &workspace, &folder, room.cx);
    room.cx.update(|window, _| window.activate_window());
    let ways: [(&str, Happens); 4] = [
        ("Escape", &|cx| {
            cx.dispatch_action(crate::ToggleCommandPalette);
            cx.simulate_keystrokes("escape");
        }),
        ("Escape of a file", &|cx| {
            cx.dispatch_action(crate::GoToFile);
            cx.simulate_keystrokes("escape");
        }),
        ("chosen in the palette", &|cx| {
            cx.dispatch_action(crate::ToggleCommandPalette);
            cx.simulate_input("answer the question");
            cx.simulate_keystrokes("enter");
        }),
        ("its keys over the palette", &|cx| {
            cx.dispatch_action(crate::ToggleCommandPalette);
            cx.simulate_input("sa");
            cx.dispatch_action(crate::AnswerQuestion);
        }),
    ];
    for (what, happens) in ways {
        room.write_in("file");
        room.cx.simulate_input("a");
        plugin_asks(&told, room.cx);
        happens(room.cx);
        room.cx.run_until_parked();
        let_go_of_enter(room.cx);
        assert!(told.borrow().is_empty(), "{what}");
        let has_popup = workspace.read_with(room.cx, |it, _| it.has_popup());
        assert!(!has_popup, "{what}");
        if what.starts_with("Escape") {
            room.cx.simulate_input("b");
            assert!(text_of(&workspace, room.cx).ends_with("ab"), "{what}");
            room.cx.dispatch_action(crate::AnswerQuestion);
        }
        room.cx.simulate_input("x");
        assert_eq!(told.borrow_mut().pop().unwrap(), "x", "{what}");
        room.cx.simulate_keystrokes("escape");
        room.cx.run_until_parked();
        told.borrow_mut().clear();
    }
    assert_eq!(text_of(&workspace, room.cx), "ababaa");
}

#[gpui::test]
fn a_question_that_the_user_waits_for_is_answered_by_typing(cx: &mut TestAppContext) {
    let (mut room, folder) = room_with_files("waiting", cx);
    let workspace = room.workspace.clone();
    show("a.txt", &workspace, &folder, room.cx);
    let ways: [(&str, &str, Happens); 6] = [
        ("a command", "file", &|cx| {
            cx.dispatch_action(crate::ToggleBottomDock)
        }),
        ("that of a plugin", "file", &|cx| {
            cx.cx.update(crate::user_gave_command)
        }),
        ("a click", "file", &|cx| {
            let at = cx.debug_bounds("agent-prompt").unwrap().center();
            cx.simulate_click(at, Modifiers::default());
        }),
        ("Enter in a terminal", "terminal", &|cx| {
            cx.simulate_keystrokes("enter")
        }),
        ("an answer", "file", &|cx| {
            pause(cx);
            ask(2, QuestionKind::Text, cx);
            cx.simulate_keystrokes("x escape");
        }),
        ("a pause", "file", &pause),
    ];
    for (what, place, happens) in ways {
        room.write_in(place);
        room.cx.simulate_input("push");
        happens(room.cx);
        room.cx.run_until_parked();
        let answered = ask(1, QuestionKind::Secret, room.cx);
        room.cx.simulate_input("s3c");
        room.cx.simulate_keystrokes("enter");
        assert_eq!(answered.try_recv(), Ok(Some("s3c".into())), "{what}");
        let_go_of_enter(room.cx);
        ends(1, room.cx);
    }
    assert!(!is_drawn("ssh-aside", room.cx));
    assert_eq!(text_of(&workspace, room.cx), "push".repeat(5));
    assert_eq!(room.written(), "");
}

#[gpui::test]
fn who_writes_goes_to_the_question_when_they_want(cx: &mut TestAppContext) {
    let (mut room, folder) = room_with_files("goes-to-it", cx);
    let workspace = room.workspace.clone();
    show("a.txt", &workspace, &folder, room.cx);
    let click = |name: &'static str, cx: &mut VisualTestContext| {
        let at = cx.debug_bounds(name).unwrap().center();
        cx.simulate_click(at, Modifiers::default());
    };
    for way in ["click", "command"] {
        room.write_in("prompt");
        room.cx.simulate_input("a");
        let first = ask(1, QuestionKind::YesOrNo, room.cx);
        let second = ask(2, QuestionKind::Text, room.cx);
        // Escape is of the text, and a click in it too, now that the question is there.
        room.cx.simulate_keystrokes("escape");
        room.cx.simulate_input("b");
        room.write_in("file");
        room.cx.simulate_input("c");
        assert_eq!(shown(&workspace, room.cx), Some(("1".into(), 0)), "{way}");
        let answer = match way {
            "click" => {
                room.cx.executor().advance_clock(Duration::from_millis(500));
                click("ssh-yes", room.cx);
                Some("yes".into())
            }
            _ => {
                room.cx.dispatch_action(crate::AnswerQuestion);
                room.cx.simulate_keystrokes("escape");
                None
            }
        };
        assert_eq!(first.try_recv(), Ok(answer), "{way}");
        // The one that waited is of another process: after an answer it is not known for which
        // one they type.
        if way == "click" {
            room.cx.simulate_keystrokes("tab");
        }
        room.cx.simulate_input("bob");
        room.cx.simulate_keystrokes("enter");
        assert_eq!(second.try_recv(), Ok(Some("bob".into())), "{way}");
        let_go_of_enter(room.cx);
        ends(2, room.cx);
        // The keyboard is where they were when they went to it.
        room.cx.simulate_input("d");
    }
    assert_eq!(room.written(), "abab");
    assert_eq!(text_of(&workspace, room.cx), "cdcd");

    // One that is taken away leaves the next one beside the text too.
    let _first = ask(1, QuestionKind::YesOrNo, room.cx);
    let second = ask(2, QuestionKind::YesOrNo, room.cx);
    withdraw(1, room.cx);
    room.cx.simulate_input("e");
    room.cx.simulate_keystrokes("enter");
    pause(room.cx);
    click("ssh-yes", room.cx);
    assert_eq!(second.try_recv(), Ok(Some("yes".into())));
    ends(2, room.cx);
    assert_eq!(text_of(&workspace, room.cx), "cdcde\n");
    // What is behind can be clicked, unlike when the question has the keyboard.
    room.cx.simulate_input("f");
    ask(1, QuestionKind::YesOrNo, room.cx);
    click("agent-prompt", room.cx);
    room.cx.simulate_input("g");
    assert!(room.written().contains('g'));
    assert_eq!(shown(&workspace, room.cx), Some(("1".into(), 0)));
}

#[gpui::test]
fn it_is_known_that_the_user_writes(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler as _;
    let (workspace, cx) = open_workspace(cx);
    let editor = workspace.read_with(cx, |it, cx| it.active_editor(cx).unwrap());
    let compose = |cx: &mut VisualTestContext| {
        editor.update_in(cx, |it, window, cx| {
            it.replace_and_mark_text_in_range(None, "n", Some(1..1), window, cx);
        });
    };
    let ways: [(&str, Happens); 5] = [
        ("a new line", &|cx| cx.dispatch_action(xm_editor::Newline)),
        ("what is composed", &compose),
        ("what was", &|cx| {
            editor.update_in(cx, |it, window, cx| {
                it.replace_text_in_range(None, "ni", window, cx);
            });
        }),
        ("a key that is held", &|cx| hold("right", cx)),
        ("one that is taken back", &|cx| {
            cx.simulate_keystrokes("backspace")
        }),
    ];
    for (what, happens) in ways {
        pause(cx);
        happens(cx);
        // Not the whole time of a pause.
        cx.executor().advance_clock(Duration::from_millis(1900));
        ask(1, QuestionKind::YesOrNo, cx);
        assert!(is_drawn("ssh-aside", cx), "{what}");
        cx.simulate_input("x");
        assert_eq!(shown(&workspace, cx), Some(("1".into(), 0)), "{what}");
        withdraw(1, cx);
    }
}

#[gpui::test]
fn what_a_plugin_asks_does_not_take_what_the_user_is_writing(cx: &mut TestAppContext) {
    let (mut room, folder) = room_with_files("plugin-aside", cx);
    let workspace = room.workspace.clone();
    let told = Told::default();
    show("a.txt", &workspace, &folder, room.cx);
    room.cx.update(|window, _| window.activate_window());
    room.write_in("prompt");
    room.cx.simulate_input("a");
    // It is taken away, and another comes in its place: nothing is kept from the text.
    let popup = plugin_asks(&told, room.cx);
    assert!(is_drawn("question-aside", room.cx));
    room.cx.simulate_input("b");
    room.cx.cx.update(|cx| crate::close_question(&popup, cx));
    assert!(!is_nowhere(&workspace, room.cx));
    room.cx.simulate_input("c");
    plugin_asks(&told, room.cx);
    room.cx.simulate_input("d");
    plugin_asks(&told, room.cx);
    room.cx.simulate_input("e");
    assert_eq!(room.written(), "abcde");
    assert_eq!(std::mem::take(&mut *told.borrow_mut()), ["None"]);
    // Nor is a click in the text one that closes it.
    room.click("agent-prompt");
    assert!(told.borrow().is_empty());
    room.cx.dispatch_action(crate::AnswerQuestion);
    // The command was about the question, and not about a file that is shown.
    show("b.txt", &workspace, &folder, room.cx);
    room.cx.simulate_input("x");
    room.cx.simulate_keystrokes("enter");
    room.cx.run_until_parked();
    assert_eq!(
        std::mem::take(&mut *told.borrow_mut()),
        ["x", "Text(\"x\")"]
    );
    let_go_of_enter(room.cx);

    // Without an answer the keyboard goes back to where they were when they went to it, or
    // when the last one came that they waited for.
    for way in ["goes to it", "another"] {
        room.write_in("prompt");
        room.cx.simulate_input("p");
        let popup = plugin_asks(&told, room.cx);
        room.write_in("file");
        let popup = match way {
            "another" => {
                pause(room.cx);
                plugin_asks(&told, room.cx)
            }
            _ => {
                room.cx.dispatch_action(crate::AnswerQuestion);
                popup
            }
        };
        room.cx.cx.update(|cx| crate::close_question(&popup, cx));
        assert!(is_nowhere(&workspace, room.cx), "{way}");
        room.cx.simulate_keystrokes("escape f");
    }
    assert_eq!(text_of(&workspace, room.cx), "ff");
    told.borrow_mut().clear();

    // In what it takes the place of nobody can write on: it is for nobody, and said.
    room.cx.dispatch_action(crate::ToggleCommandPalette);
    room.cx.simulate_input("sa");
    plugin_asks(&told, room.cx);
    assert!(is_drawn("question-another", room.cx));
    room.cx.simulate_input("ve");
    room.cx.simulate_keystrokes("enter");
    assert!(told.borrow().is_empty());
    room.cx.simulate_keystrokes("tab y");
    assert_eq!(*told.borrow(), ["y"]);
}

#[gpui::test]
fn a_question_over_a_window_where_the_user_does_not_write_takes_nothing(cx: &mut TestAppContext) {
    let (workspace, main) = open_workspace(cx);
    workspace.update_in(main, |it, window, cx| it.open_untitled_tab(window, cx));
    main.dispatch_action(MoveTabToNewWindow);
    main.run_until_parked();
    let [main_window, detached] = main.update(|window, cx| {
        let detached = *cx.windows().last().unwrap();
        [window.window_handle(), detached]
    });
    let mut other = VisualTestContext::from_window(detached, main);
    other.update(|window, _| window.activate_window());
    pause(&mut other);
    // One that does not come to the front is answered there by typing, as ever.
    other.simulate_input("wo");
    let connection = workspace.update_in(main, |it, window, cx| {
        let question = xm_ssh::Question {
            text: "ssh".into(),
            machine: xm_ssh::Destination::parse("ana@build").unwrap(),
            kind: QuestionKind::Secret,
        };
        it.ask_ssh(question, window, cx)
    });
    main.simulate_input("s3c");
    main.simulate_keystrokes("enter");
    assert_eq!(connection.try_recv(), Ok(Some("s3c".into())));
    let_go_of_enter(main);
    other.simulate_input("wo");
    let answered = ask(1, QuestionKind::Secret, &mut other);
    // It comes to the front, to be seen.
    assert!(main.update(|_, cx| cx.active_window()) == Some(main_window));
    main.simulate_input("rd");
    main.simulate_keystrokes("enter");
    assert_eq!(shown(&workspace, main), Some(("1".into(), 0)));
    assert!(is_drawn("ssh-another", main));
    main.simulate_keystrokes("tab x enter");
    assert_eq!(answered.try_recv(), Ok(Some("x".into())));
    other.update(|window, _| window.activate_window());
    other.run_until_parked();
    assert_eq!(text_of(&workspace, &mut other), "wowo");
}

/// What `process` asks: the question `id`.
fn ask_of(process: u64, id: u64, kind: QuestionKind, cx: &mut VisualTestContext) -> Answered {
    let question = ProcessQuestion {
        id,
        process,
        title: "Cards: sh asks".into(),
        text: id.to_string().into(),
        kind,
    };
    let answered = cx.cx.update(|cx| crate::ask_for_process(question, cx));
    cx.run_until_parked();
    answered
}

fn ends(process: u64, cx: &mut VisualTestContext) {
    cx.cx.update(|cx| crate::process_asks_no_more(process, cx));
    cx.run_until_parked();
}

/// What is typed until Enter, which is let go of.
fn enter(text: &str, cx: &mut VisualTestContext) {
    cx.simulate_input(text);
    cx.simulate_keystrokes("enter");
    let_go_of_enter(cx);
}

/// Whether more may be asked, of whom the last question was answered.
fn is_waited(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    cx.run_until_parked();
    workspace.read_with(cx, |it, _| {
        it.ssh_question.as_ref().is_some_and(|it| it.waits())
    })
}

#[gpui::test]
fn what_is_typed_ahead_for_the_next_question_goes_nowhere_else(cx: &mut TestAppContext) {
    let (mut room, folder) = room_with_files("typed-ahead", cx);
    let workspace = room.workspace.clone();
    show("a.txt", &workspace, &folder, room.cx);
    let mut id = 10;
    for place in PLACES {
        for (kind, answer) in [
            (QuestionKind::Text, "ana"),
            (QuestionKind::YesOrNo, "yes"),
            (QuestionKind::Secret, "one"),
        ] {
            id += 10;
            room.write_in(place);
            pause(room.cx);
            let first = ask_of(id, id, kind, room.cx);
            match kind {
                QuestionKind::YesOrNo => {
                    let yes = room.cx.debug_bounds("ssh-yes").unwrap().center();
                    room.cx.executor().advance_clock(Duration::from_millis(500));
                    room.cx.simulate_click(yes, Modifiers::default());
                }
                _ => enter(answer, room.cx),
            }
            assert_eq!(first.try_recv(), Ok(Some(answer.into())));
            // They know what comes next, and it does not come yet.
            enter("s3cret", room.cx);
            assert!(is_waited(&workspace, room.cx), "{place} {answer}");
            let next = ask_of(id, id + 1, QuestionKind::Secret, room.cx);
            // It is not kept for it, which has the keys now.
            assert_eq!(shown(&workspace, room.cx).unwrap().1, 0);
            enter("s3cret", room.cx);
            assert_eq!(
                next.try_recv(),
                Ok(Some("s3cret".into())),
                "{place} {answer}"
            );
            ends(id, room.cx);
            assert!(!is_waited(&workspace, room.cx), "{place} {answer}");
            room.cx.simulate_input(".");
            // Each is a terminal of its own.
            if place == "terminal" {
                room.until_printed(".");
                let printed = room.terminal(TerminalPanel::text).unwrap();
                assert_eq!(printed.trim(), ".", "{answer}");
            }
        }
    }
    assert_eq!((room.state(), room.entries()), (Some(ChatState::Ready), 0));
    assert_eq!(room.written(), "...");
    assert_eq!(text_of(&workspace, room.cx), "...");

    // It comes in the middle of a word: nor is the rest its answer, until they say so.
    room.write_in("prompt");
    pause(room.cx);
    ask_of(1, 1, QuestionKind::Text, room.cx);
    enter("ana", room.cx);
    room.cx.simulate_input("s3c");
    let next = ask_of(1, 2, QuestionKind::Secret, room.cx);
    enter("ret", room.cx);
    assert!(next.try_recv().is_err() && is_drawn("ssh-another", room.cx));
    room.cx.simulate_keystrokes("tab");
    enter("s3cret", room.cx);
    assert_eq!(next.try_recv(), Ok(Some("s3cret".into())));
    // Nor is it for the text, beside which a yes or no is mostly asked.
    room.cx.simulate_input("s3c");
    let next = ask_of(1, 3, QuestionKind::YesOrNo, room.cx);
    enter("ret", room.cx);
    assert!(next.try_recv().is_err());
    assert_eq!((room.written(), room.entries()), ("...".into(), 0));
    room.cx.executor().advance_clock(Duration::from_millis(500));
    let yes = room.cx.debug_bounds("ssh-yes").unwrap().center();
    room.cx.simulate_click(yes, Modifiers::default());
    assert_eq!(next.try_recv(), Ok(Some("yes".into())));
    // Nor when the process ends then.
    room.cx.simulate_input("s3c");
    ends(1, room.cx);
    enter("ret", room.cx);
    assert_eq!(room.entries(), 0);
    pause(room.cx);
    assert!(!is_waited(&workspace, room.cx));
    room.cx.simulate_input("!");
    assert_eq!(room.written(), "...!");
}

#[gpui::test]
fn who_answered_goes_on_with_their_work(cx: &mut TestAppContext) {
    let (mut room, folder) = room_with_files("goes-on", cx);
    let workspace = room.workspace.clone();
    show("a.txt", &workspace, &folder, room.cx);
    let seconds = |count: f32, cx: &mut VisualTestContext| {
        for _ in 0..(count * 4.0) as usize {
            cx.executor().advance_clock(Duration::from_millis(250));
            cx.run_until_parked();
        }
    };
    let answer = |kind, answer: &str, cx: &mut VisualTestContext| {
        pause(cx);
        ask_of(1, 1, kind, cx);
        enter(answer, cx);
    };
    room.write_in("prompt");
    // After a secret, mostly the last, soon; after a name, which it seldom is, later. It is
    // counted from what they type.
    answer(QuestionKind::Secret, "one", room.cx);
    seconds(1.5, room.cx);
    assert!(is_waited(&workspace, room.cx) && is_drawn("ssh-question", room.cx));
    room.cx.simulate_input("x");
    seconds(1.5, room.cx);
    assert!(is_waited(&workspace, room.cx));
    seconds(0.75, room.cx);
    assert!(!is_waited(&workspace, room.cx));
    room.cx.simulate_input("a");
    answer(QuestionKind::Text, "ana", room.cx);
    seconds(9.5, room.cx);
    assert!(is_waited(&workspace, room.cx));
    // It does not begin again with what xmide shows by itself.
    show("b.txt", &workspace, &folder, room.cx);
    assert!(is_waited(&workspace, room.cx));
    seconds(0.75, room.cx);
    assert!(!is_waited(&workspace, room.cx));
    room.cx.simulate_input("b");
    assert_eq!(room.written(), "ab");

    // At once with Escape, a click where they write, or a command that goes elsewhere.
    answer(QuestionKind::Text, "ana", room.cx);
    room.cx.simulate_keystrokes("escape c");
    assert!(!is_waited(&workspace, room.cx));
    answer(QuestionKind::Text, "ana", room.cx);
    room.click("agent-prompt");
    assert!(!is_waited(&workspace, room.cx));
    room.cx.simulate_input("d");
    assert_eq!(room.written(), "abcd");
    answer(QuestionKind::Text, "ana", room.cx);
    room.cx.dispatch_action(crate::ToggleSideDock);
    assert!(is_waited(&workspace, room.cx));
    room.cx.dispatch_action(crate::NewTab);
    assert!(!is_waited(&workspace, room.cx));
    room.cx.simulate_input("e");
    assert_eq!(text_of(&workspace, room.cx), "e");

    // The end of another process is nothing to it, nor is that a question went. Nothing is
    // waited for after no answer, a no, or what xmide asks itself.
    answer(QuestionKind::Text, "ana", room.cx);
    ends(2, room.cx);
    withdraw(1, room.cx);
    assert!(is_waited(&workspace, room.cx));
    ends(1, room.cx);
    assert!(!is_waited(&workspace, room.cx));
    ask_of(1, 1, QuestionKind::Secret, room.cx);
    room.cx.simulate_keystrokes("x escape");
    assert!(!is_waited(&workspace, room.cx));
    ask_of(1, 1, QuestionKind::YesOrNo, room.cx);
    let no = room.cx.debug_bounds("ssh-no").unwrap().center();
    room.cx.simulate_click(no, Modifiers::default());
    assert!(!is_waited(&workspace, room.cx));
    let words = crate::ssh_question::Words {
        title: "xmide".into(),
        folder: None,
        is_for_good: false,
        text: "?".into(),
    };
    let (kind, by) = (QuestionKind::YesOrNo, crate::ssh_question::AskedBy::Xmide);
    let asked = room
        .cx
        .cx
        .update(|cx| crate::ssh_question::ask_in(&workspace, words, kind, ["No", "Yes"], by, cx));
    room.cx.run_until_parked();
    room.cx.executor().advance_clock(Duration::from_millis(500));
    let yes = room.cx.debug_bounds("ssh-yes").unwrap().center();
    room.cx.simulate_click(yes, Modifiers::default());
    assert_eq!(asked.try_recv(), Ok(Some("yes".into())));
    assert!(!is_waited(&workspace, room.cx));
}

#[gpui::test]
fn what_is_typed_ahead_is_not_for_who_else_asks(cx: &mut TestAppContext) {
    let (mut room, _) = room_with_files("else-asks", cx);
    let workspace = room.workspace.clone();
    room.write_in("prompt");
    for waited in ["before", "after"] {
        pause(room.cx);
        let first = ask_of(1, 1, QuestionKind::Text, room.cx);
        let early = (waited == "before").then(|| ask_of(2, 2, QuestionKind::Secret, room.cx));
        enter("ana", room.cx);
        assert_eq!(first.try_recv(), Ok(Some("ana".into())));
        let other = match early {
            Some(other) => other,
            None => ask_of(2, 2, QuestionKind::Secret, room.cx),
        };
        enter("s3cret", room.cx);
        assert_eq!(
            shown(&workspace, room.cx),
            Some(("2".into(), 0)),
            "{waited}"
        );
        assert!(other.try_recv().is_err(), "{waited}");
        room.cx.simulate_keystrokes("tab");
        enter("other", room.cx);
        assert_eq!(other.try_recv(), Ok(Some("other".into())), "{waited}");
        room.cx.simulate_keystrokes("escape");
    }
    // Nor for a plugin, which gets its answer.
    let told = Told::default();
    pause(room.cx);
    ask_of(1, 1, QuestionKind::Text, room.cx);
    enter("ana", room.cx);
    plugin_asks(&told, room.cx);
    enter("s3cret", room.cx);
    assert!(told.borrow().is_empty());
    room.cx.simulate_keystrokes("tab x");
    assert_eq!(*told.borrow(), ["x"]);
    assert_eq!((room.written(), room.entries()), ("".into(), 0));
}

#[gpui::test]
fn who_types_on_without_a_pause_gets_the_keyboard_back(cx: &mut TestAppContext) {
    let (mut room, folder) = room_with_files("types-on", cx);
    let workspace = room.workspace.clone();
    show("a.txt", &workspace, &folder, room.cx);
    let letters: String = ('a'..='z').chain('A'..='Z').chain('0'..='9').collect();
    // What was asked, when the process ends, and when letters reach the file, in quarters of a
    // second since the answer. It is seen each quarter whether it is over.
    for (kind, ends_at, wanted) in [
        (QuestionKind::Secret, Some(1), 1 + 8),
        (QuestionKind::Secret, None, 20),
        (QuestionKind::Secret, Some(18), 20),
        (QuestionKind::Text, Some(48), 48 + 8),
    ] {
        room.write_in("file");
        pause(room.cx);
        let before = text_of(&workspace, room.cx);
        ask_of(1, 1, kind, room.cx);
        enter("one", room.cx);
        for (at, letter) in letters.chars().enumerate() {
            if ends_at == Some(at) {
                ends(1, room.cx);
            }
            room.cx.simulate_input(&letter.to_string());
            room.cx.executor().advance_clock(Duration::from_millis(250));
            room.cx.run_until_parked();
        }
        let text = text_of(&workspace, room.cx);
        let typed = text.strip_prefix(&before).unwrap();
        assert_eq!(typed, &letters[wanted..], "{kind:?} {ends_at:?}");
        ends(1, room.cx);
    }
}

#[gpui::test]
fn a_password_typed_over_the_limit_is_not_sent(cx: &mut TestAppContext) {
    let (mut room, folder) = room_with_files("over-limit", cx);
    let workspace = room.workspace.clone();
    show("a.txt", &workspace, &folder, room.cx);
    let password = "abcdefghijklmnopqrst";
    // Typed slowly after another secret, whose process ends at once. What is typed after the
    // limit is in the text, and seen there.
    let slowly = |place: &str, room: &mut Room| {
        room.write_in(place);
        pause(room.cx);
        ask_of(1, 1, QuestionKind::Secret, room.cx);
        enter("one", room.cx);
        for (at, letter) in password.chars().enumerate() {
            if at == 2 {
                ends(1, room.cx);
            }
            room.cx.simulate_input(&letter.to_string());
            room.cx.executor().advance_clock(Duration::from_millis(300));
            room.cx.run_until_parked();
        }
        assert!(!is_waited(&workspace, room.cx), "{place}");
    };
    slowly("prompt", &mut room);
    let rest = room.written();
    assert!(rest.len() > 5 && rest.len() < 15 && password.ends_with(&rest));
    room.cx.simulate_keystrokes("enter");
    // It is held for long.
    for _ in 0..4 {
        room.let_pass(Duration::from_millis(1800));
        hold("enter", room.cx);
    }
    assert_eq!((room.written(), room.entries()), (rest.clone(), 0));
    // The next one is meant.
    let_go_of_enter(room.cx);
    enter("", room.cx);
    room.until(ChatState::Ready);
    assert_eq!((room.written(), room.entries()), ("".into(), 2));

    // So is one after a pause.
    slowly("prompt", &mut room);
    room.cx
        .executor()
        .advance_clock(Duration::from_millis(1200 - 300));
    enter("", room.cx);
    room.until(ChatState::Ready);
    assert_eq!((room.written(), room.entries()), ("".into(), 4));
    // And one of who typed nothing until it was over, however soon after.
    pause(room.cx);
    ask_of(1, 1, QuestionKind::Secret, room.cx);
    enter("one", room.cx);
    for _ in 0..8 {
        room.cx.executor().advance_clock(Duration::from_millis(250));
        room.cx.run_until_parked();
    }
    assert!(!is_waited(&workspace, room.cx));
    enter("a draft", room.cx);
    room.until(ChatState::Ready);
    assert_eq!((room.written(), room.entries()), ("".into(), 6));

    // In a terminal it is not run: it is all in one line, until the next Enter.
    slowly("terminal", &mut room);
    enter("", room.cx);
    enter(".", room.cx);
    let line = format!("{rest}.");
    room.until_printed(&format!("{line}\n{line}"));
    let printed = room.terminal(TerminalPanel::text).unwrap();
    assert_eq!(printed.trim(), format!("{line}\n{line}"));

    // A new line in a file is one.
    slowly("file", &mut room);
    enter("", room.cx);
    room.cx.simulate_input("x");
    assert_eq!(text_of(&workspace, room.cx), format!("{rest}\nx"));
}

/// A connection made on a thread of its own, which asks what it is sent. It ends when nothing
/// more can be sent, with all the answers.
type Connects = (
    std::sync::mpsc::Sender<QuestionKind>,
    std::thread::JoinHandle<Vec<Option<String>>>,
);

fn connects(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Connects {
    let mut answers = workspace.update_in(cx, |it, window, cx| it.ssh_answers(window, cx));
    let (say, said) = std::sync::mpsc::channel();
    let asks = move || said.iter().map(|kind| answers(&of_ssh(kind))).collect();
    (say, std::thread::spawn(asks))
}

fn of_ssh(kind: QuestionKind) -> xm_ssh::Question {
    xm_ssh::Question {
        text: "ssh".into(),
        machine: xm_ssh::Destination::parse("ana@build").unwrap(),
        kind,
    }
}

/// `connection` asks, and that is shown.
fn asks(
    connection: &Connects,
    kind: QuestionKind,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) {
    connection.0.send(kind).unwrap();
    wait_until(workspace, "the question", cx, &|cx| {
        shown(workspace, cx).is_some()
    });
}

/// `connection` is made, or was refused; the answers it got.
fn is_over(
    (say, thread): Connects,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<Option<String>> {
    drop(say);
    wait_until(workspace, "its end", cx, &|_| thread.is_finished());
    cx.run_until_parked();
    thread.join().unwrap()
}

#[gpui::test]
fn what_is_typed_ahead_for_a_connection_goes_nowhere_else(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    cx.update(|window, _| window.activate_window());
    let yes = |cx: &mut VisualTestContext| {
        cx.executor().advance_clock(Duration::from_millis(500));
        let yes = cx.debug_bounds("ssh-yes").unwrap().center();
        cx.simulate_click(yes, Modifiers::default());
    };
    let connection = connects(&workspace, cx);
    asks(&connection, QuestionKind::YesOrNo, &workspace, cx);
    yes(cx);
    enter("s3cret", cx);
    assert!(is_waited(&workspace, cx));
    asks(&connection, QuestionKind::Secret, &workspace, cx);
    enter("s3cret", cx);
    assert!(is_waited(&workspace, cx));
    // A yes or no in the middle of a word does not leave the rest to the text.
    cx.simulate_input("s3c");
    asks(&connection, QuestionKind::YesOrNo, &workspace, cx);
    enter("ret", cx);
    assert_eq!(text_of(&workspace, cx), "");
    // It ends long before what it may still ask would be waited for.
    yes(cx);
    pause(cx);
    assert!(is_waited(&workspace, cx));
    let answers = is_over(connection, &workspace, cx);
    assert!(!is_waited(&workspace, cx));
    let answers: Vec<_> = answers.iter().map(|it| it.as_deref()).collect();
    assert_eq!(answers, [Some("yes"), Some("s3cret"), Some("yes")]);
    cx.simulate_input("!");
    assert_eq!(text_of(&workspace, cx), "!");
}

#[gpui::test]
fn what_is_typed_ahead_for_a_connection_is_not_for_another(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    cx.update(|window, _| window.activate_window());
    let [one, other] = [(); 2].map(|()| connects(&workspace, cx));
    asks(&one, QuestionKind::Text, &workspace, cx);
    enter("ana", cx);
    asks(&other, QuestionKind::Secret, &workspace, cx);
    enter("s3cret", cx);
    assert_eq!(shown(&workspace, cx), Some(("ssh".into(), 0)));
    cx.simulate_keystrokes("tab");
    enter("other", cx);
    // Nor does the end of one matter to who may ask more.
    pause(cx);
    asks(&other, QuestionKind::Text, &workspace, cx);
    enter("bob", cx);
    assert_eq!(is_over(one, &workspace, cx), [Some("ana".into())]);
    assert!(is_waited(&workspace, cx));
    let answers = is_over(other, &workspace, cx);
    assert_eq!(answers, [Some("other".into()), Some("bob".into())]);
    assert!(!is_waited(&workspace, cx));

    // What is asked before there is a connection, as whether to go on without encryption, is
    // followed by what that asks.
    let first = workspace.update_in(cx, |it, window, cx| {
        it.ask_ssh(of_ssh(QuestionKind::Text), window, cx)
    });
    enter("ana", cx);
    assert_eq!(first.try_recv(), Ok(Some("ana".into())));
    let connection = connects(&workspace, cx);
    asks(&connection, QuestionKind::Secret, &workspace, cx);
    enter("s3cret", cx);
    assert!(is_waited(&workspace, cx), "it is answered");
    assert_eq!(is_over(connection, &workspace, cx), [Some("s3cret".into())]);
}
