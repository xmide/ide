//! Tests that are watched: run again whenever a file of their project is saved.
//!
//! The workspace keeps which: a root, which is all its tests, or single tests and groups
//! of a root, each with everything under it. They are turned on and off from their rows of
//! the Tests panel, or all at once by a command, and kept until the folder is closed.
//!
//! A file saved in the window, in the folder of a root that has watched tests, runs them
//! again: after a short pause, so that several files saved together make one run, and in
//! place of the run of the root that is going, which is stopped. Files other programs
//! write do not: what is watched is the work done here.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{Context, Task};

use crate::{Tests, Workspace, cancel_test_run, run_tests};

/// How long after a save the watched tests are run, for other saves to come.
pub(crate) const WATCH_PAUSE: Duration = Duration::from_millis(300);

/// What is watched: the owner of a root, its folder, and a test of it or, without one,
/// all of them.
type Watched = (String, PathBuf, Option<String>);

/// The tests a workspace watches, and the run that is due after a save.
#[derive(Default)]
pub(crate) struct TestWatch {
    watched: HashSet<Watched>,
    /// The roots that had a file saved, until their tests are run.
    due: HashSet<(String, PathBuf)>,
    pause: Option<Task<()>>,
}

impl Workspace {
    /// How the test `test` of a root is watched, or the root itself without one:
    /// `Some(true)` if it was turned on for it, `Some(false)` if it is watched with the
    /// root or a group it is under, `None` if it is not.
    pub fn test_watched(
        &self,
        owner: &str,
        root: &Path,
        test: Option<&str>,
        cx: &gpui::App,
    ) -> Option<bool> {
        let key = |test: Option<&str>| (owner.to_owned(), root.to_owned(), test.map(str::to_owned));
        let watched = &self.test_watch.watched;
        if watched.contains(&key(test)) {
            return Some(true);
        }
        let test = test?;
        if watched.contains(&key(None)) {
            return Some(false);
        }
        // Under a group that is: the model says what each test is under.
        let tests = cx.try_global::<Tests>()?.explorer().root(owner, root)?;
        let mut above = tests.item(test)?.parent.as_deref();
        while let Some(group) = above {
            if watched.contains(&key(Some(group))) {
                return Some(false);
            }
            above = tests.item(group)?.parent.as_deref();
        }
        None
    }

    /// Turns watching on for a test of a root, with everything under it, or for the whole
    /// root without one; off if it was on for it. Nothing for one that is watched with
    /// what it is under.
    pub fn toggle_test_watch(
        &mut self,
        owner: &str,
        root: &Path,
        test: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let key = (owner.to_owned(), root.to_owned(), test.map(str::to_owned));
        match self.test_watched(owner, root, test, cx) {
            Some(true) => drop(self.test_watch.watched.remove(&key)),
            Some(false) => {}
            None => {
                // What is under it is watched with it from now on.
                let under = |it: &Watched| match (&it.2, test) {
                    _ if it.0 != owner || it.1 != root => false,
                    (Some(_), None) => true,
                    (Some(its), Some(_)) => self.is_under(owner, root, its, &key.2, cx),
                    (None, _) => false,
                };
                let gone: Vec<Watched> = self
                    .test_watch
                    .watched
                    .iter()
                    .filter(|it| under(it))
                    .cloned()
                    .collect();
                for it in gone {
                    self.test_watch.watched.remove(&it);
                }
                self.test_watch.watched.insert(key);
            }
        }
        cx.notify();
    }

    /// Whether the test `test` of a root is under the group `group`.
    fn is_under(
        &self,
        owner: &str,
        root: &Path,
        test: &str,
        group: &Option<String>,
        cx: &gpui::App,
    ) -> bool {
        let tests = cx.try_global::<Tests>().map(Tests::explorer);
        let Some(tests) = tests.and_then(|tests| tests.root(owner, root)) else {
            return false;
        };
        let mut above = tests.item(test).and_then(|it| it.parent.as_deref());
        while let Some(it) = above {
            if Some(it) == group.as_deref() {
                return true;
            }
            above = tests.item(it).and_then(|it| it.parent.as_deref());
        }
        false
    }

    /// Tests: Watch All. Every root of the workspace is watched, with all its tests.
    pub fn watch_all_tests(&mut self, cx: &mut Context<Self>) {
        let roots: Vec<(String, PathBuf)> = self
            .test_roots()
            .map(|(owner, root)| (owner.to_owned(), root.to_owned()))
            .collect();
        self.test_watch.watched = roots
            .into_iter()
            .map(|(owner, root)| (owner, root, None))
            .collect();
        cx.notify();
    }

    /// Tests: Stop Watching. Nothing is watched any more, and nothing is run for a save
    /// that just was.
    pub fn stop_watching_tests(&mut self, cx: &mut Context<Self>) {
        self.test_watch = TestWatch::default();
        cx.notify();
    }

    /// Whether any test is watched.
    pub fn watches_tests(&self) -> bool {
        !self.test_watch.watched.is_empty()
    }

    /// The file at `path` was saved in this window: the watched tests of the roots it is
    /// in are run again, after a pause.
    pub(crate) fn run_watched_tests_after_save(&mut self, path: &Path, cx: &mut Context<Self>) {
        let roots = self.test_watch.watched.iter();
        let roots = roots.filter(|(_, root, _)| path.starts_with(root));
        let due: Vec<_> = roots
            .map(|(owner, root, _)| (owner.clone(), root.clone()))
            .collect();
        if due.is_empty() {
            return;
        }
        self.test_watch.due.extend(due);
        // From the last save: the one before is dropped.
        self.test_watch.pause = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WATCH_PAUSE).await;
            let _ = this.update(cx, |this, cx| this.run_watched_tests(cx));
        }));
    }

    /// Runs the watched tests of the roots that had a file saved, each in place of its run
    /// that is going.
    fn run_watched_tests(&mut self, cx: &mut Context<Self>) {
        self.test_watch.pause = None;
        let mut due: Vec<_> = std::mem::take(&mut self.test_watch.due)
            .into_iter()
            .collect();
        due.sort();
        for (owner, root) in due {
            let of_root = |it: &&Watched| it.0 == owner && it.1 == root;
            let watched: Vec<&Watched> = self.test_watch.watched.iter().filter(of_root).collect();
            let all = cx.default_global::<Tests>();
            let Some(known) = all.explorer().root(&owner, &root) else {
                continue;
            };
            // The whole root, or those of its tests that are still there.
            let whole = watched.iter().any(|it| it.2.is_none());
            let mut tests: Vec<String> = watched.iter().filter_map(|it| it.2.clone()).collect();
            tests.retain(|test| !whole && known.item(test).is_some());
            tests.sort();
            if watched.is_empty() || (!whole && tests.is_empty()) {
                continue;
            }
            let going = |run: &&xm_tests::TestRun| {
                !run.is_finished() && run.owner() == owner && run.root() == root
            };
            let going: Vec<_> = all
                .explorer()
                .runs()
                .filter(going)
                .map(|run| run.id)
                .collect();
            for run in going {
                cancel_test_run(run, cx);
            }
            run_tests(&owner, &root, tests, cx);
        }
    }
}
