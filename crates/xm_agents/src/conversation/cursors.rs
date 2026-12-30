//! The places in a conversation that the agent names as those where a session can be forked: its
//! session cursors, which are a draft of the protocol (TASK-291).
//!
//! In version 1 the agent does not say what the user sent, so it cannot name the place before that
//! message by it. While a session goes on it names it as the place after what came before the
//! message, and only one that is loaded has it before the message itself.

use std::collections::HashMap;
use std::ops::Range;

use serde_json::Value;

use super::{Conversation, Entry, EntryKind, MessageId, MessageKind};
use crate::child::cut;
use crate::content::{Content, take, take_text};

/// How many are kept, and how long the agent's name for one may be, in bytes.
const MOST: usize = 10_000;
const LONGEST_ID: usize = 1000;
/// How much of what the user said is compared, in bytes.
const COMPARED: usize = 1000;

/// By the agent's names for them, and how often where a fork can begin became another.
#[derive(Default)]
pub(super) struct Cursors(HashMap<String, Cursor>, usize);

struct Cursor {
    entry: usize,
    is_after: bool,
    /// Whether a fork can begin there now.
    forks: bool,
}

/// What the user said before one of their messages, and from it on, to tell a copy up to there from
/// another one. Only what the agent is sure to have kept.
#[derive(Clone)]
pub(crate) struct Said {
    before: Vec<String>,
    after: Vec<String>,
}

fn is_like(one: &str, other: &str) -> bool {
    one.starts_with(other) || other.starts_with(one)
}

impl Said {
    /// Whether it is of a copy of the whole.
    pub fn is_whole(&self) -> bool {
        self.after.is_empty()
    }
}

/// What is another in a conversation than when it was known before, as far as that can be told by what
/// the user said ([`Conversation::since`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Since {
    /// How many of the messages of the user are not in it any more.
    pub missing: usize,
    /// Whether there may be messages of the user that were not, or that say more than they did.
    pub has_more: bool,
    /// The first of those that are after all that is known, if one of them was answered.
    pub new: Option<usize>,
}

/// More than this is not compared: how many messages of the one, times those of the other.
const MOST_COMPARED: usize = 4_000_000;

/// Which of `before` are in `now`, in the same order, and where: as many as there can be.
fn found(before: &[&str], now: &[&str]) -> Option<Vec<Option<usize>>> {
    let pairs = before.iter().zip(now);
    let same = pairs.take_while(|(one, other)| is_like(one, other)).count();
    let mut found: Vec<_> = (0..same).map(Some).collect();
    let (before, now) = (&before[same..], &now[same..]);
    if before.len() * now.len() > MOST_COMPARED {
        return None;
    }
    // How many are there of those from the one, and from the other.
    let width = now.len() + 1;
    let mut count = vec![0_u32; (before.len() + 1) * width];
    for (one, said) in before.iter().enumerate().rev() {
        for (other, its) in now.iter().enumerate().rev() {
            let with = u32::from(is_like(said, its)) * (count[(one + 1) * width + other + 1] + 1);
            let without = count[(one + 1) * width + other].max(count[one * width + other + 1]);
            count[one * width + other] = with.max(without);
        }
    }
    let mut other = 0;
    for (one, said) in before.iter().enumerate() {
        // Without it as many of the others are there: it is said to be the one that is not. If not,
        // the first that is like it leaves the most for those after it.
        let at = match count[(one + 1) * width + other] == count[one * width + other] {
            true => None,
            false => (other..now.len()).find(|at| is_like(said, now[*at])),
        };
        found.push(at.map(|it| same + it));
        other = at.map_or(other, |it| it + 1);
    }
    Some(found)
}

impl Conversation {
    /// What is another here than `before`, when the agent said the same session. `None` if there is
    /// too much to tell it. What the agent said is not compared, as it can say it in other pieces.
    ///
    /// An agent may leave out what it did not answer, and commands: that is not said to be missing.
    /// It may also write something as if the user had, as Claude Code does where a turn was stopped:
    /// that is not answered. A message that starts as another is taken for it, as links and pictures can
    /// be said in another way.
    pub fn since(&self, before: &Self) -> Option<Since> {
        let said = |of: &Self| -> Vec<_> {
            let all = (0..of.entries.len()).filter_map(|at| Some((at, of.said(at)?)));
            all.filter(|(_, (text, _))| !text.is_empty()).collect()
        };
        fn texts(all: &[(usize, (String, bool))]) -> Vec<&str> {
            all.iter().map(|(_, (text, _))| &**text).collect()
        }
        if self.full || before.full {
            return None;
        }
        let (was, now) = (said(before), said(self));
        let found = found(&texts(&was), &texts(&now))?;
        let missing = was.iter().zip(&found);
        let missing = missing.filter(|((_, (_, is_kept)), it)| *is_kept && it.is_none());
        let last = found.iter().rposition(Option::is_some);
        let (after, new) = last.map_or((0, 0), |it| (it + 1, found[it].unwrap_or(0) + 1));
        // The agent may say commands in other words than the user, if it was not taken back to before
        // them.
        let commands = match was[after..].iter().any(|(_, (_, is_kept))| *is_kept) {
            true => 0,
            false => was[after..]
                .iter()
                .filter(|it| it.1.0.starts_with('/'))
                .count(),
        };
        let new = &now[(new + commands).min(now.len())..];
        let is_answered = |entry: usize| {
            let mut next = self.entries[entry + 1..].iter();
            let its =
                next.find(|it| matches!(it.kind, EntryKind::Message(_) | EntryKind::ToolCall(_)));
            its.is_some_and(|it| !is_of_user(&it.kind))
        };
        let is_new = new.iter().any(|it| is_answered(it.0));
        // It is taken for the same, and may be another that only begins so.
        let mut taken = was.iter().zip(&found);
        let is_longer = taken.any(|(it, at)| at.is_some_and(|at| now[at].1.0 != it.1.0));
        Some(Since {
            missing: missing.count(),
            has_more: is_longer || now.len() > found.iter().flatten().count(),
            new: new.first().filter(|_| is_new).map(|it| it.0),
        })
    }

    /// What the agent says of a cursor. One whose place is not known here is left out, as the
    /// protocol wants no guess.
    pub(super) fn cursor(&mut self, mut said: Value) {
        let Some(id) = take_text(&mut said, "cursorId").filter(|it| it.len() <= LONGEST_ID) else {
            return;
        };
        let can = take(&mut said, "capabilities");
        // What is not said is as it was, and what is said takes the place of all that was.
        let forks = can.map(|it| it["fork"].is_object());
        if let Some(known) = self.cursors.0.get_mut(&id) {
            let forks = forks.unwrap_or(known.forks);
            self.cursors.1 += usize::from(known.forks != forks);
            known.forks = forks;
        } else if self.cursors.0.len() < MOST
            && let Some((entry, is_after)) = self.anchored(&said["anchor"])
        {
            let forks = forks.unwrap_or_default();
            let cursor = Cursor {
                entry,
                is_after,
                forks,
            };
            self.cursors.1 += usize::from(forks);
            self.cursors.0.insert(id, cursor);
        }
    }

    fn anchored(&self, anchor: &Value) -> Option<(usize, bool)> {
        let is_after = match anchor["position"].as_str()? {
            "after" => true,
            "before" => false,
            _ => return None,
        };
        let id = |name: &str| anchor[name].as_str();
        let message = |kind| self.messages.get(&(kind, id("messageId")?.to_owned()));
        let entry = match anchor["type"].as_str()? {
            "user_message" => message(MessageKind::User),
            "agent_message" => message(MessageKind::Agent),
            "agent_thought" => message(MessageKind::Thought),
            "session_message" => self.session_messages.get(id("messageId")?),
            "tool_call" => self.tool_calls.get(id("toolCallId")?),
            "compaction" => self.compactions.get(id("compactionId")?),
            _ => None,
        };
        Some((*entry?, is_after))
    }

    /// The agent's name for the place before this message of the user, if it gave one where a fork
    /// can begin, with what tells a copy up to there ([`Self::is_copy`]). `None` too if that would
    /// not tell it.
    pub(crate) fn cursor_before(&self, entry: usize) -> Option<(&str, Said)> {
        self.said(entry).filter(|(_, is_kept)| *is_kept)?;
        let mut all = self.cursors.0.iter().filter(|(_, it)| it.forks);
        let (id, _) = all.find(|(_, it)| match it.is_after {
            false => it.entry == entry,
            // One before the next message has the same place if nothing is between the two.
            true => self.is_next(it.entry, entry) && self.is_answered(entry),
        })?;
        let texts = |entries: Range<usize>, kept: bool| -> Vec<_> {
            let said = entries.filter_map(|at| self.said(at));
            said.filter_map(|(text, it)| (it == kept).then_some(text))
                .collect()
        };
        let before = texts(0..entry, true);
        let after = texts(entry..self.entries.len(), true);
        // In a right copy one that the agent may have kept would be taken for one from here on.
        let is_doubtful = |it: &String| after.iter().any(|of| is_like(of, it));
        // One that is there has to be found, or an agent that says nothing of the user would do.
        let is_sure = !before.is_empty() && !texts(0..entry, false).iter().any(is_doubtful);
        is_sure.then_some((id, Said { before, after }))
    }

    /// Another one each time a fork can begin at another place, which changes no entry.
    pub fn places_revision(&self) -> usize {
        self.cursors.1
    }

    /// Whether the agent named a place after this entry where a fork can begin.
    pub(crate) fn has_cursor_after(&self, entry: usize) -> bool {
        let mut all = self.cursors.0.values().filter(|it| it.forks);
        all.any(|it| it.entry > entry || (it.is_after && it.entry == entry))
    }

    /// The agent's name for the place after all that was said, if it gave one where a fork can begin,
    /// with what tells a copy of the whole. `None` if nothing would tell it.
    ///
    /// What the agent said is not compared, as it can be in other pieces when a session is opened.
    pub(crate) fn cursor_at_end(&self) -> Option<(Option<&str>, Said)> {
        let end = self.entries.len();
        let mut all = self.cursors.0.iter().filter(|(_, it)| it.forks);
        let id = all.find(|(_, it)| it.is_after && self.is_next(it.entry, end));
        let said = (0..end).filter_map(|at| self.said(at));
        let before: Vec<_> = said.filter_map(|(text, it)| it.then_some(text)).collect();
        let is_sure = !before.is_empty() && !self.full;
        let after = Vec::new();
        is_sure.then_some((id.map(|it| &**it.0), Said { before, after }))
    }

    /// Whether all that the user said `before` is here, in that order, and nothing of what they said
    /// `after`. In a copy of the whole that is always left over, also if the same was said before.
    ///
    /// There can be more: messages that the agent may not have kept, and what it writes itself as
    /// if the user had, as Claude Code does where a turn was stopped. What cannot be told is a copy
    /// of the whole of which the agent leaves out the start, if the same was said again.
    pub(crate) fn is_copy(&self, of: &Said) -> bool {
        let mut before = of.before.iter().peekable();
        let mut said = (0..self.entries.len()).filter_map(|at| self.said(at));
        let has_more = said.any(|(text, _)| {
            before.next_if(|it| is_like(it, &text)).is_none()
                && of.after.iter().any(|it| is_like(it, &text))
        });
        !has_more && before.next().is_none() && !self.full
    }

    /// What the user said in this entry, if it is that. Links and pictures the agent may say in
    /// another way: it is the text before them. And whether the agent is sure to have kept it: it says
    /// so itself, or it answered it. Commands it may keep in another way, or not.
    fn said(&self, entry: usize) -> Option<(String, bool)> {
        let EntryKind::Message(message) = &self.entries.get(entry)?.kind else {
            return None;
        };
        let texts = message.content.iter().map_while(|it| match it {
            Content::Text(text) => Some(text.as_str()),
            _ => None,
        });
        let text = cut(texts.collect::<String>().trim().to_owned(), COMPARED);
        let is_kept = !message.sent || !text.starts_with('/') && self.is_answered(entry);
        (message.kind == MessageKind::User).then_some((text, is_kept))
    }

    /// Whether the agent said or did something after this message that it can name a place by, and
    /// before the next one of the user.
    fn is_answered(&self, entry: usize) -> bool {
        let after = self.entries[entry + 1..].iter();
        let mut of_agent = after.take_while(|it| !is_of_user(&it.kind));
        of_agent.any(|it| match &it.kind {
            EntryKind::Message(message) => matches!(message.id, MessageId::Given(_)),
            EntryKind::ToolCall(_) | EntryKind::Compaction(_) => true,
            _ => false,
        })
    }

    /// Whether the place after `entry` is the one before `other`: what is between them is not of the
    /// history.
    fn is_next(&self, entry: usize, other: usize) -> bool {
        let between = self.entries.get(entry + 1..other);
        between.is_some_and(|it| {
            let mut kinds = it.iter().map(Entry::kind);
            kinds.all(|it| matches!(it, EntryKind::Plan(_) | EntryKind::Notice(_)))
        })
    }
}

fn is_of_user(kind: &EntryKind) -> bool {
    matches!(kind, EntryKind::Message(it) if it.kind == MessageKind::User)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn text(text: &str) -> Vec<Content> {
        vec![Content::Text(text.into())]
    }

    fn piece(of: &str, id: &str, text: &str) -> Value {
        json!({"sessionUpdate": format!("{of}_chunk"), "messageId": id,
            "content": {"type": "text", "text": text}})
    }

    fn cursor(id: &str, position: &str, of: &str, name: &str) -> Value {
        json!({"sessionUpdate": "cursor_update", "cursorId": id, "capabilities": {"fork": {}},
            "anchor": {"type": of, "messageId": name, "position": position}})
    }

    /// One in which the user sent these, with whether each was answered. The agent gives the places
    /// that it can.
    fn sent(all: &[(&str, bool)]) -> Conversation {
        let mut it = Conversation::default();
        for (at, (said, is_answered)) in all.iter().enumerate() {
            it.start_turn();
            it.send(text(said));
            if *is_answered {
                let id = format!("m{at}");
                it.apply(piece("agent_message", &id, "yes"));
                it.apply(cursor(&id, "after", "agent_message", &id));
            }
        }
        it
    }

    /// What the agent says of one when it is opened.
    fn loaded(said: &[&str]) -> Conversation {
        let mut it = Conversation::default();
        for (at, said) in said.iter().enumerate() {
            it.apply(piece("user_message", &format!("u{at}"), said));
            it.apply(piece("agent_message", &format!("m{at}"), "yes"));
        }
        it
    }

    /// Where the messages of the user are.
    fn places(of: &Conversation) -> Vec<usize> {
        let entries = 0..of.entries().len();
        entries
            .filter(|at| is_of_user(&of.entries()[*at].kind))
            .collect()
    }

    /// A copy of the whole is right, whatever else is in it, and not one without the last that the
    /// agent is sure to have kept, unless the same was said before and may not have been.
    fn right_if_whole(of: &Conversation, all: &[(&str, bool)]) {
        let is_kept = |it: &&(&str, bool)| it.1 && !it.0.starts_with('/');
        let Some(last) = all.iter().rposition(|it| is_kept(&it)) else {
            return assert!(of.cursor_at_end().is_none());
        };
        let (cursor, before) = of.cursor_at_end().unwrap();
        assert!(before.is_whole());
        let at_end = format!("m{}", all.len() - 1);
        assert_eq!(cursor, all.last().unwrap().1.then_some(&*at_end));
        let mut said: Vec<_> = all.iter().map(|it| it.0).collect();
        assert!(loaded(&said).is_copy(&before), "{all:?}");
        said.insert(last, "[Stopped]");
        assert!(loaded(&said).is_copy(&before), "{all:?}");
        let kept: Vec<_> = all[..last].iter().filter(is_kept).map(|it| it.0).collect();
        assert!(!loaded(&kept).is_copy(&before), "{all:?}");
    }

    /// Every conversation of up to four messages, and of each every agent that keeps what it answered
    /// and any of the rest, and may say something of its own after any of them.
    #[test]
    fn a_copy_of_the_whole_is_never_taken_for_one_up_to_a_message() {
        let kinds: Vec<_> = ["go", "go on", "stop", "/go"]
            .into_iter()
            .flat_map(|it| [(it, true), (it, false)])
            .collect();
        let (mut offered, mut right) = (0, 0);
        for count in 2..=4_u32 {
            for number in 0..kinds.len().pow(count) {
                let digit = |at| number / kinds.len().pow(at) % kinds.len();
                let all: Vec<_> = (0..count).map(|at| kinds[digit(at)]).collect();
                let of = sent(&all);
                right_if_whole(&of, &all);
                for (at, entry) in places(&of).into_iter().enumerate() {
                    let Some((_, before)) = of.cursor_before(entry) else {
                        continue;
                    };
                    offered += 1;
                    for kept in 0..1_u32 << count {
                        let is_kept = |at: usize| {
                            let (said, is_answered) = all[at];
                            kept & (1 << at) != 0 || is_answered && !said.starts_with('/')
                        };
                        let kept = |to: usize, stopped: usize| {
                            let mut said = Vec::new();
                            for (at, (text, _)) in all.iter().enumerate().take(to) {
                                said.extend(is_kept(at).then_some(*text));
                                said.extend((at == stopped).then_some("[Stopped]"));
                            }
                            loaded(&said)
                        };
                        for stopped in 0..=all.len() {
                            let whole = kept(all.len(), stopped);
                            assert!(!whole.is_copy(&before), "{all:?} before {at}");
                            let part = kept(at, stopped);
                            assert!(part.is_copy(&before), "{all:?} before {at}");
                            right += 1;
                        }
                    }
                }
            }
        }
        assert!(offered > 1000 && right > 10_000, "{offered} {right}");
    }

    #[test]
    fn it_is_told_what_is_new_and_what_is_missing() {
        let of = sent(&[
            ("a", true),
            ("b", true),
            ("c", true),
            ("/d", true),
            ("e", false),
        ]);
        let since = |said: &[&str]| {
            let since = loaded(said).since(&of).unwrap();
            // Each message has two entries.
            (since.missing, since.has_more, since.new.map(|it| it / 2))
        };
        assert_eq!(since(&["a", "b", "c", "/d", "e"]), (0, false, None));
        // One that only begins as another is no news, but nobody says that nothing is.
        assert_eq!(since(&["a", "b", "c and d", "/d", "e"]), (0, true, None));
        // What the agent may leave out is not missing, nor is what it says in its own words new.
        assert_eq!(since(&["a", "b", "c"]), (0, false, None));
        assert_eq!(since(&["a", "b", "c", "<d>"]), (0, true, None));
        assert_eq!(since(&["a", "b", "c", "<d>", "f"]), (0, true, Some(4)));
        assert_eq!(since(&["a", "b", "c", "/d", "e", "f"]), (0, true, Some(5)));
        assert_eq!(
            since(&["a", "b", "c", "/d", "e", "c", "f"]),
            (0, true, Some(5))
        );
        // Taken back there, with something else in its place or not.
        assert_eq!(since(&["a"]), (2, false, None));
        assert_eq!(since(&["a", "x", "y", "z"]), (2, true, Some(1)));
        assert_eq!(since(&["a", "x", "b", "c", "/d", "e"]), (0, true, None));
        assert_eq!(since(&["c"]), (2, false, None));
        assert_eq!(since(&[]), (3, false, None));
        // What nobody answered is as good as a word of the agent.
        let mut stopped = loaded(&["a", "b", "c", "/d", "e"]);
        stopped.apply(piece("user_message", "u9", "[Stopped]"));
        let since = stopped.since(&of).unwrap();
        assert_eq!((since.has_more, since.new), (true, None));
        stopped.apply(piece("user_message", "u10", "f"));
        stopped.apply(piece("agent_message", "m10", "yes"));
        assert_eq!(stopped.since(&of).unwrap().new, Some(10));
        // Nor is one without words, as a picture, looked for.
        let none = sent(&[("", true)]);
        assert_eq!(loaded(&[]).since(&none).unwrap(), Since::default());
    }

    /// Of every two that are as short as this.
    #[test]
    fn as_many_as_there_can_be_are_found() {
        let all: Vec<Vec<&str>> = (0..=4)
            .flat_map(|count| {
                (0..3_usize.pow(count)).map(move |number| {
                    let one = |at| ["a", "b", "c"][number / 3_usize.pow(at) % 3];
                    (0..count).map(one).collect()
                })
            })
            .collect();
        let is_in = |part: &[&str], of: &[&str]| {
            let mut of = of.iter();
            part.iter().all(|it| of.any(|its| its == it))
        };
        for before in &all {
            let parts: Vec<Vec<_>> = (0..1_u32 << before.len())
                .map(|bits| {
                    let its = (0..before.len()).filter(|at| bits & (1 << at) != 0);
                    its.map(|at| before[at]).collect()
                })
                .collect();
            for now in &all {
                let found = found(before, now).unwrap();
                let places: Vec<_> = found.iter().flatten().collect();
                assert!(places.is_sorted_by(|one, other| one < other));
                let mut both = before.iter().zip(&found);
                assert!(both.all(|(it, at)| at.is_none_or(|at| now[at] == *it)));
                let most = parts.iter().filter(|it| is_in(it, now)).map(Vec::len).max();
                assert_eq!(places.len(), most.unwrap(), "{before:?} {now:?}");
            }
        }
    }

    #[test]
    fn a_copy_that_has_less_or_is_cut_is_not_right() {
        let of = sent(&[("a", true), ("b", true), ("c", true)]);
        let (cursor, before) = of.cursor_before(4).unwrap();
        assert_eq!(cursor, "m1");
        let is_right = |said: &[&str]| loaded(said).is_copy(&before);
        // Links and pictures are said in another way by some.
        assert!(is_right(&["a", "b"]) && is_right(&["a [@x](y)", " b\n"]));
        // The agent may add to them, but nothing that was said later.
        assert!(is_right(&["a", "[Stopped]", "b", "[Stopped]"]));
        for wrong in [
            &[][..],
            &["a"],
            &["b"],
            &["b", "a"],
            &["a", "x"],
            &["a", "b", "c"],
            &["c", "a", "b"],
        ] {
            assert!(!is_right(wrong), "{wrong:?}");
        }
        let mut full = loaded(&["a", "b"]);
        full.full = true;
        assert!(!full.is_copy(&before));
    }

    #[test]
    fn a_command_can_be_given_again_and_there_is_a_place_after_it() {
        let said = [("a", true), ("/compact", false), ("b", true)];
        let of = sent(&[&said[..], &[("/compact", false), ("c", true), ("d", true)]].concat());
        let last = *places(&of).last().unwrap();
        let (_, before) = of.cursor_before(last).unwrap();
        let is_right = |said: &[&str]| loaded(said).is_copy(&before);
        assert!(is_right(&["a", "b", "c"]) && is_right(&["a", "b", "/compact", "c"]));
        assert!(!is_right(&["a", "b", "c", "d"]));
        // It cannot be told whether the first of these was kept.
        let of = sent(&[("a", true), ("d", false), ("b", true), ("d", true)]);
        assert!(of.cursor_before(*places(&of).last().unwrap()).is_none());
    }

    #[test]
    fn a_place_is_before_a_message_only_if_nothing_is_between() {
        let start = || {
            let mut it = sent(&[("a", true)]);
            it.cursors = Cursors::default();
            it
        };
        let after = |it: &mut Conversation, what: Value| {
            let mut place = cursor("c", "after", "agent_message", "m0");
            place["anchor"] = what;
            place["anchor"]["position"] = "after".into();
            it.apply(place);
        };
        let m0 = json!({"type": "agent_message", "messageId": "m0"});
        let tool = |id: &str| json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": "t"});
        let next = |it: &mut Conversation| {
            let entry = it.send(text("b"));
            // Not before it is answered: until then the place can be that before the one after it.
            assert!(it.cursor_before(entry).is_none());
            it.apply(piece("agent_message", "last", "yes"));
            it.cursor_before(entry).is_some()
        };

        let mut it = start();
        after(&mut it, m0.clone());
        it.apply(json!({"sessionUpdate": "plan", "entries": [{"content": "p"}]}));
        assert!(next(&mut it));
        // It can be told late.
        let mut it = start();
        assert!(!next(&mut it));
        after(&mut it, m0.clone());
        assert!(it.cursor_before(2).is_some());
        // The first message has nothing before it, and what the agent said is no message of the user.
        assert!(
            [0, 1, 3, 4]
                .iter()
                .all(|at| it.cursor_before(*at).is_none())
        );

        let mut it = start();
        after(&mut it, m0.clone());
        it.apply(tool("t"));
        assert!(!next(&mut it));
        let mut it = start();
        it.apply(tool("t"));
        after(&mut it, json!({"type": "tool_call", "toolCallId": "t"}));
        assert!(next(&mut it));
        // One that was stopped at once is between.
        let mut it = start();
        after(&mut it, m0);
        it.send(text("stopped"));
        assert!(!next(&mut it));
        // The agent says itself that this one was, and not that it answered it: the place can be that
        // before the next.
        let mut it = start();
        after(&mut it, json!({"type": "agent_message", "messageId": "m0"}));
        it.apply(piece("user_message", "u", "stopped"));
        assert!(it.cursor_before(2).is_none());
        // Before the message itself, as in one that is loaded, it can be the last.
        let mut it = loaded(&["a", "b"]);
        it.apply(piece("user_message", "u2", "stopped"));
        it.apply(cursor("c", "before", "user_message", "u2"));
        assert!(it.cursor_before(4).is_some());
    }

    #[test]
    fn a_place_is_after_a_message_wherever_it_is_said_to_be() {
        let mut it = loaded(&["a", "b"]);
        let mut told = it.places_revision();
        let mut tell = |it: &mut Conversation, said: Value| {
            it.apply(said);
            assert!(it.places_revision() > told);
            told = it.places_revision();
            [0, 2].map(|at| it.has_cursor_after(at))
        };
        let at_first = |position| cursor(position, position, "user_message", "u0");
        assert_eq!(tell(&mut it, at_first("before")), [false, false]);
        assert_eq!(tell(&mut it, at_first("after")), [true, false]);
        let mut gone = at_first("after");
        gone["capabilities"] = json!({});
        assert_eq!(tell(&mut it, gone), [false, false]);
        let second = cursor("c", "before", "user_message", "u1");
        assert_eq!(tell(&mut it, second.clone()), [true, false]);
        // Nothing is another if it says the same again, or of a place that is not here.
        it.apply(second);
        it.apply(cursor("d", "before", "user_message", "none"));
        assert_eq!(it.places_revision(), told);
    }

    #[test]
    fn only_a_place_that_the_agent_gave_and_did_not_take_back_counts() {
        let with = |said: &[Value]| {
            let mut it = loaded(&["a", "b"]);
            for said in said {
                assert_eq!(it.apply(said.clone()), None);
            }
            it.cursor_before(2).map(|(id, _)| id.to_owned())
        };
        let good = cursor("c", "before", "user_message", "u1");
        let but = |name: &str, value: Value| {
            let mut it = good.clone();
            it[name] = value;
            it
        };
        let anchor = |name: &str, value: &str| {
            let mut it = good.clone();
            it["anchor"][name] = value.into();
            it
        };
        assert_eq!(with(std::slice::from_ref(&good)).as_deref(), Some("c"));
        for wrong in [
            but("capabilities", Value::Null),
            but("capabilities", json!({"rewind": {}})),
            but("capabilities", json!({"fork": null})),
            but("anchor", Value::Null),
            but("cursorId", "c".repeat(LONGEST_ID + 1).into()),
            anchor("messageId", "u9"),
            anchor("type", "agent_message"),
            anchor("type", "hologram"),
            anchor("position", "inside"),
            anchor("position", "after"),
        ] {
            assert_eq!(with(std::slice::from_ref(&wrong)), None, "{wrong}");
        }
        let said = |value: Value| json!({"sessionUpdate": "cursor_update", "cursorId": "c", "capabilities": value});
        let mut silent = said(Value::Null);
        silent.as_object_mut().unwrap().remove("capabilities");
        assert!(with(&[good.clone(), silent]).is_some());
        assert!(with(&[good.clone(), said(Value::Null)]).is_none());
        let back = [good.clone(), said(Value::Null), said(json!({"fork": {}}))];
        assert!(with(&back).is_some());
        // Its place is that which was said first.
        assert!(with(&[anchor("messageId", "u0"), good]).is_none());
    }
}
