//! How full the context of the chat is, and what it cost (`agent_usage.rs`).

use serde_json::{Value, json};

use super::*;
use crate::ShowAgentUsage;

/// What the agent says in a prompt that is not written in the box.
fn told(used: u64, size: u64, cost: Option<Value>) -> String {
    let mut update = json!({"sessionUpdate": "usage_update", "used": used, "size": size});
    if let Some(cost) = cost {
        update["cost"] = cost;
    }
    format!("update {update}")
}

fn dollars(amount: f64) -> Option<Value> {
    Some(json!({"amount": amount, "currency": "USD"}))
}

impl Room<'_> {
    /// What is seen at a glance, and the line of all of it.
    fn usage(&mut self) -> (String, bool) {
        self.cx.run_until_parked();
        let read = self.panel.read_with(self.cx, |it, cx| it.usage_read(cx));
        (
            read.0,
            self.panel.read_with(self.cx, |it, _| it.is_usage_open),
        )
    }

    fn usage_can_be_asked_for(&mut self) -> bool {
        self.workspace
            .read_with(self.cx, |it, cx| it.has_agent_usage(cx))
    }
}

#[gpui::test]
fn it_is_shown_once_the_agent_says_it_and_only_while_it_is_there(cx: &mut TestAppContext) {
    let mut room = open_chat("usage-shown", &[], cx);
    room.say("say hello");
    assert_eq!(room.usage().0, "");
    assert!(room.cx.debug_bounds("agent-usage").is_none());
    assert!(!room.usage_can_be_asked_for());
    room.say(&told(124_000, 200_000, dollars(0.42)));
    assert_eq!(room.usage().0, "62%");
    assert!(room.cx.debug_bounds("agent-usage").is_some());
    // The cost is of the session, and stands while only the context is said.
    room.say(&told(150_000, 200_000, None));
    let read = room.panel.read_with(room.cx, |it, cx| it.usage_read(cx));
    let whole = "150,000 of 200,000 tokens in the context, $0.42 for the session so far, as the \
                 agent says.";
    assert_eq!(read, ("75%".into(), whole.into()));

    // A new session has said nothing yet, and one that ended says nothing any more.
    room.say_and_leave("exit");
    room.until(ChatState::Over);
    assert_eq!(room.usage().0, "");
    assert!(!room.usage_can_be_asked_for());
    room.click("agent-start-again");
    room.until(ChatState::Ready);
    assert_eq!(room.usage().0, "");
    room.say(&told(1, 100, None));
    assert_eq!(room.usage().0, "1%");
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn all_of_it_is_a_line_after_a_click_or_the_command(cx: &mut TestAppContext) {
    let mut room = open_chat("usage-line", &[], cx);
    room.say(&told(190_000, 200_000, dollars(12.5)));
    assert_eq!(room.usage(), ("95% full".into(), false));
    assert!(room.cx.debug_bounds("agent-usage-line").is_none());
    room.click("agent-usage");
    assert!(room.usage().1);
    assert!(room.cx.debug_bounds("agent-usage-line").is_some());
    room.cx.dispatch_action(ShowAgentUsage);
    assert!(!room.usage().1);
    // By the keyboard, from where the user writes, which it stays with.
    room.cx.dispatch_action(ShowAgentUsage);
    assert!(room.usage().1);
    room.cx.simulate_input("x");
    assert_eq!(room.written(), "x");

    // It is shown by the command whenever it is not in view, as when the panel was hidden.
    room.workspace
        .update(room.cx, |it, cx| it.toggle_secondary_side_dock(cx));
    room.cx.run_until_parked();
    room.cx.dispatch_action(ShowAgentUsage);
    assert!(room.usage().1);
    room.cx.dispatch_action(ShowAgentUsage);
    assert!(!room.usage().1);
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn it_is_whole_in_a_narrow_panel(cx: &mut TestAppContext) {
    let values = json!([{"value": "a", "name": "Accept all the edits"}]);
    let option = |id: &str| {
        json!({"id": id, "name": id, "type": "select", "category": id, "currentValue": "a",
            "options": values})
    };
    let options = json!({"configOptions": [option("mode"), option("model")]});
    let options = format!("--options={options}");
    let mut room = open_chat("usage-narrow", &[&options], cx);
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.drag_to(px(220.0));
        cx.notify();
    });
    room.cx.run_until_parked();
    let mode = room.cx.debug_bounds("agent-options").unwrap().size;
    room.say(&told(199_000, 200_000, dollars(0.42)));
    room.click("agent-usage");
    room.cx.run_until_parked();
    let mut bounds = |name| room.cx.debug_bounds(name).unwrap();
    let (sign, line) = (bounds("agent-usage"), bounds("agent-usage-line"));
    let (send, field) = (bounds("agent-send"), bounds("agent-prompt"));
    assert!(sign.left() >= field.left() && sign.right() <= field.right() + px(1.0));
    assert!(sign.bottom() <= line.top());
    // The mode has all the room that it had.
    assert_eq!(bounds("agent-options").size, mode);
    assert!(line.right() <= field.right() + px(1.0) && line.bottom() <= send.top());
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_is_asked_has_the_room_in_a_low_window(cx: &mut TestAppContext) {
    let mut room = open_chat("usage-low", &[], cx);
    room.cx.simulate_resize(gpui::size(px(1200.0), px(460.0)));
    let asks = json!({"toolCallId": "a", "title": "Look", "kind": "read"});
    room.say_and_leave(&format!("also {asks}\n{}\nhold", told(10, 100, None)));
    let panel = room.panel.clone();
    wait_until(&room.workspace, "the use", room.cx, &|cx| {
        panel.read_with(cx, |it, cx| !it.usage_read(cx).0.is_empty())
    });
    room.cx.run_until_parked();
    assert!(room.cx.debug_bounds("agent-usage").is_none());
    room.cx.simulate_resize(gpui::size(px(1200.0), px(900.0)));
    room.cx.run_until_parked();
    assert!(room.cx.debug_bounds("agent-usage").is_some());
    crate::agents::tests::remove_machine(&room.folder.0);
}

#[gpui::test]
fn send_stays_in_a_low_window_with_all_of_it_open(cx: &mut TestAppContext) {
    let mut room = open_chat("usage-send", &[], cx);
    room.say(&told(191_000, 200_000, dollars(1.07)));
    room.click("agent-usage");
    let text = ["line"; 12].join("\n");
    room.panel.update(room.cx, |it, cx| {
        let document = it.prompt.read(cx).document().clone();
        document.update(cx, |it, cx| it.reload(&text, cx));
    });
    for height in [360.0, 420.0, 600.0, 900.0] {
        room.cx.simulate_resize(gpui::size(px(900.0), px(height)));
        room.cx.run_until_parked();
        let send = room.cx.debug_bounds("agent-send").unwrap();
        assert!(send.bottom() <= px(height - 30.0), "{height}: {send:?}");
    }
    crate::agents::tests::remove_machine(&room.folder.0);
}
