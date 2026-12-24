//! The test explorer's model: the tests plugins found in the projects of the open folder,
//! and what running them said. No UI and no plugin code: the plugin host feeds it what
//! plugins say through the `tests` interface (decision-35), and the explorer shows it.
//!
//! Tests are kept per plugin and project root, for the roots a plugin was asked about
//! ([`TestExplorer::add_root`]). A plugin says what the tests of a root are, all at once
//! ([`TestExplorer::set_items`]); each keeps its last result for as long as its id stays.
//! A run ([`TestExplorer::start_run`]) forgets the results of the tests it covers, takes
//! what the plugin reports of them, and ends with [`TestExplorer::finish`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};

/// Something that can be run, or that groups others: a test, a suite, a file, a module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestItem {
    /// The plugin's name for it, unique in its root.
    pub id: String,
    /// The id of the item it is under; without one it is at the top.
    pub parent: Option<String>,
    pub label: String,
    /// The file it is written in.
    pub file: Option<PathBuf>,
    /// Its line in that file, counted from zero.
    pub line: Option<u32>,
}

/// How a test is going, or went.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TestState {
    Running,
    Passed,
    Failed,
    Skipped,
}

/// What a plugin reported of a test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestResult {
    pub state: TestState,
    /// Why it failed, or was skipped.
    pub message: Option<String>,
    /// Where it failed, when that is not where the test is written.
    pub file: Option<PathBuf>,
    /// The line in `file`, counted from zero.
    pub line: Option<u32>,
    pub duration_ms: Option<u64>,
}

impl TestResult {
    /// A result that says only how the test went.
    #[must_use]
    pub fn of(state: TestState) -> Self {
        Self {
            state,
            message: None,
            file: None,
            line: None,
            duration_ms: None,
        }
    }
}

/// How many of the tests of a run passed, failed and were skipped, so far or in the end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TestSummary {
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
}

impl TestSummary {
    /// Whether nothing was reported of any test.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// As `2 passed, 1 failed, 1 skipped`, without what there is none of.
impl fmt::Display for TestSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_empty() {
            return f.write_str("no tests ran");
        }
        let counts = [
            (self.passed, "passed"),
            (self.failed, "failed"),
            (self.skipped, "skipped"),
        ];
        let said = counts.iter().filter(|(count, _)| *count > 0);
        let said: Vec<String> = said.map(|(count, how)| format!("{count} {how}")).collect();
        f.write_str(&said.join(", "))
    }
}

/// Names a run. Never given twice by one explorer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RunId(pub u64);

/// The tests a plugin found in a project root.
#[derive(Debug)]
pub struct TestRoot {
    owner: String,
    root: PathBuf,
    /// The items that were taken, in the order the plugin gave them.
    items: Vec<TestItem>,
    by_id: HashMap<String, usize>,
    /// For each item, and for the top (`None`), which items are right under it.
    children: HashMap<Option<String>, Vec<usize>>,
    /// What was last reported of each test.
    results: HashMap<String, TestResult>,
    /// Which lines of its files the last run with coverage ran, by file.
    coverage: BTreeMap<PathBuf, FileCoverage>,
}

impl TestRoot {
    /// The files the last run with coverage said something of, in the order of their
    /// paths, and the lines of each.
    pub fn coverage(&self) -> impl Iterator<Item = (&Path, &FileCoverage)> {
        self.coverage
            .iter()
            .map(|(file, lines)| (file.as_path(), lines))
    }

    /// The id of the plugin that finds its tests.
    #[must_use]
    pub fn owner(&self) -> &str {
        &self.owner
    }

    /// The folder of the project.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Whether the plugin has found no tests in it, or has not answered yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    #[must_use]
    pub fn item(&self, id: &str) -> Option<&TestItem> {
        self.by_id.get(id).map(|at| &self.items[*at])
    }

    /// Every item, in the plugin's order.
    pub fn items(&self) -> impl Iterator<Item = &TestItem> {
        self.items.iter()
    }

    /// The items right under `parent`, or at the top without one, in the plugin's order.
    pub fn children(&self, parent: Option<&str>) -> impl Iterator<Item = &TestItem> {
        let under = self.children.get(&parent.map(str::to_string));
        under.into_iter().flatten().map(|at| &self.items[*at])
    }

    /// What the plugin last reported of `id` itself.
    #[must_use]
    pub fn result(&self, id: &str) -> Option<&TestResult> {
        self.results.get(id)
    }

    /// How `id` stands: what was reported of it or, for a group nothing was reported of,
    /// what follows from the items under it: failed if one failed, else running if one
    /// is, else passed if one passed, else skipped if one was. `None` if it was not run.
    #[must_use]
    pub fn state(&self, id: &str) -> Option<TestState> {
        if let Some(result) = self.results.get(id) {
            return Some(result.state);
        }
        let under: HashSet<TestState> = self
            .children(Some(id))
            .filter_map(|child| self.state(&child.id))
            .collect();
        let order = [
            TestState::Failed,
            TestState::Running,
            TestState::Passed,
            TestState::Skipped,
        ];
        order.into_iter().find(|state| under.contains(state))
    }

    /// `ids` and everything under them; every item if there are none.
    fn covered(&self, ids: &[String]) -> HashSet<String> {
        if ids.is_empty() {
            return self.by_id.keys().cloned().collect();
        }
        let mut covered = HashSet::new();
        let mut left: Vec<&str> = ids.iter().map(String::as_str).collect();
        while let Some(id) = left.pop() {
            if self.by_id.contains_key(id) && covered.insert(id.to_string()) {
                left.extend(self.children(Some(id)).map(|child| child.id.as_str()));
            }
        }
        covered
    }

    /// Replaces the items. One whose id was already used, or whose parent is not in the
    /// list or is under itself, is left out with everything under it. Results stay with
    /// the ids that are still there.
    fn set_items(&mut self, items: Vec<TestItem>) {
        // The first with an id is the one that has it.
        let mut first: HashMap<&str, usize> = HashMap::new();
        for (at, item) in items.iter().enumerate() {
            first.entry(&item.id).or_insert(at);
        }
        // An item is taken if the way up from it reaches the top.
        let mut taken: Vec<Option<bool>> = vec![None; items.len()];
        for start in 0..items.len() {
            let mut way = Vec::new();
            let mut at = start;
            let reaches = loop {
                if let Some(known) = taken[at] {
                    break known;
                }
                if first[items[at].id.as_str()] != at || way.contains(&at) {
                    break false;
                }
                way.push(at);
                match &items[at].parent {
                    None => break true,
                    Some(parent) => match first.get(parent.as_str()) {
                        Some(parent) => at = *parent,
                        None => break false,
                    },
                }
            };
            for at in way {
                taken[at] = Some(reaches);
            }
            taken[start].get_or_insert(false);
        }
        let mut taken = taken.into_iter();
        let items: Vec<TestItem> = items
            .into_iter()
            .filter(|_| taken.next() == Some(Some(true)))
            .collect();
        self.by_id.clear();
        self.children.clear();
        for (at, item) in items.iter().enumerate() {
            self.by_id.insert(item.id.clone(), at);
            let under = self.children.entry(item.parent.clone()).or_default();
            under.push(at);
        }
        self.results.retain(|id, _| self.by_id.contains_key(id));
        self.items = items;
    }
}

/// The lines of a file that can be run, and how often the tests ran each.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileCoverage {
    /// By line, the first being 0: how often it was run.
    lines: BTreeMap<u32, u64>,
}

impl FileCoverage {
    /// From lines and how often each was run; a line said twice counts as its last.
    pub fn new(lines: impl IntoIterator<Item = (u32, u64)>) -> Self {
        Self {
            lines: lines.into_iter().collect(),
        }
    }

    /// How often `line` was run; `None` for a line that cannot be run.
    #[must_use]
    pub fn hits(&self, line: u32) -> Option<u64> {
        self.lines.get(&line).copied()
    }

    /// The lines that can be run, in order, and how often each was.
    pub fn lines(&self) -> impl Iterator<Item = (u32, u64)> + '_ {
        self.lines.iter().map(|(line, hits)| (*line, *hits))
    }

    /// How many lines were run, and how many can be.
    #[must_use]
    pub fn counts(&self) -> (usize, usize) {
        let run = self.lines.values().filter(|hits| **hits > 0).count();
        (run, self.lines.len())
    }

    /// How much of it was run, of 100, rounded down, so that only a file with every line
    /// run says 100. `None` for a file with no line that can be run.
    #[must_use]
    pub fn percent(&self) -> Option<u8> {
        let (run, all) = self.counts();
        (all > 0).then(|| u8::try_from(run * 100 / all).unwrap_or(100))
    }
}

/// One run of tests of a root.
#[derive(Debug)]
pub struct TestRun {
    pub id: RunId,
    owner: String,
    root: PathBuf,
    /// What the run printed so far.
    output: String,
    finished: bool,
    /// The tests it was started on, with everything under them.
    covered: HashSet<String>,
    /// Whether it was started on every test: also those found since.
    all: bool,
    /// Whether it measures which lines the tests run.
    coverage: bool,
}

impl TestRun {
    /// The id of the plugin that runs it.
    #[must_use]
    pub fn owner(&self) -> &str {
        &self.owner
    }

    /// The folder of the project whose tests it runs.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    #[must_use]
    pub fn output(&self) -> &str {
        &self.output
    }

    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Whether it measures which lines the tests run.
    #[must_use]
    pub fn with_coverage(&self) -> bool {
        self.coverage
    }

    /// Whether `test` is one of those it was started on, or under one.
    #[must_use]
    pub fn covers(&self, test: &str) -> bool {
        self.all || self.covered.contains(test)
    }
}

/// The tests of the open folder, and their runs.
#[derive(Debug, Default)]
pub struct TestExplorer {
    roots: Vec<TestRoot>,
    /// Those going on and, for each root, the last one that finished.
    runs: Vec<TestRun>,
    runs_started: u64,
}

impl TestExplorer {
    /// The plugin `owner` is asked what the tests of the project at `root` are: from now
    /// on what it says of that root is taken. Nothing, if it already was.
    pub fn add_root(&mut self, owner: &str, root: &Path) {
        if self.root(owner, root).is_none() {
            self.roots.push(TestRoot {
                owner: owner.to_string(),
                root: root.to_path_buf(),
                items: Vec::new(),
                by_id: HashMap::new(),
                children: HashMap::new(),
                results: HashMap::new(),
                coverage: BTreeMap::new(),
            });
        }
    }

    /// The project at `root` is gone, or `owner` no longer finds tests in it: its tests
    /// and its runs are forgotten.
    pub fn remove_root(&mut self, owner: &str, root: &Path) {
        self.roots
            .retain(|it| !(it.owner == owner && it.root == root));
        self.runs
            .retain(|run| !(run.owner == owner && run.root == root));
    }

    /// The plugin `owner` is gone, with all its roots.
    pub fn remove_owner(&mut self, owner: &str) {
        self.roots.retain(|it| it.owner != owner);
        self.runs.retain(|run| run.owner != owner);
    }

    /// The roots, in the order they were added.
    pub fn roots(&self) -> impl Iterator<Item = &TestRoot> {
        self.roots.iter()
    }

    #[must_use]
    pub fn root(&self, owner: &str, root: &Path) -> Option<&TestRoot> {
        let mut roots = self.roots.iter();
        roots.find(|it| it.owner == owner && it.root == root)
    }

    fn root_mut(&mut self, owner: &str, root: &Path) -> Option<&mut TestRoot> {
        let mut roots = self.roots.iter_mut();
        roots.find(|it| it.owner == owner && it.root == root)
    }

    /// The plugin `owner` says what the tests of `root` are: they replace those it said
    /// before. Whether it was taken: not for a root it was not asked about.
    pub fn set_items(&mut self, owner: &str, root: &Path, items: Vec<TestItem>) -> bool {
        let found = self.root_mut(owner, root);
        found.map(|root| root.set_items(items)).is_some()
    }

    /// Starts a run of `tests` of a root, each standing for everything under it, or of
    /// every test with none: what was known of how they went is forgotten. An earlier run
    /// of the root that finished is forgotten too. `None` for a root that is not there.
    pub fn start_run(&mut self, owner: &str, root: &Path, tests: &[String]) -> Option<RunId> {
        self.start(owner, root, tests, false)
    }

    /// As [`Self::start_run`], for a run that measures which lines the tests run: what
    /// was known of the lines of the root's files is forgotten.
    pub fn start_coverage_run(
        &mut self,
        owner: &str,
        root: &Path,
        tests: &[String],
    ) -> Option<RunId> {
        self.start(owner, root, tests, true)
    }

    fn start(
        &mut self,
        owner: &str,
        root: &Path,
        tests: &[String],
        coverage: bool,
    ) -> Option<RunId> {
        let found = self.root_mut(owner, root)?;
        let covered = found.covered(tests);
        found.results.retain(|id, _| !covered.contains(id));
        if coverage {
            found.coverage.clear();
        }
        let of_root = |run: &TestRun| run.owner == owner && run.root == root;
        self.runs.retain(|run| !(run.finished && of_root(run)));
        self.runs_started += 1;
        let id = RunId(self.runs_started);
        self.runs.push(TestRun {
            id,
            owner: owner.to_string(),
            root: root.to_path_buf(),
            output: String::new(),
            finished: false,
            covered,
            all: tests.is_empty(),
            coverage,
        });
        Some(id)
    }

    /// The plugin `owner` says which lines of `file` the tests of the run `id` ran: it
    /// replaces what was known of the file. Whether it was taken: only for a run with
    /// coverage of its own that is going, and a file in the root of the run.
    pub fn cover(&mut self, owner: &str, id: RunId, file: &Path, lines: FileCoverage) -> bool {
        let Some(run) = self.going(owner, id).filter(|run| run.coverage) else {
            return false;
        };
        let root = run.root.clone();
        if !file.starts_with(&root) {
            return false;
        }
        let Some(root) = self.root_mut(owner, &root) else {
            return false;
        };
        root.coverage.insert(file.to_path_buf(), lines);
        true
    }

    /// Which lines of `file` the tests ran, by the last run with coverage of a root that
    /// said so.
    #[must_use]
    pub fn coverage_of(&self, file: &Path) -> Option<&FileCoverage> {
        self.roots.iter().find_map(|root| root.coverage.get(file))
    }

    /// What is known of the lines of `file` is forgotten: it is no longer the file that
    /// was measured. Whether something was known.
    pub fn forget_coverage_of(&mut self, file: &Path) -> bool {
        let mut any = false;
        for root in &mut self.roots {
            any |= root.coverage.remove(file).is_some();
        }
        any
    }

    /// What is known of the lines the tests ran is forgotten, in every root. Whether
    /// something was known.
    pub fn clear_coverage(&mut self) -> bool {
        let any = self.roots.iter().any(|root| !root.coverage.is_empty());
        self.roots.iter_mut().for_each(|root| root.coverage.clear());
        any
    }

    /// The runs going on and, for each root, the last one that finished.
    pub fn runs(&self) -> impl Iterator<Item = &TestRun> {
        self.runs.iter()
    }

    #[must_use]
    pub fn run(&self, id: RunId) -> Option<&TestRun> {
        self.runs.iter().find(|run| run.id == id)
    }

    /// How the tests of the run `id` stand: those it covers that group no others, by what
    /// was last reported of each. `None` for a run that is not kept, or whose root is gone.
    #[must_use]
    pub fn summary(&self, id: RunId) -> Option<TestSummary> {
        let run = self.run(id)?;
        let root = self.root(&run.owner, &run.root)?;
        let mut summary = TestSummary::default();
        for (test, result) in &root.results {
            if !run.covers(test) || root.children(Some(test)).next().is_some() {
                continue;
            }
            match result.state {
                TestState::Passed => summary.passed += 1,
                TestState::Failed => summary.failed += 1,
                TestState::Skipped => summary.skipped += 1,
                TestState::Running => {}
            }
        }
        Some(summary)
    }

    /// The run `id` if it is `owner`'s and goes on.
    fn going(&mut self, owner: &str, id: RunId) -> Option<&mut TestRun> {
        let mut runs = self.runs.iter_mut();
        runs.find(|run| run.id == id && run.owner == owner && !run.finished)
    }

    /// The plugin `owner` says how `test` is going, or went, in the run `id`: the last
    /// report of a test counts. Whether it was taken: not for a run that is finished,
    /// unknown or another plugin's, nor for a test that is not among the root's.
    pub fn report(&mut self, owner: &str, id: RunId, test: &str, result: TestResult) -> bool {
        let Some(run) = self.going(owner, id) else {
            return false;
        };
        let root = run.root.clone();
        let Some(root) = self.root_mut(owner, &root) else {
            return false;
        };
        if !root.by_id.contains_key(test) {
            return false;
        }
        root.results.insert(test.to_string(), result);
        true
    }

    /// The plugin `owner` passes on what the run `id` printed. Whether it was taken.
    pub fn output(&mut self, owner: &str, id: RunId, text: &str) -> bool {
        let run = self.going(owner, id);
        run.map(|run| run.output.push_str(text)).is_some()
    }

    /// The plugin `owner` ends the run `id`: tests of its root still said to be running
    /// count as not run. Whether there was such a run going on.
    pub fn finish(&mut self, owner: &str, id: RunId) -> bool {
        let Some(run) = self.going(owner, id) else {
            return false;
        };
        run.finished = true;
        let root = run.root.clone();
        // Another run of the root may still be going: what it runs stays as it is.
        let others: Vec<&TestRun> = self.runs.iter().filter(|run| !run.finished).collect();
        let still = |test: &str| {
            others
                .iter()
                .any(|run| run.root == root && run.covers(test))
        };
        let stale: Vec<String> = match self.root(owner, &root) {
            Some(root) => {
                let running =
                    |(_, result): &(&String, &TestResult)| result.state == TestState::Running;
                let ids = root.results.iter().filter(running).map(|(id, _)| id);
                ids.filter(|id| !still(id)).cloned().collect()
            }
            None => Vec::new(),
        };
        if let Some(root) = self.root_mut(owner, &root) {
            root.results.retain(|id, _| !stale.contains(id));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, parent: Option<&str>) -> TestItem {
        TestItem {
            id: id.to_string(),
            parent: parent.map(str::to_string),
            label: id.to_uppercase(),
            file: Some(PathBuf::from("/p/src/lib.rs")),
            line: Some(3),
        }
    }

    /// The ids under `parent`, in order.
    fn under(root: &TestRoot, parent: Option<&str>) -> Vec<String> {
        root.children(parent).map(|item| item.id.clone()).collect()
    }

    fn explorer(items: Vec<TestItem>) -> TestExplorer {
        let mut explorer = TestExplorer::default();
        explorer.add_root("rust", Path::new("/p"));
        assert!(explorer.set_items("rust", Path::new("/p"), items));
        explorer
    }

    const P: &str = "/p";

    #[test]
    fn the_items_of_a_root_are_a_tree_replaced_whole() {
        let items = vec![
            // A child may come before its parent.
            item("a::one", Some("a")),
            item("a", None),
            item("a::two", Some("a")),
            item("b", None),
        ];
        let mut explorer = explorer(items);
        let root = explorer.root("rust", Path::new(P)).unwrap();
        assert_eq!(under(root, None), ["a", "b"]);
        assert_eq!(under(root, Some("a")), ["a::one", "a::two"]);
        assert_eq!(under(root, Some("b")), [""; 0]);
        assert_eq!(root.item("a::two").unwrap().label, "A::TWO");
        assert!(root.item("c").is_none());

        // Only for a root the plugin was asked about.
        assert!(!explorer.set_items("python", Path::new(P), vec![item("x", None)]));
        assert!(!explorer.set_items("rust", Path::new("/q"), vec![item("x", None)]));

        // The next list replaces it; an empty one is a project without tests.
        assert!(explorer.set_items("rust", Path::new(P), vec![item("c", None)]));
        let root = explorer.root("rust", Path::new(P)).unwrap();
        assert_eq!(under(root, None), ["c"]);
        assert!(root.item("a").is_none());
        assert!(explorer.set_items("rust", Path::new(P), Vec::new()));
        assert!(explorer.root("rust", Path::new(P)).unwrap().is_empty());

        explorer.remove_root("rust", Path::new(P));
        assert!(explorer.roots().next().is_none());
    }

    #[test]
    fn broken_items_are_left_out_with_what_is_under_them() {
        let items = vec![
            item("a", None),
            // The id is taken: this one is left out, and `a` keeps its children.
            item("a", Some("b")),
            item("a::one", Some("a")),
            // No such parent, and what is under it.
            item("lost", Some("nowhere")),
            item("lost::one", Some("lost")),
            // Under itself, each under the other, and what is under them.
            item("self", Some("self")),
            item("x", Some("y")),
            item("y", Some("x")),
            item("x::one", Some("x")),
            item("b", None),
        ];
        let explorer = explorer(items);
        let root = explorer.root("rust", Path::new(P)).unwrap();
        assert_eq!(under(root, None), ["a", "b"]);
        assert_eq!(under(root, Some("a")), ["a::one"]);
        for id in ["lost", "lost::one", "self", "x", "y", "x::one"] {
            assert!(root.item(id).is_none(), "{id}");
        }
    }

    #[test]
    fn a_run_records_what_is_reported_of_each_test_until_it_is_finished() {
        let items = vec![
            item("a", None),
            item("a::one", Some("a")),
            item("a::two", Some("a")),
            item("b", None),
        ];
        let mut explorer = explorer(items);
        let p = Path::new(P);
        let state = |explorer: &TestExplorer, id: &str| explorer.root("rust", p).unwrap().state(id);
        let passed = TestResult::of(TestState::Passed);
        let running = TestResult::of(TestState::Running);
        assert_eq!(state(&explorer, "a"), None);
        assert!(explorer.start_run("rust", Path::new("/q"), &[]).is_none());

        let run = explorer.start_run("rust", p, &[]).unwrap();
        assert!(explorer.report("rust", run, "a::one", running.clone()));
        assert!(explorer.report("rust", run, "a::two", running.clone()));
        // A group stands as what is under it does, unless something is reported of it.
        assert_eq!(state(&explorer, "a"), Some(TestState::Running));
        // The last report of a test counts.
        assert!(explorer.report("rust", run, "a::one", passed.clone()));
        assert_eq!(state(&explorer, "a::one"), Some(TestState::Passed));
        let failed = TestResult {
            message: Some("left: 1, right: 2".into()),
            file: Some("/p/src/other.rs".into()),
            line: Some(9),
            duration_ms: Some(12),
            ..TestResult::of(TestState::Failed)
        };
        assert!(explorer.report("rust", run, "b", failed.clone()));
        assert_eq!(explorer.root("rust", p).unwrap().result("b"), Some(&failed));
        // Not for a test that is not there, nor from another plugin.
        assert!(!explorer.report("rust", run, "c", passed.clone()));
        assert!(!explorer.report("python", run, "b", passed.clone()));
        assert!(!explorer.report("rust", RunId(99), "b", passed.clone()));

        assert!(explorer.output("rust", run, "running 3 tests\n"));
        assert!(explorer.output("rust", run, "done\n"));
        assert!(!explorer.output("python", run, "no"));

        // Finished: what was still running was not run, and no more is taken.
        assert!(!explorer.finish("python", run));
        assert!(explorer.finish("rust", run));
        assert_eq!(state(&explorer, "a::two"), None);
        assert_eq!(state(&explorer, "a"), Some(TestState::Passed));
        assert!(!explorer.report("rust", run, "a::two", passed.clone()));
        assert!(!explorer.output("rust", run, "late"));
        assert!(!explorer.finish("rust", run));
        let kept = explorer.run(run).unwrap();
        assert!(kept.is_finished());
        assert_eq!(kept.output(), "running 3 tests\ndone\n");

        // The results stay with the tests that are still there after a new list.
        let items = vec![item("b", None), item("a::one", None)];
        assert!(explorer.set_items("rust", p, items));
        assert_eq!(state(&explorer, "b"), Some(TestState::Failed));
        assert_eq!(state(&explorer, "a::one"), Some(TestState::Passed));
    }

    #[test]
    fn a_run_forgets_the_results_of_what_it_covers_and_the_last_finished_run() {
        let items = vec![
            item("a", None),
            item("a::one", Some("a")),
            item("b", None),
            item("b::one", Some("b")),
        ];
        let mut explorer = explorer(items);
        let p = Path::new(P);
        let state = |explorer: &TestExplorer, id: &str| explorer.root("rust", p).unwrap().state(id);
        let passed = TestResult::of(TestState::Passed);
        let first = explorer.start_run("rust", p, &[]).unwrap();
        for id in ["a", "a::one", "b::one"] {
            assert!(explorer.report("rust", first, id, passed.clone()));
        }
        // A skipped test under a group reported as passed leaves it passed.
        let skipped = TestResult::of(TestState::Skipped);
        assert!(explorer.report("rust", first, "a::one", skipped));
        assert_eq!(state(&explorer, "a"), Some(TestState::Passed));
        assert!(explorer.finish("rust", first));

        // A run of `a` covers what is under it, and nothing of `b`.
        let second = explorer.start_run("rust", p, &["a".to_string()]).unwrap();
        assert_ne!(first, second);
        assert!(explorer.run(first).is_none());
        let run = explorer.run(second).unwrap();
        assert!(run.covers("a::one") && !run.covers("b::one"));
        assert_eq!((run.owner(), run.root()), ("rust", p));
        assert_eq!(state(&explorer, "a"), None);
        assert_eq!(state(&explorer, "a::one"), None);
        assert_eq!(state(&explorer, "b"), Some(TestState::Passed));

        // Two runs at once: the end of one leaves what the other is running.
        let third = explorer.start_run("rust", p, &["b".to_string()]).unwrap();
        let running = TestResult::of(TestState::Running);
        assert!(explorer.report("rust", second, "a::one", running.clone()));
        assert!(explorer.report("rust", third, "b::one", running));
        assert!(explorer.finish("rust", second));
        assert_eq!(state(&explorer, "a::one"), None);
        assert_eq!(state(&explorer, "b::one"), Some(TestState::Running));
        assert_eq!(explorer.runs().count(), 2);

        // The summary of a run counts the tests it covers, not the groups.
        let passed = TestResult::of(TestState::Passed);
        let failed = TestResult::of(TestState::Failed);
        assert_eq!(explorer.summary(third).unwrap().to_string(), "no tests ran");
        assert!(explorer.report("rust", third, "b", failed.clone()));
        assert!(explorer.report("rust", third, "b::one", failed));
        assert!(explorer.finish("rust", third));
        let summary = explorer.summary(third).unwrap();
        assert_eq!((summary.passed, summary.failed, summary.skipped), (0, 1, 0));
        let all = explorer.start_run("rust", p, &[]).unwrap();
        assert!(explorer.report("rust", all, "a::one", passed));
        let skipped = TestResult::of(TestState::Skipped);
        assert!(explorer.report("rust", all, "b::one", skipped));
        let summary = explorer.summary(all).unwrap();
        assert_eq!(summary.to_string(), "1 passed, 1 skipped");
        assert!(explorer.summary(third).is_none());
        assert!(explorer.finish("rust", all));

        // A plugin that is gone takes its roots and runs with it.
        explorer.remove_owner("rust");
        assert_eq!(explorer.runs().count(), 0);
        assert!(explorer.root("rust", p).is_none());
    }

    #[test]
    fn a_run_with_coverage_says_which_lines_of_the_roots_files_were_run() {
        let mut explorer = explorer(vec![item("a", None)]);
        let root = Path::new("/p");
        let (lib, main) = (Path::new("/p/src/lib.rs"), Path::new("/p/src/main.rs"));
        let lines = |all: &[(u32, u64)]| FileCoverage::new(all.iter().copied());

        // Only a run with coverage, of its own plugin, that is going, takes it; and only
        // for a file of its root.
        let plain = explorer.start_run("rust", root, &[]).unwrap();
        assert!(!explorer.run(plain).unwrap().with_coverage());
        assert!(!explorer.cover("rust", plain, lib, lines(&[(0, 1)])));
        let run = explorer.start_coverage_run("rust", root, &[]).unwrap();
        assert!(explorer.run(run).unwrap().with_coverage());
        assert!(!explorer.cover("go", run, lib, lines(&[(0, 1)])));
        assert!(!explorer.cover("rust", run, Path::new("/q/a.rs"), lines(&[(0, 1)])));
        assert!(explorer.cover("rust", run, lib, lines(&[(0, 1)])));
        // What is said of a file replaces what was said of it; a line twice is its last.
        assert!(explorer.cover("rust", run, lib, lines(&[(0, 3), (1, 0), (4, 2), (4, 0)])));
        assert!(explorer.cover("rust", run, main, lines(&[])));
        let covered = explorer.coverage_of(lib).unwrap();
        assert_eq!(
            covered.lines().collect::<Vec<_>>(),
            [(0, 3), (1, 0), (4, 0)]
        );
        assert_eq!(
            (covered.hits(0), covered.hits(1), covered.hits(2)),
            (Some(3), Some(0), None)
        );
        // How much of it was run: rounded down, and nothing of a file with no lines.
        assert_eq!((covered.counts(), covered.percent()), ((1, 3), Some(33)));
        assert_eq!(explorer.coverage_of(main).unwrap().percent(), None);
        assert_eq!(lines(&[(0, 1), (1, 1)]).percent(), Some(100));
        let listed = |explorer: &TestExplorer| -> Vec<PathBuf> {
            let root = explorer.root("rust", root).unwrap();
            root.coverage()
                .map(|(file, _)| file.to_path_buf())
                .collect()
        };
        assert_eq!(listed(&explorer), [lib, main]);

        // It stays after the run, and through a run without coverage; the next run with
        // coverage starts from nothing. Nothing is taken once the run is finished.
        assert!(explorer.finish("rust", run));
        assert!(!explorer.cover("rust", run, lib, lines(&[(0, 1)])));
        explorer.start_run("rust", root, &[]).unwrap();
        assert_eq!(listed(&explorer).len(), 2);
        // An edited file is no longer the one that was measured.
        assert!(explorer.forget_coverage_of(main) && !explorer.forget_coverage_of(main));
        assert_eq!(listed(&explorer), [lib]);
        explorer.start_coverage_run("rust", root, &[]).unwrap();
        assert_eq!(explorer.coverage_of(lib), None);
        assert!(!explorer.clear_coverage());
    }
}
