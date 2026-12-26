//! Where the programs of the user are: the `PATH` of their shell, and looking in it.
//!
//! An app opened from the Dock has a `PATH` with the folders of the system only. The user's
//! is made by the files their shell reads when it starts, in the language of that shell, so
//! the one way to know it is to start the shell and ask ([`UserShell::search_path`],
//! decision-124). That runs what those files say, as a new terminal does, and takes as long.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::{Ended, platform, run_briefly, token};

/// How long a shell has to start and to say its `PATH`. Some take seconds.
const SHELL_TIME: Duration = Duration::from_secs(10);

/// How much a shell may print meanwhile: a greeting, and its `PATH`.
const SHELL_PRINTS: usize = 1024 * 1024;

/// The shell of the user, to ask it things.
#[derive(Clone, Debug)]
pub struct UserShell {
    /// `None` on a system where it is not asked.
    program: Option<OsString>,
    time: Duration,
    /// What is in its environment besides that of the IDE: for tests.
    env: Vec<(String, OsString)>,
}

/// Where programs are looked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchPath {
    /// The folders, as in `PATH`. A program that is found here is started with this as its
    /// `PATH`: what it runs itself (the `node` of a script) may be nowhere else.
    pub folders: OsString,
    /// What is wrong with the user's shell, for the user, if it did not say the `PATH` it has
    /// in a terminal. The folders are then those it has without the file that only an
    /// interactive shell reads, or else those of the IDE's own `PATH`: some may be missing.
    pub problem: Option<String>,
}

impl Default for UserShell {
    /// The shell that terminals start.
    fn default() -> Self {
        Self {
            program: platform::user_shell(),
            time: SHELL_TIME,
            env: Vec::new(),
        }
    }
}

impl UserShell {
    /// The shell `program`, given `time` to answer. For tests, with a shell of their own.
    pub fn new(program: impl Into<OsString>, time: Duration) -> Self {
        Self {
            program: Some(program.into()),
            time,
            env: Vec::new(),
        }
    }

    /// The `PATH` the shell has when a terminal is opened now. It is started for it, which may
    /// take a second, and is ended after some if it does not answer: not for the UI thread.
    ///
    /// It is started as a login shell that is interactive, as many tools add themselves to
    /// the `PATH` in a file that only such a one reads. One that does not answer so, as when
    /// that file starts another program, is started once more without that file. When it does
    /// not answer either, the `PATH` of the IDE is what is left. Both are told with the reason.
    pub fn search_path(&self) -> SearchPath {
        let own = || std::env::var_os("PATH").unwrap_or_default();
        let (folders, problem) = match &self.program {
            None => (own(), None),
            Some(program) => match self.ask(program, true) {
                Ok(folders) => (folders, None),
                Err(why) => (
                    self.ask(program, false).unwrap_or_else(|_| own()),
                    Some(format!("{} {why}", program.to_string_lossy())),
                ),
            },
        };
        SearchPath { folders, problem }
    }

    /// The program and arguments that run `line` in this shell on a terminal, as if the user had
    /// typed it in a new one. `None` on a system where there is none, or if its path is not
    /// Unicode.
    pub fn command(&self, line: &str) -> Option<(String, Vec<String>)> {
        let program = self.program.clone()?.into_string().ok()?;
        let command = platform::login_shell(program.as_ref(), line, true);
        let args = command.get_args().map(|it| it.to_str().map(str::to_owned));
        let args = args.collect::<Option<_>>()?;
        Some((program, args))
    }

    /// Has the shell print its `PATH`, between two marks, as the files it reads may print too.
    fn ask(&self, program: &OsStr, interactive: bool) -> Result<OsString, String> {
        let mark = format!("xmide-{}", token());
        // Only words and a text in single quotes, which mean the same in every shell, fish
        // too. What a shell calls PATH is a list in some: in the environment of what it
        // starts it is the same for all.
        let line = format!("/bin/sh -c 'printf %s%s%s {mark} \"$PATH\" {mark}'");
        let mut command = platform::login_shell(program, &line, interactive);
        // By these the files of macOS know a tab of Terminal, and keep its session: this is none.
        command
            .env_remove("TERM_PROGRAM")
            .env_remove("TERM_SESSION_ID");
        command.envs(self.env.iter().map(|(name, value)| (name, value)));
        if let Some(home) = std::env::home_dir().filter(|home| home.is_dir()) {
            command.current_dir(home);
        }
        let printed = run_briefly(command, self.time, SHELL_PRINTS)
            .map_err(|error| format!("cannot be started: {error}"))?;
        // It is there also if the shell did not end after it.
        match between(&printed.stdout, mark.as_bytes()) {
            Some([]) => Err("has an empty PATH".into()),
            Some(path) => Ok(platform::os_string(path)),
            None => Err(match printed.ended {
                Ended::TooLong => "did not say its PATH in time".into(),
                Ended::TooMuch => "printed too much as it started".into(),
                Ended::Itself(_) => "ended without saying its PATH".into(),
            }),
        }
    }
}

/// What is in `text` between the first two `mark`s.
fn between<'a>(text: &'a [u8], mark: &[u8]) -> Option<&'a [u8]> {
    let after = |text: &'a [u8]| {
        let at = text.windows(mark.len()).position(|it| it == mark)?;
        Some((&text[..at], &text[at + mark.len()..]))
    };
    let (_, rest) = after(text)?;
    after(rest).map(|(path, _)| path)
}

/// The path of `program`: itself if it is a path, or the first one of that name in `folders`,
/// which are as in `PATH`. `None` if there is no program there.
///
/// Only the whole path of a folder counts: one that starts where the IDE happens to run
/// could be of the project that is open. A path is given as it is found, and not where a link
/// leads: that changes when the program is updated.
pub fn find_program(program: &Path, folders: &OsStr) -> Option<PathBuf> {
    if program.components().count() > 1 {
        let is_there = program.is_absolute() && platform::is_program(program);
        return is_there.then(|| program.to_path_buf());
    }
    std::env::split_paths(folders)
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(program))
        .find(|path| platform::is_program(path))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Instant;

    /// More than any shell here takes.
    const LONG: Duration = Duration::from_secs(60);

    /// An empty folder for the test called `name`.
    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("xm-path-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn write_program(path: &Path, script: &str) {
        fs::write(path, script).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A shell that is the script `script`.
    fn scripted(folder: &Path, script: &str, time: Duration) -> UserShell {
        let shell = folder.join("shell");
        write_program(&shell, &format!("#!/bin/sh\n{script}\n"));
        UserShell::new(shell, time)
    }

    fn folders(path: &SearchPath) -> Vec<PathBuf> {
        std::env::split_paths(&path.folders).collect()
    }

    #[test]
    fn the_shells_of_this_machine_say_the_path_their_files_make() {
        let home = folder("shells");
        // Each prints things and reads something, as some do.
        let of_sh = |name: &str| {
            format!("echo hello; read it; export PATH=\"/from/{name}:/with space:$PATH\"\n")
        };
        for file in [".zprofile", ".zshrc", ".bash_profile", ".profile"] {
            fs::write(home.join(file), of_sh(file)).unwrap();
        }
        for file in [".tcshrc", ".login"] {
            let line = format!("echo hello\nsetenv PATH \"/from/{file}:${{PATH}}\"\n");
            fs::write(home.join(file), line).unwrap();
        }
        let fish = home.join("fish");
        fs::create_dir_all(&fish).unwrap();
        let line = "echo hello\nset -gx PATH /from/fish '/with space' $PATH\n";
        fs::write(fish.join("config.fish"), line).unwrap();

        let mut asked = 0;
        for (names, expected) in [
            (&["zsh"][..], &["/from/.zshrc", "/from/.zprofile"][..]),
            (&["bash"], &["/from/.bash_profile"]),
            (&["dash", "ksh", "sh"], &["/from/.profile"]),
            (&["tcsh", "csh"], &["/from/.login", "/from/.tcshrc"]),
            (&["fish"], &["/from/fish"]),
        ] {
            for name in names {
                // Those there are: none but `sh` is on every machine.
                let system = OsStr::new("/bin:/usr/bin:/usr/local/bin:/opt/homebrew/bin");
                let Some(program) = find_program(Path::new(name), system) else {
                    continue;
                };
                let mut shell = UserShell::new(program, LONG);
                for variable in ["HOME", "ZDOTDIR", "XDG_CONFIG_HOME", "XDG_DATA_HOME"] {
                    shell.env.push((variable.into(), home.clone().into()));
                }
                // A file of the user's that `sh` and `ksh` read.
                shell.env.push(("ENV".into(), OsString::new()));
                let path = shell.search_path();
                assert_eq!(path.problem, None, "{name}");
                let made = folders(&path).into_iter();
                let made: Vec<_> = made.filter(|it| it.starts_with("/from")).collect();
                assert_eq!(made, expected.iter().map(PathBuf::from).collect::<Vec<_>>());
                // A line runs in it as it is, and how it ends is known.
                let (program, args) = shell.command("echo 'a  b' && exit 3").unwrap();
                let mut line = std::process::Command::new(program);
                line.args(args)
                    .envs(shell.env.iter().map(|(it, value)| (it, value)));
                let ran = line.stdin(std::process::Stdio::null()).output().unwrap();
                let printed = String::from_utf8_lossy(&ran.stdout);
                assert!(printed.ends_with("a  b\n"), "{name}: {printed}");
                assert_eq!(ran.status.code(), Some(3), "{name}");
                asked += 1;
            }
        }
        assert!(asked > 0);
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_shell_that_answers_only_without_its_interactive_file_is_asked_so() {
        let folder = folder("twice");
        // As when that file ends in `exec` of another program.
        let script = "case \"$*\" in *-i*) echo other; exit;; esac; PATH=/plain:$PATH; \
                      while [ \"$1\" != -c ]; do shift; done; eval \"$2\"";
        let path = scripted(&folder, script, LONG).search_path();
        assert_eq!(folders(&path)[0], Path::new("/plain"));
        // What that file adds is missing, and it is said why.
        let problem = path.problem.unwrap();
        assert!(
            problem.contains("ended without saying its PATH"),
            "{problem}"
        );
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_shell_that_does_not_answer_leaves_the_path_of_the_ide_and_a_reason() {
        let folder = folder("silent");
        let own = std::env::var_os("PATH").unwrap();
        let started = Instant::now();
        let short = Duration::from_millis(300);
        for (script, time, reason) in [
            (
                "echo hello; sleep 100",
                short,
                "did not say its PATH in time",
            ),
            ("while :; do echo hello; done", LONG, "printed too much"),
            ("echo hello; exit 1", LONG, "ended without saying its PATH"),
            ("PATH=; eval \"$4\"", LONG, "has an empty PATH"),
        ] {
            let path = scripted(&folder, script, time).search_path();
            assert_eq!(path.folders, own);
            let problem = path.problem.unwrap();
            assert!(problem.contains(reason), "{problem}");
        }
        let none = UserShell::new("/no/such/shell", LONG).search_path();
        assert!(none.problem.unwrap().contains("cannot be started"));
        assert!(started.elapsed() < Duration::from_secs(30));

        // It said it, and did not end.
        let said = scripted(&folder, "PATH=/said; eval \"$4\"; /bin/sleep 100", short);
        let path = said.search_path();
        assert_eq!((path.folders, path.problem), ("/said".into(), None));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_program_is_the_first_of_its_name_that_can_be_run() {
        let folder = folder("find");
        let [first, second, third] = ["first", "second", "third"].map(|it| folder.join(it));
        for folder in [&first, &second, &third] {
            fs::create_dir_all(folder).unwrap();
        }
        // A file that cannot be run, and a folder, are not it.
        fs::write(first.join("tool"), "").unwrap();
        fs::create_dir(first.join("other")).unwrap();
        write_program(&second.join("tool"), "#!/bin/sh\n");
        write_program(&third.join("tool"), "#!/bin/sh\n");
        std::os::unix::fs::symlink(third.join("tool"), third.join("other")).unwrap();
        let path = std::env::join_paths([&first, &folder.join("none"), &second, &third]).unwrap();

        let find = |name: &Path| find_program(name, &path);
        assert_eq!(find(Path::new("tool")), Some(second.join("tool")));
        assert_eq!(find(Path::new("other")), Some(third.join("other")));
        assert_eq!(find(Path::new("missing")), None);
        // A path is that one or none.
        assert_eq!(find(&third.join("tool")), Some(third.join("tool")));
        assert_eq!(find(&first.join("tool")), None);
        assert_eq!(find(Path::new("second/tool")), None);
        // Nor is it looked for where the IDE runs.
        let here = OsStr::new(":.:src");
        assert_eq!(find_program(Path::new("lib.rs"), here), None);
        fs::remove_dir_all(&folder).unwrap();
    }
}
