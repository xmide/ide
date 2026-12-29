//! Find in Files in a folder of another machine.
//!
//! Reading every file over the connection to look in it would take minutes
//! (decision-54). The other machine finds the files that may match, with what it has, and
//! the IDE reads only those and looks in them as it does in the files of this machine
//! ([`TextSearch::start_in`](xm_project::TextSearch::start_in)): the results are its own.
//! Each file is read as soon as it is named, so the first results do not wait for a
//! large file elsewhere in the folder: the programs are told to print each name at once
//! (a grep that cannot, as the one of busybox, names its files when it has read them all).
//!
//! With `rg` there, any query: it walks the folder and reads patterns as the IDE does.
//! It passes over links, which the IDE does not when they are to files: those are found
//! apart and given to it by name. Only files and links to files are read, by either:
//! a link to a device or a pipe would never end. Without `rg`, `grep` in the files git lists (or
//! `find`), which is sure only for text as it is typed: as it is with Match Case on,
//! and with it off as a pattern of its own letters in both cases, if they are all ASCII
//! ([`either_case`]). Anything else is said to be not available.
//!
//! With the files git ignores, `find` lists them for grep, with git or without, and rg goes by no
//! ignore file. What a build made can be very large: files that the IDE would not read
//! ([`MAX_FILE_SIZE`]) are not read there either.
//!
//! It runs as a program of that machine, in the folder: what is searched for is an
//! argument of its own, never part of a command, and stopping it ends it there.

use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use xm_process::Programs;
use xm_project::{Candidates, Files, MAX_FILE_SIZE, SearchQuery};

use crate::Workspace;
use crate::remote::Remote;
use crate::remote_index::MOST_BYTES;

/// How the script ends where the query needs `rg` and there is none.
const NEEDS_RG: i32 = 3;

/// What `sh` runs there, in the folder: `$1` is how grep can do it (`grep` as text,
/// `egrep` as a pattern, anything else not at all), `$2` what is searched for, `$3`
/// what grep is given for it, `$4` the options of rg that are of the query, `$5` how many bytes a
/// file has to be under if those that git ignores are searched too, and nothing if not, and the
/// rest all the options of rg. It prints the files, one on each line: a name with a line break in
/// it is not found.
const SCRIPT: &str = r#"can=$1 text=$2 pattern=$3 flags=$4 under=$5
shift 5
list() {
  [ -z "$under" ] && git ls-files -z --cached --others --exclude-standard 2>/dev/null ||
    find . -name .git -prune -o '(' -type f ${under:+-size "-${under}c"} -o -type l ')' -print0
}
if command -v rg >/dev/null 2>&1; then
  rg "$@" -e "$text" -- .
  code=$?
  list | XM_TEXT=$text XM_FLAGS=$flags xargs -0 sh -c '
    for it; do
      [ -L "$it" ] && [ -f "$it" ] &&
        rg --no-config -l -a --regex-size-limit 16M $XM_FLAGS -e "$XM_TEXT" -- "$it"
    done
    exit 0' sh
  exit $code
fi
case $can in
  grep) how=-F ;;
  egrep) how=-E ;;
  *) exit 3 ;;
esac
at_once=
grep --line-buffered -q x /dev/null 2>/dev/null
[ $? -lt 2 ] && at_once=--line-buffered
list | xargs -0 sh -c 'for it; do [ -f "$it" ] && printf "%s\0" "$it"; done; exit 0' sh |
  LC_ALL=C xargs -0 grep -l $at_once $how -e "$pattern" --
exit 0
"#;

/// A pattern for `grep -E` that finds `text` whatever the case of its letters, as the
/// IDE does when Match Case is off: each letter in both cases, and with the two that
/// are letters of ASCII in another case only (the Kelvin sign, the long s). `None` if
/// `text` is not all ASCII: how grep would take the others depends on the machine.
fn either_case(text: &str) -> Option<String> {
    if !text.is_ascii() {
        return None;
    }
    let mut pattern = String::new();
    for letter in text.chars() {
        let (lower, upper) = (letter.to_ascii_lowercase(), letter.to_ascii_uppercase());
        match lower {
            'k' => pattern.push_str("(k|K|\u{212a})"),
            's' => pattern.push_str("(s|S|\u{17f})"),
            _ if lower != upper => pattern.extend(['[', lower, upper, ']']),
            _ if r"\.[]()*+?{}|^$".contains(letter) => pattern.extend(['\\', letter]),
            _ => pattern.push(letter),
        }
    }
    Some(pattern)
}

/// The options of rg that make it look where the IDE looks on this machine: every file
/// that is not ignored, hidden ones too, whatever is in them, and patterns as large. Each
/// name is printed when its file is found, not when there are enough to fill a buffer.
const RG: [&str; 10] = [
    "--no-config",
    "-l",
    "--line-buffered",
    "-a",
    "--hidden",
    "--no-require-git",
    "--glob",
    "!.git",
    "--regex-size-limit",
    "16M",
];

/// What finds, on the machine of `programs`, the files under `root` that may match
/// `query`, also among those git ignores if `include_ignored`. `machine` is how the user names it,
/// for what they are told.
pub(crate) fn candidates_there(
    programs: Arc<dyn Programs>,
    root: PathBuf,
    query: &SearchQuery,
    include_ignored: bool,
    machine: String,
) -> Candidates {
    let text = query.text.clone();
    let lines = text.contains(['\n', '\r']);
    let (can, pattern) = match (query.regex, query.match_case) {
        (false, true) => ("grep", text.clone()),
        (false, false) => match either_case(&text) {
            Some(pattern) => ("egrep", pattern),
            None => ("rg", String::new()),
        },
        (true, _) => ("rg", String::new()),
    };
    let ignore_case = (!query.match_case).then_some("-i");
    let as_typed = (!query.regex).then_some("-F");
    let flags: Vec<_> = ignore_case.into_iter().chain(as_typed).collect();
    let mut args = vec!["-c".to_owned(), SCRIPT.to_owned(), "sh".to_owned()];
    let under = include_ignored.then(|| (MAX_FILE_SIZE + 1).to_string());
    args.extend([can.to_owned(), text, pattern, flags.join(" ")]);
    args.push(under.unwrap_or_default());
    args.extend(RG.map(str::to_owned));
    if include_ignored {
        let most = MAX_FILE_SIZE.to_string();
        args.extend(["--no-ignore".to_owned(), "--max-filesize".to_owned(), most]);
    }
    args.extend(flags.into_iter().map(str::to_owned));
    let literal = !query.regex;
    Box::new(move |cancelled, look| {
        // Nothing matches across lines, and both programs would read it otherwise.
        if literal && lines {
            return Ok(());
        }
        let started = programs.start("sh", &args, &[], &root);
        let (program, pipes) = started.map_err(|error| error.to_string())?;
        drop(pipes.stdin);
        let said = Arc::new(Mutex::new(String::new()));
        let (errors, stderr, reader) = (said.clone(), pipes.stderr, program.clone());
        thread::spawn(move || {
            let keep = |text: String| {
                errors
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push_str(&text)
            };
            reader.read_stderr(stderr, keep);
        });
        let (sender, answer) = mpsc::channel();
        let mut stdout = pipes.stdout.take(MOST_BYTES as u64);
        thread::spawn(move || {
            let mut bytes = [0; 8192];
            while let Ok(count @ 1..) = stdout.read(&mut bytes) {
                if sender.send(bytes[..count].to_vec()).is_err() {
                    break;
                }
            }
        });
        // The names, as they are printed; `rest` is the start of one that is not whole.
        let (mut rest, mut any) = (Vec::new(), false);
        loop {
            if cancelled.load(Ordering::Acquire) {
                // Nobody wants it any more: it is ended there too.
                program.set_stopping();
                program.kill();
                return Ok(());
            }
            match answer.recv_timeout(Duration::from_millis(50)) {
                Ok(bytes) => rest.extend(bytes),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
            }
            while let Some(end) = rest.iter().position(|byte| *byte == b'\n') {
                let name: Vec<u8> = rest.drain(..=end).take(end).collect();
                if let Ok(name) = String::from_utf8(name)
                    && !name.is_empty()
                {
                    any = true;
                    look(name.trim_start_matches("./").to_owned());
                }
            }
        }
        let exit = program.wait_for_exit();
        if exit.code == Some(NEEDS_RG) {
            return Err(format!(
                "Without rg (ripgrep) on {machine}, only text as it is typed can be searched \
                 for there, and with Match Case off only if all of it is plain ASCII."
            ));
        }
        // 0 and 1 are found and not found; xargs has its own for a grep that found none.
        // Anything else with nothing found is why it was not searched, not "no results".
        let failed = !matches!(exit.code, Some(0 | 1 | 123));
        if !any && failed {
            let said = said.lock().unwrap_or_else(PoisonError::into_inner);
            return Err(match said.trim() {
                "" => format!("The search on {machine} {exit}."),
                said => format!("The search on {machine} failed: {said}"),
            });
        }
        Ok(())
    })
}

/// Where a search looks for its files, in a window on another machine.
pub(crate) type SearchThere = (Arc<dyn Files>, Candidates);

impl Workspace {
    /// How Find in Files looks for `query` in this window, in the files git ignores too if
    /// `include_ignored`: `None` in the files of this machine, by walking them; on another machine
    /// through its files and what finds the candidates there; or why it cannot.
    pub(crate) fn search_there(
        &self,
        query: &SearchQuery,
        include_ignored: bool,
    ) -> Result<Option<SearchThere>, String> {
        let (Some(machine), Some(project)) = (self.machine(), &self.project) else {
            return Ok(None);
        };
        if let Some(why) = self.not_connected() {
            return Err(why);
        }
        let programs = self.remote_connection.as_ref().and_then(Remote::programs);
        let Some(programs) = programs else {
            return Err(format!(
                "Find in Files is not available for a folder on {machine}: its files are \
                 read and written, but nothing can be run there to search them."
            ));
        };
        let root = project.entry(project.root()).path().to_path_buf();
        let candidates =
            candidates_there(programs, root, query, include_ignored, machine.to_owned());
        Ok(Some((self.files(), candidates)))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::AtomicBool;

    use xm_process::LocalPrograms;
    use xm_project::{FileMatches, LocalFiles, SearchScope, TextSearch};

    use super::*;

    /// The programs of this machine as one without rg has them: `PATH` is a folder with
    /// links to the few the script needs.
    struct WithoutRg(PathBuf);

    impl WithoutRg {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("xmide-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).unwrap();
            for program in ["sh", "grep", "find", "xargs", "git", "sleep"] {
                let places = ["/bin", "/usr/bin"].map(|place| PathBuf::from(place).join(program));
                if let Some(place) = places.iter().find(|place| place.is_file()) {
                    std::os::unix::fs::symlink(place, folder.join(program)).unwrap();
                }
            }
            Self(folder)
        }
    }

    impl Programs for WithoutRg {
        fn start(
            &self,
            program: &str,
            args: &[String],
            _: &[(String, String)],
            folder: &std::path::Path,
        ) -> Result<(xm_process::Program, xm_process::Pipes), xm_process::StartError> {
            let path = ("PATH".to_owned(), self.0.display().to_string());
            LocalPrograms.start(program, args, &[path], folder)
        }
    }

    /// What a search finds with the candidates of the script, run on this machine, and
    /// what a walk of the same folder finds.
    fn both(
        root: &std::path::Path,
        query: &SearchQuery,
    ) -> (Result<Vec<FileMatches>, String>, Vec<FileMatches>) {
        both_with(Arc::new(LocalPrograms), root, query, false)
    }

    fn both_with(
        programs: Arc<dyn Programs>,
        root: &std::path::Path,
        query: &SearchQuery,
        include_ignored: bool,
    ) -> (Result<Vec<FileMatches>, String>, Vec<FileMatches>) {
        let scope = SearchScope {
            include_ignored,
            ..SearchScope::default()
        };
        let walked = TextSearch::start(root, query, &scope, HashMap::new()).unwrap();
        let root_there = root.to_path_buf();
        let candidates =
            candidates_there(programs, root_there, query, include_ignored, "there".into());
        let files = Arc::new(LocalFiles);
        let mut search =
            TextSearch::start_in(root, query, &scope, HashMap::new(), files, candidates).unwrap();
        let mut found: Vec<_> = search.by_ref().collect();
        found.sort_by(|a, b| xm_project::walk_order(&a.path, &b.path));
        (search.problem().map_or(Ok(found), Err), walked.collect())
    }

    #[test]
    fn the_candidates_of_the_other_machine_give_what_a_walk_gives() {
        let root = std::env::temp_dir().join(format!("xmide-there-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let files = [
            ("a.rs", "fn foo() {}\nlet Foo = foo_bar;\n"),
            ("src/-n", "foo -e\n"),
            ("src/b c.txt", "nothing\n$(touch made) `touch made`\n"),
            (".hidden/d.rs", "FOO\n"),
            ("src/units.txt", "300 \u{212a} and a long \u{17f}\n"),
            ("linked/e.rs", "foo in a folder that is linked to\n"),
            ("target/f.rs", "foo that is ignored and linked to\n"),
            ("target/out.rs", "foo\n"),
            (".gitignore", "target/\n"),
        ];
        for (name, text) in files {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        // Links: one to a file is searched, by its own name; one to a folder is not gone
        // into; one that is ignored, or leads nowhere, is not searched.
        let link = |to: &str, name: &str| {
            std::os::unix::fs::symlink(root.join(to), root.join(name)).unwrap();
        };
        link("a.rs", "src/link.rs");
        link("linked", "src/folder");
        link("target/f.rs", "target/link.rs");
        link("none", "src/broken.rs");
        let has = |program: &str| {
            let found = std::process::Command::new(program)
                .arg("--version")
                .output();
            found.is_ok_and(|it| it.status.success())
        };
        // What git ignores is left out by rg, and by git for grep.
        if !has("rg") && !(has("git") && has("grep")) {
            eprintln!("xm_workspace: the test is skipped: there is neither rg nor git and grep");
            return;
        }
        let _ = std::process::Command::new("git")
            .arg("init")
            .arg("-q")
            .arg(&root)
            .status();
        let query = |text: &str, regex: bool, match_case: bool| SearchQuery {
            text: text.into(),
            regex,
            match_case,
            whole_word: false,
        };
        // As typed with Match Case: with either program. What would be an option, or a
        // command, is text.
        for text in [
            "foo",
            "Foo",
            "-e",
            "$(touch made)",
            "`touch made`",
            "'",
            "a\nb",
            "none",
        ] {
            let (found, walked) = both(&root, &query(text, false, true));
            assert_eq!(found, Ok(walked), "{text}");
        }
        assert!(!root.join("made").exists());
        let (found, walked) = both(&root, &query("foo", false, true));
        let paths: Vec<_> = walked.iter().map(|it| it.path.as_str()).collect();
        let not_ignored = ["a.rs", "linked/e.rs", "src/-n", "src/link.rs"];
        assert_eq!(paths, not_ignored);
        assert_eq!(found, Ok(walked));

        // The same where there is no rg, and there also ignoring case: each letter in
        // both cases, with the two that have a third. Not what is not ASCII, nor patterns.
        let without = Arc::new(WithoutRg::new("there-path"));
        let asked = [
            ("foo", true),
            ("FOO", false),
            ("K", false),
            ("LONG S", false),
        ];
        let asked = asked
            .iter()
            .chain(&[("f.o", false), ("(touch", false), ("none", false)]);
        for (text, match_case) in asked {
            let (found, walked) = both_with(
                without.clone(),
                &root,
                &query(text, false, *match_case),
                false,
            );
            assert_eq!(found, Ok(walked), "{text}");
        }
        let (_, units) = both(&root, &query("k", false, false));
        assert!(units.iter().any(|it| it.path == "src/units.txt"));
        for query in [query("fo\u{f3}", false, false), query("f[o]+", true, true)] {
            let (found, _) = both_with(without.clone(), &root, &query, false);
            let why = found.unwrap_err();
            assert!(why.starts_with("Without rg (ripgrep) on there"), "{why}");
        }

        // With what git ignores, by a rule or by a file of rg's own: the same as a walk, with rg
        // and without. Never in a `.git`, and not in what is too large to be read here.
        for name in ["target/deep/.git/config", "target/deep/.g.rs", "made.txt"] {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "foo\n").unwrap();
        }
        std::fs::write(root.join(".ignore"), "made.txt\n").unwrap();
        let large = std::fs::File::create(root.join("target/large")).unwrap();
        std::io::Write::write_all(&mut &large, b"foo\n").unwrap();
        large.set_len(MAX_FILE_SIZE + 1).unwrap();
        let mut programs: Vec<Arc<dyn Programs>> = vec![without.clone()];
        if has("rg") {
            programs.push(Arc::new(LocalPrograms));
        }
        for programs in programs {
            let query = query("foo", false, true);
            let (found, walked) = both_with(programs.clone(), &root, &query, true);
            let ignored = walked.iter().map(|it| it.path.as_str());
            let ignored: Vec<_> = ignored.filter(|it| !not_ignored.contains(it)).collect();
            let expected = [
                "made.txt",
                "target/deep/.g.rs",
                "target/f.rs",
                "target/link.rs",
                "target/out.rs",
            ];
            assert_eq!(ignored, expected);
            assert_eq!(found, Ok(walked));
            let find = candidates_there(programs, root.clone(), &query, true, "x".into());
            let mut named = Vec::new();
            find(&AtomicBool::new(false), &mut |name| named.push(name)).unwrap();
            assert!(
                !named
                    .iter()
                    .any(|it| it.contains("large") || it.contains(".git/"))
            );
        }
        let _ = std::fs::remove_dir_all(&without.0);

        // Anything else: the same with rg, and said to need it without.
        for query in [query("foo", false, false), query("f[o]+\\b", true, true)] {
            let (found, walked) = both(&root, &query);
            assert!(!walked.is_empty());
            match has("rg") {
                true => assert_eq!(found, Ok(walked), "{query:?}"),
                false => assert!(
                    found
                        .unwrap_err()
                        .starts_with("Without rg (ripgrep) on there")
                ),
            }
        }

        // One that was cancelled finds nothing, and waits for nothing.
        let programs = Arc::new(LocalPrograms);
        let slow = candidates_there(
            programs,
            root.clone(),
            &query("foo", false, true),
            false,
            "x".into(),
        );
        let mut named = 0;
        assert_eq!(slow(&AtomicBool::new(true), &mut |_| named += 1), Ok(()));
        assert_eq!(named, 0);
        let _ = std::fs::remove_dir_all(&root);
    }
    #[test]
    fn a_file_is_looked_in_as_soon_as_the_other_machine_names_it() {
        let root = std::env::temp_dir().join(format!("xmide-as-found-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for name in ["a.txt", "b.txt"] {
            std::fs::write(root.join(name), "foo\n").unwrap();
        }
        // An rg that names one file and is long with the next: until `go` is there, or some
        // 30 seconds. The shell between would hide from it that the test ended.
        let programs = Arc::new(WithoutRg::new("as-found-path"));
        let rg = programs.0.join("rg");
        let slow = "#!/bin/sh\necho ./a.txt\n\
                    while [ ! -e go ] && [ $((i+=1)) -lt 600 ]; do sleep 0.05; done\n\
                    echo ./b.txt\n";
        std::fs::write(&rg, slow).unwrap();
        let run = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(&rg, run).unwrap();
        let query = SearchQuery {
            text: "foo".into(),
            match_case: true,
            ..SearchQuery::default()
        };
        let candidates =
            candidates_there(programs.clone(), root.clone(), &query, false, "x".into());
        let (scope, files) = (SearchScope::default(), Arc::new(LocalFiles));
        let search = TextSearch::start_in(&root, &query, &scope, HashMap::new(), files, candidates);
        let (sender, found) = mpsc::channel();
        thread::spawn(move || {
            for file in search.unwrap() {
                let _ = sender.send(file.path);
            }
        });
        // The first is a result while the program still runs.
        let wait = Duration::from_secs(20);
        assert_eq!(found.recv_timeout(wait).as_deref(), Ok("a.txt"));
        assert!(found.recv_timeout(Duration::from_millis(300)).is_err());
        std::fs::write(root.join("go"), "").unwrap();
        assert_eq!(found.recv_timeout(wait).as_deref(), Ok("b.txt"));
        assert!(found.recv_timeout(wait).is_err());
        let _ = std::fs::remove_dir_all(&programs.0);
        let _ = std::fs::remove_dir_all(&root);
    }
}
