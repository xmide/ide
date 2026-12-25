//! Tests: what is known of the tests of the open projects, and who finds and runs them.
//!
//! [`Tests`] is a GPUI global with the model (`xm_tests`) and the test providers. Whoever
//! can find and run the tests of some kinds of project (a plugin, from its manifest,
//! decision-35) registers as a provider, with a way to be asked; what it answers, whenever
//! it does, it puts into the model ([`Tests::explorer_mut`]).
//!
//! Each workspace keeps the model in step with its project roots
//! ([`Workspace::project_roots`]): a root of a kind a provider names is added and its
//! provider asked what its tests are, and asked again when the files of the folder
//! changed; a root that is gone is removed, once no window has it.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Context, Global, SharedString};
use xm_project::ProjectRoot;
use xm_tests::{RunId, TestExplorer, TestRun};

use crate::project_roots::RootWindows;
use crate::{DuplicateId, OutputChannels, Workspace};

/// What a test provider is asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestRequest {
    /// What the tests of the project at `root` are, a root of the kind `kind`. The answer
    /// is put into the model ([`TestExplorer::set_items`]), now or later.
    Discover { root: PathBuf, kind: String },
    /// To run tests of a root, each standing for everything under it, or every test with
    /// none, as `run`. How it goes is put into the model, and always its end
    /// ([`TestExplorer::finish`]).
    Run {
        run: RunId,
        root: PathBuf,
        tests: Vec<String>,
    },
    /// As `Run`, for a run with coverage (decision-86): the provider also says which lines
    /// the tests ran, which is put into the model ([`TestExplorer::cover`]). Only asked
    /// of a provider that said it can ([`Tests::set_covers`]).
    Cover {
        run: RunId,
        root: PathBuf,
        tests: Vec<String>,
    },
    /// To have one test of a root debugged, as `run` (decision-52): the provider says what
    /// to debug, which is taken with [`Tests::take_debugged`], and ends the run.
    Debug {
        run: RunId,
        root: PathBuf,
        test: String,
    },
    /// To stop a run, which the provider still ends.
    Cancel(RunId),
}

type Ask = Rc<dyn Fn(TestRequest, &mut App)>;

struct TestProvider {
    owner: Arc<str>,
    /// The ids of the owner's project kinds it finds tests in.
    kinds: Vec<String>,
    /// Whether it can be asked to have a test debugged.
    debugs: bool,
    /// Whether it can be asked for a run with coverage.
    covers: bool,
    ask: Ask,
}

/// The tests of the open projects, and their providers.
#[derive(Default)]
pub struct Tests {
    explorer: TestExplorer,
    providers: Vec<TestProvider>,
    /// The runs that are to have a test debugged, and the id of the test of each, until
    /// the provider has said what to debug.
    debugged: Vec<(RunId, String)>,
    /// How many times the providers changed.
    version: u64,
    /// In how many windows each root of the model is.
    windows: RootWindows,
}

impl Global for Tests {}

impl Tests {
    /// What is known: the tests of each root, and the runs.
    pub fn explorer(&self) -> &TestExplorer {
        &self.explorer
    }

    /// Makes `owner` the provider of the tests of its project kinds `kinds`: `ask` puts a
    /// request to it, and must not wait for the answer. An owner is a provider once.
    pub fn register(
        &mut self,
        owner: &str,
        kinds: Vec<String>,
        ask: impl Fn(TestRequest, &mut App) + 'static,
    ) -> Result<(), DuplicateId> {
        if self.providers.iter().any(|it| &*it.owner == owner) {
            return Err(DuplicateId(owner.to_string().into()));
        }
        self.providers.push(TestProvider {
            owner: owner.into(),
            kinds,
            debugs: false,
            covers: false,
            ask: Rc::new(ask),
        });
        self.version += 1;
        Ok(())
    }

    /// `owner` no longer provides tests, as when a plugin is unloaded: its tests and its
    /// runs are forgotten. Returns whether it was a provider.
    pub fn unregister_owner(&mut self, owner: &str) -> bool {
        let before = self.providers.len();
        self.providers.retain(|it| &*it.owner != owner);
        self.explorer.remove_owner(owner);
        let removed = self.providers.len() != before;
        if removed {
            self.version += 1;
        }
        removed
    }

    /// The provider `owner` can be asked to have a single test debugged.
    pub fn set_debugs(&mut self, owner: &str) {
        let mut providers = self.providers.iter_mut();
        if let Some(provider) = providers.find(|it| &*it.owner == owner) {
            provider.debugs = true;
            self.version += 1;
        }
    }

    /// The provider `owner` can be asked for runs with coverage.
    pub fn set_covers(&mut self, owner: &str) {
        let mut providers = self.providers.iter_mut();
        if let Some(provider) = providers.find(|it| &*it.owner == owner) {
            provider.covers = true;
            self.version += 1;
        }
    }

    /// Whether the tests of `owner` can be run with coverage.
    pub fn covers(&self, owner: &str) -> bool {
        let mut providers = self.providers.iter();
        providers.any(|it| &*it.owner == owner && it.covers)
    }

    /// Whether the tests of `owner` can be debugged.
    pub fn debugs(&self, owner: &str) -> bool {
        let mut providers = self.providers.iter();
        providers.any(|it| &*it.owner == owner && it.debugs)
    }

    /// The provider `owner` says what to debug for its run `run`: where, the folder of
    /// the root, and the name of the test for the user. Once for a run, one started with
    /// [`debug_test`] that is still going; `None` otherwise.
    pub fn take_debugged(&mut self, owner: &str, run: RunId) -> Option<(PathBuf, String)> {
        self.debugged.retain(|(run, _)| {
            let going = self.explorer.run(*run).filter(|run| !run.is_finished());
            going.is_some()
        });
        let at = self.debugged.iter().position(|(it, _)| *it == run)?;
        let going = self.explorer.run(run).filter(|run| run.owner() == owner)?;
        let root = going.root().to_path_buf();
        let (_, test) = self.debugged.remove(at);
        let item = self.explorer.root(owner, &root)?.item(&test)?;
        Some((root, item.label.clone()))
    }

    fn ask_of(&self, owner: &str) -> Option<Ask> {
        let mut providers = self.providers.iter();
        let provider = providers.find(|it| &*it.owner == owner)?;
        Some(provider.ask.clone())
    }

    /// The model, for what a provider says: the tests of a root it was asked about, and
    /// how a run of them goes and ends. The model drops what does not fit it.
    pub fn explorer_mut(&mut self) -> &mut TestExplorer {
        &mut self.explorer
    }
}

/// The id of the output channel of a root's runs.
fn test_channel(owner: &str, root: &Path) -> SharedString {
    format!("tests:{owner}:{}", root.display()).into()
}

/// Starts a run of tests of the root `root` of the provider `owner`: `tests` are ids of its
/// items, each standing for everything under it, or none for every test. `None` if there
/// is no such root or provider. What the run prints goes to the output channel of the
/// root, `Tests: <folder>`, which is emptied first unless another run of the root is going.
pub fn run_tests(owner: &str, root: &Path, tests: Vec<String>, cx: &mut App) -> Option<RunId> {
    let (run, ask) = start_run(owner, root, &tests, cx)?;
    let root = root.to_path_buf();
    ask(TestRequest::Run { run, root, tests }, cx);
    Some(run)
}

/// As [`run_tests`], with coverage (decision-86): the provider also says which lines the
/// tests ran, and what was known of the lines of the root's files is forgotten first.
/// `None` too if the provider does not run tests with coverage.
pub fn cover_tests(owner: &str, root: &Path, tests: Vec<String>, cx: &mut App) -> Option<RunId> {
    let all = cx.default_global::<Tests>();
    if !all.covers(owner) {
        return None;
    }
    let ask = all.ask_of(owner)?;
    let run = all.explorer.start_coverage_run(owner, root, &tests)?;
    open_test_channel(owner, root, run, cx);
    let root = root.to_path_buf();
    ask(TestRequest::Cover { run, root, tests }, cx);
    Some(run)
}

/// The provider `owner` says which lines of `file` the tests of its run `run` ran, each
/// with how often. Whether it was taken: only for a run with coverage of its own that is
/// going, and a file of its root.
pub fn test_coverage(
    owner: &str,
    run: RunId,
    file: &Path,
    lines: impl IntoIterator<Item = (u32, u64)>,
    cx: &mut App,
) -> bool {
    let tests = &mut cx.default_global::<Tests>().explorer;
    tests.cover(owner, run, file, xm_tests::FileCoverage::new(lines))
}

/// Asks the provider `owner` to have the test `test` of its root `root` debugged
/// (decision-52), as a run of that test alone, with its output where that of the root's
/// runs is. `None` if the provider does not debug tests, or there is no such single test:
/// a group is not debugged.
pub fn debug_test(owner: &str, root: &Path, test: &str, cx: &mut App) -> Option<RunId> {
    let all = cx.default_global::<Tests>();
    let found = all.explorer.root(owner, root)?;
    let is_single = found.item(test).is_some() && found.children(Some(test)).next().is_none();
    if !all.debugs(owner) || !is_single {
        return None;
    }
    let (run, ask) = start_run(owner, root, &[test.to_string()], cx)?;
    cx.default_global::<Tests>()
        .debugged
        .push((run, test.to_string()));
    let (root, test) = (root.to_path_buf(), test.to_string());
    ask(TestRequest::Debug { run, root, test }, cx);
    Some(run)
}

/// Starts a run in the model, with its output channel: the run, and how to ask its
/// provider for it.
fn start_run(owner: &str, root: &Path, tests: &[String], cx: &mut App) -> Option<(RunId, Ask)> {
    let all = cx.default_global::<Tests>();
    let ask = all.ask_of(owner)?;
    let run = all.explorer.start_run(owner, root, tests)?;
    open_test_channel(owner, root, run, cx);
    Some((run, ask))
}

/// Opens the output channel of the root for its run `run`, emptied unless another run of
/// the root is going.
fn open_test_channel(owner: &str, root: &Path, run: RunId, cx: &mut App) {
    let all = cx.default_global::<Tests>();
    let of_root = |it: &TestRun| it.owner() == owner && it.root() == root;
    let other = |it: &TestRun| !it.is_finished() && it.id != run && of_root(it);
    let alone = !all.explorer.runs().any(other);
    let channels = cx.default_global::<OutputChannels>();
    let channel = test_channel(owner, root);
    let name = root.file_name().unwrap_or(root.as_os_str());
    channels.open(
        channel.clone(),
        format!("Tests: {}", name.to_string_lossy()),
    );
    if alone {
        channels.clear(&channel);
    }
}

/// Asks the provider of the run `run` to stop it, if it is going. Its end comes from the
/// provider.
pub fn cancel_test_run(run: RunId, cx: &mut App) {
    let all = cx.default_global::<Tests>();
    let going = all.explorer.run(run).filter(|run| !run.is_finished());
    let ask = going.and_then(|run| all.ask_of(run.owner()));
    if let Some(ask) = ask {
        ask(TestRequest::Cancel(run), cx);
    }
}

/// The provider `owner` passes on what its run `run` printed: it is kept with the run and
/// shown in the output channel of the root. Whether it was taken: only for a run of its
/// own that is going.
pub fn test_output(owner: &str, run: RunId, text: &str, cx: &mut App) -> bool {
    let tests = &mut cx.default_global::<Tests>().explorer;
    if !tests.output(owner, run, text) {
        return false;
    }
    let channel = tests.run(run).map(|run| test_channel(owner, run.root()));
    if let Some(channel) = channel {
        cx.default_global::<OutputChannels>().append(&channel, text);
    }
    true
}

/// The provider `owner` ends its run `run`: how many of its tests passed, failed and were
/// skipped is the last line of the output channel of the root. Whether there was such a
/// run going.
pub fn finish_test_run(owner: &str, run: RunId, cx: &mut App) -> bool {
    let tests = &mut cx.default_global::<Tests>().explorer;
    if !tests.finish(owner, run) {
        return false;
    }
    let ended = tests.run(run).zip(tests.summary(run));
    let line = ended.map(|(run, summary)| {
        // On a line of its own, whatever the run printed last.
        let whole = run.output().is_empty() || run.output().ends_with('\n');
        let start = if whole { "" } else { "\n" };
        let line = format!("{start}Tests finished: {summary}.\n");
        (test_channel(owner, run.root()), line)
    });
    if let Some((channel, line)) = line {
        cx.default_global::<OutputChannels>()
            .append(&channel, &line);
    }
    true
}

/// The roots a workspace has in the model.
#[derive(Default)]
pub(crate) struct TestRoots {
    /// By the owner of each and its folder.
    roots: Vec<(Arc<str>, PathBuf)>,
    /// What they were last worked out from: the project roots, and the versions of the
    /// providers, and how many changes the files of the folder had. `None`: not yet in this
    /// folder.
    seen: Option<(Arc<Vec<ProjectRoot>>, u64, u64)>,
    /// Whether the tests may have changed since the providers were last asked.
    stale: bool,
}

impl Workspace {
    /// The roots of this workspace that have a provider of tests, as they are in the
    /// model: who finds the tests of each, and its folder.
    pub fn test_roots(&self) -> impl Iterator<Item = (&str, &Path)> {
        let roots = self.test_roots.roots.iter();
        roots.map(|(owner, root)| (&**owner, root.as_path()))
    }

    /// Tests: Refresh, or a file was saved: the providers are asked again what the tests
    /// of every root are, the next time the roots are looked at.
    pub fn refresh_tests(&mut self, cx: &mut Context<Self>) {
        self.test_roots.stale = true;
        self.sync_test_roots(cx);
    }

    /// A file of the folder was written: its tests may have changed.
    pub(crate) fn tests_may_have_changed(&mut self) {
        self.test_roots.stale = true;
    }

    /// Brings the model in step with the project roots and the providers, if either
    /// changed since the last time: a root of a kind a provider names is added and the
    /// provider asked for its tests; a root that is no longer one is removed. Every
    /// provider is asked again when the files of the folder changed.
    pub(crate) fn sync_test_roots(&mut self, cx: &mut Context<Self>) {
        let project = self.project.as_ref();
        let folder = project.map(|project| project.entry(project.root()).path().to_path_buf());
        let found = self.project_roots();
        let changed = self.changes_with_roots();
        // Read only, for nothing to be told that the tests changed when they did not.
        let providers = cx.try_global::<Tests>().map_or(0, |all| all.version);
        let last = self.test_roots.seen.as_ref();
        let same = |last: &(Arc<Vec<ProjectRoot>>, u64, u64)| {
            Arc::ptr_eq(&last.0, &found) && (last.1, last.2) == (providers, changed)
        };
        if last.is_some_and(same) && !self.test_roots.stale {
            return;
        }
        let all = cx.default_global::<Tests>();
        // Files changed, whoever changed them: tests may have come or gone with them.
        let again = self.test_roots.stale || last.is_some_and(|last| last.2 != changed);
        self.test_roots.stale = false;
        self.test_roots.seen = Some((found.clone(), all.version, changed));

        let mut wanted: Vec<(Arc<str>, PathBuf)> = Vec::new();
        let mut asks: Vec<(Ask, TestRequest)> = Vec::new();
        for root in folder.iter().flat_map(|_| found.iter()) {
            let provides = |it: &&TestProvider| {
                it.owner == root.owner && it.kinds.iter().any(|kind| **kind == *root.kind)
            };
            let Some(provider) = all.providers.iter().find(provides) else {
                continue;
            };
            let folder = folder.as_ref().expect("roots are of a folder");
            let path = match root.path.is_empty() {
                true => folder.clone(),
                false => folder.join(&root.path),
            };
            let key = (root.owner.clone(), path.clone());
            let known = self.test_roots.roots.contains(&key);
            if !wanted.contains(&key) {
                wanted.push(key);
            }
            if again || !known {
                let kind = root.kind.to_string();
                let request = TestRequest::Discover { root: path, kind };
                asks.push((provider.ask.clone(), request));
            }
        }
        for (owner, path) in &wanted {
            all.explorer.add_root(owner, path);
        }
        let before = std::mem::replace(&mut self.test_roots.roots, wanted);
        leave_test_roots(&before, &self.test_roots.roots, cx);
        self.tell_roots(true, &self.test_roots.roots);
        for (ask, request) in asks {
            ask(request, cx);
        }
    }

    /// Another folder is opened, or the window closes: its roots leave the model, but for
    /// those another window has.
    pub(crate) fn forget_test_roots(&mut self, cx: &mut Context<Self>) {
        // Another folder has other snippets.
        self.forget_snippets();
        self.stop_watching_tests(cx);
        let gone = std::mem::take(&mut self.test_roots);
        if gone.roots.is_empty() {
            return;
        }
        leave_test_roots(&gone.roots, &[], cx);
    }
}

/// A window that had the roots `before` has `now`: those no window has any more leave the
/// model, with what their runs printed.
fn leave_test_roots(before: &[(Arc<str>, PathBuf)], now: &[(Arc<str>, PathBuf)], cx: &mut App) {
    let all = cx.default_global::<Tests>();
    let gone = all.windows.change(before, now);
    for (owner, path) in &gone {
        all.explorer.remove_root(owner, path);
    }
    let channels = cx.default_global::<OutputChannels>();
    for (owner, path) in &gone {
        channels.remove(&test_channel(owner, path));
    }
}
