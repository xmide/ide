//! What runs before a run configuration: in the user's file (`user_run_configurations.rs`)
//! a `[[run]]` can name others of the file in `before`, which are run one after another
//! before it, each started when the one before ended well. Those of what it names come
//! first, each once.
//!
//! The configuration counts as running from the first of them: it is stopped as one, which
//! stops the one that goes, and nothing after it starts. One that fails, cannot be started
//! or already runs ends it there, and the user is told which. Debugging the configuration
//! runs them first too, and then what builds its program (decision-50); profiling it, before
//! it is recorded.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use gpui::Context;

use crate::profilers::ProfileChoice;
use crate::user_run_configurations::USER_RUN_OWNER;
use crate::{Notification, NotificationLevel, RunStatus, Workspace, notify};

/// What a `[[run]]` of the user's file names in `before`: its name, and theirs.
pub type RunBefore = (String, Vec<String>);

/// What is done with a configuration once all that runs before it ended well.
#[derive(Clone)]
pub(crate) enum ThenDo {
    Run,
    Debug,
    /// It is recorded as the user chose.
    Profile(Box<ProfileChoice>),
}

/// A configuration whose start waits for what runs before it.
pub(crate) struct RunChain {
    root: PathBuf,
    /// The configuration that is to start, by its id.
    target: String,
    then: ThenDo,
    /// The one that runs now, and those after it.
    current: String,
    waiting: VecDeque<String>,
}

/// Everything that runs before `name` by what `all` says, in the order it runs: what each
/// names comes before it, and nothing twice. `all` has no circle: the file is refused
/// with one.
pub(crate) fn order_before(all: &[RunBefore], name: &str) -> Vec<String> {
    fn visit(all: &[RunBefore], name: &str, on_the_way: &mut Vec<String>, order: &mut Vec<String>) {
        let before = all.iter().find(|(it, _)| it == name);
        for it in before.iter().flat_map(|(_, before)| before) {
            if on_the_way.contains(it) || order.contains(it) {
                continue;
            }
            on_the_way.push(it.clone());
            visit(all, it, on_the_way, order);
            on_the_way.pop();
            order.push(it.clone());
        }
    }
    let (mut on_the_way, mut order) = (vec![name.to_owned()], Vec::new());
    visit(all, name, &mut on_the_way, &mut order);
    order
}

/// The names of a circle in what `all` says runs before what, from one of them back to
/// itself, if there is one.
pub(crate) fn circle_before(all: &[RunBefore]) -> Option<Vec<String>> {
    fn visit(all: &[RunBefore], way: &mut Vec<String>) -> bool {
        let name = way[way.len() - 1].clone();
        let before = all.iter().find(|(it, _)| *it == name);
        for it in before.iter().flat_map(|(_, before)| before) {
            if let Some(start) = way.iter().position(|on| on == it) {
                way.drain(..start);
                way.push(it.clone());
                return true;
            }
            way.push(it.clone());
            if visit(all, way) {
                return true;
            }
            way.pop();
        }
        false
    }
    all.iter().find_map(|(name, _)| {
        let mut way = vec![name.clone()];
        visit(all, &mut way).then_some(way)
    })
}

impl Workspace {
    /// What runs before the configuration `id` of `owner` in `root`, in order: only the
    /// user's own, of the open folder, have any.
    pub(crate) fn runs_before(&self, owner: &str, root: &Path, id: &str) -> Vec<String> {
        let folder = self.project.as_ref().map(|it| it.entry(it.root()).path());
        match owner == USER_RUN_OWNER && folder == Some(root) {
            true => order_before(&self.run_roots.before, id),
            false => Vec::new(),
        }
    }

    /// Whether the configuration `id` of the user in `root` waits for what runs before it.
    pub(crate) fn waits_to_run(&self, owner: &str, root: &Path, id: &str) -> bool {
        let is_it = |chain: &RunChain| chain.root == root && chain.target == id;
        owner == USER_RUN_OWNER && self.run_chains.iter().any(is_it)
    }

    /// Starts what runs before the configuration `id`, if it names something, with the
    /// configuration to follow, for `then`. `None` if nothing runs before it; else whether
    /// it was started: not if it already waits.
    pub(crate) fn start_before(
        &mut self,
        owner: &str,
        root: &Path,
        id: &str,
        then: ThenDo,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let mut waiting: VecDeque<String> = self.runs_before(owner, root, id).into();
        let current = waiting.pop_front()?;
        if self.waits_to_run(owner, root, id) {
            return Some(false);
        }
        self.run_chains.push(RunChain {
            root: root.to_path_buf(),
            target: id.to_owned(),
            then,
            current: current.clone(),
            waiting,
        });
        self.start_link(root, id, &current, cx);
        cx.notify();
        Some(true)
    }

    /// Starts `link`, which runs before `target`. If it cannot be, that ends it.
    fn start_link(&mut self, root: &Path, target: &str, link: &str, cx: &mut Context<Self>) {
        let started = self.start_run_alone(USER_RUN_OWNER, root, link, cx);
        let status = self.run_status_alone(USER_RUN_OWNER, root, link);
        let why = match (started, status) {
            (true, Some(RunStatus::Failed(reason))) => format!("could not be started: {reason}"),
            (true, _) => return,
            (false, Some(status)) if status.is_going() => "is running already".to_owned(),
            (false, _) => "is no longer something to run".to_owned(),
        };
        self.end_chain(
            root,
            target,
            Some(format!("{link}, which runs before it, {why}.")),
            cx,
        );
    }

    /// Takes away what waits for `target`, and tells the user `why` it is not started.
    fn end_chain(
        &mut self,
        root: &Path,
        target: &str,
        why: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.run_chains
            .retain(|chain| !(chain.root == root && chain.target == target));
        if let Some(why) = why {
            let text = format!("{target} was not started: {why}");
            notify(Notification::new(NotificationLevel::Error, "Run", text), cx);
        }
        cx.notify();
    }

    /// The run of the configuration `id` of `owner` in `root` ended as `status`: what
    /// waited for it goes on, or ends there.
    pub(crate) fn run_before_ended(
        &mut self,
        owner: &str,
        root: &Path,
        id: &str,
        status: &RunStatus,
        cx: &mut Context<Self>,
    ) {
        if owner != USER_RUN_OWNER {
            return;
        }
        let is_it = |chain: &&mut RunChain| chain.root == root && chain.current == id;
        // Each takes its own step: two may wait for the same one.
        let mut steps = Vec::new();
        for chain in self.run_chains.iter_mut().filter(is_it) {
            let next = match status {
                RunStatus::Exited(Some(0)) => Ok(chain.waiting.pop_front()),
                RunStatus::Exited(Some(code)) => Err(Some(format!("ended with the code {code}"))),
                RunStatus::Exited(None) => Err(Some("ended without an exit code".to_owned())),
                RunStatus::Failed(reason) => Err(Some(format!("could not be started: {reason}"))),
                // The user's doing.
                RunStatus::Stopped | RunStatus::Stopping | RunStatus::Running => Err(None),
            };
            if let Ok(Some(next)) = &next {
                chain.current = next.clone();
            }
            steps.push((chain.target.clone(), chain.then.clone(), next));
        }
        for (target, then, next) in steps {
            match next {
                Ok(Some(next)) => self.start_link(root, &target, &next, cx),
                Ok(None) => {
                    self.end_chain(root, &target, None, cx);
                    self.start_after(root, &target, then, cx);
                }
                Err(why) => {
                    let why = why.map(|why| format!("{id}, which runs before it, {why}."));
                    self.end_chain(root, &target, why, cx);
                }
            }
        }
    }

    /// All that runs before `target` ended well: it is started, debugged or recorded.
    fn start_after(&mut self, root: &Path, target: &str, then: ThenDo, cx: &mut Context<Self>) {
        if matches!(then, ThenDo::Run) {
            self.start_run_alone(USER_RUN_OWNER, root, target, cx);
            return;
        }
        // In the window, after what is going on now.
        let (this, window) = (cx.weak_entity(), self.main_window);
        let (root, target) = (root.to_path_buf(), target.to_owned());
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| match then {
                    ThenDo::Profile(choice) => this.start_profile_after(*choice, window, cx),
                    _ => this.debug_run_alone(USER_RUN_OWNER, &root, &target, window, cx),
                });
            });
        });
    }

    /// Stops the configuration `id` while it waits for what runs before it: the one that
    /// goes is stopped, and nothing after it starts. Whether it waited.
    pub(crate) fn stop_before(&mut self, owner: &str, root: &Path, id: &str) -> bool {
        if !self.waits_to_run(owner, root, id) {
            return false;
        }
        let is_it = |chain: &RunChain| chain.root == root && chain.target == id;
        let currents = self.run_chains.iter().filter(|it| is_it(it));
        let currents: Vec<String> = currents.map(|chain| chain.current.clone()).collect();
        self.run_chains.retain(|chain| !is_it(chain));
        for current in currents {
            self.stop_run(owner, root, &current);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(said: &[(&str, &[&str])]) -> Vec<RunBefore> {
        let own = |(name, before): &(&str, &[&str])| {
            let before = before.iter().map(ToString::to_string).collect();
            (name.to_string(), before)
        };
        said.iter().map(own).collect()
    }

    #[test]
    fn what_runs_before_comes_in_order_each_once() {
        let said = all(&[
            ("Serve", &["Build", "Migrate"]),
            ("Build", &["Fetch"]),
            ("Migrate", &["Build", "Fetch"]),
        ]);
        assert_eq!(order_before(&said, "Serve"), ["Fetch", "Build", "Migrate"]);
        assert_eq!(order_before(&said, "Build"), ["Fetch"]);
        assert_eq!(order_before(&said, "Fetch"), [""; 0]);
        assert_eq!(order_before(&said, "Other"), [""; 0]);
        assert_eq!(circle_before(&said), None);
    }

    #[test]
    fn a_circle_is_found_with_its_names() {
        let own = all(&[("Serve", &["Serve"])]);
        assert_eq!(circle_before(&own).unwrap(), ["Serve", "Serve"]);
        let far = all(&[
            ("Serve", &["Build"]),
            ("Build", &["Fetch"]),
            ("Fetch", &["Build"]),
        ]);
        assert_eq!(circle_before(&far).unwrap(), ["Build", "Fetch", "Build"]);
        // And it does not keep the order from ending.
        assert_eq!(order_before(&far, "Serve"), ["Fetch", "Build"]);
    }
}
