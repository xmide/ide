//! What a command of a tool prints, inside its tool call as it arrives.

use serde_json::{Value, json};

use super::*;
use crate::agent_changes::FEW;

/// The line of a prompt that has the agent run a command in the tool call `id`.
fn runs(id: &str) -> String {
    let terminal = json!({"type": "terminal", "terminalId": id});
    let update = json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": id,
        "kind": "execute", "status": "in_progress", "content": [terminal]});
    format!("update {update}\n")
}

fn about(id: &str, key: &str, value: Value) -> String {
    let mut value = value;
    value["terminal_id"] = id.into();
    let update = json!({"sessionUpdate": "tool_call_update", "toolCallId": id,
        "_meta": {key: value}});
    format!("update {update}\n")
}

fn prints(id: &str, text: &str) -> String {
    about(id, "terminal_output_delta", json!({"data": text}))
}

fn ends(id: &str, code: Option<i64>) -> String {
    about(
        id,
        "terminal_exit",
        json!({"exit_code": code, "signal": null}),
    )
}

impl Room<'_> {
    /// Has the agent do what the lines say, and lets the panel show it.
    fn run_now(&mut self, script: &str) {
        self.say_and_leave(script);
        self.until(ChatState::Ready);
        self.pass_pauses();
    }

    fn pass_pauses(&mut self) {
        for _ in 0..3 {
            self.cx.executor().advance_clock(Duration::from_millis(100));
            self.cx.run_until_parked();
        }
    }

    /// Has this row of the list at the top, `over` of it out of view.
    fn look_at(&mut self, row: usize, over: f32) {
        self.panel.update(self.cx, |it, cx| {
            it.messages.list().scroll_to(gpui::ListOffset {
                item_ix: row,
                offset_in_item: px(over),
            });
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    /// The lines under a tool call and how its command ended, as they are drawn.
    fn printed(&mut self, entry: usize) -> (Vec<String>, Option<String>) {
        self.panel.read_with(self.cx, |it, _| {
            let parts = &it.messages.tool(entry).unwrap().parts;
            let lines = parts.iter().flat_map(|it| &it.lines);
            let lines = lines.map(|it| it.text.to_string()).collect();
            let ended = parts.iter().find_map(|it| it.ended.clone());
            (lines, ended.map(|it| it.0))
        })
    }
}

#[gpui::test]
fn what_a_command_prints_is_seen_as_it_arrives(cx: &mut TestAppContext) {
    let mut room = open_chat("printed", &[], cx);
    room.run_now(&(runs("run") + &prints("run", "\u{1b}[3")));
    assert_eq!(room.printed(1), (vec![], None));
    room.run_now(&prints("run", "2mone\u{1b}[0m\n10%\r"));
    assert_eq!(room.printed(1), (vec!["one".into(), "10%".into()], None));
    room.run_now(&prints("run", "100%\r\n"));
    assert_eq!(room.printed(1).0, ["one", "100%"]);
    let many: String = (0..100).map(|it| format!("line {it}\n")).collect();
    room.run_now(&prints("run", &many));
    let lines = room.printed(1).0;
    assert_eq!((lines.len(), &*lines[FEW - 1]), (FEW, "line 99"));
    // The prompts that had the agent do all that are under it.
    room.look_at(1, 0.0);
    assert!(room.is_drawn_now("agent-line-1-0-11") && !room.is_drawn_now("agent-ended-1-0"));
    room.run_now(&ends("run", Some(2)));
    assert_eq!(room.printed(1).1.unwrap(), "Ended with exit code 2");
    assert!(room.is_drawn_now("agent-ended-1-0"));
    // All of it.
    room.click("agent-fold-top-1-0");
    room.pass_pauses();
    assert_eq!(room.printed(1).0.len(), 102);
    // Said anew, as when a command goes on in the background.
    room.run_now(&about("run", "terminal_output", json!({"data": "anew"})));
    assert_eq!(room.printed(1).0, ["anew"]);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_is_read_stays_where_it_is_while_a_command_prints(cx: &mut TestAppContext) {
    let mut room = open_chat("printed-reading", &[], cx);
    room.run_now(&(runs("run") + "say Something to read.\n" + &runs("other")));
    for text in ["one", "two", "three", "four"] {
        room.run_now(&format!(
            "say {}",
            format!("{text} {} ", "word ".repeat(300)).repeat(2)
        ));
    }
    // Under the first command, a little into the row.
    room.look_at(5, 5.0);
    let before = room.top();
    let place = room.cx.debug_bounds("agent-message-5-0").unwrap();
    for _ in 0..3 {
        room.run_now(&prints("run", &"more\n".repeat(5)));
    }
    let now = room.cx.debug_bounds("agent-message-5-0").unwrap();
    assert_eq!(room.printed(1).0.len(), FEW);
    // There are as many rows more as the command has before it.
    assert_eq!((now.top(), room.top().1), (place.top(), before.1));

    // At the end it follows.
    room.run_now(&runs("last"));
    room.panel.update(room.cx, |it, cx| {
        it.messages.go_to_end();
        cx.notify();
    });
    room.run_now(&prints("last", &"end\n".repeat(30)));
    let list = room.cx.debug_bounds("agent-messages").unwrap();
    let last = room.panel.read_with(room.cx, |it, cx| {
        let chat = it.chat.read(cx).chat().unwrap();
        chat.seen().unwrap().conversation().entries().len() - 1
    });
    assert_eq!(room.printed(last - 1).0.len(), FEW);
    let name: &str = Box::leak(format!("agent-message-{last}-0").into_boxed_str());
    let end = room.cx.debug_bounds(name).unwrap().bottom();
    assert!(end <= list.bottom() && list.bottom() - end < px(20.0));
    remove_machine(&room.folder.0);
}

/// The lines from one to another, each as long as `padding` makes it.
fn numbered(lines: std::ops::Range<usize>, padding: usize) -> String {
    let padding = "x".repeat(padding);
    lines.map(|it| format!("{it} {padding}\n")).collect()
}

/// Opens an output of `start` lines, `padding` wide, and reads one so far from its end (`back`)
/// while more is printed: `piece` lines at once, so many `times`. Returns how many times some lines
/// of the row that is read went and others not.
fn read_while_it_prints(
    name: &str,
    padding: usize,
    [start, back, piece, times]: [usize; 4],
    cx: &mut TestAppContext,
) -> usize {
    let mut room = open_chat(name, &[], cx);
    room.run_now(&(runs("run") + &prints("run", &numbered(0..start, padding))));
    // What the user asked for is over it, in some rows.
    let tool = |room: &mut Room| {
        let rows = |it: &AgentsPanel, _: &App| it.messages.rows().partition_point(|it| it.0 < 1);
        room.panel.read_with(room.cx, rows)
    };
    let at = tool(&mut room);
    room.look_at(at, 0.0);
    room.click("agent-fold-top-1-0");
    room.pass_pauses();
    // The number of the first line there is.
    let first = |room: &mut Room| -> usize {
        let line = room.printed(1).0.remove(0);
        line.split(' ').next().unwrap().parse().unwrap()
    };
    let place = |room: &mut Room, line: usize| {
        let at = line - first(room);
        let name: &str = Box::leak(format!("agent-line-1-0-{at}").into_boxed_str());
        assert!(room.is_drawn_now(name), "{line} is not in view");
        room.cx.debug_bounds(name).unwrap()
    };
    let mut went = 0;
    for time in 0..times {
        // Near the start of a row, and not one that goes now.
        let printed = start + piece * time;
        let had = first(&mut room);
        let line = ((printed - back) / 40 * 40).max(had + 12) + 5;
        let row = at + 2 + line / 40 - had / 40;
        room.look_at(row, 0.0);
        let top = place(&mut room, had.max(line / 40 * 40)).top();
        let over = place(&mut room, line).top() - top;
        let over = f32::from(over) + 3.0;
        // The same place, also said as past the end of the row before.
        room.look_at(row - 1, 0.0);
        let list = room.panel.read_with(room.cx, |it, _| it.messages.list());
        let height = f32::from(list.bounds_for_item(row - 1).unwrap().size.height);
        room.look_at(row, over);
        let before = place(&mut room, line);
        if time % 2 == 0 {
            room.look_at(row - 1, height + over);
            assert_eq!(place(&mut room, line), before);
        }
        room.run_now(&prints("run", &numbered(printed..printed + piece, padding)));
        let now = first(&mut room);
        let moved = f32::from(place(&mut room, line).top() - before.top());
        assert!(
            moved.abs() < 1.0,
            "{moved}: {had} was the first and {now} is"
        );
        went += usize::from(now > had && now > line / 40 * 40);
    }
    assert!(first(&mut room) > 0);
    // The line of the tool too.
    room.look_at(at, 3.0);
    let printed = start + piece * times;
    room.run_now(&prints("run", &numbered(printed..printed + 1500, padding)));
    assert_eq!(room.top(), (at, px(3.0)));
    remove_machine(&room.folder.0);
    went
}

#[gpui::test]
fn what_is_read_in_an_output_that_is_full_stays_where_it_is(cx: &mut TestAppContext) {
    read_while_it_prints("printed-full", 80, [1500, 700, 1500, 8], cx);
}

#[gpui::test]
fn what_is_read_stays_where_not_all_lines_that_are_kept_are_shown(cx: &mut TestAppContext) {
    read_while_it_prints("printed-most", 0, [19_000, 900, 700, 6], cx);
}

#[gpui::test]
fn what_is_read_stays_where_lines_before_it_in_its_row_go(cx: &mut TestAppContext) {
    // So long that few are kept.
    let went = read_while_it_prints("printed-long", 8000, [60, 50, 4, 20], cx);
    assert!(went > 2, "{went}");
}

#[gpui::test]
fn what_is_read_stays_where_the_lines_that_go_are_higher(cx: &mut TestAppContext) {
    let mut room = open_chat("printed-heights", &[], cx);
    // Ten long ones, ten short ones, and so on: some 20 go at once.
    let some = |lines: std::ops::Range<usize>| -> String {
        let words = |it: usize| "word ".repeat(if (it / 10).is_multiple_of(2) { 1400 } else { 1 });
        lines.map(|it| format!("{it} {}\n", words(it))).collect()
    };
    let mut printed = 140;
    room.run_now(&(runs("run") + &prints("run", &some(0..printed))));
    let rows = |it: &AgentsPanel, _: &App| it.messages.rows().partition_point(|it| it.0 < 1);
    let at = room.panel.read_with(room.cx, rows);
    room.look_at(at, 0.0);
    room.click("agent-fold-top-1-0");
    room.pass_pauses();
    let first = |room: &mut Room| -> usize {
        let line = room.printed(1).0.remove(0);
        line.split(' ').next().unwrap().parse().unwrap()
    };
    let place = |room: &mut Room, index: usize| {
        let name: &str = Box::leak(format!("agent-line-1-0-{index}").into_boxed_str());
        assert!(room.is_drawn_now(name), "{index} is not in view");
        f32::from(room.cx.debug_bounds(name).unwrap().top())
    };
    let mut went = 0;
    for _ in 0..20 {
        let had = first(&mut room);
        let (line, row) = (had + 27, at + 2 + (had + 27) / 40 - had / 40);
        // At the top of what is in view.
        room.look_at(row, 0.0);
        let top = place(&mut room, (line / 40 * 40).max(had) - had);
        let over = place(&mut room, 27) - top;
        room.look_at(row, over + 2.0);
        let before = place(&mut room, 27);
        room.run_now(&prints("run", &some(printed..printed + 4)));
        printed += 4;
        let now = first(&mut room);
        let moved = place(&mut room, line - now) - before;
        assert!(
            moved.abs() < 1.0,
            "{moved}: {had} was the first and {now} is"
        );
        went += usize::from(now > had && now > line / 40 * 40);
    }
    assert!(went > 0);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_is_read_stays_when_the_agent_says_all_of_it_at_the_end(cx: &mut TestAppContext) {
    let mut room = open_chat("printed-said", &[], cx);
    // One that does not say where its terminal goes, as some do.
    let runs = runs("run").replace(r#"{"type":"terminal","terminalId":"run"}"#, "");
    assert!(!runs.contains("terminal"), "{runs}");
    let all = numbered(0..400, 0);
    room.run_now(&(runs + &prints("run", &all)));
    let rows = |it: &AgentsPanel, _: &App| it.messages.rows().partition_point(|it| it.0 < 1);
    let at = room.panel.read_with(room.cx, rows);
    room.look_at(at, 0.0);
    room.click("agent-fold-top-1-0");
    room.pass_pauses();
    // Some way into the lines from 120 on.
    room.look_at(at + 5, 20.0);
    let line = "agent-line-1-0-125";
    assert!(room.is_drawn_now(line));
    let before = room.cx.debug_bounds(line).unwrap();
    let text = json!({"type": "content", "content": {"type": "text", "text": all}});
    let update = json!({"sessionUpdate": "tool_call_update", "toolCallId": "run",
        "status": "completed", "content": [text]});
    room.run_now(&format!("update {update}\n"));
    assert!(room.is_drawn_now(line));
    assert_eq!(room.cx.debug_bounds(line).unwrap(), before);
    assert_eq!(room.printed(1).0[125], "125 ");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn many_commands_that_print_at_once_are_drawn_a_few_times(cx: &mut TestAppContext) {
    let mut room = open_chat("printed-many", &[], cx);
    let ids: Vec<_> = (0..50).map(|it| format!("run{it}")).collect();
    room.run_now(&ids.iter().map(|it| runs(it)).collect::<String>());
    let piece: String = (0..100)
        .map(|it| format!("\u{1b}[1mline {it}\u{1b}[0m\n"))
        .collect();
    let script: String = (0..20)
        .flat_map(|_| ids.iter().map(|it| prints(it, &piece)))
        .collect();
    let count = |room: &mut Room| {
        room.panel
            .read_with(room.cx, |it, _| (it.messages.made, it.pictures.drawn()))
    };
    let before = count(&mut room);
    let started = std::time::Instant::now();
    room.run_now(&script);
    let took = started.elapsed();
    let now = count(&mut room);
    // Of 1000 pieces with 100,000 lines.
    assert!(now.0 - before.0 <= 4 * 50, "{} times", now.0 - before.0);
    assert!(now.1 - before.1 < 400, "{} drawn", now.1 - before.1);
    assert!(took < Duration::from_secs(20), "{took:?}");
    assert_eq!(room.printed(50).0[FEW - 1], "line 99");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn those_of_a_subagent_are_seen_when_it_is_read(cx: &mut TestAppContext) {
    let mut room = open_chat("printed-subagent", &[], cx);
    let started = json!({"sessionUpdate": "subagent_update", "sessionId": "child",
        "title": "Looks", "state": {"state": "running"}});
    let of_child = |line: String| line.replacen("update ", "in child ", 1);
    let script = of_child(runs("run")) + &of_child(prints("run", "of the child\n"));
    room.run_now(&format!(
        "in fake-1 {started}\n{script}{}",
        of_child(ends("run", Some(0)))
    ));
    room.panel.update_in(room.cx, |it, window, cx| {
        let key = it.rows(cx)[0].key;
        it.go_to_session(key, window, cx);
    });
    room.pass_pauses();
    let ended = Some("Ended with exit code 0".into());
    assert_eq!(room.printed(0), (vec!["of the child".into()], ended));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn those_of_a_chat_of_before_are_seen_when_it_is_opened(cx: &mut TestAppContext) {
    let name = "printed-past";
    let folder = format!("xmide-agents-{name}-{}/work", std::process::id());
    let folder = std::env::temp_dir().canonicalize().unwrap().join(folder);
    // One was still at work when that chat ended.
    let script = runs("run") + &prints("run", "of before\n") + &ends("run", Some(1)) + &runs("cut");
    let kept = json!([{"sessionId": "a", "title": "One", "cwd": folder, "script": script,
        "updatedAt": "2020-01-02T03:04:05Z"}]);
    let mut room = open(name, &[&format!("--kept={kept}")], cx);
    room.trust();
    room.click("agent-past-acme-fake");
    room.until_chat("the list", |it| it.past_rows().len() == 1);
    room.cx.run_until_parked();
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    room.pass_pauses();
    let ended = Some("Ended with exit code 1".into());
    assert_eq!(room.printed(0), (vec!["of before".into()], ended));
    assert_eq!(room.printed(1), (vec![], None));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_question_says_that_something_was_printed_before_it(cx: &mut TestAppContext) {
    let mut room = open_chat("printed-asked", &[], cx);
    room.run_now(&(runs("run") + &prints("run", "What a yes means.\n") + &runs("quiet")));
    for (id, is_cut) in [("run", true), ("quiet", false)] {
        let ask = json!({"toolCallId": id, "title": "ls"});
        room.say_and_leave(&format!("ask {ask}\n"));
        let asked = |it: &xm_agents::Session| it.permissions().first().cloned();
        room.until_chat("it asks", |it| it.session().and_then(asked).is_some());
        let request = room.chat(|it| {
            let asked = it.session().and_then(asked).unwrap();
            crate::agent_request::Request::of(it, &asked, None)
        });
        assert_eq!(request.unwrap().is_cut, is_cut);
        room.panel
            .update(room.cx, |it, cx| it.chat.update(cx, AgentChat::stop));
        room.until(ChatState::Ready);
    }
    remove_machine(&room.folder.0);
}
