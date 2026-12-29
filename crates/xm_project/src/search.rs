//! Finding text in the files of the project, like Find in Files.
//!
//! A [`TextSearch`] reads the files on threads of its own and hands out what it finds one
//! file at a time, in the order the folders have them, as it goes: whoever shows the results
//! shows the first ones while the rest are still being looked for. Dropping the search, or
//! [`TextSearch::cancel`], stops it; a new query is a new search, and dropping the old one is
//! what cancels it.
//!
//! The files are those the [`FileIndex`](crate::FileIndex) lists: what git ignores is left
//! out, unless the scope takes it in. Files the editor would refuse to open, over
//! [`MAX_FILE_SIZE`](crate::MAX_FILE_SIZE) or not UTF-8 (which is how binary files look), are
//! skipped. Files open with unsaved edits are given by the caller and searched as they are in the
//! editor, not as they are on disk.
//!
//! Matches are found within a line: a regular expression never matches across lines.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use ignore::WalkBuilder;
use ignore::overrides::{Override, OverrideBuilder};
use regex::{Regex, RegexBuilder};

use crate::Files;
use crate::excludes::Excludes;
use crate::file::read_text_file;
use crate::ignore_files::walk_folder;
use crate::names::{FileNames, is_of_added};

/// What to look for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchQuery {
    pub text: String,
    /// `text` is a regular expression, not the text itself.
    pub regex: bool,
    /// Upper and lower case are different letters.
    pub match_case: bool,
    /// Only matches that are not part of a longer word: neither the character before nor
    /// the one after is a letter, a digit or `_`.
    pub whole_word: bool,
}

/// Where to look.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchScope {
    /// The folders of the project other than the first.
    pub added: Vec<PathBuf>,
    /// Only this folder of the project, if given; the whole project otherwise.
    pub folder: Option<PathBuf>,
    /// Which files, by name from the folder they are in: globs separated by commas, like
    /// `*.rs, *.toml`. A glob starting
    /// with `!` leaves files out (`!*_test.rs`). Empty: every file.
    pub file_mask: String,
    /// What the user leaves out by settings: patterns written as in a `.gitignore`, from the
    /// root of each folder of the project whatever `folder` is.
    pub exclude: Vec<String>,
    /// Also in what git ignores. Never in a `.git`.
    pub include_ignored: bool,
}

/// The matches in one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMatches {
    /// Named as [`FileNames`] does.
    pub path: String,
    /// The lines that match, in order.
    pub lines: Vec<LineMatch>,
}

/// A line that matches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineMatch {
    /// Counted from zero. Lines end with `\n`, `\r\n` or a lone `\r`, as in the editor.
    pub line: usize,
    /// The line, without its line ending.
    pub text: String,
    /// Where in `text` each match is, in bytes, in order. Never empty.
    pub ranges: Vec<Range<usize>>,
}

impl LineMatch {
    /// The column of the first match, in bytes from the start of the line.
    pub fn column(&self) -> usize {
        self.ranges[0].start
    }
}

/// Why a search could not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchError {
    /// The regular expression is not valid; the message says why.
    Regex(String),
    /// A glob of the file mask is not valid; the message says why.
    FileMask(String),
}

impl fmt::Display for SearchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Regex(message) => write!(f, "Invalid regular expression: {message}"),
            Self::FileMask(message) => write!(f, "Invalid file mask: {message}"),
        }
    }
}

impl std::error::Error for SearchError {}

/// A search in progress. Iterating it waits for the files with matches, one at a time, and
/// ends when every file was read or the search was cancelled.
pub struct TextSearch {
    results: Receiver<FileMatches>,
    cancelled: Arc<AtomicBool>,
    /// Why it ended without looking everywhere, if it did.
    problem: Arc<Mutex<Option<String>>>,
}

/// What gives a search the files to look in, by name from the root with `/`, when the
/// search runs: each as it is found, in any order, to what it is given. It may take long,
/// and is to give up when the flag it is given is set. An error is why the search cannot
/// be made, for the user.
pub type Candidates =
    Box<dyn FnOnce(&AtomicBool, &mut dyn FnMut(String)) -> Result<(), String> + Send>;

/// The most threads that read. More are slower: the system gets in their way.
const MOST_READERS: usize = 6;

/// How many files can be waiting, read or not, for one before them.
const WAITING_FILES: usize = 256;

/// How many files with matches can be waiting to be taken: the search waits then.
const WAITING_RESULTS: usize = 256;

/// Gives `results` what `read` finds in each of `files`, in their order, reading several at
/// once. Returns when all were read, nobody takes the results any more, or it is cancelled.
fn find_in_order(
    files: impl Iterator<Item = PathBuf> + Send,
    read: impl Fn(&Path) -> Option<FileMatches> + Sync,
    results: &SyncSender<FileMatches>,
    cancelled: &AtomicBool,
) {
    // One core is left for who shows the results.
    let cores = thread::available_parallelism().map_or(1, |cores| cores.get() - 1);
    let readers = cores.clamp(1, MOST_READERS);
    let is_cancelled = || cancelled.load(Ordering::Acquire);
    // A file goes to the readers with where to leave what is found in it, and to `in_order`
    // goes where that will be: it is taken in order, whichever is read first.
    let (work, to_read) = mpsc::channel::<(PathBuf, SyncSender<Option<FileMatches>>)>();
    let (order, in_order) = mpsc::sync_channel::<Receiver<Option<FileMatches>>>(WAITING_FILES);
    // Only the readers have it: if all fail, what waits for them ends.
    let to_read = Arc::new(Mutex::new(to_read));
    let read = &read;
    thread::scope(move |scope| {
        for _ in 0..readers {
            let to_read = to_read.clone();
            scope.spawn(move || {
                loop {
                    // The lock is only held while waiting for work, not while reading.
                    let next = {
                        let to_read = to_read.lock().unwrap_or_else(PoisonError::into_inner);
                        to_read.recv()
                    };
                    // The walk is over, and all is read.
                    let Ok((file, found)) = next else { return };
                    // Nobody waits for it if the search is over.
                    if !is_cancelled() {
                        let _ = found.send(read(&file));
                    }
                }
            });
        }
        scope.spawn(move || {
            for file in files {
                let (found, will_be_found) = mpsc::sync_channel(1);
                // The first fails when what follows has ended.
                if order.send(will_be_found).is_err() || work.send((file, found)).is_err() {
                    return;
                }
            }
        });
        drop(to_read);
        // Ending drops `in_order`, which ends the walk, and that ends the readers.
        for found in in_order {
            if is_cancelled() {
                return;
            }
            if let Ok(Some(file)) = found.recv()
                && results.send(file).is_err()
            {
                cancelled.store(true, Ordering::Release);
                return;
            }
        }
    });
}

/// The order a walk gives the files in, by their names from the root: name by name, a
/// folder before what is inside the next. Those of the folders added to the project come
/// after those of the first.
pub fn walk_order(a: &str, b: &str) -> std::cmp::Ordering {
    let key = |name| (is_of_added(name), name.split('/'));
    let ((a_added, a), (b_added, b)) = (key(a), key(b));
    a_added.cmp(&b_added).then_with(|| a.cmp(b))
}

impl TextSearch {
    /// Starts looking for `query` in the files of the project at `root`. `unsaved` has the
    /// text of files open with unsaved edits, by their path (under `root`, spelled the
    /// same way). An empty query finds nothing.
    pub fn start(
        root: impl AsRef<Path>,
        query: &SearchQuery,
        scope: &SearchScope,
        unsaved: HashMap<PathBuf, String>,
    ) -> Result<Self, SearchError> {
        let root = root.as_ref().to_path_buf();
        let matcher = Matcher::new(query)?;
        let added = || scope.added.iter().map(PathBuf::as_path);
        let names = FileNames::new(&root, added());
        let project = || std::iter::once(root.as_path()).chain(added());
        let folders: Vec<&Path> = match &scope.folder {
            Some(folder) => vec![folder],
            None => project().collect(),
        };
        let walks = folders.into_iter().map(|folder| {
            let excludes = Excludes::in_folders(project(), &scope.exclude);
            walk(folder, scope, excludes)
        });
        let walks = walks.collect::<Result<Vec<_>, _>>()?;
        let (sender, results) = mpsc::sync_channel(WAITING_RESULTS);
        let cancelled = Arc::new(AtomicBool::new(false));
        let search = Self {
            results,
            cancelled: cancelled.clone(),
            problem: Arc::default(),
        };
        // Nothing to look for: the sender is dropped, so the search is over already.
        let Some(matcher) = matcher else {
            return Ok(search);
        };
        thread::spawn(move || {
            let read = |path: &Path| {
                // A name that is not Unicode cannot be shown, like in the index.
                let name = path.to_str().and_then(|_| names.name_of(path))?;
                let lines = match unsaved.get(path) {
                    Some(text) => matcher.find(text),
                    // An error: too large, not text, or gone meanwhile.
                    None => matcher.find(&read_text_file(path).ok()?.text),
                };
                (!lines.is_empty()).then_some(FileMatches { path: name, lines })
            };
            let entries = walks.iter().flat_map(|walk| walk.build().flatten());
            let entries = entries.take_while(|_| !cancelled.load(Ordering::Acquire));
            // The second case is a link to a file.
            let files = entries.filter(|entry| {
                let is_file = entry.file_type().is_some_and(|kind| kind.is_file());
                is_file || entry.path_is_symlink() && entry.path().is_file()
            });
            let files = files.map(|entry| entry.into_path());
            find_in_order(files, read, &sender, &cancelled);
        });
        Ok(search)
    }

    /// [`Self::start`] where the folder is not walked: `candidates` says which files to
    /// look in, and their text is read through `files`. For a folder of another machine,
    /// which finds itself the files that may match. Of the candidates, those the scope
    /// leaves out are not read; the results are the ones a walk of the same files gives,
    /// each as soon as its file is named and read: in the order of the candidates.
    pub fn start_in(
        root: impl AsRef<Path>,
        query: &SearchQuery,
        scope: &SearchScope,
        unsaved: HashMap<PathBuf, String>,
        files: Arc<dyn Files>,
        candidates: Candidates,
    ) -> Result<Self, SearchError> {
        let root = root.as_ref().to_path_buf();
        let matcher = Matcher::new(query)?;
        let folder = scope.folder.clone().unwrap_or_else(|| root.clone());
        let mask = mask(&folder, &scope.file_mask)?;
        let excludes = Excludes::new(&root, &scope.exclude);
        let (sender, results) = mpsc::channel();
        let search = Self {
            results,
            cancelled: Arc::default(),
            problem: Arc::default(),
        };
        let Some(matcher) = matcher else {
            return Ok(search);
        };
        let (cancelled, problem) = (search.cancelled.clone(), search.problem.clone());
        thread::spawn(move || {
            let mut named = HashSet::new();
            let mut look = |name: String| {
                if cancelled.load(Ordering::Acquire) || !named.insert(name.clone()) {
                    return;
                }
                let path = root.join(&name);
                let out = !path.starts_with(&folder)
                    || mask.matched(&path, false).is_ignore()
                    || excludes.excludes(&path, false);
                if out {
                    return;
                }
                let lines = match unsaved.get(&path) {
                    Some(text) => matcher.find(text),
                    None => match futures::executor::block_on(files.read_text(&path)) {
                        Ok(file) => matcher.find(&file.text),
                        Err(_) => return,
                    },
                };
                let found = FileMatches { path: name, lines };
                // The receiver is gone: nobody wants the results, nor the candidates.
                if !found.lines.is_empty() && sender.send(found).is_err() {
                    cancelled.store(true, Ordering::Release);
                }
            };
            if let Err(why) = candidates(&cancelled, &mut look) {
                *problem.lock().unwrap_or_else(PoisonError::into_inner) = Some(why);
            }
        });
        Ok(search)
    }

    /// Why the search ended without looking everywhere, once it has ended: the
    /// candidates could not be had. `None` for a search that ran, or was cancelled.
    pub fn problem(&self) -> Option<String> {
        self.problem
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Stops the search. What was found so far is no longer handed out either.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    /// What stops the search when it is dropped, for whoever cannot drop the search
    /// itself: one that is waited on for its next file, on another thread, is not
    /// dropped until that file comes.
    pub fn stops_when_dropped(&self) -> StopsSearch {
        StopsSearch(self.cancelled.clone())
    }
}

/// Stops a search when dropped: see [`TextSearch::stops_when_dropped`].
pub struct StopsSearch(Arc<AtomicBool>);

impl Drop for StopsSearch {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

impl Iterator for TextSearch {
    type Item = FileMatches;

    fn next(&mut self) -> Option<FileMatches> {
        if self.cancelled.load(Ordering::Acquire) {
            return None;
        }
        self.results.recv().ok()
    }
}

impl Drop for TextSearch {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Which files of `folder` a file mask takes, by name.
fn mask(folder: &Path, file_mask: &str) -> Result<Override, SearchError> {
    let mut mask = OverrideBuilder::new(folder);
    let globs = file_mask.split(',').map(str::trim);
    for glob in globs.filter(|glob| !glob.is_empty()) {
        mask.add(glob)
            .map_err(|error| SearchError::FileMask(error.to_string()))?;
    }
    mask.build()
        .map_err(|error| SearchError::FileMask(error.to_string()))
}

/// The files of `folder` to read: as the index lists them, filtered by the mask of `scope`, in the
/// order of their names so results come in a stable order.
fn walk(
    folder: &Path,
    scope: &SearchScope,
    excludes: Excludes,
) -> Result<WalkBuilder, SearchError> {
    let mask = mask(folder, &scope.file_mask)?;
    let mut walk = walk_folder(folder, !scope.include_ignored, move |entry| {
        let is_dir = entry.file_type().is_some_and(|kind| kind.is_dir());
        entry.file_name() != ".git" && !excludes.excludes(entry.path(), is_dir)
    });
    walk.overrides(mask).sort_by_file_name(|a, b| a.cmp(b));
    Ok(walk)
}

/// What replaces each match of a query: the replacement text as typed or, for a regular
/// expression, with `$1`, `${name}` and the like taken from what the match captured.
pub struct Replacer {
    /// The query's regular expression, when it is one; `None` for literal text.
    regex: Option<Regex>,
    template: String,
}

impl Replacer {
    /// Fails like [`TextSearch::start`] for an invalid regular expression.
    pub fn new(query: &SearchQuery, template: &str) -> Result<Self, SearchError> {
        let regex = match query.regex {
            true => Matcher::new(query)?.map(|matcher| matcher.regex),
            false => None,
        };
        Ok(Self {
            regex,
            template: template.to_string(),
        })
    }

    /// The text that replaces the match at `range` of `line` (a [`LineMatch`]'s text and one
    /// of its ranges).
    pub fn replacement(&self, line: &str, range: Range<usize>) -> String {
        let Some(regex) = &self.regex else {
            return self.template.clone();
        };
        // Captured again where the search found the match, so `^` and look-arounds see
        // the same line.
        let captures = regex.captures_at(line, range.start);
        match captures.filter(|captures| captures.get_match().range() == range) {
            Some(captures) => {
                let mut replacement = String::new();
                captures.expand(&self.template, &mut replacement);
                replacement
            }
            None => self.template.clone(),
        }
    }
}

/// Where each line of `text` starts, in bytes, with lines ending like in the editor and in
/// [`LineMatch::line`]: to find a match's line in the text it was found in.
pub fn line_starts(text: &str) -> Vec<usize> {
    let base = text.as_ptr() as usize;
    lines(text)
        .map(|line| line.as_ptr() as usize - base)
        .collect()
}

/// The query, ready to be looked for in a text.
struct Matcher {
    regex: Regex,
    whole_word: bool,
}

impl Matcher {
    /// `None` for an empty query.
    fn new(query: &SearchQuery) -> Result<Option<Self>, SearchError> {
        if query.text.is_empty() {
            return Ok(None);
        }
        let pattern = match query.regex {
            true => query.text.clone(),
            false => regex::escape(&query.text),
        };
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(!query.match_case)
            // Larger than the default: a long alternation of words is a reasonable query.
            .size_limit(1 << 24)
            .build()
            .map_err(|error| SearchError::Regex(error.to_string()))?;
        Ok(Some(Self {
            regex,
            whole_word: query.whole_word,
        }))
    }

    /// The lines of `text` that match, with where.
    fn find(&self, text: &str) -> Vec<LineMatch> {
        // Most files do not match: find that out in one pass.
        if !self.regex.is_match(text) {
            return Vec::new();
        }
        let mut found = Vec::new();
        for (line, line_text) in lines(text).enumerate() {
            let matches = self.regex.find_iter(line_text);
            // A pattern like `a*` also matches nothing, everywhere: that is not a match.
            let matches = matches.filter(|found| !found.is_empty());
            let matches =
                matches.filter(|found| !self.whole_word || is_whole_word(line_text, found.range()));
            let ranges: Vec<_> = matches.map(|found| found.range()).collect();
            if !ranges.is_empty() {
                let text = line_text.to_string();
                found.push(LineMatch { line, text, ranges });
            }
        }
        found
    }
}

/// Whether `range` of `line` is neither preceded nor followed by a character of a word.
fn is_whole_word(line: &str, range: Range<usize>) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let before = line[..range.start].chars().next_back();
    let after = line[range.end..].chars().next();
    !before.is_some_and(is_word) && !after.is_some_and(is_word)
}

/// The lines of `text`, without their endings: `\n`, `\r\n` or a lone `\r`.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let text = rest?;
        match text.find(['\n', '\r']) {
            None => {
                rest = None;
                Some(text)
            }
            Some(end) => {
                let ending = match text[end..].starts_with("\r\n") {
                    true => 2,
                    false => 1,
                };
                rest = Some(&text[end + ending..]);
                Some(&text[..end])
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A folder in the system's temporary directory with these files, deleted when dropped.
    struct TestFolder(PathBuf);

    impl TestFolder {
        fn new(name: &str, files: &[(&str, &str)]) -> Self {
            let folder =
                std::env::temp_dir().join(format!("xmide-search-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            for (file, text) in files {
                let path = folder.join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            Self(folder)
        }
    }

    impl Drop for TestFolder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn query(text: &str) -> SearchQuery {
        SearchQuery {
            text: text.into(),
            ..SearchQuery::default()
        }
    }

    /// Every match, as `path:line:column`, in the order found.
    fn search(folder: &TestFolder, query: &SearchQuery, scope: &SearchScope) -> Vec<String> {
        let search = TextSearch::start(&folder.0, query, scope, HashMap::new()).unwrap();
        let mut found = Vec::new();
        for file in search {
            for line in file.lines {
                for range in line.ranges {
                    found.push(format!(
                        "{}:{}:{}",
                        file.path,
                        line.line + 1,
                        range.start + 1
                    ));
                }
            }
        }
        found
    }

    fn text_files(name: &str) -> TestFolder {
        TestFolder::new(
            name,
            &[
                ("a.rs", "fn foo() {}\nlet Foo = foo_bar;\r\nfoo\rx foo"),
                ("b.md", "nothing here\n"),
                ("src/c.rs", "// FOO\n"),
            ],
        )
    }

    #[test]
    fn literal_text_ignoring_case_by_default() {
        let folder = text_files("text-1");
        let found = search(&folder, &query("foo"), &SearchScope::default());
        // Lines end with \n, \r\n or \r, as in the editor.
        let all = [
            "a.rs:1:4",
            "a.rs:2:5",
            "a.rs:2:11",
            "a.rs:3:1",
            "a.rs:4:3",
            "src/c.rs:1:4",
        ];
        assert_eq!(found, all);
        // A literal query is not a regular expression.
        assert_eq!(
            search(&folder, &query("foo()"), &SearchScope::default()),
            ["a.rs:1:4"]
        );
        assert!(search(&folder, &query("f.o"), &SearchScope::default()).is_empty());
        // Nothing typed, nothing found.
        assert!(search(&folder, &query(""), &SearchScope::default()).is_empty());
    }

    #[test]
    fn match_case_and_whole_word() {
        let folder = text_files("text-2");
        let mut exact = query("Foo");
        exact.match_case = true;
        assert_eq!(
            search(&folder, &exact, &SearchScope::default()),
            ["a.rs:2:5"]
        );
        let mut word = query("foo");
        word.whole_word = true;
        // Not `foo_bar`; `foo()` is a whole word, the `(` is not part of it.
        let found = search(&folder, &word, &SearchScope::default());
        assert_eq!(
            found,
            [
                "a.rs:1:4",
                "a.rs:2:5",
                "a.rs:3:1",
                "a.rs:4:3",
                "src/c.rs:1:4"
            ]
        );
    }

    #[test]
    fn regular_expressions() {
        let folder = text_files("text-3");
        let mut regex = query(r"fo+\(\)|_\w+");
        regex.regex = true;
        let file = TextSearch::start(&folder.0, &regex, &SearchScope::default(), HashMap::new())
            .unwrap()
            .next()
            .unwrap();
        assert_eq!(file.path, "a.rs");
        let ranges =
            |line: &LineMatch| -> Vec<_> { line.ranges.iter().map(|r| (r.start, r.end)).collect() };
        assert_eq!(ranges(&file.lines[0]), vec![(3, 8)]);
        assert_eq!(file.lines[1].text, "let Foo = foo_bar;");
        assert_eq!(file.lines[1].column(), 13);
        assert_eq!(ranges(&file.lines[1]), vec![(13, 17)]);
        // A pattern that also matches nothing finds only where it matches something.
        let mut empty = query("x*");
        empty.regex = true;
        assert_eq!(
            search(&folder, &empty, &SearchScope::default()),
            ["a.rs:4:1"]
        );
        // A mistake in the pattern is said before searching.
        let mut wrong = query("(foo");
        wrong.regex = true;
        let error = TextSearch::start(&folder.0, &wrong, &SearchScope::default(), HashMap::new());
        assert!(matches!(error, Err(SearchError::Regex(_))));
    }

    #[test]
    fn a_project_with_several_folders_is_searched_in_all() {
        let first = TestFolder::new("folders-a", &[("z.rs", "x"), ("src/a.rs", "x")]);
        let other = [("src/b.rs", "x"), ("dist/c.rs", "x"), ("d.md", "x")];
        let other = TestFolder::new("folders-b", &other);
        let files = |scope: SearchScope| -> Vec<String> {
            let search = TextSearch::start(&first.0, &query("x"), &scope, HashMap::new());
            let found: Vec<String> = search.unwrap().map(|found| found.path).collect();
            assert!(found.is_sorted_by(|a, b| walk_order(a, b).is_le()));
            let place = other.0.to_str().unwrap();
            let short = |name: &String| name.replace(place, "OTHER");
            found.iter().map(short).collect()
        };
        let all = SearchScope {
            added: vec![other.0.clone()],
            ..SearchScope::default()
        };
        let in_other = ["OTHER/d.md", "OTHER/dist/c.rs", "OTHER/src/b.rs"];
        assert_eq!(files(all.clone())[..2], ["src/a.rs", "z.rs"]);
        assert_eq!(files(all.clone())[2..], in_other);
        // The mask and what is left out are from the root of each.
        let part = SearchScope {
            file_mask: "src/*.rs, dist/*".into(),
            exclude: vec!["/dist".into()],
            ..all.clone()
        };
        assert_eq!(files(part), ["src/a.rs", "OTHER/src/b.rs"]);
        let folder = SearchScope {
            folder: Some(other.0.join("src")),
            ..all
        };
        assert_eq!(files(folder), ["OTHER/src/b.rs"]);
    }

    #[test]
    fn scopes_and_file_masks() {
        let folder = TestFolder::new(
            "scope",
            &[
                ("lib.rs", "x"),
                ("lib_test.rs", "x"),
                ("notes.md", "x"),
                ("src/main.rs", "x"),
                ("src/deep/util.rs", "x"),
            ],
        );
        let files = |scope: SearchScope| -> Vec<String> {
            let found = search(&folder, &query("x"), &scope);
            found
                .into_iter()
                .map(|found| found.trim_end_matches(":1:1").to_string())
                .collect()
        };
        let mask = |mask: &str| SearchScope {
            file_mask: mask.into(),
            ..SearchScope::default()
        };
        let all = [
            "lib.rs",
            "lib_test.rs",
            "notes.md",
            "src/deep/util.rs",
            "src/main.rs",
        ];
        assert_eq!(files(SearchScope::default()), all);
        // Globs match names in any folder.
        let rust = ["lib.rs", "lib_test.rs", "src/deep/util.rs", "src/main.rs"];
        assert_eq!(files(mask("*.rs")), rust);
        assert_eq!(
            files(mask("*.rs, !*_test.rs")),
            ["lib.rs", "src/deep/util.rs", "src/main.rs"]
        );
        assert_eq!(files(mask("!*.rs")), ["notes.md"]);
        assert_eq!(files(mask("*.md,main.rs")), ["notes.md", "src/main.rs"]);
        // A folder of the project; paths are still from the root of the project.
        let src = SearchScope {
            folder: Some(folder.0.join("src")),
            file_mask: "util.*".into(),
            ..SearchScope::default()
        };
        assert_eq!(files(src.clone()), ["src/deep/util.rs"]);
        // Excludes are from the root of the project, also in a folder of it; `!` brings back.
        let excluded = |exclude: &[&str], scope: SearchScope| SearchScope {
            exclude: exclude.iter().map(|it| (*it).to_string()).collect(),
            ..scope
        };
        assert_eq!(
            files(excluded(&["src/deep"], src.clone())),
            Vec::<String>::new()
        );
        let without_deep = ["lib.rs", "lib_test.rs", "notes.md", "src/main.rs"];
        assert_eq!(files(excluded(&["deep/"], mask(""))), without_deep);
        let back = excluded(&["*.rs", "!main.rs"], mask(""));
        assert_eq!(files(back), ["notes.md", "src/main.rs"]);
        assert_eq!(
            files(excluded(&["a[b", "*.md"], mask(""))).len(),
            4,
            "a wrong one skipped"
        );
        let error = TextSearch::start(&folder.0, &query("x"), &mask("a[b"), HashMap::new());
        assert!(matches!(error, Err(SearchError::FileMask(_))));
    }

    #[test]
    fn a_file_mask_does_not_bring_back_what_git_ignores() {
        let files = [(".gitignore", "made.rs"), ("made.rs", "x"), ("a.rs", "x")];
        let folder = TestFolder::new("mask-ignored", &files);
        let scope = SearchScope {
            file_mask: "*.rs".into(),
            ..SearchScope::default()
        };
        assert_eq!(search(&folder, &query("x"), &scope), ["a.rs:1:1"]);
    }

    #[test]
    fn what_git_ignores_is_searched_if_it_is_asked_for() {
        let files = [
            (".gitignore", "target/"),
            (".ignore", "notes.md"),
            (".git/info/exclude", "own.rs"),
            (".git/config", "x"),
            ("target/.git/config", "x"),
            ("target/made.rs", "x"),
            ("target/deep/.gitignore", "*"),
            ("target/deep/.hidden.rs", "x"),
            ("notes.md", "x"),
            ("own.rs", "x"),
            ("a.rs", "x"),
        ];
        let folder = TestFolder::new("take-ignored", &files);
        let found = |file_mask: &str, exclude: &[&str], include_ignored| {
            let scope = SearchScope {
                file_mask: file_mask.into(),
                exclude: exclude.iter().map(ToString::to_string).collect(),
                include_ignored,
                ..SearchScope::default()
            };
            search(&folder, &query("x"), &scope).join(" ")
        };
        assert_eq!(found("", &[], false), "a.rs:1:1");
        let all = "a.rs:1:1 notes.md:1:1 own.rs:1:1 target/deep/.hidden.rs:1:1 target/made.rs:1:1";
        assert_eq!(found("", &[], true), all);
        // The fields and the settings go on counting.
        assert_eq!(
            found("*.rs, !deep", &[], true),
            "a.rs:1:1 own.rs:1:1 target/made.rs:1:1"
        );
        assert_eq!(found("", &["target", "*.md"], true), "a.rs:1:1 own.rs:1:1");
    }

    #[test]
    fn ignored_binary_and_too_large_files_are_skipped() {
        let folder = TestFolder::new(
            "skipped",
            &[
                (".gitignore", "target/\n"),
                ("target/out.rs", "needle"),
                ("image.png", "needle"),
                ("src/lib.rs", "needle"),
                (".git/config", "needle"),
            ],
        );
        // Not UTF-8, as binary files are.
        fs::write(folder.0.join("image.png"), b"needle\xff\x00").unwrap();
        // Over the limit; the rest of it is zeros, which is valid UTF-8, so only its size
        // keeps it out. Sparse: nothing is written to disk.
        fs::write(folder.0.join("large.txt"), "needle").unwrap();
        let large = fs::File::options()
            .write(true)
            .open(folder.0.join("large.txt"));
        large.unwrap().set_len(crate::MAX_FILE_SIZE + 1).unwrap();
        let found = search(&folder, &query("needle"), &SearchScope::default());
        assert_eq!(found, ["src/lib.rs:1:1"]);
    }

    #[test]
    fn given_the_files_a_search_finds_what_a_walk_of_them_does() {
        let folder = text_files("given");
        let all = ["src/c.rs", "a.rs", "b.md", "gone.rs", "a.rs"];
        let found = |query: &SearchQuery, scope: &SearchScope| -> Vec<FileMatches> {
            let names = all.map(str::to_owned).to_vec();
            let files = Arc::new(crate::LocalFiles);
            // In any order, and one twice: each is looked in once, as it is given.
            let given = Box::new(move |_: &AtomicBool, look: &mut dyn FnMut(String)| {
                names
                    .iter()
                    .rev()
                    .chain(names.first())
                    .cloned()
                    .for_each(look);
                Ok(())
            });
            let unsaved = HashMap::new();
            let search = TextSearch::start_in(&folder.0, query, scope, unsaved, files, given);
            let mut found: Vec<FileMatches> = search.unwrap().collect();
            found.sort_by(|a, b| walk_order(&a.path, &b.path));
            found
        };
        let walked = |query: &SearchQuery, scope: &SearchScope| -> Vec<FileMatches> {
            let search = TextSearch::start(&folder.0, query, scope, HashMap::new());
            search.unwrap().collect()
        };
        let everywhere = SearchScope::default();
        let in_src = SearchScope {
            folder: Some(folder.0.join("src")),
            ..SearchScope::default()
        };
        let masked = SearchScope {
            file_mask: "*.rs, !c*".into(),
            exclude: vec!["b.md".into()],
            ..SearchScope::default()
        };
        let mut queries = vec![query("foo"), query("FOO"), query("x")];
        queries.push(SearchQuery {
            regex: true,
            match_case: true,
            whole_word: true,
            ..query("[fF]oo")
        });
        for query in &queries {
            for scope in [&everywhere, &in_src, &masked] {
                let (given, walked) = (found(query, scope), walked(query, scope));
                assert_eq!(given, walked, "{query:?} {scope:?}");
            }
        }
        assert!(!found(&query("foo"), &everywhere).is_empty());

        // The candidates cannot be had: nothing is found, and why is kept.
        let files = Arc::new(crate::LocalFiles);
        let none =
            Box::new(|_: &AtomicBool, _: &mut dyn FnMut(String)| Err("no rg there".to_owned()));
        let unsaved = HashMap::new();
        let mut search =
            TextSearch::start_in(&folder.0, &query("foo"), &everywhere, unsaved, files, none)
                .unwrap();
        assert_eq!(search.next(), None);
        assert_eq!(search.problem().as_deref(), Some("no rg there"));
    }

    #[test]
    fn unsaved_edits_are_searched_instead_of_the_disk() {
        let folder = TestFolder::new("unsaved", &[("a.rs", "old"), ("b.rs", "old")]);
        let unsaved = HashMap::from([(folder.0.join("a.rs"), "new\nold".to_string())]);
        let search = TextSearch::start(&folder.0, &query("new"), &SearchScope::default(), unsaved);
        let found: Vec<_> = search.unwrap().collect();
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].path.as_str(), found[0].lines[0].line),
            ("a.rs", 0)
        );
    }

    #[test]
    fn a_cancelled_search_hands_out_nothing_more() {
        let files: Vec<_> = (0..200)
            .map(|n| (format!("f{n:03}.txt"), "match"))
            .collect();
        let files: Vec<_> = files
            .iter()
            .map(|(name, text)| (name.as_str(), *text))
            .collect();
        let folder = TestFolder::new("cancel", &files);
        let mut search = TextSearch::start(
            &folder.0,
            &query("match"),
            &SearchScope::default(),
            HashMap::new(),
        )
        .unwrap();
        assert_eq!(search.next().unwrap().path, "f000.txt");
        search.cancel();
        assert_eq!(search.next(), None);
        // Dropping a search (as a new query does) stops its thread: it finds its receiver
        // gone at the next file with a match.
        let search = TextSearch::start(
            &folder.0,
            &query("match"),
            &SearchScope::default(),
            HashMap::new(),
        )
        .unwrap();
        let cancelled = search.cancelled.clone();
        drop(search);
        assert!(cancelled.load(Ordering::Acquire));
    }

    #[test]
    fn files_are_read_at_once_and_given_in_order() {
        let found = |path: &Path| FileMatches {
            path: path.to_str().unwrap().into(),
            lines: Vec::new(),
        };
        let names = |count: usize| (0..count).map(|n| PathBuf::from(format!("{n}")));
        // The earlier ones take longer, and one of three has nothing.
        let read = |path: &Path| {
            let n: u64 = path.to_str()?.parse().ok()?;
            thread::sleep(std::time::Duration::from_micros(400 - n));
            (!n.is_multiple_of(3)).then(|| found(path))
        };
        let cancelled = AtomicBool::new(false);
        let (sender, results) = mpsc::sync_channel(400);
        find_in_order(names(400), read, &sender, &cancelled);
        drop(sender);
        let given: Vec<_> = results.iter().map(|file| file.path).collect();
        let expected = (0..400).filter(|n| n % 3 != 0).map(|n| n.to_string());
        assert_eq!(given, expected.collect::<Vec<_>>());

        // Nobody takes them: only so many are read. And then nobody is there: it ends.
        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (sender, results) = mpsc::sync_channel(1);
        let search = thread::spawn({
            let count = count.clone();
            move || {
                let read = |path: &Path| {
                    count.fetch_add(1, Ordering::AcqRel);
                    Some(found(path))
                };
                find_in_order(names(100_000), read, &sender, &AtomicBool::new(false));
            }
        });
        let most = 1 + 2 + WAITING_FILES + 1;
        assert_eq!(results.recv().unwrap().path, "0");
        thread::sleep(std::time::Duration::from_millis(100));
        assert!((1..=most).contains(&count.load(Ordering::Acquire)));
        drop(results);
        search.join().unwrap();
        assert!(count.load(Ordering::Acquire) <= most + MOST_READERS);
    }

    /// If reading fails as it should not, the search ends: nobody waits for ever.
    #[test]
    fn a_search_whose_readers_fail_ends() {
        let (sender, results) = mpsc::sync_channel(1);
        let search = thread::spawn(move || {
            let files = (0..10_000).map(|n| PathBuf::from(format!("{n}")));
            let read = |_: &Path| -> Option<FileMatches> { panic!("as it should not") };
            find_in_order(files, read, &sender, &AtomicBool::new(false));
        });
        assert!(results.recv().is_err());
        assert!(search.join().is_err());
    }

    #[test]
    fn lines_end_like_in_the_editor() {
        let split = |text| lines(text).collect::<Vec<_>>();
        assert_eq!(split("a\nb\r\nc\rd"), ["a", "b", "c", "d"]);
        assert_eq!(split("a\n"), ["a", ""]);
        assert_eq!(split(""), [""]);
    }

    #[test]
    fn replacements_are_literal_or_expand_captures() {
        let replace = |query: SearchQuery, template, line: &str, range: Range<usize>| {
            Replacer::new(&query, template)
                .unwrap()
                .replacement(line, range)
        };
        // Literal: `$1` is just text.
        assert_eq!(replace(query("foo"), "$1x", "a foo", 2..5), "$1x");
        let mut regex = query(r"(\w+)\((\d)\)");
        regex.regex = true;
        assert_eq!(replace(regex.clone(), "${2}_$1", "call f(3);", 5..9), "3_f");
        // The capture is made where the match is, not at the first place it could be.
        assert_eq!(replace(regex, "$1", "g(1) h(2)", 5..9), "h");
        let mut wrong = query("(");
        wrong.regex = true;
        assert!(Replacer::new(&wrong, "x").is_err());
    }

    #[test]
    fn line_starts_follow_the_line_endings() {
        assert_eq!(line_starts("a\nbb\r\nc\rd"), [0, 2, 6, 8]);
        assert_eq!(line_starts(""), [0]);
    }
}
