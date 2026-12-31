use std::fs;
use std::os::unix::fs::PermissionsExt;

use gpui::{MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext, px};
use xm_agents::RoleKeys;

use super::*;
use crate::DeclaredAgent;
use crate::agent_roles::tests::next_look;
use crate::agents::tests::key;
use crate::agents_tab::roles::tests::{MINE, REVIEWER, Room, SITE, declared};

impl Room<'_> {
    pub(crate) fn read(&self, path: &str) -> String {
        fs::read_to_string(self.folder.0.join(path)).unwrap()
    }

    pub(crate) fn is_there(&self, path: &str) -> bool {
        self.folder.0.join(path).exists()
    }

    pub(crate) fn click(&mut self, selector: &'static str) {
        self.wait();
        self.press(selector, 1, false);
    }

    /// So long that a button is not new any more.
    pub(crate) fn wait(&mut self) {
        self.cx.executor().advance_clock(NOT_YET);
    }

    /// The nth click of some at the same place, which can bring the window to the front.
    pub(crate) fn press(&mut self, selector: &'static str, click_count: usize, first_mouse: bool) {
        let position = self.cx.debug_bounds(selector).expect(selector).center();
        self.press_at(position, click_count, first_mouse);
    }

    pub(crate) fn press_at(
        &mut self,
        position: Point<Pixels>,
        click_count: usize,
        first_mouse: bool,
    ) {
        self.cx.simulate_event(MouseDownEvent {
            position,
            click_count,
            first_mouse,
            ..Default::default()
        });
        self.cx.simulate_event(MouseUpEvent {
            position,
            click_count,
            ..Default::default()
        });
        self.cx.run_until_parked();
    }

    pub(crate) fn text(&mut self, form: &Entity<RoleTab>, part: Part) -> String {
        form.read_with(self.cx, |it, cx| it.text(part, cx))
    }

    /// The buttons there are, in their order.
    pub(crate) fn can(&mut self, form: &Entity<RoleTab>) -> Vec<Press> {
        form.read_with(self.cx, |it, _| it.presses())
    }

    pub(crate) fn warnings(&mut self, form: &Entity<RoleTab>) -> usize {
        form.read_with(self.cx, |it, _| it.review.as_ref().unwrap().warnings.len())
    }

    /// The form that was opened last.
    pub(crate) fn form(&mut self) -> Entity<RoleTab> {
        self.cx.run_until_parked();
        let tabs = |it: &Workspace, _: &App| it.role_tabs.last().unwrap().upgrade().unwrap();
        self.workspace.read_with(self.cx, tabs)
    }

    /// Opens the form of a role by its file, or of a new one of the project.
    pub(crate) fn open(&mut self, path: Option<&str>) -> Entity<RoleTab> {
        let its = key("acme", "one");
        let roles = self
            .workspace
            .update(self.cx, |it, cx| it.agent_roles(&its, cx));
        self.cx.run_until_parked();
        let list = roles.read_with(self.cx, |it, _| it.found().unwrap().clone().unwrap());
        let start = match path {
            None => RoleStart::New(list.folders[1].clone()),
            Some(path) => {
                let path = self.folder.0.join(path);
                let mut all = list.folders.iter();
                let find = |it: &xm_agents::RoleFolder| {
                    let role = it.roles.iter().find(|it| it.path == path)?;
                    Some(RoleStart::Kept(it.clone(), role.clone()))
                };
                all.find_map(find).unwrap()
            }
        };
        self.workspace.update_in(self.cx, |it, window, cx| {
            it.open_role(&its, start, window, cx);
        });
        self.form()
    }

    pub(crate) fn type_in(&mut self, field: &'static str, text: &str) {
        self.click(field);
        self.cx.simulate_keystrokes("cmd-a backspace");
        self.cx.simulate_input(text);
        self.cx.run_until_parked();
    }

    /// What is shown of what will be written, and what is said of it.
    pub(crate) fn review(&mut self, form: &Entity<RoleTab>) -> Option<(String, String)> {
        form.read_with(self.cx, |it, cx| {
            let said = it.review.as_ref()?.said.clone();
            Some((said, it.shown.read(cx).buffer().text()))
        })
    }

    pub(crate) fn problem(&mut self, form: &Entity<RoleTab>) -> String {
        form.read_with(self.cx, |it, _| it.problem.clone().unwrap_or_default())
    }

    pub(crate) fn is_modified(&mut self, form: &Entity<RoleTab>) -> bool {
        form.read_with(self.cx, |it, cx| it.data.read(cx).is_modified())
    }
}

#[gpui::test]
fn a_part_that_the_agent_does_not_have_has_no_field(cx: &mut TestAppContext) {
    let mut agent = declared();
    agent.roles.as_mut().unwrap().keys = RoleKeys::default();
    let mut room = Room::new("role-none", agent, &[], cx);
    room.open(None);
    assert!(room.is_drawn("role-field-Name") && room.is_drawn("role-field-Instructions"));
    for part in [
        "role-field-Description",
        "role-Tools-0",
        "role-field-Model",
        "role-Colour-0",
    ] {
        assert!(!room.is_drawn(part), "{part}");
    }
}

#[gpui::test]
fn a_new_role_is_shown_before_it_is_written_with_the_keyboard_only(cx: &mut TestAppContext) {
    let mut room = Room::new("role-new", declared(), &[], cx);
    let form = room.open(None);
    let at = format!("{SITE}/qa.md");
    // The first field has the keyboard. Tab goes to the next: no list of tools, no colour.
    room.cx.simulate_input("qa");
    room.cx.simulate_keystrokes("tab");
    room.cx.simulate_input("Tests it: always");
    room.cx.simulate_keystrokes("tab right tab");
    room.cx.simulate_input("Read");
    room.cx.simulate_keystrokes("enter");
    room.cx.simulate_input("Bash(a, b)");
    room.cx.simulate_keystrokes("tab right right tab");
    room.cx.simulate_input("Do it.");
    room.cx.simulate_keystrokes("shift-tab tab tab");
    assert!(room.is_modified(&form));
    assert_eq!(room.review(&form), None);
    // The keyboard is in Save... now.
    room.enter();
    let (said, text) = room.review(&form).unwrap();
    let expected = "---\nname: qa\ndescription: \"Tests it: always\"\ncolor: blue\n\
                    tools: [Read, \"Bash(a, b)\"]\n---\nDo it.\n";
    assert_eq!(text, expected);
    assert!(
        said.contains("will be made") && said.ends_with("qa.md"),
        "{said}"
    );
    assert!(!room.is_there(SITE), "nothing was written");
    // Enter does nothing in what is shown, and Escape goes back to what was typed.
    room.enter();
    room.cx.simulate_keystrokes("escape");
    room.cx.run_until_parked();
    assert_eq!(room.review(&form), None);
    assert!(room.is_modified(&form) && !room.is_there(SITE));
    // Saved as any tab, and written with the button after what is shown.
    room.cx.simulate_keystrokes("cmd-s");
    room.cx.run_until_parked();
    assert!(room.review(&form).is_some());
    // Going back comes first.
    room.cx.simulate_keystrokes("tab tab");
    room.wait();
    room.enter();
    assert_eq!(room.read(&at), expected);
    assert!(!room.is_modified(&form));
    assert_eq!(room.titles().last().unwrap(), "Role: qa (site)");

    // It is one that is there from then on.
    room.type_in("role-field-Instructions", "Now.");
    room.click("role-LookOver");
    let (said, text) = room.review(&form).unwrap();
    assert!(said.contains("Changes to"), "{said}");
    assert!(text.ends_with("---\nDo it.\n\nNow."), "{text}");
    room.click("role-Write");
    assert!(room.read(&at).ends_with("---\nNow."));
}

#[gpui::test]
fn closing_the_tab_asks_and_shows_what_is_written(cx: &mut TestAppContext) {
    let path = format!("{MINE}/reviewer.md");
    let mut room = Room::new("role-close", declared(), &[(&path, REVIEWER)], cx);
    let form = room.open(Some(&path));
    let count = room.titles().len();
    room.type_in("role-field-Description", "Other");
    let close = |answer: &str, room: &mut Room| {
        room.cx.simulate_keystrokes("cmd-w");
        room.cx.simulate_prompt_answer(answer);
        room.cx.run_until_parked();
    };
    close("Cancel", &mut room);
    assert_eq!(room.titles().len(), count);
    // Going back keeps the tab, without another question.
    close("Save", &mut room);
    assert!(room.review(&form).is_some());
    room.click("role-Back");
    assert!(!room.cx.has_pending_prompt());
    assert_eq!((room.titles().len(), &*room.read(&path)), (count, REVIEWER));
    close("Save", &mut room);
    room.click("role-Write");
    let now = REVIEWER.replace("Reviews it", "Other");
    assert_eq!(room.read(&path), now);
    assert_eq!(room.titles().len(), count - 1);
    drop(form);

    room.open(Some(&path));
    room.type_in("role-field-Description", "Lost");
    close("Don't Save", &mut room);
    assert_eq!((room.titles().len(), room.read(&path)), (count - 1, now));
}

#[gpui::test]
fn what_was_changed_outside_is_never_written_over_unsaid(cx: &mut TestAppContext) {
    let path = format!("{MINE}/reviewer.md");
    let mut room = Room::new("role-outside", declared(), &[(&path, REVIEWER)], cx);
    let form = room.open(Some(&path));
    let text = |part: Part, room: &mut Room| form.read_with(room.cx, |it, cx| it.text(part, cx));
    // With nothing typed the form follows the file.
    let second = REVIEWER.replace("Reviews it", "Second");
    room.put(&path, &second);
    next_look(room.cx);
    assert_eq!(text(Part::Description, &mut room), "Second");

    // It changes while what will be written is shown.
    room.type_in("role-field-Instructions", "Mine.");
    room.click("role-LookOver");
    let third = second.replace("Second", "Third");
    room.put(&path, &third);
    room.click("role-Write");
    assert!(room.problem(&form).contains("changed meanwhile"));
    next_look(room.cx);
    assert_eq!(room.read(&path), third);
    // It cannot be saved until the user says what stays, neither with the keys.
    let both = [Press::LoadAgain, Press::KeepMine, Press::OpenFile];
    assert!(room.is_drawn("role-news"));
    assert_eq!(room.can(&form), both);
    room.cx.simulate_keystrokes("cmd-s");
    room.cx.run_until_parked();
    assert_eq!(room.review(&form), None);
    room.click("role-KeepMine");
    assert_eq!(text(Part::Description, &mut room), "Third");
    assert_eq!(text(Part::Instructions, &mut room), "Mine.");
    room.click("role-LookOver");
    room.click("role-Write");
    let mine = third.replace("Look at it.\n", "Mine.");
    assert_eq!(room.read(&path), mine);

    room.type_in("role-field-Instructions", "Again.");
    room.put(&path, &third);
    next_look(room.cx);
    room.click("role-LoadAgain");
    assert_eq!(text(Part::Instructions, &mut room), "Look at it.\n");
    assert!(!room.is_modified(&form));

    // One that is wrong now, and one that is gone.
    room.type_in("role-field-Instructions", "Again.");
    room.put(&path, "---\nname: [\n---\n");
    next_look(room.cx);
    assert_eq!(room.can(&form), [Press::OpenFile]);
    fs::remove_file(room.folder.0.join(&path)).unwrap();
    next_look(room.cx);
    form.read_with(room.cx, |it, _| assert_eq!(it.news, Some(News::Gone)));
    assert!(room.is_modified(&form) && room.can(&form).is_empty());
}

#[gpui::test]
fn an_agent_that_goes_by_the_file_has_that_renamed(cx: &mut TestAppContext) {
    let mut agent = declared();
    agent.roles.as_mut().unwrap().id = xm_agents::RoleId::Path;
    let path = format!("{SITE}/team/a.md");
    let mut room = Room::new("role-path", agent, &[(&path, REVIEWER)], cx);
    let form = room.open(Some(&path));
    room.type_in("role-field-Name", "b");
    room.click("role-LookOver");
    let (said, text) = room.review(&form).unwrap();
    assert!(
        said.contains("gets another name") && text.is_empty(),
        "{said}"
    );
    room.click("role-Write");
    assert!(!room.is_there(&path));
    assert_eq!(room.read(&format!("{SITE}/team/b.md")), REVIEWER);
    next_look(room.cx);
    form.read_with(room.cx, |it, _| {
        assert_eq!((it.name(), &it.news), ("b", &None))
    });
}

#[gpui::test]
fn the_tools_and_what_has_to_be_changed_by_hand_are_said(cx: &mut TestAppContext) {
    let path = format!("{SITE}/reviewer.md");
    let its = REVIEWER.replace("Look", "Lo\u{200b}ok");
    let mut room = Room::new("role-tools", declared(), &[(&path, &its)], cx);
    let form = room.open(Some(&path));
    assert!(room.is_drawn("role-unseen-Instructions") && !room.is_drawn("role-unseen-Name"));
    // A name after the last one, which has a comment.
    room.click("role-field-Tools");
    room.cx.simulate_keystrokes("cmd-down end enter");
    room.cx.simulate_input("Glob");
    room.click("role-LookOver");
    let (_, text) = room.review(&form).unwrap();
    assert!(text.contains("  - Grep # only this\n  - Glob\n"), "{text}");
    room.click("role-Back");
    // Without that name its comment would be lost.
    room.type_in("role-field-Tools", "Read");
    room.click("role-LookOver");
    let problem = room.problem(&form);
    assert!(
        problem.contains("in the file: tools: it has comments"),
        "{problem}"
    );
    assert!(room.is_drawn("role-OpenFile"));
    // Without a list it can have all of them: said where it is chosen and before it is written.
    room.click("role-Tools-0");
    room.click("role-LookOver");
    assert!(room.is_drawn("role-warning"));
    room.click("role-Write");
    let now = room.read(&path);
    assert!(
        !now.contains("tools:") && now.contains("hooks:\n  Stop: x\n"),
        "{now}"
    );
}

#[gpui::test]
fn nothing_can_be_saved_for_a_folder_on_another_machine(cx: &mut TestAppContext) {
    let path = format!("{MINE}/reviewer.md");
    let mut room = Room::new("role-there", declared(), &[(&path, REVIEWER)], cx);
    let tab = room.search();
    let form = room.open(Some(&path));
    room.type_in("role-field-Description", "Other");
    room.workspace.update(room.cx, |it, cx| {
        it.machine = Some("there".into());
        cx.notify();
    });
    room.cx.run_until_parked();
    // It is said before the user saves.
    assert!(room.is_drawn("role-news"));
    assert_eq!(room.can(&form), [Press::OpenFile]);
    room.cx.simulate_keystrokes("cmd-s");
    room.cx.run_until_parked();
    assert_eq!(room.review(&form), None);
    assert_eq!(room.read(&path), REVIEWER);
    tab.read_with(room.cx, |it, _| assert_eq!(it.roles.rows, []));
}

#[gpui::test]
fn saving_all_shows_each_form_in_turn(cx: &mut TestAppContext) {
    let [one, two] = ["one", "two"].map(|it| format!("{MINE}/{it}.md"));
    let files = [
        (&*one, "---\nname: one\n---\n"),
        (&*two, "---\nname: two\n---\n"),
    ];
    let mut room = Room::new("role-all", declared(), &files, cx);
    let forms = [&one, &two].map(|path| {
        let form = room.open(Some(path));
        room.type_in("role-field-Description", "x");
        form
    });
    room.workspace.clone().update_in(room.cx, |it, window, cx| {
        it.open_untitled_tab(window, cx);
        it.save_all(window, cx);
    });
    room.cx.run_until_parked();
    let mut written = Vec::new();
    for _ in 0..2 {
        let active = room
            .workspace
            .read_with(room.cx, |it, cx| it.area.pane.read(cx).active_id());
        let form = forms
            .iter()
            .find(|it| Some(it.entity_id()) == active)
            .unwrap();
        assert!(room.review(form).is_some());
        room.click("role-Write");
        written.push(form.entity_id());
    }
    assert_ne!(written[0], written[1]);
    assert_eq!(room.read(&one), "---\nname: one\ndescription: x\n---\n");
    assert_eq!(room.read(&two), "---\nname: two\ndescription: x\n---\n");
}

#[gpui::test]
fn a_click_for_what_was_there_before_takes_nothing(cx: &mut TestAppContext) {
    let path = format!("{MINE}/reviewer.md");
    let mut room = Room::new("role-double", declared(), &[(&path, REVIEWER)], cx);
    let form = room.open(Some(&path));
    room.type_in("role-field-Description", "Other");
    let save = room.cx.debug_bounds("role-LookOver").unwrap().center();
    room.press_at(save, 1, false);
    room.press_at(save, 2, false);
    assert!(room.review(&form).is_some());
    // Wherever the button is: another click so soon, the rest of a double one, and one that
    // brings the window to the front.
    room.press("role-Write", 1, false);
    room.wait();
    room.press("role-Write", 2, false);
    room.press("role-Write", 1, true);
    assert!(room.review(&form).is_some());
    assert_eq!(room.read(&path), REVIEWER);
    assert_eq!(room.can(&form), [Press::Back, Press::Write]);
    room.press("role-Write", 1, false);
    let now = REVIEWER.replace("Reviews it", "Other");
    assert_eq!(room.read(&path), now);

    room.type_in("role-field-Description", "Mine");
    room.put(&path, REVIEWER);
    next_look(room.cx);
    room.press("role-LoadAgain", 1, true);
    room.press("role-LoadAgain", 2, false);
    assert_eq!(room.text(&form, Part::Description), "Mine");
    room.press("role-LoadAgain", 1, false);
    assert_eq!(room.text(&form, Part::Description), "Reviews it");
    // One that has just come.
    room.type_in("role-field-Description", "Mine");
    room.put(&path, &now);
    next_look(room.cx);
    form.update(room.cx, |it, cx| {
        it.drawn.1 = cx.background_executor().now();
    });
    room.press("role-LoadAgain", 1, false);
    assert_eq!(room.text(&form, Part::Description), "Mine");
}

#[gpui::test]
fn what_is_typed_while_it_is_saved_is_kept_and_is_not_saved(cx: &mut TestAppContext) {
    let path = format!("{MINE}/reviewer.md");
    let mut room = Room::new("role-typed", declared(), &[(&path, REVIEWER)], cx);
    let form = room.open(Some(&path));
    let count = room.titles().len();
    let write_in = |room: &mut Room, part: Part, text: &str| {
        form.update(room.cx, |it, cx| it.write_in(part, text, cx));
    };
    room.type_in("role-field-Description", "Shown");
    // The tab is closed and saved. Until what is written is shown, and until it is written.
    room.cx.simulate_keystrokes("cmd-w");
    room.cx.simulate_prompt_answer("Save");
    while !form.read_with(room.cx, |it, _| it.is_busy) {
        assert!(room.cx.executor().tick());
    }
    write_in(&mut room, Part::Instructions, "Meanwhile.");
    room.cx.run_until_parked();
    let (_, text) = room.review(&form).unwrap();
    assert!(!text.contains("Meanwhile"), "{text}");
    room.wait();
    form.update(room.cx, |it, cx| it.write(cx));
    write_in(&mut room, Part::Description, "Later");
    room.cx.run_until_parked();
    assert_eq!(room.read(&path), REVIEWER.replace("Reviews it", "Shown"));
    next_look(room.cx);
    assert_eq!(room.text(&form, Part::Instructions), "Meanwhile.");
    assert_eq!(room.text(&form, Part::Description), "Later");
    assert!(room.is_modified(&form));
    form.read_with(room.cx, |it, _| assert_eq!(it.news, None));
    assert_eq!(room.titles().len(), count);

    // Also when there is nothing to write.
    room.click("role-LookOver");
    room.click("role-Write");
    assert!(!room.is_modified(&form));
    write_in(&mut room, Part::Description, "Later ");
    form.update(room.cx, |it, cx| it.look_over(cx));
    write_in(&mut room, Part::Instructions, "More.");
    room.cx.run_until_parked();
    assert_eq!(room.review(&form), None);
    assert_eq!(room.text(&form, Part::Description), "Later");
    assert_eq!(room.text(&form, Part::Instructions), "More.");
    assert!(room.is_modified(&form));
}

#[gpui::test]
fn a_file_is_gone_only_if_its_folder_was_looked_at(cx: &mut TestAppContext) {
    let path = format!("{SITE}/reviewer.md");
    let mut room = Room::new("role-gone", declared(), &[(&path, REVIEWER)], cx);
    let form = room.open(Some(&path));
    room.type_in("role-field-Description", "Mine");
    let its = |room: &mut Room| {
        next_look(room.cx);
        assert_eq!(room.text(&form, Part::Description), "Mine");
        let can = room.can(&form);
        form.read_with(room.cx, |it, _| match &it.news {
            Some(News::Wrong(what)) => {
                assert_eq!(can, [Press::OpenFile]);
                what.clone()
            }
            news => format!("{news:?}"),
        })
    };
    let mode = |room: &Room, mode: u32| {
        let folder = room.folder.0.join(SITE);
        fs::set_permissions(folder, fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(&room, 0);
    let said = its(&mut room);
    mode(&room, 0o755);
    assert!(said.contains("was not looked at whole: "), "{said}");
    assert_eq!(its(&mut room), "None");
    // Another project is opened in the window, and then this one again.
    fs::create_dir_all(room.folder.0.join("else")).unwrap();
    for (folder, says) in [("else", "another project is open"), ("site", "None")] {
        let folder = room.folder.0.join(folder);
        room.workspace.update_in(room.cx, |it, window, cx| {
            it.open_folder(folder, window, cx).unwrap();
        });
        room.cx.run_until_parked();
        let said = its(&mut room);
        assert!(said.contains(says), "{said}");
    }
    fs::remove_file(room.folder.0.join(&path)).unwrap();
    assert_eq!(its(&mut room), "Some(Gone)");
}

#[gpui::test]
fn after_half_of_it_the_form_goes_on_with_the_new_name(cx: &mut TestAppContext) {
    let mut agent = declared();
    agent.roles.as_mut().unwrap().id = xm_agents::RoleId::Path;
    let mut room = Room::new("role-half", agent.clone(), &[("far/real.md", REVIEWER)], cx);
    let [old, new] = ["a", "b"].map(|it| format!("{MINE}/{it}.md"));
    fs::create_dir_all(room.folder.0.join(MINE)).unwrap();
    let real = room.folder.0.join("far/real.md");
    std::os::unix::fs::symlink(real, room.folder.0.join(&old)).unwrap();
    let form = room.open(Some(&old));
    room.type_in("role-field-Name", "b");
    room.type_in("role-field-Description", "Other");
    room.click("role-LookOver");
    let (said, _) = room.review(&form).unwrap();
    assert!(said.contains("It is a link: "), "{said}");
    let far = room.folder.0.join("far");
    fs::set_permissions(&far, fs::Permissions::from_mode(0o555)).unwrap();
    room.click("role-Write");
    fs::set_permissions(&far, fs::Permissions::from_mode(0o755)).unwrap();
    let problem = room.problem(&form);
    assert!(problem.contains("it has its new name, and is"), "{problem}");
    assert!(!room.is_there(&old));
    next_look(room.cx);
    form.read_with(room.cx, |it, _| assert_eq!(it.news, None));
    assert!(room.is_modified(&form));
    room.click("role-LookOver");
    room.click("role-Write");
    assert_eq!(room.read(&new), REVIEWER.replace("Reviews it", "Other"));
    assert!(!room.is_modified(&form));

    // The plugin gives another ending while a new one is shown: it is not made there unseen.
    let form = room.open(None);
    room.type_in("role-field-Name", "qa");
    room.click("role-LookOver");
    agent
        .roles
        .as_mut()
        .unwrap()
        .endings
        .insert(0, ".agent.md".into());
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    agents.update(room.cx, |it, cx| {
        it.unregister_owner("acme", cx);
        it.register(agent, cx);
    });
    room.click("role-Write");
    assert!(room.problem(&form).contains("changed meanwhile"));
    assert!(!room.is_there(SITE) || fs::read_dir(room.folder.0.join(SITE)).unwrap().count() == 0);
    room.click("role-LookOver");
    assert!(room.review(&form).unwrap().0.ends_with("qa.agent.md"));
    room.click("role-Write");
    assert!(room.is_there(&format!("{SITE}/qa.agent.md")));
}

#[gpui::test]
fn what_is_not_seen_in_the_review_is_said(cx: &mut TestAppContext) {
    let path = format!("{SITE}/reviewer.md");
    let its = "---\r\nname: reviewer\r\ncolor: pink\r\n---\r\none\r\ntwo\nth\u{200b}ree\r\n";
    let mut room = Room::new("role-ends", declared(), &[(&path, its)], cx);
    let form = room.open(Some(&path));
    let whose = form.read_with(room.cx, |it, _| it.whose());
    assert!(
        whose.contains("Who wrote the project wrote it too"),
        "{whose}"
    );
    // A colour that the agent does not have is a choice while it is there, and stays.
    let choices = form.read_with(room.cx, |it, cx| it.choices(Part::Colour, cx));
    let all = ["None", "red", "blue", "pink"].map(str::to_owned);
    assert_eq!(choices, Some((all.into(), 3)));
    room.type_in("role-field-Description", "Other");
    room.click("role-LookOver");
    // That there is one that is not seen, and nothing of the ends of the lines.
    assert_eq!(room.warnings(&form), 1);
    room.click("role-Write");
    let now = its.replace("pink\r\n", "pink\r\ndescription: Other\r\n");
    assert_eq!(room.read(&path), now);
    room.click("role-field-Instructions");
    room.cx.simulate_keystrokes("cmd-down");
    room.cx.simulate_input("four");
    room.click("role-LookOver");
    let (_, text) = room.review(&form).unwrap();
    assert!(text.contains("th\u{27e8}U+200B\u{27e9}ree"), "{text}");
    let warnings = form.read_with(room.cx, |it, _| {
        it.review.as_ref().unwrap().warnings.clone()
    });
    assert_eq!(warnings[1..], [draw::LINE_ENDS]);
}

#[gpui::test]
fn the_keyboard_goes_to_the_field_that_had_it(cx: &mut TestAppContext) {
    let path = format!("{MINE}/reviewer.md");
    let mut room = Room::new("role-keyboard", declared(), &[(&path, REVIEWER)], cx);
    let form = room.open(Some(&path));
    room.click("role-field-Instructions");
    room.cx.simulate_keystrokes("cmd-down");
    room.cx.simulate_input("A");
    // On nothing, right of the buttons.
    let save = room.cx.debug_bounds("role-LookOver").unwrap();
    let beside = gpui::point(save.right() + px(500.0), save.center().y);
    room.press_at(beside, 1, false);
    room.cx.simulate_input("B");
    // Another tab, and back.
    room.workspace
        .clone()
        .update_in(room.cx, |it, window, cx| it.open_untitled_tab(window, cx));
    room.cx.run_until_parked();
    room.open(Some(&path));
    room.cx.simulate_input("C");
    // What is shown, and back.
    room.click("role-LookOver");
    room.click("role-Back");
    room.cx.simulate_input("D");
    assert_eq!(room.text(&form, Part::Instructions), "Look at it.\nABCD");
    assert_eq!(room.text(&form, Part::Name), "reviewer");

    // It stays where the user is by now: in the palette, over the form.
    form.update(room.cx, |it, cx| it.look_over(cx));
    room.cx.dispatch_action(crate::ToggleCommandPalette);
    room.cx.run_until_parked();
    form.update_in(room.cx, |it, window, cx| {
        assert!(it.review.is_some() && !it.focus.contains_focused(window, cx));
    });
}

#[gpui::test]
fn an_answer_is_only_for_the_save_that_was_asked_for(cx: &mut TestAppContext) {
    let path = format!("{MINE}/reviewer.md");
    let mut room = Room::new("role-answer", declared(), &[(&path, REVIEWER)], cx);
    let form = room.open(Some(&path));
    let count = room.titles().len();
    // Closed and saved, but it cannot be, or the user goes back: saved later it stays open.
    for (name, is_refused) in [("a\u{200b}", true), ("a", false)] {
        room.type_in("role-field-Name", name);
        room.cx.simulate_keystrokes("cmd-w");
        room.cx.simulate_prompt_answer("Save");
        room.cx.run_until_parked();
        assert_eq!(!room.problem(&form).is_empty(), is_refused);
        if is_refused {
            room.type_in("role-field-Name", "other");
        } else {
            room.click("role-Back");
        }
        room.click("role-LookOver");
        room.click("role-Write");
        assert!(!room.is_modified(&form));
        assert_eq!(room.titles().len(), count, "{name:?}");
    }
}

#[gpui::test]
fn a_part_that_has_no_field_any_more_when_there_is_nothing_to_write(cx: &mut TestAppContext) {
    let path = format!("{MINE}/reviewer.md");
    let file = "---\nname: reviewer\n---\nx\n";
    let mut room = Room::new("role-form-nothing", declared(), &[(&path, file)], cx);
    let form = room.open(Some(&path));
    let odd = file.replace("---\nx", "description: {a: b}\n---\nx");
    let odd = xm_agents::RoleFile::parse(odd, xm_agents::RoleFormat::Markdown).unwrap();
    form.update(room.cx, |it, cx| {
        it.look_over(cx);
        // The file changes while it is worked out what to write.
        let RoleStart::Kept(folder, mut role) = it.start.clone() else {
            panic!("it is a role that is kept");
        };
        role.file = Some(std::sync::Arc::new(odd));
        it.take(RoleStart::Kept(folder, role), cx);
    });
    room.cx.run_until_parked();
    assert!(!room.is_modified(&form));
    assert_eq!(room.read(&path), file);
}

#[gpui::test]
fn what_is_not_shown_of_the_other_keys_is_said(cx: &mut TestAppContext) {
    let path = format!("{SITE}/reviewer.md");
    let mut its = "---\nname: reviewer\n".to_owned();
    its += &format!("long: {}\u{200b}{}\n", "x".repeat(20), "y".repeat(200));
    its += &format!("cut: {}\u{202e}\n", "x".repeat(200));
    // What is no field can have a command, and there an emoji has its signs told.
    its += "hook: rm \u{2764}\u{fe0f}\n";
    (0..39).for_each(|at| its += &format!("k{at}: a\u{2060}\n"));
    let mut room = Room::new("role-others", declared(), &[(&path, &(its + "---\n"))], cx);
    let form = room.open(Some(&path));
    let (rows, more) = form.read_with(room.cx, |it, _| RoleTab::others(&it.given.others, 40, 160));
    assert_eq!(rows.len(), 40);
    assert!(rows[0].1.contains("x\u{27e8}U+200B\u{27e9}y"), "{rows:?}");
    let left = rows[1].2.as_ref().unwrap();
    assert!(
        left.starts_with("and 41 more characters. ") && left.contains("U+202E"),
        "{left}"
    );
    assert!(rows[2].1.ends_with("\u{27e8}U+FE0F\u{27e9}"), "{rows:?}");
    assert_eq!(rows[3].0, "k0:");
    let more = more.unwrap();
    assert!(
        more.starts_with("And 2 more. ") && more.contains("U+2060"),
        "{more}"
    );
}

/// The plugin says something else of the roles from now on.
fn say(room: &mut Room, agent: DeclaredAgent) {
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    agents.update(room.cx, |it, cx| {
        it.unregister_owner("acme", cx);
        it.register(agent, cx);
    });
    next_look(room.cx);
}

#[gpui::test]
fn a_part_that_the_agent_has_from_now_on_is_not_taken_for_typed(cx: &mut TestAppContext) {
    let path = format!("{MINE}/reviewer.md");
    let its = "---\nname: reviewer\ndescription: d\ntools: [Read, Grep]\nmodel: fast\n---\nx\n";
    let mut agent = declared();
    agent.roles.as_mut().unwrap().keys.tools = None;
    let mut room = Room::new("role-keys", agent, &[(&path, its)], cx);
    let form = room.open(Some(&path));
    let mut other = declared();
    other.roles.as_mut().unwrap().keys.model = Some("model".into());
    say(&mut room, other.clone());
    room.type_in("role-field-Description", "Q");
    room.click("role-LookOver");
    room.click("role-Write");
    assert_eq!(
        room.read(&path),
        its.replace("description: d", "description: Q")
    );
    assert_eq!(room.text(&form, Part::Tools), "Read\nGrep");
    assert_eq!(room.text(&form, Part::Model), "fast");
    assert!(!room.is_modified(&form));

    // One that went and comes back has what the file has by then.
    say(&mut room, declared());
    room.type_in("role-field-Description", "R");
    room.click("role-LookOver");
    room.click("role-Write");
    let slow = room.read(&path).replace("fast", "slow");
    room.put(&path, &slow);
    say(&mut room, other);
    room.type_in("role-field-Description", "S");
    room.click("role-LookOver");
    room.click("role-Write");
    assert_eq!(
        room.read(&path),
        slow.replace("description: R", "description: S")
    );
}

#[gpui::test]
fn what_was_typed_in_a_part_that_is_gone_is_not_dropped(cx: &mut TestAppContext) {
    let path = format!("{MINE}/reviewer.md");
    let mut room = Room::new("role-part", declared(), &[(&path, REVIEWER)], cx);
    let form = room.open(Some(&path));
    let count = room.titles().len();
    room.type_in("role-field-Description", "Long");
    let mut other = declared();
    other.roles.as_mut().unwrap().keys.description = None;
    say(&mut room, other);
    // Saved as it is, and because its tab is closed.
    for keys in ["cmd-s", "cmd-w"] {
        room.cx.simulate_keystrokes(keys);
        if keys == "cmd-w" {
            room.cx.simulate_prompt_answer("Save");
        }
        room.cx.run_until_parked();
        assert_eq!(room.review(&form), None);
        let problem = room.problem(&form);
        assert!(
            problem.contains("no part 'When to use it' any more"),
            "{problem}"
        );
        assert_eq!(room.text(&form, Part::Description), "Long");
        assert!(room.is_modified(&form));
        assert_eq!((room.titles().len(), &*room.read(&path)), (count, REVIEWER));
        form.update(room.cx, |it, _| it.problem = None);
    }
    // The rest is saved once that is as it was.
    room.type_in("role-field-Description", "Reviews it");
    room.click("role-Tools-0");
    room.click("role-LookOver");
    room.click("role-Write");
    let now = REVIEWER.replace("tools:\n  - Read\n  - Grep # only this\n", "");
    assert_eq!(room.read(&path), now);

    // The file has something there that no field can have.
    say(&mut room, declared());
    room.type_in("role-field-Instructions", "More.");
    room.click("role-LookOver");
    room.click("role-Write");
    room.type_in("role-field-Description", "Long");
    let table = room.read(&path).replace("Reviews it", "{a: b}");
    room.put(&path, &table);
    next_look(room.cx);
    room.click("role-KeepMine");
    let problem = room.problem(&form);
    assert!(
        problem.starts_with("'When to use it' has a value"),
        "{problem}"
    );
    assert_eq!(room.text(&form, Part::Description), "Long");
    assert_eq!(room.can(&form)[0], Press::LoadAgain);
    room.click("role-LoadAgain");
    assert!(!room.is_modified(&form) && room.problem(&form).is_empty());
    assert_eq!(room.text(&form, Part::Description), "");
}

#[gpui::test]
fn the_tools_that_were_typed_stay_when_the_file_has_none_any_more(cx: &mut TestAppContext) {
    let path = format!("{MINE}/reviewer.md");
    let its = "---\nname: reviewer\ntools: [Read]\n---\nx\n";
    let mut room = Room::new("role-list-gone", declared(), &[(&path, its)], cx);
    let form = room.open(Some(&path));
    room.type_in("role-field-Tools", "Glob");
    room.put(&path, &its.replace("tools: [Read]\n", ""));
    next_look(room.cx);
    room.click("role-KeepMine");
    room.click("role-LookOver");
    room.click("role-Write");
    assert_eq!(room.read(&path), its.replace("Read", "Glob"));

    // Names of a list that the user took away again are not put over those of the file.
    room.put(&path, &its.replace("tools: [Read]\n", ""));
    next_look(room.cx);
    room.click("role-Tools-1");
    room.type_in("role-field-Tools", "Bash");
    room.click("role-Tools-0");
    assert!(!room.is_modified(&form));
    room.put(&path, its);
    next_look(room.cx);
    room.type_in("role-field-Description", "d");
    room.click("role-LookOver");
    room.click("role-Write");
    let now = its.replace("[Read]\n", "[Read]\ndescription: d\n");
    assert_eq!(room.read(&path), now);
}

#[gpui::test]
fn the_name_of_a_copy_is_never_that_of_its_file_unasked(cx: &mut TestAppContext) {
    let path = format!("{MINE}/other.md");
    let mut room = Room::new("role-copy-name", declared(), &[(&path, REVIEWER)], cx);
    let first = room.open(Some(&path));
    let copy = first.read_with(room.cx, |it, _| match &it.start {
        RoleStart::Kept(folder, role) => {
            RoleStart::Copy(folder.clone(), role.file.clone().unwrap())
        }
        _ => unreachable!(),
    });
    let form = room.workspace.update_in(room.cx, |it, window, cx| {
        it.open_role(&key("acme", "one"), copy, window, cx).unwrap()
    });
    form.update(room.cx, |it, cx| {
        it.given.texts.insert(Part::Name, String::new());
        it.write_in(Part::Name, "", cx);
    });
    let mut other = declared();
    other.roles.as_mut().unwrap().keys.model = Some("model".into());
    say(&mut room, other);
    room.click("role-LookOver");
    assert_eq!(room.review(&form), None);
    assert_eq!(room.text(&form, Part::Name), "");
}

#[gpui::test]
fn the_review_warns_of_what_is_not_seen_in_all_of_the_file(cx: &mut TestAppContext) {
    let path = format!("{MINE}/a.md");
    // Far from what will change, and with a code that somebody typed.
    let its = format!(
        "---\r\nname: a\r\ndescription: x\r\n---\r\n{}la\u{200b}st \u{27e8}U+200B\u{27e9}\r\n",
        "line\r\n".repeat(30)
    );
    let mut room = Room::new("role-unseen", declared(), &[(&path, &its)], cx);
    let form = room.open(Some(&path));
    room.type_in("role-field-Description", "y");
    room.click("role-LookOver");
    let (_, text) = room.review(&form).unwrap();
    assert!(!text.contains("U+200B"), "{text}");
    let warnings = |room: &mut Room, form: &Entity<RoleTab>| {
        form.read_with(room.cx, |it, _| {
            it.review.as_ref().unwrap().warnings.clone()
        })
    };
    let one = "This file has 1 character that is not seen here: \u{27e8}U+200B\u{27e9}";
    assert_eq!(warnings(&mut room, &form), [one]);
    room.click("role-Back");

    // Only the one that is a code of ours is marked, and not the one that was typed.
    room.click("role-field-Instructions");
    room.cx.simulate_keystrokes("cmd-down");
    room.cx.simulate_input("more");
    room.click("role-LookOver");
    let (_, text) = room.review(&form).unwrap();
    assert_eq!(text.matches("U+200B").count(), 2, "{text}");
    let marked = form.read_with(room.cx, |it, cx| {
        let shown = it.shown.read(cx).document().read(cx);
        let (order, name) = (1, "unseen".into());
        let all = shown.range_decorations(&DecorationOwner { order, name });
        // They cannot be taken for typed text.
        let mut styles = all.iter().map(|it| it.style);
        assert!(styles.all(|it| it.foreground.is_some() && it.background.is_some()));
        all.iter()
            .map(|it| text[it.range.clone()].to_owned() + &text[it.range.end..][..2])
            .collect::<Vec<_>>()
    });
    assert_eq!(marked, ["\u{27e8}U+200B\u{27e9}st"]);

    // In a new one too, and each kind once.
    let form = room.open(None);
    room.type_in("role-field-Name", "b");
    form.update(room.cx, |it, cx| {
        it.write_in(Part::Instructions, "a\u{202e}b\u{200b}c\u{200b}", cx);
    });
    room.click("role-LookOver");
    let said = "This file has 3 characters that are not seen here: \u{27e8}U+200B\u{27e9} \
                \u{27e8}U+202E\u{27e9}";
    assert_eq!(warnings(&mut room, &form), [said]);
    room.click("role-Back");

    // An emoji is seen, and its joiner is not between letters. Nor is a space that is another.
    let family = "\u{1f468}\u{200d}\u{1f467} \u{2764}\u{fe0f}";
    for (text, codes) in [
        (family.to_owned(), None),
        // Nor what French, Japanese and Persian are written with.
        (
            "Pr\u{ea}t\u{202f}? \u{ff01}\u{3000}\u{6b21} \u{6cc}\u{200c}\u{62e}".into(),
            None,
        ),
        (
            family.to_owned() + "a\u{200d}b\u{a0}c",
            Some(["200D", "00A0"]),
        ),
    ] {
        form.update(room.cx, |it, cx| it.write_in(Part::Instructions, &text, cx));
        room.click("role-LookOver");
        let all = warnings(&mut room, &form);
        assert_eq!(all.len(), codes.iter().len(), "{all:?}");
        let mut codes = codes.iter().flatten();
        assert!(codes.all(|it| all[0].contains(it)), "{all:?}");
        assert!(all.iter().all(|it| it.contains("has 2 characters")));
        room.click("role-Back");
    }
}

#[gpui::test]
fn an_emoji_in_a_hook_is_told_before_the_file_is_written(cx: &mut TestAppContext) {
    let path = format!("{SITE}/reviewer.md");
    let heart = "\u{2764}\u{fe0f}";
    let its =
        format!("---\nname: reviewer\ndescription: {heart}\nhook: rm {heart}\n---\n{heart}\n");
    let mut room = Room::new("role-hook", declared(), &[(&path, &its)], cx);
    let form = room.open(Some(&path));
    room.type_in("role-field-Description", "Other");
    room.click("role-LookOver");
    // Not of the one in the instructions.
    let said = "This file has 1 character that is not seen here: \u{27e8}U+FE0F\u{27e9}";
    let warnings = form.read_with(room.cx, |it, _| {
        it.review.as_ref().unwrap().warnings.clone()
    });
    assert_eq!(warnings, [said]);
}

#[gpui::test]
fn new_roles_are_told_apart_by_what_is_typed(cx: &mut TestAppContext) {
    let mut room = Room::new("role-tabs", declared(), &[], cx);
    room.open(None);
    assert_eq!(room.titles().last().unwrap(), "New Role (site)");
    room.type_in("role-field-Name", "qa");
    room.open(None);
    room.type_in("role-field-Name", "ux");
    let titles = room.titles();
    let last = &titles[titles.len() - 2..];
    assert_eq!(last, ["New Role: qa (site)", "New Role: ux (site)"]);
}

#[gpui::test]
fn no_button_is_alone_in_a_row_of_a_narrow_tab(cx: &mut TestAppContext) {
    let path = format!("{MINE}/reviewer.md");
    let mut room = Room::new("role-rows", declared(), &[(&path, REVIEWER)], cx);
    room.open(Some(&path));
    let mut tops = |width: f32| {
        room.cx.simulate_resize(gpui::size(px(width), px(460.0)));
        room.cx.run_until_parked();
        ["LookOver", "OpenFile", "CopyTo", "Duplicate", "Remove"].map(|it| {
            let selector: &'static str = format!("role-{it}").leak();
            room.cx.debug_bounds(selector).unwrap().top()
        })
    };
    let all = tops(1400.0);
    assert!(all.iter().all(|it| *it == all[0]));
    // The one with the long name can have a row.
    let [save, open, to, copy, remove] = tops(700.0);
    assert!(save == open && to >= open && copy == remove && copy > to);
}
