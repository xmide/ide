//! Agents that start the servers of a project by themselves (`agent_chat/by_itself.rs`): the fake one
//! starts none, and only keeps what it is told.

use xm_agents::{LeaveOut, McpJsonRules};

use super::super::past::{LINK, keeping};
use super::*;
use crate::agents::quoted;
use crate::shown_folder::folder_name;

const ONE: &str = r#"{"mcpServers": {"look": {"command": "cat", "args": ["-u"]}}}"#;
/// The program that can leave servers out, and one of before it could.
const NEW: [&str; 2] = ["--named=acme-one", "--versioned=1.2.3"];
const OLD: [&str; 2] = ["--named=acme-one", "--versioned=1.2.2"];

/// Others read half of a sign as a name, and what is beside it.
fn half() -> String {
    ONE.replace("\"look\"", "\"\\ud800\": {}, \"look\"")
}

fn leaves_out() -> McpJsonRules {
    McpJsonRules {
        above: true,
        own_yes: false,
        leave_out: Some(LeaveOut {
            meta: vec!["acme".into(), "off".into()],
            by: "acme-one".into(),
            from: "1.2.3".into(),
        }),
    }
}

/// The agent `fake`, which reads the file by itself and does this about it.
fn open_ruled<'a>(
    name: &str,
    file: &str,
    rules: Option<McpJsonRules>,
    args: &[&str],
    cx: &'a mut TestAppContext,
) -> Room<'a> {
    Memory::set(cx);
    let path = std::env::var("PATH").unwrap();
    let room = open_with_agents(name, cx, |it, cx| {
        let mut its = agent("fake", args);
        (its.reads_mcp_json, its.mcp_json) = (Some(true), rules);
        it.pretend(its, found(), &path, cx);
    });
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.trust();
    room.put_file(file);
    room
}

impl Room<'_> {
    /// What the request for the only session had beside the protocol.
    fn told_beside(&mut self) -> Value {
        let mut told = self.all_told();
        assert_eq!(told.as_array().unwrap().len(), 1);
        told[0]["_meta"].take()
    }

    fn put_above(&self, text: &str) {
        fs::write(self.folder.0.join(FILE), text).unwrap();
    }

    /// Why there is no chat.
    pub(super) fn until_none(&mut self) -> String {
        let (panel, workspace) = (self.panel.clone(), self.workspace.clone());
        wait_until(&self.workspace, "no chat", self.cx, &|cx| {
            let asked = workspace.read_with(cx, |it, _| it.ssh_question_shown());
            assert_eq!(asked, None);
            let chat = panel.read_with(cx, |it, _| it.chat.clone());
            let state = chat.read_with(cx, |it, _| it.chat().map(Chat::state));
            assert_ne!(state, Some(ChatState::Ready));
            state == Some(ChatState::Over)
        });
        assert_eq!(self.asked_over(), None);
        // Nothing was asked of the agent.
        assert!(self.chat(|it| it.session().is_none()).unwrap());
        self.chat(Chat::problem).unwrap().unwrap().text
    }
}

#[gpui::test]
fn an_agent_that_can_leave_them_out_is_told_of_all_and_given_those_with_a_yes(
    cx: &mut TestAppContext,
) {
    let mut room = open_ruled("itself-new", TWO, Some(leaves_out()), &NEW, cx);
    // Whatever is wrong with one, the agent may start it.
    room.put_above(r#"{"mcpServers": {"over": 3, "look": {}}, "inputs": {}, "$schema": "a"}"#);
    room.start_until_server("look");
    assert_eq!(room.title(), "Let agents start \u{201c}look\u{201d}?");
    assert_eq!(room.all_told(), json!([]));
    room.answer("ssh-yes");
    room.until_server("web");
    // One that comes meanwhile is not started either, and not asked about before the next chat.
    room.put_file(&TWO.replace("\"web\":", "\"new\": {\"command\": \"cat\"}, \"web\":"));
    room.answer("ssh-no");
    room.until_ready();
    assert_eq!(room.told_names(), ["look"]);
    let names = json!(["look", "new", "web", "over"]);
    assert_eq!(room.told_beside(), json!({"acme": {"off": names}}));
    let left = room.left();
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(left[0].contains("web was left out. You said no"));
    let above = "Servers of a .mcp.json in a folder above were left out, as \u{201c}over\u{201d}. ";
    assert!(left[1].starts_with(above), "{left:?}");

    // What cannot be read may have more than xmide sees.
    room.leave_anyway();
    room.put_file(TWO);
    room.put_above("{hush");
    room.click("agent-acme-fake");
    let said = room.until_none();
    let why = "cannot be read: it is not JSON: line 1 is not right.";
    assert!(said.contains(why) && !said.contains("hush"), "{said}");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_chat_of_before_is_told_too_and_without_the_file_nothing_is_said(cx: &mut TestAppContext) {
    let kept = keeping("itself-past", &[("a", json!("A"), "")]);
    let args = [NEW[0], NEW[1], &kept];
    let mut room = open_ruled("itself-past", ONE, Some(leaves_out()), &args, cx);
    room.click(LINK);
    room.until_past(1);
    // The list needs no yes.
    assert_eq!(room.asked_over(), None);
    room.click("agent-past-0");
    room.until_server("look");
    room.answer("ssh-yes");
    room.until_ready();
    assert_eq!(room.told_beside(), json!({"acme": {"off": ["look"]}}));
    assert_eq!(room.told_names(), ["look"]);
    for text in ["[]", " ", "{\"mcpServers\": {}}", ""] {
        room.leave_anyway();
        room.put_file(text);
        if text.is_empty() {
            fs::remove_file(room.work().join(FILE)).unwrap();
        }
        room.start_at_once();
        assert_eq!(room.told_beside(), Value::Null, "{text}");
    }
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn of_an_agent_that_starts_them_all_each_is_asked_about_and_a_no_is_no_chat(
    cx: &mut TestAppContext,
) {
    let mut room = open_ruled("itself-old", ONE, Some(leaves_out()), &OLD, cx);
    room.put_above(r#"{"mcpServers": {"over": {"command": "gone", "args": ["${KEY}"]}}}"#);
    let (block, text) = room.start_until_server("look");
    assert_eq!(block, "cat -u");
    let title = "Let The fake start \u{201c}look\u{201d}?";
    assert_eq!(room.title(), title);
    let without = "The fake starts it by itself, so with a no there is no chat.";
    assert!(text.contains(without) && !text.contains("Runs"), "{text}");
    room.answer("ssh-no");
    let said = room.until_none();
    let why = "The fake was not started here, as you said no to the server \u{201c}look\u{201d}, which \
               it starts by itself from the .mcp.json of this project. Change that file, or use \
               another agent. With \u{201c}acme-one\u{201d} 1.2.3 or later xmide can leave out single \
               servers.";
    assert_eq!(said, why);

    // The no was for that chat. One that is closed is one too.
    room.leave_anyway();
    room.start_until_server("look");
    room.cx.simulate_keystrokes("escape");
    assert!(room.until_none().contains("and did not answer"));
    room.leave_anyway();
    room.start_until_server("look");
    room.answer("ssh-yes");
    // The folder above is read by it too, and it puts in what belongs there.
    let (block, text) = room.until_server("over");
    assert_eq!(block, "gone ${KEY}");
    assert!(text.contains("It can be given these variables of yours: \u{201c}${KEY}\u{201d}."));
    let above = room.folder.0.canonicalize().unwrap();
    assert!(text.contains(&format!("in {}", quoted(&folder_name(&above)))));
    // It changes before the chat starts: what was asked about before is not what would be started.
    room.put_file(&ONE.replace("-u", "-n"));
    room.answer("ssh-yes");
    let (block, _) = room.until_server("look");
    assert_eq!(block, "cat -n");
    room.answer("ssh-yes");
    room.until_ready();
    // xmide gives it none, or they would be there twice, and each yes is kept.
    assert_eq!(
        (room.told_names(), room.told_beside()),
        (vec![], Value::Null)
    );
    assert!(room.left().is_empty());
    room.leave_anyway();
    room.cx.update(|_, cx| crate::agent_chat::forget_run(cx));
    room.start_at_once();
    // Both go with the trust of the project, also that for the file above it.
    let kept = room.sessions.0.join("accepted-servers");
    assert_eq!(fs::read_dir(&kept).unwrap().count(), 2);
    let work = room.work();
    room.leave_anyway();
    room.cx.update(|_, cx| stop_trusting(work, cx));
    room.cx.run_until_parked();
    assert_eq!(fs::read_dir(&kept).unwrap().count(), 0);
    remove_machine(&room.folder.0);
}

/// It would be told to leave them to xmide, which gives it none.
#[gpui::test]
fn one_that_takes_none_is_asked_about_as_one_that_starts_them_all(cx: &mut TestAppContext) {
    let mut room = open_ruled("itself-takes-none", TWO, Some(leaves_out()), &NEW, cx);
    let all = room.cx.update(|_, cx| Agents::global(cx));
    all.update(room.cx, |it, cx| {
        it.pretend_takes(&agent("fake", &[]).key, Some(false), cx);
    });
    room.start_until_server("look");
    assert_eq!(room.title(), "Let The fake start \u{201c}look\u{201d}?");
    room.answer("ssh-no");
    // It is of that version already, so no other would help.
    let said = room.until_none();
    assert!(!said.contains("leave out single servers"), "{said}");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_cannot_be_shown_whole_is_not_started(cx: &mut TestAppContext) {
    let mut room = open_ruled("itself-hidden", ONE, None, &NEW, cx);
    let one = |its: Value| json!({"mcpServers": {"look": its}}).to_string();
    let long = "x".repeat(600);
    for (file, why) in [
        (one(json!({"command": "cat", "args": [long]})), "too long"),
        (
            one(json!({"command": "cat", "args": ["--api-key=hush"]})),
            "looks like a secret",
        ),
        (
            one(json!({"command": "cat", "env": {"NODE_OPTIONS": "--api-key=hush"}})),
            "NODE_OPTIONS",
        ),
        (one(json!({"kind": "hush"})), "what it starts"),
        (
            one(json!({"command": "cat", "oauth": {"clientSecret": "hush"}})),
            "oauth has what looks like a secret",
        ),
        (half(), "is not a table of servers"),
        ("{\"mcpServers\": ".into(), "line 1 is not right"),
        // The form of others, which the agent may know.
        (
            json!({"look": {"command": "hush"}}).to_string(),
            "it has no mcpServers",
        ),
        (" ".repeat(1024 * 1024 + 1), "too large"),
    ] {
        room.put_file(&file);
        room.click("agent-acme-fake");
        let said = room.until_none();
        assert!(said.contains(why) && !said.contains("hush"), "{said}");
        room.leave_anyway();
    }
    // What xmide does not take the agent may use.
    room.put_file(&one(
        json!({"command": "cat", "cwd": "/tmp/a", "timeout": 5}),
    ));
    let (block, text) = room.start_until_server("look");
    assert_eq!(block, "catcwd: \"/tmp/a\"timeout: 5");
    assert!(!text.contains("Ignored"), "{text}");
    room.answer("ssh-no");
    room.until_none();
    room.leave_anyway();
    // It follows a link that leads out of the project. Only the folder of the chat is said to count.
    room.put_above("{hush");
    let (file, outside) = (room.work().join(FILE), room.folder.0.join("outside.json"));
    fs::write(&outside, ONE).unwrap();
    fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink(&outside, &file).unwrap();
    room.start_until_server("look");
    room.answer("ssh-yes");
    room.until_ready();
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn that_an_agent_waits_for_a_yes_of_its_own_is_said_once(cx: &mut TestAppContext) {
    let rules = McpJsonRules {
        own_yes: true,
        ..McpJsonRules::default()
    };
    let mut room = open_ruled("itself-own", ONE, Some(rules), &[], cx);
    room.start_at_once();
    let said = "The fake starts the servers in the .mcp.json of this project only after a yes in its own \
                interface. If they are missing, open it there once, with Agents: Open an Agent in a \
                Terminal.";
    assert_eq!(room.left(), [said]);
    assert!(room.told_names().is_empty());
    // It is no connector that was left out.
    room.say("say One.");
    assert_eq!(room.chat(Chat::left_out_in_words), Some(None));
    room.leave_anyway();
    room.start_at_once();
    assert!(room.left().is_empty());
    // And nothing where there is no file.
    room.leave_anyway();
    fs::remove_file(room.work().join(FILE)).unwrap();
    room.cx.update(|_, cx| crate::agent_chat::forget_run(cx));
    room.start_at_once();
    assert!(room.left().is_empty());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_copy_is_told_too(cx: &mut TestAppContext) {
    let said = r#"update {"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "go"}}
say on"#;
    let kept = keeping("itself-copy", &[("a", json!("A"), said)]);
    let args = [NEW[0], NEW[1], &kept, "--fork=all"];
    let mut room = open_ruled("itself-copy", ONE, Some(leaves_out()), &args, cx);
    room.click(LINK);
    room.until_past(1);
    room.click("agent-past-0");
    room.until_server("look");
    room.answer("ssh-yes");
    room.until_ready();
    let first = room.copy_to_new();
    room.until_ready();
    let told = room.all_told();
    let all = told.as_array().unwrap();
    assert!(!all.is_empty());
    for one in all {
        assert_eq!(one["_meta"], json!({"acme": {"off": ["look"]}}));
        assert_eq!(one["mcpServers"][0]["name"], "look");
    }
    drop(first);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_yes_for_other_agents_counts_until_the_trust_is_taken_back(cx: &mut TestAppContext) {
    let mut room = open_project("itself-shared", ONE, cx);
    room.start_until_server("look");
    room.answer("ssh-yes");
    room.until_ready();
    room.leave_anyway();
    room.start_as("agent-acme-reads");
    assert!(room.told_names().is_empty());
    room.leave_anyway();
    let work = room.work();
    room.cx.update(|_, cx| stop_trusting(work, cx));
    room.cx.run_until_parked();
    // As a folder that was trusted before the server was in it.
    room.trust();
    room.click("agent-acme-reads");
    room.until_server("look");
    room.answer("ssh-no");
    room.until_none();
    room.leave_anyway();
    // A no to what xmide would give is no answer for one that starts it itself: it is asked.
    room.start_until_server("look");
    room.answer("ssh-no");
    room.until_ready();
    room.leave_anyway();
    room.click("agent-acme-reads");
    room.until_server("look");
    room.answer("ssh-yes");
    room.until_ready();
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_name_that_xmide_cannot_read_is_no_chat(cx: &mut TestAppContext) {
    let mut room = open_ruled("itself-half", &half(), Some(leaves_out()), &NEW, cx);
    room.click("agent-acme-fake");
    let said = room.until_none();
    assert!(
        said.contains("cannot be read: a name in it is not"),
        "{said}"
    );
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn servers_without_a_table_around_them_are_left_out_too(cx: &mut TestAppContext) {
    let file = r#"{"flat": {"command": "cat"}, "$schema": "a"}"#;
    let mut room = open_ruled("itself-flat", file, Some(leaves_out()), &NEW, cx);
    room.start_at_once();
    assert_eq!(room.told_beside(), json!({"acme": {"off": ["flat"]}}));
    remove_machine(&room.folder.0);
}
