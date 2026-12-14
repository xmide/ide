//! The breakpoints of a project: where the user wants a program being debugged to stop.
//!
//! They are the user's, kept whether or not anything is being debugged, at most one on a
//! line of a file. A debug session only adds what its adapter says about each: nothing yet
//! (unverified), or that it took it, perhaps on another line. They are saved with what is
//! open in the folder: see [`Session`](crate::Session).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// A place in a file to stop at. The texts are for the debug adapter to understand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Breakpoint {
    /// The line, counted from 0.
    pub line: usize,
    /// One that is not enabled is kept and shown, but no adapter is told about it.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub enabled: bool,
    /// Stop only when this expression is true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    /// Stop only when the line was reached this many times: a number, or what the adapter
    /// takes, like `>= 3`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_count: Option<String>,
    /// Do not stop: write this message instead (a logpoint).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_message: Option<String>,
}

fn yes() -> bool {
    true
}

fn is_yes(value: &bool) -> bool {
    *value
}

impl Breakpoint {
    pub fn at(line: usize) -> Self {
        Self {
            line,
            enabled: true,
            condition: None,
            hit_count: None,
            log_message: None,
        }
    }
}

/// A breakpoint as it is written down: with its file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedBreakpoint {
    pub file: PathBuf,
    #[serde(flatten)]
    pub breakpoint: Breakpoint,
}

/// Names a breakpoint for as long as it exists, wherever edits and renames take it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BreakpointId(u64);

/// Names a debug session; whoever runs the sessions chooses the numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DebugSessionId(pub u64);

/// What a debug session knows about a breakpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreakpointState {
    /// Its adapter has not confirmed it (yet).
    Unverified,
    /// Its adapter took it, on this line: the nearest one it can stop at.
    Verified { line: usize },
}

/// How a breakpoint is to be drawn, going by every debug session that is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreakpointShown {
    /// Not enabled.
    Disabled,
    /// A debug session stops in its file, and none that does has confirmed it.
    Unverified,
    /// A session confirmed it, or none stops in its file: nothing says it will not hold.
    Verified,
}

/// Every breakpoint of a project, by file.
#[derive(Debug, Default)]
pub struct Breakpoints {
    files: BTreeMap<PathBuf, Vec<(BreakpointId, Breakpoint)>>,
    last_id: u64,
    /// The debug sessions that are running.
    sessions: Vec<DebugSessionId>,
    /// The files each of them stops in: those whose breakpoints it is told.
    stops_in: HashSet<(DebugSessionId, PathBuf)>,
    verified: HashMap<(DebugSessionId, BreakpointId), usize>,
}

impl Breakpoints {
    /// The breakpoints that were written down, each with a new id.
    pub fn from_saved(saved: &[SavedBreakpoint]) -> Self {
        let mut breakpoints = Self::default();
        for saved in saved {
            breakpoints.set(&saved.file, saved.breakpoint.clone());
        }
        breakpoints
    }

    /// All of them as they are written down: by file, then by line.
    pub fn saved(&self) -> Vec<SavedBreakpoint> {
        let saved = |(file, breakpoint): (&Path, &Breakpoint)| SavedBreakpoint {
            file: file.to_path_buf(),
            breakpoint: breakpoint.clone(),
        };
        let all = self.files.iter().flat_map(|(file, of_file)| {
            let mut of_file: Vec<_> = of_file.iter().map(|(_, b)| (file.as_path(), b)).collect();
            of_file.sort_by_key(|(_, breakpoint)| breakpoint.line);
            of_file
        });
        all.map(saved).collect()
    }

    /// The files that have breakpoints.
    pub fn files(&self) -> impl Iterator<Item = &Path> {
        self.files.keys().map(PathBuf::as_path)
    }

    /// The breakpoints of `file`, in the order they were set.
    pub fn in_file(&self, file: &Path) -> &[(BreakpointId, Breakpoint)] {
        self.files.get(file).map_or(&[], Vec::as_slice)
    }

    /// The breakpoint `id` and its file. `None` once it was removed.
    pub fn get(&self, id: BreakpointId) -> Option<(&Path, &Breakpoint)> {
        self.files.iter().find_map(|(file, of_file)| {
            let (_, breakpoint) = of_file.iter().find(|(other, _)| *other == id)?;
            Some((file.as_path(), breakpoint))
        })
    }

    /// Puts `breakpoint` in `file`. The one already on its line, if any, becomes it and
    /// keeps its id; no session has verified it as it is now.
    pub fn set(&mut self, file: &Path, breakpoint: Breakpoint) -> BreakpointId {
        let of_file = self.files.entry(file.to_path_buf()).or_default();
        let on_line = of_file.iter_mut().find(|(_, b)| b.line == breakpoint.line);
        if let Some((id, there)) = on_line {
            let id = *id;
            *there = breakpoint;
            self.verified.retain(|(_, verified), _| *verified != id);
            return id;
        }
        self.last_id += 1;
        of_file.push((BreakpointId(self.last_id), breakpoint));
        BreakpointId(self.last_id)
    }

    /// Takes the breakpoint `id` away. Returns it, with the file it was in.
    pub fn remove(&mut self, id: BreakpointId) -> Option<(PathBuf, Breakpoint)> {
        let file = self.get(id)?.0.to_path_buf();
        let of_file = self.files.get_mut(&file)?;
        let index = of_file.iter().position(|(other, _)| *other == id)?;
        let (_, breakpoint) = of_file.remove(index);
        if of_file.is_empty() {
            self.files.remove(&file);
        }
        self.verified.retain(|(_, verified), _| *verified != id);
        Some((file, breakpoint))
    }

    /// The text of `file` was edited: its breakpoints, in the order [`Self::in_file`] gives
    /// them, are now shown on `lines` (see [`Self::shown_line`]). Each is moved by as much
    /// as it is shown to have moved, and so is where the debug sessions have it. Where
    /// two ended up on one line, the first stays and the other is removed. Returns whether
    /// anything changed.
    pub fn moved_to(&mut self, file: &Path, lines: &[usize]) -> bool {
        let Some(before) = self.files.get(file).cloned() else {
            return false;
        };
        let moves = before.iter().zip(lines).map(|((id, _), to)| {
            let from = self.shown_line(*id).unwrap_or(*to);
            (*id, *to, from)
        });
        let moves: Vec<_> = moves.collect();
        let moved = |line: usize, to: usize, from: usize| (line + to).saturating_sub(from);
        let Some(of_file) = self.files.get_mut(file) else {
            return false;
        };
        for ((_, breakpoint), (_, to, from)) in of_file.iter_mut().zip(&moves) {
            breakpoint.line = moved(breakpoint.line, *to, *from);
        }
        for ((_, id), line) in &mut self.verified {
            if let Some((_, to, from)) = moves.iter().find(|(moved, ..)| moved == id) {
                *line = moved(*line, *to, *from);
            }
        }
        let mut taken = Vec::new();
        of_file.retain(|(_, breakpoint)| {
            let free = !taken.contains(&breakpoint.line);
            taken.push(breakpoint.line);
            free
        });
        let ids: Vec<_> = of_file.iter().map(|(id, _)| *id).collect();
        let gone = |id: &BreakpointId| before.iter().any(|(b, _)| b == id) && !ids.contains(id);
        self.verified.retain(|(_, id), _| !gone(id));
        *of_file != before
    }

    /// After `from` was renamed or moved to `to`: the breakpoints of the file at `from`,
    /// or of the files inside it, are those of the files at their new paths.
    pub fn rename(&mut self, from: &Path, to: &Path) {
        let inside = |file: &&PathBuf| file.starts_with(from);
        let moved: Vec<PathBuf> = self.files.keys().filter(inside).cloned().collect();
        for file in moved {
            let (Some(of_file), Ok(rest)) = (self.files.remove(&file), file.strip_prefix(from))
            else {
                continue;
            };
            let file = match rest.as_os_str().is_empty() {
                true => to.to_path_buf(),
                false => to.join(rest),
            };
            self.files.insert(file, of_file);
        }
    }

    /// The breakpoint of `file` on `line`, if there is one.
    pub fn at_line(&self, file: &Path, line: usize) -> Option<BreakpointId> {
        let on_line = |(_, breakpoint): &&(BreakpointId, Breakpoint)| breakpoint.line == line;
        self.in_file(file).iter().find(on_line).map(|(id, _)| *id)
    }

    /// `session` started: what it says of the breakpoints counts until it ends.
    pub fn begin_session(&mut self, session: DebugSessionId) {
        if !self.sessions.contains(&session) {
            self.sessions.push(session);
        }
    }

    /// `session`, which is running, stops in `file`: it is told the breakpoints of the
    /// file, and until it ends those that no session has confirmed are unverified.
    pub fn stops_in(&mut self, session: DebugSessionId, file: &Path) {
        if self.sessions.contains(&session) {
            self.stops_in.insert((session, file.to_path_buf()));
        }
    }

    /// How to draw the breakpoint `id`. `None` once it was removed.
    pub fn shown(&self, id: BreakpointId) -> Option<BreakpointShown> {
        let (file, breakpoint) = self.get(id)?;
        let mut waited = self.stops_in.iter().filter(|(_, of)| of == file).peekable();
        let nobody = waited.peek().is_none();
        let confirmed = waited.any(|(session, _)| self.verified.contains_key(&(*session, id)));
        Some(match breakpoint.enabled {
            false => BreakpointShown::Disabled,
            true if nobody || confirmed => BreakpointShown::Verified,
            true => BreakpointShown::Unverified,
        })
    }

    /// The line to draw the breakpoint `id` on: where the program will really stop, if a
    /// debug session that is running took it on another line (the first one that did),
    /// else its own. `None` once it was removed.
    pub fn shown_line(&self, id: BreakpointId) -> Option<usize> {
        let (_, breakpoint) = self.get(id)?;
        let taken_on = |session: &DebugSessionId| self.verified.get(&(*session, id));
        let taken_on = self.sessions.iter().find_map(taken_on);
        Some(match taken_on {
            Some(&line) if breakpoint.enabled => line,
            _ => breakpoint.line,
        })
    }

    /// The breakpoint of `file` that is shown on `line` (see [`Self::shown_line`]), if
    /// there is one; else the one that is on `line` and shown on another, since the line
    /// can have no other.
    pub fn shown_on_line(&self, file: &Path, line: usize) -> Option<BreakpointId> {
        let mut ids = self.in_file(file).iter().map(|(id, _)| *id);
        let shown = ids.find(|id| self.shown_line(*id) == Some(line));
        shown.or_else(|| self.at_line(file, line))
    }

    /// What `session` knows about the breakpoint `id`.
    pub fn state(&self, session: DebugSessionId, id: BreakpointId) -> BreakpointState {
        match self.verified.get(&(session, id)) {
            Some(&line) => BreakpointState::Verified { line },
            None => BreakpointState::Unverified,
        }
    }

    /// The adapter of `session` answered about the breakpoint `id`.
    pub fn set_state(&mut self, session: DebugSessionId, id: BreakpointId, state: BreakpointState) {
        match state {
            BreakpointState::Verified { line } if self.get(id).is_some() => {
                self.verified.insert((session, id), line);
            }
            _ => {
                self.verified.remove(&(session, id));
            }
        }
    }

    /// `session` is over: what it knew is forgotten.
    pub fn end_session(&mut self, session: DebugSessionId) {
        self.verified.retain(|(of, _), _| *of != session);
        self.stops_in.retain(|(of, _)| *of != session);
        self.sessions.retain(|running| *running != session);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(breakpoints: &Breakpoints, file: &str) -> Vec<usize> {
        let of_file = breakpoints.in_file(Path::new(file)).iter();
        of_file.map(|(_, breakpoint)| breakpoint.line).collect()
    }

    #[test]
    fn breakpoints_are_set_changed_and_removed_one_per_line() {
        let mut breakpoints = Breakpoints::default();
        let file = Path::new("/p/main.rs");
        let first = breakpoints.set(file, Breakpoint::at(3));
        let second = breakpoints.set(file, Breakpoint::at(7));
        // The same line again: the breakpoint there is changed, not doubled.
        let conditional = Breakpoint {
            enabled: false,
            condition: Some("x > 1".into()),
            hit_count: Some(">= 3".into()),
            log_message: Some("x is {x}".into()),
            ..Breakpoint::at(3)
        };
        assert_eq!(breakpoints.set(file, conditional.clone()), first);
        assert_eq!(breakpoints.get(first), Some((file, &conditional)));
        assert_eq!(lines(&breakpoints, "/p/main.rs"), [3, 7]);

        assert_eq!(breakpoints.remove(first), Some((file.into(), conditional)));
        assert_eq!(breakpoints.get(first), None);
        assert_eq!(breakpoints.remove(first), None);
        breakpoints.remove(second);
        assert_eq!(breakpoints.files().count(), 0);
    }

    #[test]
    fn breakpoints_take_the_lines_edits_left_them_on_and_follow_renames() {
        let mut breakpoints = Breakpoints::default();
        let file = Path::new("/p/src/main.rs");
        let ids = [2, 5, 6].map(|line| breakpoints.set(file, Breakpoint::at(line)));
        breakpoints.set(Path::new("/p/src.txt"), Breakpoint::at(0));
        assert!(!breakpoints.moved_to(file, &[2, 5, 6]));
        // Two lines were joined: the breakpoint that came second is gone.
        assert!(breakpoints.moved_to(file, &[4, 7, 7]));
        assert_eq!(lines(&breakpoints, "/p/src/main.rs"), [4, 7]);
        assert_eq!(breakpoints.get(ids[2]), None);

        // A folder renamed takes the files inside it; a file that only starts alike stays.
        breakpoints.rename(Path::new("/p/src"), Path::new("/p/code"));
        assert_eq!(lines(&breakpoints, "/p/code/main.rs"), [4, 7]);
        assert_eq!(lines(&breakpoints, "/p/src.txt"), [0]);
        breakpoints.rename(Path::new("/p/code/main.rs"), Path::new("/p/lib.rs"));
        assert_eq!(breakpoints.get(ids[0]).unwrap().0, Path::new("/p/lib.rs"));
    }

    #[test]
    fn each_debug_session_has_its_own_state_of_a_breakpoint() {
        use BreakpointState::{Unverified, Verified};
        let mut breakpoints = Breakpoints::default();
        let file = Path::new("/p/main.rs");
        let id = breakpoints.set(file, Breakpoint::at(3));
        let (one, two) = (DebugSessionId(1), DebugSessionId(2));
        assert_eq!(breakpoints.state(one, id), Unverified);
        // The adapter may have moved it to a line it can stop at.
        breakpoints.set_state(one, id, Verified { line: 4 });
        assert_eq!(breakpoints.state(one, id), Verified { line: 4 });
        assert_eq!(breakpoints.state(two, id), Unverified);
        breakpoints.set_state(two, id, Verified { line: 3 });
        breakpoints.end_session(one);
        assert_eq!(breakpoints.state(one, id), Unverified);
        assert_eq!(breakpoints.state(two, id), Verified { line: 3 });
        // Changed by the user: to be confirmed again.
        breakpoints.set(file, Breakpoint::at(3));
        assert_eq!(breakpoints.state(two, id), Unverified);
    }

    #[test]
    fn a_breakpoint_is_shown_by_what_the_running_sessions_say() {
        use BreakpointShown::{Disabled, Unverified, Verified};
        let mut breakpoints = Breakpoints::default();
        let file = Path::new("/p/main.rs");
        let id = breakpoints.set(file, Breakpoint::at(3));
        assert_eq!(breakpoints.at_line(file, 3), Some(id));
        assert_eq!(breakpoints.at_line(file, 4), None);
        // Nothing is being debugged: nothing says it will not hold.
        assert_eq!(breakpoints.shown(id), Some(Verified));
        let (one, two) = (DebugSessionId(1), DebugSessionId(2));
        breakpoints.begin_session(one);
        breakpoints.begin_session(two);
        // A session that does not stop in the file says nothing of it either.
        assert_eq!(breakpoints.shown(id), Some(Verified));
        breakpoints.stops_in(one, Path::new("/p/other.rs"));
        assert_eq!(breakpoints.shown(id), Some(Verified));
        breakpoints.stops_in(one, file);
        breakpoints.stops_in(two, file);
        assert_eq!(breakpoints.shown(id), Some(Unverified));
        // One session that took it is enough.
        breakpoints.set_state(two, id, BreakpointState::Verified { line: 3 });
        assert_eq!(breakpoints.shown(id), Some(Verified));
        breakpoints.end_session(two);
        assert_eq!(breakpoints.shown(id), Some(Unverified));
        breakpoints.end_session(one);
        assert_eq!(breakpoints.shown(id), Some(Verified));

        let disabled = Breakpoint {
            enabled: false,
            ..Breakpoint::at(3)
        };
        breakpoints.set(file, disabled);
        assert_eq!(breakpoints.shown(id), Some(Disabled));
        breakpoints.remove(id);
        assert_eq!(breakpoints.shown(id), None);
    }

    #[test]
    fn breakpoints_are_written_down_by_file_and_line() {
        let mut breakpoints = Breakpoints::default();
        breakpoints.set(Path::new("/p/b.rs"), Breakpoint::at(9));
        breakpoints.set(Path::new("/p/a.rs"), Breakpoint::at(5));
        let logpoint = Breakpoint {
            log_message: Some("here".into()),
            ..Breakpoint::at(1)
        };
        breakpoints.set(Path::new("/p/a.rs"), logpoint);
        let saved = breakpoints.saved();
        let places: Vec<_> = saved
            .iter()
            .map(|s| (s.file.to_str().unwrap(), s.breakpoint.line))
            .collect();
        assert_eq!(places, [("/p/a.rs", 1), ("/p/a.rs", 5), ("/p/b.rs", 9)]);
        assert_eq!(Breakpoints::from_saved(&saved).saved(), saved);
    }

    #[test]
    fn a_breakpoint_is_shown_where_a_running_session_took_it() {
        let mut breakpoints = Breakpoints::default();
        let file = Path::new("/p/main.rs");
        let (first, second) = (DebugSessionId(1), DebugSessionId(2));
        let id = breakpoints.set(file, Breakpoint::at(3));
        let other = breakpoints.set(file, Breakpoint::at(8));
        assert_eq!(breakpoints.shown_line(id), Some(3));

        // The first session that took it says where; one that did not says nothing.
        breakpoints.begin_session(first);
        breakpoints.begin_session(second);
        breakpoints.set_state(second, id, BreakpointState::Verified { line: 6 });
        assert_eq!(breakpoints.shown_line(id), Some(6));
        breakpoints.set_state(first, id, BreakpointState::Verified { line: 5 });
        assert_eq!(breakpoints.shown_line(id), Some(5));
        assert_eq!(breakpoints.shown_on_line(file, 5), Some(id));
        assert_eq!(breakpoints.shown_on_line(file, 4), None);
        // Its own line can take no other: it is the one there too.
        assert_eq!(breakpoints.shown_on_line(file, 3), Some(id));

        // An edit moved what is shown: the breakpoint and what the sessions know follow.
        assert!(breakpoints.moved_to(file, &[7, 10]));
        assert_eq!(lines(&breakpoints, "/p/main.rs"), [5, 10]);
        assert_eq!(
            breakpoints.state(first, id),
            BreakpointState::Verified { line: 7 }
        );
        assert_eq!(
            breakpoints.state(second, id),
            BreakpointState::Verified { line: 8 }
        );
        assert_eq!(breakpoints.shown_line(other), Some(10));

        // Not enabled, it is on its own line; and so it is when the sessions end.
        let mut off = Breakpoint::at(5);
        off.enabled = false;
        breakpoints.set(file, off);
        assert_eq!(breakpoints.shown_line(id), Some(5));
        // Changed, it is to be taken again.
        breakpoints.set(file, Breakpoint::at(5));
        assert_eq!(breakpoints.shown_line(id), Some(5));
        breakpoints.set_state(first, id, BreakpointState::Verified { line: 7 });
        breakpoints.set_state(second, id, BreakpointState::Verified { line: 8 });
        assert_eq!(breakpoints.shown_line(id), Some(7));
        breakpoints.end_session(first);
        assert_eq!(breakpoints.shown_line(id), Some(8));
        breakpoints.end_session(second);
        assert_eq!(breakpoints.shown_line(id), Some(5));
    }
}
