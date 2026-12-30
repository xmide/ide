use std::fs;
use std::os::unix::fs::symlink;

use gpui::{Entity, TestAppContext, size};
use xm_agents::{InstructionRules, UserVariables};

use super::*;
use crate::agent_roles::tests::next_look;
use crate::agents::tests::wait_for_the_look;
use crate::agents_tab::roles::tests::{REVIEWER, Room, SITE, declared};
use crate::{Agents, GoToAgentInstructions};

const SECTION: &str = "agents-instructions";

fn with_files() -> DeclaredAgent {
    let own = |all: &[&str]| all.iter().map(|it| it.to_string()).collect();
    let mut agent = declared();
    agent.instructions = Some(InstructionRules {
        user: own(&[".one/ONE.md"]),
        project: own(&["ONE.md", ".one/ONE.md", "ONE.local.md"]),
        project_fallback: own(&["AGENTS.md"]),
        ..InstructionRules::default()
    });
    agent
}

impl Room<'_> {
    /// Opens the Agents tab with the keyboard in the list.
    fn go_to_instructions(&mut self) -> Entity<AgentsTab> {
        self.cx.dispatch_action(GoToAgentInstructions);
        let agents = self.cx.update(|_, cx| Agents::global(cx));
        wait_for_the_look(&agents, self.cx);
        next_look(self.cx);
        let tab = self.workspace.read_with(self.cx, |it, _| {
            it.agents_tab.as_ref().and_then(|it| it.upgrade())
        });
        tab.unwrap()
    }

    /// Whether the section is drawn, and not only was: it is as wide as the window leaves it.
    fn is_section_drawn_now(&mut self) -> bool {
        let mut width = |window: f32| {
            self.cx.simulate_resize(size(px(window), px(2400.0)));
            self.cx.run_until_parked();
            self.cx.debug_bounds(SECTION).map(|it| it.size.width)
        };
        let (first, second) = (width(1100.0), width(1000.0));
        first != second
    }
}

/// The rows as text. Never that a file was used.
fn said(tab: &Entity<AgentsTab>, room: &mut Room) -> Vec<String> {
    let room_folder = recent_folder_label(&room.folder.0);
    tab.read_with(room.cx, |it, _| {
        let rows = it.instructions.rows.iter().map(|row| match row {
            InstructionRow::Place(whose) => format!("{whose}:"),
            InstructionRow::None(none) => none.clone(),
            InstructionRow::File {
                name,
                what,
                is_wrong,
                ..
            } => {
                let what = what.replace(&room_folder, "");
                let name = name.rsplit_once("home/").map_or(&**name, |it| it.1);
                format!("{name}|{what}{}", if *is_wrong { "|wrong" } else { "" })
            }
        });
        let all: Vec<_> = rows.collect();
        let words = all.join(" ").to_lowercase();
        let mut words = words.split(|it: char| !it.is_alphabetic());
        assert!(!words.any(|it| ["read", "reads", "used", "uses"].contains(&it)));
        all
    })
}

#[gpui::test]
fn the_files_that_are_there_are_listed_and_opened_with_the_keyboard(cx: &mut TestAppContext) {
    let files = [("home/.one/ONE.md", "mine"), ("site/AGENTS.md", "all")];
    let mut room = Room::new("instructions", with_files(), &files, cx);
    let tab = room.go_to_instructions();
    assert!(room.is_drawn(SECTION) && room.is_drawn("agents-roles-search"));
    let of_site = "Of the project site:";
    assert_eq!(
        said(&tab, &mut room),
        ["Yours:", ".one/ONE.md|", of_site, "AGENTS.md|"]
    );
    // Over the roles.
    let top = |room: &mut Room, name| room.cx.debug_bounds(name).unwrap().top();
    assert!(top(&mut room, SECTION) < top(&mut room, "agents-roles-search"));

    // By the rule that the plugin says.
    room.put("site/.one/ONE.md", "");
    next_look(room.cx);
    assert_eq!(
        said(&tab, &mut room)[3..],
        [
            ".one/ONE.md|empty",
            "AGENTS.md|may be skipped, as .one/ONE.md is empty",
        ]
    );
    room.put("site/ONE.md", "x");
    next_look(room.cx);
    assert_eq!(
        said(&tab, &mut room)[3..],
        [
            "ONE.md|",
            ".one/ONE.md|empty",
            "AGENTS.md|skipped while ONE.md is there"
        ]
    );

    // Enter opens the one that is chosen, also outside the project. Headings are passed over.
    room.enter();
    let active = |room: &mut Room| {
        room.workspace.read_with(room.cx, |it, cx| {
            let id = it.area.pane.read(cx).active_id().unwrap();
            let mut files = it.open_files.iter();
            let file = files.find(|it| it.views.contains(&id));
            file.map(|it| it.path.clone())
        })
    };
    let at = |room: &Room, path: &str| Some(room.folder.0.join(path));
    assert_eq!(active(&mut room), at(&room, "home/.one/ONE.md"));
    for (keys, path) in [
        ("up down", "site/ONE.md"),
        ("down down down", "site/AGENTS.md"),
        ("up", "site/.one/ONE.md"),
    ] {
        room.go_to_instructions();
        room.cx.simulate_keystrokes(keys);
        room.enter();
        assert_eq!(active(&mut room), at(&room, path), "{keys}");
    }
    room.go_to_instructions();
    let row = room.cx.debug_bounds("agents-instructions-AGENTS.md");
    let click = gpui::Modifiers::default();
    room.cx.simulate_click(row.unwrap().center(), click);
    assert_eq!(active(&mut room), at(&room, "site/AGENTS.md"));
}

#[gpui::test]
fn what_is_no_file_of_the_project_is_said_as_that(cx: &mut TestAppContext) {
    let mut room = Room::new("instructions-wrong", with_files(), &[], cx);
    let tab = room.go_to_instructions();
    let mine = "None. Looked for ";
    let none = said(&tab, &mut room);
    assert!(none[1].starts_with(mine) && none[1].ends_with("home/.one/ONE.md."));
    let site = format!("{mine}ONE.md, .one/ONE.md, ONE.local.md, AGENTS.md.");
    assert_eq!(none[2..], ["Of the project site:".to_owned(), site]);
    // Nothing to open.
    let tabs = room.titles();
    room.enter();
    assert_eq!(room.titles(), tabs);

    room.put("away/A.md", "somebody's");
    room.put("site/AGENTS.md", "all");
    let at = |path: &str| room.folder.0.join(path);
    symlink(at("away/A.md"), at("site/ONE.md")).unwrap();
    symlink("none.md", at("site/ONE.local.md")).unwrap();
    next_look(room.cx);
    assert_eq!(
        said(&tab, &mut room)[3..],
        [
            "ONE.md|a link out of the project, to /away/A.md|wrong",
            "ONE.local.md|a link to nothing|wrong",
            "AGENTS.md|may be skipped because of ONE.md",
        ]
    );
    // It is said where it leads, and the user can look at it.
    room.enter();
    assert_eq!(room.titles().last().unwrap(), "ONE.md");

    // What is no file is not opened, also at the end of a link: a pipe would be waited for for ever.
    // Not one here, as this has to end also if it is opened.
    fs::remove_file(room.folder.0.join("site/ONE.local.md")).unwrap();
    symlink("/dev/null", room.folder.0.join("site/ONE.local.md")).unwrap();
    room.go_to_instructions();
    assert_eq!(said(&tab, &mut room)[4], "ONE.local.md|is not a file|wrong");
    room.cx.simulate_keystrokes("down");
    let tabs = room.titles();
    room.enter();
    assert_eq!(room.titles(), tabs);

    // Two names of one file.
    let at = |path: &str| room.folder.0.join(path);
    fs::remove_file(at("site/ONE.md")).unwrap();
    symlink("AGENTS.md", at("site/ONE.md")).unwrap();
    room.go_to_instructions();
    let said = said(&tab, &mut room);
    assert_eq!(said[3], "ONE.md|");
    assert_eq!(said[5], "AGENTS.md|same file as ONE.md");
}

/// The agent may have some all the same, which its plugin does not know.
#[gpui::test]
fn it_is_said_where_the_plugin_names_no_files(cx: &mut TestAppContext) {
    let mut agent = with_files();
    let its = agent.instructions.as_mut().unwrap();
    (its.project, its.project_fallback) = Default::default();
    let mut other = with_files();
    other.key.id = "two".into();
    other.instructions.as_mut().unwrap().user = Vec::new();
    let files = [("home/.one/ONE.md", "mine"), ("site/ONE.md", "all")];
    let mut room = Room::new("instructions-none", agent, &files, cx);
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    agents.update(room.cx, |it, cx| it.register(other.clone(), cx));
    let tab = room.go_to_instructions();
    let none = "The plugin names none, so xmide does not look for any.";
    let of_site = "Of the project site:";
    assert_eq!(
        said(&tab, &mut room),
        ["Yours:", ".one/ONE.md|", of_site, none]
    );
    tab.update(room.cx, |it, cx| {
        it.chosen = Some(other.key.clone());
        cx.notify();
    });
    next_look(room.cx);
    assert_eq!(said(&tab, &mut room), ["Yours:", none, of_site, "ONE.md|"]);
    // The keyboard goes over it to the file.
    room.go_to_instructions();
    room.enter();
    assert_eq!(room.titles().last().unwrap(), "ONE.md");
}

/// It is not on the page of an agent whose plugin has no table of them, and nothing is looked for
/// behind another tab.
#[gpui::test]
fn it_is_there_only_with_its_agent_and_followed_only_in_view(cx: &mut TestAppContext) {
    let mut without = declared();
    without.key.id = "two".into();
    without.roles = None;
    let role = format!("{SITE}/reviewer.md");
    let mut room = Room::new("instructions-seen", with_files(), &[(&role, REVIEWER)], cx);
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    agents.update(room.cx, |it, cx| it.register(without.clone(), cx));
    let tab = room.go_to_instructions();
    assert!(room.is_section_drawn_now());
    let choose = |key: &crate::AgentKey, room: &mut Room| {
        tab.update(room.cx, |it, cx| {
            it.chosen = Some(key.clone());
            cx.notify();
        });
        next_look(room.cx);
    };
    choose(&without.key, &mut room);
    assert!(!room.is_section_drawn_now());
    tab.read_with(room.cx, |it, _| assert!(it.instructions.held.is_none()));
    // Asked for where there are none: another agent does not get the keyboard later.
    room.go_to_instructions();
    choose(&with_files().key, &mut room);
    assert!(room.is_section_drawn_now());
    let has_keyboard = tab.update_in(room.cx, |it, window, _| {
        it.instructions.focus.is_focused(window)
    });
    assert!(!has_keyboard);

    let roles = |room: &mut Room| tab.read_with(room.cx, |it, _| it.roles.rows.len());
    let before = (said(&tab, &mut room), roles(&mut room));
    room.put("other.txt", "x");
    let other = room.folder.0.join("other.txt");
    room.workspace
        .update_in(room.cx, |it, window, cx| it.open_file(other, window, cx));
    next_look(room.cx);
    room.put("site/ONE.md", "x");
    room.put(&format!("{SITE}/new.md"), "---\nname: new\n---\n");
    next_look(room.cx);
    next_look(room.cx);
    assert_eq!((said(&tab, &mut room), roles(&mut room)), before);
    room.go_to_instructions();
    assert_eq!(said(&tab, &mut room).last().unwrap(), "ONE.md|");
    assert_eq!(roles(&mut room), before.1 + 1);

    // For a folder on another machine it is said why there is nothing.
    room.workspace.update(room.cx, |it, cx| {
        it.machine = Some("there".into());
        cx.notify();
    });
    room.cx.run_until_parked();
    assert!(said(&tab, &mut room).is_empty() && room.is_section_drawn_now());
    // Asked for there, the keyboard does not go to them when the folder is another.
    room.go_to_instructions();
    room.workspace.update(room.cx, |it, cx| {
        it.machine = None;
        cx.notify();
    });
    next_look(room.cx);
    assert!(!said(&tab, &mut room).is_empty());
    let has_keyboard = tab.update_in(room.cx, |it, window, _| {
        it.instructions.focus.is_focused(window)
    });
    assert!(!has_keyboard);
}

/// The words are under the name, over as many lines as a narrow tab makes of them.
#[gpui::test]
fn the_words_go_over_as_many_lines_as_they_need(cx: &mut TestAppContext) {
    let files = [("site/ONE.md", "x"), ("site/AGENTS.md", "all")];
    let mut room = Room::new("instructions-narrow", with_files(), &files, cx);
    room.go_to_instructions();
    let mut heights = |width: f32| {
        room.cx.simulate_resize(size(px(width), px(2400.0)));
        room.cx.run_until_parked();
        let names = [
            "agents-instructions-ONE.md",
            "agents-instructions-AGENTS.md",
        ];
        names.map(|it| room.cx.debug_bounds(it).unwrap().size.height)
    };
    let (wide, narrow) = (heights(1000.0), heights(480.0));
    assert_eq!((wide[0], narrow[0]), (px(ROW_HEIGHT), px(ROW_HEIGHT)));
    assert!(wide[0] < wide[1] && wide[1] < narrow[1], "{narrow:?}");
}

/// The one that Enter opens is the same when others come before it, and only one list shows its own.
#[gpui::test]
fn what_is_chosen_stays_when_the_files_change(cx: &mut TestAppContext) {
    let files = [("site/ONE.local.md", "x"), ("site/AGENTS.md", "all")];
    let mut room = Room::new("instructions-chosen", with_files(), &files, cx);
    let tab = room.go_to_instructions();
    room.cx.simulate_keystrokes("down");
    let lit = |room: &mut Room| {
        tab.update_in(room.cx, |it, window, cx| {
            let part = &it.instructions;
            let its = part.focus.is_focused(window).then_some(part.chosen);
            let its = its.and_then(|at| part.file(at)?.file_name()?.to_str().map(str::to_owned));
            (its, it.lit_role(window, cx).is_some())
        })
    };
    assert_eq!(lit(&mut room), (Some("AGENTS.md".into()), false));
    room.put("home/.one/ONE.md", "x");
    room.put("site/ONE.md", "x");
    next_look(room.cx);
    assert_eq!(lit(&mut room), (Some("AGENTS.md".into()), false));
    // Of one that is gone the first is chosen.
    fs::remove_file(room.folder.0.join("site/AGENTS.md")).unwrap();
    next_look(room.cx);
    assert_eq!(lit(&mut room), (Some("ONE.md".into()), false));
    room.search();
    assert_eq!(lit(&mut room), (None, true));
}

/// In a low window the page goes along with the row that is chosen. What has no place is
/// not opened.
#[gpui::test]
fn a_file_with_no_place_is_not_opened(cx: &mut TestAppContext) {
    let mut agent = with_files();
    let its = agent.instructions.as_mut().unwrap();
    its.user_variables = UserVariables::beside(".one/ONE.md", "ONE_HOME");
    agent.env = [("ONE_HOME".into(), "here".into())].into();
    let files = ["site/ONE.md", "site/.one/ONE.md", "site/AGENTS.md"].map(|it| (it, "x"));
    let mut room = Room::new("instructions-low", agent, &files, cx);
    room.cx.simulate_resize(size(px(1000.0), px(440.0)));
    let tab = room.go_to_instructions();
    let why = "ONE_HOME does not have a whole path";
    let mine = format!("$ONE_HOME/ONE.md|{why}|wrong");
    let all = said(&tab, &mut room);
    assert_eq!(all[1], mine);
    let tabs = room.titles();
    room.enter();
    assert_eq!(room.titles(), tabs);

    // Not all the section has room: the row that is chosen is what is in view.
    let is_in_view = |room: &mut Room, name| {
        let row = room.cx.debug_bounds(name).unwrap();
        let page = tab.read_with(room.cx, |it, _| it.roles.page.bounds());
        row.top() >= page.top() && row.bottom() <= page.bottom()
    };
    let (first, last) = (
        "agents-instructions-$ONE_HOME/ONE.md",
        "agents-instructions-AGENTS.md",
    );
    assert!(is_in_view(&mut room, first) && !is_in_view(&mut room, last));
    room.cx.simulate_keystrokes("down down down");
    room.cx.run_until_parked();
    assert!(is_in_view(&mut room, last) && !is_in_view(&mut room, first));
    room.cx.simulate_keystrokes("up up up");
    room.cx.run_until_parked();
    assert!(is_in_view(&mut room, first));

    // With room for it, what is said over the list is in view too.
    room.cx.simulate_resize(size(px(1000.0), px(800.0)));
    room.go_to_instructions();
    let page = tab.read_with(room.cx, |it, _| {
        (it.roles.page.bounds(), it.roles.page.offset())
    });
    assert!(page.1.y < px(0.0));
    let section = room.cx.debug_bounds(SECTION).unwrap();
    assert_eq!(section.top(), page.0.top() + px(6.0));
}

/// Each folder of the project has its own, also one that is added, and without any only the user's
/// are there. They follow the plugin when it is loaded anew, and go with it.
#[gpui::test]
fn they_follow_the_project_and_the_plugin(cx: &mut TestAppContext) {
    let files = [("site/ONE.md", "x"), ("lib/AGENTS.md", "all")];
    let mut room = Room::new("instructions-follow", with_files(), &files, cx);
    let tab = room.go_to_instructions();
    let lib = room.folder.0.join("lib");
    room.workspace
        .update_in(room.cx, |it, window, cx| it.add_folder(lib, window, cx))
        .unwrap();
    next_look(room.cx);
    assert_eq!(
        said(&tab, &mut room)[2..],
        [
            "Of the project site:",
            "ONE.md|",
            "Of the project lib:",
            "AGENTS.md|"
        ]
    );

    let agents = room.cx.update(|_, cx| Agents::global(cx));
    let mut anew = with_files();
    let its = anew.instructions.as_mut().unwrap();
    (its.project, its.project_fallback) = (vec!["AGENTS.md".into()], Vec::new());
    let owner = anew.key.owner.to_string();
    agents.update(room.cx, |it, cx| {
        it.unregister_owner(&owner, cx);
        it.register(anew, cx);
    });
    next_look(room.cx);
    let site = "None. Looked for AGENTS.md.";
    assert_eq!(said(&tab, &mut room)[3], site);

    room.workspace
        .update_in(room.cx, |it, window, cx| it.close_folder(window, cx));
    room.go_to_instructions();
    let tab = room
        .workspace
        .read_with(room.cx, |it, _| it.agents_tab.clone());
    let tab = tab.unwrap().upgrade().unwrap();
    let all = said(&tab, &mut room);
    assert!(all.len() == 2 && all[0] == "Yours:", "{all:?}");

    agents.update(room.cx, |it, cx| it.unregister_owner(&owner, cx));
    next_look(room.cx);
    assert!(!room.is_section_drawn_now());
}

/// With the folder of the user as the project a file can be there twice, and each is another row.
#[gpui::test]
fn a_file_that_is_listed_twice_is_chosen_where_it_was(cx: &mut TestAppContext) {
    let files = [("home/.one/ONE.md", "mine")];
    let mut room = Room::new("instructions-twice", with_files(), &files, cx);
    let home = room.folder.0.join("home");
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.open_folder(home, window, cx).unwrap();
    });
    let tab = room.go_to_instructions();
    let chosen = |room: &mut Room| {
        tab.read_with(room.cx, |it, _| {
            let part = &it.instructions;
            (part.chosen, part.rows.len())
        })
    };
    room.cx.simulate_keystrokes("down");
    assert_eq!(chosen(&mut room), (3, 4));
    room.put("home/ONE.md", "x");
    next_look(room.cx);
    // One more over it.
    assert_eq!(chosen(&mut room), (4, 5));
}
