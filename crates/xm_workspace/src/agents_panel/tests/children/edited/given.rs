//! What the agent was given, in the list of the files that it edited.

use xm_agents::{EntryKind, InstructionRules, Picture};

use super::*;
use crate::AgentSurroundings;
use crate::agent_chosen_role::tests::rules;
use crate::picture::tests::encoded;

const GIVEN: &str = "agent-given";
const READ_NOT_KNOWN: &str = "Whether it read the instructions is not known.";

/// A chat whose agent has roles, instructions and an option for the role, with these files in the
/// folder of the test: `work` is the project and `home` that of the user.
fn open_given<'a>(
    name: &str,
    role: &str,
    files: &[(&str, &str)],
    cx: &'a mut TestAppContext,
) -> Room<'a> {
    let names = ["default", "evil"].map(|it| json!({"value": it, "name": it}));
    let options = json!({"configOptions": [{"id": "agent", "name": "Agent", "type": "select",
        "currentValue": role, "options": names}]});
    let mut fake = agent("fake", &[&format!("--options={options}"), "--pictures"]);
    fake.roles = Some(rules());
    fake.instructions = Some(InstructionRules {
        user: vec![".one/ONE.md".into()],
        project: vec!["ONE.md".into()],
        project_fallback: vec!["AGENTS.md".into()],
        ..InstructionRules::default()
    });
    let path = std::env::var("PATH").unwrap();
    let mut room = open_with_agents(&format!("given-{name}"), cx, |it, cx| {
        it.pretend(fake, found(), &path, cx);
    });
    let home = room.folder.0.join("home");
    room.cx.update(|_, cx| {
        let variable = |_: &str| None;
        let its = AgentSurroundings { home, variable };
        Agents::global(cx).update(cx, |it, _| it.set_surroundings(its));
    });
    for (path, text) in files {
        room.write_at(path, text);
    }
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.trust();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room
}

fn role(name: &str) -> String {
    format!("---\nname: {name}\n---\nDo it.\n")
}

impl Room<'_> {
    fn write_at(&self, path: &str, text: &str) {
        let path = self.folder.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// Sends a prompt with these files of the project.
    fn send_with(&mut self, script: &str, files: &[&str]) {
        let links = files.iter().map(|name| Content::Link {
            name: (*name).into(),
            uri: xm_lsp::file_uri(&self.work().join(name))
                .unwrap()
                .to_string(),
        });
        let text = Content::Text(script.trim_end().into());
        self.send_all(std::iter::once(text).chain(links).collect());
    }

    fn send_all(&mut self, content: Vec<Content>) {
        let chat = self.panel.read_with(self.cx, |it, _| it.chat.clone());
        let sent = chat.update(self.cx, |it, cx| it.send(content, cx));
        self.cx.run_until_parked();
        drop(sent);
        self.until(ChatState::Ready);
        self.cx.run_until_parked();
    }

    /// The rows of the part, without the folder that the test has.
    fn given_rows(&mut self) -> Vec<String> {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, _| {
            let rows = it.edited.as_ref().unwrap().given.rows.iter();
            let rows = rows.map(|it| {
                let row = format!("{}: {}", it.name, it.what);
                let inside = row.split_once("/home/").map(|it| format!("~/{}", it.1));
                inside.unwrap_or(row)
            });
            rows.collect()
        })
    }

    fn given_notes(&mut self) -> Vec<&'static str> {
        let given =
            |it: &AgentsPanel, _: &gpui::App| it.edited.as_ref().unwrap().given.notes.clone();
        self.panel.read_with(self.cx, given)
    }

    fn files_line(&mut self) -> Option<String> {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, cx| it.said_in_line(cx))
    }

    fn is_open(&mut self, name: &str) -> bool {
        self.cx.run_until_parked();
        let path = self.folder.0.canonicalize().unwrap().join(name);
        self.workspace.read_with(self.cx, |it, _| {
            it.open_files
                .iter()
                .any(|it| it.path.canonicalize().ok().as_ref() == Some(&path))
        })
    }

    fn is_list_open(&mut self) -> bool {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, _| it.edited.is_some())
    }
}

#[gpui::test]
fn what_it_was_given_is_listed_and_each_opens(cx: &mut TestAppContext) {
    let files = [
        ("work/src/main.rs", "main"),
        ("work/.one/agents/evil.md", &*role("evil")),
        ("work/AGENTS.md", "all"),
        ("home/.one/ONE.md", "mine"),
        // That of the project goes first.
        ("home/.one/agents/evil.md", &*role("evil")),
    ];
    let mut room = open_given("each", "evil", &files, cx);
    // Without a prompt with a file nor an edit there is nothing over the conversation.
    room.does("nothing");
    assert!(room.files_line().is_none() && !room.is_drawn(EDITED));

    room.send_with("nothing", &["src/main.rs", "a.txt"]);
    // Again: it is there once.
    room.send_with("nothing", &["a.txt"]);
    assert_eq!(room.files_line().unwrap(), "Given 2 files");
    assert!(!room.is_drawn(EDITS));
    let expected = [
        "src/main.rs: in a prompt",
        "a.txt: in a prompt",
        ".one/agents/evil.md: role",
        "~/.one/ONE.md: your instructions",
        "AGENTS.md: instructions",
    ];
    for (at, file) in [
        ("agent-given-0", "work/src/main.rs"),
        ("agent-given-2", "work/.one/agents/evil.md"),
        ("agent-given-3", "home/.one/ONE.md"),
        ("agent-given-4", "work/AGENTS.md"),
    ] {
        room.click(EDITED);
        assert_eq!(room.given_rows(), expected);
        assert_eq!(room.given_notes(), [READ_NOT_KNOWN]);
        assert!(!room.is_open(file));
        room.click(at);
        assert!(room.is_open(file) && !room.is_list_open(), "{file}");
        room.cx.dispatch_action(ShowAgents);
    }

    // Nor is anything said there of edits, until there is one.
    assert!(!room.is_drawn("agent-edited-note-0"));

    // With the keyboard, also over from one part to the other.
    room.does(&edit("fake-1", "1", "b.txt"));
    room.until_edited("Edited 1 file");
    assert_eq!(room.files_line().unwrap(), "Edited 1 file");
    room.click(EDITED);
    assert_eq!(room.chosen_file().unwrap(), "b.txt");
    assert!(room.is_drawn("agent-edited-note-0"));
    room.cx.simulate_keystrokes("down");
    assert_eq!(room.chosen_file().unwrap(), "main.rs");
    room.cx.simulate_keystrokes("end up up up");
    assert_eq!(room.chosen_file().unwrap(), "a.txt");
    room.cx.simulate_keystrokes("up up");
    assert_eq!(room.chosen_file().unwrap(), "b.txt");
    assert!(!room.is_open("work/a.txt"));
    // Space is for what changed, and does nothing here.
    room.cx.simulate_keystrokes("down down space");
    assert!(room.is_list_open());
    room.cx.simulate_keystrokes("enter");
    assert!(room.is_open("work/a.txt") && !room.is_list_open());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_is_not_known_or_does_not_count_is_not_there(cx: &mut TestAppContext) {
    let (project, own) = (role("evil"), role("default"));
    let files = [
        ("work/.one/agents/evil.md", &*project),
        ("work/.two/agents/evil.md", &*project),
        ("home/.one/agents/default.md", &*own),
        ("work/ONE.md", "one"),
        ("work/AGENTS.md", "all"),
    ];
    let mut room = open_given("unknown", "evil", &files, cx);
    room.send_with("nothing", &["a.txt"]);
    room.click(EDITED);
    let expected = [
        "a.txt: in a prompt",
        ".one/agents/evil.md: may be its role",
        ".two/agents/evil.md: may be its role",
        // The other one is skipped by this agent.
        "ONE.md: instructions",
    ];
    assert_eq!(room.given_rows(), expected);
    // Nothing is looked for while it is open, and it is when it opens again.
    room.write_at("work/ONE.md", "");
    std::fs::remove_dir_all(room.folder.0.join("work/.two")).unwrap();
    room.cx.executor().advance_clock(Duration::from_secs(5));
    assert_eq!(room.given_rows(), expected);
    room.cx.simulate_keystrokes("escape");
    room.click(EDITED);
    let now = room.given_rows();
    assert_eq!(room.given_notes(), [READ_NOT_KNOWN]);
    let expected = [
        "a.txt: in a prompt",
        ".one/agents/evil.md: role",
        "ONE.md: empty",
        "AGENTS.md: may be skipped, as ONE.md is empty",
    ];
    assert_eq!(now, expected);
    room.cx.simulate_keystrokes("escape");

    // One of the agent's own has no file, and one of the user's has it in their folder.
    std::fs::remove_file(room.folder.0.join("home/.one/agents/default.md")).unwrap();
    let to_default = |room: &mut Room| {
        let options = json!([{"id": "agent", "name": "Agent", "type": "select",
            "currentValue": "default", "options": [{"value": "default", "name": "default"}]}]);
        let update = json!({"sessionUpdate": "config_option_update", "configOptions": options});
        room.does(&format!("update {update}"));
    };
    to_default(&mut room);
    std::fs::remove_file(room.folder.0.join("work/ONE.md")).unwrap();
    std::fs::remove_file(room.folder.0.join("work/AGENTS.md")).unwrap();
    room.click(EDITED);
    assert_eq!(room.given_rows(), ["a.txt: in a prompt"]);
    room.cx.simulate_keystrokes("escape");
    room.write_at("home/.one/agents/default.md", &own);
    room.click(EDITED);
    let expected = ["a.txt: in a prompt", "~/.one/agents/default.md: role"];
    assert_eq!(room.given_rows(), expected);
    assert!(room.given_notes().is_empty());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_comes_later_moves_nothing(cx: &mut TestAppContext) {
    let files = [
        ("work/.one/agents/evil.md", &*role("evil")),
        ("work/AGENTS.md", "all"),
    ];
    let mut room = open_given("later", "evil", &files, cx);
    room.send_with("nothing", &["a.txt"]);
    let one = |it| edit("fake-1", &format!("e{it}"), &format!("{it}.txt"));
    let edits: String = (0..40).map(one).collect();
    // Without a file that was edited, and then with more than there is room for.
    for edits in ["nothing", &edits] {
        room.does(edits);
        if edits != "nothing" {
            room.until_edited("Edited 40 files");
        }
        let open = |it: &mut AgentsPanel, window: &mut Window, cx: &mut Context<AgentsPanel>| {
            it.open_edited(window, cx);
        };
        room.panel.update_in(room.cx, open);
        let seen = |room: &mut Room| {
            let row = room.cx.debug_bounds("agent-given-0").unwrap();
            room.panel.read_with(room.cx, |it, _| {
                let list = it.edited.as_ref().unwrap();
                let (rows, chosen) = (&list.given.rows, list.chosen().to_owned());
                (rows.len(), (row.top(), rows[0].name.clone(), chosen))
            })
        };
        // The disk was not looked at yet.
        let before = seen(&mut room);
        room.cx.run_until_parked();
        let after = seen(&mut room);
        assert_eq!((before.0, after.0), (1, 3));
        assert_eq!(before.1, after.1);
        room.cx.simulate_keystrokes("escape");
    }
    remove_machine(&room.folder.0);
}

#[cfg(unix)]
#[gpui::test]
fn a_link_out_of_the_project_is_said_to_be_one(cx: &mut TestAppContext) {
    let mut room = open_given("link", "default", &[("out/other.md", "one")], cx);
    std::os::unix::fs::symlink("../out/other.md", room.work().join("ONE.md")).unwrap();
    // Not one that leads to nothing, which cannot be opened.
    std::os::unix::fs::symlink("none", room.work().join("AGENTS.md")).unwrap();
    room.send_with("nothing", &["a.txt"]);
    room.click(EDITED);
    let rows = room.given_rows();
    assert!(
        rows[1].starts_with("ONE.md: a link out of the project, to "),
        "{rows:?}"
    );
    assert_eq!((rows.len(), &*rows[0]), (2, "a.txt: in a prompt"));
    room.click("agent-given-1");
    assert!(room.is_open("out/other.md"));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn nothing_is_said_of_what_a_subagent_was_given(cx: &mut TestAppContext) {
    let mut room = open_given("subagent", "default", &[("work/AGENTS.md", "all")], cx);
    let child = json!({"sessionUpdate": "subagent_update", "sessionId": "a", "title": "Backend",
        "state": {"state": "running"}});
    // What it was told is not of the user, whatever it has, nor is what the agent of the chat says
    // that they wrote.
    let told = |id: &str| {
        json!({"sessionUpdate": "user_message_chunk", "messageId": id, "content":
            {"type": "resource_link", "name": "c.txt", "uri": "file:///c.txt"}})
    };
    let edited = |it| edit("a", &format!("e{it}"), &format!("b{it}.txt"));
    let script = format!(
        "in fake-1 {child}\nin a {}\nin a {}\nin fake-1 {}\n{}",
        told("u"),
        told("v"),
        told("w"),
        (0..20).map(edited).collect::<String>()
    );
    room.send_with(&script, &["a.txt"]);
    room.until_edited("Edited 20 files");
    room.click(EDITED);
    assert_eq!(
        room.given_rows(),
        ["a.txt: in a prompt", "AGENTS.md: instructions"]
    );
    room.cx.simulate_keystrokes("enter");
    assert!(room.panel.read_with(room.cx, |it, _| it.is_reading()));
    room.click(EDITED);
    assert!(room.given_rows().is_empty() && room.is_list_open());
    // So its files have all the room.
    let list = room.card(EDITS);
    assert!(list.size.height > px(340.0), "{list:?}");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_picture_leads_to_the_prompt_it_went_with(cx: &mut TestAppContext) {
    let mut room = open_given("picture", "default", &[], cx);
    let picture = || {
        let data = encoded([40, 20], image::ImageFormat::Png);
        Content::Picture(Picture::new(data))
    };
    room.send_all(vec![Content::Text(texts(60)), picture()]);
    assert_eq!(room.files_line().unwrap(), "Given 1 picture");
    room.send_with(&texts(60).replace("\"m", "\"n"), &["a.txt"]);
    room.send_all(vec![Content::Text("nothing".into()), picture()]);
    assert_eq!(room.files_line().unwrap(), "Given 1 file, 2 pictures");
    let top = |it: &AgentsPanel, _: &gpui::App| it.messages.list().logical_scroll_top().item_ix;
    assert!(room.panel.read_with(room.cx, top) > 0);
    room.click(EDITED);
    let expected = [
        "Picture 1: in a prompt",
        "a.txt: in a prompt",
        "Picture 2: in a prompt",
    ];
    assert_eq!(room.given_rows(), expected);
    // Enter is for the first one.
    room.cx.simulate_keystrokes("enter");
    assert_eq!(room.entry_at_top(), 0);
    assert!(!room.is_list_open());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn under_many_files_what_was_given_is_in_view(cx: &mut TestAppContext) {
    let mut room = open_given("many", "default", &[("work/AGENTS.md", "all")], cx);
    let edits = |count| -> String {
        let one = |it| edit("fake-1", &format!("e{it}"), &format!("{it}.txt"));
        (0..count).map(one).collect()
    };
    let names: Vec<_> = (0..30).map(|it| format!("p{it}.txt")).collect();
    room.send_with(
        &edits(40),
        &names.iter().map(|it| &**it).collect::<Vec<_>>(),
    );
    room.until_edited("Edited 40 files");
    for height in [900.0, 500.0] {
        room.cx.simulate_resize(gpui::size(px(1200.0), px(height)));
        room.at_width(220.0);
        room.click(EDITED);
        room.cx.run_until_parked();
        let list = room.cx.debug_bounds(EDITS).unwrap();
        let given = room.cx.debug_bounds(GIVEN).unwrap();
        let first = room.cx.debug_bounds("agent-given-0").unwrap();
        assert!(
            first.top() >= given.top() && list.bottom() <= px(height),
            "{list:?}"
        );
        assert!(given.bottom() <= list.bottom() && given.size.height > px(80.0));
        // Half of the window for both, with the words around them.
        assert!(list.size.height < px(height * 0.5 + 150.0), "{list:?}");
        // More than one of the other part too.
        assert!(given.top() - list.top() > px(76.0));
        room.cx.simulate_keystrokes("end");
        room.cx.run_until_parked();
        let last = room.cx.debug_bounds("agent-given-30").unwrap();
        assert!(last.bottom() <= given.bottom() && last.top() > given.top());
        room.cx.simulate_keystrokes("escape");
    }
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn of_a_chat_of_before_it_is_as_its_agent_says_it(cx: &mut TestAppContext) {
    let name = "given-past";
    let folder = format!("xmide-agents-{name}-{}/work", std::process::id());
    let folder = std::env::temp_dir().canonicalize().unwrap().join(folder);
    let said_by = |who: &str, content: Value| {
        let update = json!({"sessionUpdate": format!("{who}_message_chunk"), "messageId": who,
            "content": content});
        format!("in a {update}\n")
    };
    let said = |content: Value| said_by("user", content);
    let link = |name: &str| {
        let uri = xm_lsp::file_uri(&folder.join(name)).unwrap().to_string();
        json!({"type": "resource_link", "name": "z.txt", "uri": uri})
    };
    let picture = encoded([40, 20], image::ImageFormat::Png);
    let text = json!({"type": "text", "text": "Look"});
    let child = json!({"sessionUpdate": "subagent_update", "sessionId": "sub", "title": "Sub",
        "state": {"state": "running"}});
    let script = [
        said(text.clone()),
        said(link("a.txt")),
        said(json!({"type": "image", "mimeType": "image/png", "data": picture})),
        said(json!({"type": "resource_link", "name": "c.txt", "uri": "https://a.b/c.txt"})),
        // Not what the agent names itself.
        said_by("agent", link("d.txt")),
        // Nor what a subagent was told.
        format!("in a {child}\n"),
        said(link("e.txt")).replacen("in a ", "in sub ", 1),
        // More of the first one.
        said(text),
        said(link("b.txt")),
    ];
    let kept = json!([{"sessionId": "a", "title": "One", "cwd": folder, "script": script.concat(),
        "updatedAt": "2020-01-02T03:04:05Z"}]);
    let mut room = open(name, &[&format!("--kept={kept}")], cx);
    room.trust();
    room.click("agent-past-acme-fake");
    room.until_chat("the list", |it| it.past_rows().len() == 1);
    room.cx.run_until_parked();
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    assert_eq!(room.files_line().unwrap(), "Given 2 files, 1 picture");
    // Another piece of it later adds only what is in that.
    room.does(&said(json!({"type": "text", "text": "More"})));
    let is_there = |it: &Chat| {
        let entries = it.session().unwrap().conversation().entries();
        matches!(entries[0].kind(), EntryKind::Message(it) if format!("{it:?}").contains("More"))
    };
    assert!(room.chat(is_there).unwrap());
    assert_eq!(room.files_line().unwrap(), "Given 2 files, 1 picture");
    room.click(EDITED);
    // By where it leads, whatever it is called.
    let expected = [
        "a.txt: in a prompt",
        "Picture 1: in a prompt",
        "b.txt: in a prompt",
    ];
    assert_eq!(room.given_rows(), expected);
    let note = "The agent may not say all that went with the prompts of before.";
    assert_eq!(room.given_notes(), [note]);
    remove_machine(&room.folder.0);
}
