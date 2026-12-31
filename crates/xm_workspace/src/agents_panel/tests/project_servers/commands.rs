//! The commands of a project that an agent runs by itself (`agent_chat/project_commands.rs`): the fake
//! one runs none.

use super::*;
use crate::ProjectCommands;

const HOOKS: &str =
    r#"{"hooks": {"Start": [{"command": "./start.sh"}]}, "env": {"PATH": "./bin"}}"#;

/// The agent `fake`, which runs those of `a.json`, and `other`, of which nothing is said.
fn open_hooked<'a>(name: &str, text: &str, cx: &'a mut TestAppContext) -> Room<'a> {
    Memory::set(cx);
    let path = std::env::var("PATH").unwrap();
    let room = open_with_agents(name, cx, |it, cx| {
        let mut its = agent("fake", &[]);
        its.reads_mcp_json = Some(false);
        its.project_commands = vec![ProjectCommands {
            file: "a.json".into(),
            commands: vec!["hooks.*.*".into()],
            variables: vec!["env.*".into()],
            without_asking: Default::default(),
            repository: true,
        }];
        its.project_commands.push(ProjectCommands {
            file: ".one/b.toml".into(),
            commands: vec!["servers.*".into()],
            variables: Vec::new(),
            without_asking: [("mode".into(), vec!["never".into()])].into(),
            repository: true,
        });
        // The same file again: neither hides what the other says.
        its.project_commands.push(ProjectCommands {
            file: "a.json".into(),
            commands: Vec::new(),
            variables: Vec::new(),
            without_asking: [("rules.auto".into(), vec!["true".into()])].into(),
            repository: false,
        });
        it.pretend(its, found(), &path, cx);
        it.pretend(agent("other", &[]), found(), &path, cx);
    });
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.trust();
    room.put_settings(text);
    room
}

impl Room<'_> {
    fn put_settings(&self, text: &str) {
        fs::write(self.work().join("a.json"), text).unwrap();
    }

    /// Until the user is asked, with the block and the text of the question.
    fn until_commands(&mut self) -> (String, String) {
        let (panel, workspace) = (self.panel.clone(), self.workspace.clone());
        let is_asked = |cx: &mut VisualTestContext| {
            let chat = panel.read_with(cx, |it, _| it.chat.clone());
            let state = chat.read_with(cx, |it, _| it.chat().map(Chat::state));
            let is_past = matches!(state, Some(ChatState::Ready | ChatState::Over));
            assert!(!is_past, "the user was not asked");
            workspace.read_with(cx, |it, _| it.ssh_question_shown().is_some())
        };
        wait_until(&self.workspace, "the question", self.cx, &is_asked);
        self.asked_over().unwrap()
    }

    fn start_until_commands(&mut self) -> (String, String) {
        self.click("agent-acme-fake");
        self.until_commands()
    }
}

#[gpui::test]
fn what_the_agent_runs_by_itself_is_asked_about_before_the_chat_and_when_it_changes(
    cx: &mut TestAppContext,
) {
    let mut room = open_hooked("commands", HOOKS, cx);
    // Of an agent of which nothing is said there is nothing to ask.
    room.start_as("agent-acme-other");
    room.leave_anyway();

    let (block, text) = room.start_until_commands();
    assert_eq!(block, "hooks.Start: ./start.shPATH=./bin");
    let title = "Let The fake run 1 command of this project by itself?";
    assert_eq!(room.title(), title);
    assert!(
        text.starts_with("From \u{201c}a.json\u{201d} of "),
        "{text}"
    );
    assert!(
        text.contains("The fake runs this without asking you"),
        "{text}"
    );
    assert!(!text.contains("Not all is shown"), "{text}");
    let waits = room.chat(Chat::problem).unwrap().unwrap().text;
    let said = "You are asked, over the window, about what it does by itself in this project. ";
    assert!(waits.starts_with(said), "{waits}");
    room.answer("ssh-no");
    let said = room.until_none();
    let why = "The fake was not started here, as you said no to what it does by itself in this \
               project. Change that in its files, or use another agent.";
    assert_eq!(said, why);

    // The no was for that chat. What comes while the question is there is asked about too.
    room.leave_anyway();
    room.start_until_commands();
    let two = HOOKS.replace("}]", "}, {\"command\": \"./two.sh\"}]");
    room.put_settings(&two);
    room.answer("ssh-yes");
    let (block, _) = room.until_commands();
    assert_eq!(
        block,
        "hooks.Start: ./start.shhooks.Start: ./two.shPATH=./bin"
    );
    room.answer("ssh-yes");
    room.until_ready();
    assert!(room.left().is_empty());

    // It is written, and is for what runs, not for the rest of the file.
    room.leave_anyway();
    room.cx.update(|_, cx| crate::agent_chat::forget_run(cx));
    room.put_settings(&two.replacen('{', "{\"allow\": [\"b\"], ", 1));
    room.start_at_once();
    room.leave_anyway();
    room.put_settings(&two.replace("two.sh", "new.sh"));
    room.start_until_commands();
    room.cx.simulate_keystrokes("escape");
    assert!(room.until_none().contains("and did not answer"));

    // It goes with the trust of the folder.
    let kept = room.sessions.0.join("accepted-servers");
    assert_eq!(fs::read_dir(&kept).unwrap().count(), 1);
    let work = room.work();
    room.leave_anyway();
    room.cx.update(|_, cx| stop_trusting(work, cx));
    room.cx.run_until_parked();
    assert_eq!(fs::read_dir(&kept).unwrap().count(), 0);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_is_not_shown_is_said_and_what_cannot_be_read_is_no_chat(cx: &mut TestAppContext) {
    let mut room = open_hooked("commands-hidden", r#"{"env": {"A_TOKEN": "hush"}}"#, cx);
    let (block, text) = room.start_until_commands();
    assert_eq!(block, "A_TOKEN=(not shown: it looks like a secret)");
    assert_eq!(room.title(), "Let The fake use 1 variable of this project?");
    let hidden = "Not all is shown here. Read the file before you say yes.";
    assert!(
        text.contains(hidden) && !text.contains("runs this"),
        "{text}"
    );
    room.answer("ssh-no");
    room.until_none();
    room.leave_anyway();

    let many: Vec<_> = (0..200)
        .map(|at| json!({"command": format!("run-{at}")}))
        .collect();
    room.put_settings(&json!({"hooks": {"Start": many}}).to_string());
    let (block, text) = room.start_until_commands();
    // The project does not choose which are seen.
    assert_eq!(block, "hooks: 200 commands");
    assert!(text.contains("too much to show here"), "{text}");
    room.answer("ssh-no");
    room.until_none();
    room.leave_anyway();

    room.put_settings("{hush");
    room.click("agent-acme-fake");
    let said = room.until_none();
    let why =
        "cannot be read: it is not JSON: line 1 is not right. The agent may run commands from it";
    assert!(said.contains(why) && !said.contains("hush"), "{said}");
    room.leave_anyway();
    // One that leads nowhere can lead somewhere when the agent looks.
    fs::remove_file(room.work().join("a.json")).unwrap();
    std::os::unix::fs::symlink("gone", room.work().join("a.json")).unwrap();
    room.click("agent-acme-fake");
    let said = room.until_none();
    assert!(
        said.contains("it is a link, and what it leads to"),
        "{said}"
    );
    room.leave_anyway();

    // That of the repository is read too, and nothing is asked where there is no file.
    fs::remove_file(room.work().join("a.json")).unwrap();
    room.start_at_once();
    room.leave_anyway();
    fs::create_dir(room.folder.0.join(".git")).unwrap();
    fs::write(room.folder.0.join("a.json"), HOOKS).unwrap();
    room.start_until_commands();
    room.answer("ssh-yes");
    room.until_ready();
    room.leave_anyway();

    // They are read once more after the questions about servers.
    room.put_file(r#"{"mcpServers": {"look": {"command": "cat"}}}"#);
    room.put_settings(&HOOKS.replace("bin", "sbin"));
    room.start_until_commands();
    room.answer("ssh-yes");
    room.until_server("look");
    room.put_settings(HOOKS);
    room.answer("ssh-yes");
    let (block, _) = room.until_commands();
    assert_eq!(block, "hooks.Start: ./start.shPATH=./bin".repeat(2));
    // And after that one.
    room.put_settings(&HOOKS.replace("start.sh", "new.sh"));
    room.answer("ssh-yes");
    let (block, _) = room.until_commands();
    assert!(block.starts_with("hooks.Start: ./new.sh"), "{block}");
    room.answer("ssh-yes");
    room.until_ready();
    assert_eq!(room.told_names(), ["look"]);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_project_that_has_the_agent_not_ask_is_a_question(cx: &mut TestAppContext) {
    let mut room = open_hooked("commands-less", "{}", cx);
    let file = room.work().join(".one/b.toml");
    fs::create_dir(file.parent().unwrap()).unwrap();
    fs::write(&file, "mode = 'on-request'").unwrap();
    room.start_at_once();
    room.leave_anyway();

    fs::write(&file, "mode = 'never'").unwrap();
    let (block, text) = room.start_until_commands();
    assert_eq!(block, "mode: never");
    let title = "Let The fake work in this project without asking you?";
    assert_eq!(room.title(), title);
    assert!(text.contains("has The fake ask you less"), "{text}");
    room.answer("ssh-no");
    let said = room.until_none();
    assert!(said.contains("you said no to what it does by itself in this project"));
    room.leave_anyway();
    room.start_until_commands();
    room.answer("ssh-yes");
    room.until_ready();
    room.leave_anyway();
    room.start_at_once();
    room.leave_anyway();

    fs::remove_file(&file).unwrap();
    room.put_settings(r#"{"env": {"A": "b"}, "rules": {"auto": true}}"#);
    let (block, text) = room.start_until_commands();
    // Its lines one after the other.
    assert_eq!(block, "A=brules.auto: true");
    assert_eq!(text.matches("a.json").count(), 1, "{text}");
    room.answer("ssh-no");
    room.until_none();
    room.leave_anyway();

    fs::write(&file, "mode = 'never'\nmode = 'on-request'").unwrap();
    room.click("agent-acme-fake");
    let said = room.until_none();
    assert!(
        said.contains("it is not TOML: line 2 is not right"),
        "{said}"
    );
    remove_machine(&room.folder.0);
}
