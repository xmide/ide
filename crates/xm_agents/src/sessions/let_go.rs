//! Children that made room for others: a session follows a number of them at a time, and some
//! agents make one for each piece of work and say nothing more of it after that.
//!
//! What such a child wrote is gone with its session. What its parent said of it is kept here, as
//! the agent can give it work again, and then says only what is new: without the folder it works
//! in it would be taken for one that works in the folder of its parent.

use std::collections::HashMap;

use super::{SessionKey, Sessions, children::MAX_CHILDREN};
use crate::child::{ActivityKind, Child};
use crate::content::HELD;

/// How much is kept of all of them, in bytes more or less: some ten thousand, with short texts.
const MAX_SIZE: usize = 4 * 1024 * 1024;

pub(super) struct LetGo {
    /// By the agent's names for them.
    gone: HashMap<String, Gone>,
    size: usize,
    pub most: usize,
}

struct Gone {
    root: SessionKey,
    /// The agent's name for the session that started it, which can be let go after it.
    parent: String,
    child: Child,
}

impl Default for LetGo {
    fn default() -> Self {
        Self {
            gone: HashMap::new(),
            size: 0,
            most: MAX_SIZE,
        }
    }
}

impl LetGo {
    pub fn has(&self, id: &str) -> bool {
        self.gone.contains_key(id)
    }

    /// Whether those that cannot be forgotten take all the room.
    fn is_full(&self) -> bool {
        self.size > self.most
    }

    fn put(&mut self, id: String, gone: Gone) {
        self.size += gone.size(&id);
        self.gone.insert(id, gone);
        while self.is_full() {
            // One without a folder of its own is as a new one if the agent names it again.
            let gone = self.gone.iter();
            let can = gone.filter(|(_, it)| it.child.folder.is_none());
            let oldest = can.min_by_key(|(_, it)| it.child.heard_at);
            let Some(oldest) = oldest.map(|(id, _)| id.clone()) else {
                return;
            };
            self.take(&oldest);
        }
    }

    fn take(&mut self, id: &str) -> Option<Gone> {
        let gone = self.gone.remove(id)?;
        self.size -= gone.size(id);
        Some(gone)
    }

    /// The session `root` is closed.
    pub fn forget(&mut self, root: SessionKey) {
        self.gone.retain(|_, it| it.root != root);
        self.size = self.gone.iter().map(|(id, it)| it.size(id)).sum();
    }
}

impl Gone {
    fn size(&self, id: &str) -> usize {
        HELD + size_of::<Self>() + id.len() + self.parent.len() + self.child.size()
    }
}

impl Sessions {
    /// The user has the conversation of this one before them, or of none: it is not let go.
    pub fn keep(&mut self, open: Option<SessionKey>) {
        self.kept = open;
    }

    /// The session that the agent calls `id` and says something of, or asks something in: a child
    /// that was let go is there again then, without what it wrote.
    pub(super) fn known(&mut self, id: &str) -> Option<SessionKey> {
        if self.leaving.contains_key(id) {
            // It is said in the one that was closed, not in the same one opened again.
            return None;
        }
        let key = self.key_of(id).or_else(|| self.bring_back(id))?;
        self.heard_of(key);
        Some(key)
    }

    pub(super) fn bring_back(&mut self, id: &str) -> Option<SessionKey> {
        let gone = self.let_go.take(id)?;
        let parent = self.known(&gone.parent);
        let Some(parent) = parent.filter(|it| self.make_room(*it)) else {
            self.let_go.put(id.into(), gone);
            return None;
        };
        if let Some(root) = self.sessions.get_mut(&gone.root) {
            root.children_let_go -= 1;
        }
        self.place(id, gone.child.again(parent))
    }

    /// Whether there may be one more child in the session `parent`. If there are as many as may be
    /// one is let go: of those that the agent says have nothing to do, or
    /// said nothing of but when it opened the session again, that have no child there,
    /// ask nothing and are not read by the user, the one it was silent of for longest.
    pub(super) fn make_room(&mut self, parent: SessionKey) -> bool {
        let Some(root) = self.with_parents(parent).last() else {
            return false;
        };
        let under = self.descendants(root);
        if under.len() < MAX_CHILDREN {
            return true;
        }
        let child = |key: &SessionKey| self.get(*key)?.child();
        let mut needed: Vec<_> = under
            .iter()
            .filter_map(|it| Some(child(it)?.parent))
            .collect();
        needed.extend(self.kept);
        needed.push(parent);
        needed.sort_unstable();
        let served = self.get(root).map(|it| &it.served);
        let can = |key: &SessionKey| {
            let kind = self.get(*key).map(|it| it.activity().kind);
            let is_history = child(key).is_some_and(|it| it.is_history);
            (kind == Some(ActivityKind::Idle) || is_history)
                && needed.binary_search(key).is_err()
                && !served.is_some_and(|it| it.is_waited_for_by(*key))
        };
        let can = under.iter().filter(|it| can(it));
        let first = can.min_by_key(|it| child(it).map(|it| it.heard_at));
        let first = first.copied().filter(|_| !self.let_go.is_full());
        let is_there = first.is_some_and(|it| self.let_go_of(root, it).is_some());
        if !is_there {
            self.leave_out(root);
        }
        is_there
    }

    fn let_go_of(&mut self, root: SessionKey, key: SessionKey) -> Option<()> {
        let session = self.remove(key)?;
        let (id, child) = session.id.zip(session.child)?;
        let parent = self.get(child.parent)?.name()?.clone();
        self.let_go.put(
            id,
            Gone {
                root,
                parent,
                child,
            },
        );
        self.sessions.get_mut(&root)?.children_let_go += 1;
        self.forget_changes();
        Some(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use serde_json::Value;

    use super::super::Change;
    use super::super::children::tests::{
        ask, child, counted, made, made_as, say, silent, state, text,
    };
    use super::*;

    /// A session with as many children as may be, `c0` and on, without work.
    fn full() -> (Sessions, SessionKey) {
        let (mut sessions, key) = silent();
        made(&mut sessions, key);
        for it in 0..MAX_CHILDREN {
            say(&mut sessions, "a", state(&format!("c{it}"), "idle"));
        }
        (sessions, key)
    }

    fn at(id: &str, folder: &str) -> Value {
        let mut said = state(id, "idle");
        said["cwd"] = folder.into();
        said
    }

    fn is_there(sessions: &Sessions, id: &str) -> bool {
        sessions.ids.contains_key(id)
    }

    #[test]
    fn the_one_that_was_silent_for_longest_goes_with_all_it_held() {
        let (mut sessions, key) = full();
        say(&mut sessions, "c2", text(50_000));
        say(&mut sessions, "a", child("c0"));
        say(&mut sessions, "c1", text(1));
        for id in ["c3", "c4"] {
            say(&mut sessions, id, text(1));
        }
        assert!(counted(&sessions) > 50_000);
        for (new, gone) in [("d", "c5"), ("e", "c6")] {
            say(&mut sessions, "a", state(new, "running"));
            assert!(!is_there(&sessions, gone), "{gone}");
        }
        for it in 0..MAX_CHILDREN - 7 {
            say(&mut sessions, "a", state(&format!("n{it}"), "running"));
        }
        let old = ["c2", "c0", "c1", "c3", "c4"];
        assert_eq!(old.map(|id| is_there(&sessions, id)), [true; 5]);
        say(&mut sessions, "a", state("f", "running"));
        assert!(!is_there(&sessions, "c2"));
        assert!(counted(&sessions) < 10_000);
        assert_eq!(sessions.get(key).unwrap().children_let_go(), 996);
        // It is counted from nothing when it is there again.
        say(&mut sessions, "a", state("d", "idle"));
        say(&mut sessions, "c2", text(1));
        assert!(is_there(&sessions, "c2") && counted(&sessions) < 10_000);
        say(&mut sessions, "a", state("e", "idle"));
        say(&mut sessions, "a", state("g", "running"));
        // Closing the session forgets those that it let go.
        assert!(sessions.let_go.has("c5") && sessions.let_go.size > 0);
        sessions.close(key);
        assert!(sessions.let_go.gone.is_empty() && sessions.let_go.size == 0);
    }

    #[test]
    fn one_comes_back_under_its_parent_that_was_let_go_too() {
        let (mut sessions, key) = silent();
        made(&mut sessions, key);
        say(&mut sessions, "a", at("b", "/worktree"));
        say(&mut sessions, "b", state("c", "idle"));
        let new = |sessions: &mut Sessions, from: usize| {
            for it in from..from + MAX_CHILDREN {
                say(sessions, "a", state(&format!("n{it}"), "idle"));
            }
        };
        new(&mut sessions, 0);
        assert_eq!(["b", "c"].map(|id| is_there(&sessions, id)), [false; 2]);
        // It is of the one that it was first said to be of, also now.
        say(&mut sessions, "n5", state("c", "running"));
        let [b, c] = ["b", "c"].map(|id| sessions.ids[id]);
        let session = sessions.get(c).unwrap();
        assert_eq!(session.child().unwrap().parent(), b);
        assert_eq!(session.folder().to_str(), Some("/worktree"));
        assert_eq!(session.activity().kind, ActivityKind::Idle);
        assert_eq!(sessions.descendants(key).len(), MAX_CHILDREN);
        assert_eq!(sessions.get(key).unwrap().children_let_go(), 2);
        // Nobody comes back when the agent is gone.
        new(&mut sessions, MAX_CHILDREN);
        sessions.disconnected();
        say(&mut sessions, "c", text(1));
        assert!(!is_there(&sessions, "c") && sessions.let_go.has("c"));
    }

    #[test]
    fn one_that_has_no_room_now_comes_back_later_with_its_folder() {
        let (mut sessions, key) = full();
        say(&mut sessions, "a", at("c0", "/worktree"));
        for it in 0..MAX_CHILDREN {
            say(&mut sessions, "a", state(&format!("n{it}"), "running"));
        }
        assert!(!sessions.get(key).unwrap().leaves_out_children());
        say(&mut sessions, "a", state("c0", "running"));
        assert!(!is_there(&sessions, "c0"));
        assert!(sessions.get(key).unwrap().leaves_out_children());
        say(&mut sessions, "a", state("n7", "idle"));
        say(&mut sessions, "a", state("c0", "running"));
        let c0 = sessions.get(sessions.ids["c0"]).unwrap();
        assert_eq!(c0.folder().to_str(), Some("/worktree"));
    }

    #[test]
    fn one_that_asks_is_seen_and_is_the_last_to_go_again() {
        let (mut sessions, key) = full();
        for id in ["n0", "n1"] {
            say(&mut sessions, "a", state(id, "idle"));
        }
        sessions.take_changes();
        ask(&mut sessions, "c0", 1, 1);
        let c0 = sessions.ids["c0"];
        let changes = sessions.take_changes();
        assert!(
            [key, c0]
                .map(Change::Session)
                .iter()
                .all(|it| changes.contains(it))
        );
        let asked = sessions.get(c0).unwrap().permissions()[0].id;
        sessions.answer(c0, asked, None);
        // It comes back to say something that is not kept.
        let nothing = serde_json::json!({"sessionUpdate": "available_commands_update"});
        sessions.take_changes();
        say(&mut sessions, "c1", nothing);
        let c1 = Change::Session(sessions.ids["c1"]);
        assert_eq!(sessions.take_changes(), [Change::Session(key), c1].into());
        say(&mut sessions, "a", state("n2", "idle"));
        assert_eq!(
            ["c0", "c4"].map(|id| is_there(&sessions, id)),
            [true, false]
        );
        // So is one that was there all the time, once it has its answer.
        ask(&mut sessions, "c5", 1, 1);
        let c5 = sessions.ids["c5"];
        let asked = sessions.get(c5).unwrap().permissions()[0].id;
        sessions.answer(c5, asked, None);
        say(&mut sessions, "a", state("n3", "idle"));
        assert_eq!(
            ["c5", "c6"].map(|id| is_there(&sessions, id)),
            [true, false]
        );
    }

    #[test]
    fn the_parent_of_a_new_one_stays_also_if_no_other_can_go() {
        let (mut sessions, key) = full();
        for it in 1..MAX_CHILDREN {
            say(&mut sessions, "a", state(&format!("c{it}"), "running"));
        }
        say(&mut sessions, "c0", state("new", "running"));
        assert!(is_there(&sessions, "c0") && !is_there(&sessions, "new"));
        assert!(sessions.get(key).unwrap().leaves_out_children());
    }

    #[test]
    fn a_new_session_does_not_get_the_name_of_one_that_was_let_go() {
        let (mut sessions, _) = full();
        say(&mut sessions, "a", state("n0", "idle"));
        assert!(!is_there(&sessions, "c0"));
        let other = sessions.create(&std::env::temp_dir());
        made_as(&mut sessions, other, "c0");
        assert!(sessions.get(other).unwrap().failure().is_some());
        ask(&mut sessions, "c0", 1, 1);
        let c0 = sessions.get(sessions.ids["c0"]).unwrap();
        assert!(c0.child().is_some() && c0.waiting() == 1);
    }

    #[test]
    fn what_is_kept_of_them_has_a_limit_and_no_folder_is_forgotten() {
        let (mut sessions, key) = full();
        sessions.let_go.most = 20_000;
        say(&mut sessions, "a", at("c0", "/worktree"));
        for it in 0..300 {
            say(&mut sessions, "a", state(&format!("n{it}"), "idle"));
        }
        let kept = sessions.let_go.gone.len();
        assert!((10..100).contains(&kept) && sessions.let_go.size <= 20_000);
        // The last of them, and not the first.
        assert!(sessions.let_go.has("c300") && !sessions.let_go.has("c1"));
        assert_eq!(sessions.get(key).unwrap().children_let_go(), 300);
        // Their texts count.
        let mut long = state("n0", "idle");
        long["description"] = "x".repeat(8000).into();
        say(&mut sessions, "a", long);
        for it in 0..MAX_CHILDREN {
            say(&mut sessions, "a", state(&format!("m{it}"), "idle"));
        }
        assert!(sessions.let_go.has("n0") && !sessions.let_go.has("c300"));
        assert!(sessions.let_go.gone.len() < kept * 3 / 4);
        // All of them with a folder: once those fill the room, nobody else is let go.
        for it in 0..MAX_CHILDREN + 300 {
            say(&mut sessions, "a", at(&format!("w{it}"), "/worktree"));
        }
        let session = sessions.get(key).unwrap();
        assert!(session.leaves_out_children() && sessions.let_go.has("w0"));
        assert!(sessions.let_go.size < 21_000);
        let sizes = sessions.let_go.gone.iter().map(|(id, it)| it.size(id));
        assert_eq!(sessions.let_go.size, sizes.sum::<usize>());
    }
}
