//! The sessions that an agent keeps from before, as it lists them for a folder.
//!
//! The agent has them and says what they are; nothing of it is kept here after the list goes. It
//! is a program that is not trusted: how many there are, how long their names are and that each is
//! of the folder that was asked for is checked. What is wrong is left out, and the rest stays.
//!
//! What an agent calls a session is for the agent only. It is not given to who draws the list, so
//! that it is never shown in the place of a name.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde_json::Value;

use crate::agent::Call;
use crate::child::cut;
use crate::content::{take_list, take_text};
use crate::session::Failure;

/// How many are listed, and in how many parts: an agent can go on without an end.
const MOST: usize = 2000;
const MOST_PAGES: usize = 200;

/// How long a title may be, in bytes. The rest is cut off.
const LONGEST_TITLE: usize = 1000;
/// One with a longer name, or a list with a longer cursor, is not of an agent that means well.
const LONGEST_ID: usize = 1000;
const LONGEST_CURSOR: usize = 10_000;
/// How long a name may be to be an argument of a command.
const LONGEST_PLAIN: usize = 200;

/// What an agent can do with the sessions it keeps. It says so when it is connected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PastAbilities {
    pub list: bool,
    /// It opens one with its conversation.
    pub load: bool,
    /// It opens one without: it knows what was said, and does not say it.
    pub resume: bool,
    pub delete: bool,
    pub rename: bool,
}

/// A session that the agent keeps. A copy of it can be used for as long as the agent runs, also
/// after the list was asked for again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PastSession {
    pub(crate) id: String,
    pub(crate) folder: PathBuf,
    pub(crate) title: Option<String>,
    pub(crate) updated: Option<Timestamp>,
}

/// What is done about one, or went wrong.
#[derive(Clone, Debug, PartialEq)]
pub enum PastWork {
    Deleting,
    Renaming,
    /// It was not, or nobody knows: the agent ended before it answered.
    NotDeleted(Failure),
    NotRenamed(Failure),
}

impl PastWork {
    /// Whether the agent was asked, and has not answered.
    pub fn is_going(&self) -> bool {
        matches!(self, Self::Deleting | Self::Renaming)
    }
}

/// The sessions of a folder that the agent keeps, as far as they were asked for.
#[derive(Default)]
pub struct PastSessions {
    folder: Option<PathBuf>,
    found: Vec<PastSession>,
    /// The agent's names for those that were found, those that were deleted since too.
    ids: HashSet<String>,
    /// Where the next part starts, in the agent's words, and all that it said before.
    next: Option<String>,
    cursors: HashSet<String>,
    /// The request for a part, with its number.
    pub(crate) asked: Option<(u64, Call)>,
    failure: Option<Failure>,
    leaves_out: bool,
    elsewhere: usize,
    pub(crate) works: HashMap<String, PastWork>,
    /// The same list, asked for again. This one stays until that is there, and if it does not come.
    anew: Option<Box<Self>>,
}

/// A part of the list, read and checked. That is done where it arrives, as it can be long.
#[derive(Debug)]
pub(crate) struct Page {
    sessions: Vec<PastSession>,
    next: Option<String>,
    leaves_out: bool,
    elsewhere: usize,
}

impl PastSession {
    /// What the agent calls it for a person, in the words of the user or of a model: it may have
    /// characters that are not seen. Without this there is nothing to call it by but its time.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// When something was last done in it, as the agent says: that can be in the future.
    pub fn updated(&self) -> Option<Timestamp> {
        self.updated
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Its own among those of its agent, for who draws the list.
    pub fn number(&self) -> u64 {
        let mut hash = DefaultHasher::new();
        self.id.hash(&mut hash);
        hash.finish()
    }

    /// The agent's name for it, by which it is known again when the IDE runs another time.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Whether [`Self::id`] can be an argument of a command and is read there as nothing else: not as
    /// an option, a path or more than one.
    pub fn is_plain(&self) -> bool {
        let is_plain = |it: char| it.is_ascii_alphanumeric() || matches!(it, '-' | '_');
        self.id.starts_with(|it: char| it.is_ascii_alphanumeric())
            && self.id.len() <= LONGEST_PLAIN
            && self.id.chars().all(is_plain)
    }

    /// Whether it is the same session, whatever was said of it since.
    pub fn is(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl PastSessions {
    /// The folder they are of. `None` if they were not asked for.
    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    /// Those that were found, in the order the agent gave them. Those that are open are here too.
    pub fn found(&self) -> &[PastSession] {
        &self.found
    }

    /// Whether the agent has not answered yet. It may never do. Not of a list that is asked for again.
    pub fn is_asking(&self) -> bool {
        self.asked.is_some()
    }

    /// Whether the list was asked for again, and what is here is still that of before.
    pub fn is_looking_again(&self) -> bool {
        self.anew.as_ref().is_some_and(|it| it.is_asking())
    }

    /// Whether it was, and that did not come.
    pub(crate) fn is_to_look_again(&self) -> bool {
        self.anew.is_some() && !self.is_looking_again()
    }

    /// Whether nothing was ever listed, as the first part did not come.
    pub(crate) fn never_came(&self) -> bool {
        self.failure.is_some() && self.next.is_none()
    }

    /// Whether the agent has another part, to be asked for.
    pub fn has_more(&self) -> bool {
        self.next.is_some()
    }

    /// Why the last part that was asked for did not come. What was found before is here still.
    pub fn failure(&self) -> Option<&Failure> {
        let anew = self.anew.as_deref().and_then(Self::failure);
        anew.or(self.failure.as_ref())
    }

    /// Whether there may be some that cannot be asked for: they are too many, or the agent does
    /// not say how to go on.
    pub fn leaves_out(&self) -> bool {
        self.leaves_out
    }

    /// How many the agent listed that are of other folders, which it was not asked for. They are
    /// left out.
    pub fn elsewhere(&self) -> usize {
        self.elsewhere
    }

    /// What is done about one of them.
    pub fn work(&self, past: &PastSession) -> Option<&PastWork> {
        self.works.get(&past.id)
    }

    /// Whether the agent was asked to change one and has not answered.
    pub(crate) fn is_changing(&self, id: &str) -> bool {
        self.works.get(id).is_some_and(PastWork::is_going)
    }

    /// Starts again, for a folder.
    pub(crate) fn start(&mut self, folder: &Path) {
        let mut works = std::mem::take(&mut self.works);
        works.retain(|_, it| it.is_going());
        *self = Self {
            folder: Some(folder.to_owned()),
            works,
            ..Self::default()
        };
    }

    /// Starts again beside what there is.
    pub(crate) fn start_anew(&mut self) {
        self.anew = Some(Box::new(Self {
            folder: self.folder.clone(),
            ..Self::default()
        }));
    }

    /// Whether the new list is to have more parts: one that is here is not in it yet. What is new
    /// comes before it. One that is gone is in no part, so not beyond twice as many as are here.
    pub(crate) fn is_anew_short(&self) -> bool {
        self.anew.as_ref().is_some_and(|anew| {
            let is_lacking = || self.found.iter().any(|it| !anew.ids.contains(&it.id));
            let may_go_on = anew.has_more() && anew.failure.is_none();
            may_go_on && anew.found.len() < 2 * self.found.len() && is_lacking()
        })
    }

    /// Nothing is waited for any more: what was asked.
    pub(crate) fn stop(&mut self) -> Option<Call> {
        let anew = self.anew.take().and_then(|it| it.asked);
        Some(anew.or_else(|| self.asked.take())?.1)
    }

    /// A part is asked for, from this cursor on: of the new list, if there is one.
    pub(crate) fn ask(&mut self, number: u64, call: Call) {
        if let Some(anew) = &mut self.anew {
            return anew.ask(number, call);
        }
        self.asked = Some((number, call));
        self.failure = None;
    }

    pub(crate) fn next(&self) -> Option<&str> {
        self.anew.as_deref().unwrap_or(self).next.as_deref()
    }

    /// Takes the answer to the request `number`, if that is still the one waited for.
    pub(crate) fn answered(&mut self, number: u64, page: Result<Page, Failure>) -> bool {
        if let Some(anew) = &mut self.anew {
            let is_its = anew.answered(number, page);
            if is_its && anew.failure.is_none() && !self.is_anew_short() {
                self.take_anew();
            }
            return is_its;
        }
        if self.asked.take_if(|(it, _)| *it == number).is_none() {
            return false;
        }
        let page = match page {
            Ok(page) => page,
            Err(failure) => {
                self.failure = Some(failure);
                return true;
            }
        };
        self.leaves_out |= page.leaves_out;
        self.elsewhere = self.elsewhere.saturating_add(page.elsewhere);
        for session in page.sessions {
            // The first of two with one name counts.
            if self.ids.contains(&session.id) {
                continue;
            }
            if self.found.len() == MOST {
                self.leaves_out = true;
                break;
            }
            self.ids.insert(session.id.clone());
            self.found.push(session);
        }
        self.next = page.next.filter(|next| {
            // A cursor that was given before leads round and round.
            let goes_on = next.len() <= LONGEST_CURSOR
                && self.found.len() < MOST
                && self.cursors.len() < MOST_PAGES
                && self.cursors.insert(next.clone());
            self.leaves_out |= !goes_on;
            goes_on
        });
        true
    }

    /// The new list takes the place of this. What is done about one, or was not, is still said.
    fn take_anew(&mut self) {
        let Some(anew) = self.anew.take() else {
            return;
        };
        let mut works = std::mem::take(&mut self.works);
        works.retain(|id, it| it.is_going() || anew.ids.contains(id));
        *self = Self { works, ..*anew };
    }

    /// Changes the one that the agent calls so, wherever it was found. Returns whether it was.
    pub(crate) fn change(&mut self, id: &str, change: impl Fn(&mut PastSession)) -> bool {
        let anew = self.anew.iter_mut().flat_map(|it| &mut it.found);
        let all = self.found.iter_mut().chain(anew);
        all.filter(|it| it.id == id).map(change).count() > 0
    }

    /// One was deleted. An answer that is on its way can still have it.
    pub(crate) fn remove(&mut self, id: String) {
        if let Some(anew) = &mut self.anew {
            anew.remove(id.clone());
        }
        self.found.retain(|it| it.id != id);
        self.ids.insert(id);
    }
}

impl Page {
    /// Reads an answer to `session/list` for a folder. `None` if it has no list.
    pub fn read(mut answer: Value, folder: &Path) -> Option<Self> {
        let mut page = Self {
            sessions: Vec::new(),
            // An empty one leads nowhere.
            next: take_text(&mut answer, "nextCursor").filter(|it| !it.is_empty()),
            leaves_out: false,
            elsewhere: 0,
        };
        for mut said in take_list(&mut answer, "sessions")? {
            let id = take_text(&mut said, "sessionId");
            let Some(id) = id.filter(|it| (1..=LONGEST_ID).contains(&it.len())) else {
                continue;
            };
            if said["cwd"].as_str().map(Path::new) != Some(folder) {
                page.elsewhere += 1;
                continue;
            }
            if page.sessions.len() == MOST {
                page.leaves_out = true;
                break;
            }
            page.sessions.push(PastSession {
                title: take_text(&mut said, "title").and_then(|it| title(it, &id)),
                updated: said["updatedAt"].as_str().and_then(time),
                folder: folder.to_owned(),
                id,
            });
        }
        Some(page)
    }
}

/// A title as the agent gave it to the session `id`. Some give that for want of another.
pub(crate) fn title(said: String, id: &str) -> Option<String> {
    let said = cut(said, LONGEST_TITLE);
    Some(said).filter(|it| !it.trim().is_empty() && it.trim() != id)
}

pub(crate) fn time(said: &str) -> Option<Timestamp> {
    said.parse().ok()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The list after an answer with these, and a cursor.
    fn take(past: &mut PastSessions, sessions: &[Value], next: &str) {
        let page = json!({"sessions": sessions, "nextCursor": next});
        past.ask(7, Call(1));
        let page = Page::read(page, Path::new("/project")).unwrap();
        assert!(past.answered(7, Ok(page)));
    }

    fn session(id: &str) -> Value {
        json!({"sessionId": id, "cwd": "/project/"})
    }

    #[test]
    fn a_list_without_an_end_ends() {
        let mut past = PastSessions::default();
        for page in 0..MOST_PAGES {
            take(&mut past, &[], &format!("page {page}"));
            assert!(past.has_more() && !past.leaves_out());
        }
        take(&mut past, &[], "one more");
        assert!(!past.has_more() && past.leaves_out());
        let mut past = PastSessions::default();
        take(&mut past, &[], "");
        assert!(!past.has_more() && !past.leaves_out());

        // Round and round, and a cursor of any length.
        for cursors in [["a", "b", "a"], ["a", "b", &"x".repeat(LONGEST_CURSOR + 1)]] {
            let mut past = PastSessions::default();
            for (at, cursor) in cursors.iter().enumerate() {
                take(&mut past, &[session(&at.to_string())], cursor);
                assert_eq!((past.has_more(), past.leaves_out()), (at < 2, at == 2));
            }
            assert_eq!(past.found().len(), 3);
        }
    }

    #[test]
    fn no_more_are_kept_than_there_may_be() {
        let many = |from: usize| -> Vec<_> {
            let ids = from..from + MOST - 1;
            ids.map(|it| session(&it.to_string())).collect()
        };
        let mut past = PastSessions::default();
        take(&mut past, &many(0), "a");
        assert!(past.has_more() && !past.leaves_out());
        take(&mut past, &many(MOST), "b");
        assert!(!past.has_more() && past.leaves_out());
        assert_eq!(past.found().len(), MOST);
        // Nor of one part.
        let all = [many(0), many(MOST)].concat();
        let page = Page::read(json!({"sessions": all}), Path::new("/project")).unwrap();
        assert!(page.sessions.len() == MOST && page.leaves_out);
        let mut past = PastSessions::default();
        past.ask(7, Call(1));
        assert!(past.answered(7, Ok(page)) && past.leaves_out());
    }

    #[test]
    fn only_a_plain_name_can_be_an_argument() {
        let is_plain = |id: &str| {
            let mut past = PastSessions::default();
            take(&mut past, &[session(id)], "");
            past.found()[0].is_plain()
        };
        let long = "a".repeat(LONGEST_PLAIN);
        for id in [
            "ses_4F2a",
            "550e8400-e29b-41d4-a716-446655440000",
            "7",
            &long,
        ] {
            assert!(is_plain(id), "{id}");
        }
        let longer = format!("{long}a");
        let odd = [
            "--yolo",
            "-r",
            "_a",
            "../a",
            "/a/b.jsonl",
            "a.b",
            "a b",
            "a\nb",
            "a=b",
            "$(a)",
            "a;b",
            " a",
            "\u{e9}a",
            "a\u{e9}",
            "a\0",
            &longer,
        ];
        for id in odd {
            assert!(!is_plain(id), "{id}");
        }
    }

    #[test]
    fn what_makes_no_sense_is_left_out() {
        let (longest, long) = ("i".repeat(LONGEST_ID), "i".repeat(LONGEST_ID + 1));
        let mut titled = session("t");
        titled["title"] = "\u{e9}".repeat(LONGEST_TITLE).into();
        let said = [
            session(&longest),
            session(&long),
            session(""),
            json!({"cwd": "/project"}),
            json!("nothing"),
            json!({"sessionId": "no folder"}),
            titled,
        ];
        let mut past = PastSessions::default();
        take(&mut past, &said, "a");
        let ids: Vec<_> = past.found().iter().map(|it| &*it.id).collect();
        assert_eq!(ids, [&*longest, "t"]);
        let title = past.found()[1].title().unwrap();
        assert_eq!(title.len(), LONGEST_TITLE);
        assert_eq!(past.elsewhere(), 1);
        // One that was deleted does not come back with the next part.
        past.remove("t".into());
        take(&mut past, &[session("t")], "b");
        assert_eq!(past.found().len(), 1);
        // Those of other folders are counted in all parts, and a failure is of the last only.
        past.ask(7, Call(1));
        assert!(past.answered(7, Err(Failure::Disconnected)) && past.failure().is_some());
        let other = json!({"sessionId": "o", "cwd": "/project/../other"});
        take(&mut past, &[other], "c");
        assert!(past.elsewhere() == 2 && past.failure().is_none());
        // Nor with the first, if that was on its way.
        past.start(Path::new("/project"));
        past.remove("t".into());
        take(&mut past, &[session("t"), session("u")], "c");
        assert_eq!(past.found().len(), 1);
    }
}
