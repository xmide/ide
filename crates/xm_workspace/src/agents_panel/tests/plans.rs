//! The plan of an agent, where it was said and in the line that stays in view.

use serde_json::{Value, json};

use super::*;
use crate::agent_plan::rows_of;

const LINE: &str = "agent-plan-line";
const ASKS: &str = "ask {\"toolCallId\": \"t\", \"title\": \"Run it\"}\n";

/// The line of a prompt that has the agent say its plan: a step for each sign.
pub(super) fn plan(states: &str) -> String {
    let step = |(index, state): (usize, char)| {
        let status = match state {
            'x' => "completed",
            '>' => "in_progress",
            _ => "pending",
        };
        json!({"content": format!("step {index}"), "priority": "medium", "status": status})
    };
    let steps: Vec<Value> = states.chars().enumerate().map(step).collect();
    format!(
        "update {}\n",
        json!({"sessionUpdate": "plan", "entries": steps})
    )
}

impl Room<'_> {
    /// Has the agent do what the lines say, up to where it asks something if it does.
    fn has_agent_do(&mut self, script: &str, until: ChatState) {
        self.say_and_leave(script.trim_end());
        self.until(until);
        if until == ChatState::Working {
            // It is so before the agent does anything.
            self.until_chat("what it asks", |it| it.asked().len() == 1);
        }
        self.cx.run_until_parked();
    }

    fn asked_first(&mut self) -> Option<xm_agents::PermissionId> {
        self.chat(|it| it.asked().first().map(|it| it.id)).flatten()
    }

    fn answer_first(&mut self) {
        let id = self.asked_first().unwrap();
        let chat = self.panel.read_with(self.cx, |it, _| it.chat.clone());
        chat.update(self.cx, |it, cx| it.answer(id, 0, cx));
    }

    fn end_asking(&mut self) {
        self.answer_first();
        self.until(ChatState::Ready);
        self.cx.run_until_parked();
    }

    /// The entry, how far it is and what is being done, as the line says.
    fn plan_line(&mut self) -> Option<(usize, String, Option<String>)> {
        self.panel.read_with(self.cx, |it, cx| it.plan_in_line(cx))
    }

    fn row_count(&mut self) -> usize {
        self.panel
            .read_with(self.cx, |it, _| it.messages.list().item_count())
    }
}

fn line(
    entry: usize,
    progress: &str,
    step: Option<&str>,
) -> Option<(usize, String, Option<String>)> {
    Some((entry, progress.into(), step.map(Into::into)))
}

#[gpui::test]
fn how_far_a_plan_is_stays_in_view_while_it_is_not_done(cx: &mut TestAppContext) {
    let mut room = open_chat("plan", &[], cx);
    assert!(room.plan_line().is_none());
    let script = plan("...") + "say Something.\n" + &plan("x>.") + ASKS;
    room.has_agent_do(&script, ChatState::Working);
    // Once, where it was said first.
    assert_eq!(room.row_count(), 4);
    assert_eq!(room.plan_line(), line(1, "1 of 3 done", Some("step 1")));
    assert!(room.is_drawn_now(LINE) && room.is_drawn_now("agent-plan-1"));
    // In a low window the question has the room.
    let size = room.cx.update(|window, _| window.viewport_size());
    room.cx.simulate_resize(gpui::size(size.width, px(400.0)));
    assert!(!room.is_drawn_now(LINE));
    room.cx.simulate_resize(size);
    // It ended, and left it so.
    room.end_asking();
    assert_eq!(room.plan_line(), line(1, "1 of 3 done, not finished", None));

    // The next turn has none until the agent says it. The one before stays.
    room.has_agent_do("say Something else.", ChatState::Ready);
    assert!(room.plan_line().is_none() && !room.is_drawn_now(LINE));
    let rows = room.row_count();
    room.has_agent_do(&(plan(">") + ASKS), ChatState::Working);
    // The prompt and the plan: the tool is that of before.
    assert_eq!(room.row_count(), rows + 2);
    assert_eq!(room.plan_line().unwrap().1, "0 of 1 done");
    let now = room.plan_line().unwrap().0;
    let left = room.chat(|it| (it.is_plan_left(1), it.is_plan_left(now)));
    assert_eq!(left, Some((true, false)));
    room.end_asking();
    room.has_agent_do(&(plan(">") + &plan("x") + ASKS), ChatState::Working);
    assert!(room.plan_line().is_none());
    room.end_asking();
    // Emptied by the agent.
    room.has_agent_do(&(plan(">") + &plan("") + ASKS), ChatState::Working);
    assert!(room.plan_line().is_none());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_click_on_the_line_goes_to_the_plan(cx: &mut TestAppContext) {
    let mut room = open_chat("plan-click", &[], cx);
    room.cx.simulate_resize(gpui::size(px(1200.0), px(1400.0)));
    let long = format!("say {}\n", "word ".repeat(400));
    let script = long.clone() + &plan(&("x".repeat(20) + ">" + &".".repeat(80)));
    room.has_agent_do(&(script + &long.repeat(3) + ASKS), ChatState::Working);
    let entry = room.plan_line().unwrap().0;
    let heading = "agent-plan-2";
    assert_eq!(entry, 2);
    assert!(!room.is_drawn_now(heading));
    let had = room.panel.update_in(room.cx, |it, window, cx| {
        window.focus(&it.prompt.focus_handle(cx));
        window.focused(cx)
    });
    room.click(LINE);
    let place = room.cx.debug_bounds(heading).unwrap();
    let list = room.cx.debug_bounds("agent-messages").unwrap();
    assert!(place.top() - list.top() < px(20.0) && place.top() >= list.top());
    let has = room
        .panel
        .update_in(room.cx, |_, window, cx| window.focused(cx));
    assert!(had == has && had.is_some());

    // All of it, and less again.
    let rows = room.row_count();
    room.click("agent-plan-fold-2");
    assert_eq!(room.row_count(), rows - 1 + rows_of(101, true));
    assert_eq!(room.cx.debug_bounds(heading).unwrap().top(), place.top());
    assert!(room.is_drawn_now("agent-step-2-0") && !room.is_drawn_now("agent-step-2-100"));
    room.panel.update(room.cx, |it, cx| {
        it.messages.toggle(2);
        cx.notify();
    });
    room.cx.run_until_parked();
    assert_eq!(room.row_count(), rows);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_is_read_stays_where_it_is_while_a_plan_grows(cx: &mut TestAppContext) {
    let mut room = open_chat("plan-reading", &[], cx);
    let long = format!("say {}\n", "word ".repeat(400));
    // The agent goes on after the answer, a thousand times at once.
    let more: String = (0..1000)
        .map(|it| plan(&(">".to_owned() + &".".repeat(it % 12))))
        .collect();
    let script = plan(">") + &long + ASKS + &more + ASKS;
    room.has_agent_do(&script, ChatState::Working);
    room.panel.update(room.cx, |it, cx| {
        it.messages.go_to_entry(2);
        cx.notify();
    });
    let held = "agent-message-2-0";
    let before = room.top();
    let place = room.cx.debug_bounds(held).unwrap().top();
    let first = room.asked_first();
    let drawn = |room: &mut Room| room.panel.read_with(room.cx, |it, _| it.pictures.drawn());
    let times = drawn(&mut room);
    room.answer_first();
    let panel = room.panel.clone();
    wait_until(&room.workspace, "the next question", room.cx, &|cx| {
        let chat = panel.read_with(cx, |it, _| it.chat.clone());
        chat.read_with(cx, |it, _| {
            let asked = it.chat().unwrap().asked();
            asked.first().is_some_and(|it| Some(it.id) != first)
        })
    });
    room.cx.run_until_parked();
    let times = drawn(&mut room) - times;
    assert!(times < 200, "{times}");
    // 999 % 12 more than the first.
    assert_eq!(room.plan_line(), line(1, "0 of 4 done", Some("step 0")));
    let now = room.cx.debug_bounds(held).unwrap().top();
    assert_eq!((room.top(), now), (before, place));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_subagent_has_the_line_of_its_own_plan(cx: &mut TestAppContext) {
    let mut room = open_chat("plan-subagent", &[], cx);
    let about = |state: &str| {
        let update = json!({"sessionUpdate": "subagent_update", "sessionId": "child",
            "title": "Looks", "state": {"state": state}});
        format!("in fake-1 {update}\n")
    };
    let of_child = plan("xx>").replacen("update ", "in child ", 1);
    let script = plan(">.") + &about("running") + &of_child + ASKS + &about("idle") + ASKS;
    room.has_agent_do(&script, ChatState::Working);
    assert_eq!(room.plan_line().unwrap().1, "0 of 2 done");
    room.panel.update_in(room.cx, |it, window, cx| {
        let key = it.rows(cx)[0].key;
        it.go_to_session(key, window, cx);
    });
    room.cx.run_until_parked();
    assert_eq!(room.plan_line(), line(0, "2 of 3 done", Some("step 2")));
    assert!(room.is_drawn_now(LINE));
    // It ended before the chat did.
    room.answer_first();
    room.until_chat("its end", |it| !it.open_subagent().unwrap().is_at_work());
    assert_eq!(room.plan_line().unwrap().1, "2 of 3 done, not finished");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_may_go_on_after_the_answer_is_not_left(cx: &mut TestAppContext) {
    let mut room = open_chat("plan-goes-on", &[], cx);
    let update = json!({"sessionUpdate": "subagent_update", "sessionId": "child",
        "title": "Looks", "state": {"state": "running"}});
    let script = plan(">.") + &format!("in fake-1 {update}");
    room.has_agent_do(&script, ChatState::Ready);
    assert_eq!(room.plan_line(), line(1, "0 of 2 done", Some("step 0")));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_the_agent_does_after_its_answer_is_not_left(cx: &mut TestAppContext) {
    let mut room = open_chat("plan-after", &[], cx);
    // It goes on with what a subagent brought, which has ended.
    let update = json!({"sessionUpdate": "subagent_update", "sessionId": "child",
        "title": "Looks", "state": {"state": "idle"}});
    let script = plan(">.") + &format!("in fake-1 {update}\nanswer\nsay More of it.");
    room.has_agent_do(&script, ChatState::Ready);
    room.until_chat("what comes after", Chat::may_go_on);
    assert_eq!(room.plan_line(), line(1, "0 of 2 done", Some("step 0")));
    // Until the agent is gone.
    let process = room.process().to_string();
    let killed = std::process::Command::new("kill").arg(process).status();
    assert!(killed.unwrap().success());
    room.until(ChatState::Over);
    assert_eq!(room.plan_line(), line(1, "0 of 2 done, not finished", None));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_plan_of_a_chat_of_before_is_as_it_was_left(cx: &mut TestAppContext) {
    let name = "plan-past";
    let folder = format!("xmide-agents-{name}-{}/work", std::process::id());
    let folder = std::env::temp_dir().canonicalize().unwrap().join(folder);
    let kept = json!([{"sessionId": "a", "title": "One", "cwd": folder, "script": plan("x>."),
        "updatedAt": "2020-01-02T03:04:05Z"}]);
    let mut room = open(name, &[&format!("--kept={kept}")], cx);
    room.trust();
    room.click("agent-past-acme-fake");
    room.until_chat("the list", |it| it.past_rows().len() == 1);
    room.cx.run_until_parked();
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    room.cx.run_until_parked();
    assert_eq!(room.plan_line(), line(0, "1 of 3 done, not finished", None));
    remove_machine(&room.folder.0);
}
