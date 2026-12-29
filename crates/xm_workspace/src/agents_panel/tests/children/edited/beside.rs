//! What source control and other chats say of the files in the list.

use xm_scm::FileState::{self, Added, Conflict, Copied, Deleted, Modified, Renamed, Untracked};

use super::*;
use crate::change_tabs::tests::{Asked, answer_with, say, texts as sides};
use crate::tests::deck_provider;

const FIRST: &str = "agent-edited-changes-0";

/// A chat that edited these, in a folder that is a repository. What its provider is asked.
fn open_repository<'a>(
    name: &str,
    files: &[&str],
    cx: &'a mut TestAppContext,
) -> (Room<'a>, Asked) {
    let mut room = open_chat(name, &[], cx);
    let work = room.work();
    let edits = files.iter().map(|it| {
        std::fs::write(work.join(it), format!("{it} on disk\n")).unwrap();
        edit("fake-1", it, it)
    });
    let edits: String = edits.collect();
    room.does(&edits);
    std::fs::write(work.join(".deck"), "").unwrap();
    let asked = room.cx.update(|_, cx| deck_provider("acme", &work, cx));
    wait_until(&room.workspace, "the repository", room.cx, &|_| {
        !asked.borrow().is_empty()
    });
    asked.borrow_mut().clear();
    (room, asked)
}

impl Room<'_> {
    /// What the list says of each file beside its edits: whether it has the button, and which other
    /// chats edited it.
    fn others_say(&mut self) -> Vec<(bool, Vec<String>)> {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, cx| {
            let list = it.edited.as_ref().unwrap();
            let chat = it.chat.read(cx).chat().unwrap();
            let files = chat.edited().iter();
            files.map(|it| list.said_beside(&it.path)).collect()
        })
    }

    /// The rows that have the button.
    fn with_changes(&mut self) -> Vec<usize> {
        let all = self.others_say().into_iter().enumerate();
        all.filter(|it| it.1.0).map(|it| it.0).collect()
    }

    fn also(&mut self) -> Vec<Vec<String>> {
        self.others_say().into_iter().map(|it| it.1).collect()
    }
}

#[gpui::test]
fn a_changed_file_is_shown_as_in_source_control(cx: &mut TestAppContext) {
    let (mut room, asked) = open_repository("edited-changes", &["a.txt", "b.txt"], cx);
    let answer = |reads: &[&str], cx: &mut _| answer_with(Some(""), reads, &asked, cx);
    room.click("agent-prompt");
    room.click(EDITED);
    // Its provider says nothing yet: nobody waits for it. What it says then is seen at once.
    assert!(room.with_changes().is_empty());
    room.cx.simulate_keystrokes("space");
    let mine = &[("a.txt", Modified)];
    say(&[], mine, room.cx);
    assert_eq!(room.with_changes(), [0]);
    assert!(asked.borrow().is_empty() && room.edited().is_some());

    // The keyboard stays in the list, and the diff is only to have a look.
    room.click(FIRST);
    answer(&["index:a.txt"], room.cx);
    let workspace = room.workspace.clone();
    assert_eq!(
        sides(&workspace, room.cx),
        ["index:a.txt\n", "a.txt on disk\n"]
    );
    assert_eq!(room.chosen_file().as_deref(), Some("a.txt"));
    // With a part of it staged it is what is on disk, and what is only staged is shown too.
    say(&[("a.txt", Modified), ("b.txt", Modified)], mine, room.cx);
    assert_eq!(room.with_changes(), [0, 1]);
    // The keys go on from the one whose button was pressed.
    asked.borrow_mut().clear();
    room.click("agent-edited-changes-1");
    assert_eq!(room.chosen_file().as_deref(), Some("b.txt"));
    answer(&["head:b.txt", "index:b.txt"], room.cx);
    asked.borrow_mut().clear();
    room.cx.simulate_keystrokes("up space");
    answer(&["index:a.txt"], room.cx);
    room.cx.simulate_keystrokes("down");
    asked.borrow_mut().clear();
    room.hold("space");
    assert!(asked.borrow().is_empty());
    room.cx.simulate_keystrokes("space");
    answer(&["head:b.txt", "index:b.txt"], room.cx);
    assert_eq!(
        sides(&workspace, room.cx),
        ["head:b.txt\n", "index:b.txt\n"]
    );
    room.cx.simulate_keystrokes("up space");
    answer(&["index:a.txt"], room.cx);
    assert_eq!(sides(&workspace, room.cx)[1], "a.txt on disk\n");
    room.cx.simulate_keystrokes("escape");
    assert!(room.has_prompt_the_keyboard());

    // Committed, there is nothing to be shown.
    say(&[], &[], room.cx);
    room.click(EDITED);
    assert!(room.with_changes().is_empty());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn whatever_source_control_can_show_has_the_button(cx: &mut TestAppContext) {
    let (mut room, asked) = open_repository("edited-states", &[], cx);
    std::fs::create_dir(room.work().join("in")).unwrap();
    let files = [
        "../out", ".ignored", "a", "b", "c", "d", "e", "f", "g", "in/h", "new/i", "from", "source",
        "was",
    ];
    for file in ["b", "in/h", "was"] {
        std::fs::write(room.work().join(file), format!("{file} on disk\n")).unwrap();
    }
    room.does(&files.map(|it| edit("fake-1", it, it)).concat());
    room.until_edited("Edited 14 files");
    let states = [
        ("a", Added),
        ("b", Untracked),
        ("c", Deleted),
        ("d", Conflict),
        ("e", FileState::TypeChanged),
        ("in/h", Modified),
        // All that is in it is new: its files are not listed.
        ("new/", Untracked),
    ];
    // Something else is at the old place of one that was moved.
    let staged = [("f", Renamed), ("was", Deleted)];
    say(&staged, &states, room.cx);
    room.at_width(380.0);
    room.click(EDITED);
    let files = room.edited_files();
    let with_button = |room: &mut Room| {
        let shown = room.with_changes().into_iter();
        let names = shown.map(|at| files[at].split(' ').next().unwrap());
        names.map(String::from).collect::<Vec<_>>().join(" ")
    };
    assert_eq!(with_button(&mut room), "a b c d e f in/h was");

    // A new one, one that is gone, and one that was moved by the name that it had.
    let workspace = room.workspace.clone();
    let show = |room: &mut Room, name: &str, reads: &[&str]| {
        let at = files
            .iter()
            .position(|it| it.starts_with(&format!("{name} ")));
        room.cx.simulate_keystrokes("home");
        for _ in 0..at.unwrap() {
            room.cx.simulate_keystrokes("down");
        }
        room.cx.simulate_keystrokes("space");
        answer_with(Some(""), reads, &asked, room.cx);
        sides(&workspace, room.cx)
    };
    assert_eq!(
        show(&mut room, "b", &["index:b"]),
        ["index:b\n", "b on disk\n"]
    );
    assert_eq!(show(&mut room, "c", &["index:c"]), ["index:c\n", ""]);
    let its = ["head:was", "index:was"];
    assert_eq!(show(&mut room, "was", &its[..1]), ["head:was\n", ""]);
    say(&[("f", Renamed)], &[], room.cx);
    assert_eq!(with_button(&mut room), "f was");
    let moved = show(&mut room, "was", &["head:was", "index:f"]);
    assert_eq!(moved, ["head:was\n", "index:f\n"]);
    // The original of a copy is as it was.
    say(&[("e", Copied)], &[], room.cx);
    assert_eq!(with_button(&mut room), "e");
    // A click on the row of one that is gone goes to its edit, as with any other.
    say(&[], &[("c", Deleted)], room.cx);
    let at = files.iter().position(|it| it.starts_with("c ")).unwrap();
    let last = room.chat(|it| it.edited()[at].last.1).unwrap();
    room.cx.simulate_keystrokes("home");
    room.click(format!("agent-edited-{at}").leak());
    assert_eq!((room.chosen_file(), room.entry_at_top()), (None, last));
    let back = room
        .panel
        .read_with(room.cx, |it, _| it.messages.things.way_back().is_some());
    assert!(back);
    room.click(EDITED);
    // The provider goes, and with it what it said.
    room.cx.update(|_, cx| {
        cx.global_mut::<crate::SourceControl>()
            .unregister_owner("acme")
    });
    assert!(room.with_changes().is_empty());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn from_a_window_of_its_own_it_opens_in_the_main_one(cx: &mut TestAppContext) {
    let (room, asked) = open_repository("edited-window", &["a.txt"], cx);
    say(&[], &[("a.txt", Modified)], room.cx);
    let work = room.work();
    // The keyboard of the main window is in a file.
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.open_file(work.join("a.txt"), window, cx);
        it.pop_out_dock(PanelDock::Secondary, window, cx);
    });
    room.cx.run_until_parked();
    let own = room
        .workspace
        .read_with(room.cx, |it, _| it.dock_window(PanelDock::Secondary));
    let mut own = VisualTestContext::from_window(own.unwrap(), room.cx);
    for name in [EDITED, FIRST] {
        own.run_until_parked();
        let at = own.debug_bounds(name).unwrap().center();
        own.simulate_click(at, Modifiers::default());
    }
    answer_with(Some(""), &["index:a.txt"], &asked, room.cx);
    let workspace = room.workspace.clone();
    assert_eq!(sides(&workspace, room.cx)[0], "index:a.txt\n");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn another_chat_that_edited_a_file_is_named_and_gone_to(cx: &mut TestAppContext) {
    let mut room = open_chat("edited-also", &[], cx);
    let all = room.chats(4);
    room.does(&(edit("fake-1", "1", "a.txt") + &edit("fake-1", "2", "b.txt")));
    room.until_edited("Edited 2 files");
    room.click(EDITED);
    assert_eq!(room.also(), [vec![], Vec::<String>::new()]);
    // While the list is open, by a chat that is not seen, and by a subagent of one.
    let titled = |title: &str| {
        let update = json!({"sessionUpdate": "session_info_update", "title": title});
        format!("update {update}\n")
    };
    let failed = call("fake-1", "9", "edit", "failed", &["b.txt"], &[]);
    let scripts = [
        titled("Mend it") + &edit("fake-1", "1", "./a.txt") + &failed,
        titled("Test it") + &named("s", "Writer", "idle") + &edit("s", "1", "a.txt"),
        titled("Look") + &edit("fake-1", "1", "c.txt"),
    ];
    for (panel, script) in all[1..].iter().zip(&scripts) {
        room.of(panel, |room| {
            room.does(script);
            room.until_edited("Edited 1 file");
        });
    }
    assert_eq!(room.also(), [vec!["Mend it", "Test it"], vec![]]);
    assert!(room.is_drawn("agent-edited-also-0") && !room.is_drawn("agent-edited-also-1"));
    // Its name changes, and it reads its subagent: it is the same.
    room.of(&all[1], |room| room.does(&titled("Mended")));
    assert_eq!(room.also()[0], ["Mended", "Test it"]);
    room.of(&all[2], |room| room.go_to(0));
    assert_eq!(room.also()[0], ["Mended", "Test it"]);
    // What the chat itself edits is known while a subagent of it is read, also before it is done.
    room.of(&all[2], |room| {
        room.start_doing(&(edit("fake-1", "8", "b.txt") + "hold"));
        room.until_chat("its own", |it| it.all_edited().len() == 2);
        room.cx.run_until_parked();
    });
    assert_eq!(room.also()[1], ["Test it"]);
    room.of(&all[2], |room| {
        let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
        chat.update(room.cx, AgentChat::stop);
        room.until(ChatState::Ready);
        room.does(&call("fake-1", "8", "edit", "failed", &[], &[]));
    });
    assert!(room.also()[1].is_empty());
    // One that was cancelled may not have been made, and one more of the same chat is.
    let cancelled = call("fake-1", "2", "edit", "in_progress", &["b.txt"], &[]);
    room.of(&all[3], |room| {
        room.does(&(cancelled + "stop cancelled"));
        room.until_edited("Edited 1 file, maybe 2");
    });
    assert!(room.also()[1].is_empty() && !room.is_drawn_now("agent-edited-also-1"));
    // Also while it is at work, and nothing else is said of it. The list is drawn again for that,
    // and not for each word of the other.
    let drawn = Rc::new(Cell::new(0));
    let (panel, count) = (room.panel.clone(), drawn.clone());
    room.cx.update(|_, cx| {
        cx.observe(&panel, move |_, _| count.set(count.get() + 1))
            .detach();
    });
    room.of(&all[3], |room| room.does(&texts(5)));
    assert_eq!(drawn.get(), 0);
    room.of(&all[3], |room| {
        room.start_doing(&(edit("fake-1", "3", "b.txt") + "hold"));
        room.until_edited("Edited 2 files");
    });
    assert_eq!(
        (&room.also()[1][..], drawn.get()),
        (&["Look".into()][..], 1)
    );
    assert!(room.is_drawn_now("agent-edited-also-1"));
    // What the chat of the list edits meanwhile.
    room.start_doing(&(edit("fake-1", "3", "c.txt") + "hold"));
    room.until_edited("Edited 3 files");
    assert_eq!(room.also()[2], ["Look"]);
    // A click leads to the first, and not to the edit.
    room.at_width(380.0);
    room.click("agent-edited-also-0");
    assert_eq!(room.shown_of(&all), 1);
    // It did not go to the edit too.
    let back = room
        .panel
        .read_with(room.cx, |it, _| it.messages.things.way_back().is_some());
    assert!(!back && room.chosen_file().is_none());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn the_keyboard_is_not_lost_with_a_chat_that_is_gone(cx: &mut TestAppContext) {
    let mut room = open_chat("edited-gone", &[], cx);
    room.does(&edit("fake-1", "1", "a.txt"));
    room.until_edited("Edited 1 file");
    room.click("agent-prompt");
    room.click(EDITED);
    let none = room.panel.entity_id();
    room.panel.update_in(room.cx, |it, window, cx| {
        it.go_to_other_chat(none, window, cx);
    });
    assert!(room.has_prompt_the_keyboard() && room.chosen_file().is_none());
    // Nor is it named any more, while the list is open.
    let all = room.chats(2);
    room.of(&all[1], |room| {
        room.does(&edit("fake-1", "1", "a.txt"));
        room.until_edited("Edited 1 file");
    });
    room.click(EDITED);
    assert_eq!(room.also()[0].len(), 1);
    let chat = all[1].read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, AgentChat::leave);
    assert!(room.also()[0].is_empty() && room.chosen_file().is_some());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_double_click_on_the_button_keeps_the_tab(cx: &mut TestAppContext) {
    let (mut room, asked) = open_repository("edited-double", &["a.txt"], cx);
    say(&[], &[("a.txt", Modified)], room.cx);
    room.click(EDITED);
    let (position, modifiers) = (room.card(FIRST).center(), Modifiers::default());
    for click_count in [1, 2] {
        room.cx.simulate_event(gpui::MouseDownEvent {
            position,
            modifiers,
            button: MouseButton::Left,
            click_count,
            first_mouse: false,
        });
        room.cx.simulate_event(gpui::MouseUpEvent {
            position,
            modifiers,
            button: MouseButton::Left,
            click_count,
        });
    }
    answer_with(Some(""), &["index:a.txt"], &asked, room.cx);
    let is_kept = room.workspace.read_with(room.cx, |it, cx| {
        let pane = it.area.pane.read(cx);
        let id = pane.id(pane.active_index().unwrap()).unwrap();
        pane.tab_count() == 2 && !pane.is_passing(id)
    });
    assert!(is_kept && room.chosen_file().is_some());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn in_a_narrow_panel_the_button_and_the_mark_are_there(cx: &mut TestAppContext) {
    let (mut room, _) = open_repository("edited-narrow", &["a.txt"], cx);
    say(&[], &[("a.txt", Modified)], room.cx);
    let all = room.chats(3);
    for panel in &all[1..] {
        room.of(panel, |room| {
            room.does(&edit("fake-1", "1", "a.txt"));
            room.until_edited("Edited 1 file");
        });
    }
    let script = named("s", "The one that writes the long part of it", "idle");
    room.does(&(script + &edit("s", "1", "a.txt")));
    for width in [220.0, 380.0] {
        room.at_width(width);
        room.click(EDITED);
        let [list, button, also] = [EDITS, FIRST, "agent-edited-also-0"].map(|it| room.card(it));
        assert!(button.right() <= list.right() && button.size.width == px(20.0));
        assert!(
            also.right() <= button.left() && also.size.width > px(40.0),
            "{also:?}"
        );
        room.cx.simulate_keystrokes("escape");
    }
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn it_is_said_that_there_are_edits_when_no_file_is_known(cx: &mut TestAppContext) {
    let mut room = open_chat("edited-nameless", &[], cx);
    room.does(&(plan("xx>") + &call("fake-1", "1", "edit", "completed", &[], &[])));
    room.until_edited("Edited files not known");
    room.at_width(220.0);
    let [plan, line, arrow] = [PLAN, EDITED, "agent-edited-arrow"].map(|it| room.card(it));
    assert!(
        plan.size.width >= px(90.0) && arrow.right() <= line.right(),
        "{plan:?}"
    );
    room.click("agent-prompt");
    room.click(EDITED);
    assert!(room.is_drawn("agent-edited-note-1") && !room.is_drawn("agent-edited-0"));
    room.cx.simulate_keystrokes("down enter space end");
    assert!(room.is_drawn_now(EDITS));
    // The first one that is known is there, and can be chosen.
    room.does(&edit("fake-1", "2", "a.txt"));
    room.until_edited("Edited 1 file");
    room.cx.simulate_keystrokes("down");
    assert_eq!(room.chosen_file().as_deref(), Some("a.txt"));
    room.cx.simulate_keystrokes("escape");
    assert!(room.has_prompt_the_keyboard());
    remove_machine(&room.folder.0);
}
