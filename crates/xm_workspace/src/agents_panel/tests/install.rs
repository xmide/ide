//! Installing what an agent lacks, with a shell and commands of the test.

use std::fs;

use super::*;
use crate::DeclaredAdapter;
use crate::agents::tests::{key, wait_for_the_look, write_program};
use crate::tests::told;

/// Has a terminal panel whose shells are this program, and which is not in view.
pub(super) fn with_terminals(shell: PathBuf, room: &mut Room) {
    room.workspace.update(room.cx, |it, cx| {
        if it.bottom_dock.is_visible() {
            it.toggle_bottom_dock(cx);
        }
    });
    room.cx.update(|_, cx| {
        let shell = shell.display().to_string();
        let build = move |workspace: WeakEntity<Workspace>, _: &mut Window, cx: &mut App| {
            let shell = (shell.clone(), Vec::new());
            cx.new(|cx| TerminalPanel::new(workspace, shell, cx)).into()
        };
        let panels = cx.default_global::<BottomPanelRegistry>();
        let id = TerminalPanel::ID;
        panels
            .register(id, "Terminal", Icon::Terminal, build)
            .unwrap();
        panels.set_focus(id, TerminalPanel::focus());
    });
}

impl Room<'_> {
    pub(super) fn terminal<R>(&mut self, read: impl Fn(&TerminalPanel) -> R) -> Option<R> {
        let panel = self
            .workspace
            .read_with(self.cx, |it, _| it.terminal_panel());
        panel.map(|it| it.read_with(self.cx, |it, _| read(it)))
    }

    /// Waits until the terminal shown says this.
    pub(super) fn until_printed(&mut self, text: &str) {
        let workspace = self.workspace.clone();
        wait_until(&workspace, text, self.cx, &|cx| {
            let panel = workspace.read_with(cx, |it, _| it.terminal_panel());
            panel.is_some_and(|it| it.read_with(cx, |it, _| it.text().contains(text)))
        });
    }

    /// Answers the question over the window, once it was there for a moment.
    pub(super) fn answer(&mut self, button: &'static str) {
        self.cx.run_until_parked();
        self.cx.executor().advance_clock(Duration::from_millis(500));
        self.click(button);
    }

    pub(super) fn asked_over(&mut self) -> Option<(String, String)> {
        self.cx.run_until_parked();
        self.workspace.read_with(self.cx, |it, _| {
            let (text, _) = it.ssh_question_shown()?;
            Some((it.question_folder_shown().concat(), text))
        })
    }
}

/// An agent with a command that is there and an adapter that is not, which `line` gets.
pub(super) fn lacking(id: &str, line: &str) -> DeclaredAgent {
    let mut agent = agent(id, &[]);
    agent.program = "command".into();
    agent.adapter = Some(DeclaredAdapter {
        program: format!("{id}-acp"),
        args: Vec::new(),
        env: BTreeMap::new(),
        command_env: "COMMAND".into(),
        install: Some(line.into()),
        install_brings: None,
    });
    agent
}

#[gpui::test]
fn the_panel_says_what_a_command_brings_and_how_one_without_is_got(cx: &mut TestAppContext) {
    let machine = machine("brings");
    write_program(&machine.join("command"), "echo 1.0.0");
    let agents = agents_of(&machine, cx);
    let page = "https://example.com/install";
    let mut room = open_with_agents("brings", cx, |it, cx| {
        let mut one = lacking("one", "get one-acp");
        one.adapter.as_mut().unwrap().install_brings = Some("Another program.".into());
        it.register(one, cx);
        // Only the command of the agent is got so, and that is there: its adapter is not.
        let mut two = lacking("two", "");
        two.install = None;
        two.adapter.as_mut().unwrap().install = None;
        two.how_to_install = Some(crate::HowToInstall {
            says: "Not for the adapter.".into(),
            page: None,
        });
        it.register(two, cx);
        let mut absent = agent("absent", &[]);
        absent.program = "absent".into();
        absent.install = None;
        absent.how_to_install = Some(crate::HowToInstall {
            says: "By a script.".into(),
            page: Some(page.into()),
        });
        it.register(absent, cx);
    });
    wait_for_the_look(&agents, room.cx);
    let brings = room.cx.debug_bounds("agent-install-brings").unwrap();
    let button = room.cx.debug_bounds("agent-install-one-acp").unwrap();
    assert!(brings.bottom() <= button.top());
    assert!(room.cx.debug_bounds("agent-acme-two").is_some());
    assert!(room.cx.debug_bounds("agent-how-to-install").is_none());

    // The user has to do with it, so it is a row too.
    change_options("absent", &mut room, |it| it.args = Some(vec!["acp".into()]));
    wait_for_the_look(&agents, room.cx);
    room.cx.executor().advance_clock(Duration::from_millis(500));
    assert!(room.is_drawn_now("agent-how-to-install"));
    assert_eq!(room.cx.opened_url(), None);
    room.click("agent-how-page");
    assert_eq!(room.cx.opened_url().as_deref(), Some(page));
    remove_machine(&machine);
}

#[gpui::test]
fn the_page_that_says_how_is_opened_with_the_keyboard_too(cx: &mut TestAppContext) {
    let machine = machine("how-keys");
    let agents = agents_of(&machine, cx);
    let page = "https://example.com/install";
    let mut room = open_with_agents("how-keys", cx, |it, cx| {
        it.register(lacking("one", "get one-acp"), cx);
        let mut absent = agent("absent", &[]);
        absent.program = "absent".into();
        absent.install = None;
        absent.how_to_install = Some(crate::HowToInstall {
            says: "By a script.".into(),
            page: Some(page.into()),
        });
        it.register(absent, cx);
    });
    change_options("absent", &mut room, |it| it.args = Some(vec!["acp".into()]));
    wait_for_the_look(&agents, room.cx);
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.cx.run_until_parked();
    let chosen = ["home", "down", "down", "down"].map(|key| room.after(key));
    assert!(chosen.contains(&"page absent".into()), "{chosen:?}");
    room.after("home");
    while room.choice() != "page absent" {
        assert_eq!(room.cx.opened_url(), None);
        room.after("down");
    }
    room.cx.executor().advance_clock(Duration::from_millis(500));
    // Being chosen opens nothing.
    assert_eq!(room.cx.opened_url(), None);
    room.after("enter");
    assert_eq!(room.cx.opened_url().as_deref(), Some(page));
    remove_machine(&machine);
}

#[gpui::test]
fn an_adapter_is_installed_in_a_terminal_after_a_yes_and_the_agent_is_ready(
    cx: &mut TestAppContext,
) {
    let machine = machine("install").canonicalize().unwrap();
    let here = machine.display();
    // It says in which folder it runs what.
    let shell = format!(
        "PATH={here}:/bin:/usr/bin; export PATH; for it; do :; done\n\
         case \"$it\" in get*) echo \"$PWD|$*\" >> {here}/ran;; esac; eval \"$it\""
    );
    write_program(&machine.join("shell"), &shell);
    write_program(&machine.join("command"), "echo 1.0.0");
    let get = format!(
        "echo \"getting $1\"; read line; [ \"$line\" = ok ] || exit 7\n\
         cp {here}/command {here}/$1"
    );
    write_program(&machine.join("get"), &get);
    let agents = agents_of(&machine, cx);
    let line = "get one-acp  '$(echo b)'";
    let mut room = open_with_agents("install", cx, |it, cx| {
        it.register(lacking("one", line), cx);
        it.register(lacking("two", "get two-acp"), cx);
    });
    with_terminals(machine.join("shell"), &mut room);
    wait_for_the_look(&agents, room.cx);
    let ran = || fs::read_to_string(machine.join("ran")).unwrap_or_default();

    // The row shows what is hidden in the line.
    let shown = "get one-acp\u{2423}\u{2423}'$(echo b)'";
    assert!(room.cx.debug_bounds(shown).is_some());
    // The row was just drawn: a click now was for something else.
    room.click("agent-install-one-acp");
    assert_eq!(room.asked_over(), None);
    room.cx.executor().advance_clock(Duration::from_millis(500));
    // Two clicks are one question, which shows all of it and who says it.
    room.click("agent-install-one-acp");
    assert!(room.asked_over().is_some());
    room.answer("ssh-no");
    room.panel.clone().update_in(room.cx, |it, window, cx| {
        for _ in 0..2 {
            let _ = it.workspace.update(cx, |it, cx| {
                it.install_agent(&key("acme", "one"), "one-acp", line.into(), window, cx);
            });
        }
    });
    let (command, text) = room.asked_over().unwrap();
    assert_eq!(command, shown);
    assert!(text.contains("is from the plugin Acme."), "{text}");
    // It is not said to be installed before the yes, in no window.
    assert!(room.cx.debug_bounds("Waiting for your answer.").is_some());
    assert!(room.cx.debug_bounds("It is being installed.").is_none());
    let elsewhere = agents.entity_id();
    let said = |room: &mut Room| {
        let here = room.workspace.entity_id();
        agents.read_with(room.cx, |it, _| {
            let its = &it.installing[&key("acme", "one")];
            [its.said(here), its.said(elsewhere)]
        })
    };
    let other = "You are asked about it in another window.";
    assert_eq!(said(&mut room), ["Waiting for your answer.", other]);
    // Not at once, nor by a key.
    room.click("ssh-yes");
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.cx.simulate_keystrokes("enter");
    assert!(room.asked_over().is_some());
    assert!(room.terminal(|_| ()).is_none());
    room.answer("ssh-yes");
    assert_eq!(room.asked_over(), None);

    // As it was shown, in the user's shell and home, alone.
    room.until_printed("getting one-acp");
    let home = std::env::home_dir().unwrap().canonicalize().unwrap();
    assert_eq!(ran(), format!("{}|-l -i -c {line}\n", home.display()));
    let titles = room.terminal(TerminalPanel::titles).unwrap();
    assert_eq!(titles, ["Installing The one"]);
    // While it runs it is not offered, and trust of a folder is nothing to it.
    assert_eq!(said(&mut room), ["It is being installed."; 2]);
    assert!(room.cx.debug_bounds("It is being installed.").is_some());
    room.cx
        .update(|_, cx| crate::agent_trust::stop_trusting(home.clone(), cx));
    room.cx.run_until_parked();
    assert_eq!(room.terminal(TerminalPanel::ended), Some(None));

    room.cx.simulate_keystrokes("o k enter");
    let is_ready = |cx: &mut VisualTestContext| {
        let ready = |it: &Agents, _: &App| it.launch(&key("acme", "one"), Path::new("")).is_ok();
        agents.read_with(cx, ready)
    };
    wait_until(&room.workspace, "the agent", room.cx, &is_ready);
    // The next Enter is a shell, and not that again.
    room.cx.simulate_keystrokes("enter");
    wait_until(&room.workspace, "a shell", room.cx, &|cx| {
        let panel = room.workspace.read_with(cx, |it, _| it.terminal_panel());
        panel
            .unwrap()
            .read_with(cx, |it, _| it.titles() == ["shell"])
    });
    assert_eq!(ran().lines().count(), 1);

    // One that fails is seen there, and can be tried again. So can one that is closed.
    wait_for_the_look(&agents, room.cx);
    room.cx.executor().advance_clock(Duration::from_millis(500));
    for ending in ["no", "close"] {
        room.click("agent-install-two-acp");
        room.answer("ssh-yes");
        room.until_printed("getting two-acp");
        match ending {
            "no" => room.cx.simulate_keystrokes("n o enter"),
            _ => {
                let panel = room
                    .workspace
                    .read_with(room.cx, |it, _| it.terminal_panel());
                panel
                    .unwrap()
                    .update(room.cx, |it, cx| it.close(it.active(), cx));
            }
        }
        let is_offered = |cx: &mut VisualTestContext| {
            agents.read_with(cx, |it, _| it.installing.is_empty() && !it.is_looking())
        };
        wait_until(&room.workspace, "it is offered", room.cx, &is_offered);
    }
    assert_eq!(ran().lines().count(), 3);
    remove_machine(&machine);
}

#[gpui::test]
fn what_cannot_be_shown_or_is_elsewhere_is_not_installed(cx: &mut TestAppContext) {
    let mut room = open_with_agents("install-not", cx, |_, _| {});
    let install = |line: &str, room: &mut Room| {
        room.workspace.update_in(room.cx, |it, window, cx| {
            Agents::global(cx).update(cx, |it, cx| {
                it.pretend(agent("one", &[]), not_found(), "/", cx);
            });
            it.install_agent(&key("acme", "one"), "one", line.into(), window, cx);
        });
        room.asked_over()
    };
    assert_eq!(install(&"get it ".repeat(100), &mut room), None);
    assert!(
        told(room.cx)
            .concat()
            .contains("too long to be shown whole")
    );
    let (_, text) = install("get \u{5d0}", &mut room).unwrap();
    let turned = "The command has letters that are written from right to left, which can change the \
                  order you read it in.\n\n";
    assert!(text.starts_with(turned), "{text}");
    // A click that brings the window to the front is no yes.
    room.cx.executor().advance_clock(Duration::from_millis(500));
    let yes = room.cx.debug_bounds("ssh-yes").unwrap().center();
    room.cx.simulate_event(gpui::MouseDownEvent {
        position: yes,
        click_count: 1,
        first_mouse: true,
        ..Default::default()
    });
    room.cx
        .simulate_mouse_up(yes, MouseButton::Left, Modifiers::default());
    assert!(room.asked_over().is_some());
    room.cx.simulate_keystrokes("escape");

    // The longest there can be, in the smallest window: all of it is there, and the answers.
    let window = gpui::size(px(480.0), px(320.0));
    room.cx.simulate_resize(window);
    let longest = "get-it-now ".repeat(47);
    let (command, _) = install(&longest, &mut room).unwrap();
    assert_eq!(command.replace('\u{2423}', " "), longest);
    for part in ["question-folder", "ssh-yes", "ssh-no"] {
        let part = room.cx.debug_bounds(part).unwrap();
        assert!(
            part.top() > px(0.0) && part.bottom() < window.height,
            "{part:?}"
        );
    }
    let bottom = |name| room.cx.debug_bounds(name).unwrap().bottom();
    let bottoms = ["question-folder", "ssh-question-words"].map(bottom);
    let top = room.cx.debug_bounds("ssh-yes").unwrap().top();
    assert!(
        bottoms[0] <= bottoms[1] && bottoms[1] <= top,
        "{bottoms:?} {top:?}"
    );
    room.cx.simulate_keystrokes("escape");
    room.workspace
        .update(room.cx, |it, _| it.machine = Some("ana@build".into()));
    assert_eq!(install("get one", &mut room), None);
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    assert!(agents.read_with(room.cx, |it, _| it.installing.is_empty()));
}

#[gpui::test]
fn a_window_that_is_closed_leaves_the_agent_to_the_others(cx: &mut TestAppContext) {
    let mut room = open_with_agents("install-closed", cx, |it, cx| {
        it.pretend(agent("one", &[]), not_found(), "/", cx);
    });
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.install_agent(&key("acme", "one"), "one", "get one".into(), window, cx);
    });
    assert!(room.asked_over().is_some());
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    assert_eq!(agents.read_with(room.cx, |it, _| it.installing.len()), 1);
    room.cx.update(|window, _| window.remove_window());
    let Room { cx, .. } = room;
    cx.run_until_parked();
    let is_free = |it: &Agents, _: &App| it.installing.is_empty();
    assert!(agents.read_with(&cx.cx, is_free));
}

#[gpui::test]
fn one_command_is_not_run_for_two_agents_at_once(cx: &mut TestAppContext) {
    let room = open_with_agents("install-same", cx, |it, cx| {
        for id in ["one", "two", "three"] {
            it.pretend(agent(id, &[]), not_found(), "/", cx);
        }
    });
    let mut install = |id: &str, line: &str| {
        room.workspace.update_in(room.cx, |it, window, cx| {
            it.install_agent(&key("acme", id), "it", line.into(), window, cx);
        });
        let agents = room.cx.update(|_, cx| Agents::global(cx));
        let is_there = |it: &Agents, _: &App| it.installing.contains_key(&key("acme", id));
        (agents.read_with(room.cx, is_there), told(room.cx).concat())
    };
    assert_eq!(install("one", "get it"), (true, String::new()));
    let (is_there, told) = install("two", "get it");
    assert!(!is_there && told.contains("The same command is there for The one already"));
    // Another command is asked about after the first.
    assert!(install("three", "get another").0);
}

#[gpui::test]
fn a_shell_that_cannot_be_started_leaves_the_agent_to_be_tried_again(cx: &mut TestAppContext) {
    let machine = machine("install-no-shell");
    let agents = agents_of(&machine, cx);
    let mut room = open_with_agents("install-no-shell", cx, |it, cx| {
        it.register(lacking("one", "get one-acp"), cx);
    });
    with_terminals(machine.join("shell"), &mut room);
    wait_for_the_look(&agents, room.cx);
    fs::remove_file(machine.join("shell")).unwrap();
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.install_agent(&key("acme", "one"), "one-acp", "get".into(), window, cx);
    });
    room.answer("ssh-yes");
    wait_until(&room.workspace, "the end", room.cx, &|cx| {
        agents.read_with(cx, |it, _| it.installing.is_empty())
    });
    // The terminal is still there, and says why.
    let titles = room.terminal(TerminalPanel::titles).unwrap();
    assert_eq!(titles, ["Installing The one"]);
    assert_eq!(room.terminal(TerminalPanel::ended), Some(None));
    remove_machine(&machine);
}

#[gpui::test]
fn the_command_of_a_duplicate_is_of_the_plugin_it_was_made_from(cx: &mut TestAppContext) {
    let machine = machine("install-duplicate");
    agents_of(&machine, cx);
    let mut room = open_with_agents("install-duplicate", cx, |it, cx| {
        it.register(lacking("one", "get one-acp"), cx);
    });
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    let copy = agents.update(room.cx, |it, cx| it.duplicate(&key("acme", "one"), cx));
    let copy = copy.unwrap();
    wait_for_the_look(&agents, room.cx);
    let owner = agents.read_with(room.cx, |it, _| it.agent(&copy).unwrap().owner_name.clone());
    assert_eq!(owner, "You");
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.install_agent(&copy, "one-acp", "get one-acp".into(), window, cx);
    });
    let (_, text) = room.asked_over().unwrap();
    assert!(text.contains("is from the plugin Acme."), "{text}");
    assert!(
        text.contains("The command is meant to get one-acp"),
        "{text}"
    );
    room.answer("ssh-no");
    room.cx.run_until_parked();
    // The user gave it its name, which does not say what the command gets.
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.install_agent(&copy, "command", "get command".into(), window, cx);
    });
    let (_, text) = room.asked_over().unwrap();
    assert!(
        text.contains("The command is meant to get command"),
        "{text}"
    );
    remove_machine(&machine);
}
