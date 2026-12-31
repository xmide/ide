//! What there is without a chat is chosen and used with the keyboard.

use super::install::{lacking, with_terminals};
use super::*;
use crate::agent_chat::AgentChat;
use crate::agents::tests::{key, wait_for_the_look, write_program};
use crate::agents_panel::choice::Choice;

const HALF_SECOND: Duration = Duration::from_millis(500);

impl Room<'_> {
    /// What is chosen, in a word and the id of its agent.
    pub(super) fn choice(&mut self) -> String {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, _| {
            let (what, key) = match it.choices.chosen() {
                None => return "nothing".into(),
                Some(Choice::Others) => return "others".into(),
                Some(Choice::Look) => return "look".into(),
                Some(Choice::Agent(key)) => ("agent", key),
                Some(Choice::Past(key)) => ("past", key),
                Some(Choice::Payers(key)) => ("payers", key),
                Some(Choice::PaidBy(key, None)) => ("own", key),
                Some(Choice::PaidBy(key, Some(_))) => ("key", key),
                Some(Choice::Terminal(key)) => ("terminal", key),
                Some(Choice::Install(key, ..)) => ("install", key),
                Some(Choice::Page(key, _)) => ("page", key),
            };
            format!("{what} {}", key.id)
        })
    }

    pub(super) fn after(&mut self, keys: &str) -> String {
        self.cx.simulate_keystrokes(keys);
        self.choice()
    }

    fn press_held_enter(&mut self) {
        self.cx.simulate_event(gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
            is_held: true,
        });
        self.cx.run_until_parked();
    }

    fn has_chat(&mut self) -> bool {
        self.state().is_some()
    }

    fn has_panel_the_keyboard(&mut self) -> bool {
        self.cx.run_until_parked();
        self.panel
            .update_in(self.cx, |it, window, _| it.focus_handle.is_focused(window))
    }
}

/// Two that can be started, two that lack their adapter, and one that is not here. In that order.
fn open_many<'a>(name: &str, cx: &'a mut TestAppContext) -> Room<'a> {
    let path = std::env::var("PATH").unwrap();
    let mut room = open_with_agents(name, cx, |it, cx| {
        it.pretend(agent("fake", &[]), found(), &path, cx);
        let other = DeclaredAgent {
            own_interface: None,
            ..agent("other", &[])
        };
        it.pretend(other, found(), &path, cx);
        let its = InstalledAgent {
            adapter: Some(Installed::NotFound),
            ..found()
        };
        it.pretend(lacking("lacks", "get it"), its.clone(), &path, cx);
        let mute = DeclaredAgent {
            own_interface: None,
            ..lacking("mute", "get more")
        };
        it.pretend(mute, its, &path, cx);
        it.pretend(agent("absent", &[]), not_found(), &path, cx);
    });
    room.let_pass(HALF_SECOND);
    room
}

#[gpui::test]
fn the_keys_go_through_all_that_there_is(cx: &mut TestAppContext) {
    let mut room = open_many("choice-all", cx);
    assert!(room.has_panel_the_keyboard());
    assert_eq!(room.choice(), "agent fake");
    for (key, chosen) in [
        ("up", "agent fake"),
        ("left", "agent fake"),
        ("right", "terminal fake"),
        ("right", "terminal fake"),
        ("left", "agent fake"),
        ("right", "terminal fake"),
        ("down", "past fake"),
        ("right", "past fake"),
        ("down", "agent other"),
        ("right", "agent other"),
        ("down", "past other"),
        // It is not started, so that nothing is done with its name.
        ("down", "terminal lacks"),
        ("down", "install lacks"),
        ("down", "install mute"),
        ("down", "others"),
        ("down", "look"),
        ("down", "look"),
        ("up", "others"),
        ("home", "agent fake"),
        ("end", "look"),
        // With another key they are of the window, and letters are nothing.
        ("shift-up", "look"),
        ("x", "look"),
        ("space", "look"),
    ] {
        assert_eq!(room.after(key), chosen, "{key}");
    }
    assert!(!room.has_chat() && room.written().is_empty());

    // Without a folder there is nothing to choose, though it was drawn before.
    room.after("up");
    room.let_pass(HALF_SECOND);
    room.workspace
        .update(room.cx, |it, _| it.machine = Some("ana@build".into()));
    room.cx.simulate_keystrokes("enter");
    room.cx.run_until_parked();
    let has_screen = |it: &Workspace, _: &App| it.agents_tab.is_some();
    assert!(!room.workspace.read_with(room.cx, has_screen));
    assert_eq!(room.after("home"), "others");
}

#[gpui::test]
fn enter_starts_the_chosen_agent_and_not_for_a_key_of_before(cx: &mut TestAppContext) {
    let mut room = open_many("choice-enter", cx);
    room.trust();
    room.press_held_enter();
    assert!(!room.has_chat(), "it was held since before");
    room.cx.simulate_keystrokes("down down enter");
    assert_eq!(room.chat(|it| it.agent.clone()), Some(key("acme", "other")));
    room.until(ChatState::Ready);
    room.cx.simulate_input("a draft");
    room.click("agent-leave");
    // It is that one still, and the keyboard is here. This Enter may be for the box.
    assert_eq!(room.choice(), "agent other");
    assert!(room.has_panel_the_keyboard());
    room.cx.simulate_keystrokes("enter");
    assert!(!room.has_chat());
    room.let_pass(HALF_SECOND);
    room.press_held_enter();
    assert!(!room.has_chat());
    room.cx.simulate_keystrokes("enter");
    assert!(room.has_chat());
    // Held on, it does not send what is in the box.
    room.until(ChatState::Ready);
    room.cx.simulate_keystrokes("enter");
    assert_eq!(room.written(), "a draft");
    // Nor are the keys for the agents while there is a chat.
    room.panel
        .update_in(room.cx, |it, window, _| window.focus(&it.focus_handle));
    room.cx.simulate_keystrokes("home");
    room.cx.dispatch_action(ShowAgents);
    room.cx.run_until_parked();

    // A chat that goes by itself had the keyboard in its box: nothing is typed there.
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, AgentChat::leave);
    assert!(room.has_panel_the_keyboard());
    assert_eq!(room.choice(), "agent other");
    room.cx.simulate_input("more");
    assert_eq!(room.written(), "a draft");

    // Who comes to the panel has a moment too.
    room.let_pass(HALF_SECOND);
    let elsewhere = room.cx.update(|window, cx| {
        let elsewhere = cx.focus_handle();
        window.focus(&elsewhere);
        elsewhere
    });
    room.let_pass(HALF_SECOND);
    assert!(!room.has_panel_the_keyboard());
    room.workspace
        .update_in(room.cx, |it, window, cx| it.show_agents(window, cx));
    drop(elsewhere);
    assert!(room.has_panel_the_keyboard());
    room.cx.simulate_keystrokes("enter");
    assert!(!room.has_chat());
    room.let_pass(HALF_SECOND);
    room.cx.simulate_keystrokes("enter");
    assert!(room.has_chat());
}

#[gpui::test]
fn the_question_about_the_folder_comes_as_with_a_click(cx: &mut TestAppContext) {
    let mut room = open_many("choice-folder", cx);
    room.cx.simulate_keystrokes("down enter");
    assert_eq!(room.state(), Some(ChatState::Asking));
    assert!(room.chat(Chat::is_listing).unwrap());
    room.answer("ssh-no");
    // The Enter that comes with the no is not for what is there now.
    assert_eq!(room.choice(), "past fake");
    assert!(room.has_panel_the_keyboard());
    room.cx.simulate_keystrokes("enter");
    assert!(!room.has_chat());
}

#[gpui::test]
fn the_chosen_one_is_the_same_when_others_come(cx: &mut TestAppContext) {
    let machine = machine("panel-choice");
    let agents = agents_of(&machine, cx);
    let mut room = open_with_agents("choice-late", cx, |it, cx| {
        for id in ["absent", "b", "c", "a"] {
            it.register(agent(id, &[]), cx);
        }
    });
    let look = |room: &mut Room, there: &[&str]| {
        for id in ["a", "b", "c"] {
            let _ = std::fs::remove_file(machine.join(id));
        }
        for id in there {
            write_program(&machine.join(id), "echo 1.0.0");
        }
        agents.update(room.cx, |it, cx| it.look_again(cx));
        wait_for_the_look(&agents, room.cx);
    };
    look(&mut room, &["b", "c"]);
    assert_eq!(room.after("down"), "past b");
    // One comes over it.
    room.let_pass(HALF_SECOND);
    look(&mut room, &["a", "b", "c"]);
    assert_eq!(room.choice(), "past b");
    room.cx.simulate_keystrokes("enter");
    assert!(!room.has_chat(), "they just moved");
    // It goes, and is chosen again when it is back.
    look(&mut room, &["a", "c"]);
    assert_eq!(room.choice(), "agent a");
    look(&mut room, &["b"]);
    assert_eq!(room.choice(), "past b");
    // One that the user changed stays in the list, though it cannot be started now.
    change_options("b", &mut room, |it| it.args = Some(vec!["--mine".into()]));
    look(&mut room, &["a", "c"]);
    assert_eq!(room.choice(), "install b");
    look(&mut room, &["a", "b", "c"]);

    // What looks for them stays while they are looked for, and looks once.
    room.after("end");
    room.let_pass(HALF_SECOND);
    let times = times_asked(&machine);
    std::fs::write(machine.join("wait"), "").unwrap();
    assert_eq!(room.after("enter"), "look");
    assert!(agents.read_with(room.cx, |it, _| it.is_looking()));
    assert_eq!(room.after("enter"), "look");
    std::fs::remove_file(machine.join("wait")).unwrap();
    wait_for_the_look(&agents, room.cx);
    assert_eq!(times_asked(&machine), times + 1);
    assert_eq!(room.choice(), "look");
    remove_machine(&machine);
}

#[gpui::test]
fn enter_does_what_a_click_does_with_the_rest(cx: &mut TestAppContext) {
    let mut room = open_many("choice-rest", cx);
    with_terminals("/bin/cat".into(), &mut room);
    room.let_pass(HALF_SECOND);
    room.cx.simulate_keystrokes("end up up up enter");
    assert_eq!(room.asked_over().unwrap().0, "get it");
    room.cx.simulate_keystrokes("escape");
    room.let_pass(HALF_SECOND);
    assert_eq!(room.after("home right"), "terminal fake");
    room.cx.simulate_keystrokes("enter");
    let asked = room.asked_over().unwrap().1;
    assert!(asked.contains("agent"), "{asked}");
    room.cx.simulate_keystrokes("escape");
    assert!(!room.has_chat());
    room.let_pass(HALF_SECOND);
    room.cx.simulate_keystrokes("end up enter");
    room.cx.run_until_parked();
    let has_screen = |it: &Workspace, _: &App| it.agents_tab.is_some();
    assert!(room.workspace.read_with(room.cx, has_screen));
}

#[gpui::test]
fn the_chosen_one_is_in_view(cx: &mut TestAppContext) {
    let mut room = open_many("choice-view", cx);
    room.cx.simulate_resize(gpui::size(px(800.0), px(330.0)));
    let is_in_view = |name: &'static str, room: &mut Room| {
        room.cx.run_until_parked();
        // It is scrolled to as it is drawn, and drawn there the next time.
        room.panel.update(room.cx, |_, cx| cx.notify());
        room.cx.run_until_parked();
        let list = room
            .panel
            .read_with(room.cx, |it, _| it.choices.scroll.bounds());
        let its = room.cx.debug_bounds(name).unwrap();
        its.top() >= list.top() && its.bottom() <= list.bottom()
    };
    assert!(!is_in_view("agents-look-again", &mut room));
    room.cx.simulate_keystrokes("end");
    assert!(is_in_view("agents-look-again", &mut room));
    assert!(!is_in_view("agent-acme-fake", &mut room));
    room.cx.simulate_keystrokes("up");
    assert!(is_in_view("agents-others", &mut room));
    room.cx.simulate_keystrokes("home");
    assert!(is_in_view("agent-acme-fake", &mut room));
    room.cx.simulate_resize(gpui::size(px(800.0), px(200.0)));
    room.cx.simulate_keystrokes("end home");
    assert!(!is_in_view("agent-acme-other", &mut room));
    room.cx.simulate_keystrokes("down down");
    assert!(is_in_view("agent-acme-other", &mut room));
    // Who scrolls away from it stays there.
    room.panel.update(room.cx, |it, cx| {
        it.choices.scroll.set_offset(point(px(0.0), px(0.0)));
        cx.notify();
    });
    assert!(!is_in_view("agent-acme-other", &mut room));
}

#[gpui::test]
fn enter_is_not_for_an_agent_that_just_came_in_view(cx: &mut TestAppContext) {
    let mut room = open_many("choice-in-view", cx);
    room.trust();
    room.cx.update(|window, _| window.activate_window());
    room.cx.run_until_parked();
    let is_for_none = |what: &str, room: &mut Room| {
        room.cx.run_until_parked();
        assert!(room.has_panel_the_keyboard(), "{what}");
        room.cx.simulate_keystrokes("enter");
        assert!(!room.has_chat(), "{what}");
        room.let_pass(HALF_SECOND * 2);
    };
    is_for_none("window", &mut room);
    // Another panel is in its place, and it has the keyboard still.
    let outline = SharedString::from(OutlinePanel::ID);
    room.workspace
        .update(room.cx, |it, cx| it.select_secondary_panel(&outline, cx));
    room.let_pass(HALF_SECOND * 2);
    let show = |it: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>| {
        it.show_agents(window, cx);
    };
    room.workspace.update_in(room.cx, show);
    is_for_none("panel", &mut room);
    room.cx.deactivate_window();
    room.let_pass(HALF_SECOND * 2);
    room.cx.update(|window, _| window.activate_window());
    is_for_none("window again", &mut room);
    // It would work in another folder than the user read.
    let other = TestFolder::new("agents-choice-in-view-2", &["other/a.txt"]);
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.open_folder(other.0.join("other"), window, cx).unwrap();
    });
    is_for_none("folder", &mut room);
    room.cx.simulate_keystrokes("enter");
    assert!(room.has_chat());
}

#[gpui::test]
fn enter_is_not_for_what_just_came_in_view_in_a_window_of_its_own(cx: &mut TestAppContext) {
    let mut room = open_many("choice-own-window", cx);
    room.trust();
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.pop_out_dock(PanelDock::Secondary, window, cx);
    });
    let own = room
        .workspace
        .read_with(room.cx, |it, _| it.dock_window(PanelDock::Secondary));
    let mut own = gpui::VisualTestContext::from_window(own.unwrap(), room.cx);
    own.update(|window, _| window.activate_window());
    own.dispatch_action(ShowAgents);
    own.run_until_parked();
    let pass = |own: &mut gpui::VisualTestContext| {
        own.executor().advance_clock(HALF_SECOND);
        own.run_until_parked();
    };
    pass(&mut own);
    own.deactivate_window();
    pass(&mut own);
    own.update(|window, _| window.activate_window());
    own.run_until_parked();
    own.simulate_keystrokes("enter");
    assert!(!room.has_chat());
    pass(&mut own);
    own.simulate_keystrokes("enter");
    assert!(room.has_chat());
}
