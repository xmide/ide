//! Compounds: several run configurations started and stopped together.
//!
//! A compound is the user's: a `[[compound]]` table of the project's file of run
//! configurations (see `user_run_configurations.rs`), with a name and what it starts,
//! each a run configuration by the name the panel shows, of the open folder or of the
//! project root it says. They may be of different roots and found by different plugins.
//! The workspace keeps those of the open folder, read with the user's configurations.
//!
//! A compound is run, all of it, or debugged: what says how it is debugged (see
//! `debug_sessions.rs`) is, and the rest is run. What already goes is left. Stopped, its
//! runs and its debug sessions are. It goes while one of them does.

use std::path::{Path, PathBuf};

use gpui::{App, Context, Window};

use crate::debug_builds::build_name;
use crate::{
    Notification, NotificationLevel, RunConfiguration, RunConfigurations, RunStatus, Workspace,
    notify,
};

/// Several run configurations under one name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunCompound {
    pub name: String,
    pub members: Vec<CompoundMember>,
}

/// What a compound starts: the run configuration called `name` in `root`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompoundMember {
    pub root: PathBuf,
    pub name: String,
}

/// A member of a compound as found: who found it, its root, and the configuration.
type Member = (String, PathBuf, RunConfiguration);

impl Workspace {
    /// The compounds of the open folder, in the order of the file.
    pub fn run_compounds(&self) -> &[RunCompound] {
        &self.run_roots.compounds
    }

    /// What the compound `name` starts, of what can be run now, and the names of what it
    /// says that cannot be found.
    fn compound_members(&self, name: &str, cx: &App) -> (Vec<Member>, Vec<String>) {
        let compound = self.run_compounds().iter().find(|it| it.name == name);
        let all = cx.try_global::<RunConfigurations>();
        let (mut found, mut missing) = (Vec::new(), Vec::new());
        for member in compound.iter().flat_map(|it| &it.members) {
            let owners = self.run_roots().filter(|(_, root)| *root == member.root);
            let mut said = owners.filter_map(|(owner, root)| {
                let mut said = all?.of(owner, root)?.iter();
                let it = said.find(|it| it.label == member.name)?;
                Some((owner.to_string(), root.to_path_buf(), it.clone()))
            });
            match said.next() {
                Some(it) => found.push(it),
                None => missing.push(member.name.clone()),
            }
        }
        (found, missing)
    }

    fn member_goes(&self, (owner, root, it): &Member) -> bool {
        let runs = |id: &str| {
            self.run_status(owner, root, id)
                .is_some_and(RunStatus::is_going)
        };
        runs(&it.id)
            || runs(&build_name(&it.label))
            || self.debug_session_of(root, &it.label).is_some()
    }

    /// Whether something of the compound `name` is running or being debugged, and
    /// whether something of it says how it is debugged.
    pub fn compound_state(&self, name: &str, cx: &App) -> (bool, bool) {
        let (members, _) = self.compound_members(name, cx);
        let goes = members.iter().any(|it| self.member_goes(it));
        (goes, members.iter().any(|(_, _, it)| it.debug.is_some()))
    }

    /// Starts everything of the compound `name` that does not go already: run, or to
    /// `debug`, debugged where it says how and run where not. The user is told what of
    /// it cannot be found.
    pub fn start_compound(
        &mut self,
        name: &str,
        debug: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (members, missing) = self.compound_members(name, cx);
        for member in &members {
            if self.member_goes(member) {
                continue;
            }
            let (owner, root, it) = member;
            match debug && it.debug.is_some() {
                true => self.debug_run(owner, root, &it.id, window, cx),
                false => drop(self.start_run(owner, root, &it.id, cx)),
            }
        }
        if !missing.is_empty() {
            let text = format!("{name}: nothing to run is called {}.", missing.join(", "));
            notify(Notification::new(NotificationLevel::Info, "Run", text), cx);
        }
        cx.notify();
    }

    /// Stops what goes of the compound `name`: its runs and its debug sessions.
    pub fn stop_compound(&mut self, name: &str, cx: &mut Context<Self>) {
        let (members, _) = self.compound_members(name, cx);
        for (owner, root, it) in &members {
            self.stop_run(owner, root, &it.id);
            self.stop_run(owner, root, &build_name(&it.label));
            if let Some(session) = self.debug_session_of(root, &it.label) {
                self.stop_debug_session(session);
            }
        }
        cx.notify();
    }
}

/// Where a member of a compound of `folder` is: `root`, from the folder, or the folder.
pub(crate) fn member_root(folder: &Path, root: Option<&str>) -> PathBuf {
    root.map_or_else(|| folder.to_path_buf(), |root| folder.join(root))
}
