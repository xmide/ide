//! One is opened in the agent's own interface in a terminal (`agent_chat/in_terminal.rs`): that of
//! the test says how it was started.

use std::cell::Cell;
use std::rc::Rc;

use super::super::connectors::program;
use super::super::install::with_terminals;
use super::super::paid_by::work;
use super::*;
use crate::agent_chat::InTerminal;
use crate::agents::tests::{wait_for_the_look, write_program};
use xm_project::{PaidChats, Payer};

const ROW: &str = "agent-past-0";
const BUTTON: &str = "agent-past-terminal-0";

/// Says its folder and arguments in `log` beside it, and ends when a line is written.
const INTERFACE: &str = r#"
    echo "$PWD|$#|$1|$2" >> "${0%/*}/log"
    echo $$ > "${0%/*}/process"
    echo "hello from it"
    read line
    exit 3"#;

/// The list of an agent with an interface that opens a past chat with these arguments.
fn open_own<'a>(
    name: &str,
    all: &[(&str, Value, &str)],
    resume: Option<&[&str]>,
    cx: &'a mut TestAppContext,
) -> (Room<'a>, TestFolder) {
    let programs = TestFolder::new(&format!("{name}-programs"), &["none"]);
    write_program(&programs.0.join("own"), INTERFACE);
    let mut its = agent("fake", &[&keeping(name, all), "--tools"]);
    its.own_interface = Some(DeclaredInterface {
        program: Some(programs.0.join("own").display().to_string()),
        args: vec!["new".into()],
        resume: resume.map(|it| it.iter().map(ToString::to_string).collect()),
    });
    let path = std::env::var("PATH").unwrap();
    let mut room = open_with_agents(name, cx, |it, cx| it.pretend(its, found(), &path, cx));
    room.go_by(Duration::from_millis(500));
    with_terminals("/bin/cat".into(), &mut room);
    room.trust();
    room.click(LINK);
    room.until_past(all.len());
    (room, programs)
}

impl Room<'_> {
    fn count_terminals(&mut self) -> usize {
        self.cx.run_until_parked();
        self.terminal(|it| it.titles().len()).unwrap_or(0)
    }

    /// Presses its button. What is asked, if something is.
    fn ask_for_terminal(&mut self) -> Option<String> {
        self.point_at(ROW);
        self.click(BUTTON);
        self.asked_over()
            .map(|(name, text)| format!("{name}: {text}"))
    }

    /// Waits until the program in the terminal has ended.
    fn until_ended(&mut self) {
        let workspace = self.workspace.clone();
        wait_until(&workspace, "its code", self.cx, &|cx| {
            let panel = workspace.read_with(cx, |it, _| it.terminal_panel());
            panel.unwrap().read_with(cx, |it, _| it.ended()) == Some(Some(3))
        });
        self.cx.run_until_parked();
    }

    fn until_free_again(&mut self) {
        let panel = self.panel.clone();
        wait_until(&self.workspace, "it is free", self.cx, &|cx| {
            panel.read_with(cx, |it, cx| {
                let chat = it.chat.read(cx);
                let past = &chat.chat().unwrap().past_rows()[0].past;
                chat.in_use(it.chat.entity_id(), past, cx).is_none()
            })
        });
    }
}

fn lines(programs: &TestFolder) -> Vec<String> {
    let log = std::fs::read_to_string(programs.0.join("log")).unwrap_or_default();
    log.lines().map(str::to_owned).collect()
}

#[gpui::test]
fn one_goes_on_in_a_terminal_and_nowhere_else_meanwhile(cx: &mut TestAppContext) {
    let all = [("ses_4F-2a", json!("One"), "say old")];
    let how: &[&str] = &["a  $(echo b) *", "--chat={id}"];
    let (mut room, programs) = open_own("past-terminal", &all, Some(how), cx);
    let asked = room.ask_for_terminal().unwrap();
    assert!(
        asked.starts_with("One: The fake goes on with it"),
        "{asked}"
    );
    assert!(asked.contains("Its mode may be another") && asked.contains("close it there first"));
    room.answer("ssh-no");
    assert_eq!(room.count_terminals(), 0);
    assert_eq!(room.states_of(0).0, "2 Jan 2020");

    // By the keyboard too, and in the folder of the chat.
    room.go_by(Duration::from_secs(1));
    room.click(ROW);
    room.until(ChatState::Ready);
    room.click("agent-leave");
    room.until_left();
    room.click(LINK);
    room.until_past(1);
    room.go_by(Duration::from_secs(1));
    room.cx.simulate_keystrokes("shift-enter");
    assert!(room.asked_over().is_some() && room.is_listing());
    room.answer("ssh-yes");
    room.until_printed("hello from it");
    let line = format!(
        "{}|2|a  $(echo b) *|--chat=ses_4F-2a",
        room.work().display()
    );
    assert_eq!(lines(&programs), [&*line]);
    assert_eq!(room.terminal(TerminalPanel::agents_at_work), Some(1));

    // It has it: not opened a second time, nor in a chat.
    let (word, why) = room.states_of(0);
    assert_eq!(word, "In a terminal");
    assert!(why.contains("open in a terminal tab"), "{why}");
    room.go_by(Duration::from_secs(1));
    // A click goes to it, from wherever the terminal is.
    room.workspace
        .update(room.cx, |it, cx| it.toggle_bottom_dock(cx));
    room.click(ROW);
    assert!(room.is_listing() && room.told().is_empty());
    let is_seen = |it: &Workspace, _: &App| it.bottom_dock.is_visible();
    assert!(room.workspace.read_with(room.cx, is_seen));
    room.cx.update(|window, cx| {
        let chat = room.panel.read(cx).chat.clone();
        chat.update(cx, |it, cx| it.ask_to_open_in_terminal(0, window, cx));
    });
    assert!(room.asked_over().is_none());

    // It ends, and Enter there goes on with the same.
    room.type_in_terminal("enter");
    room.until_ended();
    assert_eq!(room.states_of(0).0, "2 Jan 2020");
    room.type_in_terminal("enter");
    assert_eq!(room.states_of(0).0, "In a terminal");
    room.until_printed("hello from it");
    wait_until(&room.workspace, "the second", room.cx, &|_| {
        lines(&programs).len() == 2
    });
    assert_eq!(lines(&programs)[1], line);
    assert_eq!(room.count_terminals(), 1);

    // Open in the panel, it goes on there with that chat, which is not in both.
    room.type_in_terminal("enter");
    room.until_ended();
    room.click(ROW);
    room.until(ChatState::Ready);
    let process = room.process();
    room.type_in_terminal("enter");
    wait_until(&room.workspace, "the third", room.cx, &|_| {
        lines(&programs).len() == 3
    });
    assert!(!is_there(process));
    assert_eq!(room.chat(Chat::own_state).unwrap().0, "In a terminal");
    assert_eq!(room.count_terminals(), 1);
}

#[gpui::test]
fn one_is_free_again_once_its_tab_is_closed(cx: &mut TestAppContext) {
    let all = [("a", json!("One"), "say old")];
    let (mut room, programs) = open_own("past-terminal-close", &all, Some(&["{id}"]), cx);
    room.ask_for_terminal().unwrap();
    // Another chat may have it by the time of the answer.
    let its = room.other_window();
    let other = room.cx.update(|_, cx| cx.new(|cx| AgentChat::new(its, cx)));
    let is = |room: &mut Room, is: &dyn Fn(&Chat) -> bool| {
        wait_until(&room.workspace, "the other", room.cx, &|cx| {
            other.read_with(cx, |it, _| it.chat().is_some_and(is))
        });
    };
    other.update(room.cx, |it, cx| {
        it.start(key("acme", "fake"), Aim::Past, cx)
    });
    is(&mut room, &|it| it.past_rows().len() == 1);
    other.update(room.cx, |it, cx| it.open_past(0, cx));
    is(&mut room, &|it| it.state() == ChatState::Ready);
    room.answer("ssh-yes");
    assert!(room.told().contains("open in another window"));
    assert_eq!(room.count_terminals(), 0);
    other.update(room.cx, AgentChat::leave);
    wait_until(&room.workspace, "its end", room.cx, &|cx| {
        other.read_with(cx, |it, _| !it.has_leaving())
    });

    room.go_by(Duration::from_secs(1));
    room.ask_for_terminal().unwrap();
    room.answer("ssh-yes");
    room.until_printed("hello from it");
    // The other window is told too.
    other.update(room.cx, |it, cx| {
        it.start(key("acme", "fake"), Aim::Past, cx)
    });
    is(&mut room, &|it| it.past_rows().len() == 1);
    let its = other.clone();
    let is_used = move |cx: &App| {
        let chat = its.read(cx);
        let past = &chat.chat().unwrap().past_rows()[0].past;
        chat.in_use(its.entity_id(), past, cx).map(|it| it[0])
    };
    assert_eq!(room.cx.update(|_, cx| is_used(cx)), Some("In a terminal"));
    // Not before the program is gone.
    let process = std::fs::read_to_string(programs.0.join("process")).unwrap();
    let process = process.trim().parse().unwrap();
    let is_early = Rc::new(Cell::new(false));
    let (early, used) = (is_early.clone(), is_used.clone());
    room.cx.update(|_, cx| {
        let told = move |_: Entity<AgentChat>, cx: &mut App| {
            early.set(early.get() || used(cx).is_none() && is_there(process));
        };
        cx.observe(&other, told).detach();
    });
    let panel = room
        .workspace
        .read_with(room.cx, |it, _| it.terminal_panel());
    panel.unwrap().update(room.cx, |it, cx| it.close(0, cx));
    room.until_free_again();
    assert!(!is_early.get());
    assert_eq!(room.cx.update(|_, cx| is_used(cx)), None);
    assert_eq!(lines(&programs).len(), 1);
    room.go_by(Duration::from_secs(1));
    room.click(ROW);
    room.until(ChatState::Ready);
}

#[gpui::test]
fn one_with_an_odd_name_or_paid_by_a_key_is_not_opened_there(cx: &mut TestAppContext) {
    let all = [
        ("--yolo", json!("One"), ""),
        ("b", json!("Two"), ""),
        ("c", json!("Three"), ""),
    ];
    let (mut room, programs) = open_own("past-terminal-odd", &all, Some(&["{id}"]), cx);
    let paid = PaidChats::new(&room.sessions.0);
    let payer = Payer {
        provider: "work".into(),
        address: "https://a.example".into(),
    };
    paid.write("b", Some(&payer)).unwrap();
    let mut ask = |at: usize| {
        room.cx.update(|window, cx| {
            let chat = room.panel.read(cx).chat.clone();
            chat.update(cx, |it, cx| it.ask_to_open_in_terminal(at, window, cx));
        });
        (room.asked_over().is_some(), room.told())
    };
    let (is_asked, why) = ask(0);
    assert!(
        !is_asked && why.contains("cannot be given to a command"),
        "{why}"
    );
    let (is_asked, why) = ask(1);
    assert!(!is_asked && why.contains("paid by a key"), "{why}");
    // It is said each time and nothing is started. The third can be.
    let (is_asked, why) = ask(2);
    assert!(is_asked && why.is_empty(), "{why}");
    // By the answer it can be paid by one.
    paid.write("c", Some(&payer)).unwrap();
    room.answer("ssh-yes");
    let why = room.told();
    assert!(why.contains("paid by a key"), "{why}");
    // Nor one of which that cannot be read.
    for file in std::fs::read_dir(room.sessions.0.join("paid-chats")).unwrap() {
        std::fs::write(file.unwrap().path(), "wrong").unwrap();
    }
    room.cx.update(|window, cx| {
        let chat = room.panel.read(cx).chat.clone();
        chat.update(cx, |it, cx| it.ask_to_open_in_terminal(2, window, cx));
    });
    assert!(room.asked_over().is_none() && room.told().contains("is not known"));
    assert_eq!((room.count_terminals(), lines(&programs).len()), (0, 0));
}

#[gpui::test]
fn only_what_is_missing_there_is_said_before(cx: &mut TestAppContext) {
    let all = [("a", json!("One"), "")];
    let (mut room, _programs) = open_own("past-terminal-words", &all, Some(&["{id}"]), cx);
    let asked = |room: &mut Room| {
        room.go_by(Duration::from_secs(1));
        let asked = room.ask_for_terminal().unwrap();
        room.answer("ssh-no");
        asked
    };
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    let change = |room: &mut Room, change: &dyn Fn(&mut AgentOptions)| {
        let mut options = AgentOptions::default();
        change(&mut options);
        agents.update(room.cx, |it, _| {
            it.pretend_options(&key("acme", "fake"), Ok(options))
        });
    };
    let first = asked(&mut room);
    assert!(
        first.contains("is not given the tools of xmide."),
        "{first}"
    );
    assert!(!first.contains("own account"), "{first}");
    for (name, said) in [
        ("one", "the tools of xmide or your connector."),
        ("two", "the tools of xmide or your 2 connectors."),
    ] {
        room.add(&program(name, &[]));
        let asked = asked(&mut room);
        assert!(asked.contains(said), "{asked}");
    }
    // One that takes none misses nothing there.
    let takes = |room: &mut Room, takes| {
        agents.update(room.cx, |it, cx| {
            it.pretend_takes(&key("acme", "fake"), takes, cx)
        });
    };
    takes(&mut room, Some(false));
    let none = asked(&mut room);
    assert!(!none.contains("There it is not given"), "{none}");
    takes(&mut room, None);
    let id = room.providers().add(&work()).unwrap();
    change(&mut room, &|it| {
        it.tools.insert("xmide-editor".into(), false);
        it.provider = Some(id.clone());
    });
    let last = asked(&mut room);
    assert!(last.contains("is not given your 2 connectors."), "{last}");
    assert!(last.contains("not the key chosen for its chats"), "{last}");
}

#[gpui::test]
fn it_is_not_offered_where_the_plugin_says_nothing(cx: &mut TestAppContext) {
    let all = [("a", json!("One"), "say old")];
    let (mut room, _programs) = open_own("past-terminal-none", &all, None, cx);
    room.point_at(ROW);
    assert!(!room.is_drawn(BUTTON));
    // As before there was one.
    room.go_by(Duration::from_secs(1));
    room.cx.simulate_keystrokes("shift-enter");
    assert!(room.asked_over().is_none());
    room.until(ChatState::Ready);
}

/// Whether the first in the list of this chat is used, and how.
fn used(chat: &Entity<AgentChat>, cx: &App) -> Option<[&'static str; 2]> {
    let its = chat.read(cx);
    let past = &its.chat().unwrap().past_rows()[0].past;
    its.in_use(chat.entity_id(), past, cx)
}

/// It has other options, and mostly the same place for its chats.
#[gpui::test]
fn an_agent_and_a_copy_of_it_do_not_have_the_same_one_at_once(cx: &mut TestAppContext) {
    let all = [("a", json!("One"), "say old")];
    let (mut room, _programs) = open_own("past-terminal-copy", &all, Some(&["{id}"]), cx);
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    let fake = key("acme", "fake");
    let copy = agents.update(room.cx, |it, cx| {
        let copy = it.duplicate(&fake, cx).unwrap();
        let give = |_: &DeclaredAgent, options: &mut AgentOptions| {
            options.command = Some(fake_agent().into());
            Ok(())
        };
        it.change_options(&copy, give, cx).unwrap();
        copy
    });
    wait_for_the_look(&agents, room.cx);
    let its = room.other_window();
    let other = room.cx.update(|_, cx| cx.new(|cx| AgentChat::new(its, cx)));
    let is = |room: &mut Room, is: &dyn Fn(&Chat) -> bool| {
        wait_until(&room.workspace, "the copy", room.cx, &|cx| {
            other.read_with(cx, |it, _| it.chat().is_some_and(is))
        });
    };
    other.update(room.cx, |it, cx| it.start(copy.clone(), Aim::Past, cx));
    is(&mut room, &|it| it.past_rows().len() == 1);

    // In a terminal with the one.
    room.ask_for_terminal().unwrap();
    room.answer("ssh-yes");
    room.until_printed("hello from it");
    let word = room.cx.update(|_, cx| used(&other, cx)).map(|it| it[0]);
    assert_eq!(word, Some("In a terminal"));
    room.type_in_terminal("enter");
    room.until_ended();

    // And in a chat with the other.
    other.update(room.cx, |it, cx| it.open_past(0, cx));
    is(&mut room, &|it| it.state() == ChatState::Ready);
    let (word, why) = room.states_of(0);
    assert!(
        word == "Open" && why.contains("a copy of this agent"),
        "{why}"
    );
    room.told();
    room.type_in_terminal("enter");
    assert!(room.told().contains("open in another place"));
    // One of another agent that calls it so is something else.
    let third = key("acme", "third");
    let mut shares = |one, other| {
        room.cx
            .update(|_, cx| Agents::may_share_chats(one, other, cx))
    };
    assert!(shares(&copy, &fake) && !shares(&copy, &third) && !shares(&fake, &third));
}

#[gpui::test]
fn one_is_free_again_once_its_program_was_ended_by_xmide(cx: &mut TestAppContext) {
    let all = [("a", json!("One"), "say old")];
    let (mut room, programs) = open_own("past-terminal-trust", &all, Some(&["{id}"]), cx);
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    let past = room.chat(|it| it.past_rows()[0].past.clone()).unwrap();
    let open = |room: &mut Room| {
        room.ask_for_terminal().unwrap();
        room.answer("ssh-yes");
        room.until_printed("hello from it");
        let process = std::fs::read_to_string(programs.0.join("process")).unwrap();
        process.trim().parse().unwrap()
    };
    let has = |cx: &App| InTerminal::has(&key("acme", "fake"), &past, cx);
    // Its window closes, or xmide quits.
    open(&mut room);
    let panel = room
        .workspace
        .read_with(room.cx, |it, _| it.terminal_panel());
    panel.unwrap().update(room.cx, |it, cx| it.end_agents(cx));
    wait_until(&room.workspace, "its end", room.cx, &|cx| {
        !cx.update(|_, cx| has(cx))
    });

    // The trust is taken back: not free before the program is gone.
    room.go_by(Duration::from_secs(1));
    let process: u32 = open(&mut room);
    let is_early = Rc::new(Cell::new(false));
    let (early, past) = (is_early.clone(), past.clone());
    let folder = room.work();
    room.cx.update(|_, cx| {
        let told = move |_: Entity<AgentChat>, cx: &mut App| {
            let has = InTerminal::has(&key("acme", "fake"), &past, cx);
            early.set(early.get() || !has && is_there(process));
        };
        cx.observe(&chat, told).detach();
        crate::agent_trust::stop_trusting(folder, cx);
    });
    wait_until(&room.workspace, "its end", room.cx, &|cx| {
        !cx.update(|_, cx| has(cx))
    });
    assert!(!is_early.get() && !is_there(process));
}
