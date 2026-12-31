//! Which agents are listed without a chat, and what a click on them does while they change.

use std::fs;

use xm_project::{KeptOwnAgents, OwnAgent};

use super::*;
use crate::DeclaredAdapter;
use crate::agents::tests::{wait_for_the_look, write_program};
use crate::agents_panel::offered::Offered;
use crate::agents_tab::Row;

impl Room<'_> {
    /// The agents that are drawn, from the top.
    fn listed(&mut self) -> Vec<String> {
        self.cx.run_until_parked();
        let rows = self.panel.read_with(self.cx, |it, _| {
            let rows = it.offered.rows.iter().map(|(key, _)| key.clone());
            rows.collect::<Vec<_>>()
        });
        rows.iter().map(|key| key.id.to_string()).collect()
    }

    fn others(&mut self) -> usize {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, _| it.offered.others)
    }

    pub(super) fn is_drawn(&mut self, name: &'static str) -> bool {
        self.cx.run_until_parked();
        self.cx.debug_bounds(name).is_some()
    }

    /// Whether the Agents screen is open.
    fn has_screen(&mut self) -> bool {
        self.cx.run_until_parked();
        let tab = self.workspace.read_with(self.cx, |it, _| {
            it.agents_tab.as_ref().and_then(WeakEntity::upgrade)
        });
        tab.is_some()
    }
}

#[gpui::test]
fn those_that_can_be_started_are_first_and_the_others_are_a_number(cx: &mut TestAppContext) {
    let mut room = open_with_agents("offered", cx, |it, cx| {
        for at in 10..57 {
            it.pretend(agent(&format!("a{at}"), &[]), not_found(), "/", cx);
        }
        let mut lacks = agent("b-lacks", &[]);
        lacks.adapter = Some(DeclaredAdapter {
            program: "speaker".into(),
            args: Vec::new(),
            env: BTreeMap::new(),
            command_env: "COMMAND".into(),
            install: Some("get speaker".into()),
            install_brings: None,
        });
        let its = InstalledAgent {
            adapter: Some(Installed::NotFound),
            ..found()
        };
        it.pretend(lacks, its, "/", cx);
        for id in ["zed", "Dog", "cat"] {
            it.pretend(agent(id, &[]), found(), "/", cx);
        }
    });
    let first = ["cat", "Dog", "zed", "b-lacks"];
    assert_eq!(room.listed(), first);
    assert_eq!(room.others(), 47);
    let names = [
        "agent-acme-cat",
        "agent-acme-Dog",
        "agent-acme-zed",
        "agent-acme-b-lacks",
        "agents-others",
        "agents-look-again",
    ];
    let tops = names.map(|it| room.cx.debug_bounds(it).unwrap().top());
    assert!(tops.is_sorted(), "{tops:?}");

    // One that the user changed is not one of many.
    change_options("a30", &mut room, |it| it.args = Some(vec!["--mine".into()]));
    assert_eq!(room.listed()[3..], ["b-lacks", "a30"]);
    assert_eq!(room.others(), 46);

    // The others are in the Agents screen, which has the same order.
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.click("agents-others");
    assert!(room.has_screen());
    let rows = room.workspace.read_with(room.cx, |it, cx| {
        let tab = it.agents_tab.as_ref().unwrap().upgrade().unwrap();
        tab.read(cx).rows(cx)
    });
    let ids = rows.iter().filter_map(|row| match row {
        Row::Agent(key) => Some(&*key.id),
        Row::Heading(..) => None,
    });
    let ids: Vec<_> = ids.collect();
    assert_eq!(ids[..5], ["cat", "Dog", "zed", "b-lacks", "a10"]);
    assert_eq!(rows[0], Row::Heading("Installed", 4));
}

#[gpui::test]
fn a_click_is_not_taken_by_an_agent_that_came_under_the_pointer(cx: &mut TestAppContext) {
    let machine = machine("panel-moves");
    let agents = agents_of(&machine, cx);
    write_program(&machine.join("two"), "echo 2.0.0");
    fs::write(machine.join("wait"), "").unwrap();
    let mut room = open_with_agents("moves", cx, |it, cx| {
        for id in ["two", "one", "absent"] {
            it.register(agent(id, &[]), cx);
        }
    });
    // Nothing is said of what is not known yet.
    assert!(agents.read_with(room.cx, |it, _| it.is_looking()));
    assert_eq!(room.listed(), [""; 0]);
    assert!(!room.is_drawn("agents-none") && !room.is_drawn("agents-others"));
    assert!(room.is_drawn("agents-look-again"));
    fs::remove_file(machine.join("wait")).unwrap();
    wait_for_the_look(&agents, room.cx);
    assert_eq!((room.listed(), room.others()), (vec!["two".into()], 2));

    let half_second = Duration::from_millis(500);
    room.cx.executor().advance_clock(half_second);
    let pointer = room.cx.debug_bounds("agent-acme-two").unwrap().center();
    write_program(&machine.join("one"), "echo 1.0.0");
    room.click("agents-look-again");
    wait_for_the_look(&agents, room.cx);
    // It came above, where the other was.
    assert_eq!(room.listed(), ["one", "two"]);
    let its = room.cx.debug_bounds("agent-acme-one").unwrap();
    assert!(its.contains(&pointer));
    let click = |room: &mut Room| {
        room.cx.simulate_click(pointer, Modifiers::default());
        room.cx.run_until_parked();
        room.chat(|it| it.agent.id.to_string())
    };
    assert_eq!(click(&mut room), None);
    room.cx.executor().advance_clock(half_second);
    assert_eq!(click(&mut room).as_deref(), Some("one"));
    room.panel
        .update(room.cx, |it, cx| it.chat.update(cx, AgentChat::leave));

    // While it is not known where all go, those of a plugin that comes do not come in between.
    fs::write(machine.join("wait"), "").unwrap();
    write_program(&machine.join("early"), "echo 1.0.0");
    agents.update(room.cx, |it, cx| it.register(agent("early", &[]), cx));
    assert_eq!((room.listed().len(), room.others()), (2, 1));
    fs::remove_file(machine.join("wait")).unwrap();
    wait_for_the_look(&agents, room.cx);
    assert_eq!(room.listed(), ["early", "one", "two"]);
    remove_machine(&machine);
}

#[gpui::test]
fn the_agents_are_there_before_their_versions(cx: &mut TestAppContext) {
    let machine = machine("panel-slow");
    let agents = agents_of(&machine, cx);
    for id in ["fast", "later"] {
        write_program(&machine.join(id), "echo 1.0.0");
    }
    // Not longer than the test.
    let slow = "while [ -e \"${0%/*}/hold\" ] && kill -0 $PPID; do /bin/sleep 0.01; done; \
                echo 1.0.0";
    write_program(&machine.join("slow"), slow);
    fs::write(machine.join("hold"), "").unwrap();
    let mut room = open_with_agents("before-versions", cx, |_, _| {});
    let until = |ids: &[&str], room: &mut Room| {
        let panel = room.panel.clone();
        wait_until(&room.workspace, "the rows", room.cx, &|cx| {
            panel.read_with(cx, |it, _| {
                let rows = it.offered.rows.iter();
                rows.map(|(key, _)| &*key.id).eq(ids.iter().copied())
            })
        });
    };
    // Those of a plugin that comes while the panel is open are looked for together.
    agents.update(room.cx, |it, cx| {
        for id in ["slow", "fast"] {
            it.register(agent(id, &[]), cx);
        }
    });
    until(&["fast", "slow"], &mut room);
    assert_eq!(times_asked(&machine), 1);
    // And those of the next one do not wait for the versions of the first.
    agents.update(room.cx, |it, cx| it.register(agent("later", &[]), cx));
    until(&["fast", "later", "slow"], &mut room);
    assert_eq!(times_asked(&machine), 2);
    let version = |id: &str, cx: &mut VisualTestContext| {
        agents.read_with(cx, |it, _| {
            let found = it.installed(&agent(id, &[]).key).unwrap();
            found.command.version().map(str::to_owned)
        })
    };
    agents.read_with(room.cx, |it, _| {
        let slow = &it.installed(&agent("slow", &[]).key).unwrap().command;
        let version = Version::Asking;
        assert!(matches!(slow, Installed::Found { version: it, .. } if *it == version));
    });
    // To look again waits for them, and is done once.
    for _ in 0..3 {
        agents.update(room.cx, |it, cx| it.look_again(cx));
        room.cx.run_until_parked();
    }
    assert_eq!(times_asked(&machine), 2);
    fs::remove_file(machine.join("hold")).unwrap();
    wait_for_the_look(&agents, room.cx);
    assert_eq!(times_asked(&machine), 3);
    for id in ["fast", "later", "slow"] {
        assert_eq!(version(id, room.cx).as_deref(), Some("1.0.0"));
    }
    remove_machine(&machine);
}

#[test]
fn what_is_said_goes_with_the_agents_there_are() {
    let row = |missing| (agent("one", &[]).key, missing);
    let of = |rows, others| {
        let mut offered = Offered::default();
        (offered.rows, offered.others) = (rows, others);
        let heading = offered.heading(Some("work".into()), false);
        let words = [heading, offered.others_in_words()];
        words.map(Option::unwrap_or_default)
    };
    let gone = || row(Some(NoLaunch::Gone));
    let choose = "Choose an agent to work with in work";
    let none = "No agent was found on this machine.";
    for (rows, others, said) in [
        (vec![row(None), gone()], 0, [choose, ""]),
        (vec![row(None)], 1, [choose, "1 more is not installed"]),
        (
            vec![gone()],
            2,
            [
                "None of these can be started now.",
                "2 more are not installed",
            ],
        ),
        (vec![], 1, [none, "See the one that xmide knows"]),
        (vec![], 48, [none, "See the 48 that xmide knows"]),
    ] {
        assert_eq!(of(rows, others), said);
    }
}

#[gpui::test]
fn without_agents_it_says_where_they_come_from_once_that_is_known(cx: &mut TestAppContext) {
    let machine = machine("panel-none");
    let agents = agents_of(&machine, cx);
    let mut room = open_with_agents("none", cx, |_, _| {});
    assert!(room.is_drawn("agents-none"));
    // Not while plugins are being loaded: they may bring some.
    let is_nothing = |room: &Room, cx: &VisualTestContext| {
        room.panel
            .read_with(cx, |it, cx| it.offered.is_nothing(agents.read(cx)))
    };
    for are_loading in [true, false] {
        agents.update(room.cx, |it, cx| it.set_plugins_loading(are_loading, cx));
        room.cx.run_until_parked();
        assert_eq!(is_nothing(&room, room.cx), !are_loading);
    }
    // The Agents screen opens in the main window, also from one that the panel is in.
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.pop_out_dock(PanelDock::Secondary, window, cx);
    });
    room.cx.run_until_parked();
    let window = room.cx.update(|_, cx| *cx.windows().last().unwrap());
    let mut dock = VisualTestContext::from_window(window, room.cx);
    dock.run_until_parked();
    dock.executor().advance_clock(Duration::from_millis(500));
    let link = dock.debug_bounds("agents-others").unwrap();
    let is_in_front = |room: &mut Room| room.cx.update(|window, _| window.is_window_active());
    assert!(!room.has_screen() && !is_in_front(&mut room));
    dock.simulate_click(link.center(), Modifiers::default());
    assert!(room.has_screen() && is_in_front(&mut room));

    // Read again, there is one of the user's own: nobody is told meanwhile that there is none.
    let mine = OwnAgent {
        name: "Mine".into(),
        ..OwnAgent::default()
    };
    KeptOwnAgents::new(&room.sessions.0).add(&mine).unwrap();
    agents.update(&mut dock, |it, cx| it.look_again(cx));
    let mut steps = 0;
    while agents.read_with(&dock, |it, _| it.agents().count()) == 0 {
        assert!(!is_nothing(&room, &dock), "after {steps} steps");
        assert!(dock.executor().tick());
        steps += 1;
    }
    assert!(steps > 0);
    wait_for_the_look(&agents, &mut dock);
    assert_eq!(room.listed().len(), 1);
    assert!(!is_nothing(&room, &dock));
    remove_machine(&machine);
}
