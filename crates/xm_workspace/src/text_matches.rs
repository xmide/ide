//! What a rename leaves behind: the old name where no language server knows it, in comments,
//! in strings, in the documentation and the configuration.
//!
//! While the preview of a rename is open, the project of the language server that renames is
//! searched for the old name, as a whole word. What the server does not change already is
//! added to the preview, not ticked: the same word may well be about something else.
//!
//! In a file whose language the IDE can read (it has the grammar) only comments and strings
//! count: the name in its code is another symbol's, or the server would have changed it. Of
//! any other file it cannot be told, so every match is listed, in a group of its own.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use gpui::{AppContext, Context};
use xm_project::{FileMatches, SearchQuery, SearchScope, TextSearch, line_starts, read_text_file};
use xm_syntax::Language;
use xm_text::SyntaxKind;

use crate::Workspace;
use crate::edit_preview::{Group, Search};
use crate::file_tab::language_of;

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
struct Found {
    path: PathBuf,
    name: String,
    text: String,
    group: Group,
    ranges: Vec<Range<usize>>,
}

impl Workspace {
    /// Looks for `old` in the project of the language server started as `server`, to offer
    /// in the preview that is open to change it to `new`.
    pub(crate) fn find_text_matches(
        &mut self,
        server: u64,
        old: String,
        new: String,
        cx: &mut Context<Self>,
    ) {
        let running = self.language_servers.iter().find(|it| it.serial == server);
        let (Some(project), Some(running)) = (&self.project, running) else {
            return;
        };
        let folder = project.entry(project.root()).path().to_path_buf();
        let scope = SearchScope {
            folder: Some(folder.join(&running.root)),
            file_mask: String::new(),
        };
        let query = SearchQuery {
            text: old.clone(),
            regex: false,
            match_case: true,
            whole_word: true,
        };
        let unsaved = self.unsaved_texts(cx);
        let texts: HashMap<PathBuf, String> = unsaved.clone();
        // Only an expression or a mask can be wrong.
        let Ok(search) = TextSearch::start(&folder, &query, &scope, unsaved) else {
            return;
        };
        let Some(open) = &mut self.edit_preview else {
            return;
        };
        let view = open.view.clone();
        view.update(cx, |view, cx| view.set_search(Search::Running, cx));
        let (view, texts) = (view.downgrade(), Arc::new(texts));
        open.search = Some(cx.spawn(async move |_, cx| {
            // `TextSearch` waits for each file: on a background thread, one at a time.
            let search = Arc::new(Mutex::new(search));
            let mut seen = HashSet::new();
            let mut count = 0;
            let end = loop {
                if count >= MAX_MATCHES {
                    break Search::Cut;
                }
                let search = search.clone();
                let next = cx.background_spawn(async move {
                    search.lock().unwrap_or_else(PoisonError::into_inner).next()
                });
                let Some(FileMatches { path: name, lines }) = next.await else {
                    break Search::Done;
                };
                let path = folder.join(&name);
                let Ok(language) = cx.update(|cx| language_of(&path, cx)) else {
                    return;
                };
                let (texts, old) = (texts.clone(), old.clone());
                let read = cx.background_spawn(async move {
                    let text = match texts.get(&path) {
                        Some(text) => text.clone(),
                        None => read_text_file(&path).ok()?.text,
                    };
                    let (group, ranges) = places(&lines, &text, &old, language.as_ref());
                    let name = Path::new(&name).display().to_string();
                    let path = path.canonicalize().ok()?;
                    Some(Found {
                        path,
                        name,
                        text,
                        group,
                        ranges,
                    })
                });
                // A link leads to a file that is listed as itself.
                let Some(found) = read.await.filter(|found| seen.insert(found.path.clone())) else {
                    continue;
                };
                let added = view.update(cx, |view, cx| {
                    let file = (found.path, found.name);
                    view.add_found(found.group, file, found.text, &found.ranges, &new, cx)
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
