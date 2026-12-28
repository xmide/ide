//! The notices of an agent and the compaction of its context, as lines of the conversation.

use serde_json::{Value, json};
use xm_agents::{CompactionStatus, EntryKind};

use super::*;

fn notice(severity: &str, title: &str) -> String {
    let update = json!({"sessionUpdate": "notice", "severity": severity, "title": title,
        "description": "Some more\nof it."});
    format!("update {update}\n")
}

fn compaction(status: &str, more: &Value) -> String {
    let mut update = json!({"sessionUpdate": "compaction_update", "compactionId": "c",
        "status": status});
    let more = more.as_object().unwrap().clone();
    update.as_object_mut().unwrap().extend(more);
    format!("update {update}\n")
}

fn summary(text: &str) -> Value {
    json!({"summary": [{"type": "text", "text": text}]})
}

const WAITS: &str = "ask {\"toolCallId\": \"t\", \"title\": \"Run it\"}\n";

impl Room<'_> {
    /// Has the agent do what the lines say and wait for the user then.
    fn tells(&mut self, script: &str) {
        self.say_and_leave(&(script.to_owned() + WAITS.trim_end()));
        self.until_chat("its question", |it| it.asked().len() == 1);
        self.cx.run_until_parked();
    }

    fn lets_it_end(&mut self) {
        let chat = self.panel.read_with(self.cx, |it, _| it.chat.clone());
        chat.update(self.cx, |it, cx| {
            let id = it.chat().unwrap().asked()[0].id;
            it.answer(id, 0, cx);
        });
        self.until(ChatState::Ready);
        self.cx.run_until_parked();
    }

    fn compaction_now(&mut self, entry: usize) -> CompactionStatus {
        let status = self.chat(|it| {
            let conversation = it.seen().unwrap().conversation();
            match conversation.entries()[entry].kind() {
                EntryKind::Compaction(it) => it.status,
                _ => panic!("not a compaction"),
            }
        });
        status.unwrap()
    }

    fn count_entries(&mut self) -> usize {
        self.chat(|it| it.seen().unwrap().conversation().entries().len())
            .unwrap()
    }

    pub(super) fn count_rows(&mut self) -> usize {
        self.panel
            .read_with(self.cx, |it, _| it.messages.list().item_count())
    }

    fn high(&mut self, name: &'static str) -> gpui::Pixels {
        self.cx.debug_bounds(name).unwrap().size.height
    }
}

#[gpui::test]
fn a_notice_is_a_line_and_one_that_comes_again_is_the_same(cx: &mut TestAppContext) {
    let mut room = open_chat("notice", &[], cx);
    let tries = notice("warning", "Tries again").repeat(500);
    room.tells(&("say One.\n".to_owned() + &tries + "say Two.\n"));
    // The prompt, the two answers, the notice and the tool.
    assert_eq!(room.count_entries(), 5);
    assert!(room.is_drawn_now("agent-message-2-0"));
    // It is not of the answer: this is the prompt.
    let copied = room.panel.update(room.cx, |it, cx| {
        it.select_all_messages(cx);
        it.copy_messages(cx);
        cx.read_from_clipboard().unwrap().text().unwrap()
    });
    let count = |text: &str| copied.matches(text).count();
    assert_eq!((count("One."), count("Tries again")), (2, 500));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_great_many_notices_are_drawn_where_they_are_seen(cx: &mut TestAppContext) {
    let mut room = open_chat("notices", &[], cx);
    let many: String = (0..10_000)
        .map(|it| notice("error", &format!("of x{it}")))
        .collect();
    room.tells(&many);
    assert_eq!(room.count_entries(), 10_002);
    assert!(room.is_drawn_now("agent-message-10000-0"));
    assert!(!room.is_drawn_now("agent-message-5000-0"));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_compaction_is_a_line_that_opens_with_what_the_agent_goes_on_with(cx: &mut TestAppContext) {
    let mut room = open_chat("compaction", &[], cx);
    let none = json!({});
    room.tells(&compaction("in_progress", &none));
    assert_eq!(room.compaction_now(1), CompactionStatus::InProgress);
    assert_eq!(room.count_entries(), 3);
    let (line, more) = ("agent-message-1-0", "agent-summary-1");
    assert!(room.is_drawn_now(line) && !room.is_drawn_now(more));
    let low = room.high(line);
    // No end of it was told.
    room.lets_it_end();
    assert_eq!(room.compaction_now(1), CompactionStatus::Left);

    // It is told later, where it is.
    let long = "word ".repeat(2000);
    room.tells(&compaction("completed", &summary(&long)));
    assert_eq!(room.compaction_now(1), CompactionStatus::Completed);
    let rows = room.count_rows();
    room.panel.update(room.cx, |it, cx| {
        it.messages.go_to_entry(1);
        cx.notify();
    });
    room.cx.run_until_parked();
    assert!(room.high(line) > low);
    assert!(!room.is_drawn_now("agent-message-1-1"));
    room.click(more);
    assert!(room.is_drawn_now("agent-message-1-1") && room.count_rows() > rows + 1);
    room.lets_it_end();
    // Another in its place, which is shorter, while all of the first is selected.
    room.panel
        .update(room.cx, |it, cx| it.select_all_messages(cx));
    room.tells(&compaction("completed", &summary("Short.")));
    let copied = room.panel.update(room.cx, |it, cx| {
        it.select_all_messages(cx);
        it.copy_messages(cx);
        cx.read_from_clipboard().unwrap().text().unwrap()
    });
    // In the prompt and in the summary.
    assert_eq!(copied.matches("Short.").count(), 2);
    let is_first = |it: &str| it.trim().starts_with("word word");
    assert!(!copied.lines().any(is_first));
    room.click(more);
    assert!(!room.is_drawn_now("agent-message-1-1"));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_compaction_of_a_subagent_is_left_when_that_ends(cx: &mut TestAppContext) {
    let mut room = open_chat("compaction-child", &[], cx);
    let about = |state: &str| {
        let update = json!({"sessionUpdate": "subagent_update", "sessionId": "child",
            "title": "Looks", "state": {"state": state}});
        format!("in fake-1 {update}\n")
    };
    let of_child = compaction("in_progress", &json!({})).replacen("update ", "in child ", 1);
    room.tells(&(about("running") + &of_child + WAITS + &about("idle")));
    room.panel.update_in(room.cx, |it, window, cx| {
        let key = it.rows(cx)[0].key;
        it.go_to_session(key, window, cx);
    });
    room.cx.run_until_parked();
    assert!(room.is_drawn_now("agent-message-0-0"));
    assert_eq!(room.chat(Chat::is_compaction_left), Some(false));
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| {
        let id = it.chat().unwrap().asked()[0].id;
        it.answer(id, 0, cx);
    });
    room.until_chat("its end", |it| !it.open_subagent().unwrap().is_at_work());
    assert_eq!(room.chat(Chat::is_compaction_left), Some(true));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_compaction_between_two_prompts_goes_on(cx: &mut TestAppContext) {
    let mut room = open_chat("compaction-idle", &[], cx);
    let script = "answer\n".to_owned() + &compaction("in_progress", &json!({}));
    room.say_and_leave(script.trim_end());
    room.until(ChatState::Ready);
    room.until_chat("the compaction", |it| {
        it.seen().unwrap().conversation().entries().len() == 2
    });
    assert_eq!(room.compaction_now(1), CompactionStatus::InProgress);
    assert_eq!(room.chat(Chat::is_compaction_left), Some(false));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_compaction_of_a_chat_of_before_is_where_it_was(cx: &mut TestAppContext) {
    let name = "compaction-past";
    let folder = format!("xmide-agents-{name}-{}/work", std::process::id());
    let folder = std::env::temp_dir().canonicalize().unwrap().join(folder);
    let script = "say One.\n".to_owned() + &compaction("completed", &summary("It.")) + "say Two.";
    let kept = json!([{"sessionId": "a", "title": "One", "cwd": folder, "script": script,
        "updatedAt": "2020-01-02T03:04:05Z"}]);
    let mut room = open(name, &[&format!("--kept={kept}")], cx);
    room.trust();
    room.click("agent-past-acme-fake");
    room.until_chat("the list", |it| it.past_rows().len() == 1);
    room.cx.run_until_parked();
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    room.cx.run_until_parked();
    assert_eq!(room.count_entries(), 3);
    assert_eq!(room.compaction_now(1), CompactionStatus::Completed);
    room.click("agent-summary-1");
    assert!(room.is_drawn_now("agent-message-1-1"));
    remove_machine(&room.folder.0);
}
