//! The list is asked for again: what is there stays until the answer, by its names.

use super::*;

const AGAIN: &str = "agent-past-again";
const HALF_SECOND: Duration = Duration::from_millis(500);
const SECOND: Duration = Duration::from_secs(1);

/// What the agents of a test keep, each time they are asked for it: a file, as they are several.
struct Kept {
    name: &'static str,
    file: PathBuf,
}

impl Kept {
    fn new(name: &'static str, ids: &[&str]) -> Self {
        let file = format!("xmide-kept-{name}-{}.json", std::process::id());
        let file = std::env::temp_dir().join(file);
        let kept = Self { name, file };
        kept.are(ids);
        kept
    }

    fn open<'a>(&self, args: &[&str], cx: &'a mut TestAppContext) -> Room<'a> {
        let file = format!("--kept-file={}", self.file.display());
        let mut room = open(self.name, &[&[&*file, "--kept-again"], args].concat(), cx);
        room.trust();
        room.click(LINK);
        room
    }

    /// Each is called as its id is.
    fn are(&self, ids: &[&str]) {
        let one = |id: &&str| {
            json!({"sessionId": id, "title": format!("Chat {id}"), "cwd": work_of(self.name),
                "script": "say old", "updatedAt": "2020-01-02T03:04:05Z"})
        };
        self.write(&ids.iter().map(one).collect());
    }

    fn write(&self, what: &Value) {
        let new = self.file.with_extension("new");
        std::fs::write(&new, what.to_string()).unwrap();
        std::fs::rename(new, &self.file).unwrap();
    }

    /// Who is asked answers once there is something again.
    fn holds(&self) {
        std::fs::remove_file(&self.file).unwrap();
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file);
    }
}

impl Room<'_> {
    /// Another chat with the agent, that has an answer. The list is not shown then.
    fn chat_beside(&mut self) -> Entity<AgentsPanel> {
        self.click("agent-new-chat");
        self.go_by(HALF_SECOND);
        self.click("agent-acme-fake");
        let chats = self
            .workspace
            .read_with(self.cx, |it, _| it.agent_chats.clone().unwrap());
        let panel = chats.read_with(self.cx, |it, _| it.panel().clone());
        self.of(&panel, |room| {
            room.until(ChatState::Ready);
            room.say("say done");
        });
        self.go_by(HALF_SECOND);
        panel
    }

    /// Whether the agent has the question, and not only the panel.
    fn is_asked_again(&mut self) -> bool {
        self.cx.run_until_parked();
        self.chat(|it| it.past().unwrap().is_looking_again())
            .unwrap()
    }

    fn lacks_open(&mut self) -> bool {
        self.panel.read_with(self.cx, |it, cx| {
            it.chat.read(cx).lacks_open(it.chat.entity_id(), cx)
        })
    }

    fn chosen_name(&mut self) -> String {
        self.cx.run_until_parked();
        let at = self.panel.read_with(self.cx, |it, _| it.past.chosen);
        self.past_names()[at].clone()
    }
}

#[gpui::test]
fn who_comes_back_to_the_list_sees_the_chat_that_was_made_beside_it(cx: &mut TestAppContext) {
    let kept = Kept::new("past-comes-back", &[]);
    let mut room = kept.open(&[], cx);
    room.until_past(0);
    assert!(!room.lacks_open());
    room.chat_beside();
    assert!(room.lacks_open());
    kept.are(&["fake-1"]);
    room.click("agent-chat-0");
    room.go_by(SECOND);
    room.until_past(1);
    assert_eq!(room.states_of(0).0, "Open here");
    assert!(!room.lacks_open());
}

/// An empty list is closed and Past Chats chosen again, once the agent keeps these. Another agent is
/// asked for it.
fn open_anew<'a>(kept: &Kept, ids: &[&str], cx: &'a mut TestAppContext) -> Room<'a> {
    let mut room = kept.open(&[], cx);
    room.until_past(0);
    room.chat_beside();
    room.click("agent-chat-0");
    room.go_by(SECOND);
    room.until_past(0);
    let process = room.process();
    room.click("agent-leave");
    kept.are(ids);
    room.click("agent-new-chat");
    room.go_by(HALF_SECOND);
    room.click(LINK);
    let chats = room
        .workspace
        .read_with(room.cx, |it, _| it.agent_chats.clone().unwrap());
    room.panel = chats.read_with(room.cx, |it, _| it.panel().clone());
    room.until_past(ids.len());
    assert_ne!(room.process(), process);
    room
}

#[gpui::test]
fn a_list_that_is_opened_anew_has_nothing_of_the_one_before(cx: &mut TestAppContext) {
    let kept = Kept::new("past-anew", &[]);
    let mut room = open_anew(&kept, &["fake-1"], cx);
    assert_eq!(room.states_of(0).0, "Open here");
    assert!(!room.lacks_open());
}

/// The agent has not saved it yet: that is said, and it can be asked for again.
#[gpui::test]
fn a_chat_that_the_agent_does_not_list_yet_is_asked_for_again(cx: &mut TestAppContext) {
    let kept = Kept::new("past-not-yet", &[]);
    let mut room = open_anew(&kept, &[], cx);
    assert!(room.nothing().contains("has no past chats"));
    assert!(room.lacks_open() && room.is_drawn_now("agent-past-more"));
    // Without rows it is what is chosen.
    assert!(!room.is_drawn_now(AGAIN));
    kept.are(&["fake-1"]);
    room.press_enter(false);
    room.go_by(SECOND);
    room.until_past(1);
    assert_eq!(room.states_of(0).0, "Open here");
    assert!(!room.lacks_open());
}

/// It can be one of those that are left out.
#[gpui::test]
fn a_list_that_is_cut_does_not_say_what_it_lacks(cx: &mut TestAppContext) {
    let ids: Vec<_> = (0..2001).map(|it| format!("no-{it}")).collect();
    let ids: Vec<_> = ids.iter().map(String::as_str).collect();
    let kept = Kept::new("past-cut", &ids);
    let mut room = kept.open(&["--page=3000"], cx);
    room.until_past(2000);
    room.chat_beside();
    assert!(!room.lacks_open());
}

#[gpui::test]
fn what_is_there_stays_until_the_answer_and_then_by_its_name(cx: &mut TestAppContext) {
    let kept = Kept::new("past-stays", &["a", "b", "c"]);
    let mut room = kept.open(&[], cx);
    room.until_past(3);
    room.cx.simulate_keystrokes("down");
    assert_eq!(room.chosen_name(), "Chat b");
    kept.holds();
    room.click(AGAIN);
    room.go_by(SECOND);
    assert!(room.is_asked_again());
    // Once at a time, whoever asks.
    room.click(AGAIN);
    room.cx.simulate_keystrokes("cmd-r");
    assert_eq!(room.past_names(), ["Chat a", "Chat b", "Chat c"]);
    assert_eq!(room.problem(), "");
    room.go_by(LATE);
    assert!(room.problem().contains("has not answered in 10 seconds"));
    assert_eq!(room.past_names(), ["Chat a", "Chat b", "Chat c"]);
    kept.are(&["new", "a", "b", "c"]);
    room.until_past(4);
    assert_eq!(room.problem(), "");
    assert_eq!(room.chosen_name(), "Chat b");
    // A click was for what was there.
    room.click("agent-past-1");
    assert!(room.is_listing());
    room.go_by(HALF_SECOND);

    // The chosen one is gone, and no key is for the one in its place.
    kept.holds();
    room.cx.simulate_keystrokes("cmd-r");
    room.go_by(SECOND);
    kept.are(&["new", "a", "c"]);
    room.until_past(3);
    room.press_enter(false);
    room.cx.simulate_keystrokes("backspace f2");
    assert!(room.is_listing() && !room.is_naming());
    assert!(room.asked_over().is_none());

    // What does not come leaves the rows, and says why.
    kept.write(&json!("none"));
    room.click(AGAIN);
    room.go_by(SECOND);
    room.until_failed();
    assert_eq!(room.past_names(), ["Chat new", "Chat a", "Chat c"]);
    assert!(room.is_drawn_now("agent-past-problem") && !room.is_drawn_now(AGAIN));
    kept.are(&["a"]);
    room.click("agent-past-more");
    room.go_by(SECOND);
    room.until_past(1);
    assert!(!room.is_drawn_now("agent-past-problem") && room.is_drawn_now(AGAIN));
    room.go_by(HALF_SECOND);
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    assert_eq!(room.copy_all(), "old");
}

#[gpui::test]
fn who_comes_by_often_asks_once_a_second(cx: &mut TestAppContext) {
    let kept = Kept::new("past-often", &["a"]);
    let mut room = kept.open(&[], cx);
    room.until_past(1);
    room.chats(2);
    room.show(1);
    room.go_by(SECOND);
    room.show(0);
    room.until_past(1);
    kept.holds();
    for _ in 0..3 {
        room.show(1);
        room.show(0);
        assert!(!room.is_asked_again());
    }
    room.go_by(SECOND);
    assert!(room.is_asked_again());
    kept.are(&["a", "b"]);
    room.until_past(2);
    // Not of a list that is not there any more.
    room.show(1);
    room.show(0);
    room.go_by(HALF_SECOND);
    room.click("agent-past-0");
    room.go_by(SECOND);
    room.until(ChatState::Ready);
}

#[gpui::test]
fn past_chats_goes_to_the_list_that_is_there(cx: &mut TestAppContext) {
    let kept = Kept::new("past-goes", &["a"]);
    let mut room = kept.open(&[], cx);
    room.until_past(1);
    let process = room.process();
    kept.are(&["a", "b"]);
    room.click("agent-new-chat");
    room.go_by(HALF_SECOND);
    room.click(LINK);
    // The rest of a double Enter is not for its first row.
    room.press_enter(false);
    room.go_by(SECOND);
    let own = room.panel.clone();
    assert_eq!(room.shown_of(&[own]), 0);
    room.until_past(2);
    assert_eq!((room.process(), room.is_listing()), (process, true));
    assert_eq!(room.count_places(), 1, "the other is gone");
}

#[gpui::test]
fn what_is_done_with_one_is_still_said(cx: &mut TestAppContext) {
    let kept = Kept::new("past-works", &["a", "b"]);
    let mut room = kept.open(&["--change=never"], cx);
    room.until_past(2);
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.pretend_yes(1, cx));
    kept.are(&["new", "a", "b"]);
    room.click(AGAIN);
    room.go_by(SECOND);
    room.until_past(3);
    assert_eq!(room.states_of(2).0, "Deleting\u{2026}");
    assert_eq!(room.states_of(1).0, "2 Jan 2020");
}

#[gpui::test]
fn the_rows_that_are_seen_stay_where_they_are(cx: &mut TestAppContext) {
    let ids: Vec<_> = (100..200).map(|it| it.to_string()).collect();
    let mut ids: Vec<_> = ids.iter().map(String::as_str).collect();
    let kept = Kept::new("past-scroll", &ids);
    let mut room = kept.open(&["--page=1000"], cx);
    room.until_past(100);
    let offset = |room: &mut Room| {
        room.cx.run_until_parked();
        room.panel.read_with(room.cx, |it, _| it.past.scrolled())
    };
    // At its start the new ones are seen.
    ids.insert(0, "new");
    kept.are(&ids);
    room.click(AGAIN);
    room.go_by(SECOND);
    room.until_past(101);
    assert_eq!(offset(&mut room), px(0.0));
    room.cx.simulate_keystrokes("end");
    let before = offset(&mut room);
    assert!(before < px(-1000.0));
    ids.splice(0..1, ["newer", "newest", "new"]);
    kept.are(&ids);
    room.click(AGAIN);
    room.go_by(SECOND);
    room.until_past(103);
    assert_eq!(offset(&mut room), before - px(52.0));
}
