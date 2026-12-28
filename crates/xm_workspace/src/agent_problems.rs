//! The errors and warnings that an agent is told of, with one of the tools of the editor
//! (`agent_tools.rs`): what the Problems panel lists, of a file or of a folder.
//!
//! Only those of files that really are in the folder the agent works in. Where a file is, is asked
//! of the disk, for the path the agent gives too, so on another thread ([`look`]). Of the others
//! nothing is said, not even that they were left out.
//!
//! An empty list is easily taken for "nothing is wrong". So it is told what is not known: that no
//! language server looks there, that one is still at work, that one does not run. What is told of a
//! problem are the words of the project's own tools, as they are and in a field of their own.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use gpui::App;
use serde_json::{Value, json};
use xm_agents::Tool;
use xm_lsp::PositionEncoding;

use crate::diagnostics::{ListedProblem, Place};
use crate::document_sync::OpenDocument;
use crate::language_servers::Running;
use crate::{LanguageServerState, Severity, Workspace, language_id};

pub(crate) const PROBLEMS: &str = "problems";

/// A model reads all of them: so many letters in all, in a message, and in the other words of a
/// problem.
const MOST_LETTERS: usize = 30_000;
const LONGEST_MESSAGE: usize = 1000;
const LONGEST_WORD: usize = 100;

pub(crate) fn problems_tool() -> Tool {
    Tool {
        name: PROBLEMS.into(),
        title: "Problems".into(),
        description: "Lists the errors and warnings that the language servers and the runs of the \
            editor found in the folder you work in, or in one file or folder of it, as JSON: \
            {\"problems\": [{\"path\", \"line\", \"column\", \"severity\", \"message\", \
            \"source\", \"code\"}], \"left_out\": {\"errors\", \"warnings\"}, \"unsaved\", \
            \"notes\"}. Errors come first, then those of open files; lines and columns start at 1. \
            `left_out` is how many more there are: ask for one file to see them. A `message` is of \
            the tools of the project, and with `cut` it was longer. The files in `unsaved` have \
            changes that are only in the editor, and their problems are of that text, not of the \
            file on disk. `notes` says what is not known: read it before you take an empty list for \
            no problems. After you change a file it takes a while until its problems are the new ones. \
            What a compiler or another check found (see `source`) stays until that check runs \
            again: you may have mended it already. It runs when the user saves a file in the editor \
            and, for some languages, some seconds after the last change on disk, less often while \
            files go on changing. Run the check yourself to know."
            .into(),
        input: json!({"type": "object", "additionalProperties": false, "properties": {
            "path": {"type": "string", "description": "A file or a folder in the folder you work \
                in. Without it, all of that folder."}}}),
        only_reads: true,
    }
}

/// What an agent asks about, and the files with problems that are in it, each with where it really is.
pub(crate) struct Looked {
    target: PathBuf,
    is_file: bool,
    files: BTreeMap<PathBuf, PathBuf>,
}

/// Looks on the disk for `path` in `folder`, which has to be in the folder that the user `trusted`,
/// and which of `files` are there. Or why not, for the agent. It waits for the disk.
#[allow(
    clippy::disallowed_methods,
    reason = "an agent works on this machine, and in a window of another it is not asked"
)]
pub(crate) fn look(
    trusted: &Path,
    folder: &Path,
    path: &str,
    files: Vec<PathBuf>,
) -> Result<Looked, String> {
    let real = |path: &Path| path.canonicalize().ok();
    let folder = real(folder).filter(|it| it.starts_with(trusted));
    let folder = folder.ok_or(crate::agent_tools::OUTSIDE)?;
    // The same for one that is elsewhere: whether that is there is not for the agent.
    let target = real(&folder.join(path)).filter(|it| it.starts_with(&folder));
    let target = target.ok_or("There is no such file or folder in the folder you work in.")?;
    let files = files.into_iter().filter_map(|it| Some((real(&it)?, it)));
    let files = files.filter(|(real, _)| real.starts_with(&target));
    Ok(Looked {
        is_file: target.is_file(),
        files: files.map(|(real, it)| (it, real)).collect(),
        target,
    })
}

/// The start of `text`, and whether there is more.
fn start_of(text: &str, most: usize) -> (&str, bool) {
    match text.char_indices().nth(most) {
        Some((end, _)) => (&text[..end], true),
        None => (text, false),
    }
}

fn is_told(it: &ListedProblem) -> bool {
    it.problem.severity <= Severity::Warning
}

/// `it` as the agent is told of it.
fn told_of(path: &str, it: &ListedProblem) -> Value {
    let at = match it.place {
        Place::InText(text, offset, _) => PositionEncoding::Utf32.position(text, offset),
        Place::Published(position, _) => position,
    };
    let (message, is_cut) = start_of(&it.problem.message, LONGEST_MESSAGE);
    let is_error = it.problem.severity == Severity::Error;
    let mut told = json!({"path": path, "line": at.line + 1, "column": at.character + 1,
        "severity": if is_error { "error" } else { "warning" }, "message": message});
    if is_cut {
        told["cut"] = true.into();
    }
    for (name, word) in [("source", &it.problem.source), ("code", &it.problem.code)] {
        if let Some(word) = word {
            told[name] = start_of(word, LONGEST_WORD).0.into();
        }
    }
    told
}

impl Workspace {
    /// The files with errors or warnings, as the window has their paths.
    pub(crate) fn files_with_problems(&self) -> Vec<PathBuf> {
        let mut files = self.problems();
        files.retain(|_, listed| listed.iter().any(is_told));
        files.into_keys().map(Path::to_owned).collect()
    }

    /// The problems in what was looked for, as the tool gives them.
    pub(crate) fn problems_in(&mut self, looked: &Looked, cx: &App) -> String {
        self.forget_closed_tabs(cx);
        // Those of this machine: there is no tool for another.
        let open = self.open_files.iter();
        let open = open.filter_map(|it| Some((self.place_in(&looked.target, it)?, it)));
        let open: BTreeMap<_, _> = open.collect();
        let files = self.problems();
        let mut all = Vec::new();
        for (path, real) in &looked.files {
            let is_closed = !open.contains_key(real);
            let its = files.get(path.as_path()).into_iter().flatten();
            for it in its.filter(|it| is_told(it)) {
                all.push(((it.problem.severity, is_closed, real, it.order()), it));
            }
        }
        all.sort_by_key(|(order, _)| *order);
        let (mut listed, mut letters) = (Vec::new(), 0);
        let (mut left_out, mut is_full) = ([0, 0], false);
        for ((severity, _, real, _), it) in all {
            // One whose name is no text cannot be named to the agent.
            let told = real.to_str().filter(|_| !is_full);
            let told = told.map(|path| told_of(path, it));
            letters += told.as_ref().map_or(0, |it| it.to_string().chars().count());
            // After one that has no room none is told: a worse one would be missing before it.
            is_full |= letters > MOST_LETTERS;
            match told.filter(|_| !is_full) {
                Some(told) => listed.push(told),
                None => left_out[usize::from(severity == Severity::Warning)] += 1,
            }
        }
        let unsaved = open.iter().filter(|(_, file)| self.is_unsaved(file, cx));
        let unsaved: Vec<_> = unsaved.filter_map(|(path, _)| path.to_str()).collect();
        json!({"problems": listed, "unsaved": unsaved, "notes": self.who_looks(looked, cx),
            "left_out": {"errors": left_out[0], "warnings": left_out[1]}})
        .to_string()
    }

    /// What is not known of the problems there, in words for the agent.
    fn who_looks(&self, looked: &Looked, cx: &App) -> Vec<String> {
        let target = &looked.target;
        let language = language_id(target, cx).filter(|_| looked.is_file);
        // Of the same server for two projects, one in the other, a file is of the nearer.
        let is_nearer = |other: &Running, it: &Running| {
            let is_in_it = other.folder != it.folder && other.folder.starts_with(&it.folder);
            other.declared == it.declared && is_in_it && target.starts_with(&other.folder)
        };
        let is_its = |it: &&Running| match &language {
            Some(language) => {
                let is_of_another = self
                    .language_servers
                    .iter()
                    .any(|other| is_nearer(other, it));
                it.declared.serves(language) && target.starts_with(&it.folder) && !is_of_another
            }
            None if looked.is_file => false,
            None => target.starts_with(&it.folder) || it.folder.starts_with(target),
        };
        let servers: Vec<_> = self.language_servers.iter().filter(is_its).collect();
        let mut notes: Vec<_> = servers
            .iter()
            .filter_map(|it| self.what_is_missing_of(it, looked, cx))
            .collect();
        if servers.is_empty() {
            notes.push(
                "No language server looks at it, so nobody may have looked for problems there. xmide \
                 starts one, if it has one for the language, when the user opens a file."
                    .to_owned(),
            );
        } else if !looked.is_file {
            notes.push(
                "Files that are not open in the editor may not have been looked at, nor those in \
                 languages that no language server here is for."
                    .to_owned(),
            );
        }
        notes
    }

    fn what_is_missing_of(&self, server: &Running, looked: &Looked, cx: &App) -> Option<String> {
        let id = &server.declared.id;
        let is_there = |it: &&OpenDocument| {
            let real = self.real_path(&it.path).unwrap_or(&it.real_path);
            real.starts_with(&looked.target)
        };
        let documents = || server.documents.iter().filter(is_there);
        let why = match server.state {
            LanguageServerState::Starting => {
                "is starting and has said nothing yet. Ask again in a while."
            }
            LanguageServerState::Stopped => {
                "was stopped by the user: what it would find is not known."
            }
            LanguageServerState::Failed => {
                "does not run, as it could not be started or ended by itself: what it would find is \
                 not known."
            }
            LanguageServerState::Ready if server.is_at_work(cx) => {
                "is still at work: problems can be missing, and some of these can be old. Ask again \
                 in a while."
            }
            // Some never say that they are done, as one that cannot read the project.
            LanguageServerState::Ready if server.work.is_begun() => {
                "has said for minutes that it is at work, and may never say that it is done: \
                 problems can be missing or old. Do not wait for it."
            }
            LanguageServerState::Ready if server.is_to_check_again() => {
                "has not run its check since files changed on disk, and may do so only in minutes: \
                 problems can be missing, and some of these can be old. Run the check yourself to \
                 know."
            }
            LanguageServerState::Ready if looked.is_file && documents().next().is_none() => {
                "may not have looked at this file, as it is not open in the editor."
            }
            LanguageServerState::Ready if documents().any(|it| !it.is_judged) => {
                "has said nothing yet of the text of an open file as it is now: problems can be \
                 missing or old."
            }
            LanguageServerState::Ready if documents().any(|it| it.is_outdated) => {
                "found some of the problems of an open file before its text was changed, and did not \
                 look for them again: they can be mended already."
            }
            LanguageServerState::Ready => return None,
        };
        Some(format!("The language server {id} {why}"))
    }
}

#[cfg(all(test, unix))]
mod tests;
