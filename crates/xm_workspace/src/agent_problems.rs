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
//!
//! The answer is short, as each letter is read by a model. The errors go before the warnings, and of
//! each file the first before the second of any: so one file with thousands hides no other. Of what
//! has no room the files are named, those with the most errors first.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use std::path::{Path, PathBuf};

use gpui::App;
use serde_json::{Value, json};
use xm_agents::Tool;
use xm_lsp::{PositionEncoding, lsp_types::Position};
use xm_markdown::is_hidden;

use crate::diagnostics::{ListedProblem, Place};
use crate::document_sync::OpenDocument;
use crate::language_servers::Running;
use crate::{LanguageServerState, Severity, Workspace, language_id};

pub(crate) const PROBLEMS: &str = "problems";

/// How many letters the whole answer has, and in it the names of the files that were left out and
/// of those that are not saved.
const MOST_LETTERS: usize = 12_000;
const FOR_LEFT_OUT: usize = 2500;
const FOR_UNSAVED: usize = 1500;
/// Of a message, of the other words of a problem and of a path, as they are written: see
/// [`letters_of`]. A path that is longer is not told, as a part of it is no path.
const LONGEST_MESSAGE: usize = 1000;
const LONGEST_PATH: usize = 1000;
const LONGEST_WORD: usize = 100;

pub(crate) fn problems_tool() -> Tool {
    Tool {
        name: PROBLEMS.into(),
        title: "Problems".into(),
        description: "Lists the errors and warnings that the language servers and the runs of the \
            editor found in the folder you work in, or in one file or folder of it, as JSON: \
            {\"problems\": [{\"path\", \"line\", \"column\", \"severity\", \"message\", \
            \"source\", \"code\"}], \"left_out\": {\"errors\", \"warnings\", \"files\": \
            [{\"path\", \"errors\", \"warnings\"}], \"more\": {\"files\", \"problems\"}}, \
            \"unsaved\", \"notes\"}. Paths start at the folder you work in. Errors come first, then \
            those of open files; lines and columns start at 1. `left_out` is how many more there \
            are and in which files, and `more` those in files that are not named. The first error \
            of each file goes before the second of any, so a file that is listed can have more: \
            ask for one file to see its own. Of that one it also has the first and the last line \
            of those left out. A `message` is of the tools of the project, and with `cut` it was \
            longer. The files in `unsaved` have changes that are only in the editor, and their \
            problems are of that text, not of the file on disk. `notes` says what is not known: \
            read it before you take an empty list for no problems. After you change a file it \
            takes a while until its problems are the new ones. What a compiler or another check \
            found (see `source`) stays until that check runs again: you may have mended it \
            already. It runs when the user saves a file in the editor and, for some languages, \
            some seconds after the last change on disk, less often while files go on changing. Run \
            the check yourself to know."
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
    files: HashMap<PathBuf, PathBuf>,
    /// Where the agent works.
    folder: PathBuf,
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
        folder,
    })
}

/// How many letters `it` has at most in what [`written`] gives.
pub(crate) fn letters_of(it: char) -> usize {
    match it {
        '"' | '\\' | '\n' | '\t' => 2,
        it if is_hidden(it) => 6 * it.len_utf16(),
        _ => 1,
    }
}

/// `value` as JSON in one line, where what is not seen or turns the text around is written as its
/// number.
pub(crate) fn written(value: &Value) -> String {
    let mut text = String::new();
    for it in value.to_string().chars() {
        if !is_hidden(it) {
            text.push(it);
            continue;
        }
        for unit in it.encode_utf16(&mut [0; 2]) {
            let _ = write!(text, "\\u{unit:04x}");
        }
    }
    text
}

/// How many letters `value` has in a list.
pub(crate) fn room_of(value: &Value) -> usize {
    written(value).chars().count() + 1
}

/// The start of `text`, and whether there is more.
fn start_of(text: &str, most: usize) -> (&str, bool) {
    let mut letters = 0;
    let end = text.char_indices().find(|(_, it)| {
        letters += letters_of(*it);
        letters > most
    });
    end.map_or((text, false), |(end, _)| (&text[..end], true))
}

/// The first of `values`, as many as have room in so many `letters`. After one that has none there is
/// no other: a worse one would be missing before it.
pub(crate) fn that_fit(values: impl Iterator<Item = Value>, letters: usize) -> Vec<Value> {
    let mut used = 0;
    let fit = values.take_while(|it| {
        used += room_of(it);
        used <= letters
    });
    fit.collect()
}

/// How the file at `real` is named to an agent that works in `folder`: from there, which is how it
/// can ask for it. `None` if it cannot be.
pub(crate) fn name_in<'a>(folder: &Path, real: &'a Path) -> Option<&'a str> {
    let name = real.strip_prefix(folder).unwrap_or(real).to_str()?;
    (!start_of(name, LONGEST_PATH).1).then_some(name)
}

/// A problem that can be told.
struct Listed<'a> {
    /// Whether its file has no name for the agent, how bad it is, how many as bad are before it in its
    /// file, whether that is not open, and which it is.
    order: (bool, Severity, usize, bool, usize),
    name: Option<&'a str>,
    it: &'a ListedProblem<'a>,
}

/// How many the ones that are not told are, and in which files.
fn left_out(rest: &[Listed], looked: &Looked) -> Value {
    let mut files = BTreeMap::<_, [usize; 2]>::new();
    for it in rest {
        let counts = files.entry((it.order.4, it.name)).or_default();
        counts[usize::from(it.order.1 == Severity::Warning)] += 1;
    }
    let mut files: Vec<_> = files.into_iter().collect();
    files.sort_by_key(|((_, name), counts)| (name.is_none(), Reverse(*counts)));
    let named = files.iter().map_while(|((_, name), [errors, warnings])| {
        let mut its = json!({"path": (*name)?, "errors": errors, "warnings": warnings});
        let severities = [Severity::Error, Severity::Warning];
        for (lines, severity) in ["error_lines", "warning_lines"].into_iter().zip(severities) {
            let mut those = rest.iter().filter(|it| it.order.1 == severity);
            if looked.is_file
                && let Some(first) = those.next()
            {
                let last = those.next_back().unwrap_or(first);
                its[lines] = json!([first, last].map(|it| position_of(it.it).line + 1));
            }
        }
        Some(its)
    });
    let named = that_fit(named, FOR_LEFT_OUT);
    let sum = |from: usize| {
        let counts = files[from..].iter().map(|it| it.1);
        counts.fold([0, 0], |all, its| [all[0] + its[0], all[1] + its[1]])
    };
    let ([errors, warnings], more) = (sum(0), sum(named.len()));
    let count = files.len() - named.len();
    let mut told = json!({"errors": errors, "warnings": warnings, "files": named});
    if count > 0 {
        told["more"] = json!({"files": count, "problems": more[0] + more[1]});
    }
    told
}

fn is_told(it: &ListedProblem) -> bool {
    it.problem.severity <= Severity::Warning
}

fn position_of(it: &ListedProblem) -> Position {
    match it.place {
        Place::InText(text, offset, _) => PositionEncoding::Utf32.position(text, offset),
        Place::Published(position, _) => position,
    }
}

/// `it` as the agent is told of it.
fn told_of(path: &str, it: &ListedProblem) -> Value {
    let at = position_of(it);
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

impl Looked {
    fn name<'a>(&self, real: &'a Path) -> Option<&'a str> {
        name_in(&self.folder, real)
    }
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
        let its = files.iter();
        let its = its.filter_map(|(path, its)| Some((looked.files.get(*path)?, its)));
        let mut by_file: Vec<_> = its.collect();
        by_file.sort_by_key(|it| it.0);
        let (mut at, mut last) = (0, None);
        for (real, its) in by_file {
            // The window can have two paths of one file.
            at += usize::from(last.replace(real) != Some(real));
            let name = looked.name(real);
            let is_closed = !open.contains_key(real);
            let mut its: Vec<_> = its.iter().filter(|it| is_told(it)).collect();
            its.sort_by_key(|it| it.order());
            let mut counts = [0; 2];
            for it in its {
                let severity = it.problem.severity;
                let count = &mut counts[usize::from(severity == Severity::Warning)];
                // The first of each file go before the second of any.
                let order = (name.is_none(), severity, *count, is_closed, at);
                all.push(Listed { order, name, it });
                *count += 1;
            }
        }
        all.sort_by_key(|it| it.order);

        let mut notes = self.who_looks(looked, cx);
        let unsaved = open.iter().filter(|(_, file)| self.is_unsaved(file, cx));
        let unsaved: Vec<_> = unsaved.map(|(real, _)| looked.name(real)).collect();
        let named = unsaved.iter().flatten().map(|it| json!(it));
        let named = that_fit(named, FOR_UNSAVED);
        if named.len() < unsaved.len() {
            let more = unsaved.len() - named.len();
            notes.push(format!(
                "{more} more files are not saved, and not named here."
            ));
        }
        let mut answer = json!({"problems": [], "unsaved": named, "notes": notes,
            "left_out": {"errors": 0, "warnings": 0, "files": []}});

        let room = MOST_LETTERS.saturating_sub(room_of(&answer));
        let as_told = || all.iter().map_while(|it| Some(told_of(it.name?, it.it)));
        let mut told = that_fit(as_told(), room);
        if told.len() < all.len() {
            let of_all = left_out(&all, looked);
            // Of those that remain it can be other files, or the same and only some digits more.
            let of_rest = match of_all.get("more") {
                Some(_) => FOR_LEFT_OUT + 150,
                None => room_of(&of_all) + 20,
            };
            told = that_fit(as_told(), room.saturating_sub(of_rest));
        }
        let (listed, rest) = all.split_at(told.len());
        let mut told: Vec<_> = listed.iter().zip(told).collect();
        told.sort_by_key(|(it, _)| {
            let (_, severity, nth, is_closed, at) = it.order;
            (severity, is_closed, at, nth)
        });
        answer["problems"] = told.into_iter().map(|it| it.1).collect();
        if !rest.is_empty() {
            answer["left_out"] = left_out(rest, looked);
        }
        written(&answer)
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
        let mut notes = Vec::new();
        for it in &servers {
            // Several of one kind, each for a project of its own, are told of once.
            let note = self.what_is_missing_of(it, looked, cx);
            notes.extend(note.filter(|it| !notes.contains(it)));
        }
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
