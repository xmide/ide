//! Several chats in a window (`agent_chats.rs`).

use serde_json::json;

use super::*;
use crate::ShowAgentTree;

mod account;
mod line;

const HALF_SECOND: Duration = Duration::from_millis(500);
const STATUS: &str = "agent-status";
const FIRST_ANSWER: &str = "agent-answer-0";
/// The agent asks something, and does the rest once that is answered.
const ASKS: &str = "ask {\"toolCallId\": \"t\", \"title\": \"Run it\"}\nsay done";

/// How chats end.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    FolderLeft,
    WindowClosed,
    Quit,
    TrustTaken,
}

impl Room<'_> {
    /// Another chat, which is not shown: its panel.
    pub(super) fn add_chat(&mut self) -> Entity<AgentsPanel> {
        self.workspace.update_in(self.cx, |it, window, cx| {
            let chats = it.agent_chats.clone().unwrap();
            chats.update(cx, |it, cx| it.add(window, cx))
        })
    }

    /// The panels of so many chats, each with an agent that takes a prompt. The first is shown.
    pub(super) fn chats(&mut self, count: usize) -> Vec<Entity<AgentsPanel>> {
        let mut all = vec![self.panel.clone()];
        for _ in 1..count {
            let panel = self.add_chat();
            self.start_in(&panel, "fake");
            self.of(&panel, |room| room.until(ChatState::Ready));
            all.push(panel);
        }
        all
    }

    pub(super) fn start_in(&mut self, panel: &Entity<AgentsPanel>, id: &str) {
        let key = agent(id, &[]).key;
        let chat = panel.read_with(self.cx, |it, _| it.chat.clone());
        chat.update(self.cx, |it, cx| it.start(key, Aim::New, cx));
        self.cx.run_until_parked();
    }

    /// What is done with the chat of `panel` as with that of the room, shown or not.
    pub(super) fn of<R>(
        &mut self,
        panel: &Entity<AgentsPanel>,
        act: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let own = std::mem::replace(&mut self.panel, panel.clone());
        let done = act(self);
        self.panel = own;
        done
    }

    pub(super) fn asks_in(&mut self, panel: &Entity<AgentsPanel>) {
        self.of(panel, |room| {
            room.say_and_leave(ASKS);
            room.until_needs_user(1);
        });
    }

    fn until_needs_user(&mut self, count: usize) {
        let chat = self.panel.read_with(self.cx, |it, _| it.chat.clone());
        wait_until(&self.workspace, "what is asked", self.cx, &|cx| {
            chat.read_with(cx, |it, _| it.needs_user()) == count
        });
        self.cx.run_until_parked();
    }

    /// How many answers each waits for.
    fn asked_in(&mut self, all: &[Entity<AgentsPanel>]) -> Vec<usize> {
        let count = |it: &Entity<AgentsPanel>| {
            let chat = it.read_with(self.cx, |it, _| it.chat.clone());
            chat.read_with(self.cx, |it, _| it.needs_user())
        };
        all.iter().map(count).collect()
    }

    /// Which of these is shown.
    pub(super) fn shown_of(&mut self, all: &[Entity<AgentsPanel>]) -> usize {
        self.cx.run_until_parked();
        let chats = self
            .workspace
            .read_with(self.cx, |it, _| it.agent_chats.clone());
        let shown = chats
            .unwrap()
            .read_with(self.cx, |it, _| it.panel().clone());
        all.iter().position(|it| *it == shown).unwrap()
    }

    pub(super) fn show(&mut self, at: usize) {
        self.workspace.update_in(self.cx, |it, window, cx| {
            it.show_agent_chat(at, window, cx);
        });
        self.cx.run_until_parked();
    }

    fn count_on_tab(&mut self) -> Option<usize> {
        self.workspace
            .read_with(self.cx, |it, cx| it.panel_badge(AgentsPanel::ID, None, cx))
    }

    /// What the status bar says.
    fn status(&mut self) -> Option<String> {
        self.workspace.read_with(self.cx, |it, cx| it.who_asks(cx))
    }

    pub(super) fn go_by(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.cx.run_until_parked();
    }
}

/// Processes that are ended with a test that fails: they do not end by themselves.
#[derive(Default)]
struct Processes(Vec<u32>);

impl Drop for Processes {
    fn drop(&mut self) {
        if std::thread::panicking() {
            for process in self.0.iter().filter(|it| is_there(**it)) {
                xm_process::kill_group(*process);
            }
        }
    }
}

/// So many chats, all with an agent that does not end by itself: one at work that asks, one that
/// is being started, one that was left with another in its place, and so on. All of them end.
fn all_end(count: usize, way: Way, cx: &mut TestAppContext) {
    let gate = TestFolder::new(&format!("agents-gate-{way:?}-{count}"), &["a"]);
    let wait = format!("--wait={}", gate.0.join("go").display());
    let path = std::env::var("PATH").unwrap();
    let mut room = open_with_agents(&format!("end-{way:?}-{count}"), cx, |it, cx| {
        it.pretend(agent("fake", &["--stay"]), found(), &path, cx);
        it.pretend(agent("slow", &["--stay", &wait]), found(), &path, cx);
    });
    room.trust();
    let mut processes = Processes::default();
    for at in 0..count {
        let panel = match at {
            0 => room.panel.clone(),
            _ => room.add_chat(),
        };
        let is_slow = at % 3 == 1;
        room.start_in(&panel, if is_slow { "slow" } else { "fake" });
        room.of(&panel, |room| match at % 3 {
            0 => {
                room.until(ChatState::Ready);
                room.say_and_leave(ASKS);
                room.until_needs_user(1);
            }
            1 => room.until(ChatState::Starting),
            _ => {
                room.until(ChatState::Ready);
                processes.0.push(room.process());
                room.start_in(&panel, "fake");
                room.until(ChatState::Ready);
            }
        });
        processes.0.push(room.of(&panel, |room| room.process()));
    }
    assert!(processes.0.iter().all(|it| is_there(*it)));
    let started = Instant::now();
    match way {
        Way::FolderLeft => room.workspace.update_in(room.cx, |it, window, cx| {
            it.close_folder(window, cx);
        }),
        Way::WindowClosed => assert!(room.cx.simulate_close()),
        Way::Quit => TestAppContext::update(room.cx, |cx| cx.shutdown()),
        Way::TrustTaken => {
            let trusted = TrustedFolders::new(Some(&room.sessions.0));
            trusted.forget(&room.work()).unwrap();
            room.cx.update(|_, cx| {
                cx.default_global::<crate::agent_trust::AgentsAsked>();
            });
        }
    }
    if matches!(way, Way::WindowClosed | Way::Quit) {
        // Nobody is there to wait for them.
        let left: Vec<_> = processes.0.iter().filter(|it| is_there(**it)).collect();
        assert!(left.is_empty(), "{left:?}");
        return;
    }
    for process in &processes.0 {
        room.until_gone(*process);
    }
    // They were given the same three seconds, and not one after the other.
    let took = started.elapsed();
    assert!(took < Duration::from_secs(8), "{took:?}");
    assert_eq!(room.count_on_tab(), None);
}

macro_rules! all_end {
    ($($name:ident: $count:literal, $way:ident;)*) => {
        $(#[gpui::test]
        fn $name(cx: &mut TestAppContext) {
            all_end($count, Way::$way, cx);
        })*
    };
}

all_end! {
    one_chat_ends_with_its_folder: 1, FolderLeft;
    three_chats_end_with_their_folder: 3, FolderLeft;
    ten_chats_end_with_their_folder: 10, FolderLeft;
    one_chat_ends_with_the_window: 1, WindowClosed;
    three_chats_end_with_the_window: 3, WindowClosed;
    ten_chats_end_with_the_window: 10, WindowClosed;
    one_chat_ends_with_the_application: 1, Quit;
    three_chats_end_with_the_application: 3, Quit;
    ten_chats_end_with_the_application: 10, Quit;
    one_chat_ends_when_its_folder_is_not_trusted_any_more: 1, TrustTaken;
    three_chats_end_when_their_folder_is_not_trusted_any_more: 3, TrustTaken;
    ten_chats_end_when_their_folder_is_not_trusted_any_more: 10, TrustTaken;
}

#[gpui::test]
fn the_first_that_hears_that_the_application_quits_ends_the_agents_of_all(cx: &mut TestAppContext) {
    let mut room = open_chat("several-quit", &["--stay"], cx);
    let all = room.chats(3);
    let its = |it| room.of(it, |room| room.process());
    let processes = Processes(all.iter().map(its).collect());
    let chat = all[1].read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.end_all(cx));
    assert!(!processes.0.iter().any(|it| is_there(*it)));
}

#[gpui::test]
fn a_question_of_a_chat_that_is_not_shown_is_answered_by_nothing_and_led_to(
    cx: &mut TestAppContext,
) {
    let mut room = open_chat("several-question", &[], cx);
    let all = room.chats(2);
    room.click("agent-prompt");
    room.cx.simulate_input("a draft");
    assert!(!room.is_drawn(STATUS) && !room.is_drawn("dock-tab-badge-agents"));
    room.asks_in(&all[1]);
    assert_eq!(room.count_on_tab(), Some(1));
    assert!(room.is_drawn(STATUS) && room.is_drawn("dock-tab-badge-agents"));
    assert!(!room.is_drawn("agent-question"));

    // The keys are for the one that is shown, whose agent gets what is written.
    room.go_by(HALF_SECOND);
    room.cx.simulate_keystrokes("down up enter");
    room.until(ChatState::Ready);
    assert!(room.copy_all().starts_with("a draft"));
    room.cx.simulate_input("another");
    assert_eq!(room.asked_in(&all), [0, 1]);

    // A click leads to it. It is new to the user, and has the keyboard.
    room.click(STATUS);
    assert_eq!(room.shown_of(&all), 1);
    room.cx.simulate_keystrokes("down enter");
    room.click(FIRST_ANSWER);
    assert_eq!(room.asked_in(&all), [0, 1]);
    // So it is each time that it comes in view again.
    room.go_by(HALF_SECOND);
    room.show(0);
    assert!(!room.is_drawn_now("agent-question"));
    assert_eq!(room.written(), "another");
    room.show(1);
    room.click(FIRST_ANSWER);
    assert_eq!(room.asked_in(&all), [0, 1]);
    room.go_by(HALF_SECOND);
    room.click(FIRST_ANSWER);
    assert_eq!(room.asked_in(&all), [0, 0]);
    room.of(&all[1], |room| {
        room.until(ChatState::Ready);
        assert!(room.copy_all().ends_with("done"));
        assert_eq!(room.written(), "");
    });
    assert!(!room.copy_all().contains("done"));
    assert_eq!(room.count_on_tab(), None);
    assert!(room.status().is_none() && !room.is_drawn_now("dock-tab-badge-agents"));
}

#[gpui::test]
fn those_that_ask_are_shown_in_turn(cx: &mut TestAppContext) {
    let mut room = open_chat("several-turn", &[], cx);
    let all = room.chats(4);
    for at in [1, 3] {
        room.asks_in(&all[at]);
    }
    assert_eq!(room.count_on_tab(), Some(2));
    assert_eq!(room.status().unwrap(), "2 chats wait for your answer");
    for shown in [1, 3, 1] {
        room.click(STATUS);
        assert_eq!(room.shown_of(&all), shown);
    }
    // Out of view, the one that is shown comes first.
    let outline = |room: &mut Room| {
        room.workspace.update(room.cx, |it, cx| {
            it.select_secondary_panel(&OutlinePanel::ID.into(), cx);
        });
    };
    outline(&mut room);
    room.click(STATUS);
    assert_eq!(room.shown_of(&all), 1);
    // The count on the tab leads there too.
    outline(&mut room);
    room.show(0);
    room.click("dock-tab-agents");
    assert_eq!(room.shown_of(&all), 1);
    assert!(room.is_drawn_now("agent-question"));
    room.click("dock-tab-agents");
    assert_eq!(room.shown_of(&all), 3);

    // One that is left does not ask any more.
    room.of(&all[3], |room| {
        let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
        chat.update(room.cx, |it, cx| it.leave(cx));
    });
    assert_eq!(room.count_on_tab(), Some(1));
    assert_eq!(room.status().unwrap(), "The fake waits for your answer");
    room.click(STATUS);
    assert_eq!(room.shown_of(&all), 1);
    // The only one is as it was when it is asked for again: a click is for it at once.
    room.go_by(HALF_SECOND);
    room.click(STATUS);
    assert_eq!(room.shown_of(&all), 1);
    room.click(FIRST_ANSWER);
    assert_eq!(room.count_on_tab(), None);
}

#[gpui::test]
fn the_keyboard_goes_to_the_chat_that_is_shown_only_from_the_one_before(cx: &mut TestAppContext) {
    let mut room = open_chat("several-keyboard", &[], cx);
    let all = room.chats(2);
    room.click("agent-prompt");
    room.show(1);
    room.cx.simulate_input("second");
    let written = |room: &mut Room| [0, 1].map(|at| room.of(&all[at], |room| room.written()));
    assert_eq!(written(&mut room), ["", "second"]);
    // It is where the user writes otherwise, and stays there.
    let file = room.folder.0.join("work/a.txt");
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.open_file(file, window, cx);
    });
    room.show(0);
    room.cx.simulate_input("x");
    assert_eq!(written(&mut room), ["", "second"]);
}

#[gpui::test]
fn what_waits_in_a_chat_that_is_not_shown_goes_to_its_agent(cx: &mut TestAppContext) {
    let mut room = open_chat("several-waits", &[], cx);
    let all = room.chats(2);
    room.asks_in(&all[0]);
    room.click("agent-prompt");
    room.cx.simulate_input("say after");
    room.cx.simulate_keystrokes("enter");
    room.cx.run_until_parked();
    room.show(1);
    room.cx.simulate_input("of the second");
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| {
        let id = it.chat().unwrap().asked()[0].id;
        it.answer(id, 0, cx);
    });
    wait_until(&room.workspace, "the next answer", room.cx, &|cx| {
        chat.read_with(cx, |it, _| {
            let session = it.chat().unwrap().session().unwrap();
            format!("{:?}", session.conversation().entries()).contains("\"after\"")
        })
    });
    assert_eq!(room.shown_of(&all), 1);
    let entries = room.of(&all[1], |room| {
        assert_eq!(room.written(), "of the second");
        room.chat(|it| it.session().unwrap().conversation().entries().len())
    });
    assert_eq!(entries, Some(0));
}

#[gpui::test]
fn the_tree_and_the_commands_are_of_the_chat_that_is_shown(cx: &mut TestAppContext) {
    let mut room = open_chat("several-tree", &[], cx);
    let all = room.chats(3);
    let tell = |room: &mut Room, at: usize, count: usize| {
        let child = |at| {
            let said = json!({"sessionUpdate": "subagent_update", "sessionId": format!("c{at}"),
                "title": format!("c{at}"), "state": {"state": "running"}});
            format!("update {said}")
        };
        let script: Vec<_> = (0..count).map(child).collect();
        room.of(&all[at], |room| {
            room.say_and_leave(&script.join("\n"));
            room.until(ChatState::Ready);
        });
    };
    tell(&mut room, 0, 1);
    tell(&mut room, 1, 2);
    room.cx.dispatch_action(ShowAgentTree);
    let tree = room.workspace.read_with(room.cx, |it, _| {
        it.agent_tree.as_ref().unwrap().upgrade().unwrap()
    });
    let placed = |room: &mut Room| {
        room.cx.run_until_parked();
        tree.read_with(room.cx, |it, _| it.placed().len())
    };
    assert_eq!(placed(&mut room), 1);
    room.go_by(HALF_SECOND);
    room.click("agent-card-0");
    let of_first = tree.read_with(room.cx, |it, _| it.chosen).unwrap();
    assert!(of_first.key.is_some());
    room.workspace
        .read_with(room.cx, |it, cx| assert!(it.is_subagent_read(cx)));

    // The keys of its cards are the same as those of the first.
    room.show(1);
    assert_eq!(placed(&mut room), 2);
    let chosen = tree.read_with(room.cx, |it, _| it.chosen).unwrap();
    assert_eq!(chosen.key, None);
    // They were not there until now.
    room.click("agent-card-0");
    let is_read = |room: &mut Room| {
        let its = |it: &Workspace, cx: &App| [it.has_subagents(cx), it.is_subagent_read(cx)];
        room.workspace.read_with(room.cx, its)
    };
    assert_eq!(is_read(&mut room), [true, false]);
    // A card of the first opens nothing of the second, though its key is there.
    tree.update_in(room.cx, |it, window, cx| {
        assert!(it.card_of(of_first.key) != of_first);
        it.open(of_first, false, window, cx);
    });
    assert_eq!(is_read(&mut room), [true, false]);
    room.go_by(HALF_SECOND);
    room.click("agent-card-0");
    assert_eq!(is_read(&mut room), [true, true]);
    // What it says after that is drawn, and nothing of the one before.
    tell(&mut room, 0, 5);
    tell(&mut room, 1, 3);
    assert_eq!(placed(&mut room), 3);
    room.show(2);
    assert_eq!(is_read(&mut room), [false, false]);
    room.show(0);
    assert_eq!((placed(&mut room), is_read(&mut room)), (5, [true, true]));

    // What it asks is not seen while a subagent is read: it comes before that of the others.
    for panel in &all[..2] {
        room.asks_in(panel);
    }
    // The tab leads to the others though the subagent stays.
    for shown in [1, 0] {
        room.click("dock-tab-agents");
        assert_eq!(room.shown_of(&all), shown);
    }
    room.click(STATUS);
    assert_eq!(room.shown_of(&all), 0);
    assert_eq!(is_read(&mut room), [true, false]);
}
