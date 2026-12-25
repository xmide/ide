//! What a rename leaves behind: the old name where no language server knows it, in comments,
//! in strings, in the documentation and the configuration.
//!
//! While the preview of the rename of a symbol or a file is open, its project is searched
//! for the old name, as a whole word. What the servers do not change already is added to the
//! preview, not ticked: the same word may well be about something else.
//!
//! In a file whose language the IDE can read (it has the grammar) only comments and strings
//! count: the name in its code is another symbol's, or the server would have changed it. Of
//! any other file it cannot be told, so every match is listed, in a group of its own.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui::{App, AppContext, AsyncApp, Context};
use xm_project::{
    FileMatches, Files, SearchQuery, SearchScope, StopsSearch, TextSearch, line_starts,
};
use xm_syntax::Language;
use xm_text::SyntaxKind;

use crate::Workspace;
use crate::edit_preview::{Group, Search};
use crate::grammars::language_of;

/// After this many matches the search ends: nobody goes through more of them.
const MAX_MATCHES: usize = 1000;

/// Where the matches of a file are in its text, those that count, and which group is theirs.
fn places(
    lines: &[xm_project::LineMatch],
    text: &str,
    name: &str,
    language: Option<&Arc<Language>>,
) -> (Group, Vec<Range<usize>>) {
    let starts = line_starts(text);
    let ranges = lines.iter().flat_map(|line| {
        let start = starts.get(line.line).copied().unwrap_or(text.len());
        let ranges = line.ranges.iter();
        ranges.map(move |range| start + range.start..start + range.end)
    });
    // The file may have been written since it was searched.
    let mut ranges: Vec<_> = ranges
        .filter(|range| text.get(range.clone()) == Some(name))
        .collect();
    let Some(language) = language else {
        return (Group::Text, ranges);
    };
    let spans = xm_syntax::highlight(language, text);
    ranges.retain(|range| {
        let at = spans.partition_point(|span| span.range.end <= range.start);
        spans.get(at).is_some_and(|span| {
            let inside = span.range.start <= range.start && range.end <= span.range.end;
            inside && matches!(span.kind, SyntaxKind::Comment | SyntaxKind::String)
        })
    });
    (Group::Comments, ranges)
}

/// A file with matches, read.
pub(crate) struct Found {
    path: PathBuf,
    name: String,
    text: String,
    group: Group,
    ranges: Vec<Range<usize>>,
}

/// A search for a name that is to be changed, whose matches come a file at a time.
/// Dropping it stops it.
pub(crate) struct TextMatches {
    search: Arc<Mutex<TextSearch>>,
    /// The search itself is not dropped while its next file is waited for.
    _stops: StopsSearch,
    /// The folder of the project, and the text of its files with unsaved changes.
    folder: PathBuf,
    files: Arc<dyn Files>,
    unsaved: Arc<HashMap<PathBuf, String>>,
    old: String,
    new: String,
    seen: HashSet<PathBuf>,
}

impl TextMatches {
    /// The next file with matches that count. `None` when there are no more.
    pub(crate) async fn next(&mut self, cx: &mut AsyncApp) -> Option<Found> {
        loop {
            // `TextSearch` waits for each file: on a background thread, one at a time.
            let search = self.search.clone();
            let next = cx.background_spawn(async move {
                search.lock().unwrap_or_else(PoisonError::into_inner).next()
            });
            let FileMatches { path: name, lines } = next.await?;
            let path = self.folder.join(&name);
            let language = cx.update(|cx| language_of(&path, cx)).ok()?;
            let (unsaved, old) = (self.unsaved.clone(), self.old.clone());
            let files = self.files.clone();
            let read = cx.background_spawn(async move {
                let text = match unsaved.get(&path) {
                    Some(text) => text.clone(),
                    None => files.read_text(&path).await.ok()?.text,
                };
                let (group, ranges) = places(&lines, &text, &old, language.as_ref());
                let name = Path::new(&name).display().to_string();
                let path = files.real_path(&path).await.ok()?;
                (!ranges.is_empty()).then_some(Found {
                    path,
                    name,
                    text,
                    group,
                    ranges,
                })
            });
            // A link leads to a file that is listed as itself.
            let found = read.await;
            if let Some(found) = found.filter(|found| self.seen.insert(found.path.clone())) {
                return Some(found);
            }
        }
    }

    /// The first file with matches that count, and the search, to go on from there. `None` if
    /// there is none, or if it was not found in `time`.
    pub(crate) async fn first(
        mut self,
        time: Duration,
        cx: &mut AsyncApp,
    ) -> Option<(Found, Self)> {
        let (sender, first) = async_channel::bounded(1);
        let timer = cx.background_executor().timer(time);
        let time_is_up = sender.clone();
        let _timeout = cx.background_spawn(async move {
            timer.await;
            let _ = time_is_up.send(None).await;
        });
        let _looking = cx.spawn(async move |cx| {
            let found = self.next(cx).await;
            let _ = sender.send(found.map(|found| (found, self))).await;
        });
        first.recv().await.ok().flatten()
    }
}

impl Workspace {
    /// Starts looking for `old`, to be changed to `new`, in `folder`, one of the project or
    /// the project's own.
    pub(crate) fn text_matches(
        &self,
        folder: PathBuf,
        old: String,
        new: String,
        cx: &App,
    ) -> Option<TextMatches> {
        // It reads the disk of this machine: nothing is looked for in a folder of another.
        let project = self.project.as_ref().filter(|_| self.machine.is_none())?;
        let root = project.entry(project.root()).path().to_path_buf();
        let scope = SearchScope {
            added: self.added_folders(),
            folder: Some(folder),
            ..SearchScope::default()
        };
        let query = SearchQuery {
            text: old.clone(),
            regex: false,
            match_case: true,
            whole_word: true,
        };
        let unsaved = self.unsaved_texts(cx);
        // Only an expression or a mask can be wrong.
        let search = TextSearch::start(&root, &query, &scope, unsaved.clone()).ok()?;
        Some(TextMatches {
            _stops: search.stops_when_dropped(),
            search: Arc::new(Mutex::new(search)),
            folder: root,
            files: self.files(),
            unsaved: Arc::new(unsaved),
            old,
            new,
            seen: HashSet::new(),
        })
    }

    /// Offers the matches, after the one that was `found` already if there is one, in the
    /// preview that is open.
    pub(crate) fn offer_matches(
        &mut self,
        mut matches: TextMatches,
        mut found: Option<Found>,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = &mut self.edit_preview else {
            return;
        };
        let view = open.view.clone();
        view.update(cx, |view, cx| view.set_search(Search::Running, cx));
        let view = view.downgrade();
        open.search = Some(cx.spawn(async move |_, cx| {
            let mut count = 0;
            let end = loop {
                if count >= MAX_MATCHES {
                    break Search::Cut;
                }
                let next = match found.take() {
                    Some(found) => Some(found),
                    None => matches.next(cx).await,
                };
                let Some(found) = next else {
                    break Search::Done;
                };
                let added = view.update(cx, |view, cx| {
                    let (file, new) = ((found.path, found.name), &matches.new);
                    view.add_found(found.group, file, found.text, &found.ranges, new, cx)
                });
                match added {
                    Ok(added) => count += added,
                    Err(_) => return,
                }
            };
            let _ = view.update(cx, |view, cx| view.set_search(end, cx));
        }));
    }
}
