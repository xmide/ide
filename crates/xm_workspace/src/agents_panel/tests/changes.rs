//! What came out of a tool, under its line in the conversation.

use serde_json::{Value, json};
use xm_text::Point;

use super::*;
use crate::agent_changes::FEW;
use crate::{NotificationCenter, Workspace};

/// The line of a prompt that has the agent say this of the tool call `id`.
fn call(id: &str, kind: &str, content: Value, locations: Value) -> String {
    let update = json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": id,
        "kind": kind, "status": "completed", "content": content, "locations": locations});
    format!("update {update}")
}

fn diff(path: &str, old: Option<&str>, new: &str) -> Value {
    json!({"type": "diff", "path": path, "oldText": old, "newText": new})
}

fn printed(text: &str) -> Value {
    json!([{"type": "content", "content": {"type": "text", "text": text}}])
}

/// So many lines, each with its number.
fn many(count: usize) -> String {
    (0..count).map(|it| format!("line {it}\n")).collect()
}

impl Room<'_> {
    /// Sends the lines of a prompt that cannot be typed.
    fn run_script(&mut self, script: &str) {
        self.say_and_leave(script);
        self.until(ChatState::Ready);
        self.settle();
    }

    /// Lets what waits to be made again be made.
    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.executor().advance_clock(Duration::from_millis(100));
            self.cx.run_until_parked();
        }
    }

    /// The text of the lines under a tool call, as they are drawn.
    fn lines(&mut self, entry: usize) -> Vec<String> {
        self.panel.read_with(self.cx, |it, _| {
            let parts = it.messages.tool(entry).unwrap().parts.iter();
            let lines = parts.flat_map(|it| it.lines.iter().map(|line| line.text.to_string()));
            lines.collect()
        })
    }

    /// The file that is open, and the line the cursor is in.
    fn at(&mut self) -> Option<(String, usize)> {
        self.workspace.read_with(self.cx, |it: &Workspace, cx| {
            let editor = it.active_editor(cx)?.read(cx);
            let head = editor.selection().head();
            let at: Point = editor.buffer().offset_to_point(head).unwrap();
            let view = it.active_editor(cx)?.entity_id();
            let file = it.open_files.iter().find(|it| it.views.contains(&view))?;
            Some((crate::file_tab::tab_title(&file.path), at.line))
        })
    }

    /// What the user was told, which then goes: it is over the panel.
    pub(super) fn told(&mut self) -> String {
        self.cx.update(|_, cx| {
            let center = NotificationCenter::global(cx);
            center.update(cx, |it, cx| {
                let told = it.shown().map(|(id, it)| (id, it.text.to_string()));
                let Some((id, text)) = told.last() else {
                    return String::new();
                };
                it.dismiss(id, cx);
                text
            })
        })
    }
}

#[gpui::test]
fn a_click_on_a_change_opens_the_file_there(cx: &mut TestAppContext) {
    let mut room = open_chat("changes", &[], cx);
    std::fs::write(room.work().join("a.txt"), format!("new\n{}", many(60))).unwrap();
    std::fs::create_dir(room.work().join("folder")).unwrap();
    let path = room.work().join("a.txt").display().to_string();
    let outside = room.folder.0.canonicalize().unwrap().join("b.txt");
    std::fs::write(&outside, "one\ntwo\n").unwrap();
    // The file has a line more since.
    let made = diff(
        &path,
        Some("line 30\nline 32\n"),
        "line 30\nline 31\nline 32\n",
    );
    let others = json!([
        diff("a.txt", Some("line 50"), "never"),
        diff("gone.txt", None, "never"),
        diff("folder", None, "never"),
        diff("../b.txt", Some("2"), "two"),
        diff("a.txt", Some("nothing"), "as this"),
    ]);
    // Of the two changes of a.txt each has its own, however it is written.
    let place = json!([{"path": "gone.txt", "line": 9}, {"path": path, "line": 41},
        {"path": "a.txt", "line": 3}]);
    let script = [
        call("one", "edit", json!([made]), json!([])),
        call("two", "edit", others, place),
    ];
    room.run_script(&script.join("\n"));
    assert_eq!(room.lines(1), ["line 30", "line 31", "line 32"]);

    let mut go = |name| {
        room.click(name);
        room.cx.run_until_parked();
        (room.at(), room.told())
    };
    let at = |file: &str, line| Some((file.to_owned(), line));
    assert_eq!(go("agent-file-1-0"), (at("a.txt", 32), String::new()));
    assert_eq!(go("agent-line-1-0-2"), (at("a.txt", 33), String::new()));
    let (place, told) = go("agent-file-2-0");
    assert_eq!(place, at("a.txt", 51));
    assert!(
        told.contains("has the text from before this change"),
        "{told}"
    );
    // What is no file opens nothing.
    let (place, told) = go("agent-file-2-1");
    assert_eq!(place, at("a.txt", 51));
    assert!(told.contains("gone.txt is not there"), "{told}");
    let (place, told) = go("agent-file-2-2");
    assert_eq!(place, at("a.txt", 51));
    assert!(told.contains("folder is not a file"), "{told}");
    assert_eq!(go("agent-file-2-3").0, at("b.txt", 1));
    // Not there in any way: the line the agent names.
    let (place, told) = go("agent-file-2-4");
    assert_eq!(place, at("a.txt", 2));
    assert!(told.contains("may have been changed since"), "{told}");
    // The agent is on this machine, and the window works on another by now.
    room.workspace
        .update(room.cx, |it, _| it.machine = Some("ana@build".into()));
    room.click("agent-file-2-3");
    assert_eq!(room.at(), at("a.txt", 2));
    let told = room.told();
    assert!(told.contains("is on this machine"), "{told}");
}

#[gpui::test]
fn a_long_part_is_folded_and_only_what_is_in_view_is_drawn(cx: &mut TestAppContext) {
    let mut room = open_chat("folded", &[], cx);
    let script = [
        call("run", "execute", printed(&many(5000)), json!([])),
        call(
            "edit",
            "edit",
            json!([diff("a.txt", None, &many(5000))]),
            json!([]),
        ),
    ];
    room.run_script(&script.join("\n"));
    let lines = room.lines(1);
    assert_eq!((lines.len(), &*lines[0]), (FEW, "line 4988"));
    assert_eq!(room.lines(2)[0], "line 0");

    let rows = |room: &mut Room| {
        let list = room.panel.read_with(room.cx, |it, _| it.messages.list());
        list.item_count()
    };
    let closed = rows(&mut room);
    // Opened, its first line stays where it was, and the end of it is not drawn.
    let before = room.cx.debug_bounds("agent-file-2-0").unwrap();
    room.click("agent-fold-end-2-0");
    room.settle();
    assert_eq!(room.lines(2).len(), 5000);
    assert_eq!(
        room.cx.debug_bounds("agent-file-2-0").unwrap().top(),
        before.top()
    );
    assert!(room.cx.debug_bounds("agent-line-2-0-0").is_some());
    assert!(room.cx.debug_bounds("agent-line-2-0-4999").is_none());
    assert_eq!(rows(&mut room), closed - 1 + 5000 / 40);
    room.click("agent-fold-top-2-0");
    room.settle();
    assert_eq!(room.lines(2).len(), FEW);
    room.click("agent-fold-top-1-0");
    room.settle();
    assert_eq!(room.lines(1)[0], "line 0");
}

#[gpui::test]
fn several_places_are_told_from_each_other_or_said(cx: &mut TestAppContext) {
    let mut room = open_chat("places", &[], cx);
    let block = format!("{}same\n", many(9));
    std::fs::write(room.work().join("a.txt"), block.repeat(9)).unwrap();
    let same = || diff("a.txt", Some("other"), "same");
    let places = json!([{"path": "a.txt", "line": 10}, {"path": "a.txt", "line": 60}]);
    let gone = json!([diff("a.txt", Some("gone\n"), "")]);
    let script = [
        call("one", "edit", json!([same(), same()]), places.clone()),
        call("two", "edit", gone, json!([])),
        call("less", "edit", json!([same(), same()]), json!([places[1]])),
        call(
            "more",
            "edit",
            json!([same()]),
            json!([places[1], places[0]]),
        ),
    ];
    room.run_script(&script.join("\n"));
    let mut go = |name| {
        room.click(name);
        (room.at().unwrap().1, room.told())
    };
    assert_eq!(go("agent-file-1-0"), (9, String::new()));
    assert_eq!(go("agent-file-1-1"), (59, String::new()));
    // With more or fewer lines than changes it is not known which is of which.
    for name in ["agent-file-3-0", "agent-file-3-1", "agent-file-4-0"] {
        let (line, told) = go(name);
        assert_eq!(line, 9, "{name}");
        assert!(told.starts_with("There are several places"), "{told}");
    }
    let (_, told) = go("agent-file-2-0");
    assert!(
        told.contains("takes text out, and that text is not in"),
        "{told}"
    );
}

/// As when a command prints on and on: what is the same is not made again, and what is another
/// not more often than it may.
#[gpui::test]
fn what_a_tool_prints_is_not_made_anew_each_time(cx: &mut TestAppContext) {
    let mut room = open_chat("stream", &[], cx);
    room.run_script(&call("run", "execute", printed("0"), json!([])));
    let made = |room: &mut Room| room.panel.read_with(room.cx, |it, _| it.messages.made);
    let before = made(&mut room);
    room.say_and_leave(&call("run", "execute", printed("0"), json!([])));
    room.until(ChatState::Ready);
    room.settle();
    assert_eq!(made(&mut room), before);

    for it in 1..=30 {
        room.say_and_leave(&call("run", "execute", printed(&many(it)), json!([])));
        room.until(ChatState::Ready);
    }
    // No time went by.
    assert_eq!(made(&mut room), before + 1);
    room.settle();
    assert_eq!(made(&mut room), before + 2);
    assert_eq!(room.lines(1).last().unwrap(), "line 29");
}
