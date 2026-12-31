use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use gpui::TestAppContext;
use xm_agents::{RoleId, SkillFirst, SkillRules, UserVariables};

use super::*;
use crate::agent_roles::tests::next_look;
use crate::agents::tests::wait_for_the_look;
use crate::agents_tab::roles::tests::{Room, declared};
use crate::{Agents, SearchAgentSkills};

const MINE: &str = "home/.one/skills";
const SITE: &str = "site/.one/skills";
const DEPLOY: &str = "---\nname: deploy\ndescription: Puts it there\nlicense: MIT\nhooks:\n  Stop: x\n\
                      allowed-tools: Bash(git *)\n---\nDo it.\n";

fn with_skills(first: Option<SkillFirst>) -> DeclaredAgent {
    let own = |all: &[&str]| all.iter().map(|it| it.to_string()).collect();
    let mut agent = declared();
    agent.skills = Some(SkillRules {
        user: own(&[".one/skills", ".all/skills"]),
        user_variables: UserVariables::default(),
        project: own(&[".one/skills", ".all/skills"]),
        id: RoleId::Name,
        first,
        is_order_known: true,
        others: None,
        command: Some("/${id}".into()),
    });
    agent
}

fn skill(name: &str, about: &str) -> String {
    format!("---\nname: {name}\ndescription: {about}\n---\n")
}

impl Room<'_> {
    /// Opens the Agents tab with the keyboard in the search over the skills.
    fn skills_tab(&mut self) -> Entity<AgentsTab> {
        self.cx.dispatch_action(SearchAgentSkills);
        let agents = self.cx.update(|_, cx| Agents::global(cx));
        wait_for_the_look(&agents, self.cx);
        next_look(self.cx);
        let tab = self.workspace.read_with(self.cx, |it, _| {
            it.agents_tab.as_ref().and_then(|it| it.upgrade())
        });
        tab.unwrap()
    }

    /// Its plugin says something else of the agent now.
    fn declare(&mut self, agent: DeclaredAgent) {
        let agents = self.cx.update(|_, cx| Agents::global(cx));
        agents.update(self.cx, |it, cx| {
            it.unregister_owner(&agent.key.owner, cx);
            it.register(agent, cx);
        });
        wait_for_the_look(&agents, self.cx);
        next_look(self.cx);
        next_look(self.cx);
    }

    /// The file that is in front.
    fn file(&mut self) -> Option<PathBuf> {
        let file = self.workspace.read_with(self.cx, |it, cx| {
            let id = it.area.pane.read(cx).active_id()?;
            let file = it.open_files.iter().find(|it| it.views.contains(&id))?;
            Some(file.path.clone())
        })?;
        Some(file.strip_prefix(&self.folder.0).unwrap().to_path_buf())
    }
}

/// The rows as text, with the paths from the folder of the test.
fn said(tab: &Entity<AgentsTab>, room: &mut Room) -> Vec<String> {
    let folder = format!("{}/", recent_folder_label(&room.folder.0));
    tab.read_with(room.cx, |it, _| {
        let rows = it.skills.rows.iter().map(|row| match row {
            SkillRow::Folder(it) | SkillRow::Note(it) => it.clone(),
            SkillRow::More(it) => format!("- {it}"),
            SkillRow::Key((key, value, left), seems) => {
                assert!(left.is_none());
                format!("{} {key} {value}", if *seems { "!" } else { "-" })
            }
            SkillRow::Skill {
                name,
                what,
                note,
                is_wrong,
                ..
            } => {
                let note = note.as_ref().map_or(String::new(), |it| format!("|{it}"));
                format!(
                    "{}{name}|{what}{note}",
                    if *is_wrong { "wrong " } else { "" }
                )
            }
        });
        rows.map(|it| it.replace(&folder, "")).collect()
    })
}

#[gpui::test]
fn the_skills_are_listed_with_what_one_of_the_project_has(cx: &mut TestAppContext) {
    let files = [
        (&*format!("{MINE}/deploy/SKILL.md"), DEPLOY),
        (&format!("{MINE}/deploy/run.sh"), "x"),
        (
            &format!("{MINE}/draw/SKILL.md"),
            &skill("draw", "Makes a picture"),
        ),
        (&format!("{SITE}/deploy/SKILL.md"), DEPLOY),
        (&format!("{SITE}/deploy/run.sh"), "x"),
        (&format!("{SITE}/deploy/a\u{202e}.md"), "x"),
        ("site/.all/skills/plain/SKILL.md", &skill("plain", "Alone")),
    ];
    let mut room = Room::new("skills", with_skills(Some(SkillFirst::User)), &files, cx);
    let tab = room.skills_tab();
    let first = "|the one in home/.one/skills goes first";
    let all = [
        "Yours, in home/.one/skills",
        "deploy|Puts it there",
        "draw|Makes a picture",
        "None in home/.all/skills.",
        "Of the project site, in site/.one/skills",
        &format!("deploy|Puts it there{first}"),
        // Every key, and first what may let it do more.
        "! allowed-tools: Bash(git *)",
        "! hooks: {Stop: x}",
        "- license: MIT",
        "- Also in its folder: a\u{fffd}.md, run.sh",
        "Of the project site, in site/.all/skills",
        "plain|Alone",
    ];
    assert_eq!(said(&tab, &mut room), all);
    // Under the roles, and Enter opens the chosen one, here of the user.
    let top = |room: &mut Room, name| room.cx.debug_bounds(name).unwrap().top();
    assert!(top(&mut room, "agents-roles-search") < top(&mut room, "agents-skills-search"));
    assert!(room.is_drawn("agents-skills-chosen"));
    room.enter();
    assert_eq!(room.file(), Some(format!("{MINE}/deploy/SKILL.md").into()));
    // What one has is passed over.
    room.skills_tab();
    let lit = tab.update_in(room.cx, |it, window, cx| it.lit_role(window, cx));
    assert_eq!(lit, None);
    let whole = |room: &mut Room| tab.read_with(room.cx, |it, _| it.skills.chosen_whole().len());
    assert_eq!(whole(&mut room), 1);
    room.cx.simulate_keystrokes("down down down down up");
    assert_eq!(whole(&mut room), 5);
    room.enter();
    assert_eq!(room.file(), Some(format!("{SITE}/deploy/SKILL.md").into()));
    // Found by what it is for too, with what it has.
    room.skills_tab();
    room.cx.simulate_input("THERE dep");
    let its = said(&tab, &mut room);
    assert_eq!(
        (its.len(), &its[1]),
        (8, &"deploy|Puts it there".to_owned())
    );
    // The first of what is found is the one that Enter opens, also after another was chosen.
    room.cx.simulate_keystrokes("down");
    let chosen = |room: &mut Room| tab.read_with(room.cx, |it, _| it.skills.chosen);
    assert_ne!(chosen(&mut room), 1);
    room.cx.simulate_input("l");
    assert_eq!(chosen(&mut room), 1);
    room.cx.simulate_input("x");
    assert!(said(&tab, &mut room).is_empty());
    // Nobody was asked about the folder.
    let asked = |it: &Workspace, _: &App| it.ssh_question_shown().is_some();
    assert!(!room.workspace.read_with(room.cx, asked));
}

#[gpui::test]
fn it_is_said_what_is_not_known_of_which_counts(cx: &mut TestAppContext) {
    let text = skill("same", "x");
    let files = [
        (&*format!("{MINE}/a/SKILL.md"), &*text),
        (&format!("{MINE}/c/SKILL.md"), &skill("other", "x")),
        (&format!("{SITE}/b/SKILL.md"), &text),
    ];
    let mut room = Room::new("skills-known", with_skills(None), &files, cx);
    let tab = room.skills_tab();
    let its = said(&tab, &mut room);
    let not_known = "which goes first is not known";
    assert_eq!(its[1], format!("same|x|also in {SITE}: {not_known}"));
    room.declare(with_skills(Some(SkillFirst::Both)));
    let its = said(&tab, &mut room);
    assert_eq!(its[1], format!("same|x|also in {SITE}: the agent has both"));
    // Of two in one place too, and that it looks in more than can be named.
    assert!(!room.is_drawn("agents-skills-others"));
    let mut agent = with_skills(Some(SkillFirst::Project));
    let rules = agent.skills.as_mut().unwrap();
    (rules.is_order_known, rules.others) = (false, Some("every one with a dot".into()));
    let others = "The agent has skills from other folders too, which are not looked in: every one with \
                  a dot";
    assert_eq!(others_in_words(rules).as_deref(), Some(others));
    room.put("site/.all/skills/b/SKILL.md", &text);
    room.declare(agent);
    let its = said(&tab, &mut room);
    let first = format!("same|x|the one in {SITE} goes first");
    let [here, there] =
        [SITE, "site/.all/skills"].map(|it| format!("same|x|also in {it}: {not_known}"));
    assert!(
        [first, here, there].iter().all(|it| its.contains(it)),
        "{its:?}"
    );
    assert!(room.is_drawn("agents-skills-others"));
    fs::remove_dir_all(room.folder.0.join("site/.all")).unwrap();
    // One that cannot be read may have the name, which is said once with why.
    room.declare(with_skills(Some(SkillFirst::Project)));
    room.put(&format!("{SITE}/b/SKILL.md"), "---\nname: [\n---\n");
    next_look(room.cx);
    let its = said(&tab, &mut room);
    assert_eq!(its[1], "same|x|may not be used");
    assert_eq!(its[2], "other|x|may not be used");
    assert!(its[5].starts_with("wrong b/SKILL.md|line "), "{its:?}");
    tab.read_with(room.cx, |it, _| assert_eq!(it.skills.doubts.len(), 1));
}

#[gpui::test]
fn what_is_no_file_is_said_and_not_opened(cx: &mut TestAppContext) {
    let files = [("out/x/SKILL.md", &*skill("out", "Not theirs"))];
    let mut room = Room::new("skills-wrong", with_skills(None), &files, cx);
    let site = room.folder.0.join(SITE);
    fs::create_dir_all(&site).unwrap();
    symlink(room.folder.0.join("out/x"), site.join("x")).unwrap();
    let tab = room.skills_tab();
    let its = said(&tab, &mut room);
    let none = "None. Looked in home/.one/skills, home/.all/skills.";
    let wrong = "wrong x|is not read: a link leads out of the project";
    let heading = format!("Of the project site, in {SITE}");
    let unread = "- What it has is not shown. The agent may read it all the same.";
    let all = [
        "Yours",
        none,
        &heading,
        wrong,
        unread,
        "None in .all/skills.",
    ];
    assert_eq!(its, all);
    room.enter();
    assert_eq!(room.file(), None);
    room.click("agents-skill-x");
    assert_eq!(room.file(), None);
}

#[gpui::test]
fn what_is_not_listed_of_one_is_said(cx: &mut TestAppContext) {
    let keys: String = (0..60).map(|it| format!("k{it}: {it}\n")).collect();
    let text = format!("---\nname: big\nlong: {}\n{keys}---\n", "x".repeat(420));
    let mut files = vec![(format!("{SITE}/big/SKILL.md"), &*text)];
    files.extend((0..7).map(|it| (format!("{SITE}/big/{it}"), "x")));
    let files: Vec<_> = files.iter().map(|(path, text)| (&**path, *text)).collect();
    let mut room = Room::new("skills-big", with_skills(None), &files, cx);
    let tab = room.skills_tab();
    let long = |it: &AgentsTab| match &it.skills.rows[4] {
        SkillRow::Key((_, _, left), _) => left.clone(),
        other => panic!("{other:?}"),
    };
    let left = tab.read_with(room.cx, |it, _| long(it));
    assert_eq!(left.as_deref(), Some("and 120 more characters"));
    let its = tab.read_with(room.cx, |it, _| {
        let more = it.skills.rows.iter().filter_map(|row| match row {
            SkillRow::More(it) => Some(it.clone()),
            _ => None,
        });
        more.collect::<Vec<_>>()
    });
    let whole = tab.read_with(room.cx, |it, _| it.skills.rows[4].whole());
    let long = format!("long: {} (and 120 more characters)", "x".repeat(300));
    assert_eq!(whole, long);
    assert_eq!(
        its,
        [
            "And 11 more.",
            "Also in its folder: 0, 1, 2, 3, 4 and 2 more"
        ]
    );
    // What lets it use tools is over all that only seems to be so, in any writing.
    let many: String = (0..60).map(|it| format!("k{it}: dontAsk\n")).collect();
    let text = format!("---\nname: big\n{many}Allowed_Tools: Bash\n---\n");
    room.put(&format!("{SITE}/big/SKILL.md"), &text);
    // The keys of what cannot be read are not known, and that is said.
    let twice = "---\nname: twice\nmodel: a\nmodel: b\n---\n";
    room.put(&format!("{SITE}/twice/SKILL.md"), twice);
    next_look(room.cx);
    let its = tab.read_with(room.cx, |it, _| {
        let all = it.skills.rows.iter().map(SkillRow::whole);
        all.collect::<Vec<_>>()
    });
    assert_eq!(its[4], "Allowed_Tools: Bash");
    let wrong = its.iter().position(|it| it.starts_with("twice/")).unwrap();
    assert!(its[wrong].contains("there twice"));
    assert!(its[wrong + 1].starts_with("What it has is not shown."));
}

#[gpui::test]
fn a_folder_that_is_another_one_is_not_listed_again(cx: &mut TestAppContext) {
    let mut by_path = with_skills(Some(SkillFirst::User));
    by_path.skills.as_mut().unwrap().id = RoleId::Path;
    let files = [(&*format!("{SITE}/plain/SKILL.md"), "Do it.\n")];
    let mut room = Room::new("skills-same", by_path, &files, cx);
    fs::create_dir_all(room.folder.0.join("site/.all")).unwrap();
    symlink("../.one/skills", room.folder.0.join("site/.all/skills")).unwrap();
    let tab = room.skills_tab();
    let its = said(&tab, &mut room);
    let last = [
        "plain|",
        "- No header was found in it.",
        "Of the project site, in site/.all/skills",
        "The same folder as site/.one/skills.",
    ];
    assert_eq!(its[its.len() - 4..], last);
}

#[gpui::test]
fn they_are_there_only_with_their_agent_and_the_chosen_one_stays(cx: &mut TestAppContext) {
    let mut only_project = with_skills(None);
    only_project.skills.as_mut().unwrap().user.clear();
    let path = format!("{SITE}/m/SKILL.md");
    let text = skill("m", "x");
    let mut room = Room::new("skills-agent", only_project, &[(&path, &text)], cx);
    let tab = room.skills_tab();
    let named = "The plugin names no folder, so xmide does not look in any.";
    assert_eq!(said(&tab, &mut room)[..2], ["Yours", named]);
    let chosen = |room: &mut Room| {
        tab.read_with(room.cx, |it, _| match &it.skills.rows[it.skills.chosen] {
            SkillRow::Skill { name, .. } => name.clone(),
            other => panic!("{other:?}"),
        })
    };
    assert_eq!(chosen(&mut room), "m");
    room.put(&format!("{SITE}/a/SKILL.md"), &skill("a", "x"));
    next_look(room.cx);
    assert_eq!(chosen(&mut room), "m");
    // Nothing is looked for while another tab is in front.
    room.enter();
    fs::remove_file(room.folder.0.join(&path)).unwrap();
    next_look(room.cx);
    assert_eq!(chosen(&mut room), "m");
    room.skills_tab();
    assert_eq!(chosen(&mut room), "a");
    // Those of a folder that comes to the project have it over them.
    for place in ["lib/.one/skills/z", "lib/.all/skills/z"] {
        room.put(&format!("{place}/SKILL.md"), &skill("z", "x"));
    }
    let lib = room.folder.0.join("lib");
    room.workspace
        .update_in(room.cx, |it, window, cx| it.add_folder(lib, window, cx))
        .unwrap();
    next_look(room.cx);
    let its = said(&tab, &mut room);
    let last = [
        "Of the project lib, in lib/.one/skills",
        "z|x",
        "Of the project lib, in lib/.all/skills",
        "z|x|the one in lib/.one/skills goes first",
    ];
    assert_eq!(its[its.len() - 4..], last);
    // The plugin names none any more.
    room.declare(declared());
    assert!(said(&tab, &mut room).is_empty());
    tab.read_with(room.cx, |it, _| assert!(it.skills.held.is_none()));
}
