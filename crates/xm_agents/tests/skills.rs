//! Listing the skills of agents, in folders that the tests make: never those of the user, whose home
//! is only what is given to the look.
#![cfg(unix)]

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use xm_agents::{
    FolderState, RoleDoubt, RoleId, RoleUse, RoleValue, SkillFirst, SkillList, SkillRules,
    SkillUse, UserVariables,
};

/// A folder with a home and a project in it.
struct Disk(PathBuf);

impl Disk {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("xm-skills-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        for it in ["home", "site/.one/skills"] {
            fs::create_dir_all(folder.join(it)).unwrap();
        }
        Self(folder)
    }

    fn at(&self, path: &str) -> PathBuf {
        self.0.join(path)
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.at(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// The skill in the folder `path`, with what is in its header.
    fn skill(&self, path: &str, header: &str) {
        let text = format!("---\n{header}\n---\nDo it.\n");
        self.write(&format!("{path}/SKILL.md"), &text);
    }

    fn look(&self, rules: &SkillRules) -> SkillList {
        let home = self.at("home");
        SkillList::look(
            rules,
            Some(&home),
            &Ok(HashMap::new()),
            &[self.at("site")],
            None,
        )
    }

    fn name(&self, path: &Path) -> String {
        let name = path.strip_prefix(&self.0).unwrap().display().to_string();
        name.trim_end_matches("/SKILL.md").to_owned()
    }

    /// All that is listed for the project: each with its id and whether it counts, or what is wrong.
    fn said(&self, list: &SkillList) -> Vec<(String, String)> {
        let all = list.of_root(Some(&self.at("site"))).into_iter();
        let its = all.map(|(_, skill, its)| {
            let said = match (&skill.id, &skill.problem) {
                (Some(id), None) => id.clone(),
                (_, problem) => format!("! {}", problem.as_ref().unwrap()),
            };
            let its = match its {
                None | Some(SkillUse::Ordered(RoleUse::Used)) => String::new(),
                Some(SkillUse::Ordered(RoleUse::Hidden(by))) => format!(", not {}", self.name(&by)),
                Some(SkillUse::Ordered(RoleUse::Unclear(doubt))) => match doubt {
                    RoleDoubt::Same(it) => format!(", same {}", self.name(&it)),
                    RoleDoubt::Wrong(it) => format!(", wrong {}", self.name(&it)),
                    RoleDoubt::NotWhole(it) => format!(", not whole {}", self.name(&it)),
                },
                Some(SkillUse::Both(it)) => format!(", both {}", self.name(&it)),
                Some(SkillUse::NotKnown(it)) => format!(", or {}", self.name(&it)),
            };
            (self.name(&skill.path), said + &its)
        });
        its.collect()
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn pairs(all: &[(&str, &str)]) -> Vec<(String, String)> {
    let own = |(one, other): &(&str, &str)| (one.to_string(), other.to_string());
    all.iter().map(own).collect()
}

fn rules(first: Option<SkillFirst>) -> SkillRules {
    let own = |all: [&str; 2]| all.map(str::to_owned).to_vec();
    SkillRules {
        user: own([".one/skills", ".all/skills"]),
        user_variables: UserVariables::beside(".one/skills", "HOME_OF_ONE"),
        project: own([".one/skills", ".all/skills"]),
        id: RoleId::Name,
        first,
        is_order_known: true,
        others: None,
        command: None,
    }
}

#[test]
fn which_counts_goes_by_the_order_that_the_plugin_says() {
    let disk = Disk::new("order");
    for path in [
        "home/.one/skills/a",
        "home/.all/skills/a",
        "site/.one/skills/b",
        "site/.all/skills/a",
        "site/.all/skills/c",
    ] {
        // Known by the name, whatever the folder is called.
        let name = if path.ends_with('c') { "other" } else { "same" };
        disk.skill(path, &format!("name: {name}\ndescription: For it"));
    }
    let [one, all] = ["home/.one/skills/a", "home/.all/skills/a"];
    let [first, second, other] = [
        "site/.one/skills/b",
        "site/.all/skills/a",
        "site/.all/skills/c",
    ];
    let said = |first| disk.said(&disk.look(&rules(first)));
    assert_eq!(
        said(Some(SkillFirst::Project)),
        pairs(&[
            (first, "same"),
            (second, "same, not site/.one/skills/b"),
            (other, "other"),
            (one, "same, not site/.one/skills/b"),
            (all, "same, not site/.one/skills/b"),
        ])
    );
    let of_user = said(Some(SkillFirst::User));
    assert_eq!(of_user[0], (one.into(), "same".into()));
    let not_first = "same, not home/.one/skills/a".to_owned();
    assert!(of_user[1..4].iter().all(|it| it.1 == not_first));
    // All of them, and none is said to go first.
    let both = said(Some(SkillFirst::Both));
    assert_eq!(both[0].1, "same, both site/.all/skills/a");
    assert_eq!(both[2].1, "other");
    assert!(both.iter().filter(|it| it.1.contains(", both ")).count() == 4);
    let not_known = said(None);
    assert_eq!(not_known[0].1, "same, or home/.one/skills/a");
    assert_eq!(not_known[2].1, "other");
    assert_eq!(not_known[4].1, "same, or site/.one/skills/b");
    // Nor of one of the project that may be the same as a wrong one of the user.
    disk.skill(all, "name: [");
    assert_eq!(said(None)[2].1, "other, wrong home/.all/skills/a");
    assert_eq!(said(Some(SkillFirst::Project))[2].1, "other");
    disk.skill(all, "name: same");

    // By the folder, for an agent that goes by that.
    let by_path = SkillRules {
        id: RoleId::Path,
        ..rules(Some(SkillFirst::Project))
    };
    let ids = disk.said(&disk.look(&by_path));
    let ids: Vec<_> = ids.iter().map(|it| &it.1[..1]).collect();
    assert_eq!(ids, ["b", "a", "c", "a", "a"]);
}

#[test]
fn of_two_in_one_place_it_can_be_that_the_order_is_not_known() {
    let disk = Disk::new("no-order");
    let skill = |path: &str, name: &str| disk.skill(path, &format!("name: {name}"));
    let [one, all] = ["site/.one/skills/a", "site/.all/skills/a"];
    let [mine, other] = ["home/.one/skills/a", "home/.all/skills/a"];
    for path in [one, all, mine] {
        skill(path, "same");
    }
    let said = |first| {
        let rules = SkillRules {
            is_order_known: false,
            ..rules(first)
        };
        let its = disk.said(&disk.look(&rules));
        let of = |path| its.iter().find(|it| it.0 == path).map(|it| it.1.clone());
        [one, all, mine, other].map(|it| of(it).unwrap_or_default())
    };
    // Both of the project are named, and that of the user goes after them all the same.
    let project = [
        "same, or site/.all/skills/a",
        "same, or site/.one/skills/a",
        "same, not site/.one/skills/a",
        "",
    ];
    assert_eq!(said(Some(SkillFirst::Project)), project);
    let not_mine = "same, not home/.one/skills/a";
    let user = [not_mine, not_mine, "same", ""];
    assert_eq!(said(Some(SkillFirst::User)), user);
    let [first, second, third, _] = said(None);
    assert_eq!(first, "same, or site/.all/skills/a");
    assert_eq!(second, "same, or site/.one/skills/a");
    assert_eq!(third, "same, or site/.one/skills/a");
    // The agent has all: no order is needed for that.
    assert_eq!(
        said(Some(SkillFirst::Both))[0],
        "same, both site/.all/skills/a"
    );
    skill(other, "same");
    let of_user = said(Some(SkillFirst::User));
    assert_eq!(of_user[2], "same, or home/.all/skills/a");
    assert_eq!(of_user[3], "same, or home/.one/skills/a");
    assert_eq!(of_user[0], not_mine);

    // One that cannot be read may be the same: also in the folder after, but not in the place that
    // goes after.
    skill(other, "other");
    skill(all, "[");
    skill(mine, "mine");
    assert_eq!(
        said(Some(SkillFirst::Project))[0],
        "same, wrong site/.all/skills/a"
    );
    assert_eq!(said(None)[0], "same, wrong site/.all/skills/a");
    assert_eq!(said(Some(SkillFirst::User))[2], "mine");
    skill(one, "[");
    skill(all, "same");
    assert_eq!(
        said(Some(SkillFirst::Project))[1],
        "same, wrong site/.one/skills/a"
    );
    assert_eq!(said(Some(SkillFirst::Both))[1], "same");
    // Which of two of the user's it is matters less than that it may be one of the project.
    disk.write("site/.all/skills/a/SKILL.md", "---\nname: else\n---\n");
    for path in [mine, other] {
        skill(path, "same");
    }
    for first in [None, Some(SkillFirst::Project)] {
        assert_eq!(said(first)[2], "same, wrong site/.one/skills/a");
    }
}

#[test]
fn only_a_file_of_a_skill_is_read_and_what_is_beside_it_is_known_by_name() {
    let disk = Disk::new("beside");
    let skill = "site/.one/skills/deploy";
    disk.skill(skill, "name: deploy\nallowed-tools: Bash(*)\nhooks: {a: b}");
    for name in ["a.sh", "b.md", "c", "d", "e", "f"] {
        disk.write(&format!("{skill}/{name}"), "x");
    }
    // Nothing further in, nor what is no skill.
    disk.skill("site/.one/skills/group/inner", "name: inner");
    disk.write("site/.one/skills/README.md", "---\nname: no\n---\n");
    disk.write("site/.one/skills/half/skill.txt", "x");
    disk.skill("site/.one/other/x", "name: x");
    disk.skill("home/.all/skills/alone", "name: alone");
    let list = disk.look(&rules(None));
    assert_eq!(
        disk.said(&list),
        pairs(&[(skill, "deploy"), ("home/.all/skills/alone", "alone")])
    );
    let states: Vec<_> = list.folders().iter().map(|it| it.state.clone()).collect();
    let (looked, none) = (FolderState::Looked, FolderState::NotThere);
    assert_eq!(states, [none.clone(), looked.clone(), looked, none]);

    let its = &list.folders()[2].roles[0];
    let beside = list.beside(its).unwrap();
    assert_eq!(beside.names, ["a.sh", "b.md", "c", "d", "e"]);
    assert_eq!(beside.count, 6);
    let file = its.file.as_ref().unwrap();
    let tools = RoleValue::Text("Bash(*)".into());
    assert_eq!(file.value("allowed-tools"), Some(&tools));
    let alone = list.beside(&list.folders()[1].roles[0]).unwrap();
    assert_eq!((alone.names.len(), alone.count), (0, 0));

    // One that is not as it was is found, also if only something else came to it.
    let again = |before: &SkillList| {
        let (home, site) = (disk.at("home"), disk.at("site"));
        SkillList::look(
            &rules(None),
            Some(&home),
            &Ok(HashMap::new()),
            &[site],
            Some(before),
        )
    };
    assert_eq!(again(&list), list);
    disk.write("home/.all/skills/alone/run.sh", "x");
    let now = again(&list);
    assert_ne!(now, list);
    let alone = now.beside(&now.folders()[1].roles[0]).unwrap();
    assert_eq!(alone.names, ["run.sh"]);
}

#[test]
fn nothing_out_of_the_project_is_read() {
    let disk = Disk::new("links");
    disk.skill("out/x", "name: out");
    disk.skill("site/.all/skills/x", "name: inside");
    disk.skill("home/.one/skills/mine", "name: mine");
    let link = |to: &str, at: &str| symlink(disk.at(to), disk.at(at)).unwrap();
    link("out/x", "site/.one/skills/folder");
    fs::create_dir(disk.at("site/.one/skills/file")).unwrap();
    link("out/x/SKILL.md", "site/.one/skills/file/SKILL.md");
    link("nowhere", "site/.one/skills/broken");
    fs::create_dir(disk.at("site/.one/skills/none")).unwrap();
    link("nowhere", "site/.one/skills/none/SKILL.md");
    // Into the project is right, and so is all of the user's own.
    link("site/.all/skills/x", "site/.one/skills/kept");
    link("out/x", "home/.one/skills/theirs");
    let list = disk.look(&rules(Some(SkillFirst::Project)));
    let out = "! is not read: a link leads out of the project";
    let nowhere = "! is not there: a link leads nowhere, or it went";
    let said = disk.said(&list);
    assert_eq!(
        said[..5],
        pairs(&[
            ("site/.one/skills/broken", nowhere),
            ("site/.one/skills/file", out),
            ("site/.one/skills/folder", out),
            ("site/.one/skills/kept", "inside"),
            ("site/.one/skills/none", nowhere),
        ])
    );
    // What cannot be read may have the name of one that comes after it.
    let doubt = "mine, wrong site/.one/skills/file";
    assert_eq!(said[6], ("home/.one/skills/mine".into(), doubt.into()));
    assert!(said[7].1.starts_with("out"), "{said:?}");
    // There is nothing to open where nothing was found.
    let its = &list.folders()[2].roles;
    let there: Vec<_> = its.iter().map(|it| list.beside(it).is_some()).collect();
    assert_eq!(there, [false, false, false, true, false]);

    // A whole folder that leads out.
    fs::remove_dir_all(disk.at("site/.all/skills")).unwrap();
    link("out", "site/.all/skills");
    let list = disk.look(&rules(None));
    let state = &list.folders()[3].state;
    assert!(matches!(state, FolderState::Wrong(why) if why.contains("leads out")));
}

#[test]
fn what_is_wrong_is_told_and_there_is_a_limit() {
    let disk = Disk::new("wrong");
    let skills = "site/.one/skills";
    disk.skill(&format!("{skills}/a"), "name: [a");
    disk.skill(&format!("{skills}/b"), "description: No name");
    disk.write(
        &format!("{skills}/c/SKILL.md"),
        &"x".repeat(1024 * 1024 + 1),
    );
    fs::create_dir_all(disk.at(&format!("{skills}/d/SKILL.md"))).unwrap();
    disk.skill(&format!("{skills}/e"), "name: e");
    let closed = disk.at(&format!("{skills}/e"));
    // What else is in it cannot be seen.
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o300)).unwrap();
    let list = disk.look(&rules(None));
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
    let said = disk.said(&list);
    for (at, why) in [
        (0, "! line "),
        (1, "! has no name"),
        (2, "! is longer than 1 MB"),
        (3, "! is not a file"),
        (4, "! cannot be read"),
    ] {
        assert!(said[at].1.starts_with(why), "{:?}", said[at]);
    }
    // It is opened to be put right, if there is a file.
    let its = list.folders()[2].roles.iter();
    let can_open: Vec<_> = its.map(|it| list.beside(it).is_some()).collect();
    assert_eq!(can_open, [true, true, true, false, false]);

    // Each thing beside a skill counts for how much is looked at.
    for nth in 0..5001 {
        disk.write(&format!("{skills}/b/{nth}"), "");
    }
    let list = disk.look(&rules(None));
    let state = &list.folders()[2].state;
    assert!(matches!(state, FolderState::InPart(why) if why.contains("more than 5000")));
}

#[test]
fn a_variable_moves_the_folders_beside_the_first() {
    let disk = Disk::new("moved");
    disk.skill("moved/skills/x", "name: moved");
    disk.skill("home/.all/skills/y", "name: stays");
    let look = |variable: Result<OsString, String>| {
        let variable = variable.map(|it| HashMap::from([("HOME_OF_ONE".into(), it)]));
        let home = disk.at("home");
        let list = SkillList::look(&rules(None), Some(&home), &variable, &[], None);
        let folders = list.folders().iter();
        let its = folders.map(|it| (it.path.clone(), it.roles.len(), it.state.clone()));
        its.collect::<Vec<_>>()
    };
    let moved = look(Ok(disk.at("moved").into()));
    assert_eq!((&moved[0].0, moved[0].1), (&disk.at("moved/skills"), 1));
    assert_eq!((&moved[1].0, moved[1].1), (&disk.at("home/.all/skills"), 1));
    // Or to the other, which is listed once.
    let same = look(Ok(disk.at("home/.all").into()));
    assert_eq!(same.len(), 1);
    // Not guessed, and the other is known all the same.
    let unknown = look(Err("it is not known".into()));
    let wrong = FolderState::Wrong("it is not known".into());
    assert_eq!((unknown[0].1, &unknown[0].2), (0, &wrong));
    assert_eq!(unknown[1].1, 1);
}
