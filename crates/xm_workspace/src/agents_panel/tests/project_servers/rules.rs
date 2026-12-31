//! The rules of a project by which an agent does not ask the user (`agent_chat/project_rules.rs`).

use super::*;
use crate::ProjectRules;

const TOLD: &str = "agent-rules";
const TWO: &str = r#"{"allow": ["Run(*)", "Edit"], "sandbox": {"auto": false}, "other": ["a"]}"#;

/// The agent `fake`, which counts those of `own.json`, and `other`, of which nothing is said.
fn open_ruled<'a>(name: &str, cx: &'a mut TestAppContext) -> Room<'a> {
    Memory::set(cx);
    let path = std::env::var("PATH").unwrap();
    let room = open_with_agents(name, cx, |it, cx| {
        let mut its = agent("fake", &[]);
        its.reads_mcp_json = Some(false);
        its.project_rules = vec![ProjectRules {
            file: "own.json".into(),
            rules: vec!["allow.*".into(), "sandbox.auto".into()],
            repository: true,
        }];
        it.pretend(its, found(), &path, cx);
        it.pretend(agent("other", &[]), found(), &path, cx);
    });
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.trust();
    room
}

impl Room<'_> {
    fn put_rules(&self, text: &str) {
        fs::write(self.work().join("own.json"), text).unwrap();
    }

    fn told_rules(&mut self) -> Option<String> {
        let told = self.chat(|it| it.rules_to_tell().map(|it| it.text.clone()));
        let told = told.flatten();
        assert_eq!(self.is_drawn_now(TOLD), told.is_some());
        told
    }

    /// In a new chat.
    fn told_at_start(&mut self) -> Option<String> {
        if self.chat(|_| ()).is_some() {
            self.leave_anyway();
        }
        self.start_at_once();
        self.told_rules()
    }
}

#[gpui::test]
fn the_rules_of_a_project_are_told_until_the_first_message(cx: &mut TestAppContext) {
    let mut room = open_ruled("rules", cx);
    room.put_rules(TWO);
    // Of an agent of which nothing is said there is nothing to tell.
    room.start_as("agent-acme-other");
    assert_eq!(room.told_rules(), None);

    let told = room.told_at_start().unwrap();
    let folder = "\u{201c}own.json\u{201d} of \u{201c}work\u{201d}";
    let expected = format!(
        "2 rules in {folder} can let The fake do things here without asking you. They are yours, from \
         when you told it not to ask again, or came with the project: look into the file if you are not \
         sure."
    );
    assert_eq!(told, expected);
    assert_eq!(room.asked_over(), None);
    room.click("agent-rules-open");
    room.cx.run_until_parked();
    let file = room.work().join("own.json");
    let open = |it: &Workspace, _: &App| it.open_files.iter().any(|it| it.path == file);
    assert!(room.workspace.read_with(room.cx, open));

    // Nothing was sent, so it is there again.
    assert!(room.told_at_start().is_some());
    room.run("say on");
    assert_eq!(room.told_rules(), None);
    // The user's own answers are written there too: they are not told.
    room.put_rules(&TWO.replace("Edit", "Read"));
    assert_eq!(room.told_at_start(), None);

    // It goes with the trust of the folder.
    let work = room.work();
    room.leave_anyway();
    room.cx.update(|_, cx| stop_trusting(work, cx));
    room.cx.run_until_parked();
    room.trust();
    assert!(room.told_at_start().is_some());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn rules_that_come_after_the_first_chat_are_not_told(cx: &mut TestAppContext) {
    let mut room = open_ruled("rules-none", cx);
    // One that takes nothing away is none.
    room.put_rules(r#"{"sandbox": {"auto": false}, "allow": []}"#);
    assert_eq!(room.told_at_start(), None);
    room.run("say on");
    room.put_rules(TWO);
    assert_eq!(room.told_at_start(), None);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn those_of_the_repository_and_what_cannot_be_read_are_told(cx: &mut TestAppContext) {
    let mut room = open_ruled("rules-above", cx);
    fs::create_dir(room.folder.0.join(".git")).unwrap();
    fs::write(
        room.folder.0.join("own.json"),
        r#"{"sandbox": {"auto": true}}"#,
    )
    .unwrap();
    let told = room.told_at_start().unwrap();
    assert!(
        told.starts_with("1 rule in ") && told.contains("It is yours, from"),
        "{told}"
    );
    room.put_rules("{hush");
    let told = room.told_at_start().unwrap();
    let unread = "\u{201c}own.json\u{201d} of \u{201c}work\u{201d} cannot be read: it is not JSON: line \
                  1 is not right. It can have rules that let The fake do things";
    assert!(told.contains("1 rule") && told.contains(unread), "{told}");
    assert!(!told.contains("hush"));
    // In a low window it is not read, so it is told later.
    room.leave_anyway();
    room.cx.simulate_resize(gpui::size(px(1200.0), px(200.0)));
    room.panel.clone().update_in(room.cx, |it, window, cx| {
        it.start(agent("fake", &[]).key, Aim::New, window, cx);
    });
    room.until(ChatState::Ready);
    assert!(room.told_rules().is_some());
    room.say("say on");
    room.cx.simulate_resize(gpui::size(px(1200.0), px(900.0)));
    assert!(room.told_at_start().is_some());
    remove_machine(&room.folder.0);
}
