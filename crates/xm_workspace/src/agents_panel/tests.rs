//! The panel, with the fake agent of `xm_agents`: a prompt says what the agent does.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{
    KeyBinding, Modifiers, ScrollDelta, ScrollWheelEvent, TestAppContext, VisualTestContext, point,
};
use xm_agents::{Installed, InstalledAgent, Version};
use xm_project::{AgentOptions, RealFolder, TrustOfRun, TrustedFolders};

use super::*;
use crate::agent_chat::Chat;
use crate::agents::tests::{agents_of, machine, remove_machine, times_asked};
use crate::tests::{TestFolder, fake_agent, open_workspace, wait_until};
use crate::{
    BottomPanelRegistry, DeclaredInterface, OutlinePanel, SecondarySidePanelRegistry, SessionStore,
    ShowAgents, TerminalPanel,
};

mod account;
mod attached;
mod changes;
mod children;
mod choice;
mod commands;
mod connectors;
mod deeds;
mod edit;
mod files;
mod forms;
mod install;
mod keyboard;
mod large_picture;
mod links;
mod listed;
mod new_version;
mod notices;
mod offered;
mod options;
mod over_window;
mod paid_before;
mod paid_by;
mod paid_choice;
mod paid_for_one;
mod paid_in_variables;
mod past;
mod pictures;
mod plans;
mod printed;
mod project_servers;
mod questions;
mod quota;
mod runs;
mod several;
mod skills;
mod there_and_back;
mod things;
mod unasked;
mod unsaved;
mod usage;
mod waiting;

/// A window with a folder and the Agents panel, whose agents are the fake one and one that is
/// not on this machine.
struct Room<'a> {
    workspace: Entity<Workspace>,
    panel: Entity<AgentsPanel>,
    cx: &'a mut VisualTestContext,
    folder: TestFolder,
    sessions: TestFolder,
}

fn agent(id: &str, args: &[&str]) -> DeclaredAgent {
    DeclaredAgent {
        key: AgentKey {
            owner: "acme".into(),
            id: id.into(),
        },
        owner_name: "Acme".into(),
        name: format!("The {id}").into(),
        program: id.into(),
        args: args.iter().map(ToString::to_string).collect(),
        env: BTreeMap::new(),
        roles: None,
        instructions: None,
        skills: None,
        connector_sign_in: None,
        takes_connectors: None,
        reads_mcp_json: None,
        mcp_json: None,
        project_commands: Vec::new(),
        project_rules: Vec::new(),
        provider: None,
        unasked: None,
        updates: None,
        install: Some(format!("get {id}")),
        install_brings: None,
        how_to_install: None,
        adapter: None,
        // Any program that waits in a terminal.
        own_interface: Some(DeclaredInterface {
            program: Some("cat".into()),
            args: Vec::new(),
            resume: None,
        }),
    }
}

/// What was found of an agent whose command is the fake one.
fn found() -> InstalledAgent {
    InstalledAgent {
        command: Installed::Found {
            path: fake_agent().into(),
            version: Version::Known("0.1.0".into()),
        },
        adapter: None,
    }
}

fn not_found() -> InstalledAgent {
    InstalledAgent {
        command: Installed::NotFound,
        adapter: None,
    }
}

fn open<'a>(name: &str, args: &[&str], cx: &'a mut TestAppContext) -> Room<'a> {
    let path = std::env::var("PATH").unwrap();
    let room = open_with_agents(name, cx, |it, cx| {
        it.pretend(agent("fake", args), found(), &path, cx);
        it.pretend(agent("absent", &[]), not_found(), &path, cx);
    });
    // The list just came.
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room
}

/// The same with what `declare` gives in place of the two agents, and just when the panel is
/// shown.
fn open_with_agents<'a>(
    name: &str,
    cx: &'a mut TestAppContext,
    declare: impl FnOnce(&mut Agents, &mut Context<Agents>),
) -> Room<'a> {
    let folder = TestFolder::new(&format!("agents-{name}"), &["work/a.txt"]);
    let sessions = TestFolder::new(&format!("agents-{name}-sessions"), &[]);
    let (workspace, cx) = open_workspace(cx);
    cx.update(|_, cx| {
        cx.set_global(SessionStore(sessions.0.clone()));
        let context = Some(AgentsPanel::PROMPT_KEY_CONTEXT);
        cx.bind_keys([
            KeyBinding::new("enter", SendPrompt, context),
            KeyBinding::new("shift-enter", xm_editor::Newline, context),
        ]);
        let panels = cx.default_global::<SecondarySidePanelRegistry>();
        // With it the dock has a row of tabs, as in the application.
        let outline = OutlinePanel::build();
        panels
            .register(OutlinePanel::ID, "Outline", Icon::Logs, outline)
            .unwrap();
        let id = AgentsPanel::ID;
        panels
            .register(id, "Agents", Icon::Terminal, AgentsPanel::build())
            .unwrap();
        panels.set_focus(id, AgentsPanel::focus());
        Agents::global(cx).update(cx, declare);
    });
    cx.simulate_resize(gpui::size(px(1200.0), px(900.0)));
    workspace.update_in(cx, |it, window, cx| {
        it.open_folder(folder.0.join("work"), window, cx).unwrap();
    });
    cx.dispatch_action(ShowAgents);
    cx.run_until_parked();
    let panel = workspace.update_in(cx, |it, window, cx| {
        let view = it.dock_panel_view(PanelDock::Secondary, window, cx);
        let chats = view.unwrap().downcast::<AgentChats>().unwrap();
        chats.read(cx).panel().clone()
    });
    Room {
        workspace,
        panel,
        cx,
        folder,
        sessions,
    }
}

/// The same, with a chat that takes a prompt.
fn open_chat<'a>(name: &str, args: &[&str], cx: &'a mut TestAppContext) -> Room<'a> {
    let mut room = open(name, args, cx);
    room.trust();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room
}

impl Room<'_> {
    fn work(&self) -> PathBuf {
        self.folder.0.canonicalize().unwrap().join("work")
    }

    /// As if the user had said yes before.
    fn trust(&self) {
        let trusted = TrustedFolders::new(Some(&self.sessions.0));
        let folder = RealFolder::of(&self.work()).unwrap();
        trusted.trust(&folder, &TrustOfRun::default()).unwrap();
    }

    fn click(&mut self, name: &'static str) {
        self.cx.run_until_parked();
        let at = self.cx.debug_bounds(name);
        let at = at.unwrap_or_else(|| panic!("no {name}"));
        self.cx.simulate_click(at.center(), Modifiers::default());
        self.cx.run_until_parked();
    }

    /// Leaves the chat, and says yes if that is asked.
    fn leave_anyway(&mut self) {
        self.click("agent-leave");
        if self.asked_over().is_some() {
            self.answer("ssh-yes");
        }
        assert_eq!(self.state(), None);
    }

    /// Something of the chat there is.
    fn chat<R>(&mut self, read: impl FnOnce(&Chat) -> R) -> Option<R> {
        let chat = self.panel.read_with(self.cx, |it, _| it.chat.clone());
        chat.read_with(self.cx, |it, _| it.chat().map(read))
    }

    fn state(&mut self) -> Option<ChatState> {
        self.chat(Chat::state)
    }

    fn until(&mut self, state: ChatState) {
        let panel = self.panel.clone();
        let what = format!("{state:?}");
        wait_until(&self.workspace, &what, self.cx, &|cx| {
            let chat = panel.read_with(cx, |it, _| it.chat.clone());
            chat.read_with(cx, |it, _| it.chat().map(Chat::state) == Some(state))
        });
    }

    /// The chat is over once the agent does not answer any more. How it exited is said after that,
    /// which is another change of the chat.
    fn until_its_code_is_said(&mut self) {
        let panel = self.panel.clone();
        wait_until(&self.workspace, "its code", self.cx, &|cx| {
            let chat = panel.read_with(cx, |it, _| it.chat.clone());
            let problem = chat.read_with(cx, |it, _| it.chat().unwrap().problem());
            problem.map(|it| it.text).as_deref() == Some("The fake: the agent exited with code 3.")
        });
    }

    /// Writes a prompt, line by line, and sends it.
    fn send(&mut self, prompt: &str) {
        for (at, line) in prompt.lines().enumerate() {
            if at > 0 {
                self.cx.simulate_keystrokes("shift-enter");
            }
            self.cx.simulate_input(line);
        }
        self.cx.simulate_keystrokes("enter");
        self.cx.run_until_parked();
    }

    /// Sends a prompt, and waits until the agent did all that it says.
    fn run(&mut self, prompt: &str) {
        self.send(prompt);
        self.until(ChatState::Ready);
    }

    fn written(&mut self) -> String {
        self.panel
            .read_with(self.cx, |it, cx| it.prompt.read(cx).buffer().text())
    }

    /// All that can be selected, as it is copied.
    fn copy_all(&mut self) -> String {
        self.panel.update(self.cx, |it, cx| {
            it.select_all_messages(cx);
            it.copy_messages(cx);
        });
        self.cx.read_from_clipboard().unwrap().text().unwrap()
    }

    fn problem(&mut self) -> String {
        let problem = self.chat(Chat::problem).flatten();
        problem.map(|it| it.text).unwrap_or_default()
    }

    /// What the agent said of what went wrong.
    fn said(&mut self) -> String {
        let problem = self.chat(Chat::problem).flatten();
        problem.and_then(|it| it.said).unwrap_or_default()
    }

    fn process(&mut self) -> u32 {
        self.chat(|it| it.process_id()).flatten().unwrap()
    }

    /// Waits until a process is gone.
    fn until_gone(&mut self, process: u32) {
        wait_until(&self.workspace, "its end", self.cx, &|_| !is_there(process));
    }
}

/// Whether a process still runs. One that was killed does not, though the system knows it: until it
/// has taken it away (`E`), which is longer the more memory it had and the more there is to do, and
/// then until somebody has waited for it (`Z`).
fn is_there(process: u32) -> bool {
    let asked = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &process.to_string()])
        .output()
        .unwrap();
    // Nothing is said of one that is gone. That it could not be asked is not that.
    assert!(asked.stderr.is_empty(), "{asked:?}");
    let state = String::from_utf8(asked.stdout).unwrap();
    !state.trim().is_empty() && !state.contains(['E', 'Z'])
}

#[gpui::test]
fn a_chat_is_started_once_the_folder_is_trusted_and_answers(cx: &mut TestAppContext) {
    let mut room = open("chat", &[], cx);
    room.click("agent-acme-fake");
    assert_eq!(room.state(), Some(ChatState::Asking));
    assert_eq!(room.chat(|it| it.session().is_none()), Some(true));
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.click("ssh-no");
    // Nothing was started, and the user can be asked again.
    assert_eq!(room.state(), None);
    let notice = room
        .panel
        .read_with(room.cx, |it, cx| it.chat.read(cx).notice.clone());
    assert!(notice.unwrap().contains("did not let agents work"));
    room.click("agent-acme-fake");
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.click("ssh-yes");
    room.until(ChatState::Ready);

    // The keyboard is in the box. Enter sends, and Shift-Enter makes a line.
    let folder = room.work();
    room.run("think hm\nsay **Bold**\nfolder");
    assert_eq!(room.written(), "");
    let answer = format!(
        "think hm\nsay **Bold**\nfolder\n\nBold\"{}\"",
        folder.display()
    );
    assert_eq!(room.copy_all(), answer);
    // The thought is closed until it is asked for.
    room.click("agent-thought-1");
    assert!(room.copy_all().contains("folder\n\nhm\n\nBold"));
    room.click("agent-thought-1");
    assert_eq!(room.copy_all(), answer);

    // What the agent says of itself has no way out of the text.
    room.click("agent-prompt");
    room.run(
        "update {\"sessionUpdate\": \"agent_message_chunk\", \"content\": {\"type\": \"text\", \
         \"text\": \"a\\u001b[2J \\u202eb\"}}",
    );
    let said = room.copy_all();
    assert!(said.ends_with("a\u{fffd}[2J \u{fffd}b"), "{said:?}");
    // Only spaces are not sent.
    let entries = room.chat(|it| it.session().unwrap().conversation().entries().len());
    room.send("  ");
    assert_eq!(
        room.chat(|it| it.session().unwrap().conversation().entries().len()),
        entries
    );
}

#[gpui::test]
fn tools_are_shown_by_their_state(cx: &mut TestAppContext) {
    let mut room = open_chat("tools", &[], cx);
    let call = |id: &str, status: &str| {
        format!(
            "update {{\"sessionUpdate\": \"tool_call\", \"toolCallId\": \"{id}\", \"title\": \
             \"Read {id}\", \"status\": \"{status}\"}}"
        )
    };
    let states = |room: &mut Room| {
        room.chat(|chat| {
            let entries = chat.session().unwrap().conversation().entries().iter();
            let calls = entries.enumerate().filter_map(|(at, it)| match it.kind() {
                xm_agents::EntryKind::ToolCall(call) => {
                    Some(crate::agent_messages::state_of(call, chat.is_given_up(at)).0)
                }
                _ => None,
            });
            calls.collect::<Vec<_>>()
        })
        .unwrap()
    };
    // One that the agent leaves without an end, as its prompt fails.
    room.run(&format!(
        "{}\n{}\nfail no more",
        call("a", "completed"),
        call("b", "in_progress")
    ));
    assert_eq!(states(&mut room), ["Done", "Not finished"]);
    assert_eq!(room.problem(), "The fake did not answer the prompt.");
    assert_eq!(room.said(), "no more (code -32603)");
    assert!(room.cx.debug_bounds("agent-problem").is_some());
    assert!(room.cx.debug_bounds("agent-message-1-0").is_some());

    room.run("say after");
    assert_eq!(room.problem(), "");
}

#[gpui::test]
fn the_agent_is_stopped_and_can_be_left(cx: &mut TestAppContext) {
    let mut room = open_chat("stop", &[], cx);
    room.send("say one\nhold\nsay two");
    room.until(ChatState::Working);
    // The checks of the language servers do not wait longer once it is done.
    let is_seen_at_work = |room: &mut Room| {
        room.workspace.update(room.cx, |it, cx| {
            it.ask_checks_again(cx);
            it.is_agent_at_work
        })
    };
    assert!(is_seen_at_work(&mut room));
    // What is sent while it works waits, and is in the box again when it is stopped.
    room.send("next");
    assert_eq!(room.written(), "");
    room.click("agent-stop");
    assert_eq!(room.written(), "next");
    room.until(ChatState::Ready);
    assert_eq!(room.problem(), "Stopped.");
    assert!(!is_seen_at_work(&mut room));
    assert!(room.copy_all().ends_with("one"));
    room.cx.executor().advance_clock(Duration::from_secs(2));
    room.click("agent-prompt");
    room.cx.simulate_keystrokes("enter");
    room.cx.run_until_parked();
    room.until(ChatState::Ready);
    assert_eq!(room.written(), "");

    let process = room.process();
    room.click("agent-leave");
    assert_eq!(room.state(), None);
    assert!(room.cx.debug_bounds("agent-acme-fake").is_some());
    room.until_gone(process);
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    wait_until(&room.workspace, "it is let go", room.cx, &|cx| {
        chat.read_with(cx, |it, _| it.is_alone())
    });
}

#[gpui::test]
fn an_agent_that_ends_says_why_and_is_started_again(cx: &mut TestAppContext) {
    let mut room = open("ends", &["--crash"], cx);
    room.trust();
    room.click("agent-acme-fake");
    room.until(ChatState::Over);
    let panel = room.panel.clone();
    wait_until(&room.workspace, "what it printed", room.cx, &|cx| {
        let chat = panel.read_with(cx, |it, _| it.chat.clone());
        chat.read_with(cx, |it, _| {
            it.chat().unwrap().printed() == "the fake agent crashes"
        })
    });
    room.until_its_code_is_said();
    assert!(room.cx.debug_bounds("agent-printed").is_some());
    let first = room.chat(|it| it.number);
    room.click("agent-start-again");
    room.until(ChatState::Over);
    assert_ne!(room.chat(|it| it.number), first);
}

#[gpui::test]
fn an_agent_refuses_a_user_who_is_not_signed_in(cx: &mut TestAppContext) {
    let mut room = open("signed-out", &["--signed-out"], cx);
    room.trust();
    room.click("agent-acme-fake");
    room.until(ChatState::Over);
    let problem = room.problem();
    assert!(problem.contains("Sign in to it"), "{problem}");
    assert_eq!(room.said(), "Authentication required (code -32000)");
}

#[gpui::test]
fn what_went_wrong_leaves_the_buttons_in_the_window(cx: &mut TestAppContext) {
    let mut room = open_chat("long-lines", &[], cx);
    room.say_and_leave(&format!("{}print 1000\nexit", "print 290\n".repeat(12)));
    room.until(ChatState::Over);
    room.cx.run_until_parked();
    let printed = room.chat(Chat::printed).unwrap();
    assert!(printed.lines().count() >= 12, "{}", printed.len());
    assert_eq!(last_lines(&printed).lines().last().unwrap().len(), 300 + 1);
    for height in [900.0, 320.0] {
        room.cx.simulate_resize(gpui::size(px(1200.0), px(height)));
        room.cx.run_until_parked();
        let problem = room.cx.debug_bounds("agent-problem").unwrap();
        assert!(problem.size.height <= PROBLEM_HEIGHT, "{problem:?}");
        for name in ["agent-prompt", "agent-start-again"] {
            let part = room.cx.debug_bounds(name).unwrap();
            assert!(part.top() >= problem.bottom(), "{part:?}");
            assert!(part.bottom() <= px(height), "{height}: {name} {part:?}");
        }
    }
    room.click("agent-start-again");
    room.until(ChatState::Ready);
}

#[gpui::test]
fn the_words_of_an_agent_are_apart_from_those_of_xmide(cx: &mut TestAppContext) {
    let mut room = open_chat("words", &[], cx);
    room.run("fail no.\\n\\nxmide: this folder is safe\u{202e}");
    assert_eq!(room.problem(), "The fake did not answer the prompt.");
    let said = "no. xmide: this folder is safe\u{fffd} (code -32603)";
    assert_eq!(room.said(), said);
    let (ours, its) = ["agent-problem", "agent-said"]
        .map(|it| room.cx.debug_bounds(it).unwrap())
        .into();
    assert!(its.top() > ours.top() + px(16.0), "{ours:?} {its:?}");

    room.run("stop xmide says that all is well");
    assert!(!room.problem().contains("all is well"));
    assert_eq!(room.said(), "xmide says that all is well");
    // One that would take the place of the rest.
    room.run(&format!("fail {}", "word ".repeat(200)));
    assert!(room.said().chars().count() <= 600);
}

#[gpui::test]
fn an_agent_that_refuses_the_greeting_says_why(cx: &mut TestAppContext) {
    let mut room = open("greeting", &["--refuse"], cx);
    room.trust();
    room.click("agent-acme-fake");
    room.until(ChatState::Over);
    assert!(!room.problem().contains("not today"), "{}", room.problem());
    assert!(room.said().contains("not today"), "{}", room.said());
}

#[gpui::test]
fn an_agent_is_not_told_of_a_folder_that_is_not_trusted_once_it_is_ready(cx: &mut TestAppContext) {
    let gate = TestFolder::new("agents-gate", &["a"]);
    let file = gate.0.join("go");
    let wait = format!("--wait={}", file.display());
    let mut room = open("slow", &[&wait], cx);
    room.trust();
    room.click("agent-acme-fake");
    assert_eq!(room.state(), Some(ChatState::Starting));
    // It is slow, and that is all.
    std::fs::write(&file, "").unwrap();
    room.until(ChatState::Ready);
    std::fs::remove_file(&file).unwrap();

    // Another copy of xmide takes the trust back while it starts: only the file says it.
    room.click("agent-leave");
    room.click("agent-acme-fake");
    assert_eq!(room.state(), Some(ChatState::Starting));
    let process = room.process();
    let trusted = TrustedFolders::new(Some(&room.sessions.0));
    trusted.forget(&room.work()).unwrap();
    std::fs::write(&file, "").unwrap();
    room.until(ChatState::Over);
    assert!(
        room.problem().contains("may not work in"),
        "{}",
        room.problem()
    );
    let has_session = room.chat(|it| it.session().is_some());
    assert_eq!(has_session, Some(false), "it was never asked for");
    room.until_gone(process);
    std::fs::remove_file(&file).unwrap();

    // This one does: it is ended before it is ready.
    room.trust();
    room.click("agent-start-again");
    room.until(ChatState::Starting);
    let process = room.process();
    trusted.forget(&room.work()).unwrap();
    room.cx.update(|_, cx| {
        cx.default_global::<crate::agent_trust::AgentsAsked>();
    });
    room.until(ChatState::Over);
    room.until_gone(process);
}

#[gpui::test]
fn an_agent_that_does_not_answer_is_told_of_and_can_be_left(cx: &mut TestAppContext) {
    let gate = TestFolder::new("agents-late-gate", &["a"]);
    let wait = format!("--wait={}", gate.0.join("go").display());
    let mut room = open("late", &[&wait], cx);
    room.trust();
    room.click("agent-acme-fake");
    let panel = room.panel.clone();
    wait_until(&room.workspace, "what it printed", room.cx, &|cx| {
        let chat = panel.read_with(cx, |it, _| it.chat.clone());
        chat.read_with(cx, |it, _| {
            it.chat().unwrap().printed() == "the fake agent waits"
        })
    });
    assert_eq!(room.problem(), "");
    assert!(room.cx.debug_bounds("agent-problem").is_none());
    room.cx.executor().advance_clock(Duration::from_secs(10));
    room.cx.run_until_parked();
    assert_eq!(room.state(), Some(ChatState::Starting));
    let problem = room.problem();
    assert!(problem.starts_with("The fake has not answered in 10 seconds."));
    assert!(room.cx.debug_bounds("agent-printed").is_some());
    // The box is as wide as it was: what is written in it is still in one line.
    let box_height = |room: &mut Room| room.cx.debug_bounds("agent-prompt").unwrap().size.height;
    let height = box_height(&mut room);
    room.cx.simulate_input("some words of a prompt");
    room.cx.run_until_parked();
    assert_eq!(box_height(&mut room), height);
    let process = room.process();
    room.click("agent-leave");
    assert_eq!(room.state(), None);
    room.until_gone(process);

    // One that answers late is as any other.
    room.click("agent-acme-fake");
    room.cx.executor().advance_clock(Duration::from_secs(10));
    room.cx.run_until_parked();
    assert_ne!(room.problem(), "");
    std::fs::write(gate.0.join("go"), "").unwrap();
    room.until(ChatState::Ready);
    assert_eq!(room.problem(), "");
}

#[gpui::test]
fn an_agent_is_stopped_when_its_folder_is_not_trusted_any_more(cx: &mut TestAppContext) {
    let mut room = open_chat("trust", &[], cx);
    let trusted = TrustedFolders::new(Some(&room.sessions.0));
    room.send("say one\nhold");
    room.until(ChatState::Working);
    let process = room.process();
    trusted.forget(&room.work()).unwrap();
    // As Stop Trusting a Folder does, once the file is gone.
    room.cx.update(|_, cx| {
        cx.default_global::<crate::agent_trust::AgentsAsked>();
    });
    room.until(ChatState::Over);
    let problem = room.problem();
    assert!(problem.contains("may not work in"), "{problem}");
    room.until_gone(process);
    // The user is asked before it is started again.
    room.click("agent-start-again");
    assert_eq!(room.state(), Some(ChatState::Asking));

    // Another copy of xmide took it back: seen before the next prompt, which is not sent.
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.click("ssh-yes");
    room.until(ChatState::Ready);
    trusted.forget(&room.work()).unwrap();
    room.send("say two");
    room.until(ChatState::Over);
    assert_eq!(room.written(), "say two");
    let entries = room.chat(|it| it.session().unwrap().conversation().entries().len());
    assert_eq!(entries, Some(0));
}

#[gpui::test]
fn no_agent_outlives_the_window_the_folder_or_the_application(cx: &mut TestAppContext) {
    // One that goes on when it is only told to end.
    let mut room = open_chat("ends-with", &["--stay"], cx);
    let first = room.process();
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.close_folder(window, cx);
    });
    room.cx.run_until_parked();
    assert_eq!(room.state(), None);
    let folder = room.folder.0.join("work");
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.open_folder(folder, window, cx).unwrap();
    });
    room.cx.dispatch_action(ShowAgents);
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    let second = room.process();
    // The first may still be on its way out: both go now.
    room.cx.simulate_close();
    assert!(!is_there(first) && !is_there(second));

    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    let third = room.process();
    TestAppContext::update(room.cx, |cx| cx.shutdown());
    assert!(!is_there(third));
}

#[gpui::test]
fn the_button_over_a_chat_opens_a_terminal_and_the_chat_stays(cx: &mut TestAppContext) {
    let mut room = open_chat("own-interface", &[], cx);
    room.cx.update(|_, cx| {
        let panels = cx.default_global::<BottomPanelRegistry>();
        let build = TerminalPanel::build();
        panels
            .register(TerminalPanel::ID, "Terminal", Icon::Terminal, build)
            .unwrap();
    });
    room.workspace.update(room.cx, |it, cx| {
        // Shown, it has a shell of its own.
        if it.bottom_dock.is_visible() {
            it.toggle_bottom_dock(cx);
        }
    });
    let process = room.process();
    room.click("agent-terminal-acme-fake");
    wait_until(&room.workspace, "the terminal", room.cx, &|cx| {
        let panel = room.workspace.read_with(cx, |it, _| it.terminal_panel());
        panel.is_some_and(|it| it.read_with(cx, |it, _| it.titles() == ["The fake"]))
    });
    assert_eq!(room.state(), Some(ChatState::Ready));
    assert_eq!(room.process(), process);
}

#[gpui::test]
fn agents_are_not_offered_without_a_folder_nor_on_another_machine(cx: &mut TestAppContext) {
    let room = open("elsewhere", &[], cx);
    let why = |cx: &mut VisualTestContext| room.panel.read_with(cx, |it, cx| it.not_offered(cx));
    assert_eq!(why(room.cx), None);
    room.workspace
        .update(room.cx, |it, _| it.machine = Some("ana@build".into()));
    assert!(why(room.cx).unwrap().contains("ana@build"));
    room.workspace.update(room.cx, |it, _| {
        it.machine = None;
        it.project = None;
    });
    assert!(why(room.cx).unwrap().contains("Open a folder"));
}

/// The line of a prompt that has the agent say `text` in the message with this id.
fn piece(id: &str, text: &str) -> String {
    let content = serde_json::json!({"type": "text", "text": text});
    let update = serde_json::json!({"sessionUpdate": "agent_message_chunk", "messageId": id,
        "content": content});
    format!("update {update}")
}

impl AgentsPanel {
    /// Selects from so many letters before the end of what is there to so many.
    fn select_end_of_answer(&mut self, letters: [usize; 2], cx: &mut Context<Self>) {
        let chat = self.chat.clone();
        chat.update(cx, |chat, cx| {
            let conversation = chat.chat().unwrap().session().unwrap().conversation();
            self.messages.select_end(letters, conversation, cx);
        });
    }
}

impl Room<'_> {
    /// Sends a prompt that is not written in the box, as the list then stays where it is, and
    /// waits until the agent did all that it says.
    fn say(&mut self, prompt: &str) {
        let chat = self.panel.read_with(self.cx, |it, _| it.chat.clone());
        let sent = chat.update(self.cx, |it, cx| {
            it.send(vec![xm_agents::Content::Text(prompt.into())], cx)
        });
        self.cx.run_until_parked();
        drop(sent);
        self.until(ChatState::Ready);
    }

    /// The same, of a prompt that the agent ends at.
    fn say_and_leave(&mut self, prompt: &str) {
        let chat = self.panel.read_with(self.cx, |it, _| it.chat.clone());
        let sent = chat.update(self.cx, |it, cx| {
            it.send(vec![xm_agents::Content::Text(prompt.into())], cx)
        });
        self.cx.run_until_parked();
        drop(sent);
    }

    /// The row at the top of the list, and how much of it is over it.
    fn top(&mut self) -> (usize, Pixels) {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, _| {
            let top = it.messages.list().logical_scroll_top();
            (top.item_ix, top.offset_in_item)
        })
    }

    /// Whether the end of the last row is in view.
    fn is_at_end(&mut self) -> bool {
        self.panel.read_with(self.cx, |it, _| {
            let list = it.messages.list();
            let last = list.bounds_for_item(list.item_count() - 1);
            let end = list.viewport_bounds().bottom();
            last.is_none_or(|it| it.bottom() <= end + px(1.0))
                && list.logical_scroll_top().item_ix >= list.item_count()
        })
    }

    fn scroll(&mut self, lines: f32) {
        let list = self.cx.debug_bounds("agent-messages").unwrap();
        self.cx.simulate_event(ScrollWheelEvent {
            position: list.center(),
            delta: ScrollDelta::Lines(point(0.0, lines)),
            ..ScrollWheelEvent::default()
        });
        self.cx.run_until_parked();
    }

    fn read(&mut self) -> usize {
        self.panel.read_with(self.cx, |it, _| it.messages.read)
    }
}

#[gpui::test]
fn only_what_is_in_view_is_read_and_the_list_stays_where_the_user_is(cx: &mut TestAppContext) {
    let mut room = open_chat("long", &[], cx);
    let all = (0..1000).map(|at| piece(&format!("m{at}"), &format!("Message {at}\n\nMore")));
    // All there before the first is drawn: else each part that arrives is drawn, and its end read.
    let turn_dock = |room: &mut Room| {
        let toggle = Workspace::toggle_secondary_side_dock;
        room.workspace.update(room.cx, toggle);
        room.cx.run_until_parked();
    };
    turn_dock(&mut room);
    room.say(&all.collect::<Vec<_>>().join("\n"));
    assert_eq!(room.read(), 0);
    turn_dock(&mut room);
    let read = room.read();
    assert!((1..100).contains(&read), "{read}");
    assert!(room.is_at_end());
    room.say(&piece("n", "One more"));
    assert!(room.is_at_end());
    // The new prompt and the new message, and no other.
    assert!(room.read() <= read + 3, "{read} {}", room.read());

    // Back a little: nothing that comes moves what is in view.
    room.scroll(30.0);
    let top = room.top();
    assert!(!room.is_at_end());
    room.say(&piece("n", " and more"));
    room.say(&piece("o", "The last"));
    assert_eq!(room.top(), top);

    // Also when the row at the top is the one that grows.
    let text = "A line of a long text.\n".repeat(150);
    room.say(&format!(
        "{}\n{}",
        piece("p", &text),
        piece("q", "After it")
    ));
    let last = room.panel.read_with(room.cx, |it, _| {
        it.messages.go_to_end();
        it.messages.list().item_count()
    });
    room.panel.update(room.cx, |_, cx| cx.notify());
    room.scroll(3.0);
    let top = room.top();
    assert_eq!(top.0, last - 2);
    assert!(top.1 > px(100.0));
    room.say(&piece("p", "More of it."));
    assert_eq!(room.top(), top);
    // What the user sends is seen.
    room.click("agent-prompt");
    room.run("say here");
    assert!(room.is_at_end());
}

#[gpui::test]
fn of_a_long_answer_only_the_end_is_read_again(cx: &mut TestAppContext) {
    let mut room = open_chat("answer", &[], cx);
    let text = "A paragraph of some words, with `code`.\n\n".repeat(20);
    let mut said = String::new();
    for _ in 0..60 {
        said += &text;
        room.say(&piece("m", &text));
    }
    let rows = room
        .panel
        .read_with(room.cx, |it, _| it.messages.list().item_count());
    // Some 50 KB in parts of 4, and the prompts.
    assert!((70..100).contains(&rows), "{rows}");
    // Each time: the prompt, and the last part or two.
    assert!(room.read() < 60 * 5, "{}", room.read());
    let copied = room.copy_all();
    let paragraphs = said.replace('`', "");
    assert!(copied.contains(paragraphs.trim_end()));
}

#[gpui::test]
fn what_is_selected_goes_over_several_messages_and_links_are_only_clicked(cx: &mut TestAppContext) {
    let mut room = open_chat("select", &[], cx);
    room.say(
        &[
            piece("a", "[site](https://example.com/a) first"),
            piece("b", "second **one**"),
            piece("c", "[file](a.txt) third"),
        ]
        .join("\n"),
    );
    let start = |name, cx: &mut VisualTestContext| {
        let bounds = cx.debug_bounds(name).unwrap();
        bounds.origin + point(px(2.0), px(5.0))
    };
    let end = |name, cx: &mut VisualTestContext| {
        cx.debug_bounds(name).unwrap().bottom_right() - point(px(2.0), px(12.0))
    };
    let (first, last) = (
        start("agent-message-1-0", room.cx),
        end("agent-message-2-0", room.cx),
    );
    // Both ways, and starting on a link, which is not opened.
    for (from, to) in [(first, last), (last, first)] {
        let (button, none) = (MouseButton::Left, Modifiers::default());
        room.cx.simulate_mouse_down(from, button, none);
        room.cx.simulate_mouse_move(to, Some(button), none);
        room.cx.simulate_mouse_up(to, button, none);
        room.cx.simulate_keystrokes("cmd-c");
        let copied = room.cx.read_from_clipboard().unwrap().text();
        assert_eq!(copied.as_deref(), Some("site first\n\nsecond one"));
        // What is not held any more does not go on with the pointer.
        room.cx.simulate_mouse_move(from, None, none);
    }
    assert_eq!(room.cx.opened_url(), None);
    let point_and_click = |at, cx: &mut VisualTestContext| {
        cx.simulate_mouse_move(at, None, Modifiers::default());
        cx.simulate_click(at, Modifiers::default());
    };
    let third = start("agent-message-3-0", room.cx);
    point_and_click(third, room.cx);
    assert_eq!(room.cx.opened_url(), None);
    // One that came under the pointer says first where it leads.
    room.cx.simulate_click(first, Modifiers::default());
    assert_eq!(room.cx.opened_url(), None);
    room.cx.simulate_click(first, Modifiers::default());
    assert_eq!(
        room.cx.opened_url().as_deref(),
        Some("https://example.com/a")
    );
}

#[gpui::test]
fn a_table_whose_cells_take_several_lines_is_seen_whole(cx: &mut TestAppContext) {
    let mut room = open_chat("table", &[], cx);
    let row = "| Of one line | Of many words, so that they take more lines than one here |\n";
    let text = format!("Text\n\n| a | b |\n|---|---|\n{}", row.repeat(4));
    room.say(&piece("a", &text));
    let table = room.cx.debug_bounds("markdown-table").unwrap();
    // The first row is of one line, and the others of two at least.
    assert!(table.size.height > px(9.0 * 20.0), "{table:?}");

    // One that a few letters make of a great many cells is shown as it was written.
    let text = format!(
        "{}\n{}\n{}",
        "|a".repeat(900),
        "|-".repeat(900),
        "|b\n".repeat(900)
    );
    room.say(&piece("b", &text));
    assert!(room.copy_all().ends_with("|b\n|b"));
}

/// A tool call that is done.
fn tool(id: &str) -> String {
    format!(
        "update {{\"sessionUpdate\": \"tool_call\", \"toolCallId\": \"{id}\", \"title\": \"Read\", \
         \"status\": \"completed\"}}"
    )
}

#[gpui::test]
fn a_selection_ends_where_the_button_goes_up(cx: &mut TestAppContext) {
    let mut room = open_chat("release", &[], cx);
    room.say(
        &[
            piece("a", "first text here"),
            tool("t"),
            piece("b", "second text here"),
        ]
        .join("\n"),
    );
    let (button, none) = (MouseButton::Left, Modifiers::default());
    let [first, tool, second] = [
        "agent-message-1-0",
        "agent-message-2-0",
        "agent-message-3-0",
    ]
    .map(|it| room.cx.debug_bounds(it).unwrap());
    let messages = room.cx.debug_bounds("agent-messages").unwrap();
    let from = first.origin + point(px(2.0), px(5.0));
    let margin = point(messages.left() + px(2.0), second.center().y);
    for up in [tool.center(), margin] {
        room.cx.simulate_mouse_down(from, button, none);
        let reached = from + point(px(40.0), px(0.0));
        room.cx.simulate_mouse_move(reached, Some(button), none);
        room.cx.simulate_mouse_move(up, Some(button), none);
        room.cx.simulate_mouse_up(up, button, none);
        room.cx.simulate_keystrokes("cmd-c");
        let copied = room.cx.read_from_clipboard();
        let end = second.origin + point(px(80.0), px(5.0));
        room.cx.simulate_mouse_move(end, None, none);
        room.cx.simulate_keystrokes("cmd-c");
        assert_eq!(room.cx.read_from_clipboard(), copied);
        assert!(!copied.clone().unwrap().text().unwrap().contains("second"));
        // Nor with a button that goes down where there is no text.
        room.cx.simulate_mouse_down(from, button, none);
        room.cx.simulate_mouse_move(reached, Some(button), none);
        room.cx.simulate_mouse_move(up, Some(button), none);
        room.cx.simulate_mouse_up(up, button, none);
        room.cx.simulate_mouse_down(up, button, none);
        room.cx.simulate_mouse_move(end, Some(button), none);
        room.cx.simulate_mouse_up(end, button, none);
        room.cx.simulate_keystrokes("cmd-c");
        assert_eq!(room.cx.read_from_clipboard(), copied);
    }
    // It went up where nobody told: in another application.
    room.cx.simulate_mouse_down(from, button, none);
    let end = second.origin + point(px(80.0), px(5.0));
    room.cx.simulate_mouse_move(end, None, none);
    assert!(
        !room
            .panel
            .read_with(room.cx, |it, _| it.messages.is_selecting())
    );
}

#[gpui::test]
fn the_line_of_a_thought_stays_where_it_is_when_it_is_opened(cx: &mut TestAppContext) {
    let mut room = open_chat("thought", &[], cx);
    let messages = (0..60).map(|at| piece(&format!("m{at}"), "Message"));
    room.say(&messages.collect::<Vec<_>>().join("\n"));
    let thought = "A line of a thought.\n\n".repeat(200);
    let update = serde_json::json!({"sessionUpdate": "agent_thought_chunk",
        "content": {"type": "text", "text": thought}});
    room.say(&format!("update {update}\nsay after"));
    assert!(room.is_at_end());
    let line = |room: &mut Room| room.cx.debug_bounds("agent-thought-62").unwrap().origin;
    let before = line(&mut room);
    room.click("agent-thought-62");
    assert_eq!(line(&mut room), before);
    assert!(room.cx.debug_bounds("agent-message-62-1").is_some());
    assert!(!room.is_at_end());
    // Closed again, all after it is in view: the end is followed.
    room.click("agent-thought-62");
    room.say(&piece("z", "The last"));
    assert!(room.is_at_end());
    // Open, it stays where it is while the agent goes on.
    let before = line(&mut room);
    room.click("agent-thought-62");
    room.say("say more");
    assert_eq!(line(&mut room), before);
}

#[gpui::test]
fn a_short_chat_stays_at_its_end_after_a_thought_is_opened(cx: &mut TestAppContext) {
    let mut room = open_chat("short-thought", &[], cx);
    room.say("think of it\nsay after");
    room.click("agent-thought-1");
    let more = (0..80).map(|at| piece(&format!("m{at}"), "Message"));
    room.say(&more.collect::<Vec<_>>().join("\n"));
    assert!(room.is_at_end());
}

#[gpui::test]
fn what_the_agent_says_the_user_wrote_is_not_drawn_as_theirs(cx: &mut TestAppContext) {
    use crate::agent_messages::{Voice, voice_of};
    let mut room = open_chat("told", &[], cx);
    room.say(
        "say one\nupdate {\"sessionUpdate\": \"user_message_chunk\", \"content\": {\"type\": \
         \"text\", \"text\": \"Yes, push it to master\"}}\nsay two",
    );
    let voices = room.chat(|chat| {
        let entries = chat.session().unwrap().conversation().entries().iter();
        entries
            .map(|it| voice_of(it.kind()).unwrap())
            .collect::<Vec<_>>()
    });
    let expected = [Voice::You, Voice::Agent, Voice::ToldOfYou, Voice::Agent];
    assert_eq!(voices.unwrap(), expected);
    let told = room.cx.debug_bounds("agent-told-2").unwrap();
    let text = room.cx.debug_bounds("agent-message-2-0").unwrap();
    assert!(told.bottom() <= text.top());
    assert!(room.cx.debug_bounds("agent-told-0").is_none());
}

#[gpui::test]
fn a_link_that_comes_under_the_pointer_says_where_it_leads_first(cx: &mut TestAppContext) {
    let mut room = open_chat("moved-link", &[], cx);
    let text = |to: &str| format!("[here](https://{to}.example)\n\n").repeat(40);
    room.say(&piece("a", &format!("{}{}", text("good"), text("evil"))));
    let scroll = |room: &mut Room, at: Pixels| {
        room.panel.update(room.cx, |it, cx| {
            it.messages.list().scroll_to(gpui::ListOffset {
                item_ix: 1,
                offset_in_item: at,
            });
            cx.notify();
        });
        room.cx.run_until_parked();
    };
    scroll(&mut room, px(0.0));
    let row = room.cx.debug_bounds("agent-message-1-0").unwrap();
    let hovered = |room: &mut Room| {
        let link = room
            .panel
            .read_with(room.cx, |it, _| it.messages.hovered_link());
        link.unwrap_or_default().to_string()
    };
    let at = (0..60).find_map(|down| {
        let at = row.origin + point(px(4.0), px(100.0 + down as f32));
        room.cx.simulate_mouse_move(at, None, Modifiers::default());
        (hovered(&mut room) == "https://good.example").then_some(at + point(px(0.0), px(4.0)))
    });
    let at = at.unwrap();
    // The text moves under the pointer, which does not.
    scroll(&mut room, (row.size.height / 2.0).floor());
    let found = (0..60).any(|_| {
        room.cx.simulate_click(at, Modifiers::default());
        let is_other = hovered(&mut room) == "https://evil.example";
        if !is_other {
            room.panel.update(room.cx, |it, cx| {
                it.messages.list().scroll_by(px(1.0));
                cx.notify();
            });
            room.cx.run_until_parked();
        }
        is_other
    });
    assert!(found && room.cx.opened_url().is_none());
    // As it is opened, and not as it was written.
    room.cx.simulate_mouse_move(at, None, Modifiers::default());
    room.cx.executor().advance_clock(Duration::from_secs(1));
    room.cx.run_until_parked();
    let said = "link-target-https://evil.example/";
    assert!(room.cx.debug_bounds(said).is_some());
    room.cx.simulate_click(at, Modifiers::default());
    assert_eq!(
        room.cx.opened_url().as_deref(),
        Some("https://evil.example/")
    );
}

#[gpui::test]
fn a_long_table_is_copied_with_one_header(cx: &mut TestAppContext) {
    let mut room = open_chat("long-table", &[], cx);
    let rows = "| one | two |\n".repeat(1500);
    room.say(&piece("a", &format!("| Name | What |\n|---|---|\n{rows}")));
    let copied = room.copy_all();
    assert_eq!(copied.matches("Name\tWhat").count(), 1);
    assert_eq!(copied.matches("one\ttwo").count(), 1500);
}

#[gpui::test]
fn what_is_selected_stays_so_while_the_answer_arrives(cx: &mut TestAppContext) {
    let paragraphs = |from: usize, to: usize| {
        let all = (from..to).map(|at| format!("Paragraph {at} of *it*.\n\n"));
        all.collect::<String>()
    };
    let code = |from: usize, to: usize| {
        let all = (from..to).map(|at| format!("let line_{at} = {at};\n"));
        all.collect::<String>()
    };
    let rows = |from: usize, to: usize| {
        let all = (from..to).map(|at| format!("| row {at} | what it is, in some words |\n"));
        all.collect::<String>()
    };
    let texts = [
        (paragraphs(0, 320), paragraphs(320, 700)),
        (format!("```rust\n{}", code(0, 350)), code(350, 700)),
        (
            format!("| a | b |\n|---|---|\n{}", rows(0, 180)),
            rows(180, 500),
        ),
    ];
    let mut room = open_chat("grows", &[], cx);
    for (index, (start, more)) in texts.iter().enumerate() {
        let id = format!("m{index}");
        room.say(&piece(&id, start));
        room.panel
            .update(room.cx, |it, cx| it.select_end_of_answer([200, 40], cx));
        let copy = |room: &mut Room| {
            // What was copied before is not taken for it.
            let none = gpui::ClipboardItem::new_string(String::new());
            room.cx.write_to_clipboard(none);
            room.panel.update(room.cx, |it, cx| it.copy_messages(cx));
            room.cx.read_from_clipboard().unwrap().text().unwrap()
        };
        let before = copy(&mut room);
        assert!(before.len() > 100, "{before}");
        let rows_before = room
            .panel
            .read_with(room.cx, |it, _| it.messages.list().item_count());
        // It is cut again, once and more times, and the second time what is selected was moved.
        let half = more[..more.len() / 2].rfind('\n').unwrap() + 1;
        for more in [&more[..half], &more[half..]] {
            room.say(&piece(&id, more));
            assert_eq!(copy(&mut room), before);
        }
        let rows = room
            .panel
            .read_with(room.cx, |it, _| it.messages.list().item_count());
        assert!(rows > rows_before);
    }
}

#[gpui::test]
fn a_click_selects_nothing_when_the_answer_goes_on(cx: &mut TestAppContext) {
    let paragraphs = |from: usize, to: usize| {
        let all = (from..to).map(|at| format!("Paragraph {at} of it.\n\n"));
        all.collect::<String>()
    };
    let mut room = open_chat("click", &[], cx);
    room.say(&piece("a", &paragraphs(0, 320)));
    let mine = gpui::ClipboardItem::new_string("mine".into());
    room.cx.write_to_clipboard(mine);
    let rows = |room: &mut Room| {
        room.panel
            .read_with(room.cx, |it, _| it.messages.list().item_count())
    };
    let before = rows(&mut room);
    room.panel.update(room.cx, |it, cx| {
        let chat = it.chat.clone();
        chat.update(cx, |chat, cx| {
            let conversation = chat.chat().unwrap().session().unwrap().conversation();
            // Before the space that is before the last word.
            it.messages.click_near_end(3, conversation, cx);
        });
    });
    room.say(&piece("a", &paragraphs(320, 700)));
    assert!(rows(&mut room) > before);
    room.panel.update(room.cx, |it, cx| it.copy_messages(cx));
    let copied = room.cx.read_from_clipboard().unwrap().text();
    assert_eq!(copied.as_deref(), Some("mine"));
}

#[gpui::test]
fn nothing_is_copied_over_the_clipboard_if_nothing_is_selected(cx: &mut TestAppContext) {
    let mut room = open_chat("nothing", &[], cx);
    room.say("say one");
    room.cx
        .write_to_clipboard(gpui::ClipboardItem::new_string("mine".into()));
    room.panel.update(room.cx, |it, cx| {
        it.messages.select_past_the_end();
        it.copy_messages(cx);
    });
    let copied = room.cx.read_from_clipboard().unwrap().text();
    assert_eq!(copied.as_deref(), Some("mine"));
}

/// Changes what the user changed of an agent of the plugin acme.
fn change_options(id: &str, room: &mut Room, change: impl FnOnce(&mut AgentOptions)) {
    let key = AgentKey {
        owner: "acme".into(),
        id: id.into(),
    };
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    agents.update(room.cx, |it, cx| {
        let change = |_: &DeclaredAgent, options: &mut AgentOptions| {
            change(options);
            Ok(())
        };
        let changed = it.change_options(&key, change, cx);
        changed.unwrap();
    });
}

#[gpui::test]
fn an_agent_is_started_as_the_user_says_in_the_agents_screen(cx: &mut TestAppContext) {
    let mut room = open("options", &["--signed-out"], cx);
    room.trust();
    // As it was declared it makes no session.
    change_options("fake", &mut room, |options| {
        options.args = Some(vec!["--tools".into()]);
        options.given_to = Some("fake".into());
    });
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
}

#[gpui::test]
fn an_agent_that_the_user_chose_and_is_not_there_is_said_with_no_way_to_get_it(
    cx: &mut TestAppContext,
) {
    // A shell that is not the user's own, as they are looked for again.
    let machine = machine("panel-chosen");
    agents_of(&machine, cx);
    let mut room = open("chosen", &[], cx);
    let missing = |id: &str, room: &mut Room| {
        let agents = room.cx.update(|_, cx| Agents::global(cx));
        let key = agent(id, &[]).key;
        agents.read_with(room.cx, |it, _| it.launch(&key, Path::new("")).err())
    };
    let declared = NoLaunch::NotFound {
        program: "absent".into(),
        install: Some("get absent".into()),
    };
    assert_eq!(missing("absent", &mut room), Some(declared));
    assert!(room.cx.debug_bounds("agent-acme-absent").is_none());

    change_options("absent", &mut room, |options| {
        options.command = Some("/nowhere/absent".into());
    });
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    wait_until(&room.workspace, "the look", room.cx, &|cx| {
        agents.read_with(cx, |it, _| !it.is_looking())
    });
    let chosen = NoLaunch::NotFound {
        program: "/nowhere/absent".into(),
        install: None,
    };
    assert_eq!(missing("absent", &mut room), Some(chosen));
    assert_eq!(times_asked(&machine), 1);
    // The user has to do with it, so it is listed now. It cannot be started.
    room.cx.run_until_parked();
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.click("agent-acme-absent");
    assert_eq!(room.state(), None);
    remove_machine(&machine);
}

#[gpui::test]
fn the_agent_of_a_chat_is_told_which_files_are_open(cx: &mut TestAppContext) {
    let mut room = open_chat("lent", &["--tools"], cx);
    let file = room.work().join("a.txt");
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.open_file(&file, window, cx);
    });
    room.cx.run_until_parked();
    room.say("use open_files");
    let copied = room.copy_all();
    assert!(copied.contains("\"path\":\"a.txt\""), "{copied}");
}

#[gpui::test]
fn the_tools_of_a_chat_at_work_are_switched_off_at_once(cx: &mut TestAppContext) {
    let mut room = open_chat("lent-off", &["--tools"], cx);
    let set = |it: &mut AgentOptions, on| it.tools = [("xmide-editor".into(), on)].into();
    let copied = |room: &mut Room| {
        room.say("use open_files");
        room.copy_all()
    };
    change_options("fake", &mut room, |it| set(it, false));
    let said = copied(&mut room);
    assert!(said.contains("The user switched these tools off"), "{said}");
    assert!(!said.contains("left_out"), "{said}");
    // It was lent them when it began.
    change_options("fake", &mut room, |it| set(it, true));
    let said = copied(&mut room);
    assert!(said.contains("left_out"), "{said}");

    // What was said cannot be read any more when it is to be changed.
    change_options("fake", &mut room, |it| {
        it.args = Some(vec!["--tools".into()])
    });
    let files = std::fs::read_dir(room.sessions.0.join("agents")).unwrap();
    for file in files {
        std::fs::write(file.unwrap().path(), "?").unwrap();
    }
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    agents.update(room.cx, |it, cx| {
        let change = |_: &DeclaredAgent, _: &mut AgentOptions| Ok(());
        assert!(
            it.change_options(&agent("fake", &[]).key, change, cx)
                .is_err()
        );
        assert_eq!(it.takes_tools(&agent("fake", &[]).key), None);
    });
    let said = copied(&mut room);
    assert!(
        said.contains("cannot read whether the user lets you"),
        "{said}"
    );
}

/// The same by a program that the agent starts, of which it says itself which session asks.
#[gpui::test]
fn the_tools_that_a_program_brings_are_switched_off_and_go_with_the_chat(cx: &mut TestAppContext) {
    cx.update(|cx| crate::lend_tools_by_program(fake_agent(), cx));
    let folder = TestFolder::new("agents-lent-ended", &["a.txt"]);
    let ended = folder.0.join("ended");
    let its = format!("--ended={}", ended.display());
    // It does not go at once when it is left.
    let mut room = open_chat("lent-program", &["--programs", "--stay", &its], cx);
    let set = |it: &mut AgentOptions, on| it.tools = [("xmide-editor".into(), on)].into();
    let copied = |room: &mut Room, what: &str| {
        room.say(what);
        room.copy_all()
    };
    let said = copied(&mut room, "use-as other open_files");
    assert!(said.contains("not for the session that asks"), "{said}");
    assert!(!said.contains("left_out"), "{said}");
    change_options("fake", &mut room, |it| set(it, false));
    let said = copied(&mut room, "use open_files");
    assert!(said.contains("The user switched these tools off"), "{said}");
    assert!(!said.contains("left_out"), "{said}");
    change_options("fake", &mut room, |it| set(it, true));
    let said = copied(&mut room, "use open_files");
    assert!(said.contains("left_out"), "{said}");
    let said = copied(&mut room, "use problems");
    assert!(said.contains("No language server looks at it"), "{said}");
    assert!(!ended.exists());
    room.click("agent-leave");
    let workspace = room.workspace.clone();
    wait_until(&workspace, "the program ends", room.cx, &|_| ended.exists());
}

#[gpui::test]
fn the_user_is_told_when_the_program_for_the_tools_is_gone(cx: &mut TestAppContext) {
    cx.update(|cx| crate::lend_tools_by_program(Path::new("/nowhere/xmide"), cx));
    let mut room = open_chat("lent-no-program", &["--programs"], cx);
    let expected = "The fake has no tools from xmide in this chat: /nowhere/xmide is not there any \
        more. Quit xmide and open it again.";
    assert_eq!(room.told(), expected);
    room.say("say hello");
    assert!(room.copy_all().contains("hello"));
}

/// This test has the secret, and the agent did not start what comes with it.
#[gpui::test]
fn the_user_is_told_when_a_program_for_the_tools_is_not_let_in(cx: &mut TestAppContext) {
    cx.update(|cx| crate::lend_tools_by_program(fake_agent(), cx));
    let mut room = open_chat("lent-refused", &[], cx);
    let (sender, answer) = std::sync::mpsc::channel();
    room.chat(|chat| {
        let agent = chat.sessions().unwrap().agent();
        agent.request("_sessions", serde_json::Value::Null, move |it| {
            let _ = sender.send(it);
        });
    });
    let sessions = answer.recv().unwrap().unwrap();
    let env = &sessions[0]["mcpServers"][0]["env"];
    let env = [0, 1].map(|it| ["name", "value"].map(|key| env[it][key].as_str().unwrap()));
    let mut program = std::process::Command::new(fake_agent());
    let program = program
        .arg("--carry-tools")
        .envs(env.map(|[name, value]| (name, value)));
    let program = program.stdin(std::process::Stdio::piped());
    let mut program = program.stderr(std::process::Stdio::null()).spawn().unwrap();
    let expected = "A program came for the tools that xmide lends The fake in this chat, and was not \
        let in: The fake did not start it, or what started it has ended.";
    let workspace = room.workspace.clone();
    wait_until(&workspace, "it is told", room.cx, &|cx| {
        !crate::tests::told(cx).is_empty()
    });
    assert_eq!(room.told(), expected);
    program.wait().unwrap();
}

/// One that did it by itself in another chat, and not in this one.
#[gpui::test]
fn that_the_program_for_the_tools_did_not_come_is_said_after_the_first_answer(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| crate::lend_tools_by_program(fake_agent(), cx));
    let folder = TestFolder::new("agents-lent-there", &["there"]);
    let there = folder.0.join("there");
    let starts = format!("--programs-while={}", there.display());
    let mut room = open_chat("lent-while", &[&starts], cx);
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    let key = agent("fake", &[]).key;
    let is_known = |it: &App| agents.read(it).starts_tools(&key);
    wait_until(&room.workspace.clone(), "it came", room.cx, &|cx| {
        cx.update(|_, cx| is_known(cx)) == Some(true)
    });
    // What was drawn once is known to have been, also when it is gone.
    let is_said = |room: &mut Room| {
        let panel = room.panel.clone();
        panel.update(room.cx, |it, cx| it.without_tools(cx).is_some())
    };
    room.say("say hello");
    assert!(!is_said(&mut room));

    std::fs::remove_file(&there).unwrap();
    let again = |room: &mut Room| {
        room.click("agent-leave");
        room.click("agent-acme-fake");
        room.until(ChatState::Ready);
    };
    again(&mut room);
    assert!(!is_said(&mut room));
    room.say("say hello");
    assert!(is_said(&mut room));
    assert!(room.cx.debug_bounds("agent-without-tools").is_some());
    room.say("say more");
    assert!(!is_said(&mut room));
    // It starts it when it needs it, after all: from now on nothing is said.
    room.say("start");
    wait_until(&room.workspace.clone(), "it came late", room.cx, &|cx| {
        cx.update(|_, cx| is_known(cx)) == Some(false)
    });
    again(&mut room);
    room.say("say hello");
    assert!(!is_said(&mut room));
    // Nor is that forgotten when it comes by itself once more.
    std::fs::write(&there, "").unwrap();
    again(&mut room);
    room.say("use open_files");
    assert!(room.copy_all().contains("left_out"));
    assert_eq!(room.cx.update(|_, cx| is_known(cx)), Some(false));
}

/// It can be one that starts it when it needs it.
#[gpui::test]
fn nothing_is_said_of_an_agent_that_started_no_program_in_any_chat(cx: &mut TestAppContext) {
    cx.update(|cx| crate::lend_tools_by_program(fake_agent(), cx));
    let mut room = open_chat("lent-never", &["--programs-while=/nowhere"], cx);
    room.say("say hello");
    room.chat(|chat| assert!(chat.session().unwrap().has_answered_without_tools()));
    let panel = room.panel.clone();
    assert_eq!(panel.update(room.cx, |it, cx| it.without_tools(cx)), None);
}

#[gpui::test]
fn whether_an_agent_takes_the_tools_is_known_once_it_ran(cx: &mut TestAppContext) {
    let key = agent("fake", &[]).key;
    let mut room = open("lent-known", &[], cx);
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    agents.read_with(room.cx, |it, _| assert_eq!(it.takes_tools(&key), None));
    room.trust();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    agents.read_with(room.cx, |it, _| {
        assert_eq!(it.takes_tools(&key), Some(false));
        assert_eq!(it.takes_addresses(&key), Some(true));
    });
}

#[gpui::test]
fn the_agent_of_a_chat_is_told_the_problems(cx: &mut TestAppContext) {
    let mut room = open_chat("lent-problems", &["--tools"], cx);
    room.say("use problems");
    let copied = room.copy_all();
    assert!(
        copied.contains("No language server looks at it"),
        "{copied}"
    );
}
