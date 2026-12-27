//! The files of the project in the list over the prompt, and those that go with it.

use serde_json::json;
use xm_agents::{Content, EntryKind};
use xm_text::Selection;

use super::*;

const HALF_SECOND: Duration = Duration::from_millis(500);

/// A chat in a folder with these files, which the index has. Two tests must not have the same name.
fn open_with<'a>(name: &str, files: &[&str], cx: &'a mut TestAppContext) -> Room<'a> {
    let mut room = open_chat(&format!("files-{name}"), &[], cx);
    for file in files {
        room.make(file);
    }
    room.until_listed(files, true);
    room
}

impl Room<'_> {
    fn make(&mut self, name: &str) {
        let path = self.work().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "old\n").unwrap();
    }

    /// Waits until the index has all of these, or none.
    fn until_listed(&mut self, files: &[&str], are_there: bool) {
        let workspace = self.workspace.clone();
        wait_until(&self.workspace, "the index", self.cx, &|cx| {
            let all = workspace.read_with(cx, |it, _| it.file_index.as_ref().unwrap().files());
            let has = |file: &&str| all.iter().any(|it| it == file);
            files.iter().all(|it| has(it) == are_there)
        });
        self.cx.executor().advance_clock(HALF_SECOND);
        self.cx.run_until_parked();
    }

    /// The files in the list, with the one that Enter writes in brackets.
    fn files_offered(&mut self) -> String {
        self.cx.run_until_parked();
        let is_drawn = self.cx.debug_bounds("agent-commands").is_some();
        let offered = self.panel.read_with(self.cx, |it, _| it.commands.read());
        assert!(offered.is_empty() || is_drawn);
        offered
    }

    /// Writes this in place of all there is, and returns what is offered.
    fn write_file(&mut self, text: &str) -> String {
        self.press_keys("cmd-a backspace");
        self.cx.simulate_input(text);
        self.files_offered()
    }

    fn press_keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
        self.cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
    }

    /// The files that are seen to go with the prompt.
    fn going(&mut self) -> String {
        self.cx.run_until_parked();
        let names = self
            .panel
            .read_with(self.cx, |it, _| it.files.names.join("|"));
        let is_drawn = self.cx.debug_bounds("agent-files").is_some();
        assert!(names.is_empty() || is_drawn);
        names
    }

    /// What the last prompt that was sent has, but for its text: each name, and where it is.
    fn links_sent(&mut self) -> Vec<(String, String)> {
        let sent = self.chat(|it| {
            let entries = it.session().unwrap().conversation().entries();
            let mut sent = entries.iter().rev().filter_map(|it| match it.kind() {
                EntryKind::Message(it) if it.sent => Some(it.content.clone()),
                _ => None,
            });
            sent.next().unwrap()
        });
        let links = sent.unwrap().into_iter().filter_map(|it| match it {
            Content::Link { name, uri } => Some((name, uri)),
            _ => None,
        });
        links.collect()
    }

    fn why_not_sent(&mut self) -> String {
        self.cx.run_until_parked();
        let shown = self
            .panel
            .read_with(self.cx, |it, cx| it.unsaved_shown(cx).1);
        shown.unwrap_or_default()
    }
}

#[gpui::test]
fn a_file_is_written_by_enter_and_goes_with_the_prompt(cx: &mut TestAppContext) {
    let files = ["src/main.rs", "src/deep/main.rs", "my notes.md"];
    let mut room = open_with("written", &files, cx);
    assert_eq!(room.write_file("main"), "");
    assert_eq!(
        room.write_file("links @smain"),
        "[src/main.rs] src/deep/main.rs"
    );
    room.press_keys("down");
    assert_eq!(room.files_offered(), "src/main.rs [src/deep/main.rs]");
    // Who types on means what they type.
    room.press_keys("r");
    assert_eq!(room.files_offered(), "[src/main.rs] src/deep/main.rs");
    assert_eq!(room.going(), "");
    // Enter writes it and sends nothing, held on neither.
    room.cx.simulate_keystrokes("enter enter");
    room.press_keys("enter");
    assert_eq!(room.written(), "links @src/main.rs ");
    assert_eq!(
        (room.files_offered(), room.going()),
        ("".into(), "src/main.rs".into())
    );

    // One with a space is in quotes, and the same twice goes once.
    room.cx.simulate_input("@mynotes");
    assert_eq!(room.files_offered(), "[my notes.md]");
    room.press_keys("tab");
    room.cx.simulate_input("@src/main.rs");
    // It is written already: Enter sends.
    assert_eq!(room.files_offered(), "[src/main.rs] src/deep/main.rs");
    assert_eq!(room.going(), "src/main.rs|my notes.md");
    let text = "links @src/main.rs @\"my notes.md\" @src/main.rs";
    assert_eq!(room.written(), text);
    room.press_keys("enter");
    room.until(ChatState::Ready);
    assert_eq!(
        (room.written(), room.going()),
        (String::new(), String::new())
    );
    let folder = format!("file://{}", room.work().display());
    let links = [
        ("src/main.rs", format!("{folder}/src/main.rs")),
        ("my notes.md", format!("{folder}/my%20notes.md")),
    ];
    assert_eq!(
        room.links_sent(),
        links.map(|(name, uri)| (name.to_owned(), uri))
    );
    // That is what the conversation says.
    let said = room.copy_all();
    let shown = format!("{text}\n\nSent with it: src/main.rs\n\nSent with it: my notes.md");
    assert!(said.starts_with(&shown), "{said}");
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn the_agent_gets_the_links_and_may_say_them_back(cx: &mut TestAppContext) {
    let mut room = open_with("said-back", &["src/main.rs"], cx);
    let uri = format!("file://{}/src/main.rs", room.work().display());
    let link = |uri: &str| {
        let content = json!({"type": "resource_link", "name": "src/main.rs", "uri": uri});
        json!({"sessionUpdate": "user_message_chunk", "content": content})
    };
    // Another, as in a conversation that was loaded, is shown by where it leads.
    let script = format!(
        "update {}\nupdate {}\nlinks\nsee @src/main.rs.",
        link(&uri),
        link("[a](file:///other)")
    );
    room.panel.update(room.cx, |it, cx| {
        let document = it.prompt.read(cx).document().clone();
        document.update(cx, |it, cx| it.reload(&script, cx));
    });
    assert_eq!(room.going(), "src/main.rs");
    room.press_keys("enter");
    room.until(ChatState::Ready);
    let said = room.copy_all();
    let got = said.rsplit("\n\n").next().unwrap();
    let is_there = |it: &str| got.contains(&format!("\"{it}\""));
    let all = ["resource_link", "src/main.rs", &uri];
    assert!(all.into_iter().all(is_there), "{said}");
    assert_eq!(said.matches("[Link to ").count(), 1, "{said}");
    assert!(said.contains("[Link to [a](file:///other)]"), "{said}");
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_goes_is_what_the_text_says(cx: &mut TestAppContext) {
    let mut room = open_with("text", &["src/main.rs", "b.rs"], cx);
    let none = [
        "me@b.rs",
        "x.com/@b.rs",
        "@types/zzz",
        "@Component x",
        "@ b.rs",
        "@b.rs.bak",
        "@b.rs-1",
        "@b.rs~",
    ];
    for text in none {
        room.write_file(text);
        assert_eq!(room.going(), "", "{text}");
    }
    // In quotes of any kind, or with the line after it.
    for text in [
        "`@b.rs`",
        "\u{201c}@b.rs\u{201d}",
        "\u{bf}@b.rs?",
        "**@b.rs**",
        "@b.rs:12",
        "@b.rs's",
        "(@b.rs\u{2026})",
        "@b.rs...",
    ] {
        room.write_file(text);
        assert_eq!(room.going(), "b.rs", "{text}");
    }
    room.write_file("fix @src/main.rs, not (@b.rs)");
    assert_eq!(room.going(), "src/main.rs|b.rs");
    // A letter less is another name, and undo has it again.
    room.press_keys("left left backspace");
    assert_eq!(room.going(), "src/main.rs");
    room.press_keys("cmd-z");
    assert_eq!(room.going(), "src/main.rs|b.rs");
    // Without its sign it is a word as any other.
    room.press_keys("home right right right right delete");
    assert_eq!(room.written(), "fix src/main.rs, not (@b.rs)");
    assert_eq!(room.going(), "b.rs");
    // An address at the end is sent as it is.
    room.write_file("mail me@b.rs");
    room.press_keys("enter");
    room.until(ChatState::Ready);
    assert_eq!(
        (room.written(), room.links_sent()),
        (String::new(), Vec::new())
    );
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn ignored_files_are_not_offered_and_those_that_lead_out_not_sent(cx: &mut TestAppContext) {
    let mut room = open_with("ignored", &["zed.rs", "my\u{202e}zed.rs"], cx);
    let work = room.work();
    let out = room.folder.0.join("outside-zed.rs");
    std::fs::write(&out, "").unwrap();
    std::os::unix::fs::symlink(&out, work.join("zed-out.rs")).unwrap();
    std::fs::write(work.join(".gitignore"), "zed.env\n").unwrap();
    room.make("zed.env");
    room.workspace.update(room.cx, |it, _| {
        it.file_index.as_ref().unwrap().set_include_ignored(true);
    });
    room.until_listed(&["zed.env", "zed-out.rs"], true);
    // Also while Go to File has them.
    assert_eq!(room.write_file("see @zed"), "[zed.rs] zed-out.rs");
    let left_out = room
        .panel
        .read_with(room.cx, |it, _| it.commands.not_offered_files());
    assert_eq!(left_out, 1);
    assert_eq!(room.write_file("see @zed.env"), "");
    assert_eq!(room.going(), "");
    // One that leads out is not sent, and the user is told.
    room.write_file("see @zed-out.rs ");
    assert_eq!(room.going(), "zed-out.rs");
    room.press_keys("enter");
    let why = "Not sent: zed-out.rs leads out of the folder the agent works in.";
    assert_eq!(room.why_not_sent(), why);
    assert_eq!(room.written(), "see @zed-out.rs ");
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_file_that_is_gone_when_it_is_sent_is_told(cx: &mut TestAppContext) {
    let mut room = open_with("gone", &["src/main.rs", "b.rs"], cx);
    room.write_file("see @b.rs ");
    std::fs::rename(room.work().join("b.rs"), room.work().join("c.rs")).unwrap();
    room.until_listed(&["b.rs"], false);
    assert_eq!(room.going(), "b.rs");
    room.press_keys("enter");
    assert_eq!(room.why_not_sent(), "Not sent: b.rs is not there any more.");
    assert_eq!(room.written(), "see @b.rs ");
    // Once they write on, it is text.
    room.cx.simulate_input("x");
    assert_eq!(room.going(), "");
    room.press_keys("enter");
    room.until(ChatState::Ready);
    assert_eq!(
        (room.written(), room.links_sent()),
        (String::new(), Vec::new())
    );
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn the_list_stays_while_the_index_changes(cx: &mut TestAppContext) {
    let mut room = open_with("index", &["src/main.rs"], cx);
    assert_eq!(room.write_file("@main"), "[src/main.rs]");
    room.make("main.rs");
    room.until_listed(&["main.rs"], true);
    assert_eq!(room.files_offered(), "[src/main.rs]");
    room.cx.simulate_input(".");
    assert_eq!(room.files_offered(), "[main.rs] src/main.rs");

    // The list that comes once the files are listed is not what Enter was pressed for.
    room.press_keys("escape");
    assert_eq!(room.files_offered(), "");
    room.panel.update(room.cx, |it, cx| {
        it.commands.forget_files();
        cx.notify();
    });
    assert_eq!(room.write_file("@main"), "[main.rs] src/main.rs");
    let later = room.panel.update(room.cx, |it, cx| {
        let wanted = it.commands.wanted.as_mut().unwrap();
        wanted.1 = false;
        it.commands.forget_rows();
        it.find_files(cx);
        it.commands.is_looking
    });
    assert!(later);
    room.press_keys("enter");
    assert_eq!(room.written(), "@main");
    assert_eq!(room.files_offered(), "[main.rs] src/main.rs");
    room.press_keys("enter");
    assert_eq!(room.written(), "@main");
    room.cx.executor().advance_clock(HALF_SECOND);
    room.press_keys("enter");
    assert_eq!(room.written(), "@main.rs ");
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn escape_closes_the_list_of_files_until_the_name_is_deleted(cx: &mut TestAppContext) {
    let mut room = open_with("escape", &["src/main.rs"], cx);
    assert_eq!(room.write_file("see @ma"), "[src/main.rs]");
    room.press_keys("escape");
    room.cx.simulate_input("i");
    assert_eq!(room.files_offered(), "");
    // Another name has a list, and so has this one once it is deleted.
    room.cx.simulate_input(" @sr");
    assert_eq!(room.files_offered(), "[src/main.rs]");
    room.press_keys("escape backspace backspace");
    room.cx.simulate_input("s");
    assert_eq!(room.files_offered(), "[src/main.rs]");
    // Closed, Enter sends it as it is.
    room.press_keys("escape enter");
    room.until(ChatState::Ready);
    assert_eq!(
        (room.written(), room.links_sent()),
        (String::new(), Vec::new())
    );
    // What is after the cursor is not of a name that is not closed.
    room.write_file("@\" and more");
    room.press_keys("home right right");
    room.cx.simulate_input("ma");
    assert_eq!(room.files_offered(), "[src/main.rs]");
    room.press_keys("enter");
    assert_eq!(room.written(), "@src/main.rs and more");
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_file_with_unsaved_changes_is_asked_about_before_it_goes(cx: &mut TestAppContext) {
    let mut room = open_with("unsaved", &["b.rs"], cx);
    let path = room.work().join("b.rs");
    room.workspace
        .update_in(room.cx, |it, window, cx| it.open_file(&path, window, cx));
    room.cx.run_until_parked();
    let document = room
        .workspace
        .read_with(room.cx, |it, cx| it.document_of(&path, cx).unwrap());
    document.update(room.cx, |it, cx| it.replace(&[(0..0, "new ")], cx));
    room.click("agent-prompt");
    room.write_file("see @b.rs, please");
    room.press_keys("enter");
    let asked = room
        .panel
        .read_with(room.cx, |it, cx| it.unsaved_shown(cx).0);
    assert_eq!(asked, ["b.rs"]);
    assert_eq!(room.written(), "see @b.rs, please");
    // What goes is what is written when they answer.
    room.write_file("see b.rs, please");
    room.click("agent-unsaved-send");
    room.until(ChatState::Ready);
    assert_eq!(
        (room.written(), room.links_sent()),
        (String::new(), Vec::new())
    );
    room.write_file("see @b.rs, please");
    room.press_keys("enter");
    room.click("agent-unsaved-save");
    room.until(ChatState::Ready);
    assert_eq!(room.links_sent().len(), 1);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "new old\n");
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn the_files_of_another_folder_of_the_project_are_not_offered(cx: &mut TestAppContext) {
    let mut room = open_with("folders", &["zed.rs"], cx);
    let other = room.folder.0.canonicalize().unwrap().join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("zed-other.rs"), "").unwrap();
    room.workspace.update(room.cx, |it, _| {
        let index = it.file_index.as_ref().unwrap();
        index.set_folders(vec![other.clone()]);
    });
    let name = other.join("zed-other.rs").display().to_string();
    room.until_listed(&[&name], true);
    assert_eq!(room.write_file("@zed"), "[zed.rs]");
    room.write_file(&format!("@{name}"));
    assert_eq!(room.going(), "");
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn that_very_file_is_first_and_its_name_is_closed_by_enter(cx: &mut TestAppContext) {
    let mut room = open_with("very", &["a.rs", "lib/a.rs", "my notes.md"], cx);
    let other = room.work().join("lib/a.rs");
    room.workspace
        .update_in(room.cx, |it, window, cx| it.open_file(&other, window, cx));
    room.click("agent-prompt");
    // One that was opened before is the first of those that are as good.
    assert_eq!(room.write_file("@a.r"), "[lib/a.rs] a.rs");
    assert_eq!(room.write_file("@a.rs"), "[a.rs] lib/a.rs");
    // Not closed, it is no file yet.
    assert_eq!(room.write_file("@\"my notes.md"), "[my notes.md]");
    assert_eq!(room.going(), "");
    room.press_keys("enter");
    assert_eq!(room.written(), "@\"my notes.md\" ");
    assert_eq!(room.going(), "my notes.md");
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn the_list_does_not_wait_for_a_slow_disk(cx: &mut TestAppContext) {
    let mut room = open_with("slow", &["src/main.rs"], cx);
    crate::tests::use_slow_files(&room.workspace, &[], room.cx);
    assert_eq!(room.write_file("@main"), "[src/main.rs]");
    room.press_keys("enter");
    assert_eq!(room.written(), "@src/main.rs ");
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_file_that_comes_to_be_there_is_seen_to_go(cx: &mut TestAppContext) {
    let mut room = open_with("comes", &["b.rs"], cx);
    room.write_file("see @new.rs ");
    assert_eq!(room.going(), "");
    room.make("new.rs");
    room.until_listed(&["new.rs"], true);
    assert_eq!(room.going(), "new.rs");
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_prompt_whose_files_are_looked_for_does_not_go_to_another_chat(cx: &mut TestAppContext) {
    let mut room = open_with("another", &["b.rs"], cx);
    room.write_file("see @b.rs ");
    // So long that the other chat is ready before.
    crate::tests::use_slow_files(&room.workspace, &[], room.cx);
    room.press_keys("enter");
    room.workspace.update(room.cx, |it, _| {
        it.set_files(std::sync::Arc::new(xm_project::LocalFiles));
    });
    room.click("agent-leave");
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.cx.executor().advance_clock(HALF_SECOND * 4);
    room.cx.run_until_parked();
    assert_eq!(room.state(), Some(ChatState::Ready));
    assert_eq!(room.written(), "see @b.rs ");
    let entries = room.chat(|it| it.session().unwrap().conversation().entries().len());
    assert_eq!(entries, Some(0));
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_prompt_that_waits_for_the_disk_says_so(cx: &mut TestAppContext) {
    let files = ["a.rs", "b.rs", "c.rs", "d.rs", "e.rs", "f.rs"];
    let mut room = open_with("waits", &files, cx);
    let text = "see @a.rs @b.rs @c.rs @d.rs @e.rs @f.rs ";
    room.write_file(text);
    crate::tests::use_slow_files(&room.workspace, &[], room.cx);
    room.press_keys("enter");
    let is_said = |room: &mut Room| {
        room.cx.run_until_parked();
        room.panel
            .read_with(room.cx, |it, cx| it.is_looking_long(cx))
    };
    // Not at once: most disks are fast.
    assert!(!is_said(&mut room));
    room.cx.executor().advance_clock(Duration::from_millis(300));
    assert!(is_said(&mut room));
    assert!(room.cx.debug_bounds("agent-looking").is_some());
    // What was sent goes as it was, and what is written since stays.
    room.cx.simulate_input("and more");
    assert!(is_said(&mut room));
    room.cx.executor().advance_clock(HALF_SECOND * 4);
    assert!(!is_said(&mut room));
    room.until(ChatState::Ready);
    assert_eq!(room.links_sent().len(), files.len());
    assert_eq!(room.written(), format!("{text}and more"));
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn the_files_that_go_are_those_of_the_text_also_before_it_is_drawn(cx: &mut TestAppContext) {
    let mut room = open_with("undrawn", &["a.rs", "b.rs"], cx);
    room.write_file("see @a.rs ");
    room.panel.update_in(room.cx, |it, window, cx| {
        it.prompt.update(cx, |it, cx| {
            it.set_selections(Selection::new(0, 10).into(), cx);
            it.replace_selection("see @b.rs ", cx);
        });
        it.look_before_sending(None, window, cx);
    });
    room.cx.run_until_parked();
    room.until(ChatState::Ready);
    let names = room.links_sent().into_iter().map(|it| it.0);
    assert_eq!(names.collect::<Vec<_>>(), ["b.rs"]);
    crate::agents::tests::remove_machine(&room.folder.0);
}

/// The cursor that blinks has the panel drawn too, but it need not blink.
#[gpui::test]
fn the_panel_hears_of_the_index_by_itself(cx: &mut TestAppContext) {
    let home = TestFolder::new("agents-files-still-settings", &["settings.toml"]);
    let file = home.0.join("settings.toml");
    std::fs::write(&file, "editor.cursor_blink = false\n").unwrap();
    let mut registry = xm_settings::SettingsRegistry::default();
    xm_editor::register_settings(&mut registry).unwrap();
    crate::register_agent_settings(&mut registry).unwrap();
    cx.update(|cx| crate::init_settings(registry, Some(file), cx));
    let mut room = open_with("still", &["deep/in/b.rs"], cx);
    room.write_file("see @deep/in/new.rs ");
    room.cx.executor().advance_clock(HALF_SECOND * 4);
    assert_eq!(room.going(), "");
    room.make("deep/in/new.rs");
    room.until_listed(&["deep/in/new.rs"], true);
    assert_eq!(room.going(), "deep/in/new.rs");
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn send_is_in_view_in_a_low_window_with_many_files(cx: &mut TestAppContext) {
    let files: Vec<_> = (0..20).map(|it| format!("src/file_{it}.rs")).collect();
    let files: Vec<_> = files.iter().map(String::as_str).collect();
    let mut room = open_with("low", &files, cx);
    let text: Vec<_> = files.iter().map(|it| format!("see @{it}")).collect();
    room.panel.update(room.cx, |it, cx| {
        let document = it.prompt.read(cx).document().clone();
        document.update(cx, |it, cx| it.reload(&text.join("\n"), cx));
    });
    for height in [420.0, 900.0] {
        room.cx.simulate_resize(gpui::size(px(900.0), px(height)));
        assert_eq!(room.going().split('|').count(), 20);
        let send = room.cx.debug_bounds("agent-send").unwrap();
        assert!(send.bottom() <= px(height - 30.0), "{send:?}");
    }
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_prompt_that_waits_for_the_disk_outlives_its_window_and_can_be_stopped(
    cx: &mut TestAppContext,
) {
    let files = ["a.rs", "b.rs", "c.rs", "d.rs", "e.rs"];
    let mut room = open_with("outlives", &files, cx);
    let text = "@a.rs @b.rs @c.rs @d.rs @e.rs ";
    room.write_file(text);
    crate::tests::use_slow_files(&room.workspace, &[], room.cx);
    let wait = |room: &mut Room| {
        room.cx.executor().advance_clock(Duration::from_millis(300));
        room.cx.run_until_parked();
    };
    // Stopped, it does not go, also once the disk answers while the next one waits.
    room.press_keys("enter");
    wait(&mut room);
    room.click("agent-stop-looking");
    let panel = room.panel.clone();
    assert!(!panel.read_with(room.cx, |it, cx| it.is_looking_long(cx)));
    room.click("agent-prompt");
    room.write_file(&format!("next {text}"));
    room.press_keys("enter");
    (0..9).for_each(|_| wait(&mut room));
    room.until(ChatState::Ready);
    assert_eq!(room.written(), "");
    let all = room.copy_all();
    assert!(all.starts_with("next "), "{all}");
    assert_eq!(all.matches("Sent with it").count(), 5, "{all}");

    // The panel goes back to the main window while it waits.
    let dock = crate::activity_bar::PanelDock::Secondary;
    let workspace = room.workspace.clone();
    workspace.update_in(room.cx, |it, window, cx| it.pop_out_dock(dock, window, cx));
    room.cx.run_until_parked();
    let its = room.cx.update(|_, cx| *cx.windows().last().unwrap());
    let mut its = VisualTestContext::from_window(its, room.cx);
    room.panel.update(&mut its, |it, cx| {
        let document = it.prompt.read(cx).document().clone();
        document.update(cx, |it, cx| it.reload(text, cx));
    });
    room.panel.update_in(&mut its, |it, window, cx| {
        it.look_before_sending(None, window, cx);
    });
    its.run_until_parked();
    workspace.update_in(room.cx, |it, window, cx| it.put_dock_back(dock, window, cx));
    (0..9).for_each(|_| wait(&mut room));
    room.until(ChatState::Ready);
    assert_eq!(room.written(), "");
    assert_eq!(room.copy_all().matches("Sent with it").count(), 10);
    crate::agents::tests::remove_machine(&room.folder.0);
}
