//! The Tests side panel: the tests of the workspace's project roots, as a tree with how
//! each last went, to run them from.
//!
//! What it lists is the model the workspace keeps in step with its roots (see
//! `test_explorer.rs`): under each root's folder, the items its provider found. The panel
//! itself only remembers which rows the user closed or opened. A click on a test goes to
//! where it is written, and opens what it said if it failed; a click on that goes to where
//! it failed. The buttons run a test with everything under it, a whole root, or every
//! root, and stop the run of a root that is going.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, AnyView, App, Context, Pixels, SharedString, Subscription, WeakEntity, Window, div,
    prelude::*, px,
};
use xm_icons::Icon;
use xm_tests::{RunId, TestRoot, TestState};

use crate::icon_button::{no_row_button, row_button};
use crate::{
    PanelButton, SidePanelRegistry, Tests, Workspace, cancel_test_run, debug_test, run_tests,
};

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
    /// Whether it is open, if something is under it: other tests, or what it said.
    pub open: Option<bool>,
    /// Why it failed or was skipped, shown under it while it is open. Not for a group.
    pub said: Option<TestSaid>,
    /// How it last went, or is going; for a group, what follows from what is under it.
    pub state: Option<TestState>,
    /// For a root: its run that is going.
    pub run: Option<RunId>,
    /// For a root: how many tests of its latest run passed, failed and were skipped, once
    /// the run is over or something is known of one.
    pub summary: Option<String>,
    /// Whether it can be debugged: a single test of a provider that debugs (decision-52).
    pub debuggable: bool,
}

/// What a test said when it failed or was skipped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestSaid {
    pub message: String,
    /// The file and the line, from 0, where it failed, if it said so.
    pub place: Option<(PathBuf, u32)>,
}

/// The most lines of a message the panel shows: the rest is in the output of the run.
const MESSAGE_LINES: usize = 12;

/// What names a row among those the user closed or opened: owner, root and test.
type RowKey = (String, PathBuf, Option<String>);

pub struct TestsPanel {
    workspace: WeakEntity<Workspace>,
    /// The rows with tests under them that the user closed: every other one is open.
    closed: HashSet<RowKey>,
    /// The tests whose message the user opened.
    opened: HashSet<RowKey>,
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
                    opened: HashSet::new(),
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
                said: None,
                state: worst(top),
                run: latest.filter(|run| !run.is_finished()).map(|run| run.id),
                summary,
                debuggable: false,
            });
            if open {
                self.add_under(&mut rows, root, None, 1);
            }
        }
        let debugs = |row: &TestRow| {
            cx.try_global::<Tests>()
                .is_some_and(|it| it.debugs(&row.owner))
        };
        for row in &mut rows {
            row.debuggable = row.debuggable && debugs(row);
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
            let said = said(root, &item.id).filter(|_| !holds);
            let open = match holds {
                true => Some(!self.closed.contains(&key)),
                false => said.as_ref().map(|_| self.opened.contains(&key)),
            };
            rows.push(TestRow {
                owner: key.0,
                root: key.1,
                test: key.2,
                depth,
                label: item.label.clone(),
                open,
                said,
                state: root.state(&item.id),
                run: None,
                summary: None,
                // If its provider debugs, which `rows` knows.
                debuggable: !holds,
            });
            if holds && open == Some(true) {
                self.add_under(rows, root, Some(&item.id), depth + 1);
            }
        }
    }

    /// Closes a row that is open, or opens it again.
    pub fn toggle(&mut self, row: &TestRow, cx: &mut Context<Self>) {
        let key = (row.owner.clone(), row.root.clone(), row.test.clone());
        let changed = match row.said {
            Some(_) => &mut self.opened,
            None => &mut self.closed,
        };
        if !changed.remove(&key) {
            changed.insert(key);
        }
        cx.notify();
    }

    /// The user chose a row: a test that is written somewhere is shown there, and what it
    /// said is opened; any other row is opened or closed.
    fn choose(&mut self, row: &TestRow, window: &mut Window, cx: &mut Context<Self>) {
        let shown = row.test.as_ref().is_some_and(|test| {
            let went = self.workspace.update(cx, |workspace, cx| {
                workspace.go_to_test(&row.owner, &row.root, test, window, cx)
            });
            went.unwrap_or(false)
        });
        let opens = row.said.is_some() && row.open == Some(false);
        if opens || !shown && row.open.is_some() {
            self.toggle(row, cx);
        }
    }

    /// The user chose what a test said: the line where it failed is shown, or the test if
    /// it did not say where.
    fn choose_said(&self, row: &TestRow, window: &mut Window, cx: &mut Context<Self>) {
        let place = row.said.as_ref().and_then(|said| said.place.clone());
        let _ = self.workspace.update(cx, |workspace, cx| match place {
            Some((file, line)) => workspace.show_line(&file, line as usize, window, cx),
            None => {
                let test = row.test.as_deref().unwrap_or_default();
                workspace.go_to_test(&row.owner, &row.root, test, window, cx)
            }
        });
    }

    /// What to give [`SidePanelRegistry::set_buttons`](crate::SidePanelRegistry::set_buttons).
    pub fn buttons() -> Vec<PanelButton> {
        let run_all = |panel: &mut Self, _: &mut Window, cx: &mut Context<Self>| panel.run_all(cx);
        let refresh = |panel: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
            let workspace = &panel.workspace;
            let _ = workspace.update(cx, |workspace, cx| workspace.refresh_tests(cx));
        };
        vec![
            PanelButton::new("tests-run-all", "Run All Tests", Icon::Play, run_all),
            PanelButton::new("tests-refresh", "Refresh", Icon::RotateCw, refresh),
        ]
    }

    /// Runs every test of every root that has no run going.
    fn run_all(&self, cx: &mut App) {
        for row in self.rows(cx) {
            if row.test.is_none() && row.run.is_none() {
                run_tests(&row.owner, &row.root, Vec::new(), cx);
            }
        }
    }

    /// What the test of a row said, under its name, and where it failed.
    fn render_said(
        &self,
        index: usize,
        row: &TestRow,
        said: &TestSaid,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = xm_theme::colors(cx);
        let mut lines = said.message.lines();
        let mut message: Vec<&str> = lines.by_ref().take(MESSAGE_LINES).collect();
        if lines.next().is_some() {
            message.push("\u{2026}");
        }
        let place = said.place.as_ref().map(|(file, line)| {
            let file = file.strip_prefix(&row.root).unwrap_or(file);
            format!("{}:{}", file.display(), line + 1)
        });
        let chosen = row.clone();
        div()
            .id(SharedString::from(format!("test-said-{index}")))
            .debug_selector(move || format!("test-said-{index}"))
            // Under the name, after the two marks.
            .pl(indent(row) + px(36.0))
            .pr_2()
            .pb_1()
            .text_xs()
            .text_color(colors.text_muted)
            .hover(|row| row.bg(colors.list_selection_background))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.choose_said(&chosen, window, cx);
            }))
            .children(message.into_iter().map(|line| div().child(line.to_owned())))
            .children(place.map(|place| div().text_color(colors.accent).child(place)))
            .into_any_element()
    }

    /// A row: indented by its depth, with a mark that opens or closes it, how it stands,
    /// its name, a button to run it or, for a root with a run going, to stop that, and one to
    /// debug it if it can be.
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
        let toggled = row.clone();
        let open = div()
            .id(SharedString::from(format!("test-mark-{index}")))
            .debug_selector(move || format!("test-mark-{index}"))
            .px_1()
            .rounded_sm()
            .text_color(colors.text_muted)
            .hover(|button| button.bg(colors.list_selection_background))
            .w_3()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if toggled.open.is_some() {
                    this.toggle(&toggled, cx);
                }
            }))
            .child(mark);
        let label = &row.label;
        let act = match row.run {
            Some(run) => {
                let (id, title) = (format!("test-cancel-{index}"), format!("Stop {label}"));
                row_button(id, title, Icon::Square, cx).on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    cancel_test_run(run, cx);
                })
            }
            None => {
                let (owner, root) = (row.owner.clone(), row.root.clone());
                let tests: Vec<String> = row.test.iter().cloned().collect();
                let (id, title) = (format!("test-run-{index}"), format!("Run {label}"));
                row_button(id, title, Icon::Play, cx).on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    run_tests(&owner, &root, tests.clone(), cx);
                })
            }
        };
        let debug = match row.test.clone().filter(|_| row.debuggable) {
            Some(test) => {
                let (owner, root) = (row.owner.clone(), row.root.clone());
                let (id, title) = (format!("test-debug-{index}"), format!("Debug {label}"));
                let button = row_button(id, title, Icon::Bug, cx).on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    debug_test(&owner, &root, &test, cx);
                });
                button.into_any_element()
            }
            None => no_row_button().into_any_element(),
        };
        let chosen = row.clone();
        div()
            .id(SharedString::from(format!("test-row-{index}")))
            .debug_selector(move || format!("test-row-{index}"))
            .pl(indent(row))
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
            .child(debug)
            .into_any_element()
    }
}

/// How far a row is from the left.
#[allow(clippy::cast_precision_loss)]
fn indent(row: &TestRow) -> Pixels {
    px(4.0 + 12.0 * row.depth as f32)
}

/// What a test said of how it went, if that is why it failed or was skipped.
fn said(root: &TestRoot, test: &str) -> Option<TestSaid> {
    let result = root.result(test)?;
    if !matches!(result.state, TestState::Failed | TestState::Skipped) {
        return None;
    }
    let message = result.message.as_deref().unwrap_or_default().trim();
    let place = result.file.clone();
    let place = place.map(|file| (file, result.line.unwrap_or(0)));
    (!message.is_empty() || place.is_some()).then(|| TestSaid {
        message: message.to_owned(),
        place,
    })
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
        if self.show_line(&file, line as usize, window, cx) {
            return true;
        }
        // Its file is being read, as one of another machine is the first time: it is
        // shown, and the cursor goes there when it is read.
        let tab = self.area.pane.read(cx).active_view();
        tab.is_some_and(|tab| self.wanted_in_editor.contains_key(&tab.entity_id()))
    }
}

impl Render for TestsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let rows = self.rows(cx);
        let mut list: Vec<AnyElement> = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            list.push(self.render_row(index, row, cx));
            if let Some(said) = row.said.as_ref().filter(|_| row.open == Some(true)) {
                list.push(self.render_said(index, row, said, cx));
            }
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
            .children(list)
    }
}
