//! The pictures in what the agent says and in what comes out of its tools
//! (`agent_pictures.rs`).

use image::ImageFormat;
use serde_json::{Value, json};
use xm_agents::Content;

use super::*;
use crate::agent_pictures::{Freed, Pictures};
use crate::picture::tests::{encoded, head_of};

pub(super) fn block(data: &str) -> Value {
    json!({"type": "image", "mimeType": "image/png", "data": data})
}

pub(super) fn png(width: u32, height: u32) -> Value {
    block(&encoded([width, height], ImageFormat::Png))
}

/// The line with which the agent says it.
pub(super) fn message(content: &Value) -> String {
    let said = json!({"sessionUpdate": "agent_message_chunk", "content": content});
    format!("update {said}\n")
}

/// The one with which a tool gives all of these.
pub(super) fn tool(id: &str, given: &[Value]) -> String {
    let content = given
        .iter()
        .map(|it| json!({"type": "content", "content": it}));
    let said = json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": "Look",
        "status": "completed", "content": content.collect::<Vec<_>>()});
    format!("update {said}\n")
}

impl Room<'_> {
    /// Has the agent do what `script` says, which is not typed, and all be drawn.
    pub(super) fn show_pictures(&mut self, script: &str) {
        let chat = self.panel.read_with(self.cx, |it, _| it.chat.clone());
        let content = vec![Content::Text(script.trim_end().into())];
        let sent = chat.update(self.cx, |it, cx| it.send(content, cx));
        self.cx.run_until_parked();
        drop(sent);
        self.until(ChatState::Ready);
        self.settle_pictures();
    }

    pub(super) fn settle_pictures(&mut self) {
        self.cx.executor().advance_clock(Duration::from_millis(200));
        self.cx.run_until_parked();
    }

    pub(super) fn place(&mut self, name: &'static str) -> [f32; 2] {
        let place = self.cx.debug_bounds(name);
        let place = place.unwrap_or_else(|| panic!("no {name}")).size;
        [place.width, place.height].map(|it| f32::from(it).round())
    }

    /// How many pictures are decoded, and the bytes they take.
    pub(super) fn decoded(&mut self) -> (usize, usize) {
        self.panel.read_with(self.cx, |it, _| it.pictures.held())
    }
}

#[gpui::test]
fn pictures_are_drawn_no_larger_than_they_are_or_the_panel(cx: &mut TestAppContext) {
    let mut room = open_chat("pictures-drawn", &[], cx);
    let small = message(&png(40, 20));
    let tools = tool("t", &[png(2000, 100), png(100, 2000), png(2000, 1)]);
    room.show_pictures(&format!("say before\n{small}say after\n{tools}"));
    // With the frame.
    assert_eq!(room.place("agent-picture-1-1"), [42.0, 21.0]);
    let [wide, low] = room.place("agent-picture-2-1");
    let panel = room.place("agent-messages")[0];
    assert!(wide > 200.0 && wide < panel, "{wide} of {panel}");
    assert_eq!(low, (wide / 20.0).round());
    assert_eq!(room.place("agent-picture-2-2"), [18.0, 360.0]);
    // One that is a line can be seen.
    assert_eq!(room.place("agent-picture-2-3")[1], 8.0);
    assert_eq!(room.decoded().0, 4);
    // Nothing is done twice, as while another is worked on: the size of each, and the picture.
    let begun = room.panel.read_with(room.cx, |it, _| it.pictures.begun);
    assert_eq!(begun, 8);
    // Its name is in what is copied.
    let copied = room.copy_all();
    assert!(copied.ends_with("before\n\n[Picture]\n\nafter"), "{copied}");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_place_has_its_height_before_the_picture_is_decoded(cx: &mut TestAppContext) {
    let mut room = open_chat("pictures-height", &[], cx);
    room.show_pictures(&message(&png(300, 150)));
    let name = "agent-picture-1-0";
    let whole = room.place(name);
    // Again from the start, step by step.
    room.panel.update(room.cx, |it, cx| {
        it.pictures = Pictures::default();
        it.messages.measure_row((1, 0));
        cx.notify();
    });
    let mut before = 0;
    while room.cx.executor().tick() {
        let is_read = room.panel.read_with(room.cx, |it, _| it.pictures.is_read());
        if is_read && room.decoded().0 == 0 {
            assert_eq!(room.place(name), whole);
            before += 1;
        }
    }
    assert!(before > 0);
    assert_eq!((room.place(name), room.decoded().0), (whole, 1));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn one_that_is_not_in_view_has_its_height_when_it_comes(cx: &mut TestAppContext) {
    let mut room = open_chat("pictures-above", &[], cx);
    room.show_pictures(&message(&png(300, 150)));
    // It is a little above what is in view then.
    for _ in 0..16 {
        room.show_pictures("say more");
    }
    room.panel.update(room.cx, |it, cx| {
        it.pictures = Pictures::default();
        it.messages.measure_row((1, 0));
        cx.notify();
    });
    room.settle_pictures();
    assert!(room.panel.read_with(room.cx, |it, _| it.pictures.is_read()));
    assert_eq!(room.decoded().0, 0);
    let list = room.panel.read_with(room.cx, |it, _| it.messages.list());
    let all = list.max_offset_for_scrollbar().height;
    list.scroll_to(gpui::ListOffset {
        item_ix: 1,
        offset_in_item: px(0.0),
    });
    room.panel.update(room.cx, |_, cx| cx.notify());
    room.settle_pictures();
    assert_eq!(room.decoded().0, 1);
    assert_eq!(list.max_offset_for_scrollbar().height, all);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_is_hostile_is_said_and_the_others_are_drawn(cx: &mut TestAppContext) {
    let mut room = open_chat("pictures-hostile", &[], cx);
    let bad = [
        block(&head_of([50_000, 50_000])),
        block("cGFuaWNz"),
        block("not base64"),
        json!({"type": "image", "uri": "https://example.com/a.png"}),
        // Its head is right, and there is nothing after it.
        block(&head_of([300, 150])),
    ];
    room.show_pictures(&(tool("t", &bad) + &message(&png(40, 20))));
    let mut whys = room.panel.read_with(room.cx, |it, _| it.pictures.whys());
    whys.sort();
    let broken = "it is broken";
    let many = "it has 50000 x 50000 pixels, which are too many";
    assert_eq!(whys, [many, broken, broken, broken]);
    for name in [
        "agent-picture-1-1-said",
        "agent-picture-1-2-said",
        "agent-picture-1-3-said",
        "agent-picture-1-4-said",
        "agent-picture-1-5-said",
    ] {
        // Some lines, and not the place it would have had.
        let height = room.place(name)[1];
        assert!((10.0..100.0).contains(&height), "{name}: {height}");
    }
    assert_eq!(room.place("agent-picture-2-0"), [42.0, 21.0]);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn only_those_in_view_are_decoded_and_the_oldest_are_let_go(cx: &mut TestAppContext) {
    const COUNT: usize = 24;
    let mut room = open_chat("pictures-many", &[], cx);
    // Each takes some 4 MB. There is room for four, and for more in the panel.
    let all: Vec<_> = (0..COUNT).map(|it| png(1600, 600 + it as u32)).collect();
    room.show_pictures(&tool("t", &all));
    let (first, _) = room.decoded();
    assert!((1..COUNT / 2).contains(&first), "{first}");
    let list = room.panel.read_with(room.cx, |it, _| it.messages.list());
    // The last rows, and there and back.
    let rows = list.item_count() - COUNT..list.item_count();
    for item in rows.clone().rev().chain(rows.clone()) {
        list.scroll_to(gpui::ListOffset {
            item_ix: item,
            offset_in_item: px(0.0),
        });
        room.panel.update(room.cx, |_, cx| cx.notify());
        room.settle_pictures();
        // What is in view is there, also if it was let go before.
        let (in_view, missing) = room.panel.read_with(room.cx, |it, _| it.pictures.in_view());
        assert!(
            in_view > 4 && missing == 0,
            "{item}: {missing} of {in_view}"
        );
        let (count, _) = room.decoded();
        assert_eq!(count, in_view, "{item}");
    }
    // In a low panel there is room for some that are not in view: those that were last.
    room.cx.simulate_resize(gpui::size(px(1200.0), px(420.0)));
    for item in rows {
        list.scroll_to(gpui::ListOffset {
            item_ix: item,
            offset_in_item: px(0.0),
        });
        room.panel.update(room.cx, |_, cx| cx.notify());
        room.settle_pictures();
    }
    let (in_view, _) = room.panel.read_with(room.cx, |it, _| it.pictures.in_view());
    let is_last = room
        .panel
        .read_with(room.cx, |it, _| it.pictures.are_the_last_held());
    assert_eq!((in_view < 4, room.decoded().0, is_last), (true, 4, true));
    // All of them go with the chat, and what they were made of goes with its agent.
    let given = room.panel.read_with(room.cx, |it, _| it.pictures.given());
    let begun = room.panel.read_with(room.cx, |it, _| it.pictures.begun);
    room.click("agent-leave");
    assert_eq!(room.decoded(), (0, 0));
    // The windows have none of those that were decoded, once for each: the rest was for a size.
    let freed = room.cx.update(|_, cx| cx.default_global::<Freed>().0);
    assert_eq!(freed, begun - COUNT);
    let start = std::time::Instant::now();
    while given.iter().any(|it| it.strong_count() > 0) {
        assert!(start.elapsed() < Duration::from_secs(10), "they are held");
        std::thread::sleep(Duration::from_millis(10));
        room.cx.run_until_parked();
    }
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn those_of_a_subagent_are_drawn_when_it_is_read(cx: &mut TestAppContext) {
    let mut room = open_chat("pictures-subagent", &[], cx);
    let started = json!({"sessionUpdate": "subagent_update", "sessionId": "child",
        "title": "Looks", "state": {"state": "running"}});
    let of_child = |line: String| line.replacen("update ", "in child ", 1);
    let said = of_child(message(&png(40, 20))) + &of_child(tool("t", &[png(60, 30)]));
    room.show_pictures(&format!("in fake-1 {started}\n{said}"));
    // Nobody looks at it.
    let begun = |it: &AgentsPanel| it.pictures.begun;
    assert_eq!(room.panel.read_with(room.cx, |it, _| begun(it)), 0);
    room.panel.update_in(room.cx, |it, window, cx| {
        let key = it.rows(cx)[0].key;
        it.go_to_session(key, window, cx);
    });
    room.settle_pictures();
    assert_eq!(room.place("agent-picture-0-0"), [42.0, 21.0]);
    assert_eq!(room.place("agent-picture-1-1"), [62.0, 31.0]);
    assert_eq!(room.decoded().0, 2);
    remove_machine(&room.folder.0);
}
