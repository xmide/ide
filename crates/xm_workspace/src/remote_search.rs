//! Find in Files in a folder of another machine.
//!
//! Reading every file over the connection to look in it would take minutes
//! (decision-54). The other machine finds the files that may match, with what it has, and
//! the IDE reads only those and looks in them as it does in the files of this machine
//! ([`TextSearch::start_in`](xm_project::TextSearch::start_in)): the results are its own.
//!
//! With `rg` there, any query: it walks the folder and reads patterns as the IDE does.
//! Without it, `grep -F` in the files git lists (or `find`), which is sure only for text
//! as it is typed with Match Case on; anything else is said to be not available.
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
use xm_project::{Candidates, Files, SearchQuery};

use crate::Workspace;
use crate::remote_index::MOST_BYTES;

/// How the script ends where the query needs `rg` and there is none.
const NEEDS_RG: i32 = 3;

/// What `sh` runs there, in the folder: `$1` is whether grep will do, `$2` what is
/// searched for, and the rest the options of rg. It says first which of the two answers.
const SCRIPT: &str = r#"can=$1 text=$2
shift 2
if command -v rg >/dev/null 2>&1; then
  printf 'rg\0'
  exec rg "$@" -e "$text" -- .
fi
[ "$can" = grep ] || exit 3
printf 'grep\n'
{ git ls-files -z --cached --others --exclude-standard 2>/dev/null ||
  find . -name .git -prune -o -type f -print0; } |
  LC_ALL=C xargs -0 grep -l -F -e "$text" --
exit 0
"#;

/// The options of rg that make it look where the IDE looks on this machine: every file
/// that is not ignored, hidden ones too, whatever is in them, and patterns as large.
const RG: [&str; 10] = [
    "--no-config",
    "-l",
    "-0",
    "-a",
    "--hidden",
    "--no-require-git",
    "--glob",
    "!.git",
    "--regex-size-limit",
    "16M",
];

/// What finds, on the machine of `programs`, the files under `root` that may match
/// `query`. `machine` is how the user names it, for what they are told.
pub(crate) fn candidates_there(
    programs: Arc<dyn Programs>,
    root: PathBuf,
    query: &SearchQuery,
    machine: String,
) -> Candidates {
    let text = query.text.clone();
    let lines = text.contains(['\n', '\r']);
    let grep = !query.regex && query.match_case;
    let mut args = vec!["-c".to_owned(), SCRIPT.to_owned(), "sh".to_owned()];
    args.push(if grep { "grep" } else { "rg" }.to_owned());
    args.push(text);
    args.extend(RG.map(str::to_owned));
    if !query.match_case {
        args.push("-i".to_owned());
    }
    if !query.regex {
        args.push("-F".to_owned());
    }
    let literal = !query.regex;
    Box::new(move |cancelled| {
        // Nothing matches across lines, and both programs would read it otherwise.
        if literal && lines {
            return Ok(Vec::new());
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
            let mut answered = Vec::new();
            let _ = stdout.read_to_end(&mut answered);
            let _ = sender.send(answered);
        });
        let answered = loop {
            match answer.recv_timeout(Duration::from_millis(50)) {
                Ok(answered) => break answered,
                Err(mpsc::RecvTimeoutError::Disconnected) => break Vec::new(),
                Err(mpsc::RecvTimeoutError::Timeout) if cancelled.load(Ordering::Acquire) => {
                    // Nobody wants it any more: it is ended there too.
                    program.set_stopping();
                    program.kill();
                    return Ok(Vec::new());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        };
        let exit = program.wait_for_exit();
        if exit.code == Some(NEEDS_RG) {
            return Err(format!(
                "Without rg (ripgrep) on {machine}, only text as it is typed, with Match Case \
                 on, can be searched for there."
            ));
        }
        let names = if let Some(names) = answered.strip_prefix(b"rg\0") {
            names.split(|byte| *byte == 0).collect::<Vec<_>>()
        } else if let Some(names) = answered.strip_prefix(b"grep\n") {
            names.split(|byte| *byte == b'\n').collect()
        } else {
            Vec::new()
        };
        let names = names.into_iter().filter(|name| !name.is_empty());
        let names = names.filter_map(|name| std::str::from_utf8(name).ok());
        let names: Vec<_> = names
            .map(|name| name.trim_start_matches("./").to_owned())
            .collect();
        // 0 and 1 are found and not found; xargs has its own for a grep that found none.
        // Anything else with nothing found is why it was not searched, not "no results".
        let failed = !matches!(exit.code, Some(0 | 1 | 123));
        if names.is_empty() && failed {
            let said = said.lock().unwrap_or_else(PoisonError::into_inner);
            return Err(match said.trim() {
                "" => format!("The search on {machine} {exit}."),
                said => format!("The search on {machine} failed: {said}"),
            });
        }
        Ok(names)
    })
}

/// Where a search looks for its files, in a window on another machine.
pub(crate) type SearchThere = (Arc<dyn Files>, Candidates);

impl Workspace {
    /// How Find in Files looks for `query` in this window: `None` in the files of this
    /// machine, by walking them; on another machine through its files and what finds
    /// the candidates there; or why it cannot.
    pub(crate) fn search_there(&self, query: &SearchQuery) -> Result<Option<SearchThere>, String> {
        let (Some(machine), Some(project)) = (self.machine(), &self.project) else {
            return Ok(None);
        };
        if let Some(why) = self.not_connected() {
            return Err(why);
        }
        let Some(connection) = &self.remote_connection else {
            return Err(format!(
                "Find in Files is not available for a folder on {machine}: its files are \
                 read and written, but nothing can be run there to search them."
            ));
        };
        let root = project.entry(project.root()).path().to_path_buf();
        let candidates = candidates_there(connection.programs(), root, query, machine.to_owned());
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

    /// What a search finds with the candidates of the script, run on this machine, and
    /// what a walk of the same folder finds.
    fn both(
        root: &std::path::Path,
        query: &SearchQuery,
    ) -> (Result<Vec<FileMatches>, String>, Vec<FileMatches>) {
        let scope = SearchScope::default();
        let walked = TextSearch::start(root, query, &scope, HashMap::new()).unwrap();
        let programs = Arc::new(LocalPrograms);
        let candidates = candidates_there(programs, root.to_path_buf(), query, "there".into());
        let files = Arc::new(LocalFiles);
        let mut search =
            TextSearch::start_in(root, query, &scope, HashMap::new(), files, candidates).unwrap();
        let found: Vec<_> = search.by_ref().collect();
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
            ("target/out.rs", "foo\n"),
            (".gitignore", "target/\n"),
        ];
        for (name, text) in files {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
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
        assert_eq!(walked.len(), 2);
        assert_eq!(found.unwrap()[1].path, "src/-n");

        // Anything else: the same with rg, and said to need it without.
        for query in [query("foo", false, false), query("f[o]+\\b", true, true)] {
            let (found, walked) = both(&root, &query);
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
            "x".into(),
        );
        assert_eq!(
            slow(&AtomicBool::new(true)).map(|it| it.len() <= 2),
            Ok(true)
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
