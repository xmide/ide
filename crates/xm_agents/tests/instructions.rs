//! Looking for the instruction files of agents, in folders that the tests make: never in those of
//! the user, whose home is only what is given to the look.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use xm_agents::{
    InstructionList, InstructionRule, InstructionRules, InstructionState, UserVariables,
};

/// A folder with a home and a project in it.
struct Disk(PathBuf);

impl Disk {
    fn new(name: &str) -> Self {
        let name = format!("xm-instructions-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        for it in ["home", "site"] {
            fs::create_dir_all(folder.join(it)).unwrap();
        }
        Self(folder.canonicalize().unwrap())
    }

    fn at(&self, path: &str) -> PathBuf {
        self.0.join(path)
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.at(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn look(&self, rules: &InstructionRules) -> InstructionList {
        self.look_with(rules, Ok(None))
    }

    fn look_with(
        &self,
        rules: &InstructionRules,
        variable: Result<Option<OsString>, String>,
    ) -> InstructionList {
        let set = variable.map(|it| {
            let names = rules.user_variables.names();
            let all = names.filter_map(|name| Some((name.to_owned(), it.clone()?)));
            all.collect()
        });
        InstructionList::look(rules, Some(&self.at("home")), &set, &[self.at("site")])
    }

    fn name(&self, path: &Path) -> String {
        let path = path.strip_prefix(&self.0).unwrap_or(path);
        path.display().to_string()
    }

    /// Each file that is named, but for those that are not there, with what is said of it.
    fn said(&self, list: &InstructionList) -> Vec<(String, String)> {
        let files = list.places.iter().flat_map(|it| &it.files);
        let said = files.filter_map(|it| {
            let what = match (&it.state, &it.rule) {
                (InstructionState::NotThere, None) => return None,
                (InstructionState::BrokenLink, None) => "broken".to_owned(),
                (InstructionState::Wrong(why), None) => format!("! {why}"),
                (InstructionState::Outside(real), None) => format!("out {}", self.name(real)),
                (InstructionState::File { size, .. }, Some(rule)) => match rule {
                    InstructionRule::Counts => format!("{size}"),
                    InstructionRule::NotBeside(by) => format!("{size} not {}", self.name(by)),
                    InstructionRule::NotKnown(by) => format!("{size} ? {}", self.name(by)),
                },
                other => panic!("{other:?}"),
            };
            Some((self.name(&it.path), what))
        });
        said.collect()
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

fn rules(user: [&[&str]; 2], variable: &str, project: [&[&str]; 2]) -> InstructionRules {
    let own = |all: &[&str]| all.iter().map(|it| it.to_string()).collect();
    InstructionRules {
        reads_first: false,
        user: own(user[0]),
        user_fallback: own(user[1]),
        user_variables: UserVariables::beside(user[0][0], variable),
        project: own(project[0]),
        project_fallback: own(project[1]),
    }
}

fn claude() -> InstructionRules {
    let first = ["CLAUDE.md", ".claude/CLAUDE.md", "CLAUDE.local.md"];
    rules(
        [&[".claude/CLAUDE.md"], &[]],
        "CLAUDE_CONFIG_DIR",
        [&first, &["AGENTS.md", ".claude/AGENTS.md"]],
    )
}

fn codex() -> InstructionRules {
    rules(
        [&[".codex/AGENTS.override.md"], &[".codex/AGENTS.md"]],
        "CODEX_HOME",
        [&["AGENTS.override.md"], &["AGENTS.md"]],
    )
}

fn opencode() -> InstructionRules {
    rules(
        [&[".config/opencode/AGENTS.md"], &[".claude/CLAUDE.md"]],
        "OPENCODE_CONFIG_DIR",
        [&["AGENTS.md"], &["CLAUDE.md"]],
    )
}

fn copilot() -> InstructionRules {
    let all = [".github/copilot-instructions.md", "AGENTS.md", "CLAUDE.md"];
    rules(
        [&[".copilot/copilot-instructions.md"], &[]],
        "COPILOT_HOME",
        [&all, &[]],
    )
}

/// It takes the first of three of the user, of which its variable moves one, and of six of a project.
fn omp() -> InstructionRules {
    let user = [
        ".omp/agent/AGENTS.md",
        ".agent/AGENTS.md",
        ".agents/AGENTS.md",
    ];
    let project = [
        ".omp/AGENTS.md",
        ".claude/CLAUDE.md",
        ".agent/AGENTS.md",
        ".agents/AGENTS.md",
        "AGENTS.md",
        "CLAUDE.md",
    ];
    InstructionRules {
        reads_first: true,
        ..rules([&user, &[]], "PI_CODING_AGENT_DIR", [&project, &[]])
    }
}

/// The same files, by the rule of each tool as it is in its documentation.
#[test]
fn which_files_count_is_by_the_rule_of_each_agent() {
    let disk = Disk::new("tools");
    let said = |rules: &InstructionRules| disk.said(&disk.look(rules));
    for rules in [claude(), codex(), opencode(), copilot()] {
        assert!(said(&rules).is_empty());
        let places = disk.look(&rules).places;
        let roots: Vec<_> = places.iter().map(|it| it.root.clone()).collect();
        assert_eq!(roots, [None, Some(disk.at("site"))]);
        // All that are named are in it, to say which are not there.
        assert_eq!(
            places[1].files.len(),
            rules.project.len() + rules.project_fallback.len()
        );
    }

    disk.write("site/AGENTS.md", "four");
    for rules in [claude(), codex(), opencode(), copilot()] {
        assert_eq!(said(&rules), pairs(&[("site/AGENTS.md", "4")]));
    }

    // One file, and each agent makes something else of it.
    disk.write("site/CLAUDE.md", "to");
    let (agents, its) = ("site/AGENTS.md", "site/CLAUDE.md");
    assert_eq!(
        said(&claude()),
        pairs(&[(its, "2"), (agents, "4 not site/CLAUDE.md")])
    );
    assert_eq!(said(&codex()), pairs(&[(agents, "4")]));
    assert_eq!(
        said(&opencode()),
        pairs(&[(agents, "4"), (its, "2 not site/AGENTS.md")])
    );
    assert_eq!(said(&copilot()), pairs(&[(agents, "4"), (its, "2")]));

    // The user's are apart from those of the project, and joined with them.
    disk.write("home/.claude/CLAUDE.md", "mine");
    let mine = "home/.claude/CLAUDE.md";
    assert_eq!(said(&claude())[0], pairs(&[(mine, "4")])[0]);
    assert_eq!(said(&opencode())[0], pairs(&[(mine, "4")])[0]);
    disk.write("home/.config/opencode/AGENTS.md", "own");
    let own = "home/.config/opencode/AGENTS.md";
    assert_eq!(
        said(&opencode())[..2],
        pairs(&[(own, "3"), (mine, &format!("4 not {own}"))])
    );

    // Nothing is looked for where the plugin names none, and there it can be seen that it does not.
    let only = |user: bool| {
        let mut rules = claude();
        match user {
            true => (rules.project, rules.project_fallback) = Default::default(),
            false => rules.user = Vec::new(),
        }
        disk.look(&rules).places
    };
    for of_user in [true, false] {
        let its = only(of_user);
        let named: Vec<_> = its.iter().map(|it| !it.files.is_empty()).collect();
        assert_eq!(named, [of_user, !of_user]);
        assert!(its[0].root.is_none() && its[1].root.is_some());
    }
}

#[test]
fn only_the_first_that_is_there_counts_where_the_agent_takes_one() {
    let disk = Disk::new("first");
    let said = || disk.said(&disk.look(&omp()));
    assert!(said().is_empty());
    disk.write("site/CLAUDE.md", "to");
    assert_eq!(said(), pairs(&[("site/CLAUDE.md", "2")]));
    disk.write("site/AGENTS.md", "four");
    disk.write("site/.agent/AGENTS.md", "mid");
    disk.write("home/.agents/AGENTS.md", "x");
    let by = "not site/.agent/AGENTS.md";
    assert_eq!(
        said(),
        pairs(&[
            // Those of the user are a list of their own.
            ("home/.agents/AGENTS.md", "1"),
            ("site/.agent/AGENTS.md", "3"),
            ("site/AGENTS.md", &format!("4 {by}")),
            ("site/CLAUDE.md", &format!("2 {by}")),
        ])
    );
    // After an empty one it is not known, but for those after one with something in it.
    disk.write("site/.omp/AGENTS.md", "");
    assert_eq!(
        said()[1..],
        pairs(&[
            ("site/.omp/AGENTS.md", "0"),
            ("site/.agent/AGENTS.md", "3 ? site/.omp/AGENTS.md"),
            ("site/AGENTS.md", &format!("4 {by}")),
            ("site/CLAUDE.md", &format!("2 {by}")),
        ])
    );
}

/// An empty file is one for OpenCode and none for Codex.
#[test]
fn it_is_not_known_after_one_that_is_empty_or_wrong() {
    let disk = Disk::new("doubt");
    disk.write("site/AGENTS.md", "four");
    disk.write("site/AGENTS.override.md", "");
    let said = |rules: &InstructionRules| disk.said(&disk.look(rules));
    let doubt = "4 ? site/AGENTS.override.md";
    assert_eq!(
        said(&codex()),
        pairs(&[("site/AGENTS.override.md", "0"), ("site/AGENTS.md", doubt)])
    );
    fs::remove_file(disk.at("site/AGENTS.override.md")).unwrap();
    fs::create_dir(disk.at("site/AGENTS.override.md")).unwrap();
    assert_eq!(
        said(&codex()),
        pairs(&[
            ("site/AGENTS.override.md", "! is not a file"),
            ("site/AGENTS.md", doubt)
        ])
    );
    // One that is there with something in it goes before any doubt.
    disk.write("site/CLAUDE.md", "");
    disk.write("site/CLAUDE.local.md", "x");
    let last = said(&claude()).pop().unwrap();
    assert_eq!(last.1, "4 not site/CLAUDE.local.md");
    // A folder that is a file has nothing in it.
    disk.write("site/.claude", "?");
    assert_eq!(said(&claude()).len(), 3);
}

#[test]
fn the_variable_moves_the_files_of_its_folder_and_no_other() {
    let disk = Disk::new("moved");
    for path in [".codex/AGENTS.md", ".claude/CLAUDE.md"] {
        disk.write(&format!("home/{path}"), "usual");
    }
    disk.write("moved/AGENTS.md", "me");
    let moved = || Ok(Some(disk.at("moved").into_os_string()));
    let said = |rules: &InstructionRules, variable| disk.said(&disk.look_with(rules, variable));
    let there = pairs(&[("moved/AGENTS.md", "2")]);
    assert_eq!(said(&codex(), moved()), there);
    let empty = Ok(Some(OsString::new()));
    let usual = pairs(&[("home/.codex/AGENTS.md", "5")]);
    assert_eq!(said(&codex(), empty), usual);
    // That of another agent stays where it is.
    assert_eq!(
        said(&opencode(), moved()),
        pairs(&[
            ("moved/AGENTS.md", "2"),
            ("home/.claude/CLAUDE.md", "5 not moved/AGENTS.md")
        ])
    );
    // Also where the agent reads all of them, or the first alone.
    let own = [".kimi-code/AGENTS.md", ".claude/CLAUDE.md"];
    let kimi = rules([&own, &[]], "KIMI_CODE_HOME", [&[], &[]]);
    assert_eq!(
        said(&kimi, moved()),
        pairs(&[("moved/AGENTS.md", "2"), ("home/.claude/CLAUDE.md", "5")])
    );
    disk.write("home/.agents/AGENTS.md", "x");
    assert_eq!(
        said(&omp(), moved()),
        pairs(&[
            ("moved/AGENTS.md", "2"),
            ("home/.agents/AGENTS.md", "1 not moved/AGENTS.md")
        ])
    );
    // It is there once if the variable has the folder of one that stays.
    let there = || Ok(Some(disk.at("home/.agents").into_os_string()));
    let once = pairs(&[("home/.agents/AGENTS.md", "1")]);
    assert_eq!(said(&omp(), there()), once);
    let own = [".kimi-code/AGENTS.md", ".agents/AGENTS.md"];
    let kimi = rules([&own, &[]], "KIMI_CODE_HOME", [&[], &[]]);
    assert_eq!(said(&kimi, there()), once);
    let wrong = said(&codex(), Ok(Some("here".into())));
    let why = "! CODEX_HOME does not have a whole path";
    assert_eq!(wrong[1], pairs(&[("$CODEX_HOME/AGENTS.md", why)])[0]);
    // Where it is not known, the usual one is not taken for it.
    let unknown = said(&codex(), Err("no".into()));
    assert_eq!(unknown[1], pairs(&[(".codex/AGENTS.md", "! no")])[0]);
    let nowhere = InstructionList::look(&codex(), None, &Ok(HashMap::new()), &[]);
    let why = "! the folder of the user is not known";
    assert_eq!(disk.said(&nowhere)[0].1, why);
}

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    /// A look opens nothing: one nobody may read is found, and a pipe does not hold it up.
    #[test]
    fn nothing_is_read() {
        let disk = Disk::new("unread");
        disk.write("site/CLAUDE.md", "secret");
        let file = disk.at("site/CLAUDE.md");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
        let pipe = std::process::Command::new("mkfifo")
            .arg(disk.at("site/CLAUDE.local.md"))
            .status();
        assert!(pipe.unwrap().success());
        let before = fs::metadata(&file).unwrap().accessed().unwrap();
        assert_eq!(
            disk.said(&disk.look(&claude())),
            pairs(&[
                ("site/CLAUDE.md", "6"),
                ("site/CLAUDE.local.md", "! is not a file")
            ])
        );
        assert_eq!(fs::metadata(&file).unwrap().accessed().unwrap(), before);

        // Nor is it said that nothing is there, if that cannot be known.
        disk.write("site/.claude/CLAUDE.md", "x");
        let folder = disk.at("site/.claude");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o000)).unwrap();
        let said = disk.said(&disk.look(&claude()));
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(said[1].0, "site/.claude/CLAUDE.md");
        assert!(said[1].1.starts_with("! cannot be looked at"), "{said:?}");
    }

    /// The files of a project that is opened by a link are in it all the same.
    #[test]
    fn the_folder_of_the_project_can_be_a_link() {
        let disk = Disk::new("root");
        disk.write("site/AGENTS.md", "four");
        symlink("site", disk.at("by")).unwrap();
        symlink("round", disk.at("round")).unwrap();
        let said = |root: &str| {
            let list =
                InstructionList::look(&opencode(), None, &Ok(HashMap::new()), &[disk.at(root)]);
            disk.said(&list)[2..].to_vec()
        };
        assert_eq!(said("by"), pairs(&[("by/AGENTS.md", "4")]));
        let round = said("round");
        assert_eq!(round.len(), 2);
        assert!(round[0].1.starts_with("! cannot be looked at"), "{round:?}");
    }

    #[test]
    fn a_link_is_followed_only_in_the_project_or_from_the_users_own() {
        let disk = Disk::new("links");
        disk.write("away/A.md", "somebody's");
        disk.write("site/AGENTS.md", "four");
        symlink("AGENTS.md", disk.at("site/CLAUDE.md")).unwrap();
        symlink(disk.at("away/A.md"), disk.at("site/CLAUDE.local.md")).unwrap();
        fs::create_dir(disk.at("home/.claude")).unwrap();
        symlink(disk.at("away/A.md"), disk.at("home/.claude/CLAUDE.md")).unwrap();
        let list = disk.look(&claude());
        assert_eq!(
            disk.said(&list),
            pairs(&[
                ("home/.claude/CLAUDE.md", "10"),
                ("site/CLAUDE.md", "4"),
                ("site/CLAUDE.local.md", "out away/A.md"),
                // Read by the name of the link, so it is not said that it is not.
                ("site/AGENTS.md", "4"),
            ])
        );
        let same = pairs(&[("site/AGENTS.md", "4"), ("site/CLAUDE.md", "4")]);
        assert_eq!(disk.said(&disk.look(&opencode()))[1..], same);
        // Two names of one file can be seen to be that.
        let real = |at: usize| match &list.places[1].files[at].state {
            InstructionState::File { real, .. } => real.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!((real(0), real(3)), (real(3), disk.at("site/AGENTS.md")));

        // Where only the first is taken, one that is the same as the one that counts does too, and
        // the same as one that is skipped is skipped.
        let both = disk.said(&disk.look(&omp()));
        assert_eq!(both, same);
        disk.write("site/.agent/AGENTS.md", "mid");
        let by = "4 not site/.agent/AGENTS.md";
        let skipped = pairs(&[("site/AGENTS.md", by), ("site/CLAUDE.md", by)]);
        assert_eq!(disk.said(&disk.look(&omp()))[1..], skipped);

        // What is no file is said to be that, wherever it is.
        fs::remove_file(disk.at("site/CLAUDE.local.md")).unwrap();
        symlink("/dev/null", disk.at("site/CLAUDE.local.md")).unwrap();
        let said = disk.said(&disk.look(&claude()));
        assert_eq!(said[2].1, "! is not a file");

        // A folder on the way leads out too, and one that leads nowhere is nothing for the agent.
        disk.write("away/CLAUDE.md", "x");
        symlink(disk.at("away"), disk.at("site/.claude")).unwrap();
        fs::remove_file(disk.at("site/CLAUDE.md")).unwrap();
        fs::remove_file(disk.at("site/CLAUDE.local.md")).unwrap();
        symlink("none.md", disk.at("site/CLAUDE.md")).unwrap();
        assert_eq!(
            disk.said(&disk.look(&claude()))[1..],
            pairs(&[
                ("site/CLAUDE.md", "broken"),
                ("site/.claude/CLAUDE.md", "out away/CLAUDE.md"),
                ("site/AGENTS.md", "4 ? site/.claude/CLAUDE.md"),
            ])
        );
        fs::remove_file(disk.at("site/.claude")).unwrap();
        assert_eq!(
            disk.said(&disk.look(&claude()))[2..],
            pairs(&[("site/AGENTS.md", "4")])
        );
    }
}
