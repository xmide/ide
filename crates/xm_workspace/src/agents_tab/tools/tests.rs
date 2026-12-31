use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use gpui::{Entity, Modifiers, TestAppContext};

use super::*;
use crate::agents::tests::{wait_for_the_look, write_program};
use crate::agents_tab::roles::tests::{Room, declared};
use crate::{Agents, GoToAgentTools};

const ON: &str = "agents-tools-xmide-editor-on";
const OFF: &str = "agents-tools-xmide-editor-off";
const RUNS_OFF: &str = "agents-tools-xmide-runs-off";
const NONE: &str = "agents-tools-none";
const NOT_KNOWN: &str = "agents-tools-not-known";
const BY_PROGRAM: &str = "agents-tools-by-program";

impl Room<'_> {
    fn go_to_tools(&mut self) -> (Entity<AgentsTab>, Entity<Agents>) {
        self.cx.dispatch_action(GoToAgentTools);
        let agents = self.cx.update(|_, cx| Agents::global(cx));
        wait_for_the_look(&agents, self.cx);
        self.cx.run_until_parked();
        let tab = self
            .workspace
            .read_with(self.cx, |it, _| it.agents_tab.clone());
        (tab.unwrap().upgrade().unwrap(), agents)
    }

    /// Whether it is drawn, and not only was: what is there is as wide as the window leaves it. Of
    /// what is gone GPUI can still tell two widths, one of each of the frames that it draws in turn.
    fn is_drawn_now(&mut self, selector: &'static str) -> bool {
        let widths = [1100.0, 1050.0, 1000.0].map(|window| {
            self.cx.simulate_resize(gpui::size(px(window), px(2400.0)));
            self.cx.run_until_parked();
            self.cx.debug_bounds(selector).map(|it| it.size.width)
        });
        let [first, second, third] = widths;
        third.is_some() && first != second && second != third && first != third
    }

    /// What is kept of the agent, whole.
    fn kept(&self) -> Option<(PathBuf, String)> {
        let mut files = fs::read_dir(self.folder.0.join("sessions/agents")).ok()?;
        let file = files.next()?.unwrap().path();
        let text = fs::read_to_string(&file).unwrap();
        Some((file, text))
    }
}

#[gpui::test]
fn a_set_is_switched_with_the_keyboard_and_the_mouse(cx: &mut TestAppContext) {
    let mut room = Room::new("tools-switch", declared(), &[], cx);
    let (tab, _) = room.go_to_tools();
    assert!(room.is_drawn_now(ON) && room.is_drawn_now(NOT_KNOWN));
    assert!(!room.is_drawn(OFF) && !room.is_drawn(NONE));
    assert!(room.kept().is_none());

    room.enter();
    assert!(room.is_drawn_now(OFF) && !room.is_drawn_now(ON));
    let (_, text) = room.kept().unwrap();
    assert!(
        text.contains("[options.tools]\nxmide-editor = false"),
        "{text}"
    );
    // The one that can run something is off, and is another row.
    assert!(room.is_drawn_now(RUNS_OFF));
    room.cx.simulate_keystrokes("down up space");
    assert!(room.is_drawn_now(ON) && !room.is_drawn_now(OFF));
    assert!(room.kept().is_none());

    // A key that is held down does not switch it on and off.
    let keystroke = gpui::Keystroke::parse("enter").unwrap();
    room.cx.simulate_event(KeyDownEvent {
        keystroke,
        is_held: true,
    });
    assert!(room.kept().is_none());

    let at = room.cx.debug_bounds(ON).unwrap().center();
    room.cx.simulate_click(at, Modifiers::default());
    assert!(room.is_drawn_now(OFF));
    tab.read_with(room.cx, |it, _| assert_eq!(it.tools.problem, None));
    room.cx.simulate_keystrokes("down enter");
    assert!(room.is_drawn_now("agents-tools-xmide-runs-on") && room.is_drawn_now(OFF));
    assert!(room.kept().unwrap().1.contains("xmide-runs = true"));
}

#[gpui::test]
fn one_that_does_not_take_them_has_no_switch(cx: &mut TestAppContext) {
    let mut room = Room::new("tools-none", declared(), &[], cx);
    write_program(&room.folder.0.join("one"), "echo 1.0.0");
    let (tab, agents) = room.go_to_tools();
    let key = declared().key;
    let mut said = |takes: bool| {
        let folder = room.folder.0.clone();
        agents.update(room.cx, |it, cx| {
            let started = it.launch(&key, &folder).unwrap();
            it.set_takes_tools(&key, &started, takes, cx);
        });
        [ON, NOT_KNOWN, NONE].map(|it| room.is_drawn_now(it))
    };
    assert_eq!(said(true), [true, false, false]);
    assert_eq!(said(false), [false, false, true]);
    // The keyboard is not in a list that is gone.
    tab.update_in(room.cx, |it, window, cx| {
        assert!(it.query.focus_handle(cx).is_focused(window));
    });
    room.enter();
    assert!(room.kept().is_none());
}

/// Not by a program either, which would be a server too.
#[gpui::test]
fn one_that_takes_no_servers_has_none(cx: &mut TestAppContext) {
    let mut agent = declared();
    agent.takes_connectors = Some(false);
    let mut room = Room::new("tools-no-servers", agent, &[], cx);
    let program = std::env::current_exe().unwrap();
    room.cx
        .update(|_, cx| crate::lend_tools_by_program(&program, cx));
    write_program(&room.folder.0.join("one"), "echo 1.0.0");
    let (tab, _) = room.go_to_tools();
    assert_eq!(
        [ON, NOT_KNOWN, NONE].map(|it| room.is_drawn_now(it)),
        [false, false, true]
    );
    tab.update_in(room.cx, |it, window, cx| {
        it.focus_tools(cx);
        assert!(!it.tools.to_focus && !it.tools.focus.is_focused(window));
    });
}

#[gpui::test]
fn one_that_gets_them_by_a_program_has_switches_and_it_is_said(cx: &mut TestAppContext) {
    let mut room = Room::new("tools-by-program", declared(), &[], cx);
    let program = std::env::current_exe().unwrap();
    room.cx
        .update(|_, cx| crate::lend_tools_by_program(&program, cx));
    write_program(&room.folder.0.join("one"), "echo 1.0.0");
    let (_, agents) = room.go_to_tools();
    let key = declared().key;
    let mut said = |takes: Option<bool>| {
        let folder = room.folder.0.clone();
        agents.update(room.cx, |it, cx| {
            let started = it.launch(&key, &folder).unwrap();
            if let Some(takes) = takes {
                it.set_takes_tools(&key, &started, takes, cx);
            }
        });
        [ON, NOT_KNOWN, NONE, BY_PROGRAM].map(|it| room.is_drawn_now(it))
    };
    assert_eq!(said(None), [true, true, false, false]);
    assert_eq!(said(Some(true)), [true, false, false, false]);
    assert_eq!(said(Some(false)), [true, false, false, true]);
    room.enter();
    assert!(room.is_drawn_now(OFF));
}

#[gpui::test]
fn what_cannot_be_read_or_written_is_said_and_nothing_is_lent(cx: &mut TestAppContext) {
    let mut room = Room::new("tools-broken", declared(), &[], cx);
    let (tab, agents) = room.go_to_tools();
    let key = declared().key;
    let lent = |room: &mut Room| {
        let sets = room.cx.update(|_, cx| Workspace::agent_tool_sets(&key, cx));
        sets.len()
    };
    // Nothing can be written there.
    let sessions = room.folder.0.join("sessions");
    let set_mode = |mode: u32| {
        fs::create_dir_all(&sessions).unwrap();
        fs::set_permissions(&sessions, fs::Permissions::from_mode(mode)).unwrap();
    };
    set_mode(0o500);
    room.enter();
    set_mode(0o700);
    let problem = tab.read_with(room.cx, |it, _| it.tools.problem.clone());
    assert!(problem.unwrap().contains("cannot be written"));
    assert!(room.is_drawn_now("agents-tools-problem") && room.is_drawn_now(ON));
    assert_eq!(lent(&mut room), 1);

    room.go_to_tools();
    room.enter();
    assert_eq!(lent(&mut room), 0);
    room.enter();
    assert_eq!(lent(&mut room), 1);
    room.enter();
    let (file, _) = room.kept().unwrap();
    fs::write(&file, "?").unwrap();
    room.enter();
    assert!(room.is_drawn_now("agent-unreadable"));
    // It is still known what there is of it on this machine.
    wait_for_the_look(&agents, room.cx);
    agents.read_with(room.cx, |it, _| {
        assert!(it.installed(&key).is_some());
        assert!(it.options(&key).unwrap().is_err());
    });
    assert!(!room.is_drawn_now(OFF));
    assert_eq!(lent(&mut room), 0);
    assert_eq!(fs::read_to_string(&file).unwrap(), "?");
    // Put back, it is as if nothing was ever said, which is told before the button is pressed.
    let at = room.cx.debug_bounds("agent-put-all-back").unwrap().center();
    room.cx.simulate_click(at, Modifiers::default());
    assert!(room.is_drawn_now(ON) && !file.exists());
    assert_eq!(lent(&mut room), 1);
}
