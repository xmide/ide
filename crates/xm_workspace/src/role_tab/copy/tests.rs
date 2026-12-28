use gpui::{Entity, TestAppContext};
use xm_agents::RoleFormat;

use super::*;
use crate::DeclaredAgent;
use crate::agent_roles::tests::next_look;
use crate::agents::tests::wait_for_the_look;
use crate::agents_tab::roles::tests::{MINE, REVIEWER, Room, SITE, declared};
use crate::role_tab::Press;

/// One with its roles in TOML and no list of tools, as Codex.
fn plain() -> DeclaredAgent {
    let mut agent = declared();
    (agent.key.id, agent.name) = ("two".into(), "Two".into());
    let rules = agent.roles.as_mut().unwrap();
    rules.format = RoleFormat::Toml;
    rules.instructions_key = Some("how".into());
    (rules.user, rules.project) = (Some(".two/agents".into()), vec![".two/agents".into()]);
    rules.endings = vec![".toml".into()];
    (rules.keys.tools, rules.keys.colour) = (None, None);
    rules.keys.colours = Vec::new();
    agent
}

/// One that has a list of tools too, and calls all else in another way.
fn limited() -> DeclaredAgent {
    let mut agent = declared();
    (agent.key.id, agent.name) = ("three".into(), "Three".into());
    let rules = agent.roles.as_mut().unwrap();
    (rules.user, rules.project) = (Some(".three/agents".into()), vec![".three/agents".into()]);
    rules.keys.tools = Some("allowed".into());
    rules.new = vec![("mode".into(), "subagent".into())];
    agent
}

impl Room<'_> {
    fn with(self, agents: impl IntoIterator<Item = DeclaredAgent>) -> Self {
        let all = self.cx.update(|_, cx| Agents::global(cx));
        for agent in agents {
            all.update(self.cx, |it, cx| it.register(agent, cx));
        }
        all.update(self.cx, |it, cx| it.look(cx));
        wait_for_the_look(&all, self.cx);
        self
    }

    fn agents(&mut self, form: &Entity<RoleTab>) -> Vec<String> {
        form.read_with(self.cx, |it, _| {
            it.agents().map(|it| it.0).unwrap_or_default()
        })
    }

    /// Copies the role of a form to the nth agent.
    fn copy(&mut self, form: &Entity<RoleTab>, nth: usize) -> Entity<RoleTab> {
        self.click("role-CopyTo");
        form.update(self.cx, |it, cx| it.choose_agent(nth, cx));
        self.click("role-CopyOver");
        let copy = self.form();
        assert_ne!(&copy, form);
        copy
    }

    fn left(&mut self, copy: &Entity<RoleTab>) -> Vec<(String, String)> {
        copy.read_with(self.cx, |it, _| it.copied().unwrap().left.clone())
    }

    fn copy_warnings(&mut self, copy: &Entity<RoleTab>) -> Vec<String> {
        copy.read_with(self.cx, |it, _| it.copy_warnings())
    }
}

#[gpui::test]
fn a_role_goes_to_another_agent_with_what_is_lost_said_before(cx: &mut TestAppContext) {
    let path = format!("{MINE}/reviewer.md");
    let room = Room::new("role-over", declared(), &[(&path, REVIEWER)], cx);
    let mut room = room.with([plain(), limited()]);
    let form = room.open(Some(&path));
    // With the keyboard: only the others are offered, and the arrows go through them.
    room.click("role-CopyTo");
    assert_eq!(room.agents(&form).len(), 2);
    assert!(!form.read_with(room.cx, |it, _| {
        it.agents().unwrap().0.contains(&"one".into())
    }));
    assert_eq!(room.can(&form), [Press::Back, Press::CopyOver]);
    room.cx.simulate_keystrokes("right");
    room.cx.simulate_keystrokes("escape");
    room.cx.run_until_parked();
    assert!(room.agents(&form).is_empty() && room.can(&form).contains(&Press::CopyTo));
    room.click("role-CopyTo");
    let names = room.agents(&form);
    assert!(
        names.iter().all(|it| it.ends_with(" (not installed)")),
        "{names:?}"
    );
    let two = names.iter().position(|it| it.starts_with("Two")).unwrap();
    assert_eq!(two, 1, "by name: {names:?}");
    room.cx.simulate_keystrokes("right tab tab");
    room.enter();

    let copy = room.form();
    assert_eq!(room.titles().last().unwrap(), "New Role: reviewer");
    let parts = [Part::Name, Part::Description, Part::Instructions];
    let texts = parts.map(|it| room.text(&copy, it));
    assert_eq!(texts, ["reviewer", "Reviews it", "Look at it.\n"]);
    // What stays is named, each with what it was, and nothing of it is in the form.
    let left = room.left(&copy);
    let left: Vec<_> = left.iter().map(|(key, it)| (&**key, &**it)).collect();
    let all = [
        ("Tools", "[Read, Grep]"),
        ("hooks", "{Stop: x}"),
        ("Colour", "red"),
    ];
    assert_eq!(left, all);
    assert!(room.is_drawn("role-copied") && !room.is_drawn("role-Template-0"));
    assert!(room.is_modified(&copy) && !room.is_there("home/.two"));
    // The limit first.
    let [warning] = &*room.copy_warnings(&copy) else {
        panic!()
    };
    for part in [
        "may do more",
        "only the tools of a list",
        "so Two can give it all tools",
        "hooks.",
    ] {
        assert!(warning.contains(part), "{warning}");
    }
    assert!(room.is_drawn("role-copy-warning"));

    // Over what will be written too.
    room.click("role-LookOver");
    let (said, text) = room.review(&copy).unwrap();
    assert!(said.ends_with("Tools, hooks, Colour."), "{said}");
    let first = |it: &RoleTab, _: &gpui::App| it.review.as_ref().unwrap().warnings[0].clone();
    assert_eq!(copy.read_with(room.cx, first), *warning);
    assert!(text.contains("Look at it.") && !text.contains("Read") && !text.contains("hooks"));
    assert!(!room.is_there("home/.two"), "nothing was written");
    room.click("role-Write");
    assert_eq!(room.read("home/.two/agents/reviewer.toml"), text);
    assert_eq!(room.read(&path), REVIEWER);
    // It is a role as any other from then on.
    next_look(room.cx);
    assert!(room.copy_warnings(&copy).is_empty() && !room.is_modified(&copy));
    assert!(room.can(&copy).contains(&Press::CopyTo));
    assert!(copy.read_with(room.cx, |it, _| it.places().is_none()
        && it.left_behind().is_none()));

    // The next one finds the name taken.
    room.open(Some(&path));
    let again = room.copy(&form, two);
    room.click("role-LookOver");
    assert!(room.problem(&again).contains("Give it another name"));

    // One that has a list too says so, until the user names the tools.
    room.open(Some(&path));
    let copy = room.copy(&form, 0);
    let warning = |room: &mut Room| room.copy_warnings(&copy).remove(0);
    assert!(warning(&mut room).contains("so Three can give it all tools"));
    room.click("role-Tools-1");
    let now = warning(&mut room);
    assert!(!now.contains("list") && now.contains("hooks."), "{now}");
}

#[gpui::test]
fn a_role_of_a_project_says_so_also_in_the_folder_of_the_user(cx: &mut TestAppContext) {
    let path = format!("{SITE}/reviewer.md");
    let text = "---\nname: reviewer\n---\nLook\u{200b}.\n";
    let room = Room::new("role-over-project", declared(), &[(&path, text)], cx);
    let mut other = limited();
    let its = &mut other.roles.as_mut().unwrap().project;
    its.push(".three/more/agents".into());
    let mut room = room.with([other]);
    let form = room.open(Some(&path));
    room.type_in("role-field-Description", "Not saved");
    let copy = room.copy(&form, 0);
    // Of the file, which is said.
    assert!(room.is_drawn("role-note"));
    assert_eq!(room.text(&copy, Part::Description), "");
    // It goes to the same place, and nothing but who wrote it is to be said.
    assert_eq!(room.titles().last().unwrap(), "New Role: reviewer (site)");
    assert!(room.left(&copy).is_empty());
    let [warning] = &*room.copy_warnings(&copy) else {
        panic!()
    };
    assert!(warning.contains("project site, so somebody else") && !warning.contains("every"));
    // Of the two folders that it has in a project, the first.
    let places = copy.read_with(room.cx, |it, _| it.places().unwrap());
    assert_eq!(places, (vec!["Yours".into(), "Project site".into()], 1));
    room.click("role-Place-0");
    assert_eq!(room.titles().last().unwrap(), "New Role: reviewer");
    let [warning] = &*room.copy_warnings(&copy) else {
        panic!()
    };
    assert!(warning.contains("somebody else") && warning.contains("every project"));
    // By the rules of the other agent.
    room.type_in("role-field-Name", "a/b");
    room.click("role-LookOver");
    assert!(room.problem(&copy).contains("it has /"));
    room.type_in("role-field-Name", "mine");
    room.click("role-LookOver");
    // Before what else there is to know.
    let warnings = copy.read_with(room.cx, |it, _| {
        it.review.as_ref().unwrap().warnings.clone()
    });
    assert!(warnings[0].contains("somebody else") && warnings[1].contains("not seen"));
    room.click("role-Write");
    let made = "---\nname: mine\nmode: subagent\n---\nLook\u{200b}.\n";
    assert_eq!(room.read("home/.three/agents/mine.md"), made);
    assert!(!room.is_there("site/.three"));
}

#[test]
fn no_key_hides_another_or_how_many_there_are() {
    let long = "a".repeat(900);
    let all = named([&*long, "permissionMode"].into_iter()).unwrap();
    assert!(all.contains("\u{2026}") && all.ends_with(", permissionMode"));
    let all = named(std::iter::repeat_n("key", 14)).unwrap();
    assert!(all.ends_with("key, key and 2 more"), "{all}");
    assert_eq!(named(std::iter::empty()), None);
}

#[gpui::test]
fn it_is_not_copied_where_that_cannot_be(cx: &mut TestAppContext) {
    let path = format!("{MINE}/reviewer.md");
    let mut room = Room::new("role-over-not", declared(), &[(&path, REVIEWER)], cx);
    let form = room.open(Some(&path));
    room.click("role-CopyTo");
    assert!(room.problem(&form).contains("No other agent"));
    let mut without = declared();
    (without.key.id, without.roles) = ("none".into(), None);
    let mut lost = limited();
    // It has roles only in projects, and this folder of it leads out.
    room.put("home/agents/x.md", "x");
    lost.roles.as_mut().unwrap().user = None;
    std::os::unix::fs::symlink(
        room.folder.0.join("home"),
        room.folder.0.join("site/.three"),
    )
    .unwrap();
    let mut room = room.with([without, lost]);
    room.click("role-CopyTo");
    assert_eq!(room.agents(&form).len(), 1);
    let count = room.titles().len();
    room.click("role-CopyOver");
    assert!(room.problem(&form).contains("no folder here"));
    // Another can be chosen.
    assert!(!form.read_with(room.cx, |it, _| it.is_looking()));
    assert_eq!(room.titles().len(), count);
    // Going back while the disk is waited for opens nothing later.
    form.update_in(room.cx, |it, window, cx| {
        it.problem = None;
        it.copy_over(window, cx);
        assert!(it.is_looking());
        // It is the one that was chosen then.
        it.choose_agent(7, cx);
        assert_eq!(it.agents().unwrap().1, 0);
        it.back(cx);
        assert!(!it.is_looking());
    });
    room.cx.run_until_parked();
    assert!(room.problem(&form).is_empty());
    room.click("role-CopyTo");
    // The form is as it was, and not of a file that is another by now.
    room.click("role-Back");
    room.type_in("role-field-Description", "Mine");
    // Not while something else is waited for: going back would stop that.
    form.update_in(room.cx, |it, window, cx| {
        it.press(Press::LookOver, window, cx);
        it.press(Press::CopyTo, window, cx);
    });
    room.cx.run_until_parked();
    assert!(room.review(&form).is_some() && room.agents(&form).is_empty());
    room.click("role-Back");
    // Saving is of the form.
    room.click("role-CopyTo");
    room.cx.simulate_keystrokes("cmd-s");
    room.cx.run_until_parked();
    assert!(room.review(&form).is_some() && room.agents(&form).is_empty());
    room.click("role-Back");
    room.click("role-CopyTo");
    room.put(&path, &REVIEWER.replace("Reviews it", "Other"));
    next_look(room.cx);
    assert_eq!(room.can(&form), [Press::Back]);
    room.click("role-Back");
    assert!(!room.can(&form).contains(&Press::CopyTo));
}
