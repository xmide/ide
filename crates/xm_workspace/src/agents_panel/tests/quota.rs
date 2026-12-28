//! How much of what the account allows is used, with the usage (`agent_quota.rs`).

use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde_json::{Value, json};

use super::*;
use crate::ShowAgentUsage;

const SIGN: &str = "agent-usage";
const NEAR: &str = "agent-quota-near";
const LINE: &str = "agent-usage-line";

/// Limits with these shares, of windows of one hour, two, and so on.
fn quota(shares: &[f64]) -> Value {
    let meter = |(at, used): (usize, &f64)| {
        json!({"label": format!("Limit {at}"), "usedPercent": used,
            "window": format!("PT{}H", at + 1), "resetsAt": "2100-01-02T03:04:05Z"})
    };
    let meters: Vec<_> = shares.iter().enumerate().map(meter).collect();
    json!({"pools": [{"label": "Plan", "meters": meters}]})
}

fn told(shares: &[f64]) -> String {
    format!("quota {}", quota(shares))
}

impl Room<'_> {
    fn quota_said(&mut self) -> (Option<String>, Vec<(String, String)>) {
        self.cx.run_until_parked();
        let now = (Timestamp::now(), TimeZone::UTC);
        self.panel.read_with(self.cx, |it, cx| {
            (it.quota_at_a_glance(&now, cx), it.quota_lines(&now, cx))
        })
    }

    /// Whether the share of the first limit is this in a while.
    fn comes_to(&mut self, used: f64) -> bool {
        (0..400).any(|_| {
            self.cx.run_until_parked();
            let is_it = |it: &Chat| it.quota().is_some_and(|it| it.limits[0].used == Some(used));
            let is_it = self.chat(is_it) == Some(true);
            if !is_it {
                std::thread::sleep(Duration::from_millis(5));
            }
            is_it
        })
    }

    fn says_of_the_end(&mut self) -> Option<String> {
        self.cx.run_until_parked();
        self.chat(|it| it.problem().map(|it| it.text)).flatten()
    }
}

#[gpui::test]
fn it_is_with_the_usage_and_seen_when_it_is_near_its_end(cx: &mut TestAppContext) {
    let asked = format!("--quota={}", quota(&[10.0]));
    let mut room = open_chat("quota", &[&asked], cx);
    room.until_chat("the quota", |it| it.quota().is_some());
    // There is nothing of the context yet.
    let (near, lines) = room.quota_said();
    assert!(near.is_none() && room.is_drawn_now(SIGN) && !room.is_drawn_now(NEAR));
    let limit = ("Plan: Limit 0", "1 h: 10% used, new again 2 Jan 2100 03:04");
    assert_eq!(lines[1], (limit.0.into(), limit.1.into()));
    assert_eq!(lines.len(), 2);
    let first = "The quota of your account, as the agent said it today ";
    assert!(lines[0].1.starts_with(first), "{lines:?}");

    room.say(&told(&[20.0, 95.0]));
    assert_eq!(room.quota_said().0.unwrap(), "2 h: 95% used");
    assert!(room.is_drawn_now(NEAR) && !room.is_drawn_now(LINE));
    // On the side of the usage, also in a wide panel.
    let mut bounds = |name| room.cx.debug_bounds(name).unwrap();
    let (near, field) = (bounds(NEAR), bounds("agent-prompt"));
    assert!(near.left() > field.center().x && near.right() <= field.right());
    // Who opens it has it asked for again.
    room.click(NEAR);
    assert!(room.is_drawn_now(LINE) && !room.is_drawn_now(NEAR));
    assert!(room.is_drawn_now("agent-quota-0"));
    assert!(room.comes_to(10.0));
    assert!(room.quota_said().0.is_none());
    room.click(SIGN);
    assert!(!room.is_drawn_now(LINE));
    room.say(&told(&[95.0]));
    room.cx.dispatch_action(ShowAgentUsage);
    assert!(room.is_drawn_now(LINE));
    assert!(room.comes_to(10.0));

    // It is gone with the agent.
    room.say_and_leave("exit");
    room.until(ChatState::Over);
    assert!(room.quota_said().1.is_empty() && !room.is_drawn_now(SIGN));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn one_that_says_nothing_of_it_has_what_it_had(cx: &mut TestAppContext) {
    let mut room = open_chat("quota-none", &["--quota=never"], cx);
    assert!(room.quota_said().1.is_empty() && !room.is_drawn_now(SIGN));
    let has = |room: &mut Room| {
        room.workspace
            .read_with(room.cx, |it, cx| it.has_agent_usage(cx))
    };
    assert!(!has(&mut room));
    room.say(&told(&[1.0]));
    assert!(has(&mut room) && room.is_drawn_now(SIGN));
    room.say("quota {\"pools\": []}");
    assert!(!has(&mut room) && !room.is_drawn_now(SIGN));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn it_has_its_room_in_a_narrow_panel_and_many_are_scrolled(cx: &mut TestAppContext) {
    let values = json!([{"value": "a", "name": "Accept all the edits"}]);
    let option = |id: &str| {
        json!({"id": id, "name": id, "type": "select", "category": id, "currentValue": "a",
            "options": values})
    };
    let options = json!({"configOptions": [option("mode"), option("model")]});
    let options = format!("--options={options}");
    let mut room = open_chat("quota-narrow", &[&options, "--quota=never"], cx);
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.drag_to(px(220.0));
        cx.notify();
    });
    let context = "update {\"sessionUpdate\": \"usage_update\", \"used\": 99, \"size\": 100}";
    room.say(context);
    let mut width = |name| room.cx.debug_bounds(name).unwrap().size.width;
    let (sign, mode) = (width(SIGN), width("agent-options"));
    room.say(&told(&[99.0; 20]));
    room.cx.run_until_parked();
    let mut width = |name| room.cx.debug_bounds(name).unwrap().size.width;
    // Nothing gives way to it.
    assert_eq!((width(SIGN), width("agent-options")), (sign, mode));
    let near = room.cx.debug_bounds(NEAR).unwrap();
    let field = room.cx.debug_bounds("agent-prompt").unwrap();
    let is_in = near.left() >= field.left() && near.right() <= field.right() + px(1.0);
    assert!(is_in && near.size.height < px(24.0));

    room.click(SIGN);
    room.cx.run_until_parked();
    let mut bounds = |name| room.cx.debug_bounds(name).unwrap();
    let (line, send, field) = (bounds(LINE), bounds("agent-send"), bounds("agent-prompt"));
    assert!(line.size.height <= px(160.0) && line.bottom() <= send.top());
    assert!(line.right() <= field.right() + px(1.0));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_thousand_updates_are_drawn_a_few_times(cx: &mut TestAppContext) {
    let mut room = open_chat("quota-often", &["--quota=never"], cx);
    let drawn = |room: &mut Room| room.panel.read_with(room.cx, |it, _| it.pictures.drawn());
    let before = drawn(&mut room);
    let often: Vec<_> = (0..1000).map(|it| told(&[f64::from(it % 90)])).collect();
    room.say_and_leave(&often.join("\n"));
    room.until(ChatState::Ready);
    room.cx.run_until_parked();
    let times = drawn(&mut room) - before;
    assert!(times < 200, "{times}");
    assert!(room.quota_said().1[1].1.starts_with("1 h: 9% used"));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_prompt_that_it_refuses_is_in_the_box_again_and_is_not_sent(cx: &mut TestAppContext) {
    let asked = format!("--quota={}", quota(&[30.0]));
    let mut room = open_chat("quota-refused", &[&asked], cx);
    let prompt = "exceed {\"resetsAt\": \"2100-01-02T03:04:05Z\"}";
    room.say_and_leave(prompt);
    room.until_chat("the refusal", |it| {
        it.session().unwrap().last_answer().is_some()
    });
    let says = room.says_of_the_end().unwrap();
    assert!(says.contains("the quota of your account is used up. It says that it can go on"));
    assert!(says.contains("Jan 2100") && says.contains("is in the box again"));
    assert_eq!(room.written(), prompt);
    assert_eq!(room.chat(Chat::state), Some(ChatState::Ready));
    // It is once: what the user takes out does not come back with the next news.
    let empty = |room: &mut Room| {
        room.panel.update(room.cx, |it, cx| {
            let document = it.prompt.read(cx).document().clone();
            document.update(cx, |it, cx| it.reload("", cx));
        });
    };
    empty(&mut room);
    let said_at = |room: &mut Room| room.chat(|it| it.quota().map(|it| it.said_at)).flatten();
    let before = said_at(&mut room);
    room.click(SIGN);
    assert!((0..400).any(|_| {
        room.cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
        said_at(&mut room) != before
    }));
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |_, cx| cx.notify());
    room.cx.run_until_parked();
    assert_eq!(room.written(), "");
    // It was not sent.
    let count = |room: &mut Room| {
        room.chat(|it| it.session().unwrap().conversation().entries().len())
            .unwrap()
    };
    assert_eq!(count(&mut room), 1);
    room.say("say hello");
    assert!(room.says_of_the_end().is_none());

    // Some say it in the chat too, or have a notice of it.
    let notice = json!({"sessionUpdate": "notice", "severity": "warning", "title": "Limit"});
    let prompt = format!("update {notice}\nsay No quota left\nexceed null");
    room.say_and_leave(&prompt);
    let refused = |room: &mut Room| {
        room.until_chat("the refusal", |it| {
            matches!(it.session().unwrap().last_answer(), Some(Err(_)))
        });
        room.says_of_the_end().unwrap()
    };
    assert!(refused(&mut room).contains("is in the box again"));
    assert_eq!(room.written(), prompt);

    // What the agent did something of is not written again.
    let did = count(&mut room);
    empty(&mut room);
    room.say_and_leave("say Half of it.\nexceed null");
    room.until_chat("the refusal", |it| {
        let count = it.session().unwrap().conversation().entries().len();
        count == did + 2 && it.state() == ChatState::Ready
    });
    let says = refused(&mut room);
    let none = "It does not say when it can go on. Nothing is sent again by itself.";
    assert!(says.ends_with(none), "{says}");
    assert_eq!((room.written(), count(&mut room)), (String::new(), did + 2));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn there_is_none_without_a_session(cx: &mut TestAppContext) {
    let asked = format!("--quota={}", quota(&[95.0]));
    let mut room = open("quota-out", &[&asked, "--signed-out"], cx);
    room.trust();
    room.click("agent-acme-fake");
    room.until(ChatState::Over);
    // The agent is there, and says it.
    for _ in 0..20 {
        room.cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(room.quota_said().1.is_empty() && !room.is_drawn_now(SIGN));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn send_stays_in_a_low_window_with_what_is_near_its_end(cx: &mut TestAppContext) {
    let mut room = open_chat("quota-low", &["--quota=never"], cx);
    room.say(&told(&[95.0; 20]));
    let text = ["line"; 12].join("\n");
    room.panel.update(room.cx, |it, cx| {
        let document = it.prompt.read(cx).document().clone();
        document.update(cx, |it, cx| it.reload(&text, cx));
    });
    for is_open in [false, true] {
        for height in [340.0, 420.0, 600.0, 900.0] {
            room.cx.simulate_resize(gpui::size(px(900.0), px(height)));
            room.cx.run_until_parked();
            assert!(room.is_drawn_now(if is_open { LINE } else { NEAR }));
            let send = room.cx.debug_bounds("agent-send").unwrap();
            assert!(send.bottom() <= px(height - 30.0), "{height}: {send:?}");
        }
        room.panel.update(room.cx, |it, cx| {
            it.is_usage_open = true;
            cx.notify();
        });
    }
    remove_machine(&room.folder.0);
}
