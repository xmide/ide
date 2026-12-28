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

/// The one that Enter opens is the same when others come and go, and the nearest when it goes itself.
#[gpui::test]
fn the_chosen_role_stays_when_others_come_and_go(cx: &mut TestAppContext) {
    let role = |name: &str| format!("---\nname: {name}\n---\n");
    let mut room = Room::new("role-chosen", declared(), &[], cx);
    for name in ["b", "c", "d", "f"] {
        room.put(&format!("{SITE}/{name}.md"), &role(name));
    }
    let tab = room.search();
    let lit = |room: &mut Room| {
        tab.read_with(room.cx, |it, _| match &it.roles.rows[it.roles.chosen] {
            RoleRow::Role { name, .. } => name.clone(),
            other => format!("{other:?}"),
        })
    };
    // The first is a new one of the user.
    assert_eq!(lit(&mut room), "New(0)");
    room.cx.simulate_keystrokes("down down down");
    assert_eq!(lit(&mut room), "d");

    room.put(&format!("{MINE}/mine.md"), &role("mine"));
    room.put(&format!("{SITE}/a.md"), &role("a"));
    next_look(room.cx);
    assert_eq!(lit(&mut room), "d");
    let remove = |room: &Room, name: &str| {
        fs::remove_file(room.folder.0.join(format!("{SITE}/{name}.md"))).unwrap();
    };
    remove(&room, "a");
    remove(&room, "b");
    next_look(room.cx);
    assert_eq!(lit(&mut room), "d");

    // The next one, also when others come in the same moment.
    remove(&room, "d");
    room.put(&format!("{SITE}/a.md"), &role("a"));
    room.put(&format!("{SITE}/e.md"), &role("e"));
    next_look(room.cx);
    assert_eq!(lit(&mut room), "f");
    // A new one is kept too, and it is the one before if there is none after.
    room.cx.simulate_keystrokes("down");
    room.put(&format!("{MINE}/more.md"), &role("more"));
    next_look(room.cx);
    assert_eq!(lit(&mut room), "New(1)");
    fs::remove_dir_all(room.folder.0.join(SITE)).unwrap();
    fs::write(room.folder.0.join(SITE), "no folder").unwrap();
    next_look(room.cx);
    assert_eq!(lit(&mut room), "New(0)");

    // What is searched begins at the first that is found, wherever the choice was.
    room.cx.simulate_input("m");
    assert_eq!(lit(&mut room), "mine");
    room.cx.simulate_keystrokes("down");
    assert_eq!(lit(&mut room), "more");
    room.cx.simulate_keystrokes("backspace");
    assert_eq!(lit(&mut room), "mine");
}

/// With the folder of the user as the project a role is there twice, and each is another row.
#[gpui::test]
fn a_role_that_is_listed_twice_is_chosen_where_it_was(cx: &mut TestAppContext) {
    let mut room = Room::new("role-twice", declared(), &[], cx);
    room.put(&format!("{MINE}/one.md"), "---\nname: one\n---\n");
    let home = room.folder.0.join("home");
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.open_folder(home, window, cx).unwrap();
    });
    let tab = room.search();
    room.cx.simulate_keystrokes("down down");
    let chosen = |room: &mut Room| tab.read_with(room.cx, |it, _| it.roles.chosen);
    let at = chosen(&mut room);
    let is_second = tab.read_with(room.cx, |it, _| {
        matches!(it.roles.rows[at], RoleRow::Role { at: (1, 0), .. })
    });
    assert!(is_second);
    room.put(&format!("{MINE}/two.md"), "---\nname: two\n---\n");
    next_look(room.cx);
    // One more in the folder over it.
    assert_eq!(chosen(&mut room), at + 1);
}

/// Enter does not open one that is not seen.
#[gpui::test]
fn the_chosen_role_stays_in_view(cx: &mut TestAppContext) {
    let mut room = Room::new("role-in-view", declared(), &[], cx);
    let put = |room: &mut Room, name: &str| {
        let text = format!("---\nname: {name}\n---\n");
        room.put(&format!("{MINE}/{name}.md"), &text);
    };
    (10..40).for_each(|at| put(&mut room, &format!("r{at}")));
    let tab = room.search();
    // The last one that is seen.
    (2..MOST_SEEN).for_each(|_| room.cx.simulate_keystrokes("down"));
    let place = |room: &mut Room| {
        tab.read_with(room.cx, |it, _| {
            let list = it.roles.scroll.0.borrow().base_handle.clone();
            let top = px(ROW_HEIGHT * it.roles.chosen as f32) + list.offset().y;
            (it.roles.chosen, top, list.bounds().size.height)
        })
    };
    let (at, top, height) = place(&mut room);
    assert_eq!((at, top + px(ROW_HEIGHT)), (MOST_SEEN - 1, height));
    put(&mut room, "a");
    next_look(room.cx);
    let (at, top, _) = place(&mut room);
    assert!(at == MOST_SEEN && top >= px(0.0) && top + px(ROW_HEIGHT) <= height);
    // What is searched is seen from its start.
    room.cx.simulate_input("r");
    assert_eq!(place(&mut room).1, px(ROW_HEIGHT));
}
