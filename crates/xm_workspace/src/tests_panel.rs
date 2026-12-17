//! The Tests side panel: the tests of the workspace's project roots, as a tree with how
//! each last went, to run them from.
//!
//! What it lists is the model the workspace keeps in step with its roots (see
//! `test_explorer.rs`): under each root's folder, the items its provider found. The panel
//! itself only remembers which rows the user closed. A click on a test goes to where it
//! is written; the buttons run a test with everything under it, a whole root, or every
//! root, and stop the run of a root that is going.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, AnyView, App, Context, SharedString, Subscription, WeakEntity, Window, div,
    prelude::*, px,
};
use xm_tests::{RunId, TestRoot, TestState};

use crate::{SidePanelRegistry, Tests, Workspace, cancel_test_run, run_tests};

/// A root or one of its tests as the panel lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRow {
    /// Who finds the tests of the root.
    pub owner: String,
    pub root: PathBuf,
    /// The id of the test; `None` for the row of the root itself.
    pub test: Option<String>,
    /// How deep it is: 0 for a root.
    pub depth: usize,
    pub label: String,
    /// Whether it is open, if something is under it.
    pub open: Option<bool>,
    /// How it last went, or is going; for a group, what follows from what is under it.
    pub state: Option<TestState>,
    /// For a root: its run that is going.
    pub run: Option<RunId>,
    /// For a root: how many tests of its latest run passed, failed and were skipped, once
    /// the run is over or something is known of one.
    pub summary: Option<String>,
}

/// What names a row among those the user closed: owner, root and test.
type RowKey = (String, PathBuf, Option<String>);

pub struct TestsPanel {
    workspace: WeakEntity<Workspace>,
    /// The rows the user closed: every other one with something under it is open.
    closed: HashSet<RowKey>,
    _changed: Vec<Subscription>,
}

impl TestsPanel {
    /// The id the panel is registered under.
    pub const ID: &'static str = "tests";

    /// What to give [`SidePanelRegistry::register`](crate::SidePanelRegistry::register).
    pub fn build() -> impl Fn(WeakEntity<Workspace>, &mut Window, &mut App) -> AnyView + 'static {
        |workspace, _window, cx| {
            cx.new(|cx| {
                // The roots are the workspace's, their tests the model's.
                let mut changed = vec![cx.observe_global::<Tests>(|_, cx| cx.notify())];
                if let Some(workspace) = workspace.upgrade() {
                    changed.push(cx.observe(&workspace, |_, _, cx| cx.notify()));
                }
                Self {
                    workspace,
                    closed: HashSet::new(),
                    _changed: changed,
                }
            })
            .into()
        }
    }

    /// Every root of the workspace that has a provider of tests and, under each one that
    /// is open, its tests as a tree.
    pub fn rows(&self, cx: &App) -> Vec<TestRow> {
        let Some(workspace) = self.workspace.upgrade() else {
            return Vec::new();
        };
        let workspace = workspace.read(cx);
        let Some(tests) = cx.try_global::<Tests>() else {
            return Vec::new();
        };
        let tests = tests.explorer();
        let project = workspace.project();
        let folder = project.map(|project| project.entry(project.root()).path());
        let mut rows = Vec::new();
        for (owner, path) in workspace.test_roots() {
            let Some(root) = tests.root(owner, path) else {
                continue;
            };
            // Named from the open folder; the folder itself by its own name.
            let inside = folder.and_then(|folder| path.strip_prefix(folder).ok());
            let name = match inside {
                Some(inside) if !inside.as_os_str().is_empty() => inside.to_string_lossy(),
                _ => path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy(),
            };
            let of_root = |run: &&xm_tests::TestRun| run.owner() == owner && run.root() == path;
            // The one going, or else the last that finished.
            let mut runs: Vec<_> = tests.runs().filter(of_root).collect();
            runs.sort_by_key(|run| (run.is_finished(), std::cmp::Reverse(run.id)));
            let latest = runs.first();
            let summary = latest.and_then(|run| {
                let summary = tests.summary(run.id)?;
                (run.is_finished() || !summary.is_empty()).then(|| summary.to_string())
            });
            let top = root.children(None).filter_map(|item| root.state(&item.id));
            let open = !self.closed.contains(&(owner.into(), path.into(), None));
            rows.push(TestRow {
                owner: owner.into(),
                root: path.into(),
                test: None,
                depth: 0,
                label: name.into_owned(),
                open: (!root.is_empty()).then_some(open),
                state: worst(top),
                run: latest.filter(|run| !run.is_finished()).map(|run| run.id),
                summary,
            });
            if open {
                self.add_under(&mut rows, root, None, 1);
            }
        }
        rows
    }

    fn add_under(
        &self,
        rows: &mut Vec<TestRow>,
        root: &TestRoot,
        parent: Option<&str>,
        depth: usize,
    ) {
        // The model takes only items whose parents lead to the top, but nothing bounds them.
        const DEEPEST: usize = 64;
        for item in root.children(parent) {
            let holds = depth < DEEPEST && root.children(Some(&item.id)).next().is_some();
            let key = (
                root.owner().into(),
                root.root().into(),
                Some(item.id.clone()),
            );
            let open = holds.then(|| !self.closed.contains(&key));
            rows.push(TestRow {
                owner: key.0,
                root: key.1,
                test: key.2,
                depth,
                label: item.label.clone(),
                open,
                state: root.state(&item.id),
                run: None,
                summary: None,
            });
            if open == Some(true) {
                self.add_under(rows, root, Some(&item.id), depth + 1);
            }
        }
    }

    /// Closes a row that is open, or opens it again.
    pub fn toggle(&mut self, row: &TestRow, cx: &mut Context<Self>) {
        let key = (row.owner.clone(), row.root.clone(), row.test.clone());
        if !self.closed.remove(&key) {
            self.closed.insert(key);
        }
        cx.notify();
    }

    /// The user chose a row: a test that is written somewhere is shown there; any other
    /// row is opened or closed.
    fn choose(&mut self, row: &TestRow, window: &mut Window, cx: &mut Context<Self>) {
        let shown = row.test.as_ref().is_some_and(|test| {
            let went = self.workspace.update(cx, |workspace, cx| {
                workspace.go_to_test(&row.owner, &row.root, test, window, cx)
            });
            went.unwrap_or(false)
        });
        if !shown && row.open.is_some() {
            self.toggle(row, cx);
        }
    }

    /// Runs every test of every root that has no run going.
    fn run_all(&self, cx: &mut App) {
        for row in self.rows(cx) {
            if row.test.is_none() && row.run.is_none() {
                run_tests(&row.owner, &row.root, Vec::new(), cx);
            }
        }
    }

    /// A row: indented by its depth, with a mark that opens or closes it, how it stands,
    /// its name, and a button to run it or, for a root with a run going, to stop that.
    fn render_row(&self, index: usize, row: &TestRow, cx: &mut Context<Self>) -> AnyElement {
        let colors = xm_theme::colors(cx);
        let mark = match row.open {
            Some(true) => "\u{25be}",
            Some(false) => "\u{25b8}",
            None => "",
        };
        let (icon, color, state) = match row.state {
            Some(TestState::Passed) => ("\u{2713}", colors.test_passed, "passed"),
            Some(TestState::Failed) => ("\u{2717}", colors.test_failed, "failed"),
            Some(TestState::Running) => ("\u{25d4}", colors.notification_info, "running"),
            Some(TestState::Skipped) => ("\u{2298}", colors.text_muted, "skipped"),
            None => ("\u{25cb}", colors.text_muted, "not-run"),
        };
        let button = |name: String| {
            div()
                .id(SharedString::from(name.clone()))
                .debug_selector(move || name)
                .px_1()
                .rounded_sm()
                .text_color(colors.text_muted)
                .hover(|button| button.bg(colors.list_selection_background))
        };
        let toggled = row.clone();
        let open = button(format!("test-mark-{index}"))
            .w_3()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if toggled.open.is_some() {
                    this.toggle(&toggled, cx);
                }
            }))
            .child(mark);
        let act = match row.run {
            Some(run) => button(format!("test-cancel-{index}"))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    cancel_test_run(run, cx);
                })
                .child("\u{25a0}"),
            None => {
                let (owner, root) = (row.owner.clone(), row.root.clone());
                let tests: Vec<String> = row.test.iter().cloned().collect();
                button(format!("test-run-{index}"))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        run_tests(&owner, &root, tests.clone(), cx);
                    })
                    .child("\u{25b6}")
            }
        };
        let chosen = row.clone();
        #[allow(clippy::cast_precision_loss)]
        let indent = px(4.0 + 12.0 * row.depth as f32);
        div()
            .id(SharedString::from(format!("test-row-{index}")))
            .debug_selector(move || format!("test-row-{index}"))
            .pl(indent)
            .pr_1()
            .flex()
            .items_center()
            .gap_1()
            .hover(|row| row.bg(colors.list_selection_background))
            .on_click(cx.listener(move |this, _, window, cx| this.choose(&chosen, window, cx)))
            .child(open)
            .child(
                div()
                    .id(SharedString::from(format!("test-state-{index}")))
                    .debug_selector(move || format!("test-{state}-{index}"))
                    .w_4()
                    .flex_none()
                    .flex()
                    .justify_center()
                    .text_color(color)
                    .child(icon),
            )
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .flex()
                    .gap_2()
                    .child(row.label.clone())
                    .children(row.summary.clone().map(|summary| {
                        div()
                            .id(SharedString::from(format!("test-summary-{index}")))
                            .debug_selector(move || format!("test-summary-{index}"))
                            .text_color(colors.text_muted)
                            .child(summary)
                    })),
            )
            .child(act)
            .into_any_element()
    }
}

/// How a group stands given how what is under it does, as [`TestRoot::state`] has it.
fn worst(states: impl Iterator<Item = TestState>) -> Option<TestState> {
    let states: HashSet<TestState> = states.collect();
    let order = [
        TestState::Failed,
        TestState::Running,
        TestState::Passed,
        TestState::Skipped,
    ];
    order.into_iter().find(|state| states.contains(state))
}

/// Shows on the panel's icon how many tests failed the last time they were run.
pub(crate) fn count_failed_tests(cx: &mut App) {
    let failed = |root: &TestRoot| {
        let failed = root.items().filter(|item| {
            let result = root.result(&item.id);
            result.is_some_and(|result| result.state == TestState::Failed)
                // A group is not one more test.
                && root.children(Some(&item.id)).next().is_none()
        });
        failed.count()
    };
    let tests = cx.global::<Tests>().explorer();
    let count = Some(tests.roots().map(failed).sum()).filter(|count| *count > 0);
    let panels = cx.default_global::<SidePanelRegistry>();
    if panels.set_badge(TestsPanel::ID, count) {
        cx.refresh_windows();
    }
}

impl Workspace {
    /// Shows where the test `test` of a root is written, with the cursor on its line.
    /// Whether it could: a test need not be in a file.
    pub fn go_to_test(
        &mut self,
        owner: &str,
        root: &Path,
        test: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let tests = cx.try_global::<Tests>();
        let found = tests.and_then(|tests| tests.explorer().root(owner, root)?.item(test));
        let place = found.and_then(|item| Some((item.file.clone()?, item.line.unwrap_or(0))));
        let Some((file, line)) = place else {
            return false;
        };
        self.show_line(&file, line as usize, window, cx)
    }
}

impl Render for TestsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let rows = self.rows(cx);
        let action = |name: &'static str, label: &'static str| {
            div()
                .id(name)
                .debug_selector(move || name.into())
                .px_1()
                .rounded_sm()
                .hover(|button| button.bg(colors.list_selection_background))
                .child(label)
        };
        let actions = div()
            .flex()
            .gap_1()
            .text_color(colors.text_muted)
            .child(
                action("tests-run-all", "Run All")
                    .on_click(cx.listener(|this, _, _, cx| this.run_all(cx))),
            )
            .child(
                action("tests-refresh", "Refresh").on_click(cx.listener(|this, _, _, cx| {
                    let _ = this
                        .workspace
                        .update(cx, |workspace, cx| workspace.refresh_tests(cx));
                })),
            );
        let mut list: Vec<AnyElement> = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            list.push(self.render_row(index, row, cx));
        }
        if rows.is_empty() {
            let none = div().px_2().py_1().text_color(colors.text_muted);
            list.push(none.child("No tests in this folder.").into_any_element());
        }
        div()
            .id("tests-panel")
            .size_full()
            .overflow_y_scroll()
            .text_sm()
            .child(
                div()
                    .px_2()
                    .py_1()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .gap_1()
                    .text_xs()
                    .child("TESTS")
                    .child(actions),
            )
            .children(list)
    }
}
