//! The files that the chat and its subagents edited, in the line over the conversation and in its
//! list.

use std::ops::Range;

use super::*;
use crate::agents_panel::tests::plans::plan;

mod beside;
mod given;

const EDITED: &str = "agent-edited";
const EDITS: &str = "agent-edited-list";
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

/// So many entries, each a line of text.
fn texts(count: usize) -> String {
    let text = |it| {
        let update = json!({"sessionUpdate": "agent_message_chunk", "messageId": format!("m{it}"),
            "content": {"type": "text", "text": format!("Text {it}.")}});
        format!("update {update}\n")
    };
    (0..count).map(text).collect()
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

    /// The one that is chosen in the list, if that is open.
    fn chosen_file(&mut self) -> Option<String> {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, _| {
            let chosen = it.edited.as_ref()?.chosen().file_name()?;
            Some(chosen.to_string_lossy().into_owned())
        })
    }

    fn at_width(&mut self, width: f32) {
        self.workspace.update(self.cx, |it, cx| {
            it.secondary_dock.resize(px(width));
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    /// The entry that is at the top of what is seen.
    fn entry_at_top(&mut self) -> usize {
        self.panel.read_with(self.cx, |it, _| {
            let top = it.messages.list().logical_scroll_top().item_ix;
            it.messages.rows()[top].0
        })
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

    // Failed after all. And what is deleted by something else is seen when the list opens.
    let failed = own("8", "other", "failed", &["../out.txt"], &[]);
    room.does(&failed);
    room.until_edited(&format!("Edited {} files", count - 1));
    // One that was edited by a link stays where it was, without the link.
    std::fs::remove_file(work.join("a.txt")).unwrap();
    std::fs::remove_file(work.join("link")).unwrap();
    room.click(EDITED);
    let of_place = "agent-edited-place-0";
    assert!(room.is_drawn(of_place) && !room.is_drawn("agent-edited-place-2"));
    room.until_chat("that it is gone", |it| !it.edited()[0].is_there);
    expected.remove(0);
    expected[0] = "a.txt 4/0 -".into();
    assert_eq!(room.edited_files(), expected);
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

    let mut words = Vec::new();
    for (edits, unsure) in [(1, 0), (3, 0), (1, 1), (2, 2), (3, 1)] {
        words.push(crate::agents_panel::edited::edits_in_words(edits, unsure));
    }
    let expected = [
        "1 edit",
        "3 edits",
        "May not have been made",
        "2 edits, may not have been made",
        "3 edits, 1 may not have been made",
    ];
    assert_eq!(words, expected);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn those_of_subagents_are_in_it_and_lead_to_them(cx: &mut TestAppContext) {
    let mut room = open_chat("edited-subagents", &[], cx);
    let under = told(
        "a",
        "b",
        json!({"title": "Tests", "state": {"state": "idle"}}),
    );
    let script = [
        named("a", "Writer", "idle"),
        under,
        named("c", "Other", "idle"),
        edit("fake-1", "1", "a.txt"),
        texts(60),
        edit("a", "1", "a.txt"),
        edit("a", "2", "b.txt"),
        edit("b", "1", "c.txt"),
        texts(30).replace("update ", "in c "),
        edit("c", "1", "d.txt"),
        texts(90).replace("update ", "in c "),
    ];
    room.does(&script.concat());
    room.until_edited("Edited 4 files");
    let by = |room: &mut Room| {
        let names = |chat: &Chat| {
            let of = |it: &crate::agent_chat::EditedFile| {
                let names = it.by.iter().map(|it| chat.name_of(*it).text.to_string());
                names.collect::<Vec<_>>().join("+")
            };
            chat.edited().iter().map(of).collect::<Vec<_>>()
        };
        room.chat(names).unwrap()
    };
    assert_eq!(
        by(&mut room),
        ["the chat+Writer", "Writer", "Tests", "Other"]
    );
    room.click(EDITED);
    assert!(room.is_drawn("agent-edited-by-0") && room.is_drawn("agent-edited-by-3"));

    // It goes when another is read, whoever did that: it would be the list of that one.
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    let other = room.chat(|it| it.subagents()[2].key);
    chat.update(room.cx, |it, cx| it.open_subagent(other, cx));
    assert_eq!(room.chosen_file(), None);
    chat.update(room.cx, |it, cx| it.open_subagent(None, cx));
    // To the edit, also where that is not the first thing.
    room.click(EDITED);
    room.click("agent-edited-3");
    assert_eq!(room.entry_at_top(), 30);
    room.cx.simulate_keystrokes("escape");
    room.click(EDITED);

    // To the one that edited it last, where the line is of that one and those under it.
    room.click("agent-edited-0");
    assert_eq!(room.chosen_file(), None);
    let read = |it: &Chat| it.open_subagent().map(|it| it.name().text.to_string());
    assert_eq!(room.chat(read), Some(Some("Writer".into())));
    assert_eq!(room.edited(), Some("Edited 3 files".into()));
    assert!(room.has_messages_the_keyboard());
    // Its first entry is the edit. From there to one of the chat, and back to where that was.
    let has_end = |room: &mut Room| {
        room.panel
            .read_with(room.cx, |it, _| it.messages.is_at_end())
    };
    room.cx.simulate_keystrokes("escape");
    assert_eq!(room.chat(read), Some(None));
    assert_eq!(room.edited(), Some("Edited 4 files".into()));
    assert!(room.has_prompt_the_keyboard() && has_end(&mut room));

    // One that comes in one that is not read is counted there too.
    room.go_to(2);
    assert_eq!(room.edited(), Some("Edited 1 file".into()));
    room.does(&(edit("c", "2", "e.txt") + &edit("a", "3", "f.txt")));
    room.until_edited("Edited 2 files");
    room.cx.simulate_keystrokes("escape");
    assert_eq!(room.edited(), Some("Edited 6 files".into()));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn the_list_goes_to_the_last_edit_and_escape_back(cx: &mut TestAppContext) {
    let mut room = open_chat("edited-keys", &[], cx);
    let script = [
        edit("fake-1", "1", "a.txt"),
        texts(40),
        edit("fake-1", "2", "a.txt"),
        edit("fake-1", "3", "b.txt"),
        texts(80),
        edit("fake-1", "4", "c.txt"),
    ];
    room.does(&script.concat());
    room.until_edited("Edited 3 files");
    room.click("agent-prompt");
    room.cx.simulate_input("a draft");
    // By a press, and by the keys of the conversation: over its first thing is the line.
    room.click(EDITED);
    assert_eq!(room.chosen_file().as_deref(), Some("a.txt"));
    room.cx.simulate_keystrokes("escape");
    assert!(room.has_prompt_the_keyboard() && room.chosen_file().is_none());
    for key in ["up", "home", "up"] {
        if key == "up" && !room.has_messages_the_keyboard() {
            room.panel
                .update_in(room.cx, |it, window, cx| it.go_to_things(window, cx));
        }
        room.cx.simulate_keystrokes(key);
    }
    let chosen = room
        .panel
        .read_with(room.cx, |it, _| it.messages.things.chosen_id());
    assert_eq!(chosen.as_deref(), Some(EDITED));
    let enter = gpui::Keystroke::parse("enter").unwrap();
    room.cx.simulate_keystrokes("enter");
    room.cx
        .simulate_event(gpui::KeyUpEvent { keystroke: enter });
    for (key, file) in [
        ("down", "b.txt"),
        ("end", "c.txt"),
        ("down", "c.txt"),
        ("home", "a.txt"),
        ("up", "a.txt"),
        ("x", "a.txt"),
    ] {
        room.cx.simulate_keystrokes(key);
        assert_eq!(room.chosen_file().as_deref(), Some(file), "{key}");
    }
    // One that is held does nothing.
    room.hold("enter");
    room.hold("escape");
    assert!(room.chosen_file().is_some());
    room.cx.simulate_keystrokes("escape");
    assert!(room.has_messages_the_keyboard());
    room.cx.simulate_keystrokes("escape");
    assert!(room.has_prompt_the_keyboard());

    // To the second edit of a.txt, and back to the end, from where the user came.
    let last = room.chat(|it| it.edited()[0].last.1).unwrap();
    room.click(EDITED);
    room.cx.simulate_keystrokes("enter");
    assert_eq!((room.chosen_file(), room.entry_at_top()), (None, last));
    assert!(last > 40 && room.has_messages_the_keyboard());
    // What the agent says meanwhile moves nothing.
    room.does(&texts(90));
    assert_eq!(room.entry_at_top(), last);
    room.cx.simulate_keystrokes("escape");
    let at_end = |room: &mut Room| {
        room.panel
            .read_with(room.cx, |it, _| it.messages.is_at_end())
    };
    assert!(at_end(&mut room) && room.has_prompt_the_keyboard());
    assert_eq!(room.written(), "a draft");
    // Or to what was read.
    room.panel.update(room.cx, |it, cx| {
        it.messages.go_to_entry(5);
        cx.notify();
    });
    room.click(EDITED);
    room.click("agent-edited-1");
    assert_eq!(room.entry_at_top(), last + 1);
    room.cx.simulate_keystrokes("escape");
    assert_eq!(room.entry_at_top(), 5);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn from_one_edit_to_another_escape_goes_where_the_first_was_chosen(cx: &mut TestAppContext) {
    let mut room = open_chat("edited-twice", &[], cx);
    let [one, two] = [("1", "a.txt"), ("2", "b.txt")].map(|it| edit("fake-1", it.0, it.1));
    room.does(&[texts(40), one, texts(80), two, texts(120)].concat());
    room.until_edited("Edited 2 files");
    for (keys, at) in [("escape", 41), ("down enter", 82)] {
        room.panel.update(room.cx, |it, cx| {
            it.messages.go_to_entry(5);
            cx.notify();
        });
        room.click(EDITED);
        room.cx.simulate_keystrokes("enter");
        room.click(EDITED);
        room.cx.simulate_keystrokes(keys);
        assert!(room.entry_at_top() == at && room.has_messages_the_keyboard());
        room.cx.simulate_keystrokes("escape");
        assert!(room.entry_at_top() == 5 && room.has_prompt_the_keyboard());
    }
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn the_other_list_in_its_place_gives_the_keyboard_back(cx: &mut TestAppContext) {
    let mut room = open_chat("edited-lists", &[], cx);
    std::fs::write(room.work().join("../out.txt"), "").unwrap();
    let edits = edit("fake-1", "1", "a.txt") + &edit("fake-1", "2", "../out.txt");
    room.does(&(named("a", "Writer", "idle") + &edits));
    room.until_edited("Edited 2 files");
    room.cx.update(|window, _| window.activate_window());
    room.click("agent-prompt");
    room.click(EDITED);
    // It is said of the one that is outside, and not of the other.
    assert!(room.is_drawn("agent-edited-place-0") && !room.is_drawn("agent-edited-place-1"));
    room.cx.dispatch_action(ShowSubagents);
    assert_eq!(
        (room.chosen_file(), room.chosen_subagent()),
        (None, Some(0))
    );
    room.cx.simulate_keystrokes("escape");
    assert!(room.chosen_subagent().is_none() && room.has_prompt_the_keyboard());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn of_many_that_edited_a_file_some_are_named(cx: &mut TestAppContext) {
    let mut room = open_chat("edited-many", &[], cx);
    let name = "The one that writes a part of it ".repeat(3);
    let all = (0..60).map(|it| format!("s{it}"));
    let all = all.map(|it| named(&it, &name, "idle") + &edit(&it, "1", "a.txt"));
    room.does(&all.collect::<String>());
    room.until_edited("Edited 1 file");
    room.click(EDITED);
    let row = room.card("agent-edited-0").center();
    room.cx.simulate_mouse_move(row, None, Modifiers::default());
    room.cx.executor().advance_clock(Duration::from_secs(1));
    let height = room.card("agent-whole").size.height;
    assert!(height < px(250.0), "{height:?}");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_question_comes_before_it_and_is_not_answered_by_it(cx: &mut TestAppContext) {
    let mut room = open_chat("edited-question", &[], cx);
    let ask = json!({"toolCallId": "t", "title": "Run it"});
    let script = edit("fake-1", "1", "a.txt") + &format!("hold\nask {ask}");
    room.start_doing(&("stubborn\n".to_owned() + &script));
    room.until_edited("Edited 1 file");
    let size = room.cx.update(|window, _| window.viewport_size());
    room.cx.simulate_resize(gpui::size(size.width, px(400.0)));
    room.click(EDITED);
    assert!(room.chosen_file().is_some() && room.is_drawn_now(EDITS));
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, AgentChat::stop);
    room.cx.run_until_parked();
    // Told to stop it is asked nothing: as if it was not.
    room.until(ChatState::Ready);
    room.click("agent-prompt");
    room.click(EDITED);
    assert!(room.chosen_file().is_some());
    room.start_doing(&format!("ask {ask}"));
    room.until_chat("a question", |it| it.waiting() == 1);
    assert_eq!(room.chosen_file(), None);
    assert!(!room.is_drawn_now(EDITED) && room.is_the_keyboard_loose());
    room.cx.simulate_keystrokes("enter");
    assert_eq!(room.chat(Chat::waiting), Some(1));
    // With room it is there beside the question, and Enter in it answers nothing.
    room.cx.simulate_resize(size);
    room.click(EDITED);
    room.cx.simulate_keystrokes("enter enter");
    assert_eq!(room.chat(Chat::waiting), Some(1));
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
        room.click(EDITED);
        let [list, row] = [EDITS, "agent-edited-0"].map(|it| room.card(it));
        assert!(list.top() >= edited.bottom() && row.right() <= list.right());
        room.cx.simulate_keystrokes("escape");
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
fn what_is_not_in_it_is_said(cx: &mut TestAppContext) {
    let mut room = open_chat("edited-limits", &[], cx);
    let notes = |room: &mut Room| room.chat(Chat::not_in_edited).unwrap();
    let many = |from: usize, to: usize| {
        let paths: Vec<_> = (from..to).map(|it| format!("f{it:04}")).collect();
        let paths: Vec<_> = paths.iter().map(String::as_str).collect();
        call(
            "fake-1",
            &format!("c{from}"),
            "edit",
            "completed",
            &[],
            &paths,
        )
    };
    room.does(&many(0, 1000));
    room.until_edited("Edited 1000 files");
    let commands = "What commands changed is not in this list.";
    room.does(&call("fake-1", "none", "edit", "completed", &[], &[]));
    assert!(notes(&mut room)[1].contains("did not say which file"));
    room.does(&call("fake-1", "none", "edit", "failed", &[], &[]));
    let begun = call("fake-1", "begun", "edit", "in_progress", &[], &[]);
    room.does(&(begun + "stop cancelled"));
    assert_eq!(notes(&mut room), [commands]);
    room.click(EDITED);
    assert!(room.is_drawn("agent-edited-note-0") && !room.is_drawn("agent-edited-note-1"));
    // Only those in view are drawn, and the last is reached.
    assert!(!room.is_drawn("agent-edited-500"));
    room.cx.simulate_keystrokes("end");
    assert_eq!(room.chosen_file().as_deref(), Some("f0999"));
    assert!(room.is_drawn("agent-edited-999"));

    // One more, and one of before again.
    room.does(&(many(1000, 1001) + &edit("fake-1", "x", "f0000")));
    room.until_edited("Edited 1000 files or more");
    assert!(room.edited_files()[0].starts_with("f0000 2/0"));
    assert_eq!(notes(&mut room).len(), 2);
    assert!(room.is_drawn("agent-edited-note-1"));
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.pretend_full(cx));
    let said = notes(&mut room);
    assert!(said.len() == 3 && said[1].contains("is full"), "{said:?}");
    remove_machine(&room.folder.0);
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
    room.does(&plan("xx>"));
    // Whatever is said, the arrow is in view at the end of the line, and the plan is there.
    room.at_width(220.0);
    let is_whole = |room: &mut Room| {
        let [plan, edited, arrow, messages] =
            [PLAN, EDITED, "agent-edited-arrow", "agent-messages"].map(|it| room.card(it));
        assert!(plan.size.width >= px(24.0 + 66.0), "{plan:?}");
        assert!(plan.right() <= edited.left() && edited.right() <= messages.right());
        assert!(arrow.right() <= edited.right(), "{arrow:?} {edited:?}");
    };
    is_whole(&mut room);
    room.does(&(plan("xx>") + &call("a", "1", "edit", "failed", &[], &[])));
    room.until_edited("May have edited 1000 files or more");
    is_whole(&mut room);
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
    let said = room.chat(Chat::not_in_edited).unwrap();
    assert!(said[1].contains("the disk does not answer"), "{said:?}");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn it_is_said_when_subagents_are_not_kept(cx: &mut TestAppContext) {
    let mut room = open_chat("edited-let-go", &[], cx);
    let some = |all: Range<usize>| -> String {
        let all = all.map(|it| named(&format!("s{it}"), "One", "idle"));
        all.collect()
    };
    let edits = edit("s0", "1", "a.txt") + &edit("fake-1", "1", "b.txt");
    room.does(&(named("s0", "One", "idle") + &edits + &some(1..1000)));
    room.until_edited("Edited 2 files");
    assert_eq!(room.chat(Chat::not_in_edited).unwrap().len(), 1);
    room.does(&some(1000..1001));
    room.until_edited("Edited 1 file");
    let said = room.chat(Chat::not_in_edited).unwrap();
    assert!(said.len() == 2 && said[1].contains("not kept"), "{said:?}");
    // One that comes again is without its start.
    room.does(&edit("s0", "2", "c.txt"));
    room.until_edited("Edited 2 files");
    let said = room.chat(Chat::not_in_edited).unwrap();
    assert!(said.len() == 3 && said[1].contains("the start"), "{said:?}");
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
