//! Telling a provider of source control that something changed in one of its repositories
//! (decision-95).
//!
//! What git does not ignore in the folders of a window is in its file index, which knows
//! what changed there: that is the repository's files. What the tool keeps for itself, under
//! the marker and in the folders the provider names, is watched here. Nothing is watched on
//! another machine: there the provider is told whenever the window looks again.
//!
//! A checkout or a build changes many files, one after another: the provider is told once,
//! when there is a pause, or after a while if there is none.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::Context;
use xm_project::{PlaceWatcher, Quiet};
use xm_scm::{Repository, RepositoryId, repository_of};

use crate::{SourceControl, SourceControlRequest, Workspace};

/// How long nothing has to change before what changed is told.
const PAUSE: Duration = Duration::from_millis(300);
/// How long it waits for that at most.
const MOST: Duration = Duration::from_secs(3);

/// What changed in a repository and its provider was not told yet.
struct Waiting {
    files: bool,
    kept: bool,
    first: Instant,
    last: Instant,
}

/// What is watched for the repositories of this machine, and what is still to be told. In a
/// cell, for whoever asks many times a second not to say that the model changed.
#[derive(Default)]
pub(crate) struct Watching(RefCell<State>);

#[derive(Default)]
struct State {
    /// `None` before the first folder, and where the system refuses one.
    watcher: Option<PlaceWatcher>,
    places: HashMap<u64, Vec<PathBuf>>,
    waiting: HashMap<RepositoryId, Waiting>,
}

impl Watching {
    /// Something changed in a repository, now: its files, or else what the tool keeps.
    fn note(&self, repository: RepositoryId, files: bool, now: Instant) {
        self.0.borrow_mut().note(repository, files, now);
    }

    /// The user is back: what is not watched may have changed.
    fn look_again(&self, now: Instant) {
        let mut state = self.0.borrow_mut();
        match &state.watcher {
            Some(watcher) => watcher.look_again(),
            // The system refused it whole: it is asked again, and until then nothing is known.
            None => {
                let all: Vec<u64> = state.places.keys().copied().collect();
                for repository in all {
                    state.note(RepositoryId(repository), false, now);
                }
                state.places.clear();
            }
        }
    }

    /// Watches these places from now on, but for what is quiet, and notes what changed in them.
    fn look(
        &self,
        places: HashMap<u64, Vec<PathBuf>>,
        quiet: impl FnOnce() -> HashMap<u64, Quiet>,
        now: Instant,
    ) {
        let mut state = self.0.borrow_mut();
        if places != state.places {
            if state.watcher.is_none() {
                match PlaceWatcher::new() {
                    Ok(watcher) => state.watcher = Some(watcher),
                    Err(error) => eprintln!("xmide: cannot watch the repositories: {error}"),
                }
            }
            if let Some(watcher) = &state.watcher {
                watcher.set(places.clone(), quiet());
            }
            state.places = places;
        }
        let changed = state.watcher.as_ref().map(PlaceWatcher::take_changed);
        for repository in changed.unwrap_or_default() {
            state.note(RepositoryId(repository), false, now);
        }
    }

    /// What is to be told by now, in the order of the repositories.
    pub(crate) fn due(&self, now: Instant) -> Vec<(RepositoryId, bool, bool)> {
        let waiting = &mut self.0.borrow_mut().waiting;
        let mut due = Vec::new();
        waiting.retain(|repository, it| {
            let is_due = now >= it.last + PAUSE || now >= it.first + MOST;
            if is_due {
                due.push((*repository, it.files, it.kept));
            }
            !is_due
        });
        due.sort_unstable();
        due
    }
}

impl State {
    fn note(&mut self, repository: RepositoryId, files: bool, now: Instant) {
        let waiting = self.waiting.entry(repository).or_insert(Waiting {
            files: false,
            kept: false,
            first: now,
            last: now,
        });
        waiting.last = now;
        match files {
            true => waiting.files = true,
            false => waiting.kept = true,
        }
    }
}

/// Where the tool keeps what is its own of a repository.
fn places_of(repository: &Repository) -> Vec<PathBuf> {
    let marker = repository.root.join(&repository.marker);
    let named = repository.info.iter().flat_map(|info| info.watched.clone());
    std::iter::once(marker).chain(named).collect()
}

impl Workspace {
    /// The files at `paths` changed on the disk: the repository of each is to be told.
    pub(crate) fn note_changed_files<'a>(
        &self,
        paths: impl Iterator<Item = &'a Path>,
        cx: &gpui::App,
    ) {
        let Some(all) = cx.try_global::<SourceControl>() else {
            return;
        };
        let (mine, now) = (self.repositories(cx).collect::<Vec<_>>(), Instant::now());
        let markers = mine.iter().map(|it| (it.id, it.root.join(&it.marker)));
        let markers: HashMap<RepositoryId, PathBuf> = markers.collect();
        let mut noted = Vec::new();
        // The last folder and the repository it is in: files come one folder after another.
        let mut last: Option<(&Path, Option<RepositoryId>)> = None;
        for path in paths {
            let Some(folder) = path.parent().filter(|_| noted.len() < mine.len()) else {
                continue;
            };
            let of = match last {
                Some((its, of)) if its == folder => of,
                _ => {
                    // What is under the marker is not a file of it, also where the index has
                    // it: it knows that only of a `.git`.
                    let of = repository_of(mine.iter().copied(), folder).map(|it| it.id);
                    of.filter(|id| !folder.starts_with(&markers[id]))
                }
            };
            last = Some((folder, of));
            if let Some(id) = of.filter(|id| !noted.contains(id) && path != markers[id]) {
                all.watching().note(id, true, now);
                noted.push(id);
            }
        }
    }

    /// The user is back in the window: on this machine, what the system refuses to watch may
    /// have changed.
    pub(crate) fn note_look_here(&self, cx: &gpui::App) {
        let Some(all) = cx
            .try_global::<SourceControl>()
            .filter(|_| self.machine.is_none())
        else {
            return;
        };
        let now = Instant::now();
        all.watching().look_again(now);
        if self.file_index.as_ref().is_some_and(|it| it.is_refused()) {
            self.note_any_file(cx);
        }
    }

    /// Files of the window's folders may have changed, and nobody knows which.
    pub(crate) fn note_any_file(&self, cx: &gpui::App) {
        if let Some(all) = cx.try_global::<SourceControl>() {
            for repository in self.repositories(cx) {
                all.watching().note(repository.id, true, Instant::now());
            }
        }
    }

    /// The window looked again at the folder it has on another machine, where nobody says
    /// what changed: anything may have.
    pub(crate) fn note_look_there(&self, cx: &gpui::App) {
        let Some(all) = cx
            .try_global::<SourceControl>()
            .filter(|_| self.machine.is_some() && self.not_connected().is_none())
        else {
            return;
        };
        let now = Instant::now();
        for repository in self.repositories(cx) {
            all.watching().note(repository.id, true, now);
            all.watching().note(repository.id, false, now);
        }
    }

    /// Tells the providers what changed, once it is time. Any window does it for all.
    pub(crate) fn tell_repositories(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let Some(all) = cx.try_global::<SourceControl>() else {
            return;
        };
        let here = all.repositories_here().map(|it| (it.id.0, places_of(it)));
        // A provider that is another one has its repositories opened again, with other ids.
        let quiet = || {
            let here = all.repositories_here().map(|it| it.id);
            here.filter_map(|it| Some((it.0, all.quiet_of(it)?)))
                .collect()
        };
        all.watching().look(here.collect(), quiet, now);
        let due = all.watching().due(now).into_iter();
        let told = due.filter_map(|(repository, files, kept)| {
            let ask = all.asker_of(repository)?;
            let changed = SourceControlRequest::Changed {
                repository,
                files,
                kept,
            };
            Some((ask, changed))
        });
        for (ask, changed) in told.collect::<Vec<_>>() {
            ask(changed, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_watch_all_may_have_changed_when_the_user_is_back() {
        let (watching, start) = (Watching::default(), Instant::now());
        watching.look_again(start);
        assert_eq!(watching.due(start + PAUSE), []);
        watching.0.borrow_mut().places.insert(7, Vec::new());
        watching.look_again(start);
        let due = watching.due(start + PAUSE);
        assert_eq!(due, [(RepositoryId(7), false, true)]);
    }

    #[test]
    fn a_burst_is_told_once_after_a_pause_or_after_a_while() {
        let watching = Watching::default();
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let (one, other) = (RepositoryId(1), RepositoryId(2));
        watching.note(one, true, at(0));
        watching.note(other, false, at(0));
        watching.note(one, false, at(200));
        assert_eq!(watching.due(at(299)), []);
        assert_eq!(watching.due(at(300)), [(other, false, true)]);
        assert_eq!(watching.due(at(499)), []);
        assert_eq!(watching.due(at(500)), [(one, true, true)]);
        assert_eq!(watching.due(at(9000)), []);
        // With no pause it does not wait for ever.
        let told: Vec<u64> = (0..50)
            .map(|step| 10_000 + step * 100)
            .filter(|now| {
                watching.note(one, true, at(*now));
                !watching.due(at(*now)).is_empty()
            })
            .collect();
        assert_eq!(told, [13_000]);
    }
}
