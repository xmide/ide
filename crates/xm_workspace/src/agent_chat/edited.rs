//! The files that the agent of a chat and its subagents edited, as their tool calls say it: only
//! those say who did it. What a command changed is in none of them.
//!
//! - It is kept as the calls come, also while the chat is not in view, and counted again only when
//!   one of them edited something. One that failed did not, and one that is not finished did not
//!   yet.
//! - A file is there once, by where it really is. That is asked of the disk on another thread, so
//!   it is counted a moment after the agent said it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use gpui::{AppContext, Context, Task};
use xm_agents::{Change, Child, Session, SessionKey, ToolCall, ToolContent, ToolKind, ToolStatus};

use super::{AgentChat, Chat, tool_call};

/// How many files are followed, as the agents write their paths.
const MOST_FILES: usize = 1000;
/// How long the disk is waited for before it is said that something may be missing.
const LATE: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Edited {
    /// The calls that edited something, by their session and entry.
    calls: HashMap<(SessionKey, usize), Call>,
    last_number: u64,
    /// Where what an agent calls so is, once it was looked for.
    places: HashMap<PathBuf, Option<Place>>,
    to_look: HashSet<PathBuf>,
    is_looking: bool,
    /// The disk does not answer, as that of a machine that is gone. This says it after a while.
    is_late: bool,
    late: Option<Task<()>>,
    /// Those of what is seen: of the chat, or of the subagent that is read.
    files: Vec<EditedFile>,
    missing: Missing,
    /// How many times they were counted: others may be edited since.
    counts: u64,
    /// Of which sessions they are.
    of: HashSet<SessionKey>,
    /// As if the disk did not answer.
    #[cfg(test)]
    waits: bool,
}

/// What is known not to be among the files.
#[derive(Default, PartialEq)]
struct Missing {
    /// There were more than are followed.
    is_cut: bool,
    /// An edit did not say of which file it was.
    is_nameless: bool,
    /// The disk does not say where one is.
    is_late: bool,
}

struct Call {
    /// They are in the order in which they were finished.
    number: u64,
    paths: Vec<PathBuf>,
    /// Not one that was cancelled.
    is_sure: bool,
    /// It said more files than are followed.
    is_cut: bool,
}

#[derive(PartialEq)]
struct Place {
    path: PathBuf,
    is_there: bool,
}

/// A file that was edited.
#[derive(PartialEq)]
pub(crate) struct EditedFile {
    /// Where it really is.
    pub path: PathBuf,
    /// Whether it was there when it was looked for last.
    pub is_there: bool,
    /// How many tool calls edited it, and how many of those were cancelled: they may not have.
    pub edits: usize,
    pub unsure: usize,
    /// The session and the entry of the last one.
    pub last: (SessionKey, usize),
    /// Who did.
    pub by: BTreeSet<SessionKey>,
}

/// What a tool call edited, with whether that is sure. `None` if it did not, or not yet. One that
/// is sure can be without a file: it did not say which.
fn edits_of(call: &ToolCall, folder: &Path) -> Option<(Vec<PathBuf>, bool)> {
    let is_sure = match call.status {
        ToolStatus::Completed => true,
        ToolStatus::Cancelled => false,
        ToolStatus::Pending | ToolStatus::InProgress | ToolStatus::Failed => return None,
    };
    let changed = call.content.iter().filter_map(|it| match it {
        ToolContent::Diff { path, .. } => Some(path),
        ToolContent::Content(_) | ToolContent::Session(_) | ToolContent::Terminal(_) => None,
    });
    // A change can be too large to be said, and then only the place of it is.
    let is_edit = [ToolKind::Edit, ToolKind::Delete, ToolKind::Move].contains(&call.kind);
    let places = call.locations.iter().map(|it| &it.path);
    let places = places.filter(|_| is_edit);
    let paths = changed
        .chain(places)
        .filter(|it| !it.as_os_str().is_empty());
    let paths: BTreeSet<_> = paths.map(|it| folder.join(it)).collect();
    let is_one = !paths.is_empty() || is_edit && is_sure;
    is_one.then(|| (paths.into_iter().collect(), is_sure))
}

/// Where `path` really is, with its letters as the disk has them. Of one that is not there, where
/// it would be: a `..` after a folder that is not there is taken off, as programs do before they ask
/// the disk.
#[allow(
    clippy::disallowed_methods,
    reason = "an agent works on this machine, and in a window of another there is none"
)]
fn look(path: &Path) -> Place {
    let mut all = path.ancestors();
    let found = all.find_map(|it| Some((it, it.canonicalize().ok()?)));
    let (there, mut real) = found.unwrap_or((Path::new(""), PathBuf::new()));
    let (mut is_there, mut goes_up) = (there == path, false);
    for part in path.strip_prefix(there).unwrap_or(path).components() {
        match part {
            Component::ParentDir => goes_up = real.pop() || goes_up,
            Component::CurDir => {}
            _ => real.push(part),
        }
    }
    if goes_up && let Ok(it) = real.canonicalize() {
        (is_there, real) = (true, it);
    }
    Place {
        path: real,
        is_there,
    }
}

impl Edited {
    /// Takes in what a tool call says now. Whether they are to be counted again.
    fn take(&mut self, at: (SessionKey, usize), call: &ToolCall, folder: &Path) -> bool {
        let Some((mut paths, is_sure)) = edits_of(call, folder) else {
            return self.calls.remove(&at).is_some();
        };
        let mut is_cut = false;
        paths.retain(|it| {
            let is_known = self.places.contains_key(it);
            if !is_known && self.places.len() >= MOST_FILES {
                is_cut = true;
                return false;
            }
            if !is_known {
                self.places.insert(it.clone(), None);
            }
            true
        });
        let before = self.calls.get(&at);
        let number = before.map_or(self.last_number + 1, |it| it.number);
        self.last_number = self.last_number.max(number);
        // Also one that is known: it can be gone by this.
        self.to_look.extend(paths.iter().cloned());
        let call = Call {
            number,
            paths,
            is_sure,
            is_cut,
        };
        self.calls.insert(at, call);
        true
    }

    /// Counts what these sessions edited. Whether that is something else than before.
    fn count(&mut self, sessions: HashSet<SessionKey>) -> bool {
        let calls = self.calls.iter().filter(|(at, _)| sessions.contains(&at.0));
        let mut calls: Vec<_> = calls.collect();
        calls.sort_unstable_by_key(|(_, call)| call.number);
        let mut files = BTreeMap::<&Path, EditedFile>::new();
        let mut missing = Missing::default();
        for (at, call) in calls {
            missing.is_cut |= call.is_cut;
            missing.is_nameless |= call.paths.is_empty() && !call.is_cut;
            for path in &call.paths {
                let Some(place) = &self.places[path] else {
                    missing.is_late = self.is_late;
                    continue;
                };
                let file = files.entry(&place.path).or_insert_with(|| EditedFile {
                    path: place.path.clone(),
                    is_there: false,
                    edits: 0,
                    unsure: 0,
                    last: *at,
                    by: BTreeSet::new(),
                });
                file.is_there |= place.is_there;
                // One call can write its path in two ways.
                if file.edits == 0 || file.last != *at {
                    file.edits += 1;
                    file.unsure += usize::from(!call.is_sure);
                }
                file.last = *at;
                file.by.insert(at.0);
            }
        }
        let files: Vec<_> = files.into_values().collect();
        let is_other = files != self.files || missing != self.missing;
        self.counts += 1;
        (self.files, self.missing, self.of) = (files, missing, sessions);
        is_other
    }
}

impl Chat {
    /// The files that the chat edited, or the subagent that is read, with those under it: each
    /// once, by their paths.
    pub fn edited(&self) -> &[EditedFile] {
        &self.edited.files
    }

    /// A number that is another once other files may be edited.
    pub fn edits(&self) -> u64 {
        self.edited.counts
    }

    /// Where all files are that the chat and its subagents are sure to have edited, whatever is read.
    pub fn all_edited(&self) -> HashSet<&Path> {
        let Edited { calls, places, .. } = &self.edited;
        let sure = calls.values().filter(|it| it.is_sure);
        let places = sure.flat_map(|it| &it.paths).map(|it| &places[it]);
        places.flatten().map(|it| &*it.path).collect()
    }

    /// How many there are. What is not sure is said so, and that there are some of which nothing is
    /// known.
    pub fn edited_in_words(&self) -> Option<String> {
        let files = self.edited();
        let sure = files.iter().filter(|it| it.unsure < it.edits).count();
        let count = |count| match count {
            1 => "1 file".into(),
            _ => format!("{count} files"),
        };
        let missing = &self.edited.missing;
        let are_more = missing.is_cut || missing.is_late;
        let more = if are_more { " or more" } else { "" };
        Some(match (sure, files.len()) {
            (_, 0) if *missing == Missing::default() => return None,
            (_, 0) => "Edited files not known".into(),
            (0, all) => format!("May have edited {}{more}", count(all)),
            _ if are_more => format!("Edited {}{more}", count(sure)),
            (sure, all) if sure < all => format!("Edited {}, maybe {all}", count(sure)),
            (sure, _) => format!("Edited {}", count(sure)),
        })
    }

    /// What is not among them, and why.
    pub fn not_in_edited(&self) -> Vec<&'static str> {
        let (open, sessions) = (self.open_subagent(), self.sessions_seen());
        let running = self.running.as_ref();
        let sessions = sessions.iter();
        let sessions = sessions.filter_map(|it| running?.sessions.get(*it));
        let is_full = self.is_full_in(open) || {
            let mut all = sessions.clone();
            all.any(|it| it.conversation().is_full())
        };
        let has_no_start =
            |it: &Session| it.lacks_history() || it.child().is_some_and(Child::was_let_go);
        let has_no_start = sessions.clone().any(has_no_start);
        let are_some_gone =
            open.is_none() && (self.leaves_out_subagents() || self.subagents_let_go() > 0);
        let all = [
            (true, "What commands changed is not in this list."),
            (
                is_full,
                "A conversation is full: what was edited after that is not in it either.",
            ),
            (
                has_no_start,
                "Nor what was edited before, where the start of a conversation is not known.",
            ),
            (
                are_some_gone,
                "Nor what subagents edited that are not kept or not followed.",
            ),
            (
                self.edited.missing.is_nameless,
                "Some edits did not say which file they changed.",
            ),
            (
                self.edited.missing.is_cut,
                "There are more files, which are not in it.",
            ),
            (
                self.edited.missing.is_late,
                "Not all are in it: the disk does not answer.",
            ),
        ];
        let said = all.into_iter().filter(|(is_so, _)| *is_so);
        said.map(|(_, said)| said).collect()
    }

    /// The chat with all its subagents, or the one that is read with those under it.
    fn sessions_seen(&self) -> HashSet<SessionKey> {
        let rows = self.subagents();
        let Some(open) = self.open_subagent() else {
            let own = self.running.as_ref().and_then(|it| it.key);
            return rows.iter().map(|it| it.key).chain(own).collect();
        };
        let after = rows.iter().skip_while(|it| it.key != open.key).skip(1);
        let under = after.take_while(|it| it.depth > open.depth);
        under.map(|it| it.key).chain([open.key]).collect()
    }

    /// Counts them again. Whether they are others.
    pub(super) fn count_edited(&mut self) -> bool {
        let sessions = self.sessions_seen();
        self.edited.count(sessions)
    }

    /// Takes in what changed in the sessions. Whether other files are seen by that.
    pub(super) fn follow_edited(&mut self, changes: &BTreeSet<Change>) -> bool {
        let Some(running) = &self.running else {
            return false;
        };
        let (mut is_other, edited) = (false, &mut self.edited);
        for change in changes {
            if let Change::Entry(key, entry) = change
                && let Some(session) = running.sessions.get(*key)
                && let Some(call) = tool_call(session, *entry)
            {
                is_other |= edited.take((*key, *entry), call, session.folder());
            }
        }
        // Who it is under is known later than what one did, and one can be let go.
        let is_of_session = |it: &Change| matches!(it, Change::Session(_));
        let are_sessions_other = !edited.calls.is_empty() && changes.iter().any(is_of_session);
        if are_sessions_other {
            let is_kept = |at: &(SessionKey, usize)| running.sessions.get(at.0).is_some();
            edited.calls.retain(|at, _| is_kept(at));
        }
        if !is_other && !are_sessions_other {
            return false;
        }
        is_other |= self.sessions_seen() != self.edited.of;
        is_other && self.count_edited()
    }
}

impl AgentChat {
    #[cfg(test)]
    pub fn disk_is_silent(&mut self) {
        self.chat.as_mut().unwrap().edited.waits = true;
    }

    /// Has it looked again whether the files are still there.
    pub(crate) fn look_for_edited(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = &mut self.chat {
            let edited = &mut chat.edited;
            edited.to_look.extend(edited.places.keys().cloned());
            self.look_at_edited(cx);
        }
    }

    /// Looks where the files are of which that is not known.
    pub(super) fn look_at_edited(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = &mut self.chat else {
            return;
        };
        let (number, edited) = (chat.number, &mut chat.edited);
        if edited.is_looking || edited.to_look.is_empty() {
            return;
        }
        edited.is_looking = true;
        edited.late = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LATE).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(chat) = this.chat_mut(number) {
                    chat.edited.is_late = true;
                    if chat.count_edited() {
                        cx.notify();
                    }
                }
            });
        }));
        #[cfg(test)]
        if edited.waits {
            return;
        }
        let paths = std::mem::take(&mut edited.to_look);
        let looked = cx.background_spawn(async move {
            let places = paths.into_iter().map(|it| (look(&it), it));
            places.collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let looked = looked.await;
            let _ = this.update(cx, |this, cx| {
                let Some(chat) = this.chat_mut(number) else {
                    return;
                };
                (chat.edited.is_looking, chat.edited.late) = (false, None);
                let mut is_other = std::mem::take(&mut chat.edited.is_late);
                for (mut place, path) in looked {
                    let known = chat.edited.places.entry(path).or_default();
                    if let Some(before) = known
                        && !place.is_there
                    {
                        // It was a link, or was written in other letters: that is not seen now.
                        place.path.clone_from(&before.path);
                    }
                    is_other |= known.as_ref() != Some(&place);
                    *known = Some(place);
                }
                if is_other {
                    // Also if it is of what is not read here: another chat can have it in its list.
                    chat.count_edited();
                    cx.notify();
                }
                // What came meanwhile.
                this.look_at_edited(cx);
            });
        })
        .detach();
    }
}
