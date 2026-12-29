//! The files that the chat and its subagents edited, in the line over the conversation.

use super::*;
use crate::agents_panel::tests::plans::plan;

const EDITED: &str = "agent-edited";
const PLAN: &str = "agent-plan-line";

/// The line of a script with which the session `of` says this of a tool call.
fn call(of: &str, id: &str, kind: &str, status: &str, diffs: &[&str], places: &[&str]) -> String {
    let diffs = diffs
        .iter()
        .map(|path| json!({"type": "diff", "path": path, "oldText": "one\n", "newText": "two\n"}));
    let places = places.iter().map(|path| json!({"path": path}));
    let update = json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": id, "kind": kind,
        "status": status, "content": diffs.collect::<Value>(),
        "locations": places.collect::<Value>()});
    format!("in {of} {update}\n")
}

fn edit(of: &str, id: &str, path: &str) -> String {
    call(of, id, "edit", "completed", &[path], &[path])
}

impl Room<'_> {
    /// What the line says.
    fn edited(&mut self) -> Option<String> {
        self.cx.run_until_parked();
        self.chat(Chat::edited_in_words).flatten()
    }

    fn until_edited(&mut self, said: &str) {
        self.until_chat(said, |it| it.edited_in_words().as_deref() == Some(said));
        self.cx.run_until_parked();
    }

    /// The files, from the folder, with how many edits each had, of them unsure, and what is not as
    /// it should: `-` for one that is not there.
    fn edited_files(&mut self) -> Vec<String> {
        let work = self.work();
        let read = |it: &Chat| {
            let files = it.edited().iter().map(|it| {
                let path = it.path.strip_prefix(&work).unwrap_or(&it.path).display();
                let gone = if it.is_there { "" } else { " -" };
                format!("{path} {}/{}{gone}", it.edits, it.unsure)
            });
            files.collect()
        };
        self.chat(read).unwrap()
    }

    fn at_width(&mut self, width: f32) {
        self.workspace.update(self.cx, |it, cx| {
            it.secondary_dock.resize(px(width));
            cx.notify();
        });
        self.cx.run_until_parked();
    }
}

#[cfg(unix)]
#[gpui::test]
fn a_file_is_there_once_however_it_is_written(cx: &mut TestAppContext) {
    let mut room = open_chat("edited-once", &[], cx);
    let work = room.work();
    std::fs::create_dir(work.join("src")).unwrap();
    for file in ["src/Main.rs", "read.txt", "run.txt", "../out.txt"] {
        std::fs::write(work.join(file), "two\n").unwrap();
    }
    std::os::unix::fs::symlink("src", work.join("link")).unwrap();
    let whole = work.join("a.txt").display().to_string();
    room.does("nothing");
    assert!(room.edited().is_none() && !room.is_drawn(EDITED));
    // Where letters of another case are the same file it is that, and else one that is not there.
    let is_same = work.join("src/main.rs").exists();
    let own = |id, kind, status, diffs: &[&str], places: &[&str]| {
        call("fake-1", id, kind, status, diffs, places)
    };
    let script = [
        edit("fake-1", "1", "a.txt"),
        // Written in two ways in one call.
        own(
            "2",
            "edit",
            "completed",
            &[&whole, "src/../a.txt"],
            &["a.txt"],
        ),
        edit("fake-1", "3", "link/Main.rs"),
        edit("fake-1", "4", "src/main.rs"),
        // Its change was too large to be said.
        own("5", "edit", "completed", &[], &["src/Main.rs"]),
        // Moved, and deleted.
        own("6", "move", "completed", &[], &["old.txt", "a.txt"]),
        own("7", "delete", "completed", &[], &["link/gone.txt"]),
        own("8", "other", "completed", &["../out.txt"], &["read.txt"]),
        // Over a folder that is not there, as the agent reads that.
        edit("fake-1", "12", "none/../a.txt"),
        edit("fake-1", "13", "none/../run.txt"),
        // These edited nothing.
        own("9", "read", "completed", &[], &["read.txt"]),
        own("10", "execute", "completed", &[], &["run.txt"]),
        own("11", "edit", "failed", &["read.txt"], &["read.txt"]),
    ];
    room.does(&script.concat());
    let mut expected = vec![
        format!("{} 1/0", work.parent().unwrap().join("out.txt").display()),
        "a.txt 4/0".into(),
        "old.txt 1/0 -".into(),
        "run.txt 1/0".into(),
        format!("src/Main.rs {}/0", if is_same { 3 } else { 2 }),
        "src/gone.txt 1/0 -".into(),
    ];
    if !is_same {
        expected.push("src/main.rs 1/0 -".into());
    }
    let count = expected.len();
    room.until_edited(&format!("Edited {count} files"));
    assert_eq!(room.edited_files(), expected);

    // Failed after all.
    let failed = own("8", "other", "failed", &["../out.txt"], &[]);
    room.does(&failed);
    room.until_edited(&format!("Edited {} files", count - 1));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn one_that_was_cancelled_may_have_been_made(cx: &mut TestAppContext) {
    let mut room = open_chat("edited-cancelled", &[], cx);
    let begun = |id, path| call("fake-1", id, "edit", "in_progress", &[path], &[]);
    let script = edit("fake-1", "1", "b.txt") + &begun("2", "a.txt") + &begun("3", "b.txt");
    room.start_doing(&(script + "hold"));
    room.until_edited("Edited 1 file");
    room.until_chat("all of it", |it| {
        it.session().unwrap().conversation().entries().len() == 4
    });
    // Not finished is not edited.
    assert_eq!(room.edited_files(), ["b.txt 1/0 -"]);
    room.panel
        .update(room.cx, |it, cx| it.chat.update(cx, AgentChat::stop));
    room.until(ChatState::Ready);
    room.until_edited("Edited 1 file, maybe 2");
    assert_eq!(room.edited_files(), ["a.txt 1/1", "b.txt 2/1 -"]);
    // It was made, as the agent says then.
    room.does(&edit("fake-1", "2", "a.txt"));
    room.until_edited("Edited 2 files");

    remove_machine(&room.folder.0);
}

#[gpui::test]
fn it_is_beside_the_plan_and_whole_in_a_narrow_panel(cx: &mut TestAppContext) {
    let mut room = open_chat("edited-plan", &[], cx);
    let begun = call("fake-1", "9", "edit", "in_progress", &["z.txt"], &[]);
    let edits: String = (0..20)
        .map(|it| edit("fake-1", &format!("e{it}"), &format!("{it}.txt")))
        .collect();
    room.does(&(plan("xx>") + &edits + &begun + "stop cancelled"));
    room.until_edited("Edited 20 files, maybe 21");
    for width in [380.0, 220.0] {
        room.at_width(width);
        let [plan, edited, messages] = [PLAN, EDITED, "agent-messages"].map(|it| room.card(it));
        assert_eq!((plan.top(), plan.bottom()), (edited.top(), edited.bottom()));
        assert!(plan.right() <= edited.left() && edited.right() <= messages.right());
        // For "500 of 1000", and "Edited 20 files": what is cut is the rest.
        assert!(plan.size.width >= px(24.0 + 66.0), "{plan:?}");
        assert!(edited.size.width >= px(120.0), "{edited:?}");
    }
    // Without a plan it is there alone, on the right.
    room.does("say Nothing to plan.");
    assert!(!room.is_drawn_now(PLAN) && room.is_drawn_now(EDITED));
    let [edited, messages] = [EDITED, "agent-messages"].map(|it| room.card(it));
    assert_eq!(edited.right(), messages.right());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn the_only_one_that_failed_after_all_is_gone(cx: &mut TestAppContext) {
    let mut room = open_chat("edited-failed", &[], cx);
    room.does(&edit("fake-1", "1", "a.txt"));
    room.until_edited("Edited 1 file");
    room.does(&call("fake-1", "1", "edit", "failed", &["a.txt"], &[]));
    assert!(room.edited().is_none() && !room.is_drawn_now(EDITED));
}

/// How often a chat that is not read is drawn again for a call of a subagent alone, after its first
/// edit.
fn news_of(name: &str, line: &str, cx: &mut TestAppContext) -> usize {
    let mut room = open_chat(name, &[], cx);
    room.does(&(named("a", "a", "running") + &edit("a", "1", "a.txt")));
    room.until_edited("Edited 1 file");
    let entries = |it: &Chat| it.session().unwrap().conversation().entries().len();
    let had = room.chat(entries).unwrap();
    let end = json!({"sessionUpdate": "agent_message_chunk", "messageId": "m",
        "content": {"type": "text", "text": "x"}});
    room.start_doing(&format!(
        "say start\nstubborn\nhold\n{line}in a {end}\nhold"
    ));
    room.until_chat("the start", |it| entries(it) == had + 2);
    let news = Rc::new(Cell::new(0));
    let count = news.clone();
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, AgentChat::stop);
    room.cx.update(|_, cx| {
        cx.observe(&chat, move |_, _| count.set(count.get() + 1))
            .detach();
    });
    room.until_chat("the end", |it| it.length_of_subagents() > 0);
    room.cx.run_until_parked();
    remove_machine(&room.folder.0);
    news.get()
}

#[gpui::test]
fn what_edits_nothing_new_draws_nothing_again(cx: &mut TestAppContext) {
    let same = edit("a", "1", "a.txt") + &call("a", "2", "read", "completed", &[], &["b.txt"]);
    assert_eq!(news_of("edited-same", &same, cx), 0);
}

#[gpui::test]
fn another_edit_is_drawn(cx: &mut TestAppContext) {
    assert_eq!(news_of("edited-other", &edit("a", "2", "b.txt"), cx), 1);
}

#[gpui::test]
fn another_edit_of_the_same_file_is_drawn_at_once(cx: &mut TestAppContext) {
    assert_eq!(news_of("edited-again", &edit("a", "2", "a.txt"), cx), 1);
}

#[gpui::test]
fn it_is_said_that_there_can_be_more(cx: &mut TestAppContext) {
    let mut room = open_chat("edited-more", &[], cx);
    let paths: Vec<_> = (0..1001).map(|it| format!("f{it:04}")).collect();
    let paths: Vec<_> = paths.iter().map(String::as_str).collect();
    let begun = call("fake-1", "1", "edit", "in_progress", &[], &paths);
    // Of one subagent all are there, and of the chat not.
    let script = named("a", "Writer", "idle") + &edit("a", "1", "f0000") + &begun;
    room.does(&(script + "stop cancelled"));
    room.until_edited("Edited 1 file or more");
    room.go_to(0);
    assert_eq!(room.edited(), Some("Edited 1 file".into()));
    room.cx.simulate_keystrokes("escape");
    room.does(&call("a", "1", "edit", "failed", &[], &[]));
    room.until_edited("May have edited 1000 files or more");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn it_is_said_when_the_disk_does_not_answer(cx: &mut TestAppContext) {
    let mut room = open_chat("edited-late", &[], cx);
    room.does(&edit("fake-1", "1", "a.txt"));
    room.until_edited("Edited 1 file");
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, _| it.disk_is_silent());
    room.does(&edit("fake-1", "2", "b.txt"));
    assert_eq!(room.edited(), Some("Edited 1 file".into()));
    room.cx.executor().advance_clock(Duration::from_secs(3));
    assert_eq!(room.edited(), Some("Edited 1 file or more".into()));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn those_of_a_chat_of_before_are_as_its_agent_says_them(cx: &mut TestAppContext) {
    let name = "edited-past";
    let folder = format!("xmide-agents-{name}-{}/work", std::process::id());
    let folder = std::env::temp_dir().canonicalize().unwrap().join(folder);
    let script = edit("a", "1", "a.txt") + &call("a", "2", "edit", "pending", &["b.txt"], &[]);
    let kept = json!([{"sessionId": "a", "title": "One", "cwd": folder, "script": script,
        "updatedAt": "2020-01-02T03:04:05Z"}]);
    let mut room = open(name, &[&format!("--kept={kept}")], cx);
    room.trust();
    room.click("agent-past-acme-fake");
    room.until_chat("the list", |it| it.past_rows().len() == 1);
    room.cx.run_until_parked();
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    // One that never ended was cut off.
    room.until_edited("Edited 1 file, maybe 2");
    remove_machine(&room.folder.0);
}
