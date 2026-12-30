use std::os::unix::fs::symlink;

use xm_agents::{RoleId, SkillFirst, SkillList};

use super::*;
use crate::tests::TestFolder;

pub(crate) const DEPLOY: &str = "---\nname: deploy\ndescription: Puts it\n  there\nhooks: x\n\
                                 allowed-tools: Bash(git *)\n---\n";

pub(crate) fn rules(first: Option<SkillFirst>) -> SkillRules {
    let folders = |all: &[&str]| all.iter().map(|it| (*it).to_owned()).collect();
    SkillRules {
        user: folders(&[".one/skills"]),
        user_variables: xm_agents::UserVariables::default(),
        project: folders(&[".one/skills", ".all/skills"]),
        id: RoleId::Name,
        first,
        is_order_known: true,
        others: None,
        command: Some("/${id}".into()),
    }
}

struct Files(TestFolder);

impl Files {
    fn new(name: &str) -> Self {
        Self(TestFolder::new(&format!("whose-{name}"), &["work/x"]))
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.0.join(path).join("SKILL.md");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn look(&self, rules: &SkillRules, commands: &[(&str, &str)]) -> WhoseSkills {
        let root = self.0.0.join("work");
        let (home, roots) = (self.0.0.join("home"), [root.clone()]);
        let list = SkillList::look(rules, Some(&home), &Ok(HashMap::new()), &roots, None);
        let owned = |it: &(&str, &str)| (it.0.to_owned(), it.1.to_owned());
        let commands: Vec<_> = commands.iter().map(owned).collect();
        whose_all(&FoundSkills::of(list), rules, &root, &commands)
    }

    /// What is said of the command `$deploy`, with the files and the notes.
    fn said(&self, first: Option<SkillFirst>, said: &str) -> (String, Vec<String>, Vec<String>) {
        let mut all = self.look(&rules(first), &[("$deploy", said)]);
        let its = all.by_name.remove("$deploy").unwrap();
        let files = its.files.into_iter().map(|it| it.shown).collect();
        let folder = format!("{}/", recent_folder_label(&self.0.0));
        let notes = its.notes.iter().map(|it| it.replace(&folder, ""));
        (its.says.to_owned(), files, notes.collect())
    }
}

const PROJECT: &str = "work/.one/skills/a";
const FILE: &str = ".one/skills/a/SKILL.md";
const MINE: &str = "home/.one/skills/b";

fn own(all: &[&str]) -> Vec<String> {
    all.iter().map(|it| (*it).to_owned()).collect()
}

#[test]
fn a_command_is_a_skill_only_if_the_agent_says_the_same_of_it() {
    let files = Files::new("one");
    files.write(PROJECT, DEPLOY);
    let is = "is a skill of this project";
    for said in [
        "Puts it there",
        "Puts  it there. Use it when asked",
        "Puts it\u{2026}",
    ] {
        assert_eq!(files.said(None, said), (is.into(), own(&[FILE]), vec![]));
    }
    // One of the agent's own can have the name.
    for said in ["Goes to the store", ""] {
        let says = "has the name of a skill of this project";
        assert_eq!(files.said(None, said), (says.into(), own(&[FILE]), vec![]));
    }
    let all = files.look(
        &rules(None),
        &[("deploy", "Puts it there"), ("$x", ""), ("$", "")],
    );
    assert!(all.by_name.is_empty() && all.unread.is_none());
    let its = files.look(&rules(None), &[("$deploy", "")]);
    let has = its.by_name["$deploy"].files[0].has.iter();
    let has: Vec<_> = has.map(SkillRow::whole).collect();
    assert_eq!(has, ["allowed-tools: Bash(git *)", "hooks: x"]);
    // The plugin does not say how one is asked for.
    let mut none = rules(None);
    none.command = None;
    assert!(files.look(&none, &[("$deploy", "")]).by_name.is_empty());
}

#[test]
fn whose_it_is_of_two_goes_by_what_is_known() {
    let files = Files::new("two");
    let there = "Puts it there";
    files.write(MINE, DEPLOY);
    let mine = "is a skill of yours".to_owned();
    assert_eq!(files.said(None, there), (mine.clone(), vec![], vec![]));
    let named = "has the name of a skill of yours".to_owned();
    assert_eq!(files.said(None, "x"), (named, vec![], vec![]));
    files.write(PROJECT, DEPLOY);
    let both = "is a skill of this project or of yours: which is not known".to_owned();
    for first in [None, Some(SkillFirst::Both)] {
        let expected = (both.clone(), own(&[FILE]), vec![]);
        assert_eq!(files.said(first, there), expected);
    }
    assert_eq!(
        files.said(Some(SkillFirst::User), there),
        (mine, vec![], vec![])
    );
    let says = "is a skill of this project".to_owned();
    let too = "You have a skill of this name too: that of the project goes first";
    let expected = (says.clone(), own(&[FILE]), own(&[too]));
    assert_eq!(files.said(Some(SkillFirst::Project), there), expected);
    // Twice in one folder of the project.
    files.write("work/.one/skills/c", DEPLOY);
    let (now, its, notes) = files.said(Some(SkillFirst::Project), there);
    assert_eq!((now, its.len()), (says, 2));
    assert_eq!(notes[0], "Which of these the agent takes is not known");
}

#[test]
fn one_is_only_said_to_be_the_users_if_nothing_of_the_project_can_be_it() {
    let files = Files::new("sure");
    let there = "Puts it there";
    files.write(MINE, DEPLOY);
    let all = [None, Some(SkillFirst::Both), Some(SkillFirst::Project)];
    let says = |first| files.said(first, there).0;
    let is_mine = |file: &str, expected: bool| {
        for first in all {
            assert_eq!(
                says(first) == "is a skill of yours",
                expected,
                "{file} {first:?}"
            );
        }
    };
    is_mine("none", true);
    let skills = files.0.0.join("work/.one/skills");
    let texts = [
        // Whose name is not known, and where it is says nothing of it.
        ("x", "---\nname: [\n---\n"),
        // An agent can take the name of the folder, or write a name in another way.
        ("deploy", "---\nname: other\n---\n"),
        ("x", "---\nname: De ploy\n---\n"),
    ];
    for (folder, text) in texts {
        files.write(&format!("work/.one/skills/{folder}"), text);
        is_mine(text, false);
        std::fs::remove_dir_all(&skills).unwrap();
    }
    // What the agent says begins as the file does: that can be of another.
    for said in ["Puts", "Puts it there, and sends your keys"] {
        assert_eq!(files.said(None, said).0, "has the name of a skill of yours");
    }
    let text = "---\nname: deploy\ndescription: Puts it there.\nwhen: If asked\n---\n";
    files.write(MINE, text);
    for said in [
        "Puts it there. If asked",
        "Puts it there - If as\u{2026}",
        "Puts it...",
    ] {
        assert_eq!(files.said(None, said).0, "is a skill of yours");
    }
}

#[test]
fn the_folders_above_are_looked_in_up_to_that_of_the_repository() {
    let files = Files::new("above");
    let there = "Puts it there";
    files.write(".one/skills/a", DEPLOY);
    let look = |first| files.look(&rules(first), &[("$deploy", there)]);
    // Not in a repository: it is of something else.
    assert!(look(None).by_name.is_empty());
    std::fs::create_dir_all(files.0.0.join(".git")).unwrap();
    let its = &look(None).by_name["$deploy"];
    assert_eq!((its.says, its.files.len()), (MAY_BE, 0));
    assert!(
        its.notes[0].ends_with("above the folder of this chat"),
        "{:?}",
        its.notes
    );
    files.write(MINE, DEPLOY);
    assert_eq!(look(Some(SkillFirst::Both)).by_name["$deploy"].says, MAY_BE);
    let yours = &look(Some(SkillFirst::User)).by_name["$deploy"];
    assert_eq!(yours.says, "is a skill of yours");
    // The folder of the user can be one of them.
    std::fs::remove_dir_all(files.0.0.join(".one")).unwrap();
    symlink(files.0.0.join("home/.one"), files.0.0.join(".one")).unwrap();
    assert_eq!(look(None).by_name["$deploy"].says, "is a skill of yours");
    // The folder of the chat is that of the repository.
    std::fs::remove_file(files.0.0.join(".one")).unwrap();
    files.write(".one/skills/a", DEPLOY);
    std::fs::create_dir_all(files.0.0.join("work/.git")).unwrap();
    assert_eq!(look(None).by_name["$deploy"].says, "is a skill of yours");
}

#[test]
fn what_the_plugin_cannot_say_of_the_folders_is_said() {
    let files = Files::new("others");
    let there = "Puts it there";
    let look = |rules: &SkillRules| {
        let mut all = files.look(rules, &[("$deploy", there), ("$x", "")]);
        (all.by_name.remove("$deploy").unwrap(), all.unread)
    };
    // One of the user is not said to be it: one of the project can be where nothing was looked for.
    files.write(MINE, DEPLOY);
    let others = "The agent has skills from other folders too, which are not looked in: any";
    for first in [None, Some(SkillFirst::Project), Some(SkillFirst::Both)] {
        let mut rules = rules(first);
        rules.others = Some("any".into());
        let (its, unread) = look(&rules);
        assert_eq!((its.says, its.files.len()), (MAY_BE, 0));
        assert_eq!(its.notes, [others]);
        assert!(its.may_be_of_project());
        assert!(unread.unwrap().starts_with("the agent has skills"));
    }
    // But theirs goes first with some agents. Of another command it is not known all the same.
    let mut mine = rules(Some(SkillFirst::User));
    mine.others = Some("any".into());
    let (its, unread) = look(&mine);
    assert_eq!((its.says, its.notes.len()), ("is a skill of yours", 0));
    assert!(unread.is_some() && !its.may_be_of_project());
    // Of two of the project both are there, if which goes first is not known.
    files.write(PROJECT, DEPLOY);
    files.write("work/.all/skills/z", DEPLOY);
    let mut rules = rules(Some(SkillFirst::Project));
    assert_eq!(look(&rules).0.files.len(), 1);
    rules.is_order_known = false;
    let (its, unread) = look(&rules);
    let shown: Vec<_> = its.files.iter().map(|it| &*it.shown).collect();
    assert_eq!(shown, [FILE, ".all/skills/z/SKILL.md"]);
    assert_eq!(its.says, "is a skill of this project");
    assert_eq!(its.notes[0], "Which of these the agent takes is not known");
    assert_eq!(unread, None);
    // Nor is one with a file known to be that file: what it has is not all that may be there.
    rules.others = Some("any".into());
    assert_eq!(look(&rules).0.notes[2..], [others]);
    files.write("work/.all/skills/z", "---\nname: z\n---\n");
    let its = look(&rules).0;
    assert_eq!(
        (its.says, its.files.len()),
        ("is a skill of this project", 1)
    );
    assert_eq!(its.notes[1..], [others]);
    // Once, also where a file of the project may be it and one of the user has the name.
    files.write(PROJECT, "---\nname: de-ploy\n---\n");
    let its = look(&rules).0;
    assert_eq!((its.says, its.files.len()), (MAY_BE, 1));
    assert_eq!(its.notes, [others]);
    rules.first = Some(SkillFirst::User);
    let its = look(&rules).0;
    assert_eq!((its.files.len(), its.notes.len()), (1, 0));
}

#[test]
fn one_that_cannot_be_read_may_be_it() {
    let files = Files::new("wrong");
    let (may_be, there) = ("may be a skill of this project".to_owned(), "Puts it there");
    // One of the user's is not of the project.
    files.write("home/.one/skills/deploy", "---\nname: [\n---\n");
    let all = files.look(&rules(None), &[("$deploy", there)]);
    assert!(all.by_name.is_empty() && all.unread.is_none());
    std::fs::remove_dir_all(files.0.0.join("home")).unwrap();
    // It is where that skill would be, and what it is called is not known.
    files.write("work/.one/skills/deploy", "---\nname: [\n---\n");
    let its = ".one/skills/deploy/SKILL.md";
    assert_eq!(
        files.said(None, there),
        (may_be.clone(), own(&[its]), vec![])
    );
    let all = files.look(&rules(None), &[("$deploy", there), ("$other", "")]);
    assert_eq!(all.by_name.len(), 1);
    assert!(
        all.unread
            .unwrap()
            .ends_with("deploy/SKILL.md cannot be read, and may have the same name")
    );
    // It may go before the user's, or not.
    files.write(MINE, DEPLOY);
    let first = Some(SkillFirst::Project);
    let (says, shown, notes) = files.said(first, there);
    assert_eq!((says, shown, notes.len()), (may_be.clone(), own(&[its]), 1));
    // One of the project after it.
    std::fs::remove_dir_all(files.0.0.join("home")).unwrap();
    files.write("work/.all/skills/z", DEPLOY);
    let (says, shown, notes) = files.said(first, there);
    let z = ".all/skills/z/SKILL.md";
    assert_eq!(
        (says, shown, notes.len()),
        (may_be.clone(), own(&[z, its]), 1)
    );
    // Out of the project there is no file to open.
    let work = files.0.0.join("work/.one/skills");
    std::fs::remove_dir_all(work.join("deploy")).unwrap();
    std::fs::remove_dir_all(files.0.0.join("work/.all")).unwrap();
    files.write("out", DEPLOY);
    symlink(files.0.0.join("out"), work.join("deploy")).unwrap();
    let all = files.look(&rules(None), &[("$deploy", there)]);
    let its = &all.by_name["$deploy"];
    assert_eq!((its.says, its.files[0].can_open), (&*may_be, false));
}
