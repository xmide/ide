//! A chat goes on in a terminal and comes back (`agent_chat/there_and_back.rs`). What the agent keeps
//! of it is in a file, which the test writes as the other program would have.

use std::cell::Cell;
use std::fs;
use std::rc::Rc;

use serde_json::json;

use super::install::with_terminals;
use super::*;
use crate::agent_chat::Away;
use crate::agents::tests::write_program;

const THERE: &str = "agent-go-there";
const SHOW: &str = "agent-show-there";
const BACK: &str = "agent-take-back";
const AGAIN: &str = "agent-open-again";

/// Says in `log` how it was started, and whether the agent of the chat still runs. It ends with what
/// is written to it as its status.
const INTERFACE: &str = r#"
    dir="${0%/*}"
    kill -0 $(cat "$dir/agent") 2>/dev/null && echo early >> "$dir/log"
    echo "$*" >> "$dir/log"
    echo $$ > "$dir/process"
    echo "hello from it"
    read status
    exit $status"#;

/// As the other, and told to end it waits until there is `go` beside it, and then has the agent keep
/// what is in `last`.
const SLOW: &str = r#"
    dir="${0%/*}"
    trap 'told=1' HUP
    echo "$*" >> "$dir/log"
    echo $$ > "$dir/process"
    echo "hello from it"
    tries=0
    while [ -z "$told" ] || [ ! -e "$dir/go" ]; do
        sleep 0.02
        tries=$((tries+1))
        [ $tries = 3000 ] && exit 9
    done
    cp "$dir/last" "$dir/kept"
    exit 0"#;

/// Goes on when it is told to end, but not for ever.
const STUBBORN: &str = r#"
    trap '' HUP
    echo "$*" >> "${0%/*}/log"
    echo $$ > "${0%/*}/process"
    echo "hello from it"
    exec sleep 60"#;

/// Two entries: what the user said, and an answer.
pub(super) fn turn(said: &str) -> String {
    let piece = |of: &str, id: &str, text: &str| {
        let content = json!({"type": "text", "text": text});
        let said = json!({"sessionUpdate": format!("{of}_message_chunk"), "messageId": id,
            "content": content});
        format!("update {said}\n")
    };
    piece("user", &format!("u-{said}"), said) + &piece("agent", &format!("a-{said}"), "done")
}

/// A chat that can go there, in which this was said, and the folder of its program.
pub(super) fn open_with<'a>(
    name: &str,
    said: &str,
    args: &[&str],
    cx: &'a mut TestAppContext,
) -> (Room<'a>, TestFolder) {
    let there = TestFolder::new(&format!("there-{name}-programs"), &["log", "agent"]);
    write_program(&there.0.join("own"), INTERFACE);
    let file = there.0.join("kept");
    let mut its = agent("fake", args);
    its.args.push(format!("--kept-file={}", file.display()));
    its.own_interface = Some(DeclaredInterface {
        program: Some(there.0.join("own").display().to_string()),
        args: vec!["new".into()],
        resume: Some(vec!["--chat={id}".into()]),
    });
    let path = std::env::var("PATH").unwrap();
    fs::write(&file, "[]").unwrap();
    let mut room = open_with_agents(&format!("there-{name}"), cx, |it, cx| {
        it.pretend(its, found(), &path, cx);
    });
    room.keep(&there, said);
    room.go_by(Duration::from_millis(500));
    with_terminals("/bin/cat".into(), &mut room);
    room.trust();
    (room, there)
}

/// The same with the chat open, which the agent kept from before.
pub(super) fn open_said<'a>(
    name: &str,
    said: &str,
    args: &[&str],
    cx: &'a mut TestAppContext,
) -> (Room<'a>, TestFolder) {
    let (mut room, there) = open_with(name, said, args, cx);
    room.click("agent-past-acme-fake");
    room.until_past(1);
    room.go_by(Duration::from_secs(1));
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    (room, there)
}

fn log(there: &TestFolder) -> Vec<String> {
    let log = fs::read_to_string(there.0.join("log")).unwrap();
    log.lines().map(str::to_owned).collect()
}

fn process_in(there: &TestFolder) -> u32 {
    let process = fs::read_to_string(there.0.join("process")).unwrap();
    process.trim().parse().unwrap()
}

impl Room<'_> {
    /// Has the agent keep this chat, with this in it.
    pub(super) fn keep(&self, there: &TestFolder, script: &str) {
        let all = json!([{"sessionId": "a", "title": "One", "cwd": self.work(), "script": script,
            "updatedAt": "2020-01-02T03:04:05Z"}]);
        fs::write(there.0.join("kept"), all.to_string()).unwrap();
    }

    /// Presses the button of the chat. What is asked.
    pub(super) fn ask_to_go(&mut self) -> Option<String> {
        self.go_by(Duration::from_secs(1));
        self.click(THERE);
        self.asked_over().map(|it| it.1)
    }

    /// Goes there, and waits until the program says something.
    pub(super) fn go(&mut self, there: &TestFolder) {
        let process = self.process();
        fs::write(there.0.join("agent"), process.to_string()).unwrap();
        assert!(self.ask_to_go().is_some());
        self.answer("ssh-yes");
        self.until_runs(there, 1);
    }

    fn until_runs(&mut self, there: &TestFolder, times: usize) {
        wait_until(&self.workspace, "the program", self.cx, &|_| {
            log(there).len() == times
        });
        self.until_chat("it is there", |it| matches!(it.away(), Some(Away::There)));
        self.until_printed("hello from it");
    }

    /// Ends the program with this status, and waits until the chat is back.
    pub(super) fn end_there(&mut self, status: &str) {
        self.type_in_terminal(&format!("{status} enter"));
        self.until_back();
    }

    pub(super) fn until_back(&mut self) {
        self.until_chat("it is back", |it| {
            it.away().is_none() && it.state() == ChatState::Ready
        });
        self.cx.run_until_parked();
    }

    /// Has the time go by until the chat was tried to be opened as often as it is.
    fn until_not_opened(&mut self) {
        for _ in 0..500 {
            let is_so = |it: &Chat| matches!(it.away(), Some(Away::Failed(_)));
            if self.chat(is_so) == Some(true) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
            self.go_by(Duration::from_millis(200));
        }
        panic!("it is still tried");
    }

    fn close_terminal(&mut self) {
        let panel = self
            .workspace
            .read_with(self.cx, |it, _| it.terminal_panel());
        panel.unwrap().update(self.cx, |it, cx| it.close(0, cx));
    }

    /// Writes what the program has the agent keep when it is let end.
    fn has_last(&self, there: &TestFolder, script: &str) {
        let kept = fs::read_to_string(there.0.join("kept")).unwrap();
        self.keep(there, script);
        fs::rename(there.0.join("kept"), there.0.join("last")).unwrap();
        fs::write(there.0.join("kept"), kept).unwrap();
    }

    fn is_leaving_there(&mut self) -> bool {
        self.cx.run_until_parked();
        self.chat(Chat::is_leaving_there).unwrap()
    }

    fn away_in_line(&mut self) -> &'static str {
        self.chat(Chat::own_state).unwrap().0
    }

    fn untrust(&mut self) {
        let work = self.work();
        self.cx
            .update(|_, cx| crate::agent_trust::stop_trusting(work, cx));
    }
}

#[gpui::test]
fn a_chat_goes_on_there_and_comes_back_when_the_program_ends(cx: &mut TestAppContext) {
    let (mut room, there) = open_said("ends", &turn("one"), &["--stay", "--tools"], cx);
    let asked = room.ask_to_go().unwrap();
    assert!(asked.contains("not given the tools of xmide"), "{asked}");
    assert!(asked.contains("Its mode may be another"), "{asked}");
    room.answer("ssh-no");
    assert_eq!(room.state(), Some(ChatState::Ready));

    room.click("agent-prompt");
    room.cx.simulate_input("not sent");
    let said = room.copy_all();
    room.go(&there);
    // By force, as it did not end when it was told to; and only then the other one was started.
    assert_eq!(log(&there), ["--chat=a"]);
    assert_eq!(room.terminal(TerminalPanel::agents_at_work), Some(1));

    // It is there to be read, and nothing else can be done with it.
    assert_eq!(room.copy_all(), said);
    assert_eq!(
        (room.problem(), room.away_in_line()),
        (String::new(), "In a terminal")
    );
    for name in [
        "agent-prompt",
        "agent-send",
        "agent-options",
        THERE,
        "agent-account",
    ] {
        assert!(!room.is_drawn_now(name), "{name}");
    }
    assert_eq!(room.chat(Chat::can_copy), Some(false));
    assert_eq!(room.chat(|it| it.place_to_edit(0).is_some()), Some(false));
    let sent = room.panel.update(room.cx, |it, cx| {
        let text = vec![Content::Text("no".into())];
        it.chat.update(cx, |it, cx| it.send(text, cx))
    });
    assert!(!room.cx.executor().block_test(sent));

    room.keep(&there, &(turn("one") + &turn("two")));
    room.end_there("0");
    assert!(room.copy_all().contains("two"));
    assert!(room.is_drawn_now("agent-from-terminal"));
    assert_eq!(room.written(), "not sent");
    assert_eq!(room.chat(Chat::came_back_in_words), Some(Vec::new()));
    // It takes a prompt as before.
    room.go_by(Duration::from_secs(1));
    room.click("agent-prompt");
    room.cx.simulate_keystrokes("enter");
    room.until(ChatState::Ready);
    assert_eq!(room.written(), "");
}

#[gpui::test]
fn the_account_is_not_known_while_the_chat_is_there(cx: &mut TestAppContext) {
    let account = format!("xm-account-there-{}", std::process::id());
    let account = std::env::temp_dir().join(account);
    fs::write(&account, "").unwrap();
    let its = format!("--account={}", account.display());
    let (mut room, there) = open_said("whose", &turn("one"), &[&its, "--auth-status"], cx);
    let key = agent("fake", &[]).key;
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    let is_known = |room: &mut Room| {
        room.cx.run_until_parked();
        agents.read_with(room.cx, |it, _| it.accounts(&key).is_some())
    };
    let is_said = |it: &Chat| it.auth().is_some_and(|it| it.accounts().is_some());
    room.until_chat("what it says", is_said);
    assert!(is_known(&mut room));
    room.go(&there);
    assert!(!is_known(&mut room));
    room.end_there("0");
    room.until_chat("what it says again", is_said);
    assert!(is_known(&mut room));
    fs::remove_file(&account).unwrap();
}

#[gpui::test]
fn it_comes_back_once_its_tab_is_closed_or_the_user_takes_it(cx: &mut TestAppContext) {
    let (mut room, there) = open_said("closed", &turn("one"), &[], cx);
    room.go(&there);
    // The program is gone before the agent is started again.
    let is_early = Rc::new(Cell::new(false));
    let early = is_early.clone();
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    let programs = there.0.join("process");
    let watch = move |room: &mut Room| {
        let (early, programs) = (early.clone(), programs.clone());
        room.cx.update(|_, cx| {
            let told = move |chat: Entity<AgentChat>, cx: &mut App| {
                let is_opened = chat.read(cx).chat().is_some_and(|it| it.away().is_none());
                let process = fs::read_to_string(&programs).unwrap();
                let process = process.trim().parse().unwrap();
                early.set(early.get() || is_opened && is_there(process));
            };
            cx.observe(&chat, told).detach();
        });
    };
    watch(&mut room);
    room.close_terminal();
    room.until_back();
    assert!(!is_early.get());

    fs::write(there.0.join("log"), "").unwrap();
    room.go(&there);
    let process = process_in(&there);
    // The tab is shown, from wherever the user is.
    room.workspace.update(room.cx, |it, cx| {
        it.terminal_panel()
            .unwrap()
            .update(cx, TerminalPanel::new_terminal);
        it.toggle_bottom_dock(cx);
    });
    assert_eq!(room.terminal(|it| it.active()), Some(2));
    room.click(SHOW);
    assert_eq!(room.terminal(|it| it.active()), Some(1));
    assert!(
        room.workspace
            .read_with(room.cx, |it, _| it.bottom_dock.is_visible())
    );

    room.click(BACK);
    let (_, asked) = room.asked_over().unwrap();
    assert!(asked.contains("may be lost"), "{asked}");
    room.answer("ssh-no");
    assert!(is_there(process));
    room.go_by(Duration::from_secs(1));
    room.click(BACK);
    room.answer("ssh-yes");
    room.until_back();
    assert!(!is_there(process) && !is_early.get());
    // Those that are not of the chat stay.
    assert_eq!(room.terminal(|it| it.titles().len()), Some(2));
}

#[gpui::test]
fn a_program_that_fails_is_said_and_enter_there_goes_on_with_the_chat(cx: &mut TestAppContext) {
    let (mut room, there) = open_said("status", &turn("one"), &["--stay"], cx);
    room.go(&there);
    room.end_there("7");
    let said = room.chat(Chat::came_back_in_words).unwrap().concat();
    assert!(said.contains("with the status 7"), "{said}");
    assert!(room.is_drawn_now("agent-came-back"));

    // What it said is still there. Enter ends the agent first, and it is the same chat: not one that
    // is still held.
    fs::write(there.0.join("agent"), room.process().to_string()).unwrap();
    room.type_in_terminal("");
    room.cx.simulate_event(gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse("enter").unwrap(),
        is_held: true,
    });
    room.cx.run_until_parked();
    assert_eq!(room.state(), Some(ChatState::Ready));
    room.type_in_terminal("enter");
    assert_eq!(room.away_in_line(), "In a terminal");
    room.until_runs(&there, 2);
    assert_eq!(log(&there), ["--chat=a", "--chat=a"]);
    assert_eq!(room.terminal(|it| it.titles().len()), Some(1));
    room.end_there("0");
    let said = room.chat(Chat::came_back_in_words).unwrap().concat();
    assert!(said.starts_with("Nothing was added"), "{said}");

    // Not while the agent works: Enter says why.
    room.go_by(Duration::from_secs(1));
    room.click("agent-prompt");
    room.send("hold");
    room.until(ChatState::Working);
    room.told();
    room.type_in_terminal("enter");
    assert!(room.told().contains("may be at work"));
    assert_eq!(room.state(), Some(ChatState::Working));
}

#[gpui::test]
fn one_that_fails_once_is_tried_again(cx: &mut TestAppContext) {
    let (mut room, there) = open_said("twice", &turn("one"), &[], cx);
    room.go(&there);
    room.keep(&there, "fail it is still written");
    room.type_in_terminal("0 enter");
    // The first time, for which no time has to go by here.
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(20));
        room.cx.run_until_parked();
    }
    assert_eq!(
        (room.state(), room.problem()),
        (Some(ChatState::Over), String::new())
    );
    room.keep(&there, &turn("one"));
    room.go_by(Duration::from_secs(4));
    room.until_back();
}

#[gpui::test]
fn one_that_cannot_be_opened_again_stays_and_says_why(cx: &mut TestAppContext) {
    let (mut room, there) = open_said("fails", &turn("one"), &[], cx);
    room.go(&there);
    let said = room.copy_all();
    room.keep(&there, "fail it is torn");
    room.type_in_terminal("0 enter");
    room.until_not_opened();
    assert_eq!(room.problem(), "The fake did not open this chat.");
    assert!(room.said().contains("it is torn"), "{}", room.said());
    assert_eq!(room.copy_all(), said);
    assert!(!room.is_drawn_now("agent-prompt"));

    // Not while a terminal has it.
    room.type_in_terminal("enter");
    room.until_runs(&there, 2);
    room.type_in_terminal("0 enter");
    room.until_not_opened();
    room.keep(&there, &turn("one"));
    room.go_by(Duration::from_secs(4));
    room.click(AGAIN);
    room.until_back();
    assert_eq!(room.copy_all(), said);
}

#[gpui::test]
fn it_is_not_offered_while_something_goes_on_or_could_be_lost(cx: &mut TestAppContext) {
    let (mut room, there) = open_with("why", "", &["--tools"], cx);
    let why = |room: &mut Room| {
        room.panel.update(room.cx, |it, cx| {
            it.chat.update(cx, |it, cx| it.stays_here(cx)).unwrap()
        })
    };
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    // A fresh one is offered until there is something to go on with.
    assert!(room.is_drawn_now("agent-terminal-acme-fake") && !room.is_drawn_now(THERE));
    assert!(why(&mut room).contains("has not answered"));
    room.send("say yes\nhold");
    room.until_chat("an answer", Chat::has_answer);
    assert!(!room.is_drawn_now("agent-terminal-acme-fake") && room.is_drawn_now(THERE));
    let said = why(&mut room);
    assert!(said.contains("may be at work"), "{said}");
    // A click says it, and nothing is asked.
    room.told();
    room.click(THERE);
    assert!(room.told().contains("may be at work") && room.asked_over().is_none());
    room.click("agent-stop");
    room.until(ChatState::Ready);
    assert!(room.ask_to_go().is_some());

    // It is looked at again when the user says yes.
    let sent = room.panel.update(room.cx, |it, cx| {
        let text = vec![Content::Text("say more\nhold".into())];
        it.chat.update(cx, |it, cx| it.send(text, cx))
    });
    sent.detach();
    room.until(ChatState::Working);
    room.told();
    room.answer("ssh-yes");
    assert!(room.told().contains("may be at work"));
    assert_eq!(room.state(), Some(ChatState::Working));
    room.leave_anyway();
    assert!(log(&there).is_empty());
}

#[gpui::test]
fn it_is_not_offered_while_a_subagent_is_at_work(cx: &mut TestAppContext) {
    let (mut room, _there) = open_said("subagent", &turn("one"), &[], cx);
    let mut child = json!({"sessionUpdate": "subagent_update", "sessionId": "helper",
        "state": {"state": "running"}});
    room.run(&format!("update {child}"));
    let why = |room: &mut Room| {
        room.panel.update(room.cx, |it, cx| {
            it.chat.update(cx, |it, cx| it.stays_here(cx))
        })
    };
    assert!(why(&mut room).unwrap().contains("may be at work"));
    child["state"]["state"] = "idle".into();
    room.run(&format!("update {child}"));
    assert_eq!(why(&mut room), None);
}

#[gpui::test]
fn it_ends_with_the_trust_and_with_the_window(cx: &mut TestAppContext) {
    let (mut room, there) = open_said("trust", &turn("one"), &[], cx);
    room.go(&there);
    let process = process_in(&there);
    room.untrust();
    room.until_gone(process);
    room.until_chat("why not", |it| matches!(it.away(), Some(Away::Failed(_))));
    let why = room.problem();
    assert!(
        why.contains("/work any more, so The fake was stopped"),
        "{why}"
    );
    // The user is asked for it only when they want it back.
    assert!(room.asked_over().is_none());
    // That the folder is not trusted is told over the button.
    room.told();
    room.click(AGAIN);
    assert!(room.asked_over().is_some());
    room.answer("ssh-no");
    assert!(
        room.problem().contains("did not let agents work"),
        "{}",
        room.problem()
    );
    room.go_by(Duration::from_secs(1));
    room.click(AGAIN);
    room.answer("ssh-yes");
    room.until_back();

    // The window is closed after a question, and nothing is opened by that.
    fs::write(there.0.join("log"), "").unwrap();
    room.go(&there);
    let process = process_in(&there);
    let is_asked = |room: &mut Room| {
        room.workspace
            .read_with(room.cx, |it, cx| it.asks_before_closing(cx))
    };
    assert!(is_asked(&mut room));
    // As when xmide quits, where the chat may hear of it before it is ended itself.
    let panel = room
        .workspace
        .read_with(room.cx, |it, _| it.terminal_panel());
    panel.unwrap().update(room.cx, |it, cx| it.end_agents(cx));
    room.until_gone(process);
    room.go_by(Duration::from_secs(20));
    assert!(room.chat(|it| it.away().is_some()).unwrap());
    room.workspace.update(room.cx, |it, cx| it.end_agents(cx));
    room.go_by(Duration::from_secs(20));
    assert_eq!(room.state(), None);
    assert!(!is_asked(&mut room));
}

#[gpui::test]
fn a_chat_that_is_left_leaves_its_terminal(cx: &mut TestAppContext) {
    let (mut room, there) = open_said("left", &turn("one"), &[], cx);
    room.go(&there);
    let process = process_in(&there);
    room.click("agent-leave");
    // Nothing is lost by that, so nothing is asked.
    assert_eq!((room.state(), room.asked_over()), (None, None));
    room.click("agent-past-acme-fake");
    room.until_past(1);
    assert!(is_there(process));
    assert_eq!(room.states_of(0).0, "In a terminal");
    room.type_in_terminal("0 enter");
    room.until_gone(process);
    room.cx.run_until_parked();
    assert_eq!(room.chat(Chat::is_listing), Some(true));
}

#[gpui::test]
fn a_chat_goes_back_to_its_account_and_not_to_a_key(cx: &mut TestAppContext) {
    let (mut room, there) = open_said("paid", &turn("one"), &[], cx);
    room.go(&there);
    let id = room.providers().add(&super::paid_by::work()).unwrap();
    room.choose_provider(Some(&id));
    room.end_there("0");
    let paid = room.chat(Chat::paid_by).unwrap();
    assert_eq!(paid.as_deref(), Some("Its own sign-in, for this chat"));
}

#[gpui::test]
fn nothing_is_opened_there_if_the_chat_is_left_first(cx: &mut TestAppContext) {
    let (mut room, there) = open_said("early", &turn("one"), &["--stay"], cx);
    // It is asked for by the command, which goes there once it is.
    room.go_by(Duration::from_secs(1));
    room.cx.dispatch_action(crate::GoOnInTerminal);
    room.answer("ssh-yes");
    assert_eq!(room.away_in_line(), "In a terminal");
    // Nothing can be sent to it while it ends.
    assert!(is_there(room.process()));
    assert_eq!(room.state(), Some(ChatState::Over));
    room.click("agent-leave");
    assert_eq!((room.state(), room.asked_over()), (None, None));
    room.until_left();

    // Nor if its folder is not trusted by then, and the chat says so.
    room.click("agent-past-acme-fake");
    room.until_past(1);
    room.go_by(Duration::from_secs(1));
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    let process = room.process();
    assert!(room.ask_to_go().is_some());
    room.answer("ssh-yes");
    room.untrust();
    room.until_gone(process);
    room.until_chat("why", |it| it.away().is_none());
    assert!(room.problem().contains("any more, so The fake was stopped"));
    room.go_by(Duration::from_secs(10));
    assert!(log(&there).is_empty());
    assert_eq!(room.terminal(TerminalPanel::agents_at_work).unwrap_or(0), 0);
}

#[gpui::test]
fn it_is_there_to_be_read_until_it_is_open_again(cx: &mut TestAppContext) {
    let (mut room, there) = open_said("read", &turn("one"), &[], cx);
    room.go(&there);
    let said = room.copy_all();
    // The agent says some of it, and then nothing more.
    room.keep(&there, &(turn("other") + "hold"));
    room.type_in_terminal("0 enter");
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    wait_until(&room.workspace, "a part of it", room.cx, &|cx| {
        let is_loading = |it: &AgentChat| it.coming().is_some_and(|it| it.session().is_some());
        chat.read_with(cx, |it, _| is_loading(it))
    });
    room.cx.run_until_parked();
    assert_eq!(room.copy_all(), said);
    assert!(room.is_drawn_now("agent-away") && !room.is_drawn_now("agent-prompt"));
    assert!(!room.is_drawn_now(AGAIN) && room.away_in_line() == "Starting");
    // It is open, for the lists of others and for the terminal, and is not opened twice.
    let past = room.chat(|it| it.as_past().unwrap()).unwrap();
    let key = agent("fake", &[]).key;
    let is_used =
        |room: &mut Room| chat.read_with(room.cx, |it, cx| it.uses(&key, &past, cx).is_some());
    assert!(is_used(&mut room));
    chat.update(room.cx, AgentChat::open_again);
    assert!(is_used(&mut room));
    room.type_in_terminal("enter");
    assert!(room.told().contains("on its way there or back"));
    // That it takes long is said.
    room.go_by(Duration::from_secs(60));
    assert!(
        room.problem().contains("still opening this chat"),
        "{}",
        room.problem()
    );
    room.click("agent-leave");
    assert_eq!(room.state(), None);
}

#[gpui::test]
fn what_is_new_and_what_is_missing_is_said(cx: &mut TestAppContext) {
    let said = [turn("one"), turn("two"), turn("three")].concat();
    let (mut room, there) = open_said("since", &said, &[], cx);
    let after = |room: &mut Room, now: &[&str]| {
        fs::write(there.0.join("log"), "").unwrap();
        room.go(&there);
        room.keep(&there, &now.iter().map(|it| turn(it)).collect::<String>());
        room.end_there("0");
        let from = room.chat(Chat::new_from_terminal).unwrap();
        (from, room.chat(Chat::came_back_in_words).unwrap().concat())
    };
    let (from, said) = after(&mut room, &["one", "two", "three"]);
    assert!(
        from.is_none() && said.starts_with("Nothing was added"),
        "{said}"
    );
    assert!(!room.is_drawn_now("agent-from-terminal"));
    let (from, said) = after(&mut room, &["one", "two", "three", "four", "five"]);
    assert_eq!((from, &*said), (Some(6), ""));
    let (from, said) = after(&mut room, &["one", "six"]);
    let missing = "4 of your messages are not in it any more.";
    assert_eq!((from, &*said), (Some(2), missing));
    assert!(room.is_drawn_now("agent-from-terminal") && room.is_drawn_now("agent-came-back"));
    // It stays where it is, and what is said goes with the next prompt.
    room.go_by(Duration::from_secs(1));
    room.click("agent-prompt");
    room.run("say seven");
    assert!(!room.is_drawn_now("agent-came-back"));
    assert!(room.is_drawn_now("agent-from-terminal"));
}

#[gpui::test]
fn the_mode_is_asked_for_as_it_was(cx: &mut TestAppContext) {
    let mode = |now: &str, all: &[&str]| {
        let all = all.iter().map(|it| json!({"value": it, "name": it}));
        json!({"id": "mode", "name": "Mode", "category": "mode", "type": "select",
            "currentValue": now, "options": all.collect::<Vec<_>>()})
    };
    let both = json!({"configOptions": [mode("ask", &["ask", "plan"])]});
    let args = format!("--options={both}");
    let (mut room, there) = open_said("mode", &turn("one"), &[&args], cx);
    let id = room.chat(|it| it.options().unwrap().iter().next().unwrap().id.clone());
    let id = id.unwrap();
    let now = |room: &mut Room| {
        room.chat(|it| it.options().unwrap().get(&id).unwrap().current.clone())
            .unwrap()
    };
    let number = room.number();
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.set_option(number, &id, "plan", cx));
    room.until_chat("the mode", |it| {
        it.options().unwrap().get(&id).unwrap().current == "plan"
    });
    room.go(&there);
    room.end_there("0");
    // The agent began in the other one.
    assert_eq!(now(&mut room), "plan");
    assert_eq!(room.chat(|it| it.not_as_before().len()), Some(0));
    let said = "As before the terminal again: Mode plan.";
    assert_eq!(room.set_back(), Some((said.into(), None)));
}

#[gpui::test]
fn a_mode_that_is_not_as_it_was_is_said(cx: &mut TestAppContext) {
    use super::edit::{mode, told};
    let args = [
        &*format!("--options={}", json!({"configOptions": [mode("ask")]})),
        "--set=refuse",
    ];
    let (mut room, there) = open_said("other", &turn("one"), &args, cx);
    // The agent took another by itself.
    room.go_by(Duration::from_secs(1));
    room.run(&told(&[mode("auto")]));
    room.go(&there);
    room.keep(&there, &turn("one"));
    room.end_there("0");
    let others = room.chat(|it| {
        let others = crate::agent_options::not_as_before(
            &it.not_as_before(),
            crate::agent_options::Before::Terminal,
        );
        let words = |it: Vec<crate::agent_options::Said>| {
            it.iter()
                .map(|it| it.0.to_string())
                .collect::<Vec<_>>()
                .join(" ")
        };
        others.into_iter().map(words).collect::<Vec<_>>()
    });
    let others = others.unwrap().concat();
    assert!(
        others.starts_with("Not as before the terminal: Mode is"),
        "{others}"
    );
    assert!(room.is_drawn_now("agent-not-as-before"));
    // Until something is sent.
    room.go_by(Duration::from_secs(1));
    room.click("agent-prompt");
    room.run("say on");
    assert!(!room.is_drawn_now("agent-came-back"));
}

#[gpui::test]
fn it_never_asks_less_by_itself(cx: &mut TestAppContext) {
    use super::edit::{model, told};
    let mode = |now: &str| {
        let all = ["ask", "plan", "all", "auto", "build"];
        let all = all.map(|it| json!({"value": it, "name": if it == "all" { "YOLO" } else { it }}));
        json!({"id": "mode", "name": "Mode", "category": "mode", "type": "select",
            "currentValue": now, "options": all})
    };
    let ask = format!(
        "--options={}",
        json!({"configOptions": [mode("ask"), model("Small")]})
    );
    let (mut room, there) = open_said("less", &turn("one"), &[&ask], cx);
    let now = |room: &mut Room| {
        let now = |it: &Chat| it.options().unwrap().iter().next().unwrap().current.clone();
        room.chat(now).unwrap()
    };
    let others = |room: &mut Room| room.chat(|it| it.not_as_before().len()).unwrap();
    // The agent changed it here, as it does when the user takes a plan.
    room.go_by(Duration::from_secs(1));
    room.run(&told(&[mode("plan"), model("Big")]));
    room.go(&there);
    room.end_there("0");
    assert_eq!((&*now(&mut room), others(&mut room)), ("plan", 0));
    let again = "As before the terminal again:";
    let said = format!("{again} Mode plan, Model Big.");
    assert_eq!(room.set_back(), Some((said, None)));

    // It did all without asking, or decided itself, and comes back as one that asks: that may be of
    // the user. Of the last it is not known what it asks.
    for before in ["all", "auto", "build"] {
        room.go_by(Duration::from_secs(1));
        room.click("agent-prompt");
        room.run(&told(&[mode(before), model("Big")]));
        room.go_by(Duration::from_secs(1));
        fs::write(there.0.join("log"), "").unwrap();
        room.go(&there);
        room.end_there("0");
        let its = (&*now(&mut room), others(&mut room));
        assert_eq!(its, ("ask", 1), "{before}");
        assert!(room.is_drawn_now("agent-not-as-before"));
        // Only what was set back is said to be.
        let said = format!("{again} Model Big.");
        assert_eq!(room.set_back(), Some((said, None)));
    }
}

#[gpui::test]
fn the_program_has_a_moment_to_write_what_it_has(cx: &mut TestAppContext) {
    let (mut room, there) = open_said("moment", &turn("one"), &[], cx);
    write_program(&there.0.join("own"), SLOW);
    room.go(&there);
    room.has_last(&there, &(turn("one") + &turn("two")));
    assert!(room.cx.debug_bounds("terminal-message").is_none());
    room.close_terminal();
    // It is seen that it waits, in both places, and nothing is opened before.
    assert!(room.is_leaving_there() && room.is_drawn_now("agent-away"));
    assert!(!room.is_drawn_now(BACK));
    assert!(room.cx.debug_bounds("terminal-message").is_some());
    assert_eq!(room.terminal(|it| it.titles().len()), Some(1));
    assert_eq!(room.terminal(TerminalPanel::agents_at_work), Some(1));
    // A yes that comes now takes nothing of its time.
    let past = room.chat(|it| it.as_past().unwrap()).unwrap();
    let key = agent("fake", &[]).key;
    room.cx.update(|_, cx| {
        let its = crate::agent_chat::InTerminal::of(&key, &past, cx).unwrap();
        its.close(cx);
    });
    assert!(room.is_leaving_there());
    let process = process_in(&there);
    fs::write(there.0.join("go"), "").unwrap();
    room.until_back();
    assert!(!is_there(process) && room.copy_all().contains("two"));
    assert_eq!(room.chat(Chat::came_back_in_words), Some(Vec::new()));
    // Its tab is gone with it: this is a shell.
    assert_eq!(room.terminal(TerminalPanel::agents_at_work), Some(0));
}

#[gpui::test]
fn one_that_goes_on_is_ended_by_force_and_that_is_said(cx: &mut TestAppContext) {
    let (mut room, there) = open_said("force", &turn("one"), &[], cx);
    write_program(&there.0.join("own"), STUBBORN);
    room.go(&there);
    let process = process_in(&there);
    room.click(BACK);
    let started = std::time::Instant::now();
    room.answer("ssh-yes");
    assert!(room.is_leaving_there() && is_there(process));
    // The second time it is now.
    room.close_terminal();
    room.until_gone(process);
    assert!(started.elapsed() < xm_process::STOP_TIMEOUT);
    room.until_back();
    let said = room.chat(Chat::came_back_in_words).unwrap();
    assert!(said[0].contains("was ended by force"), "{said:?}");
    assert!(said[1].starts_with("Nothing was added"), "{said:?}");
}

#[gpui::test]
fn force_is_told_where_no_chat_says_it(cx: &mut TestAppContext) {
    let (mut room, there) = open_said("told", &turn("one"), &[], cx);
    write_program(&there.0.join("own"), STUBBORN);
    for is_left in [false, true] {
        room.go_by(Duration::from_secs(1));
        fs::write(there.0.join("log"), "").unwrap();
        room.go(&there);
        let process = process_in(&there);
        if is_left {
            room.click("agent-leave");
        }
        room.told();
        room.close_terminal();
        room.close_terminal();
        room.until_gone(process);
        match is_left {
            false => {
                room.until_back();
                assert_eq!(room.told(), "");
            }
            true => {
                wait_until(&room.workspace, "the news", room.cx, &|cx| {
                    !crate::tests::told(cx).is_empty()
                });
                let said = room.told();
                assert!(said.contains("The fake did not end"), "{said}");
            }
        }
    }
}

#[gpui::test]
fn nobody_waits_for_it_as_the_window_closes(cx: &mut TestAppContext) {
    nobody_waits("closes", false, cx);
}

#[gpui::test]
fn nor_as_it_closes_while_the_program_has_its_moment(cx: &mut TestAppContext) {
    nobody_waits("closes-later", true, cx);
}

/// The window closes, after the tab or not.
fn nobody_waits(name: &str, was_closed: bool, cx: &mut TestAppContext) {
    let (mut room, there) = open_said(name, &turn("one"), &[], cx);
    write_program(&there.0.join("own"), SLOW);
    room.go(&there);
    room.has_last(&there, "say last");
    let past = room.chat(|it| it.as_past().unwrap()).unwrap();
    let has = |cx: &App| crate::agent_chat::InTerminal::has(&agent("fake", &[]).key, &past, cx);
    if was_closed {
        room.close_terminal();
        assert!(room.is_leaving_there());
    }
    room.workspace.update(room.cx, |it, cx| it.end_agents(cx));
    // For the other windows the chat is not free yet, nor a moment later.
    std::thread::sleep(Duration::from_millis(200));
    room.cx.run_until_parked();
    let process = process_in(&there);
    assert!(is_there(process) && room.cx.update(|_, cx| has(cx)));
    fs::write(there.0.join("go"), "").unwrap();
    wait_until(&room.workspace, "it is free", room.cx, &|cx| {
        !cx.update(|_, cx| has(cx))
    });
    assert!(!is_there(process));
    let kept = fs::read_to_string(there.0.join("kept")).unwrap();
    assert!(kept.contains("say last"), "{kept}");
}

#[gpui::test]
fn without_the_trust_it_has_the_same_moment(cx: &mut TestAppContext) {
    let (mut room, there) = open_said("untrusted", &turn("one"), &[], cx);
    write_program(&there.0.join("own"), SLOW);
    room.go(&there);
    room.has_last(&there, "say last");
    room.untrust();
    room.until_chat("it is told", Chat::is_leaving_there);
    // Its terminal says why, and to close that is not a second time.
    assert_eq!(room.terminal(TerminalPanel::agents_at_work), Some(0));
    room.close_terminal();
    assert!(room.is_leaving_there() && is_there(process_in(&there)));
    fs::write(there.0.join("go"), "").unwrap();
    room.until_chat("why not", |it| matches!(it.away(), Some(Away::Failed(_))));
    assert!(room.problem().contains("any more, so The fake was stopped"));
    let kept = fs::read_to_string(there.0.join("kept")).unwrap();
    assert!(kept.contains("say last"), "{kept}");
}

#[gpui::test]
fn what_was_not_finished_there_is_said(cx: &mut TestAppContext) {
    let (mut room, there) = open_said("unfinished", &turn("one"), &[], cx);
    let mut after = |now: String| {
        fs::write(there.0.join("log"), "").unwrap();
        room.go(&there);
        room.keep(&there, &now);
        room.end_there("0");
        room.chat(Chat::came_back_in_words).unwrap().concat()
    };
    let asked = turn("two").lines().next().unwrap().to_owned() + "\n";
    let call = |status: &str| {
        let call = json!({"sessionUpdate": "tool_call", "toolCallId": "t", "title": "Build",
            "status": status});
        format!("update {call}\n")
    };
    let unfinished =
        "What was begun last in the terminal is not finished, or its end was not kept.";
    assert_eq!(after(turn("one") + &asked), unfinished);
    // It was so before.
    assert!(after(turn("one") + &asked).starts_with("Nothing was added"));
    let turns = turn("one") + &turn("two");
    assert_eq!(
        after(turns.clone() + &turn("three") + &call("in_progress")),
        unfinished
    );
    let done = turns + &turn("three") + &turn("four") + &call("completed");
    assert_eq!(after(done), "");
}
