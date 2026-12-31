//! The servers that the `.mcp.json` of a project names (`agent_chat/project_servers.rs`). None is ever
//! started: the fake agent only keeps what it is told.

use std::fs;

use serde_json::{Value, json};

use super::connectors::program;
use super::*;
use crate::agent_chat::AgentChat;
use crate::agent_trust::stop_trusting;
use crate::secrets::tests::Memory;

mod by_itself;
mod commands;
mod rules;

const FILE: &str = ".mcp.json";
/// It has a sign that is not seen, a space in an argument and a token in the open.
const TWO: &str = r#"{"mcpServers": {
    "look": {"command": "cat", "args": ["-u", "a b\u200b"], "timeout": 5,
        "env": {"LOG": "${LEVEL:-some}", "API_TOKEN": "hush"}},
    "web": {"type": "http", "url": "https://a.example/mcp", "headers": {"X-Key": "hush-2"}}
}}"#;

/// A folder that is trusted, with this file, and an agent for each thing that can be said of whether it
/// reads that itself: `fake` does not, `reads` does, and of `unsaid` it is not known.
fn open_project<'a>(name: &str, file: &str, cx: &'a mut TestAppContext) -> Room<'a> {
    let agents = [
        ("fake", Some(false)),
        ("reads", Some(true)),
        ("unsaid", None),
    ];
    open_with(name, file, &agents, cx)
}

fn open_with<'a>(
    name: &str,
    file: &str,
    agents: &[(&str, Option<bool>)],
    cx: &'a mut TestAppContext,
) -> Room<'a> {
    Memory::set(cx);
    let path = std::env::var("PATH").unwrap();
    let room = open_with_agents(name, cx, |it, cx| {
        for &(id, reads) in agents {
            let mut its = agent(id, &[]);
            its.reads_mcp_json = reads;
            it.pretend(its, found(), &path, cx);
        }
    });
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.trust();
    room.put_file(file);
    room
}

impl Room<'_> {
    fn put_file(&self, text: &str) {
        fs::write(self.work().join(FILE), text).unwrap();
    }

    /// Starts a chat, and waits until the user is asked about the server `name`.
    fn start_until_server(&mut self, name: &str) -> (String, String) {
        self.click("agent-acme-fake");
        self.until_server(name)
    }

    fn until_server(&mut self, name: &str) -> (String, String) {
        let panel = self.panel.clone();
        let is_asked = |cx: &mut VisualTestContext| {
            let chat = panel.read_with(cx, |it, _| it.chat.clone());
            let (said, state) = chat.read_with(cx, |it, _| {
                let chat = it.chat().unwrap();
                (chat.problem(), chat.state())
            });
            let said = said.map(|it| it.text).unwrap_or_default();
            let is_asked = said.contains(&format!("about the server {name} "));
            // It says so at once, and not once nobody waits any more.
            let is_other = !is_asked && said.starts_with("You are asked, over the window,");
            let is_past = matches!(state, ChatState::Ready | ChatState::Over);
            assert!(!is_past && !is_other, "{name}: {said}");
            is_asked
        };
        wait_until(&self.workspace, "the question", self.cx, &is_asked);
        self.asked_over().expect("the user is asked")
    }

    /// Until the chat takes a prompt, with nothing asked before that.
    fn until_ready(&mut self) {
        let (panel, workspace) = (self.panel.clone(), self.workspace.clone());
        let is_ready = |cx: &mut VisualTestContext| {
            let asked = workspace.read_with(cx, |it, _| it.ssh_question_shown());
            assert_eq!(asked, None);
            let chat = panel.read_with(cx, |it, _| it.chat.clone());
            chat.read_with(cx, |it, _| {
                it.chat().map(Chat::state) == Some(ChatState::Ready)
            })
        };
        wait_until(&self.workspace, "the chat", self.cx, &is_ready);
    }

    /// Starts one that asks nothing.
    fn start_at_once(&mut self) {
        self.start_as("agent-acme-fake");
    }

    fn start_as(&mut self, agent: &'static str) {
        self.click(agent);
        self.until_ready();
    }

    fn title(&self) -> String {
        let shown = |it: &Workspace, _: &App| it.question_title_shown();
        self.workspace.read_with(self.cx, shown).unwrap().into()
    }

    /// The names of the servers that the agent was told of.
    fn told_names(&mut self) -> Vec<String> {
        let told = self.all_told();
        let all = told[0]["mcpServers"].as_array().unwrap().iter();
        all.map(|it| it["name"].as_str().unwrap().to_owned())
            .collect()
    }

    fn left(&mut self) -> Vec<String> {
        self.chat(Chat::left_out).unwrap()
    }
}

#[gpui::test]
fn each_server_is_asked_about_whole_and_given_after_a_yes(cx: &mut TestAppContext) {
    let mut room = open_project("project-servers", TWO, cx);
    room.cx.run_until_parked();
    assert_eq!(room.asked_over(), None);
    let (block, text) = room.start_until_server("look");
    assert_eq!(
        block,
        "cat -u \"a b\u{fffd}\"LOG=someAPI_TOKEN=(not shown: it looks like a secret)"
    );
    let path = std::env::var("PATH").unwrap();
    let cat = xm_process::find_program("cat".as_ref(), path.as_ref()).unwrap();
    let said = format!(
        "This comes from .mcp.json in \u{201c}work\u{201d}. Someone else may have written it, and the \
         program can do anything you can do on this computer.\n\n\
         Runs \u{201c}{}\u{201d} in that folder.\n\n\
         Taken from the file, not from your own variables: LEVEL.\nIgnored: timeout.\n\n\
         You are asked again if this entry changes, not if the program does. To take a yes back, run \
         Agents: Stop Trusting a Folder.",
        cat.display()
    );
    assert_eq!(text, said);
    assert_eq!(room.title(), "Let agents start \u{201c}look\u{201d}?");
    // The agent was asked for nothing yet, and a key does not say yes.
    assert_eq!(room.all_told(), json!([]));
    room.cx.executor().advance_clock(Duration::from_secs(60));
    room.cx.simulate_keystrokes("enter");
    assert!(room.asked_over().is_some());
    room.answer("ssh-yes");
    let (block, text) = room.until_server("web");
    assert_eq!(block, "https://a.example/mcpX-Key: (not shown)");
    let said = "This comes from .mcp.json in \u{201c}work\u{201d}. Someone else may have written it, and \
                what agents send to it can have parts of your files.\n\n\
                You are asked again if this entry changes. To take a yes back, run Agents: Stop \
                Trusting a Folder.";
    assert_eq!(text, said);
    assert_eq!(room.title(), "Let agents use \u{201c}web\u{201d}?");
    room.answer("ssh-no");
    room.until_ready();

    let env = json!([{"name": "API_TOKEN", "value": "hush"}]);
    let told = room.all_told()[0]["mcpServers"].take();
    assert_eq!(told.as_array().unwrap().len(), 1);
    assert_eq!(
        (&told[0]["name"], &told[0]["command"]),
        (&json!("look"), &json!(cat))
    );
    assert_eq!(told[0]["args"], json!(["-u", "a b\u{200b}"]));
    let all: &Vec<Value> = told[0]["env"].as_array().unwrap();
    assert!(all.contains(&env[0]) && all.contains(&json!({"name": "LOG", "value": "some"})));
    let left = room.left();
    assert!(
        left.len() == 1 && left[0].contains("web was left out. You said no"),
        "{left:?}"
    );

    // Neither is asked about again: not in this run.
    room.leave_anyway();
    room.start_at_once();
    assert_eq!(room.told_names(), ["look"]);
    // Nothing of the file was written, the token least of all.
    let kept = room.sessions.0.join("accepted-servers");
    let kept: Vec<_> = fs::read_dir(kept).unwrap().flatten().collect();
    assert_eq!(kept.len(), 1);
    let text = fs::read_to_string(kept[0].path()).unwrap();
    assert!(!text.contains("hush") && !text.contains("cat"), "{text}");

    // The no is of this run, and the yes is kept.
    room.leave_anyway();
    room.cx.update(|_, cx| crate::agent_chat::forget_run(cx));
    room.start_until_server("web");
    room.answer("ssh-yes");
    room.until_ready();
    assert_eq!(room.told_names(), ["look", "web"]);

    // Another value of the token is another server, and only that is asked about.
    room.leave_anyway();
    room.put_file(&TWO.replace("\"hush\"", "\"hush-3\""));
    room.start_until_server("look");
    room.answer("ssh-no");
    room.until_ready();
    assert_eq!(room.told_names(), ["web"]);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn only_an_agent_that_does_not_read_the_file_is_given_them(cx: &mut TestAppContext) {
    let mut room = open_project("project-reads", TWO, cx);
    // Of one that starts them itself it is another question (`by_itself.rs`).
    room.click("agent-acme-reads");
    room.until_server("look");
    assert_eq!(room.title(), "Let The reads start \u{201c}look\u{201d}?");
    room.cx.simulate_keystrokes("escape");
    room.until(ChatState::Over);
    room.leave_anyway();
    room.start_as("agent-acme-unsaid");
    let left = room.left();
    assert!(room.told_names().is_empty() && left.len() == 1);
    assert!(
        left[0].contains("not known whether the agent reads"),
        "{left:?}"
    );
    // Nothing to say where the file has none.
    for text in ["{\"mcpServers\": {}}", ""] {
        room.leave_anyway();
        match text {
            "" => fs::remove_file(room.work().join(FILE)).unwrap(),
            _ => room.put_file(text),
        }
        room.start_as("agent-acme-unsaid");
        assert!(room.left().is_empty());
    }
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn as_long_as_no_plugin_says_it_of_any_agent_nothing_is_said(cx: &mut TestAppContext) {
    let mut room = open_with("project-quiet", TWO, &[("fake", None)], cx);
    room.start_at_once();
    assert!(room.told_names().is_empty() && room.left().is_empty());
    remove_machine(&room.folder.0);
}

/// Whether it reads the file or not, as it would get none.
#[gpui::test]
fn for_an_agent_that_takes_none_nothing_is_asked(cx: &mut TestAppContext) {
    let agents = [("fake", Some(false)), ("unsaid", None)];
    let mut room = open_with("project-none", TWO, &agents, cx);
    let all = room.cx.update(|_, cx| Agents::global(cx));
    all.update(room.cx, |it, cx| {
        for (id, _) in agents {
            it.pretend_takes(&agent(id, &[]).key, Some(false), cx);
        }
    });
    for agent in ["agent-acme-fake", "agent-acme-unsaid"] {
        room.start_as(agent);
        assert!(room.told_names().is_empty() && room.left().is_empty());
        room.leave_anyway();
    }
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_changes_while_it_is_asked_about_is_not_given(cx: &mut TestAppContext) {
    let mut room = open_project("project-changed", TWO, cx);
    room.start_until_server("look");
    room.put_file(&TWO.replace("\"-u\"", "\"-n\""));
    room.answer("ssh-yes");
    room.until_server("web");
    // One that is closed is no no: another chat asks again.
    room.cx.simulate_keystrokes("escape");
    room.until_ready();
    assert!(room.told_names().is_empty());
    let left = room.left().concat();
    assert!(left.contains("look was left out. It was changed"), "{left}");
    assert!(left.contains("web was left out. You were asked"), "{left}");
    room.leave_anyway();
    let (block, _) = room.start_until_server("look");
    assert!(block.starts_with("cat -n"), "{block}");
    // The question goes with the chat that asks it.
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, AgentChat::leave);
    assert_eq!(room.asked_over(), None);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn who_closes_a_question_is_not_asked_the_next(cx: &mut TestAppContext) {
    let mut room = open_project("project-closed", TWO, cx);
    room.start_until_server("look");
    room.cx.simulate_keystrokes("escape");
    room.until_ready();
    let left = room.left();
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(left.iter().all(|it| it.contains("You were asked")));
    // One of the user's own that is new since the question goes before that of the project.
    room.leave_anyway();
    room.start_until_server("look");
    room.answer("ssh-yes");
    room.until_server("web");
    room.add(&program("LOOK", &[]));
    room.answer("ssh-no");
    room.until_ready();
    assert_eq!(room.told_names(), ["LOOK"]);
    let left = room.left();
    assert!(left.len() == 1 && left[0].contains("web"), "{left:?}");
    remove_machine(&room.folder.0);
}

/// Each of these can be named so that it reads as words of xmide.
#[gpui::test]
fn what_the_project_names_stands_in_quotation_marks(cx: &mut TestAppContext) {
    let file = |path: &str| {
        let its = json!({"command": "tool", "args": ["-y"], "env": {"PATH": path},
            "xmide says it is safe\u{201d}": 1});
        json!({"mcpServers": {"look": its}}).to_string()
    };
    let mut room = open_project("project-quoted", "", cx);
    let folder = room.work().join("a\u{201d}. It is safe");
    fs::create_dir(&folder).unwrap();
    let tool = folder.join("tool");
    fs::write(&tool, "").unwrap();
    let all = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    fs::set_permissions(&tool, all).unwrap();
    room.put_file(&file(folder.to_str().unwrap()));
    let (_, text) = room.start_until_server("look");
    let ends = |it: &str| text.contains(&format!("{it}\u{201d}"));
    assert!(ends("a\". It is safe/tool"), "{text}");
    // Its spaces have a sign, as in a name.
    let key = "Ignored: \u{201c}xmide\u{2423}says\u{2423}it\u{2423}is\u{2423}safe\"\u{201d}.";
    assert!(text.contains(key), "{text}");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn two_chats_ask_about_a_server_once(cx: &mut TestAppContext) {
    let mut room = open_project("project-two", TWO, cx);
    let first = room.panel.clone();
    room.start_until_server("look");
    let second = room.add_chat();
    room.start_in(&second, "fake");
    // It waits for the same answer, and asks itself if the first chat goes.
    room.of(&second, |room| {
        room.until_server("look");
        let said = room.chat(Chat::problem).unwrap().unwrap().text;
        assert!(said.contains("Another chat asks you something first"));
    });
    let chat = first.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, AgentChat::leave);
    assert!(room.asked_over().is_some());
    room.start_in(&first, "fake");
    room.of(&first, |room| room.until_server("look"));
    room.answer("ssh-yes");
    // Whichever of the two comes first asks about the next.
    let is_next = |cx: &mut VisualTestContext| {
        let shown = room
            .workspace
            .read_with(cx, |it, _| it.question_folder_shown());
        let shown = shown.concat();
        assert!(!shown.starts_with("cat"), "it is asked again: {shown}");
        shown.contains("a.example")
    };
    wait_until(&room.workspace, "the next question", room.cx, &is_next);
    room.answer("ssh-no");
    for panel in [&first, &second] {
        room.of(panel, |room| {
            room.until_ready();
            assert_eq!(room.told_names(), ["look"]);
        });
    }
    assert_eq!(room.asked_over(), None);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_cannot_be_asked_about_is_left_out_with_the_reason(cx: &mut TestAppContext) {
    let long = "x".repeat(600);
    let file = json!({"mcpServers": {
        "Gone": {"command": "xmide-no-such-program"},
        "Mine": {"command": "cat"},
        "asks": {"command": "cat", "env": {"LOG": "${HOME_TOKEN}"}},
        "gone": {"command": "cat"},
        "here": {"command": "./run.sh"},
        "hidden": {"command": "cat", "args": ["--api-key=hush"]},
        "long": {"command": "cat", "args": [long]},
        "unseen": {"command": "cat", "env": {"NODE_OPTIONS": "--api-key=hush"}},
        "xMide": {"command": "cat"},
    }});
    let mut room = open_project("project-left", &file.to_string(), cx);
    room.add(&program("mine", &[]));
    room.start_at_once();
    // That of the user goes first, and nothing is said of the other.
    assert_eq!(room.told_names(), ["mine"]);
    let left = room.chat(|it| it.not_given().collect::<Vec<_>>()).unwrap();
    let said: Vec<_> = left
        .iter()
        .map(|it| (it.name.clone().unwrap(), it.why.to_string()))
        .collect();
    let whys = [
        ("Gone", "was not found"),
        ("asks", "${HOME_TOKEN}"),
        ("gone", "one before it has the same name"),
        ("here", "neither a whole path nor a name"),
        ("hidden", "secret"),
        ("long", "too long to be shown whole"),
        ("unseen", "NODE_OPTIONS is not shown"),
        ("xMide", "a name that starts with xmide"),
    ];
    assert_eq!(said.len(), whys.len(), "{said:?}");
    for ((name, why), (its, part)) in said.iter().zip(whys) {
        assert!(name == its && why.contains(part), "{name}: {why}");
        assert!(!why.contains("hush"), "{why}");
    }
    room.leave_anyway();

    // What the file leads to outside of the project is not read, and one that is broken is said.
    let outside = room.folder.0.join("outside.json");
    fs::write(&outside, TWO).unwrap();
    let file = room.work().join(FILE);
    fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink(&outside, &file).unwrap();
    for why in [
        "leads out of the project",
        "line 1 is not right",
        "too large",
    ] {
        match why {
            "line 1 is not right" => {
                fs::remove_file(&file).unwrap();
                room.put_file("hush");
            }
            "too large" => room.put_file(&" ".repeat(1024 * 1024 + 1)),
            _ => {}
        }
        room.start_at_once();
        let left = room.left();
        assert!(left.len() == 1 && left[0].contains(why), "{left:?}");
        assert!(!left[0].contains("hush"));
        room.leave_anyway();
    }
    // A link in the project is followed.
    fs::remove_file(&file).unwrap();
    fs::write(room.work().join("servers.json"), TWO).unwrap();
    std::os::unix::fs::symlink("servers.json", &file).unwrap();
    room.start_until_server("look");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn the_yes_goes_with_the_trust_of_the_folder(cx: &mut TestAppContext) {
    let mut room = open_project("project-trust", TWO, cx);
    room.start_until_server("look");
    room.answer("ssh-yes");
    room.until_server("web");
    room.answer("ssh-no");
    room.until_ready();
    room.leave_anyway();
    let work = room.work();
    room.cx.update(|_, cx| stop_trusting(work, cx));
    room.cx.run_until_parked();
    let kept = fs::read_dir(room.sessions.0.join("accepted-servers")).unwrap();
    assert_eq!(kept.count(), 0);
    // Before the folder is trusted again nothing of the file is asked about.
    room.click("agent-acme-fake");
    assert_eq!(room.state(), Some(ChatState::Asking));
    assert!(
        room.asked_over()
            .unwrap()
            .1
            .contains("Agents read and change files")
    );
    room.answer("ssh-yes");
    room.until_server("look");
    room.answer("ssh-yes");
    room.until_server("web");
    room.answer("ssh-yes");
    room.until_ready();
    // On another machine nothing is asked, whatever is in the folder with that path here.
    room.leave_anyway();
    room.put_file(&TWO.replace("-u", "-n"));
    room.workspace
        .update(room.cx, |it, _| it.machine = Some("ana@build".into()));
    room.click("agent-acme-fake");
    assert_eq!((room.state(), room.asked_over()), (None, None));
    remove_machine(&room.folder.0);
}
