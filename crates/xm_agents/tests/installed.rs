//! Looking for agents, with a shell and programs that are scripts of the tests.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use xm_agents::{
    AgentPrograms, Installed, InstalledAgent, LookNews, Search, UserShell, Version, look_for,
};

/// More than any program here takes.
const LONG: Duration = Duration::from_secs(60);

/// A folder for the test called `name`, with a shell whose `PATH` is what is in the file
/// `path` next to it.
struct Machine(PathBuf);

impl Machine {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("xm-agents-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("bin")).unwrap();
        let machine = Self(folder);
        machine.set_path(&["bin"]);
        // The last thing it is given is what to run.
        let script = "PATH=$(cat \"$0.path\"); export PATH; for it; do :; done; eval \"$it\"";
        machine.program("shell", script);
        machine
    }

    fn at(&self, path: &str) -> PathBuf {
        self.0.join(path)
    }

    fn program(&self, path: &str, script: &str) {
        let path = self.at(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn set_path(&self, folders: &[&str]) {
        let folders = folders.iter().map(|it| self.at(it));
        let system = ["/usr/bin", "/bin"].map(PathBuf::from);
        let path = std::env::join_paths(folders.chain(system)).unwrap();
        fs::write(self.at("shell.path"), path.to_str().unwrap()).unwrap();
    }

    fn search(&self) -> Search {
        Search {
            shell: UserShell::new(self.at("shell"), LONG),
            version_time: LONG,
        }
    }

    /// All that is told as `agents` are looked for.
    fn news(&self, agents: &[AgentPrograms]) -> Vec<LookNews> {
        self.news_of(&self.search(), agents)
    }

    fn news_of(&self, search: &Search, agents: &[AgentPrograms]) -> Vec<LookNews> {
        let news = Mutex::new(Vec::new());
        look_for(search, agents, |it| news.lock().unwrap().push(it));
        news.into_inner().unwrap()
    }

    /// What is known at the end of each of `agents`.
    fn look(&self, agents: &[AgentPrograms]) -> Vec<InstalledAgent> {
        at_the_end(&self.news(agents), agents.len())
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What `news` say last of each of `count` agents.
fn at_the_end(news: &[LookNews], count: usize) -> Vec<InstalledAgent> {
    let last = |index| {
        let mut news = news.iter().rev();
        news.find_map(|it| match it {
            LookNews::Agent(of, agent) if *of == index => Some(agent.clone()),
            _ => None,
        })
    };
    (0..count).map(|it| last(it).unwrap()).collect()
}

fn agent(command: &str, adapter: Option<&str>) -> AgentPrograms {
    AgentPrograms {
        command: command.into(),
        adapter: adapter.map(PathBuf::from),
        ask_versions: true,
    }
}

fn found(path: PathBuf, version: Version) -> Installed {
    Installed::Found { path, version }
}

fn known(version: &str) -> Version {
    Version::Known(version.into())
}

#[test]
fn command_and_adapter_are_each_found_with_their_version_or_not() {
    let machine = Machine::new("each");
    // Only run as it should be: with this, nothing to read, and the PATH it was found in.
    let script = "[ \"$*\" = --version ] || exit 1; read it && exit 1; helper";
    machine.program("bin/claude", script);
    machine.program("bin/helper", "echo '2.1.5 (Claude Code)'");
    machine.program("bin/claude-acp", "echo 0.12.0");
    machine.program("bin/codex", "echo codex-cli 0.80.0-alpha.2");
    machine.program("plugin/bridge", "echo no; exit 1");
    let bridge = machine.at("plugin/bridge");
    let agents = [
        agent("claude", Some("claude-acp")),
        agent("codex", Some("codex-acp")),
        agent("missing", Some("claude-acp")),
        agent("opencode", None),
        agent(bridge.to_str().unwrap(), None),
    ];

    let news = machine.news(&agents);
    let LookNews::Path(path) = &news[0] else {
        panic!("{news:?}");
    };
    let first = std::env::split_paths(&path.folders).next();
    assert_eq!((first, &path.problem), (Some(machine.at("bin")), &None));
    // That they are there is told of all before anybody was asked.
    let asking = |it: &str| found(machine.at(it), Version::Asking);
    let expected = InstalledAgent {
        command: asking("bin/claude"),
        adapter: Some(asking("bin/claude-acp")),
    };
    assert_eq!(news[1], LookNews::Agent(0, expected));
    let indexes = news[1..=5].iter().map(|it| match it {
        LookNews::Agent(index, _) => *index,
        LookNews::Path(_) => panic!("told twice"),
    });
    assert_eq!(indexes.collect::<Vec<_>>(), [0, 1, 2, 3, 4]);

    let adapter = found(machine.at("bin/claude-acp"), known("0.12.0"));
    let expected = [
        (
            found(machine.at("bin/claude"), known("2.1.5")),
            Some(adapter.clone()),
        ),
        (
            found(machine.at("bin/codex"), known("0.80.0-alpha.2")),
            Some(Installed::NotFound),
        ),
        (Installed::NotFound, Some(adapter)),
        (Installed::NotFound, None),
        (found(bridge, Version::Unknown), None),
    ];
    let expected = expected.map(|(command, adapter)| InstalledAgent { command, adapter });
    assert_eq!(machine.look(&agents), expected);
}

#[test]
fn a_program_that_is_not_to_be_asked_is_found_and_not_run() {
    let machine = Machine::new("not-asked");
    machine.program("bin/one", "echo 1.0.0; echo run > \"${0%/*}/run\"");
    let mut agent = agent("one", Some("one"));
    agent.ask_versions = false;
    let one = found(machine.at("bin/one"), Version::NotAsked);
    let expected = InstalledAgent {
        command: one.clone(),
        adapter: Some(one),
    };
    assert_eq!(machine.look(&[agent]), [expected]);
    assert!(!machine.at("bin/run").exists());
}

#[test]
fn looking_again_finds_what_was_installed_meanwhile_also_in_a_new_folder() {
    let machine = Machine::new("again");
    let agents = [agent("one", None), agent("two", None)];
    let paths = |machine: &Machine| {
        let found = machine.look(&agents).into_iter();
        let paths = found.map(|it| it.command.path().map(Path::to_path_buf));
        paths.collect::<Vec<_>>()
    };
    assert_eq!(paths(&machine), [None, None]);
    machine.program("bin/one", "echo 1.0.0");
    machine.program("new/two", "echo 1.0.0");
    assert_eq!(paths(&machine), [Some(machine.at("bin/one")), None]);
    machine.set_path(&["new", "bin"]);
    let both = ["bin/one", "new/two"].map(|it| Some(machine.at(it)));
    assert_eq!(paths(&machine), both);
    fs::remove_file(machine.at("bin/one")).unwrap();
    assert_eq!(paths(&machine), [None, Some(machine.at("new/two"))]);
}

#[test]
fn only_a_few_are_asked_at_once_and_none_twice() {
    let machine = Machine::new("many");
    fs::create_dir_all(machine.at("running")).unwrap();
    // Each says how many run with it, and is there a moment.
    let script = "cd \"${0%/*}/../running\"; touch $$; ls | wc -l >> ../seen; sleep 0.1; \
                  rm $$; echo 1.2.3";
    let names: Vec<_> = (0..12).map(|it| format!("tool-{it}")).collect();
    for name in &names {
        machine.program(&format!("bin/{name}"), script);
    }
    let agents: Vec<_> = names.iter().map(|name| agent(name, None)).collect();
    let all = machine.look(&agents);
    assert!(all.iter().all(|it| it.command.version() == Some("1.2.3")));
    let seen = fs::read_to_string(machine.at("seen")).unwrap();
    let seen: Vec<usize> = seen.lines().map(|it| it.trim().parse().unwrap()).collect();
    assert_eq!(seen.len(), 12);
    assert!(seen.iter().all(|running| *running <= 4), "{seen:?}");
}

#[test]
fn one_that_never_ends_asks_or_prints_without_end_does_not_keep_the_others() {
    let machine = Machine::new("odd");
    machine.program(
        "bin/asks",
        "echo 'Your name?'; read it </dev/tty; echo $it 1.2.3",
    );
    machine.program("bin/prints", "while :; do echo again; done");
    machine.program("bin/hangs", "sleep 100");
    machine.program("bin/says", "echo 1.2.3; sleep 100");
    machine.program("bin/fine", "echo 4.5.6");
    let names = ["asks", "prints", "hangs", "says", "fine"];
    let agents = names.map(|name| agent(name, None));
    let mut search = machine.search();
    // Enough for those that say it to do so.
    search.version_time = Duration::from_secs(3);
    let started = Instant::now();
    let all = at_the_end(&machine.news_of(&search, &agents), agents.len());
    assert!(started.elapsed() < Duration::from_secs(60));
    let versions = all.iter().map(|it| it.command.version());
    let versions: Vec<_> = versions.collect();
    // The one that asks has nobody to ask, and goes on without an answer.
    assert_eq!(
        versions,
        [Some("1.2.3"), None, None, Some("1.2.3"), Some("4.5.6")]
    );
}
