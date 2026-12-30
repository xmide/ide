//! What came out of a tool an agent used, as the conversation shows it: the files it changes, each
//! as the lines that differ, and what it printed, also while it does. It is made in the background,
//! and drawn by `agent_tool_parts.rs`; and where a change is in its file as that is now.
//!
//! The agent gives the text of a change before and after, which may be all of the file or a part
//! of it: nothing says which. So no line has a number here, and where a click leads is looked for
//! in the file. What it says is not changed, but for the characters that are not seen, which have
//! a sign, and the escape sequences of an output, which are taken out as a terminal does.

use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::SharedString;
use xm_agents::{Content, Printed, ToolContent};
use xm_diff::{WhiteSpace, compare};

use crate::agent_messages::{LINK_LENGTH, words};
use crate::agent_request::seen_lines;
use crate::compared_text::{ComparedText, LineKind, Lines, Side};

/// How many lines of a part are shown until it is opened, and how many then.
pub(crate) const FEW: usize = 12;
pub(crate) const MOST: usize = 20_000;
/// How many parts of a tool call are shown.
const MOST_PARTS: usize = 60;
/// How much of a line is shown, in letters, and how much of that is before the first word that
/// differs, if that would not be in view.
const LINE_LENGTH: usize = 400;
const BEFORE_WORD: usize = 80;

/// Which part one is, also when the agent puts others before it: whether it is a file, and its
/// number among those.
pub(crate) type Key = (bool, usize);

/// What is to be made of what came out of a tool.
pub(crate) struct Work {
    pub content: Arc<[ToolContent]>,
    /// What its commands printed so far.
    pub printed: Vec<Printed>,
    /// The parts that the user opened.
    pub open: HashSet<Key>,
    /// Whether it runs a command: what that printed last is shown then, and not first.
    pub is_command: bool,
}

/// A file that is changed, something that was printed, or what is said in its place.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Part {
    /// Which content of the tool it is.
    pub content: usize,
    pub key: Key,
    pub file: Option<ChangedFile>,
    /// In the words of xmide.
    pub note: Option<String>,
    pub lines: Vec<Line>,
    /// The number of the first of them from where the output began, if this is all that is kept of
    /// one: those at the start go while a command prints.
    pub from: Option<usize>,
    /// How many lines there are, shown or not.
    pub all: usize,
    pub is_open: bool,
    /// Whether the lines are the last ones.
    pub is_end: bool,
    /// How many lines that are the same are left out after them.
    pub left_out: usize,
    /// That something before them is not kept, in the words of xmide.
    pub not_kept: Option<String>,
    /// How the command ended, and whether that is not as it should.
    pub ended: Option<(String, bool)>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct ChangedFile {
    pub path: PathBuf,
    pub added: usize,
    pub removed: usize,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Line {
    pub kind: LineKind,
    pub text: SharedString,
    /// The words that differ.
    pub words: Vec<Range<usize>>,
    /// Its line in the text before and after, or the next one there.
    pub place: [usize; 2],
    /// How many lines that are the same are left out before it.
    pub left_out: usize,
    /// How much of it is not shown, in bytes.
    pub rest: usize,
}

impl Work {
    pub fn parts(&self) -> Vec<Part> {
        let mut counts = [0; 2];
        let all = self.content.iter().enumerate();
        let parts = all.filter_map(|(content, it)| {
            let is_file = matches!(it, ToolContent::Diff { .. });
            let count = &mut counts[usize::from(is_file)];
            *count += 1;
            self.part(content, (is_file, *count), it)
        });
        let mut parts: Vec<_> = parts.take(MOST_PARTS).collect();
        let shown = parts.last().map_or(0, |it| it.content + 1);
        if parts.len() == MOST_PARTS && shown < self.content.len() {
            let more = self.content.len() - shown;
            parts.push(Part {
                content: shown,
                note: Some(format!("There are {more} more, which are not shown")),
                ..Part::default()
            });
        }
        // What the content does not name is all there is, or it has all of that in its own way, as
        // Codex when a piece was lost: then only how the command ended is not said. A shorter text
        // is of something else, as of Claude that the command was stopped.
        let is_named = |id: &str| {
            let mut all = self.content.iter();
            all.any(|it| matches!(it, ToolContent::Terminal(it) if it == id))
        };
        let texts = self.content.iter().filter_map(|it| match it {
            ToolContent::Content(Content::Text(text)) => Some(text.len()),
            _ => None,
        });
        let longest = texts.max();
        let others = self.printed.iter().filter(|it| !is_named(&it.terminal));
        parts.extend(others.enumerate().filter_map(|(index, it)| {
            let part = self.empty(self.content.len() + index, (false, counts[0] + 1 + index));
            match longest.is_none_or(|longest| longest < it.text.len()) {
                true => Self::printed(it, part),
                false => ended(it).map(|ended| Part {
                    ended: Some(ended),
                    ..part
                }),
            }
        }));
        parts
    }

    fn empty(&self, content: usize, key: Key) -> Part {
        Part {
            content,
            key,
            is_open: self.open.contains(&key),
            ..Part::default()
        }
    }

    /// The lines of what was printed, the first ones or the last. `None` if there are none.
    fn output(text: &str, is_end: bool, part: Part) -> Option<Part> {
        let text = text.trim_end();
        if text.is_empty() {
            return None;
        }
        let all = text.split('\n').count();
        let is_end = is_end && !part.is_open && all > FEW;
        let skipped = if is_end { all - FEW } else { 0 };
        let most = if part.is_open { MOST } else { FEW };
        let lines = text.split('\n').skip(skipped).take(most);
        let lines = lines.map(|line| Line::new(LineKind::Same, &erased(overwritten(line)), &[]));
        Some(Part {
            lines: lines.collect(),
            all,
            is_end,
            ..part
        })
    }

    /// What a command printed, and how it ended. `None` if there is nothing of either.
    fn printed(it: &Printed, part: Part) -> Option<Part> {
        let (content, key, ended) = (part.content, part.key, ended(it));
        let text = without_escapes(&it.text);
        // Of very many lines the last ones too.
        let text = text.trim_end();
        let over = text
            .rmatch_indices('\n')
            .nth(MOST - 1)
            .map(|(at, _)| at + 1);
        let (before, text) = text.split_at(over.unwrap_or(0));
        let over = over.map(|_| before.matches('\n').count());
        let left_out = over.map_or(it.left_out, |over| Some(over + it.left_out.unwrap_or(0)));
        let part = Part {
            from: part.is_open.then_some(left_out.unwrap_or(0)),
            not_kept: left_out.map(|lines| match lines {
                0 => "The start of the line is not kept".into(),
                1 => "The first line is not kept".into(),
                _ => format!("The first {lines} lines are not kept"),
            }),
            ..part
        };
        let printed = Self::output(text, true, part);
        let only_ended = || Part {
            content,
            key,
            ..Part::default()
        };
        let part = printed.or_else(|| ended.is_some().then(only_ended))?;
        Some(Part { ended, ..part })
    }

    /// `None` for an output with nothing in it.
    fn part(&self, content: usize, key: Key, it: &ToolContent) -> Option<Part> {
        let part = self.empty(content, key);
        let most = if part.is_open { MOST } else { FEW };
        Some(match it {
            ToolContent::Content(Content::Unsupported(kind)) => Part {
                note: Some(format!("[{}: not shown yet]", words(kind, 40))),
                ..part
            },
            // Which it is can change, so it is looked for as it is drawn. A picture is drawn by
            // `agent_pictures.rs`.
            ToolContent::Session(_) | ToolContent::Content(Content::Picture(_)) => part,
            ToolContent::Content(Content::Link { uri, .. }) => Part {
                note: Some(format!("[Link to {}]", words(uri, LINK_LENGTH))),
                ..part
            },
            ToolContent::Content(Content::Text(text)) => {
                let text = without_escapes(text);
                // It can take the place of what the command printed so far.
                let from = part.is_open.then_some(0);
                return Self::output(unfenced(&text), self.is_command, Part { from, ..part });
            }
            ToolContent::Terminal(id) => {
                let printed = self.printed.iter().find(|it| it.terminal == *id)?;
                return Self::printed(printed, part);
            }
            ToolContent::Diff { path, old, new } => {
                let (before, after) = sides(old.as_deref(), new);
                let has_breaks = |old| changes_breaks([old, new], [&before, &after]);
                let has_breaks = old.as_deref().is_some_and(has_breaks);
                let compared = match (before.is_empty(), after.is_empty()) {
                    (true, true) => ComparedText::default(),
                    (true, false) => ComparedText::of_one(&side(after), LineKind::Added),
                    (false, true) => ComparedText::of_one(&side(before), LineKind::Removed),
                    (false, false) => ComparedText::new(&side(before), &side(after)),
                };
                let note = match (old, compared.is_empty()) {
                    (None, true) if !new.is_empty() => Some("It writes only a line break"),
                    (None, true) => Some("It writes an empty file"),
                    (None, false) => Some("It writes the whole of the file"),
                    (Some(old), true) if old != new => Some("Only line breaks change"),
                    (Some(_), true) => Some("Nothing changes"),
                    (Some(_), false) => has_breaks.then_some("Line breaks change too"),
                };
                let all = compared.kinds.len();
                Part {
                    left_out: if most < all {
                        0
                    } else {
                        compared.left_out_after
                    },
                    file: Some(ChangedFile {
                        path: path.clone(),
                        added: compared.count(LineKind::Added),
                        removed: compared.count(LineKind::Removed),
                    }),
                    note: note.map(Into::into),
                    all,
                    lines: lines_of(&compared, most),
                    ..part
                }
            }
        })
    }
}

/// The texts before and after as they are compared: with line breaks of one kind, and without the
/// last one if both have it, which is no line.
fn sides(old: Option<&str>, new: &str) -> (String, String) {
    let [mut old, mut new] = [old.unwrap_or_default(), new].map(|it| it.replace("\r\n", "\n"));
    let is_none = |text: &str| text.is_empty();
    if (is_none(&old) || old.ends_with('\n')) && (is_none(&new) || new.ends_with('\n')) {
        old.pop();
        new.pop();
    }
    (old, new)
}

/// Whether a line that is in both of these texts ends in another line break. `sides` are they as
/// they are compared.
fn changes_breaks(texts: [&str; 2], sides: [&str; 2]) -> bool {
    if !texts.iter().any(|it| it.contains("\r\n")) {
        return false;
    }
    let [old, new] = texts.map(|text| {
        let lines = text.split_inclusive('\n');
        let lines = lines.map(|it| it.ends_with('\n').then(|| it.ends_with("\r\n")));
        lines.collect::<Vec<_>>()
    });
    let blocks = compare(sides[0], sides[1], WhiteSpace::Counts);
    let starts = blocks.iter().map(|it| (it.before.start, it.after.start));
    let ends = blocks.iter().map(|it| (it.before.end, it.after.end));
    let same = std::iter::once((0, 0)).chain(ends);
    let same = same.zip(starts.chain([(old.len(), new.len())]));
    let mut pairs = same.flat_map(|(from, to)| (from.0..to.0).zip(from.1..to.1));
    // The last one has none.
    pairs.any(|(before, after)| {
        let both = old
            .get(before)
            .copied()
            .flatten()
            .zip(new.get(after).copied().flatten());
        both.is_some_and(|(old, new)| old != new)
    })
}

fn side(text: String) -> Side {
    let spans = Vec::new();
    Side { text, spans }
}

/// The first lines of `compared`, `most` of them.
fn lines_of(compared: &ComparedText, most: usize) -> Vec<Line> {
    let (mut start, mut place) = (0, [0; 2]);
    let mut words = compared.words.iter().peekable();
    let mut left_out = compared.left_out.iter().peekable();
    let texts: Vec<_> = compared.text.split('\n').collect();
    let partners = partners(&compared.kinds);
    let lines = texts.iter().zip(&compared.kinds);
    let lines = lines.zip(&compared.numbers).enumerate().take(most);
    let lines = lines.map(|(index, ((text, kind), numbers))| {
        let end = start + text.len();
        // One can go on in the next line.
        let mut its = Vec::new();
        while let Some((word, _)) = words.peek().filter(|(word, _)| word.start < end) {
            let shown = word.start.max(start)..word.end.min(end);
            if !shown.is_empty() {
                its.push(shown.start - start..shown.end - start);
            }
            if word.end > end {
                break;
            }
            words.next();
        }
        start = end + 1;
        let here = [numbers.0, numbers.1];
        let its_place = [0, 1].map(|side| here[side].unwrap_or(place[side]));
        place = [0, 1].map(|side| here[side].map_or(place[side], |line| line + 1));
        Line {
            place: its_place,
            left_out: left_out
                .next_if(|it| it.0 == index)
                .map_or(0, |(_, count)| *count),
            ..match partners[index].filter(|_| its.is_empty() && text.len() > LINE_LENGTH) {
                // Too long for its words to be compared.
                Some(other) => Line::from(*kind, text, &its, same_start(text, texts[other])),
                None => Line::new(*kind, text, &its),
            }
        }
    });
    lines.collect()
}

/// The line that took the place of each, or whose place it took, if it did.
fn partners(kinds: &[LineKind]) -> Vec<Option<usize>> {
    let mut partners = vec![None; kinds.len()];
    let mut start = 0;
    for block in kinds.chunk_by(|one, next| (*one == LineKind::Same) == (*next == LineKind::Same)) {
        let removed = block.iter().filter(|it| **it == LineKind::Removed).count();
        if block[0] != LineKind::Same {
            for (old, new) in (start..start + removed).zip(start + removed..start + block.len()) {
                (partners[old], partners[new]) = (Some(new), Some(old));
            }
        }
        start += block.len();
    }
    partners
}

/// How much is the same at the start of two lines, in bytes.
fn same_start(one: &str, other: &str) -> usize {
    let both = one.chars().zip(other.chars());
    let same = both.take_while(|(one, other)| one == other);
    same.map(|(it, _)| it.len_utf8()).sum()
}

impl Line {
    /// `text` as it is drawn, with the `words` in it that differ.
    fn new(kind: LineKind, text: &str, words: &[Range<usize>]) -> Self {
        Self::from(kind, text, words, words.first().map_or(0, |it| it.start))
    }

    /// The same, where what differs starts at the byte `first`.
    fn from(kind: LineKind, text: &str, words: &[Range<usize>], first: usize) -> Self {
        let from = match text[..first].char_indices().nth(LINE_LENGTH - BEFORE_WORD) {
            Some(_) => text[..first].char_indices().rev().nth(BEFORE_WORD),
            None => None,
        };
        let from = from.map_or(0, |(at, _)| at);
        let to = text[from..].char_indices().nth(LINE_LENGTH);
        let to = to.map_or(text.len(), |(at, _)| from + at);
        let mut shown = String::from(if from > 0 { "\u{2026}" } else { "" });
        let (mut at, mut its) = (from, Vec::new());
        for word in words.iter().take_while(|it| it.start < to) {
            shown.push_str(&seen_lines(&text[at..word.start]));
            at = word.end.min(to);
            let start = shown.len();
            shown.push_str(&seen_lines(&text[word.start..at]));
            its.push(start..shown.len());
        }
        shown.push_str(&seen_lines(&text[at..to]));
        Self {
            kind,
            text: shown.into(),
            words: its,
            place: [0; 2],
            left_out: 0,
            rest: text.len() - (to - from),
        }
    }
}

/// How a command ended, as far as the agent says, and whether that is not as it should.
fn ended(printed: &Printed) -> Option<(String, bool)> {
    let ended = printed.ended.as_ref()?;
    let signal = ended.signal.as_ref().map(|it| words(it, 40));
    let said = match (ended.code, signal) {
        (Some(code), Some(signal)) => format!("Ended by {signal}, with exit code {code}"),
        (Some(code), None) => format!("Ended with exit code {code}"),
        (None, Some(signal)) => format!("Ended by {signal}"),
        (None, None) => return None,
    };
    Some((said, ended.code != Some(0) || ended.signal.is_some()))
}

/// What a terminal shows in the end of a line that was written over, as those of a progress are.
fn overwritten(line: &str) -> &str {
    let line = line.trim_end_matches('\r');
    line.rsplit('\r').next().unwrap_or(line)
}

/// The same with what a backspace takes out, as those of something that turns while one waits.
fn erased(line: &str) -> Cow<'_, str> {
    // It only goes back: nothing was written over the last ones yet.
    let line = line.trim_end_matches('\u{8}');
    if !line.contains('\u{8}') {
        return line.into();
    }
    let left = line.chars().fold(String::new(), |mut left, it| {
        match it {
            '\u{8}' => drop(left.pop()),
            it => left.push(it),
        }
        left
    });
    left.into()
}

/// `text` without the fence of Markdown around it, if there is one around all of it: agents put
/// what a command printed in one.
fn unfenced(text: &str) -> &str {
    let all = text.trim_end();
    let fence = &all[..all.len() - all.trim_start_matches('`').len()];
    let inside = || {
        let (_, inside) = all.strip_prefix(fence)?.split_once('\n')?;
        let inside = inside.strip_suffix(fence)?;
        let is_one = !format!("\n{inside}").contains(&format!("\n{fence}"));
        (is_one && (inside.is_empty() || inside.ends_with('\n'))).then_some(inside)
    };
    let inside = if fence.len() < 3 { None } else { inside() };
    inside.unwrap_or(text)
}

/// `text` without the sequences that a terminal takes for colours, titles, links and the like.
/// One without its end does not take the lines after it.
pub(crate) fn without_escapes(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\u{1b}') {
        plain.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        // From where one of these is, or the line ends. What is looked at is not looked at again.
        let from = |start: usize, last: fn(char) -> bool| {
            let end = rest[start..].find(|it| it == '\n' || last(it));
            end.map_or("", |end| &rest[start + end..])
        };
        let after_one = |rest: &'_ str| {
            let one = rest.chars().next().filter(|it| *it != '\n');
            one.map_or(0, char::len_utf8)
        };
        rest = match rest.chars().next() {
            Some('[') => {
                let end = from(1, |it| ('@'..='~').contains(&it));
                &end[after_one(end)..]
            }
            // A text, up to a bell or an escape and a backslash.
            Some(']' | 'P' | 'X' | '^' | '_') => {
                let end = from(1, |it| matches!(it, '\u{7}' | '\u{1b}'));
                let end = end.strip_prefix('\u{7}').unwrap_or(end);
                end.strip_prefix("\u{1b}\\").unwrap_or(end)
            }
            _ => {
                let end = from(0, |it| !(' '..='/').contains(&it));
                &end[after_one(end)..]
            }
        };
    }
    plain.push_str(rest);
    plain
}

/// Where a change is in a file.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// It is there, at this byte.
    Made(usize),
    /// What it takes out is.
    NotMade(usize),
    /// It only takes something out, and that is not there. With the line that the agent names.
    TakenOut(Option<usize>),
    /// Nothing of it is there. With the line that the agent names, if it names one.
    Unknown(Option<usize>),
}

/// Where the line `at` of the text before and after is in `file`, whose line breaks are all `\n`,
/// and whether there are more places like it, with nothing to tell which is meant.
///
/// The change is looked for whole, then as the lines around that one, as the file may have changed
/// elsewhere since, and then as that line, if there is only one like it. Of several places it is
/// the one nearest to the line the agent names, from 0, or to where it would be if the texts are
/// of the whole file.
pub(crate) fn place_of(
    file: &str,
    old: Option<&str>,
    new: &str,
    at: [usize; 2],
    named: Option<usize>,
) -> (Place, bool) {
    let (old, new) = sides(old, new);
    let line = named.map(|line| start_of(file, line));
    if old.is_empty() && new.is_empty() && file.trim_end_matches('\n').is_empty() {
        return (Place::Made(0), false);
    }
    // Then a part of what it takes out says nothing.
    let is_taken_out = new.trim().is_empty() && !old.is_empty();
    let arounds = [None, Some(2), Some(0)];
    for around in &arounds[..if is_taken_out { 1 } else { 3 }] {
        let after = lines_around(&new, at[1], *around);
        let before = lines_around(&old, at[0], *around);
        // The text after is there too if it is a part of the one before.
        let mut looked = [(after, at[1], true), (before, at[0], after.0 == before.0)];
        if before.0.contains(after.0) {
            looked.reverse();
        }
        for (wanted, at, is_made) in looked {
            // One line that stays says nothing of the change: beside what is added it is the next.
            if *around == Some(0) && !is_made && new.split('\n').any(|it| it == wanted.0) {
                continue;
            }
            if let Some((found, has_more)) = find(file, wanted, *around, named.unwrap_or(at)) {
                let place = match is_made {
                    true => Place::Made(found),
                    false => Place::NotMade(found),
                };
                return (place, has_more && named.is_none());
            }
        }
    }
    match is_taken_out {
        true => (Place::TakenOut(line), false),
        false => (Place::Unknown(line), false),
    }
}

/// Where a line starts, or the last one if there are fewer.
fn start_of(text: &str, line: usize) -> usize {
    let breaks = text.match_indices('\n').map(|(at, _)| at + 1);
    std::iter::once(0)
        .chain(breaks)
        .take(line + 1)
        .last()
        .unwrap_or(0)
}

/// The line `at` of `text` with so many `around` it, or with all of them, and which it is of those.
fn lines_around(text: &str, at: usize, around: Option<usize>) -> (&str, usize) {
    let lines = Lines::new(text, &[]);
    let at = at.min(lines.count() - 1);
    let first = around.map_or(0, |it| at.saturating_sub(it));
    let last = around.map_or(lines.count(), |it| (at + it + 1).min(lines.count()));
    (&text[lines.ranges(&(first..last))], at - first)
}

/// Where in `file` the line `at` of `wanted` is, nearest to the line `near`, and whether there are
/// more like it. `around` says how many lines `wanted` has around that one, if it is not all of a
/// text.
fn find(
    file: &str,
    (wanted, at): (&str, usize),
    around: Option<usize>,
    near: usize,
) -> Option<(usize, bool)> {
    if wanted.trim().is_empty() {
        return None;
    }
    // A part of a file can start inside a line; the lines around one are whole.
    let is_whole = |start: usize| {
        let end = start + wanted.len();
        (start == 0 || file[..start].ends_with('\n'))
            && (end == file.len() || file[end..].starts_with('\n'))
    };
    let (mut line, mut counted, mut count) = (0, 0, 0);
    let mut best: Option<(usize, usize)> = None;
    for (start, _) in file.match_indices(wanted) {
        line += file[counted..start].matches('\n').count();
        counted = start;
        if around.is_some() && !is_whole(start) {
            continue;
        }
        count += 1;
        if around == Some(0) && count > 1 {
            return None;
        }
        let far = (line + at).abs_diff(near);
        if best.is_none_or(|it| far < it.0) {
            best = Some((far, start));
        }
    }
    best.map(|(_, start)| (start + start_of(wanted, at), count > 1))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use xm_agents::Ended;

    use super::*;

    fn diff(old: Option<&str>, new: &str) -> ToolContent {
        ToolContent::Diff {
            path: "/a.rs".into(),
            old: old.map(Into::into),
            new: new.into(),
        }
    }

    fn text(text: &str) -> ToolContent {
        ToolContent::Content(Content::Text(text.into()))
    }

    fn parts(content: Vec<ToolContent>, open: &[Key], is_command: bool) -> Vec<Part> {
        let work = Work {
            content: content.into(),
            printed: Vec::new(),
            open: open.iter().copied().collect(),
            is_command,
        };
        work.parts()
    }

    fn printed(terminal: &str, text: &str, ended: Option<(Option<i64>, &str)>) -> Printed {
        Printed {
            terminal: terminal.into(),
            text: text.into(),
            ended: ended.map(|(code, signal)| Ended {
                code,
                signal: (!signal.is_empty()).then(|| signal.into()),
            }),
            ..Printed::default()
        }
    }

    /// The lines of each part, and how it ended.
    fn told(content: Vec<ToolContent>, printed: &[Printed]) -> Vec<(Vec<String>, String)> {
        let work = Work {
            content: content.into(),
            printed: printed.to_vec(),
            open: HashSet::new(),
            is_command: false,
        };
        let told = |it: &Part| {
            let ended = it.ended.clone().unwrap_or_default();
            let mark = if ended.1 { "!" } else { "" };
            (drawn(it), format!("{mark}{}", ended.0))
        };
        work.parts().iter().map(told).collect()
    }

    #[test]
    fn what_a_command_prints_is_where_its_terminal_is() {
        let terminal = |id: &str| ToolContent::Terminal(id.into());
        let line = |text: &str, ended: &str| (vec![format!(" {text}")], ended.to_owned());
        let one = printed("a", "\u{1b}[31mone\u{1b}[0m\r\n", None);
        let two = printed("b", "10%\r90%", Some((Some(0), "")));
        let all = [one, two];
        // Nothing says where.
        let expected = [line("one", ""), line("90%", "Ended with exit code 0")];
        assert_eq!(told(vec![], &all), expected);
        let content = vec![text("before"), terminal("b"), terminal("c"), terminal("a")];
        let named = [line("before", ""), expected[1].clone(), expected[0].clone()];
        assert_eq!(told(content, &all), named);
        // The content has another text of it: it is not there twice.
        let ended = (vec![], "Ended with exit code 0".to_owned());
        let whole = "one is long enough";
        assert_eq!(told(vec![text(whole)], &all), [line(whole, ""), ended]);
        // It says something else, and what was printed is not gone for that.
        let expected = [line("no", ""), expected[0].clone(), expected[1].clone()];
        assert_eq!(told(vec![text("no")], &all), expected);
        for (code, signal, said) in [
            (Some(3), "", "!Ended with exit code 3"),
            (None, "SIG\u{202e}", "!Ended by SIG\u{fffd}"),
            (Some(0), "KILL", "!Ended by KILL, with exit code 0"),
        ] {
            let printed = printed("a", " \n", Some((code, signal)));
            assert_eq!(
                told(vec![terminal("a")], &[printed]),
                [(vec![], said.into())]
            );
        }
        // The agent does not know.
        assert_eq!(told(vec![], &[printed("a", "", Some((None, "")))]), []);
    }

    #[test]
    fn the_end_of_what_a_command_prints_is_shown_and_what_is_not_kept_is_said() {
        let lines: String = (0..100).map(|it| format!("{it}\n")).collect();
        let part = |left_out, is_open: bool| {
            let printed = vec![Printed {
                left_out,
                ..printed("a", &lines, None)
            }];
            let work = Work {
                content: Arc::default(),
                printed,
                open: is_open.then_some((false, 1)).into_iter().collect(),
                is_command: false,
            };
            work.parts().remove(0)
        };
        let closed = part(Some(7), false);
        let (first, not_kept) = (drawn(&closed).remove(0), closed.not_kept.unwrap());
        assert_eq!((&*first, closed.lines.len(), closed.all), (" 88", FEW, 100));
        assert_eq!(not_kept, "The first 7 lines are not kept");
        assert!(closed.is_end && part(None, false).not_kept.is_none());
        // Where they begin counts only where all of them are.
        let from = [part(None, true).from, part(Some(7), true).from, closed.from];
        assert_eq!(from, [Some(0), Some(7), None]);
        let not_kept = part(Some(0), true).not_kept;
        assert_eq!(not_kept.unwrap(), "The start of the line is not kept");
        assert_eq!(part(None, true).lines.len(), 100);
        // Of too many to be shown it is the end too.
        let many: String = (0..MOST + 5).map(|it| format!("{it}\n")).collect();
        let work = Work {
            content: Arc::default(),
            printed: vec![printed("a", &many, None)],
            open: [(false, 1)].into(),
            is_command: false,
        };
        let part = &work.parts()[0];
        assert_eq!(
            (part.lines.len(), part.all, part.lines[0].text.as_ref()),
            (MOST, MOST, "5")
        );
        assert_eq!(part.from, Some(5));
        let not_kept = part.not_kept.as_deref();
        assert_eq!(not_kept, Some("The first 5 lines are not kept"));
        // Something that turns.
        let turning = printed("a", "a |\u{8}/\u{8}-\u{8}\n\u{8}\u{8}b", None);
        let expected = vec![" a -".to_owned(), " b".to_owned()];
        assert_eq!(told(vec![], &[turning]), [(expected, String::new())]);
    }

    /// The lines of a part as they are drawn, with what differs between brackets.
    fn drawn(part: &Part) -> Vec<String> {
        let lines = part.lines.iter().map(|line| {
            let mut text = line.text.to_string();
            for word in line.words.iter().rev() {
                text.insert(word.end, ']');
                text.insert(word.start, '[');
            }
            let sign = match line.kind {
                LineKind::Same => ' ',
                LineKind::Added => '+',
                LineKind::Removed => '-',
            };
            format!("{sign}{text}")
        });
        lines.collect()
    }

    fn one(old: Option<&str>, new: &str) -> (Vec<String>, Option<String>) {
        let part = parts(vec![diff(old, new)], &[], false).remove(0);
        (drawn(&part), part.note)
    }

    #[test]
    fn a_change_is_its_lines_with_what_is_not_seen_in_them() {
        let part = &parts(
            vec![diff(Some("a\nb one\nc\n"), "a\nb\ttwo\u{202e}\nc\nd\n")],
            &[],
            false,
        )[0];
        let expected = [" a", "-b[ one]", "+b[    two\u{fffd}]", " c", "+d"];
        assert_eq!(drawn(part), expected);
        let file = part.file.as_ref().unwrap();
        assert_eq!((file.added, file.removed, part.all), (2, 1, 5));
        let places: Vec<_> = part.lines.iter().map(|it| it.place).collect();
        assert_eq!(places, [[0, 0], [1, 1], [2, 1], [2, 2], [3, 3]]);

        let lines = |lines: &[&str]| lines.iter().map(ToString::to_string).collect::<Vec<_>>();
        let whole = Some("It writes the whole of the file".to_owned());
        assert_eq!(one(None, "a\nb\n"), (lines(&["+a", "+b"]), whole));
        assert_eq!(one(Some("a\nb"), ""), (lines(&["-a", "-b"]), None));
        assert_eq!(one(None, "").1.unwrap(), "It writes an empty file");
        assert_eq!(
            one(Some("a"), "a"),
            (vec![], Some("Nothing changes".into()))
        );
        assert_eq!(one(Some("a\r\nb"), "a\r\nc").0, [" a", "-[b]", "+[c]"]);
        let breaks = one(Some("a\r\nb\r\n"), "a\nb\n");
        assert_eq!(breaks, (vec![], Some("Only line breaks change".into())));
        assert_eq!(one(None, "\r\n").1.unwrap(), "It writes only a line break");
    }

    #[test]
    fn line_breaks_that_change_are_said_and_no_others() {
        let note = |old, new| one(Some(old), new).1;
        let only = Some("Only line breaks change".to_owned());
        assert_eq!(note("a\r\nb\nc", "a\r\nb\r\nc"), only);
        assert_eq!(note("", "\n"), only);
        let too = Some("Line breaks change too".to_owned());
        assert_eq!(note("a\r\nb\nc", "a\r\nb\r\nd"), too);
        assert_eq!(note("x\na\nb\n", "a\r\nb\r\n"), too);
        // Those of a line that is another, or is new, are its own; the last line has none.
        assert_eq!(note("a\r\nb\r\n", "a\r\nnew\nb\r\n"), None);
        assert_eq!(note("a\r\nb", "a"), None);
    }

    #[test]
    fn the_lines_left_out_are_counted_on_every_side() {
        let old: String = (0..100).map(|it| format!("{it}\n")).collect();
        let new = old.replace("\n30\n", "\nx\n").replace("\n60\n", "\ny\n");
        let of = |open: &[Key]| parts(vec![diff(Some(&old), &new)], open, false).remove(0);
        let open = of(&[(true, 1)]);
        let counts = open.lines.iter().map(|it| it.left_out);
        assert_eq!(counts.filter(|it| *it > 0).collect::<Vec<_>>(), [27, 23]);
        assert_eq!(open.left_out, 36);
        // Not before the last of the lines is shown.
        assert_eq!((of(&[]).lines.len(), of(&[]).left_out), (FEW, 0));
    }

    /// Its words are not compared: the texts are over what `xm_diff` takes.
    #[test]
    fn a_very_long_line_shows_where_it_differs_too() {
        let long = |word: &str| format!("{} {word} {}", "\u{e9}".repeat(15_000), "y".repeat(9000));
        let texts = [long("one") + "\nb", long("two") + "\nb"];
        let part = &parts(vec![diff(Some(&texts[0]), &texts[1])], &[], false)[0];
        for (line, word) in part.lines.iter().zip(["one", "two"]) {
            assert!(line.words.is_empty());
            assert!(line.text.starts_with('\u{2026}') && line.text.contains(word));
        }
        assert_eq!(part.lines.len(), 3);
    }

    #[test]
    fn many_escapes_take_no_longer_than_the_text_does() {
        let text = "\u{1b}[1ma\u{1b}(B".repeat(500_000);
        let start = Instant::now();
        assert_eq!(without_escapes(&text).len(), 500_000);
        let took = start.elapsed();
        assert!(took < std::time::Duration::from_secs(3), "{took:?}");
    }

    #[test]
    fn a_long_line_shows_where_it_differs() {
        let long = |word: &str| format!("{} {word} {}", "x".repeat(5000), "y".repeat(5000));
        let part = &parts(vec![diff(Some(&long("one")), &long("two"))], &[], false)[0];
        for (line, word) in part.lines.iter().zip(["one", "two"]) {
            assert_eq!(&line.text[line.words[0].clone()], word);
            assert!(line.text.starts_with('\u{2026}'));
            assert_eq!(line.text.chars().count(), LINE_LENGTH + 1);
            assert_eq!(line.rest, 10_005 - LINE_LENGTH);
        }
    }

    #[test]
    fn an_output_is_what_a_terminal_leaves_of_it() {
        let printed = "```console\n\u{1b}[1;31mred\u{1b}[0m\n10%\r100%\r\n\u{1b}]8;;http://a\u{7}\
                       link\u{1b}]8;;\u{1b}\\\n\u{1b}(Bplain\u{202e}\n```";
        let part = &parts(vec![text(printed)], &[], true)[0];
        assert_eq!(drawn(part), [" red", " 100%", " link", " plain\u{fffd}"]);
        assert_eq!(part.file, None);
        // What has no end takes no other line.
        for start in ["\u{1b}[", "\u{1b}]0;", "\u{1b}", "\u{1b}P1"] {
            let left = without_escapes(&format!("a{start}\nb"));
            assert_eq!(left, "a\nb", "{start:?}");
        }
        assert_eq!(
            without_escapes("\u{1b}[1;31merror\u{1b}[0m: no\u{1b}["),
            "error: no"
        );
        // A fence that is not around all of it is what it says.
        let two = "```\na\n```\n```\nb\n```";
        assert_eq!(parts(vec![text(two)], &[], true)[0].all, 6);
        assert_eq!(unfenced("````\n```\n````"), "```\n");
        assert_eq!(unfenced("```"), "```");
        assert_eq!(parts(vec![text(" \n")], &[], true), []);
    }

    #[test]
    fn a_long_part_is_some_lines_until_it_is_opened() {
        let long: String = (0..30_000).map(|it| format!("{it}\n")).collect();
        let first = |part: &Part| (drawn(part)[0].clone(), part.lines.len(), part.all);
        let of = |open: &[Key], is_command| {
            let all = vec![text(&long), diff(None, &long)];
            parts(all, open, is_command)
        };
        let closed = of(&[], true);
        assert_eq!(first(&closed[0]), (" 29988".into(), FEW, 30_000));
        assert_eq!(first(&closed[1]), ("+0".into(), FEW, 30_000));
        assert!(closed[0].is_end && !closed[1].is_end);
        // What a file has is read from its start.
        assert_eq!(first(&of(&[], false)[0]).0, " 0");
        let open = of(&[(false, 1)], true);
        assert_eq!(first(&open[0]), (" 0".into(), MOST, 30_000));
        assert_eq!(open[1].lines.len(), FEW);
        // The one the user opened stays so when there is another before it.
        let two = parts(vec![text("done"), diff(None, &long)], &[(true, 1)], false);
        assert_eq!(two[1].lines.len(), MOST);

        let many = parts(vec![text("a"); 100], &[], false);
        assert_eq!(many.len(), MOST_PARTS + 1);
        let note = many.last().unwrap().note.as_ref().unwrap();
        assert!(note.contains("40 more"), "{note}");

        let session = parts(vec![ToolContent::Session("b".into())], &[], false);
        assert_eq!((session.len(), &session[0].note), (1, &None));
    }

    #[test]
    fn a_change_is_found_in_the_file_as_it_is() {
        let file = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";
        let line = |found: &Place| match found {
            Place::Made(at) => ("made", file[..*at].matches('\n').count()),
            Place::NotMade(at) => ("not made", file[..*at].matches('\n').count()),
            Place::Unknown(Some(at)) => ("unknown", file[..*at].matches('\n').count()),
            Place::TakenOut(Some(at)) => ("taken out", file[..*at].matches('\n').count()),
            Place::Unknown(None) | Place::TakenOut(None) => ("nowhere", 0),
        };
        let place = |old, new, at, named| line(&place_of(file, old, new, at, named).0);
        // A part of the file, which can start inside a line.
        assert_eq!(place(Some("x"), "hree\nfour", [0, 1], None), ("made", 3));
        assert_eq!(place(Some("four\n"), "4\n", [0, 0], None), ("not made", 3));
        // All of it, which has another line since.
        let whole = "one\n2\nthree\nfour\nfive\nsix\nseven\n";
        assert_eq!(place(Some("old\n"), whole, [0, 4], None), ("made", 4));
        // Only the line is as it was.
        assert_eq!(place(None, "a\nb\nsix\nc\nd", [0, 2], None), ("made", 5));
        // Nothing is, or it says nothing.
        assert_eq!(place(Some("a"), "b", [0, 0], None), ("nowhere", 0));
        assert_eq!(place(None, "", [0, 0], Some(90)), ("unknown", 7));

        // Of several, the one that the agent names, or none if only a line is alike.
        let file = "}\nsame\n}\nother\nsame\n}\n";
        let found = |new, named| place_of(file, None, new, [0; 2], named);
        // Without a line it is a guess.
        assert_eq!(found("same\n}", None), (Place::Made(2), true));
        assert_eq!(found("same\n}", Some(4)), (Place::Made(15), false));
        assert_eq!(found("other", None), (Place::Made(9), false));
        assert_eq!(found("}\nno", None), (Place::Unknown(None), false));

        // The file is another elsewhere, and only the lines around tell one of two from the other.
        let file = "new\na\nb\nend\nc\nd\ne\nend\nf\n";
        let all = "a\nb\nend\nc\nd\ne\nend\nf\n";
        let place = place_of(file, Some("old"), &format!("0\n{all}"), [0, 7], None);
        assert_eq!(place, (Place::Made(file.rfind("end").unwrap()), false));
    }

    #[test]
    fn what_is_taken_out_is_not_said_to_be_there_or_not_when_it_is_the_other_way() {
        let place = |file, old, new, at, named| place_of(file, Some(old), new, at, named).0;
        // All of it, made and not. One line of it elsewhere is not it.
        let made = place("a\nc\n", "b\nc\n", "", [0, 0], Some(1));
        assert_eq!(made, Place::TakenOut(Some(2)));
        assert_eq!(place("a\nb\n", "b\n", "", [0, 0], None), Place::NotMade(2));
        assert_eq!(place("", "b\n", "", [0, 0], None), Place::TakenOut(None));
        // A part of what was there.
        assert_eq!(
            place("0\na\nb\n", "a\nb", "a", [1, 1], None),
            Place::NotMade(4)
        );
        assert_eq!(place("0\na\n", "a\nb", "a", [0, 0], None), Place::Made(2));
        // A line that is the same in both says nothing of the change.
        let (old, new) = ("0\n1\n2\n3\n4\n5\n6", "0\n1\n2\n3\n4\n5");
        assert_eq!(
            place("x\n0\n1\n2\n3\n4\n5\n6", old, new, [6, 5], None),
            Place::NotMade(14)
        );
        assert_eq!(
            place("0\n1\n2\n3\n", old, new, [1, 1], None),
            Place::Made(2)
        );
        // What was added or put there was edited since: the line after it is there all the same.
        let place = |old, new, at| place("a\nb\nEDITED\nc\nd\n", old, new, at, None);
        assert_eq!(place("b\nc\n", "b\nNEW\nc\n", [1, 1]), Place::Unknown(None));
        assert_eq!(
            place("b\nold\nc\n", "b\nNEW\nc\n", [2, 1]),
            Place::Unknown(None)
        );
        // A line that goes, alone, says that it was not made.
        assert_eq!(place("x\nd\ny", "x\nz\ny", [1, 1]), Place::NotMade(13));
        // A file that is made empty.
        assert_eq!(place_of("", None, "", [0, 0], None).0, Place::Made(0));
    }

    /// Run with `--release -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measure"]
    fn how_long_a_change_of_a_megabyte_takes() {
        let line = |it: usize, word: &str| format!("    let value_{it} = {word}(one, two);\n");
        let of = |other: &dyn Fn(usize) -> bool| -> String {
            let lines = (0..27_000).map(|it| line(it, if other(it) { "call" } else { "make" }));
            lines.collect()
        };
        let old = of(&|_| false);
        for (name, new) in [
            ("one in ten", of(&|it| it % 10 == 0)),
            ("blocks of 400", of(&|it| it % 800 < 400)),
            ("all", of(&|_| true)),
            (
                "one line",
                old.replace('\n', " ").replacen("make", "call", 9),
            ),
        ] {
            let content = vec![diff(Some(&old), &new)];
            let start = Instant::now();
            let part = &parts(content.clone(), &[], false)[0];
            let closed = start.elapsed();
            let start = Instant::now();
            parts(content, &[(true, 1)], false);
            let opened = start.elapsed();
            let start = Instant::now();
            place_of(&new, Some(&old), &new, [9, 9], None);
            let found = start.elapsed();
            let size = new.len();
            println!(
                "{name}: {size} bytes, {} lines: {closed:?}, open {opened:?}, a click {found:?}",
                part.all
            );
        }
        let printed = vec![text(&old.replace("let", "\u{1b}[1mlet\u{1b}[0m"))];
        let start = Instant::now();
        parts(printed, &[], true);
        println!("printed: {:?}", start.elapsed());
    }
}
