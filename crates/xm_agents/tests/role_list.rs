//! Listing the roles of agents, in folders that the tests make: never those of the user, whose
//! home is only what is given to the look.

use std::fs;
use std::path::{Path, PathBuf};

use xm_agents::{
    FolderState, Role, RoleDoubt, RoleFolder, RoleFormat, RoleId, RoleKeys, RoleList, RoleRules,
    RoleUse, SetVariables, UserVariables,
};

const CLAUDE: &str = include_str!("roles/claude.md");
const CODEX: &str = include_str!("roles/codex.toml");
const OPENCODE: &str = include_str!("roles/opencode.md");
const COPILOT: &str = include_str!("roles/copilot.agent.md");

/// A folder with a home and a project in it.
struct Disk(PathBuf);

impl Disk {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("xm-roles-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        for it in ["home", "site"] {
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

    fn look(&self, rules: &RoleRules) -> RoleList {
        self.look_after(rules, None)
    }

    fn look_after(&self, rules: &RoleRules, before: Option<&RoleList>) -> RoleList {
        let user = rules.user_folder(Some(&self.at("home")), &set(None));
        RoleList::look(rules, user, &[self.at("site")], before)
    }

    /// The path of a role from here, for what is expected.
    fn name(&self, path: &Path) -> String {
        path.strip_prefix(&self.0).unwrap().display().to_string()
    }

    /// Each file that is listed, with its id or what is wrong.
    fn all(&self, list: &RoleList) -> Vec<(String, String)> {
        let roles = list.folders.iter().flat_map(|it| &it.roles);
        roles.map(|it| (self.name(&it.path), said(it))).collect()
    }

    /// The same of those of an agent that works in the project, with which is used.
    fn uses(&self, list: &RoleList) -> Vec<(String, String)> {
        let all = list.of_root(Some(&self.at("site")));
        let its = all.into_iter().map(|(_, role, its)| {
            let its = match its {
                Some(RoleUse::Used) => "used".to_owned(),
                Some(RoleUse::Hidden(by)) => format!("not {}", self.name(&by)),
                Some(RoleUse::Unclear(RoleDoubt::Same(it))) => format!("same {}", self.name(&it)),
                Some(RoleUse::Unclear(RoleDoubt::Wrong(it))) => {
                    format!("wrong {}", self.name(&it))
                }
                Some(RoleUse::Unclear(RoleDoubt::NotWhole(it))) => {
                    format!("not whole {}", self.name(&it))
                }
                None => "wrong".to_owned(),
            };
            (self.name(&role.path), its)
        });
        its.collect()
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn said(role: &Role) -> String {
    match (&role.id, &role.problem) {
        (Some(id), None) => id.clone(),
        (None, Some(problem)) => format!("! {problem}"),
        other => panic!("{other:?}"),
    }
}

fn pairs(all: &[(&str, &str)]) -> Vec<(String, String)> {
    let own = |(one, other): &(&str, &str)| (one.to_string(), other.to_string());
    all.iter().map(own).collect()
}

fn rules(folder: &str) -> RoleRules {
    RoleRules {
        format: RoleFormat::Markdown,
        user: Some(folder.into()),
        user_variables: UserVariables::beside(folder, "HOME_OF_ONE"),
        project: vec![folder.into()],
        has_subfolders: true,
        id: RoleId::Name,
        name_key: Some("name".into()),
        instructions_key: None,
        keys: RoleKeys::default(),
        new: Vec::new(),
        path_separator: "/".into(),
        endings: vec![".md".into()],
        is_user_first: false,
        session_option: None,
    }
}

fn set(value: Option<&Path>) -> SetVariables {
    let its = value.map(|it| ("HOME_OF_ONE".to_owned(), it.into()));
    Ok(its.into_iter().collect())
}

fn named(name: &str) -> String {
    format!("---\nname: {name}\n---\nDo it.\n")
}

fn states(list: &RoleList) -> Vec<&FolderState> {
    list.folders.iter().map(|it| &it.state).collect()
}

#[test]
fn the_roles_of_each_format_are_listed_with_which_is_used() {
    let disk = Disk::new("formats");
    let claude = rules(".one/agents");
    disk.write("home/.one/agents/db.md", CLAUDE);
    disk.write("home/.one/agents/mine.md", &named("mine"));
    disk.write("site/.one/agents/team/schema.md", CLAUDE);
    disk.write("site/.one/agents/notes.txt", "not one");
    let list = disk.look(&claude);
    let expected = [
        ("home/.one/agents/db.md", "schema-reviewer"),
        ("home/.one/agents/mine.md", "mine"),
        ("site/.one/agents/team/schema.md", "schema-reviewer"),
    ];
    assert_eq!(disk.all(&list), pairs(&expected));
    // The folders that were looked in are said.
    let [user, project] = &list.folders[..] else {
        panic!("{list:?}");
    };
    assert_eq!(
        (&user.root, &user.path),
        (&None, &disk.at("home/.one/agents"))
    );
    assert_eq!(project.root, Some(disk.at("site")));
    assert_eq!(project.path, disk.at("site/.one/agents"));
    // The whole file is there, for who shows it.
    let role = project.roles[0].file.as_ref().unwrap();
    assert_eq!(role.text(), CLAUDE);
    let hidden = "not site/.one/agents/team/schema.md";
    let expected = [
        ("site/.one/agents/team/schema.md", "used"),
        ("home/.one/agents/db.md", hidden),
        ("home/.one/agents/mine.md", "used"),
    ];
    assert_eq!(disk.uses(&list), pairs(&expected));
    // In no project the user's is the one. In one that was not looked at, that is not known.
    let uses = |root| list.of_root(root).into_iter().map(|it| it.2.unwrap());
    assert!(uses(None).all(|it| it == RoleUse::Used));
    let other = Path::new("/other");
    let doubt = RoleUse::Unclear(RoleDoubt::NotWhole(other.into()));
    assert_eq!(
        uses(Some(other)).collect::<Vec<_>>(),
        [doubt.clone(), doubt]
    );

    let mut codex = rules(".two/agents");
    codex.format = RoleFormat::Toml;
    codex.endings = vec![".toml".into()];
    disk.write("home/.two/agents/a.toml", CODEX);
    disk.write("home/.two/agents/b.md", CLAUDE);
    let expected = [("home/.two/agents/a.toml", "slow-finder")];
    let list = disk.look(&codex);
    assert_eq!(disk.all(&list), pairs(&expected));
    assert_eq!(
        states(&list),
        [&FolderState::Looked, &FolderState::NotThere]
    );

    let mut opencode = rules(".three/agents");
    opencode.project = vec![".three/agents".into(), ".three/agent".into()];
    opencode.id = RoleId::NameOrPath;
    disk.write("site/.three/agents/team/notes.md", OPENCODE);
    disk.write("site/.three/agents/x.md", &named("one"));
    disk.write("site/.three/agent/one.md", "Only words.");
    let list = disk.look(&opencode);
    let expected = [
        ("site/.three/agents/x.md", "one"),
        ("site/.three/agents/team/notes.md", "team/notes"),
        ("site/.three/agent/one.md", "one"),
    ];
    assert_eq!(disk.all(&list), pairs(&expected));
    // The folder named before goes first.
    assert_eq!(disk.uses(&list)[2].1, "not site/.three/agents/x.md");

    let mut copilot = rules(".four/agents");
    copilot.id = RoleId::Path;
    copilot.path_separator = "--".into();
    copilot.endings = vec![".md".into(), ".agent.md".into()];
    copilot.is_user_first = true;
    disk.write("home/.four/agents/team/text.agent.md", COPILOT);
    disk.write("site/.four/agents/team/text.md", COPILOT);
    // An ending with nothing before it is no name.
    disk.write("site/.four/agents/.md", COPILOT);
    let list = disk.look(&copilot);
    let hidden = "not home/.four/agents/team/text.agent.md";
    let expected = [
        ("home/.four/agents/team/text.agent.md", "used"),
        ("site/.four/agents/team/text.md", hidden),
    ];
    assert_eq!(disk.uses(&list), pairs(&expected));
    assert_eq!(list.folders[1].roles[0].id.as_deref(), Some("team--text"));
}

#[test]
fn two_of_a_folder_with_the_same_id_are_unclear() {
    let disk = Disk::new("same");
    for file in [
        "home/.one/agents/x.md",
        "site/.one/agents/a.md",
        "site/.one/agents/b.md",
    ] {
        disk.write(file, &named("same"));
    }
    let expected = [
        ("site/.one/agents/a.md", "same site/.one/agents/b.md"),
        ("site/.one/agents/b.md", "same site/.one/agents/a.md"),
        ("home/.one/agents/x.md", "not site/.one/agents/a.md"),
    ];
    let list = disk.look(&rules(".one/agents"));
    assert_eq!(disk.uses(&list), pairs(&expected));

    // The project is the user's own folder: each role is there once, as the project's.
    let rules = rules(".one/agents");
    let home = disk.at("home");
    let user = rules.user_folder(Some(&home), &set(None));
    let list = RoleList::look(&rules, user, std::slice::from_ref(&home), None);
    let its = list.of_root(Some(&home));
    let [(folder, _, Some(RoleUse::Used))] = &its[..] else {
        panic!("{its:?}");
    };
    assert_eq!(folder.root, Some(home));
    // In no project it is the user's.
    assert_eq!(list.of_root(None)[0].0.root, None);
}

/// What macOS adds on some disks beside each file is passed over, by what is in it and not by its
/// name alone: a project cannot hide a role with a header, or in TOML, in one.
#[test]
fn the_files_that_macos_adds_are_no_roles() {
    // The start of one, its attributes and a resource longer than a role can be.
    let mut apples = b"\0\x05\x16\x07\0\x02\0\0Mac OS X        \0\x02\0\0\0\x09".to_vec();
    apples.resize(2 * 1024 * 1024, 0xb0);
    let ends = [(RoleFormat::Markdown, ".md"), (RoleFormat::Toml, ".toml")];
    for (at, (format, end)) in ends.into_iter().enumerate() {
        let disk = Disk::new(&format!("apple-{at}"));
        let mut its = rules(".one/agents");
        (its.format, its.endings) = (format, vec![end.into()]);
        let text = match format {
            RoleFormat::Markdown => named("x"),
            RoleFormat::Toml => "name = 'x'\n".into(),
        };
        let write = |path: &str, bytes: &[u8]| {
            disk.write(path, "");
            fs::write(disk.at(path), bytes).unwrap();
        };
        write(&format!("home/.one/agents/x{end}"), text.as_bytes());
        for path in [
            "home/.one/agents/",
            "site/.one/agents/",
            "site/.one/agents/team/",
        ] {
            write(&format!("{path}._x{end}"), &apples);
        }
        let mine = format!("home/.one/agents/x{end}");
        for id in [RoleId::Name, RoleId::Path, RoleId::NameOrPath] {
            its.id = id;
            let list = disk.look(&its);
            assert_eq!(disk.uses(&list), pairs(&[(&*mine, "used")]), "{id:?}");
            assert!(states(&list).iter().all(|it| **it == FolderState::Looked));
        }

        // Only the name of one, or only the start of one.
        let named = format!("site/.one/agents/._y{end}");
        write(&named, text.replace('x', "y").as_bytes());
        let short = format!("site/.one/agents/._z{end}");
        write(&short, &apples[..3]);
        let start = format!("site/.one/agents/z{end}");
        write(&start, &apples[..64]);
        its.id = RoleId::Name;
        let all = disk.all(&disk.look(&its));
        assert_eq!(all[1], (named, "y".into()));
        let paths: Vec<_> = all[2..].iter().map(|it| &*it.0).collect();
        assert_eq!(paths, [&*short, &*start]);
        assert!(all[2..].iter().all(|it| it.1.starts_with('!')), "{all:?}");
    }
}

/// More is asked about a role of the project than about one of the user, so the user's is not said to
/// be used when the agent may take one of the project that xmide could not read.
#[test]
fn a_role_is_not_said_to_be_used_if_one_before_it_may_be() {
    let disk = Disk::new("doubt");
    let of_user = |disk: &Disk, rules: &RoleRules| {
        let all = disk.uses(&disk.look(rules));
        let mut its = all.into_iter().filter(|it| it.0 == "home/.one/agents/x.md");
        its.next().unwrap().1
    };
    let by_name = rules(".one/agents");
    let mut by_path = by_name.clone();
    by_path.id = RoleId::Path;
    let mut by_both = by_name.clone();
    by_both.id = RoleId::NameOrPath;
    disk.write("home/.one/agents/x.md", &named("x"));
    // A page with no name is none for an agent that goes by names.
    disk.write("site/.one/agents/README.md", "Only words.");
    assert_eq!(of_user(&disk, &by_name), "used");

    // Two names: which of them the agent takes is not known.
    let twice = "---\nname: x\nname: y\n---\n";
    disk.write("site/.one/agents/y.md", twice);
    let wrong = "wrong site/.one/agents/y.md";
    assert_eq!(of_user(&disk, &by_name), wrong);
    assert_eq!(of_user(&disk, &by_both), wrong);
    // Its path is known all the same, and is another.
    assert_eq!(of_user(&disk, &by_path), "used");
    fs::rename(
        disk.at("site/.one/agents/y.md"),
        disk.at("site/.one/agents/x.md"),
    )
    .unwrap();
    assert_eq!(of_user(&disk, &by_path), "wrong site/.one/agents/x.md");
    disk.write("site/.one/agents/x.md", "---\nname: [x]\n---\n");
    assert_eq!(of_user(&disk, &by_name), "wrong site/.one/agents/x.md");
    disk.write("site/.one/agents/x.md", "---\n<<: {name: x}\n---\n");
    assert_eq!(of_user(&disk, &by_name), "wrong site/.one/agents/x.md");
    // The project's are used whatever the user's folder has, unless that goes first.
    disk.write("site/.one/agents/x.md", &named("mine"));
    disk.write("home/.one/agents/bad.md", twice);
    let mine = |rules: &RoleRules| disk.uses(&disk.look(rules)).into_iter();
    let mine = |rules: &RoleRules| mine(rules).find(|it| it.0 == "site/.one/agents/x.md");
    assert_eq!(mine(&by_name).unwrap().1, "used");
    let mut user_first = by_name.clone();
    user_first.is_user_first = true;
    assert_eq!(
        mine(&user_first).unwrap().1,
        "wrong home/.one/agents/bad.md"
    );

    // There may be one beyond the limit.
    fs::remove_dir_all(disk.at("site/.one/agents")).unwrap();
    disk.write("site/.one/agents/1/2/3/4/5/6/7/8/9/x.md", &named("x"));
    assert_eq!(of_user(&disk, &by_name), "not whole site/.one/agents");
    // Nor is it known what is in a folder that was not looked in.
    fs::remove_dir_all(disk.at("site/.one/agents")).unwrap();
    assert_eq!(of_user(&disk, &by_name), "used");
    disk.write("site/.one/agents", "");
    assert_eq!(of_user(&disk, &by_name), "not whole site/.one/agents");
}

#[test]
fn a_wrong_file_is_listed_with_its_line_and_never_written() {
    let disk = Disk::new("wrong");
    let cut = "---\nname: a\nname: b\n---\n";
    let texts = [
        ("cut.md", cut, "line 3"),
        (
            "list.md",
            "---\n# One.\nname: [a, b]\n---\n",
            "line 3: has a name that is not a text",
        ),
        ("none.md", "Only words.", "has no name"),
        (
            "empty.md",
            "---\nmodel: x\nname: ' '\n---\n",
            "line 3: has no name",
        ),
        ("open.md", "---\nname: a\n", ""),
    ];
    for (name, text, _) in texts {
        disk.write(&format!("site/.one/agents/{name}"), text);
    }
    disk.write("site/.one/agents/ok.md", &named("ok"));
    fs::write(
        disk.at("site/.one/agents/bytes.md"),
        b"---\nname: \xff\n---\n",
    )
    .unwrap();
    let long = fs::File::create(disk.at("site/.one/agents/long.md")).unwrap();
    long.set_len(1024 * 1024 + 1).unwrap();

    let rules = rules(".one/agents");
    let list = disk.look(&rules);
    let all = disk.all(&list);
    let of = |name: &str| {
        let path = format!("site/.one/agents/{name}");
        &all.iter().find(|it| it.0 == path).unwrap().1
    };
    assert_eq!((all.len(), &**of("ok.md")), (8, "ok"));
    for (name, text, why) in texts {
        let its = of(name);
        assert!(its.starts_with("! ") && its.contains(why), "{name}: {its}");
        let now = fs::read_to_string(disk.at(&format!("site/.one/agents/{name}")));
        assert_eq!(now.unwrap(), text);
    }
    assert!(of("bytes.md").contains("line 2: is not text"));
    assert!(of("long.md").contains("longer than 1 MB"));
    // One that was read can be shown, though it has no name.
    let none = |it: &&Role| it.path.ends_with("none.md");
    let none = list.folders[1].roles.iter().find(none).unwrap();
    assert!(none.file.is_some());

    // Put right outside xmide, it is read again, and only it.
    disk.write("site/.one/agents/cut.md", &named("now-right"));
    let again = disk.look_after(&rules, Some(&list));
    let role = |list: &RoleList, name: &str| {
        let mut roles = list.folders[1].roles.iter();
        roles.find(|it| it.path.ends_with(name)).unwrap().clone()
    };
    assert_eq!(role(&again, "cut.md").id.as_deref(), Some("now-right"));
    let (before, now) = (role(&list, "ok.md"), role(&again, "ok.md"));
    assert!(std::sync::Arc::ptr_eq(
        &before.file.unwrap(),
        &now.file.unwrap()
    ));
    // Nothing changed: it is the same list.
    assert_eq!(disk.look_after(&rules, Some(&again)), again);
    fs::remove_file(disk.at("site/.one/agents/ok.md")).unwrap();
    assert_eq!(
        disk.look_after(&rules, Some(&again)).folders[1].roles.len(),
        7
    );
    // For other rules, what was known does not count.
    let mut other = rules.clone();
    other.id = RoleId::Path;
    let paths = disk.look_after(&other, Some(&again));
    assert_eq!(role(&paths, "none.md").id.as_deref(), Some("none"));
}

#[test]
fn an_agent_that_reads_only_its_folder_has_no_roles_of_folders_in_it() {
    let disk = Disk::new("flat");
    let mut rules = rules(".one/agents");
    rules.has_subfolders = false;
    let [direct, deeper] = ["site/.one/agents/a.md", "site/.one/agents/team/b.md"];
    disk.write(direct, &named("a"));
    disk.write(deeper, &named("b"));
    let list = disk.look(&rules);
    assert_eq!(disk.all(&list), pairs(&[(direct, "a")]));
    assert_eq!(states(&list)[1], &FolderState::Looked);
    assert!(list.reads(&disk.at(direct)) && !list.reads(&disk.at(deeper)));
    // What was found before is not kept.
    rules.has_subfolders = true;
    let list = disk.look_after(&rules, Some(&list));
    assert!(list.reads(&disk.at(deeper)) && disk.all(&list).len() == 2);
}

#[test]
fn the_folder_of_the_user_is_where_the_variable_says() {
    let disk = Disk::new("moved");
    let rules = rules(".one/agents");
    let home = disk.at("home");
    let of = |home: Option<&Path>, value: Option<&str>| {
        rules.user_folder(home, &set(value.map(Path::new))).unwrap()
    };
    assert_eq!(of(Some(&home), None), Ok(home.join(".one/agents")));
    // As if it was not set.
    assert_eq!(of(Some(&home), Some("")), Ok(home.join(".one/agents")));
    assert_eq!(of(Some(&home), Some("/moved")), Ok("/moved/agents".into()));
    assert_eq!(of(None, Some("/moved")), Ok("/moved/agents".into()));
    for value in ["moved", "~/moved", "../moved", "."] {
        let (_, why) = of(Some(&home), Some(value)).unwrap_err();
        assert_eq!(why, "HOME_OF_ONE does not have a whole path");
    }
    for home in [None, Some(Path::new("")), Some(Path::new("home"))] {
        assert!(of(home, None).unwrap_err().1.contains("not known"));
    }

    // It is listed there, and not in the usual one.
    disk.write("home/.one/agents/a.md", &named("a"));
    disk.write("moved/agents/b.md", &named("b"));
    let look = |value: &Path| {
        let user = rules.user_folder(Some(&home), &set(Some(value)));
        RoleList::look(&rules, user, &[], None)
    };
    let list = look(&disk.at("moved"));
    assert_eq!(disk.all(&list), pairs(&[("moved/agents/b.md", "b")]));
    // Nor in the usual one if it is wrong, or is not there: that is said.
    let list = look(&disk.at("nowhere"));
    assert_eq!(states(&list), [&FolderState::NotThere]);
    assert_eq!(list.folders[0].path, disk.at("nowhere/agents"));
    let list = look(Path::new("home/.one"));
    assert!(
        matches!(&list.folders[0], RoleFolder { state: FolderState::Wrong(_), roles, .. }
        if roles.is_empty())
    );
    // Nor is one made in either.
    let new = rules.new_role("new", &[], "").unwrap();
    assert!(rules.create(&list.folders[0], "new", &new).is_err());
    assert_eq!(fs::read_dir(home.join(".one/agents")).unwrap().count(), 1);
    assert!(!Path::new("home").exists());
}

#[test]
fn there_is_a_limit_to_what_is_looked_at() {
    let disk = Disk::new("limits");
    let rules = rules(".one/agents");
    disk.write("home/.one/agents/mine.md", &named("mine"));
    for at in 0..501 {
        disk.write(
            &format!("site/.one/agents/{at:03}.md"),
            &named(&at.to_string()),
        );
    }
    disk.write("site/.one/agents/in/x.md", &named("x"));
    let list = disk.look(&rules);
    let why = |list: &RoleList| match &list.folders[1].state {
        FolderState::InPart(why) => why.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(list.folders[1].roles.len(), 500);
    assert!(why(&list).contains("more than 500 files"), "{}", why(&list));
    // The user's are not less for it.
    assert_eq!(list.folders[0].roles.len(), 1);
    assert_eq!(list.folders[0].state, FolderState::Looked);

    fs::remove_dir_all(disk.at("site/.one/agents")).unwrap();
    // Those that are no roles count too. What a repository keeps for itself is not looked at.
    for at in 0..5001 {
        disk.write(&format!("site/.one/agents/in/.git/{at}"), "");
    }
    disk.write("site/.one/agents/x.md", &named("x"));
    let list = disk.look(&rules);
    assert_eq!(
        (states(&list)[1], list.folders[1].roles.len()),
        (&FolderState::Looked, 1)
    );
    fs::rename(
        disk.at("site/.one/agents/in/.git"),
        disk.at("site/.one/agents/in/git"),
    )
    .unwrap();
    let list = disk.look(&rules);
    assert!(why(&list).contains("more than 5000"), "{}", why(&list));
    assert_eq!(list.folders[1].roles.len(), 1);

    fs::remove_dir_all(disk.at("site/.one/agents")).unwrap();
    disk.write("site/.one/agents/1/2/3/4/5/6/7/8/in.md", &named("in"));
    assert_eq!(states(&disk.look(&rules))[1], &FolderState::Looked);
    disk.write("site/.one/agents/1/2/3/4/5/6/7/8/9/out.md", &named("out"));
    let list = disk.look(&rules);
    assert!(why(&list).contains("more than 8 deep"), "{}", why(&list));
    assert_eq!(list.folders[1].roles.len(), 1);

    fs::remove_dir_all(disk.at("site/.one/agents")).unwrap();
    let body = "x".repeat(1024 * 1024 - 100);
    for at in 10..27 {
        let text = format!("{}{body}", named(&at.to_string()));
        disk.write(&format!("site/.one/agents/{at}.md"), &text);
    }
    let list = disk.look(&rules);
    let all = disk.all(&list);
    assert_eq!(all[16], ("site/.one/agents/25.md".into(), "25".into()));
    assert!(
        all[17].1.contains("more than 16 MB together"),
        "{}",
        all[17].1
    );
}

#[cfg(unix)]
mod links {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::time::{Duration, Instant};

    use super::*;

    const OUT: &str = "! is not read: a link leads out of the project";

    #[test]
    fn a_file_is_read_by_all_agents_whose_folders_lead_to_it() {
        let disk = Disk::new("shared");
        disk.write("site/.one/agents/team/a.md", &named("a"));
        disk.write("home/.two/agents/b.md", &named("b"));
        fs::create_dir_all(disk.at("site/.two")).unwrap();
        symlink("../.one/agents", disk.at("site/.two/agents")).unwrap();
        symlink("team/a.md", disk.at("site/.one/agents/link.md")).unwrap();
        let list = disk.look(&rules(".two/agents"));
        let has = |path: &str| {
            let path = disk.at(path);
            (list.has_place_for(&path), list.reads(&path))
        };
        assert_eq!(has("site/.one/agents/team/a.md"), (true, true));
        assert_eq!(has("home/.two/agents/b.md"), (true, true));
        // Not there yet, and one that is no role.
        assert_eq!(has("site/.one/agents/new.md"), (true, false));
        assert_eq!(has("site/.one/agents/new.toml"), (false, false));
        assert_eq!(has("home/.one/agents/b.md"), (false, false));
        // By the name of the folder, before there is one.
        let list = disk.look(&rules(".three/agents"));
        assert!(list.has_place_for(&disk.at("home/.three/agents/new.md")));
        // The file by a link in another folder, which has no place for what it leads to.
        fs::create_dir_all(disk.at("home/.three/agents")).unwrap();
        let (from, to) = ("home/.two/agents/b.md", "home/.three/agents/x.md");
        symlink(disk.at(from), disk.at(to)).unwrap();
        let list = disk.look(&rules(".three/agents"));
        assert!(list.reads(&disk.at(from)) && !list.has_place_for(&disk.at(from)));
    }

    #[test]
    fn a_link_that_leads_out_of_the_project_is_wrong_and_not_read() {
        let disk = Disk::new("out");
        disk.write("other/secret.md", &named("secret"));
        disk.write("site/docs/in.md", &named("in"));
        disk.write("site/docs/more/deep.md", &named("deep"));
        disk.write("site/.one/agents/own.md", &named("own"));
        // A folder whose name only begins as the project's.
        disk.write("site-2/x.md", &named("x"));
        for (target, link) in [
            ("../../../other/secret.md", "a-file.md"),
            ("../../../other", "a-folder"),
            ("../../../site-2/x.md", "beside.md"),
            ("../../docs/in.md", "in.md"),
            ("../../docs/more", "more"),
            ("../../nowhere.md", "nowhere.md"),
            ("round.md", "round.md"),
            ("..", "up"),
            ("/", "whole"),
        ] {
            symlink(target, disk.at("site/.one/agents").join(link)).unwrap();
        }
        // Out, through one that stays in.
        symlink("../../../other", disk.at("site/docs/more/out")).unwrap();
        let list = disk.look(&rules(".one/agents"));
        let nowhere = "! is not there: a link leads nowhere, or it went";
        let up = "! is not looked in: it is a link to a folder that it is in";
        let all = disk.all(&list);
        let round = all
            .iter()
            .position(|it| it.0.ends_with("round.md"))
            .unwrap();
        assert!(all[round].1.starts_with("! cannot be read"), "{all:?}");
        let all: Vec<_> = all
            .into_iter()
            .filter(|it| !it.0.ends_with("round.md"))
            .collect();
        let expected = [
            ("site/.one/agents/a-file.md", OUT),
            ("site/.one/agents/a-folder", OUT),
            ("site/.one/agents/beside.md", OUT),
            ("site/.one/agents/in.md", "in"),
            ("site/.one/agents/nowhere.md", nowhere),
            ("site/.one/agents/own.md", "own"),
            ("site/.one/agents/whole", OUT),
            ("site/.one/agents/more/deep.md", "deep"),
            ("site/.one/agents/more/out", OUT),
            ("site/.one/agents/up", up),
        ];
        assert_eq!(all, pairs(&expected));
        // What is out of it is in no part of the list.
        assert!(!format!("{list:?}").contains("name: secret"));
        // One that turns into a link is not known any more.
        fs::remove_file(disk.at("site/.one/agents/own.md")).unwrap();
        symlink(
            disk.at("other/secret.md"),
            disk.at("site/.one/agents/own.md"),
        )
        .unwrap();
        let again = disk.look_after(&rules(".one/agents"), Some(&list));
        let own = |it: &&Role| it.path.ends_with("own.md");
        let own = again.folders[1].roles.iter().find(own).unwrap();
        assert_eq!((said(own), &own.file), (OUT.to_owned(), &None));
    }

    #[test]
    fn a_link_higher_up_leads_out_too() {
        let disk = Disk::new("above");
        disk.write("other/agents/secret.md", &named("secret"));
        disk.write("site/kept/agents/in.md", &named("in"));
        symlink("../other", disk.at("site/.one")).unwrap();
        fs::create_dir_all(disk.at("site/.two")).unwrap();
        symlink("../../other/agents", disk.at("site/.two/agents")).unwrap();
        symlink("kept", disk.at("site/.three")).unwrap();
        for folder in [".one/agents", ".two/agents"] {
            let list = disk.look(&rules(folder));
            let FolderState::Wrong(why) = states(&list)[1] else {
                panic!("{list:?}");
            };
            assert!(why.contains("a link leads out of the project"), "{why}");
            assert!(list.folders[1].roles.is_empty());
        }
        let list = disk.look(&rules(".three/agents"));
        assert_eq!(
            disk.all(&list),
            pairs(&[("site/.three/agents/in.md", "in")])
        );
        // The project itself may be reached by a link.
        symlink("site", disk.at("by-link")).unwrap();
        let list = RoleList::look(&rules(".three/agents"), None, &[disk.at("by-link")], None);
        assert_eq!(
            disk.all(&list),
            pairs(&[("by-link/.three/agents/in.md", "in")])
        );
    }

    #[test]
    fn the_users_own_links_lead_anywhere() {
        let disk = Disk::new("dotfiles");
        disk.write("dotfiles/a.md", &named("a"));
        disk.write("dotfiles/team/b.md", &named("b"));
        fs::create_dir_all(disk.at("home/.one/agents")).unwrap();
        symlink(disk.at("dotfiles/a.md"), disk.at("home/.one/agents/a.md")).unwrap();
        symlink(disk.at("dotfiles/team"), disk.at("home/.one/agents/team")).unwrap();
        symlink(disk.at("dotfiles"), disk.at("home/.two")).unwrap();
        // Two that lead to each other.
        symlink("..", disk.at("dotfiles/team/up")).unwrap();
        let rules = rules(".one/agents");
        let list = disk.look(&rules);
        let up = "! is not looked in: it is a link to a folder that it is in";
        let expected = [
            ("home/.one/agents/a.md", "a"),
            ("home/.one/agents/team/b.md", "b"),
            ("home/.one/agents/team/up", up),
        ];
        assert_eq!(disk.all(&list), pairs(&expected));
        // What a link leads to changes, and the link does not.
        disk.write("dotfiles/a.md", &named("changed"));
        let again = disk.look_after(&rules, Some(&list));
        assert_eq!(disk.all(&again)[0].1, "changed");
    }

    #[test]
    fn what_is_no_file_is_never_opened() {
        let disk = Disk::new("pipes");
        disk.write("site/.one/agents/ok.md", &named("ok"));
        let pipe = disk.at("site/.one/agents/pipe.md");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        let _socket =
            std::os::unix::net::UnixListener::bind(disk.at("site/.one/agents/s.md")).unwrap();
        symlink("pipe.md", disk.at("site/.one/agents/link.md")).unwrap();
        fs::create_dir_all(disk.at("home/.one/agents")).unwrap();
        symlink("/dev/zero", disk.at("home/.one/agents/zero.md")).unwrap();
        // A folder with the name of a file is one.
        disk.write("site/.one/agents/folder.md/in.md", &named("in"));
        let started = Instant::now();
        let list = disk.look(&rules(".one/agents"));
        assert!(started.elapsed() < Duration::from_secs(30));
        let expected = [
            ("home/.one/agents/zero.md", "! is not a file"),
            ("site/.one/agents/link.md", "! is not a file"),
            ("site/.one/agents/ok.md", "ok"),
            ("site/.one/agents/pipe.md", "! is not a file"),
            ("site/.one/agents/s.md", "! is not a file"),
            ("site/.one/agents/folder.md/in.md", "in"),
        ];
        assert_eq!(disk.all(&list), pairs(&expected));
        // In the place of the folder.
        fs::remove_dir_all(disk.at("site/.one/agents")).unwrap();
        disk.write("site/.one/agents", "");
        let list = disk.look(&rules(".one/agents"));
        assert_eq!(
            states(&list)[1],
            &FolderState::Wrong("is not a folder".into())
        );
    }

    #[test]
    fn a_link_out_of_the_project_may_be_the_role_that_is_used() {
        let disk = Disk::new("out-doubt");
        disk.write("home/.one/agents/x.md", &named("x"));
        disk.write("other/agents/x.md", &named("x"));
        fs::create_dir_all(disk.at("site/.one/agents")).unwrap();
        let used = |disk: &Disk| {
            let all = disk.uses(&disk.look(&rules(".one/agents")));
            all.last().unwrap().1.clone()
        };
        // There is nothing at this one for the agent either.
        symlink("nowhere.md", disk.at("site/.one/agents/a.md")).unwrap();
        assert_eq!(used(&disk), "used");
        symlink(disk.at("other/agents"), disk.at("site/.one/agents/more")).unwrap();
        assert_eq!(used(&disk), "wrong site/.one/agents/more");
        fs::remove_dir_all(disk.at("site/.one")).unwrap();
        symlink(disk.at("other"), disk.at("site/.one")).unwrap();
        assert_eq!(used(&disk), "not whole site/.one/agents");
    }

    /// As a program does that wants it not to be noticed, or one that copies files with their times.
    #[test]
    fn a_change_that_looks_as_before_is_read() {
        let disk = Disk::new("stamp");
        let rules = rules(".one/agents");
        disk.write("site/.one/agents/a.md", &named("aa"));
        let list = disk.look(&rules);
        let path = disk.at("site/.one/agents/a.md");
        let before = path.metadata().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        fs::write(&path, named("bb")).unwrap();
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(before.modified().unwrap()).unwrap();
        let now = path.metadata().unwrap();
        assert_eq!(
            (now.len(), now.modified().unwrap()),
            (before.len(), before.modified().unwrap())
        );
        let again = disk.look_after(&rules, Some(&list));
        assert_eq!(disk.all(&again), pairs(&[("site/.one/agents/a.md", "bb")]));
    }

    #[test]
    fn what_may_not_be_read_is_tried_again() {
        let disk = Disk::new("closed");
        let file = "site/.one/agents/a.md";
        disk.write(file, &named("a"));
        let set = |mode| {
            fs::set_permissions(disk.at(file), fs::Permissions::from_mode(mode)).unwrap();
        };
        set(0o000);
        // The one who may do everything reads it all the same.
        if fs::File::open(disk.at(file)).is_ok() {
            return;
        }
        let rules = rules(".one/agents");
        let list = disk.look(&rules);
        assert!(disk.all(&list)[0].1.starts_with("! cannot be read"));
        // Its times are as they were.
        set(0o644);
        let list = disk.look_after(&rules, Some(&list));
        assert_eq!(disk.all(&list), pairs(&[(file, "a")]));
    }
}
