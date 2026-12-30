//! Making, changing, renaming and removing the files of roles, in folders that the tests make:
//! never those of the user, whose home is only what is given to the look, and never their Trash.
#![cfg(unix)]

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use xm_agents::{
    Role, RoleFile, RoleFolder, RoleFormat, RoleId, RoleKeys, RoleList, RolePlan, RoleRemoval,
    RoleRules, RoleStart, RoleValue, RoleWriteError, UserVariables,
};

const CLAUDE: &str = include_str!("roles/claude.md");
const CODEX: &str = include_str!("roles/codex.toml");
const COPILOT: &str = include_str!("roles/copilot.agent.md");

/// A folder with a home and a project in it.
struct Disk(PathBuf);

impl Disk {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("xm-write-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        for it in ["home", "site", "out"] {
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

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.at(path)).unwrap()
    }

    /// The folder of the user and that of the project.
    fn look(&self, rules: &RoleRules) -> [RoleFolder; 2] {
        let user = rules.user_folder(Some(&self.at("home")), &Ok(HashMap::new()));
        let list = RoleList::look(rules, user, &[self.at("site")], None);
        list.folders.try_into().unwrap()
    }

    /// The names in a folder, with what is hidden.
    fn names(&self, path: &str) -> Vec<String> {
        let entries = fs::read_dir(self.at(path)).unwrap();
        let names = entries.map(|it| it.unwrap().file_name().into_string().unwrap());
        let mut names: Vec<_> = names.collect();
        names.sort();
        names
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn rules(id: RoleId, ending: &str) -> RoleRules {
    let is_toml = ending == ".toml";
    RoleRules {
        format: match is_toml {
            true => RoleFormat::Toml,
            false => RoleFormat::Markdown,
        },
        user: Some(".one/agents".into()),
        user_variables: UserVariables::default(),
        project: vec![".one/agents".into()],
        has_subfolders: true,
        id,
        name_key: Some("name".into()),
        instructions_key: is_toml.then(|| "developer_instructions".into()),
        keys: RoleKeys::default(),
        new: vec![("mode".into(), "subagent".into())],
        path_separator: "/".into(),
        endings: vec![ending.into(), ".md".into()],
        is_user_first: false,
        session_option: None,
    }
}

fn text(text: &str) -> RoleValue {
    RoleValue::Text(text.into())
}

fn role<'a>(folder: &'a RoleFolder, name: &str) -> &'a Role {
    let mut all = folder.roles.iter();
    let found = all.find(|it| it.path.ends_with(name));
    found.unwrap_or_else(|| panic!("{folder:?}"))
}

/// The role with another model.
fn with_model(rules: &RoleRules, role: &Role, model: &str) -> RoleFile {
    let file = role.file.as_ref().unwrap();
    let changes = [("model".into(), Some(text(model)))];
    rules.changed(file, &changes, None).unwrap()
}

fn no_trash(path: &Path) -> std::io::Result<()> {
    panic!("{}", path.display())
}

#[test]
fn a_role_is_made_in_the_format_of_its_tool() {
    let disk = Disk::new("made");
    let fields = [
        ("description".into(), text("Use it: always")),
        (
            "tools".into(),
            RoleValue::List(vec![text("Read"), text("Bash(a, b)")]),
        ),
    ];
    let words = "---\nSay \"it\".\n";
    let header = "description: \"Use it: always\"\ntools: [Read, \"Bash(a, b)\"]\nmode: subagent\n";
    for (rules, file, expected) in [
        (
            rules(RoleId::Name, ".md"),
            "qa.md",
            format!("---\nname: qa\n{header}---\n{words}"),
        ),
        // Its name is that of the file.
        (
            rules(RoleId::Path, ".agent.md"),
            "qa.agent.md",
            format!("---\n{header}---\n{words}"),
        ),
        (
            rules(RoleId::Name, ".toml"),
            "qa.toml",
            "name = \"qa\"\ndescription = \"Use it: always\"\ntools = [\"Read\", \"Bash(a, b)\"]\n\
             mode = \"subagent\"\ndeveloper_instructions = \"\"\"\n---\nSay \"it\".\n\"\"\"\n"
                .into(),
        ),
    ] {
        let new = rules.new_role("qa", &fields, words).unwrap();
        assert_eq!(new.text(), expected);
        for (folder, its) in disk.look(&rules).iter().zip(["home", "site"]) {
            // The folders are made too the first time.
            let path = rules.create(folder, "qa", &new).unwrap();
            assert_eq!(path, disk.at(&format!("{its}/.one/agents/{file}")));
            assert_eq!(fs::read_to_string(path).unwrap(), expected);
        }
        for folder in disk.look(&rules) {
            assert_eq!(role(&folder, file).id.as_deref(), Some("qa"));
        }
    }
    let all = ["qa.agent.md", "qa.md", "qa.toml"];
    assert_eq!(disk.names("site/.one/agents"), all);
    assert_eq!(disk.names("home/.one/agents"), all);
    // What is asked for goes before what every new one is given, and before the name.
    let mode = [("mode".into(), text("all")), ("name".into(), text("other"))];
    let new = rules(RoleId::Name, ".md").new_role("qa", &mode, "");
    assert_eq!(new.unwrap().text(), "---\nname: qa\nmode: all\n---\n");
}

#[test]
fn a_new_role_never_takes_the_place_of_anything() {
    let disk = Disk::new("taken");
    let rules = rules(RoleId::Path, ".md");
    disk.write("site/.one/agents/Reviewer.md", "mine");
    fs::create_dir(disk.at("site/.one/agents/folder.md")).unwrap();
    symlink("nowhere", disk.at("site/.one/agents/link.md")).unwrap();
    let [_, site] = disk.look(&rules);
    let new = rules.new_role("x", &[], "new").unwrap();
    let ignores_capitals = disk.at("SITE").exists();
    for name in ["Reviewer", "folder", "link", "reviewer"] {
        let done = rules.create(&site, name, &new);
        let path = disk.at(&format!("site/.one/agents/{name}.md"));
        match name == "reviewer" && !ignores_capitals {
            true => assert_eq!(done, Ok(path)),
            false => assert_eq!(done, Err(RoleWriteError::Taken(path))),
        }
    }
    assert_eq!(disk.read("site/.one/agents/Reviewer.md"), "mine");
    assert!(!disk.at("site/.one/agents/nowhere").exists());

    // Many at the same time: one is made, and whole.
    let done: Vec<_> = std::thread::scope(|scope| {
        let (rules, site) = (&rules, &site);
        let all: Vec<_> = (0..16)
            .map(|nth| {
                let body = format!("{nth}\n").repeat(5000);
                let new = rules.new_role("x", &[], &body).unwrap();
                scope.spawn(move || (rules.create(site, "race", &new).is_ok(), new))
            })
            .collect();
        all.into_iter().map(|it| it.join().unwrap()).collect()
    });
    let made: Vec<_> = done.iter().filter(|it| it.0).collect();
    assert_eq!(made.len(), 1);
    assert_eq!(disk.read("site/.one/agents/race.md"), made[0].1.text());
    let left = disk.names("site/.one/agents");
    assert!(left.iter().all(|it| !it.starts_with(".xmide")), "{left:?}");
}

#[test]
fn a_name_cannot_lead_out_of_the_folder_or_be_one_of_the_system() {
    let disk = Disk::new("names");
    let long = "é".repeat(101);
    let odd = [
        "",
        " ",
        "a ",
        " a",
        ".",
        "..",
        "../a",
        "a/b",
        "/a",
        "a\\b",
        "..\\a",
        ".a",
        "a.",
        "a\0b",
        "a\nb",
        "a\u{202e}b",
        "\u{200b}",
        "a:b",
        "C:",
        "a*",
        "a?",
        "nul",
        "CON",
        "com1",
        "LPT¹.x",
        "aux .md",
        &long,
    ];
    for id in [RoleId::Name, RoleId::Path] {
        let rules = rules(id, ".md");
        disk.write("site/.one/agents/a.md", "---\nname: a\n---\n");
        let [_, site] = disk.look(&rules);
        let new = rules.new_role("x", &[], "").unwrap();
        for name in odd {
            let is_name = |it: RoleWriteError| matches!(it, RoleWriteError::Name(_));
            assert!(
                is_name(rules.new_role(name, &[], "").unwrap_err()),
                "{name:?}"
            );
            assert!(
                is_name(rules.create(&site, name, &new).unwrap_err()),
                "{name:?}"
            );
            if id == RoleId::Path {
                let done = rules.rename(&site, role(&site, "a.md"), name);
                assert!(is_name(done.unwrap_err()), "{name:?}");
            }
        }
        for name in [
            "revisión ñ",
            "a.b",
            "computer",
            "com10",
            "日本語",
            &long[..200],
        ] {
            rules.create(&site, name, &new).unwrap();
        }
        assert_eq!(disk.names("site"), [".one"]);
        assert_eq!(disk.names("site/.one"), ["agents"]);
        fs::remove_dir_all(disk.at("site/.one")).unwrap();
    }
}

#[test]
fn in_a_project_nothing_is_written_through_a_link_that_leads_out() {
    let disk = Disk::new("links");
    let rules = rules(RoleId::Path, ".md");
    let new = rules.new_role("x", &[], "new").unwrap();
    disk.write("out/agents/a.md", "out");
    let refused = |done: Result<PathBuf, RoleWriteError>| {
        assert!(matches!(done, Err(RoleWriteError::Failed(_))), "{done:?}");
        assert_eq!(disk.names("out/agents"), ["a.md"]);
        assert_eq!(disk.read("out/agents/a.md"), "out");
    };
    // Before the look and, as the folder was not there then, after it.
    let [_, before] = disk.look(&rules);
    for to in ["../out", "../missing"] {
        symlink(to, disk.at("site/.one")).unwrap();
        let [_, after] = disk.look(&rules);
        refused(rules.create(&before, "x", &new));
        refused(rules.create(&after, "x", &new));
        fs::remove_file(disk.at("site/.one")).unwrap();
    }
    assert!(!disk.at("missing").exists());

    // A role that was read, in a folder that has become a link with the same file in it.
    disk.write("site/.one/agents/a.md", "out");
    let [_, site] = disk.look(&rules);
    let its = role(&site, "a.md");
    let now = with_model(&rules, its, "fast");
    fs::rename(disk.at("site/.one"), disk.at("site/other")).unwrap();
    symlink("../out", disk.at("site/.one")).unwrap();
    refused(rules.save(&site, its, &now).map(|()| PathBuf::new()));
    refused(rules.rename(&site, its, "b"));
    let gone = its.remove(&site, RoleRemoval::ForGood, no_trash);
    refused(gone.map(|()| PathBuf::new()));

    // One that stays in the project is followed.
    fs::remove_file(disk.at("site/.one")).unwrap();
    symlink("other", disk.at("site/.one")).unwrap();
    rules.save(&site, its, &now).unwrap();
    rules.create(&site, "x", &new).unwrap();
    assert_eq!(disk.names("site/other/agents"), ["a.md", "x.md"]);
    assert_eq!(disk.read("site/other/agents/a.md"), now.text());
}

#[test]
fn a_role_is_changed_where_it_is_with_its_permissions_and_through_its_link() {
    let disk = Disk::new("saved");
    let rules = rules(RoleId::Name, ".md");
    let windows = format!("\u{feff}{}", CLAUDE.trim_end().replace('\n', "\r\n"));
    disk.write("out/dots/a.md", &windows);
    fs::create_dir_all(disk.at("home/.one/agents")).unwrap();
    symlink("../../../out/dots/a.md", disk.at("home/.one/agents/a.md")).unwrap();
    disk.write("site/.one/agents/b.md", CLAUDE);
    let permissions = |path: &str| disk.at(path).metadata().unwrap().permissions().mode() & 0o777;
    for (path, mode) in [("out/dots/a.md", 0o600), ("site/.one/agents/b.md", 0o664)] {
        fs::set_permissions(disk.at(path), fs::Permissions::from_mode(mode)).unwrap();
    }
    let [home, site] = disk.look(&rules);
    for (folder, name, file, before, mode) in [
        (&home, "a.md", "out/dots/a.md", &*windows, 0o600),
        (&site, "b.md", "site/.one/agents/b.md", CLAUDE, 0o664),
    ] {
        let its = role(folder, name);
        rules
            .save(folder, its, &with_model(&rules, its, "fast"))
            .unwrap();
        assert_eq!(
            disk.read(file),
            before.replace("model: inherit", "model: fast")
        );
        assert_eq!(permissions(file), mode);
    }
    let link = disk.at("home/.one/agents/a.md");
    assert!(link.symlink_metadata().unwrap().is_symlink());
    assert_eq!(disk.names("home/.one/agents"), ["a.md"]);
    assert_eq!(disk.names("out/dots"), ["a.md"]);
    assert_eq!(disk.names("site/.one/agents"), ["b.md"]);
}

#[test]
fn a_file_that_is_not_as_it_was_shown_is_left_as_it_is() {
    let disk = Disk::new("changed");
    let rules = rules(RoleId::Path, ".md");
    let path = "site/.one/agents/a.md";
    disk.write(path, "one");
    let [_, site] = disk.look(&rules);
    let its = role(&site, "a.md");
    let now = with_model(&rules, its, "fast");
    let nothing_is_done = || {
        let changed = Err(RoleWriteError::Changed);
        assert_eq!(rules.save(&site, its, &now), changed);
        assert_eq!(rules.rename(&site, its, "b").map(drop), changed);
        for how in [RoleRemoval::ToTrash, RoleRemoval::ForGood] {
            assert_eq!(its.remove(&site, how, no_trash), changed);
        }
        assert_eq!(disk.names("site/.one/agents"), ["a.md"]);
    };
    disk.write(path, "two");
    nothing_is_done();
    assert_eq!(disk.read(path), "two");
    fs::write(disk.at(path), b"\xff").unwrap();
    nothing_is_done();
    // A folder has its name now.
    fs::remove_file(disk.at(path)).unwrap();
    fs::create_dir_all(disk.at(path).join("in")).unwrap();
    nothing_is_done();
    fs::remove_dir_all(disk.at(path)).unwrap();
    assert_eq!(rules.save(&site, its, &now), Err(RoleWriteError::Changed));
    assert!(disk.names("site/.one/agents").is_empty());

    // Two windows with the same file: what one wrote is not written over by the others.
    disk.write(path, "one");
    let [_, site] = disk.look(&rules);
    let (rules, site) = (&rules, &site);
    let done: Vec<_> = std::thread::scope(|scope| {
        let all: Vec<_> = (0..16)
            .map(|nth| {
                let its = role(site, "a.md");
                let now = with_model(rules, its, &format!("model-{nth}"));
                scope.spawn(move || (rules.save(site, its, &now), now))
            })
            .collect();
        all.into_iter().map(|it| it.join().unwrap()).collect()
    });
    let (saved, others): (Vec<_>, Vec<_>) = done.into_iter().partition(|it| it.0.is_ok());
    assert_eq!(saved.len(), 1);
    assert_eq!(disk.read(path), saved[0].1.text());
    let is_told = |it: &(Result<(), RoleWriteError>, _)| it.0 == Err(RoleWriteError::Changed);
    assert!(others.iter().all(is_told), "{others:?}");
    assert_eq!(disk.names("site/.one/agents"), ["a.md"]);
}

#[test]
fn a_file_that_is_wrong_or_not_to_be_written_is_left_as_it_is() {
    let disk = Disk::new("wrong");
    let rules = rules(RoleId::Name, ".md");
    let good = "---\nname: a\n---\n";
    disk.write("site/.one/agents/a.md", good);
    disk.write("site/.one/agents/broken.md", "---\nname: [\n---\n");
    disk.write("site/.one/agents/nameless.md", "---\nmodel: x\n---\n");
    let [_, site] = disk.look(&rules);
    let new = rules.new_role("x", &[], "").unwrap();
    for name in ["broken.md", "nameless.md"] {
        let done = rules.save(&site, role(&site, name), &new);
        assert!(matches!(done, Err(RoleWriteError::ByHand(_))), "{done:?}");
    }
    let its = role(&site, "a.md");
    // The agent knows it by its name.
    for name in [None, Some(text(" "))] {
        let nameless = rules.changed(its.file.as_ref().unwrap(), &[("name".into(), name)], None);
        let done = rules.save(&site, its, &nameless.unwrap());
        assert!(matches!(done, Err(RoleWriteError::Name(_))), "{done:?}");
    }

    let now = with_model(&rules, its, "fast");
    // The user cannot write in it, or in its folder.
    for path in ["site/.one/agents/a.md", "site/.one/agents"] {
        let before = disk.at(path).metadata().unwrap().permissions();
        fs::set_permissions(disk.at(path), fs::Permissions::from_mode(0o555)).unwrap();
        let done = rules.save(&site, its, &now);
        fs::set_permissions(disk.at(path), before).unwrap();
        assert!(matches!(done, Err(RoleWriteError::Failed(_))), "{done:?}");
        assert_eq!(disk.read("site/.one/agents/a.md"), good);
    }
    let all = ["a.md", "broken.md", "nameless.md"];
    assert_eq!(disk.names("site/.one/agents"), all);
    // Nor is one of another folder taken for one of this.
    let [home, _] = disk.look(&rules);
    assert!(rules.save(&home, its, &now).is_err());
}

#[test]
fn a_role_gets_another_name_by_what_its_agent_knows_it_by() {
    let disk = Disk::new("named");
    let at = "site/.one/agents";
    // In its key, and the file keeps its name.
    for (ending, file, key) in [
        (".md", CLAUDE, "name: schema-reviewer"),
        (".toml", CODEX, "name = \"slow-finder\""),
    ] {
        let rules = rules(RoleId::Name, ending);
        let path = format!("{at}/team/one{ending}");
        disk.write(&path, file);
        let [_, site] = disk.look(&rules);
        let its = role(&site, &format!("one{ending}"));
        assert_eq!(rules.rename(&site, its, "other"), Ok(disk.at(&path)));
        let name = key
            .replace("schema-reviewer", "other")
            .replace("slow-finder", "other");
        assert_eq!(disk.read(&path), file.replace(key, &name));
    }

    // Both, if the file was called the same, so that who goes by the file finds it. Not for a name
    // that a file cannot have.
    let by_name = rules(RoleId::Name, ".md");
    let both = |from: &str, to: &str| {
        let [_, site] = disk.look(&by_name);
        let start = RoleStart::Kept(site.clone(), role(&site, from).clone());
        let plan = by_name.plan(start, Some(to), &[], None).unwrap();
        let left = plan.left_name().map(str::to_owned);
        by_name.carry_out(&plan).unwrap();
        (disk.names(&format!("{at}/both")), left)
    };
    disk.write(&format!("{at}/both/a.md"), "---\nname: a\n---\n");
    assert_eq!(both("both/a.md", "b"), (vec!["b.md".into()], None));
    let text = disk.read(&format!("{at}/both/b.md"));
    assert_eq!(text, "---\nname: b\n---\n");
    let left = Some("b.md".to_owned());
    for name in ["c: d", "e"] {
        assert_eq!(both("both/b.md", name), (vec!["b.md".into()], left.clone()));
    }
    // Something else has it: said before it is written, and nothing is done.
    disk.write(&format!("{at}/both/b.md"), "---\nname: b\n---\n");
    disk.write(&format!("{at}/both/a.md"), "---\nname: x\n---\n");
    let [_, site] = disk.look(&by_name);
    let start = RoleStart::Kept(site.clone(), role(&site, "both/b.md").clone());
    let plan = by_name.plan(start.clone(), Some("a"), &[], None).unwrap();
    assert!(plan.is_taken());
    let done = by_name.carry_out(&plan);
    assert!(matches!(done, Err(RoleWriteError::Taken(_))), "{done:?}");
    assert_eq!(disk.read(&format!("{at}/both/b.md")), text);
    // The same file by both names, on a disk that does not mind capitals.
    let plan = by_name.plan(start, Some("B"), &[], None).unwrap();
    assert!(!plan.is_taken());
    by_name.carry_out(&plan).unwrap();
    assert_eq!(disk.names(&format!("{at}/both")), ["B.md", "a.md"]);
    fs::remove_dir_all(disk.at(&format!("{at}/both"))).unwrap();

    // In that of its file, in its folder and with its ending.
    let rules = rules(RoleId::NameOrPath, ".agent.md");
    disk.write(&format!("{at}/team/a.agent.md"), "one");
    disk.write(&format!("{at}/team/b.md"), "two");
    disk.write(&format!("{at}/team/named.md"), COPILOT);
    symlink("../out", disk.at("site/way")).unwrap();
    let rename = |from: &str, to: &str| {
        let [_, site] = disk.look(&rules);
        let done = rules.rename(&site, role(&site, from), to);
        done.map(|it| it.file_name().unwrap().to_str().unwrap().to_owned())
    };
    assert_eq!(rename("team/a.agent.md", "c").as_deref(), Ok("c.agent.md"));
    assert_eq!(rename("team/b.md", "B").as_deref(), Ok("B.md"));
    assert_eq!(rename("team/B.md", "B").as_deref(), Ok("B.md"));
    assert_eq!(
        rename("team/named.md", "New: one").as_deref(),
        Ok("named.md")
    );
    assert!(
        disk.read(&format!("{at}/team/named.md"))
            .contains("name: \"New: one\"\n")
    );
    let taken = rename("team/B.md", "c.agent");
    assert!(matches!(taken, Err(RoleWriteError::Taken(_))), "{taken:?}");
    let names = ["B.md", "c.agent.md", "named.md", "one.md", "one.toml"];
    assert_eq!(disk.names(&format!("{at}/team")), names);
    assert_eq!(disk.read(&format!("{at}/team/c.agent.md")), "one");
    assert_eq!(disk.read(&format!("{at}/team/B.md")), "two");
}

#[test]
fn a_role_is_removed_as_was_said_and_a_link_without_what_it_leads_to() {
    let disk = Disk::new("removed");
    let rules = rules(RoleId::Path, ".md");
    for name in ["a", "b", "c"] {
        disk.write(&format!("home/.one/agents/{name}.md"), name);
    }
    disk.write("out/d.md", "d");
    symlink("../../../out/d.md", disk.at("home/.one/agents/d.md")).unwrap();
    let [home, _] = disk.look(&rules);
    let its = |name| role(&home, name);
    let removal = |name, has_trash| its(name).removal(&home, has_trash);
    assert_eq!(removal("a.md", true), Ok(RoleRemoval::ToTrash));
    assert_eq!(removal("a.md", false), Ok(RoleRemoval::ForGood));
    assert_eq!(removal("d.md", true), Ok(RoleRemoval::LinkOnly));
    // What would not be done is not offered: a link that leads nowhere, or out of the project.
    fs::rename(disk.at("out/d.md"), disk.at("out/e.md")).unwrap();
    assert_eq!(removal("d.md", true), Err(RoleWriteError::Changed));
    fs::rename(disk.at("out/e.md"), disk.at("out/d.md")).unwrap();
    fs::create_dir_all(disk.at("site/.one/agents")).unwrap();
    symlink("../../../out/d.md", disk.at("site/.one/agents/d.md")).unwrap();
    let [_, site] = disk.look(&rules);
    assert!(role(&site, "d.md").removal(&site, true).is_err());

    let bin = disk.at("bin.md");
    let to_bin = |path: &Path| fs::rename(path, &bin);
    its("a.md")
        .remove(&home, RoleRemoval::ToTrash, to_bin)
        .unwrap();
    assert_eq!(disk.read("bin.md"), "a");
    its("b.md")
        .remove(&home, RoleRemoval::ForGood, no_trash)
        .unwrap();
    // It is not what the user was told.
    for (name, how) in [
        ("c.md", RoleRemoval::LinkOnly),
        ("d.md", RoleRemoval::ToTrash),
    ] {
        let done = its(name).remove(&home, how, no_trash);
        assert_eq!(done, Err(RoleWriteError::Changed));
    }
    assert_eq!(disk.names("home/.one/agents"), ["c.md", "d.md"]);
    its("d.md")
        .remove(&home, RoleRemoval::LinkOnly, no_trash)
        .unwrap();
    assert_eq!(disk.names("home/.one/agents"), ["c.md"]);
    assert_eq!(disk.read("out/d.md"), "d");
}

#[test]
fn what_a_form_asks_for_is_shown_and_then_done_as_it_was_shown() {
    let disk = Disk::new("plan");
    let at = "site/.one/agents";
    let model = |to: &str| [("model".to_owned(), Some(text(to)))];
    let rules = rules(RoleId::Name, ".md");
    let [_, site] = disk.look(&rules);
    let start = RoleStart::New(site.clone());
    let done = rules.plan(start.clone(), None, &[], None);
    assert!(matches!(done, Err(RoleWriteError::Name(_))), "{done:?}");
    // What has no value is not written.
    let fields = [model("fast").as_slice(), &[("tools".into(), None)]].concat();
    let plan = rules.plan(start, Some("qa"), &fields, Some("Do it.\n"));
    let plan: RolePlan = plan.unwrap();
    assert_eq!(plan.path(), disk.at("site/.one/agents/qa.md"));
    assert_eq!((plan.before(), plan.is_same()), (None, false));
    assert!(!plan.path().exists());
    assert_eq!(rules.carry_out(&plan).unwrap(), plan.path());
    let new = "---\nname: qa\nmodel: fast\nmode: subagent\n---\nDo it.\n";
    assert_eq!(disk.read(&format!("{at}/qa.md")), new);
    let again = rules.carry_out(&plan);
    assert_eq!(again, Err(RoleWriteError::Taken(plan.path().into())));

    // A copy has all that the form does not know, and never the name of the first.
    disk.write(&format!("{at}/schema.md"), CLAUDE);
    let [_, site] = disk.look(&rules);
    let its = role(&site, "schema.md").clone();
    let file = its.file.clone().unwrap();
    let copy = RoleStart::Copy(site.clone(), file.clone());
    assert!(rules.plan(copy.clone(), Some("../a"), &[], None).is_err());
    let plan = rules.plan(copy, Some("other"), &[], None).unwrap();
    assert_eq!(plan.before(), None);
    rules.carry_out(&plan).unwrap();
    let renamed = CLAUDE.replace("name: schema-reviewer", "name: other");
    assert_eq!(disk.read(&format!("{at}/other.md")), renamed);

    // One that is there: its name in its key, and what cannot be changed is said by its key.
    let kept = RoleStart::Kept(site, its);
    let same = rules.plan(kept.clone(), None, &[], Some(file.body().unwrap()));
    assert!(same.unwrap().is_same());
    let hooks = [("hooks".to_owned(), None)];
    match rules.plan(kept.clone(), None, &hooks, None) {
        Err(RoleWriteError::ByHand(why)) => assert!(why.starts_with("hooks: "), "{why}"),
        other => panic!("{other:?}"),
    }
    let plan = rules.plan(kept, Some("new"), &model("fast"), None).unwrap();
    assert_eq!(plan.before(), Some((CLAUDE, None)));
    disk.write(&format!("{at}/schema.md"), "---\nname: mine\n---\n");
    assert_eq!(rules.carry_out(&plan), Err(RoleWriteError::Changed));
    disk.write(&format!("{at}/schema.md"), CLAUDE);
    rules.carry_out(&plan).unwrap();
    assert_eq!(disk.read(&format!("{at}/schema.md")), plan.file().text());
    assert!(plan.file().text().contains("name: new\n"));
}

#[test]
fn a_file_gets_its_new_name_before_it_is_changed() {
    let disk = Disk::new("plan-named");
    let at = "site/.one/agents/team";
    let rules = rules(RoleId::Path, ".agent.md");
    let old = "---\nname: shown\n---\nDo it.\n";
    disk.write(&format!("{at}/a.agent.md"), old);
    disk.write(&format!("{at}/b.agent.md"), old);
    let [_, site] = disk.look(&rules);
    let its = role(&site, "a.agent.md").clone();
    assert_eq!(rules.stem(&its.path), "a");
    let kept = RoleStart::Kept(site, its);
    let plan = |name: &str| rules.plan(kept.clone(), Some(name), &[], Some("Now.\n"));
    assert!(plan("x/y").is_err());
    let taken = plan("b").unwrap();
    let done = rules.carry_out(&taken);
    assert!(matches!(done, Err(RoleWriteError::Taken(_))), "{done:?}");
    assert_eq!(disk.read(&format!("{at}/a.agent.md")), old);
    let plan = plan("c").unwrap();
    let from = disk.at(&format!("{at}/a.agent.md"));
    assert_eq!(plan.before(), Some((old, Some(&*from))));
    let path = rules.carry_out(&plan).unwrap();
    assert_eq!(path, disk.at(&format!("{at}/c.agent.md")));
    assert_eq!(disk.names(at), ["b.agent.md", "c.agent.md"]);
    let now = "---\nname: shown\n---\nNow.\n";
    assert_eq!(disk.read(&format!("{at}/c.agent.md")), now);
}

#[test]
fn what_was_not_shown_is_not_written() {
    let disk = Disk::new("plan-others");
    let at = "site/.one/agents";
    let mut rules = rules(RoleId::Path, ".md");
    disk.write(&format!("{at}/a.md"), "one");
    disk.write("out/real.md", "far");
    symlink(disk.at("out/real.md"), disk.at("home/link.md")).unwrap();
    fs::create_dir_all(disk.at("home/.one/agents")).unwrap();
    fs::rename(disk.at("home/link.md"), disk.at("home/.one/agents/link.md")).unwrap();
    let [home, site] = disk.look(&rules);
    let kept = |folder: &RoleFolder, name: &str| {
        RoleStart::Kept(folder.clone(), role(folder, name).clone())
    };
    let its = kept(&site, "a.md");
    let mode = |path: &str, mode: u32| {
        fs::set_permissions(disk.at(path), fs::Permissions::from_mode(mode)).unwrap();
    };

    // One that cannot be written does not get its name either, but gets it if that is all.
    let both = rules
        .plan(its.clone(), Some("b"), &[], Some("two"))
        .unwrap();
    let name = rules.plan(its.clone(), Some("b"), &[], None).unwrap();
    mode(&format!("{at}/a.md"), 0o444);
    assert!(matches!(
        rules.carry_out(&both),
        Err(RoleWriteError::Failed(_))
    ));
    assert_eq!(disk.names(at), ["a.md"]);
    assert_eq!(rules.carry_out(&name), Ok(disk.at(&format!("{at}/b.md"))));
    fs::rename(
        disk.at(&format!("{at}/b.md")),
        disk.at(&format!("{at}/a.md")),
    )
    .unwrap();
    mode(&format!("{at}/a.md"), 0o644);

    // Where only the disk can tell, it is said what was done.
    let far = rules.plan(kept(&home, "link.md"), Some("new"), &[], Some("two"));
    mode("out", 0o555);
    let done = rules.carry_out(&far.unwrap());
    mode("out", 0o755);
    let new = disk.at("home/.one/agents/new.md");
    match &done {
        Err(error @ RoleWriteError::Renamed(path, _)) => {
            assert_eq!(*path, new);
            assert!(error.to_string().starts_with("has its new name"), "{error}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(fs::read_to_string(new).unwrap(), "far");

    // The plugin says something else by now: it would be another file.
    let new = rules.plan(RoleStart::New(site.clone()), Some("c"), &[], None);
    let new = new.unwrap();
    rules.endings.insert(0, ".agent.md".into());
    assert_eq!(rules.carry_out(&new), Err(RoleWriteError::Changed));
    rules.id = RoleId::Name;
    assert_eq!(rules.carry_out(&name), Err(RoleWriteError::Changed));
    assert_eq!(disk.names(at), ["a.md"]);

    // A name in a key is looked at too.
    disk.write(&format!("{at}/a.md"), "---\nname: a\n---\n");
    let named = kept(&disk.look(&rules)[1], "a.md");
    for name in ["", " a", "a\u{200b}"] {
        let done = rules.plan(named.clone(), Some(name), &[], None);
        assert!(matches!(done, Err(RoleWriteError::Name(_))), "{name:?}");
    }
}
