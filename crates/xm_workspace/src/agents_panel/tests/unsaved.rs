//! Files with unsaved changes before a prompt, and while the agent works (`agent_unsaved.rs`,
//! `disk_changes.rs`).

use xm_settings::{Settings, SettingsRegistry};

use super::*;
use crate::disk_changes::Differs;

const KEY: &str = "agents.unsaved_files";

/// A chat in a window whose settings are read from a file, which says `settings`.
fn open_with<'a>(name: &str, settings: &str, cx: &'a mut TestAppContext) -> (Room<'a>, TestFolder) {
    let home = TestFolder::new(&format!("agents-{name}-settings"), &["settings.toml"]);
    let file = home.0.join("settings.toml");
    std::fs::write(&file, settings).unwrap();
    let mut registry = SettingsRegistry::default();
    crate::register_agent_settings(&mut registry).unwrap();
    crate::register_auto_save_settings(&mut registry).unwrap();
    cx.update(|cx| crate::init_settings(registry, Some(file), cx));
    (open_chat(name, &[], cx), home)
}

impl Room<'_> {
    /// Makes a file of the folder, opens it, and types in it.
    fn edit(&mut self, name: &str, typed: &str) -> PathBuf {
        let path = self.work().join(name);
        if !path.exists() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "old\n").unwrap();
        }
        self.open(&path);
        self.type_in(&path, typed);
        path
    }

    fn open(&mut self, path: &Path) {
        self.workspace
            .update_in(self.cx, |it, window, cx| it.open_file(path, window, cx));
        self.cx.run_until_parked();
        self.go_to_prompt();
    }

    fn go_to_prompt(&mut self) {
        self.panel.update_in(self.cx, |it, window, cx| {
            window.focus(&it.prompt.focus_handle(cx));
        });
    }

    fn type_in(&mut self, path: &Path, typed: &str) {
        let document = self
            .workspace
            .read_with(self.cx, |it, cx| it.document_of(path, cx).unwrap());
        document.update(self.cx, |it, cx| it.replace(&[(0..0, typed)], cx));
        self.cx.run_until_parked();
    }

    /// The text that the tabs of a file show, and whether it has unsaved changes.
    fn text_of(&mut self, path: &Path) -> (String, bool) {
        self.workspace.read_with(self.cx, |it, cx| {
            let document = it.document_of(path, cx).unwrap();
            let document = document.read(cx);
            (document.buffer().text(), document.is_modified())
        })
    }

    /// The files that the user is asked about.
    fn unsaved_asked(&mut self) -> Vec<String> {
        self.cx.run_until_parked();
        let shown = self
            .panel
            .read_with(self.cx, |it, cx| it.unsaved_shown(cx).0);
        shown.iter().map(ToString::to_string).collect()
    }

    fn not_sent(&mut self) -> Option<String> {
        self.panel
            .read_with(self.cx, |it, cx| it.unsaved_shown(cx).1)
    }

    fn prompts(&mut self) -> usize {
        let entries = self.chat(|it| {
            let entries = it.session().unwrap().conversation().entries().iter();
            let is_prompt = |it: &&xm_agents::Entry| {
                matches!(it.kind(), xm_agents::EntryKind::Message(message)
                    if message.kind == xm_agents::MessageKind::User)
            };
            entries.filter(is_prompt).count()
        });
        entries.unwrap()
    }

    fn setting(&mut self) -> String {
        self.cx.update(|_, cx| {
            let settings = Settings::global(cx).unwrap();
            settings.read(cx).get::<String>(KEY, None).unwrap()
        })
    }

    /// The watcher looks at the files, until `path` has this text here.
    fn until_shown(&mut self, path: &Path, text: &str) {
        let (workspace, path) = (self.workspace.clone(), path.to_path_buf());
        wait_until(&workspace, text, self.cx, &|cx| {
            workspace.update_in(cx, |it, window, cx| it.check_open_files(window, cx));
            cx.run_until_parked();
            workspace.read_with(cx, |it, cx| {
                let document = it.document_of(&path, cx).unwrap();
                document.read(cx).buffer().text() == text
            })
        });
    }
}

fn on_disk(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[gpui::test]
fn unsaved_files_of_the_folder_are_asked_about_before_a_prompt(cx: &mut TestAppContext) {
    let (mut room, _settings) = open_with("unsaved-ask", "", cx);
    // Of neither of these: one of another folder, and one that has no file.
    let outside = room.work().parent().unwrap().join("outside.txt");
    std::fs::write(&outside, "old\n").unwrap();
    room.open(&outside);
    room.type_in(&outside, "mine ");
    room.workspace
        .update_in(room.cx, |it, window, cx| it.open_untitled_tab(window, cx));
    room.cx.simulate_input("typed");
    room.go_to_prompt();
    room.run("say one");
    assert_eq!(room.unsaved_asked(), [""; 0]);
    assert_eq!(room.prompts(), 1);

    // One of the folder by another way to it.
    #[cfg(unix)]
    let a = {
        let link = room.work().parent().unwrap().join("link");
        std::os::unix::fs::symlink(room.work(), &link).unwrap();
        link.join("a.txt")
    };
    #[cfg(not(unix))]
    let a = room.work().join("a.txt");
    room.open(&a);
    room.type_in(&a, "mine");
    let b = room.edit("in/b.txt", "mine ");
    room.send("say two");
    assert_eq!(room.unsaved_asked(), ["a.txt", "in/b.txt"]);
    assert!(room.cx.debug_bounds("agent-unsaved").is_some());
    // It takes nothing of what is typed, and Enter does not answer it.
    room.send(" and more");
    assert_eq!(room.unsaved_asked().len(), 2);
    assert_eq!(room.written(), "say two and more");
    assert_eq!((room.prompts(), on_disk(&b)), (1, "old\n".into()));
    room.click("agent-unsaved-cancel");
    assert_eq!(room.unsaved_asked(), [""; 0]);
    assert_eq!(room.written(), "say two and more");

    room.cx.simulate_keystrokes("enter");
    room.click("agent-unsaved-save");
    room.until(ChatState::Ready);
    assert_eq!(
        (on_disk(&a), on_disk(&b)),
        ("mine".into(), "mine old\n".into())
    );
    assert_eq!((room.prompts(), room.written()), (2, String::new()));
    assert_eq!(on_disk(&outside), "old\n");
    assert_eq!(
        (room.unsaved_asked().len(), room.setting()),
        (0, "ask".into())
    );

    // As it is, once.
    room.type_in(&b, "more ");
    room.send("say three");
    room.click("agent-unsaved-send");
    room.until(ChatState::Ready);
    assert_eq!((room.prompts(), on_disk(&b)), (3, "mine old\n".into()));

    // Another file has changes since the question: it was not asked about.
    room.send("say four");
    let c = room.edit("c.txt", "mine ");
    room.click("agent-unsaved-save");
    assert_eq!(room.unsaved_asked(), ["in/b.txt", "c.txt"]);
    assert_eq!((room.prompts(), on_disk(&c)), (3, "old\n".into()));
    // The chat is left, and another does not have the question.
    room.click("agent-leave");
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    assert_eq!(room.unsaved_asked(), [""; 0]);
    assert_eq!(on_disk(&c), "old\n");
}

#[gpui::test]
fn the_answer_about_unsaved_files_can_be_remembered(cx: &mut TestAppContext) {
    let (mut room, home) = open_with("unsaved-remember", "", cx);
    let a = room.edit("a.txt", "one ");
    room.send("say one");
    room.click("agent-unsaved-remember");
    room.click("agent-unsaved-save");
    room.until(ChatState::Ready);
    assert_eq!((room.prompts(), room.setting()), (1, "save".into()));
    let written = on_disk(&home.0.join("settings.toml"));
    assert!(written.contains("save"), "{written}");

    room.type_in(&a, "two ");
    room.run("say two");
    assert_eq!((room.prompts(), on_disk(&a)), (2, "two one ".into()));

    // One that cannot be written: nothing is sent, and it is said.
    let b = room.edit("in/b.txt", "mine ");
    std::fs::remove_dir_all(b.parent().unwrap()).unwrap();
    // Gone from disk, it is not put back for a prompt.
    room.run("say three");
    assert_eq!((room.prompts(), b.exists()), (3, false));
    std::fs::create_dir_all(&b).unwrap();
    room.send("say four");
    // The folder that is there now is taken for a change of the file.
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.cx.simulate_prompt_answer("Keep My Changes");
    room.cx.run_until_parked();
    assert_eq!(room.not_sent().unwrap(), "Not sent: in/b.txt is not saved.");
    assert_eq!((room.prompts(), room.written()), (3, "say four".into()));

    // The other answer.
    room.cx.update(|_, cx| {
        let settings = Settings::global(cx).unwrap();
        let value = xm_settings::Value::Text("send".into());
        settings
            .update(cx, |it, cx| it.set(KEY, Some(&value), None, cx))
            .unwrap();
    });
    room.cx.simulate_keystrokes("enter");
    room.until(ChatState::Ready);
    assert_eq!((room.prompts(), room.written()), (4, String::new()));
}

#[gpui::test]
fn what_the_agent_writes_is_read_again_and_never_lost(cx: &mut TestAppContext) {
    let settings = "agents.unsaved_files = 'save'\nfiles.auto_save = 'after_delay'\n";
    let (mut room, _settings) = open_with("unsaved-works", settings, cx);
    let clean: Vec<_> = (0..12)
        .map(|at| room.edit(&format!("{at}.txt"), ""))
        .collect();
    let a = room.edit("a.txt", "mine ");
    // Saved before; the user goes on in it while the agent works.
    room.send("write a.txt first of the agent\\n\nhold");
    room.until(ChatState::Working);
    let theirs = "first of the agent\n";
    room.until_shown(&a, theirs);
    assert_eq!(room.text_of(&a), (theirs.into(), false));
    let mine = (format!("typed {theirs}"), true);
    let all: String = (0..12)
        .map(|at| format!("write {at}.txt all {at}\n"))
        .collect();
    room.click("agent-stop");
    room.until(ChatState::Ready);

    // The agent writes it again, and many more.
    std::fs::write(&a, "second of the agent\n").unwrap();
    room.type_in(&a, "typed ");
    room.go_to_prompt();
    room.send(&all);
    // It is seen when it is to be saved for the prompt: the user is asked, and nothing is sent.
    let asks = |cx: &mut VisualTestContext| cx.has_pending_prompt();
    wait_until(&room.workspace, "the question", room.cx, &asks);
    assert_eq!(on_disk(&a), "second of the agent\n");
    let sent = room.prompts();
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.cx.simulate_prompt_answer("Decide Later");
    room.cx.run_until_parked();
    assert_eq!((room.prompts(), room.text_of(&a)), (sent, mine.clone()));
    assert_eq!(room.written(), all.trim_end());
    assert_eq!(room.not_sent().unwrap(), "Not sent: a.txt is not saved.");

    // Known to have been changed, it is asked about in the panel, whatever the setting says.
    room.cx.simulate_keystrokes("enter");
    assert_eq!(room.unsaved_asked(), ["a.txt"]);
    let warnings = |room: &mut Room| room.panel.read_with(room.cx, |it, _| it.unsaved_warnings());
    let undecided = "changed on disk too: you are asked before it is saved";
    assert_eq!(warnings(&mut room), [undecided]);
    // Once they keep theirs, a save replaces the other.
    let decide = |differs, room: &mut Room| {
        room.workspace.update(room.cx, |it, cx| {
            let document = it.document_of(&a, cx).unwrap();
            it.file_of_document(&document, cx).unwrap().differs = Some(differs);
        });
        room.cx.simulate_keystrokes("enter");
        room.cx.run_until_parked();
    };
    decide(Differs::Kept, &mut room);
    let kept = "changed on disk too: saving replaces that";
    assert_eq!(warnings(&mut room), [kept]);
    decide(Differs::Undecided, &mut room);
    room.click("agent-unsaved-send");
    room.until(ChatState::Ready);
    assert_eq!(room.prompts(), sent + 1);
    for (at, path) in clean.iter().enumerate() {
        room.until_shown(path, &format!("all {at}"));
    }
    // Neither did auto save replace it, all this time.
    crate::tests::pass_time(5000, room.cx);
    assert_eq!(on_disk(&a), "second of the agent\n");
    assert_eq!(room.text_of(&a), mine);

    // Deleted or with another name, the texts are still here and are not put back.
    room.type_in(&clean[0], "typed ");
    room.type_in(&clean[1], "typed ");
    room.send("delete 0.txt\nrename 1.txt moved.txt\ndelete 2.txt");
    room.click("agent-unsaved-send");
    room.until(ChatState::Ready);
    crate::tests::pass_time(5000, room.cx);
    let is_there = |at: usize| clean[at].exists();
    assert_eq!([0, 1, 2].map(is_there), [false; 3]);
    assert_eq!(room.text_of(&clean[0]).0, "typed all 0");
    assert_eq!(room.text_of(&clean[2]), ("all 2".into(), false));
}

#[gpui::test]
fn a_question_about_unsaved_files_goes_with_the_trust_in_the_folder(cx: &mut TestAppContext) {
    let (mut room, _settings) = open_with("unsaved-trust", "", cx);
    for at in 0..9 {
        room.edit(&format!("{at}.txt"), "mine ");
    }
    room.send("say one");
    assert_eq!(room.unsaved_asked().len(), 9);
    let trusted = TrustedFolders::new(Some(&room.sessions.0));
    trusted.forget(&room.work()).unwrap();
    // Only the file says it: it is seen before the prompt is sent.
    room.click("agent-unsaved-send");
    room.until(ChatState::Over);
    assert_eq!(room.unsaved_asked(), [""; 0]);
    assert_eq!(room.written(), "say one");
    assert_eq!(on_disk(&room.work().join("0.txt")), "old\n");
}

#[gpui::test]
fn files_of_the_folder_that_are_open_in_another_window_count(cx: &mut TestAppContext) {
    let (mut room, _settings) = open_with("unsaved-windows", "", cx);
    let a = room.work().join("a.txt");
    let (other, cx) = crate::tests::open_new_window(room.cx);
    other.update_in(cx, |it, window, cx| it.open_file(&a, window, cx));
    cx.run_until_parked();
    let document = other.read_with(cx, |it, cx| it.document_of(&a, cx).unwrap());
    document.update(cx, |it, cx| it.replace(&[(0..0, "mine")], cx));
    cx.run_until_parked();
    room.go_to_prompt();
    // The keys of the room went with those that the other window came with.
    room.cx.simulate_input("say one");
    room.click("agent-send");
    assert_eq!(room.unsaved_asked(), ["a.txt"]);
    room.click("agent-unsaved-save");
    room.until(ChatState::Ready);
    assert_eq!((room.prompts(), on_disk(&a)), (1, "mine".into()));
}
