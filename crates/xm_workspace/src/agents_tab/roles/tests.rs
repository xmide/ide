use std::fs;

use gpui::{KeyUpEvent, Keystroke, TestAppContext, VisualTestContext, px, size};
use xm_agents::RoleKeys;

use super::*;
use crate::agent_roles::tests::{next_look, with_roles};
use crate::agents::tests::{agents_of, machine, wait_for_the_look};
use crate::tests::{TestFolder, open_workspace};
use crate::{AgentSurroundings, Agents, SearchAgentRoles, SessionStore};

pub(crate) const MINE: &str = "home/.one/agents";
pub(crate) const SITE: &str = "site/.one/agents";
pub(crate) const REVIEWER: &str = "---\n# Ours.\nname: reviewer\ndescription: Reviews it\ntools:\n  - Read\n  \
                        - Grep # only this\nhooks:\n  Stop: x\ncolor: red\n---\nLook at it.\n";

/// A window with a project and one agent, whose roles are in folders of the test.
pub(crate) struct Room<'a> {
    pub(crate) folder: TestFolder,
    pub(crate) workspace: Entity<Workspace>,
    pub(crate) cx: &'a mut VisualTestContext,
}

pub(crate) fn declared() -> DeclaredAgent {
    let mut agent = with_roles("one");
    let key = |it: &str| Some(it.to_owned());
    agent.roles.as_mut().unwrap().keys = RoleKeys {
        description: key("description"),
        tools: key("tools"),
        empty_tools: None,
        model: None,
        colour: key("color"),
        colours: vec!["red".into(), "blue".into()],
    };
    agent
}

impl<'a> Room<'a> {
    pub(crate) fn new(
        name: &str,
        agent: DeclaredAgent,
        files: &[(&str, &str)],
        cx: &'a mut TestAppContext,
    ) -> Self {
        let folder = TestFolder(machine(name).canonicalize().unwrap());
        fs::create_dir_all(folder.0.join("site")).unwrap();
        fs::create_dir_all(folder.0.join("home")).unwrap();
        let agents = agents_of(&folder.0, cx);
        cx.update(|cx| {
            cx.set_global(SessionStore(folder.0.join("sessions")));
            agents.update(cx, |it, cx| {
                it.set_surroundings(AgentSurroundings {
                    home: folder.0.join("home"),
                    variable: |_| None,
                });
                it.register(agent, cx);
            });
        });
        let (workspace, cx) = open_workspace(cx);
        cx.simulate_resize(size(px(1000.0), px(2400.0)));
        cx.update(|window, _| window.activate_window());
        workspace.update_in(cx, |it, window, cx| {
            it.open_folder(folder.0.join("site"), window, cx).unwrap();
        });
        let mut this = Self {
            folder,
            workspace,
            cx,
        };
        for (path, text) in files {
            this.put(path, text);
        }
        this
    }

    pub(crate) fn put(&mut self, path: &str, text: &str) {
        let path = self.folder.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// Whether it was drawn at any time.
    pub(crate) fn is_drawn(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    /// Opens the Agents tab with the keyboard in the search over the roles.
    pub(crate) fn search(&mut self) -> Entity<crate::agents_tab::AgentsTab> {
        self.cx.dispatch_action(SearchAgentRoles);
        let agents = self.cx.update(|_, cx| Agents::global(cx));
        wait_for_the_look(&agents, self.cx);
        next_look(self.cx);
        let tab = self
            .workspace
            .read_with(self.cx, |it, _| it.agents_tab.clone());
        tab.unwrap().upgrade().unwrap()
    }

    pub(crate) fn titles(&mut self) -> Vec<String> {
        self.workspace.read_with(self.cx, |it, cx| {
            let pane = it.area.pane.read(cx);
            let titles = (0..pane.tab_count()).filter_map(|at| pane.title(at));
            titles.map(ToString::to_string).collect()
        })
    }

    /// Enter on what has the keyboard, as the system sends it.
    pub(crate) fn enter(&mut self) {
        let keystroke = Keystroke::parse("enter").unwrap();
        self.cx.simulate_keystrokes("enter");
        self.cx.simulate_event(KeyUpEvent { keystroke });
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn the_roles_are_listed_apart_searched_and_opened_with_the_keyboard(cx: &mut TestAppContext) {
    let files = [
        (&*format!("{MINE}/reviewer.md"), REVIEWER),
        (&format!("{MINE}/other.md"), "---\nname: other\n---\n"),
        (
            &format!("{SITE}/reviewer.md"),
            "---\nname: reviewer\ndescription: Theirs\u{202e}\n---\n",
        ),
        (&format!("{SITE}/broken.md"), "---\nname: [\n---\n"),
    ];
    let mut room = Room::new("role-list", declared(), &files, cx);
    let tab = room.search();
    let rows = |room: &mut Room| tab.read_with(room.cx, |it, _| it.roles.rows.clone());
    let texts = |rows: Vec<RoleRow>| -> Vec<String> {
        let texts = rows.into_iter().map(|row| match row {
            RoleRow::Folder(whose) => whose.split(", in").next().unwrap().to_owned(),
            RoleRow::Note(note) => note,
            RoleRow::New(at) => format!("new {at}"),
            RoleRow::Role {
                name,
                what,
                is_wrong,
                note,
                ..
            } => {
                let what = if is_wrong { "wrong" } else { &what };
                format!("{name}|{what}|{}", note.unwrap_or_default())
            }
        });
        texts.collect()
    };
    let all = [
        "Yours",
        "other||may not be used",
        "reviewer|Reviews it|the project's goes first",
        "new 0",
        "Of the project site",
        "broken.md|wrong|",
        // What is not seen is drawn.
        "reviewer|Theirs\u{fffd}|",
        "new 1",
    ];
    assert_eq!(texts(rows(&mut room)), all);
    // Why it is not known is said once, whatever roles it is of.
    assert!(room.is_drawn("agents-roles-doubt"));

    // The search has the keyboard. What does not fit is not there, nor its folder.
    room.cx.simulate_input("theirs");
    let found = texts(rows(&mut room));
    assert_eq!(found, ["Of the project site", all[6]]);
    room.enter();
    // It is not taken for that of the user.
    assert_eq!(room.titles().last().unwrap(), "Role: reviewer (site)");
    // The one that is open is gone to.
    let count = room.titles().len();
    room.search();
    room.enter();
    assert_eq!(room.titles().len(), count);

    // One that cannot be read opens as a text.
    room.search();
    room.cx.simulate_keystrokes("cmd-a backspace");
    room.cx.simulate_input("broken");
    room.enter();
    assert_eq!(room.titles().last().unwrap(), "broken.md");
    // A new one is a row too: up from the end.
    room.search();
    room.cx
        .simulate_keystrokes("cmd-a backspace down down down down down down up");
    let chosen = room.titles().len();
    room.cx.simulate_keystrokes("down");
    room.enter();
    assert_eq!(room.titles().len(), chosen + 1);
    assert_eq!(room.titles().last().unwrap(), "New Role (site)");

    // In a low and narrow window the page goes to the search, with some of the list under it.
    room.cx.simulate_resize(size(px(760.0), px(460.0)));
    room.search();
    let page = tab.read_with(room.cx, |it, _| it.roles.page.bounds());
    let search = room.cx.debug_bounds("agents-roles-search").unwrap();
    let is_in = search.top() >= page.top() && search.bottom() + px(20.0) <= page.bottom();
    assert!(is_in, "{search:?} {page:?}");
}

#[gpui::test]
fn an_agent_without_roles_has_no_list(cx: &mut TestAppContext) {
    let mut agent = declared();
    agent.roles = None;
    let mut room = Room::new("roles-none", agent, &[], cx);
    room.search();
    assert!(!room.is_drawn("agents-roles-search"));
}

/// Behind another tab nobody sees them, so the disk is left alone.
#[gpui::test]
fn the_roles_are_looked_for_only_while_the_tab_is_in_view(cx: &mut TestAppContext) {
    let mut room = Room::new("role-seen", declared(), &[("other.txt", "x")], cx);
    let tab = room.search();
    let listed = |room: &mut Room| {
        tab.read_with(room.cx, |it, _| {
            let is_role = |row: &&RoleRow| matches!(row, RoleRow::Role { .. });
            it.roles.rows.iter().filter(is_role).count()
        })
    };
    room.put(&format!("{SITE}/reviewer.md"), REVIEWER);
    next_look(room.cx);
    assert_eq!(listed(&mut room), 1);

    let other = room.folder.0.join("other.txt");
    room.workspace
        .update_in(room.cx, |it, window, cx| it.open_file(other, window, cx));
    next_look(room.cx);
    room.put(&format!("{SITE}/new.md"), "---\nname: new\n---\n");
    next_look(room.cx);
    next_look(room.cx);
    assert_eq!(listed(&mut room), 1);
    // At once when it is in front again, and not at the next look.
    room.cx.dispatch_action(SearchAgentRoles);
    room.cx.run_until_parked();
    assert_eq!(listed(&mut room), 2);

    // In a pane of its own it is in front also when the user works in another.
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.split_pane(crate::Direction::Right, window, cx);
    });
    room.put(&format!("{SITE}/third.md"), "---\nname: third\n---\n");
    next_look(room.cx);
    next_look(room.cx);
    assert_eq!(listed(&mut room), 3);
}
