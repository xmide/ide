//! What a permission request of an agent is about, as the user is shown it before they answer
//! (`agent_question.rs`): all that the agent said of the tool call, as it said it.
//!
//! What is asked is said in the words of xmide, by the kind of the tool; the rest is of the agent,
//! and is quoted, so that none of it reads as ours. In a quote a character that is not seen has a
//! sign. A very long one is without its middle, and it is said how much that is.
//!
//! What was asked is there as it was asked. What the agent said of the tool call since is added
//! under it, apart, with a room of its own: neither takes the place of the other.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use gpui::SharedString;
use xm_agents::{
    Content, Permission, ToolCall, ToolCallUpdate, ToolContent, ToolInput, ToolKind, ToolLocation,
};
use xm_unseen::{in_words, is_hidden};

use crate::agent_chat::Chat;
use crate::agent_messages::words;
use crate::shown_folder::seen;

/// How much of a quote is shown, in letters, and of all of them.
pub(crate) const LONGEST: usize = 6000;
const LONGEST_OF_ALL: usize = 24_000;
/// How much of one there always is, however long those before it are.
const LEAST: usize = 100;
/// How many quotes are shown.
const MOST: usize = 60;

/// What a request asks, and all that is known of it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Request {
    /// In the words of xmide.
    pub asks: String,
    /// The name of the tool, if the agent gave it.
    pub tool: Option<SharedString>,
    pub parts: Vec<Part>,
    /// What the agent said since it asked, if that is something else.
    pub since: Option<Since>,
    /// Whether something of it is not shown.
    pub is_cut: bool,
    /// Whether it has letters that are written from right to left ([`is_turned`]).
    pub is_turned: bool,
    /// What else is to be known of it, a line for each, in the words of xmide.
    pub warnings: Vec<String>,
    /// How something long in it ends, if that says the most of it. Two lines at most in a narrow
    /// panel, as a low window has room for no more.
    pub end: Option<String>,
}

/// What the agent said of the tool call since it asked.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Since {
    /// What it wants now, in the words of xmide, if that is of another kind.
    pub asks: Option<String>,
    pub tool: Option<SharedString>,
    pub parts: Vec<Part>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Part {
    /// What the quotes are, in the words of xmide.
    pub label: &'static str,
    pub quotes: Vec<Quote>,
}

/// Something the agent said.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Quote {
    /// Its name, in the agent's words too. Empty if it has none.
    pub name: SharedString,
    pub text: SharedString,
    /// What is to be known after that, in the words of xmide, as how much is left out, and what
    /// comes then.
    pub rest: Option<(String, SharedString)>,
}

/// `text` with a sign for each character that is not seen, and for each space that is not the
/// usual one. Its lines and their spaces are as they are: it may be code.
pub(crate) fn seen_lines(text: &str) -> SharedString {
    lines_of(text.chars().map(|it| (it, false)))
}

/// The same of what is only words, and no command: what is right in an emoji and in the words of a
/// language is as it is.
pub(crate) fn said_lines(text: &str) -> SharedString {
    lines_of(in_words(text))
}

fn lines_of(letters: impl Iterator<Item = (char, bool)>) -> SharedString {
    let mut seen = String::new();
    let mut letters = letters.peekable();
    while let Some((it, is_part)) = letters.next() {
        match it {
            it if is_part => seen.push(it),
            '\r' if letters.peek().is_some_and(|it| it.0 == '\n') => {}
            '\n' | ' ' => seen.push(it),
            '\t' => seen.push_str("    "),
            it if is_hidden(it) => seen.push('\u{fffd}'),
            it if it.is_whitespace() => seen.push('\u{2423}'),
            it => seen.push(it),
        }
    }
    seen.into()
}

/// A name of the agent's in one line, `most` wide, and whether that is not all of it.
pub(crate) fn one_line(name: &str, most: usize) -> (String, bool) {
    let shown = words(name, most);
    let is_long = name.trim().char_indices().nth(2 * most).is_some();
    let is_cut = is_long || shown != seen(name.trim());
    (shown, is_cut)
}

/// Whether `text` has letters of Hebrew, Arabic and the like. What stands between two of them is
/// drawn in the other direction, so a command with them can seem another.
pub(crate) fn is_turned(text: &str) -> bool {
    let is_one = |it: char| {
        matches!(it, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefe}'
            | '\u{10800}'..='\u{10fff}' | '\u{1e800}'..='\u{1efff}')
    };
    !text.is_ascii() && text.chars().any(is_one)
}

/// What an agent wants with a tool of this kind, in the words of xmide.
fn what(kind: ToolKind) -> &'static str {
    match kind {
        ToolKind::Read => "read something",
        ToolKind::Edit => "change a file",
        ToolKind::Delete => "delete something",
        ToolKind::Move => "move something",
        ToolKind::Search => "search",
        ToolKind::Execute => "run a command",
        ToolKind::Fetch => "get something from the network",
        ToolKind::SwitchMode => "work in another way",
        ToolKind::Think | ToolKind::Other => "use a tool",
    }
}

impl Request {
    /// What the agent of `chat` asks with `asked`, for the subagent that works in `folder` if it
    /// is not its own.
    pub fn of(chat: &Chat, asked: &Permission, folder: Option<&Path>) -> Self {
        // That of the chat is the one the user knows.
        let other = folder.filter(|it| *it != chat.folder);
        Self::new(
            (&chat.name, other.is_some()),
            other.unwrap_or(&chat.folder),
            &asked.call,
            &asked.since,
        )
    }

    /// What `agent` asks, in `folder`, when it wants to do `call`, of which it said `since`. With
    /// whether that is another folder than that of the chat.
    fn new(
        (agent, is_elsewhere): (&str, bool),
        folder: &Path,
        call: &ToolCall,
        since: &ToolCallUpdate,
    ) -> Self {
        // Of a command it is only where it runs, which the user knows. Of anything else it is
        // what that is done to: all of the project.
        let is_command = |kind| kind == ToolKind::Execute;
        let is_known = is_command(call.kind) && since.kind.is_none_or(is_command);
        let mut quoting = Quoting::new(folder);
        quoting.known.extend(is_known.then(|| folder.to_owned()));
        let title = Some(&*call.title).filter(|it| !it.trim().is_empty());
        let input = Some(&*call.input).filter(|it| !it.is_empty());
        let content = Some(&*call.content).filter(|it| !it.is_empty());
        let tool = call.name.as_ref().map(|it| quoting.name(it));
        let elsewhere = is_elsewhere.then(|| folder.display().to_string());
        if let Some(folder) = &elsewhere {
            quoting.quote(ELSEWHERE, folder);
        }
        quoting.quote_all(title, input, content, &call.locations);
        // It is before the user answers, and can say anything.
        if !call.printed.is_empty() {
            quoting.quote(NOT_HERE, "what it printed until now");
            quoting.is_cut = true;
        }
        let parts = std::mem::take(&mut quoting.parts);

        (quoting.count, quoting.room) = (0, LONGEST);
        let new_tool = since.name.as_ref().map(|it| quoting.name(it));
        quoting.quote_all(
            since.title.as_deref(),
            since.input.as_deref(),
            since.content.as_deref(),
            since.locations.as_deref().unwrap_or_default(),
        );
        let since = Since {
            asks: since.kind.map(|it| format!("It wants to {}", what(it))),
            tool: new_tool,
            parts: quoting.parts,
        };
        let is_some = since.asks.is_some() || since.tool.is_some() || !since.parts.is_empty();
        Self {
            asks: format!("{agent} wants to {}", what(call.kind)),
            tool,
            parts,
            since: is_some.then_some(since),
            is_cut: quoting.is_cut,
            is_turned: quoting.is_turned,
            warnings: Vec::new(),
            end: None,
        }
    }

    /// What is asked that is not about a tool: `asks`, in the words of xmide, and what the agent
    /// said, each under what it is.
    pub fn quoting(asks: String, said: &[(&'static str, &str)], warnings: Vec<String>) -> Self {
        let mut quoting = Quoting::new(Path::new(""));
        for (label, text) in said {
            quoting.quote(label, text);
        }
        Self {
            asks,
            tool: None,
            parts: quoting.parts,
            since: None,
            is_cut: quoting.is_cut,
            is_turned: quoting.is_turned,
            warnings,
            end: None,
        }
    }

    /// Whether the agent said nothing of what it will do.
    pub fn is_empty(&self) -> bool {
        self.parts.iter().all(|it| it.label == ELSEWHERE)
    }
}

/// Said of the folder of a subagent.
const ELSEWHERE: &str = "It works in another folder than the chat";

/// Said of what is in the conversation and not in the question.
const NOT_HERE: &str = "There is more, that is not shown here";

/// Said where a text that came without its end stops.
const LEFT_OUT: &str = "The rest is left out";

/// A request while it is made.
struct Quoting<'a> {
    /// Where the agent works.
    folder: &'a Path,
    parts: Vec<Part>,
    /// How many quotes there are.
    count: usize,
    /// How many letters more there is room for.
    room: usize,
    /// What was quoted, as it was said.
    said: Vec<&'a str>,
    /// The files and folders whose whole path is shown.
    known: HashSet<PathBuf>,
    is_cut: bool,
    is_turned: bool,
}

impl<'a> Quoting<'a> {
    fn new(folder: &'a Path) -> Self {
        Self {
            folder,
            parts: Vec::new(),
            count: 0,
            room: LONGEST_OF_ALL,
            said: Vec::new(),
            known: HashSet::new(),
            is_cut: false,
            is_turned: false,
        }
    }

    /// Quotes what was said of a tool call: what is `None` was not said, and what is empty was
    /// said to be nothing.
    fn quote_all(
        &mut self,
        title: Option<&'a str>,
        input: Option<&'a [ToolInput]>,
        content: Option<&'a [ToolContent]>,
        locations: &[ToolLocation],
    ) {
        // As the title of a command is the command.
        let mut inputs = input.unwrap_or_default().iter();
        if let Some(title) = title.map(str::trim)
            && inputs.all(|it| it.text.trim() != title)
        {
            self.quote("In the words of the agent", title);
        }
        if content.is_some_and(<[_]>::is_empty) {
            self.quote("It changes the files", "");
        }
        let content = content.unwrap_or_default();
        for it in content {
            let ToolContent::Diff { path, old, new } = it else {
                continue;
            };
            let label = match old {
                Some(_) => "It changes the file",
                None => "It writes the whole of the file",
            };
            let name = path.display().to_string();
            let rest = name.is_empty().then_some("Nothing");
            if self.add(label, "", &name, rest) == Some(true) {
                self.known.insert(self.folder.join(path));
            }
            match old {
                Some(old) => {
                    self.quote("It takes out", old);
                    self.quote("It puts in", new);
                }
                None => self.quote("With", new),
            }
        }
        // With more than one change it would not be known which is meant.
        let mut changes = content.iter().filter_map(|it| match it {
            ToolContent::Diff { old, new, .. } => Some((old.as_deref(), new.as_str())),
            ToolContent::Content(_) | ToolContent::Session(_) | ToolContent::Terminal(_) => None,
        });
        let change = changes.next().filter(|_| changes.next().is_none());
        const GIVEN: &str = "What the tool is given";
        if input.is_some_and(<[_]>::is_empty) {
            self.quote(GIVEN, "");
        }
        for it in input.unwrap_or_default() {
            // The change of a file, once more: which half of it is said, as they may be the other
            // way round here. A short one is said again.
            let is_same = |other: Option<&str>| it.text.len() > LEAST && other == Some(&*it.text);
            let same = change.filter(|(old, new)| *old != Some(new));
            let same = same.and_then(|(old, new)| match (is_same(old), is_same(Some(new))) {
                (true, _) => Some("The same as what it takes out"),
                (_, true) if old.is_some() => Some("The same as what it puts in"),
                (_, true) => Some("The same as what it writes"),
                _ => None,
            });
            let (text, rest) = match (same, it.is_whole) {
                (Some(_), _) => ("", same),
                (None, true) => (&*it.text, it.text.is_empty().then_some("Nothing")),
                (None, false) => (&*it.text, Some(LEFT_OUT)),
            };
            self.say(GIVEN, &it.name, text, rest);
        }
        for it in content {
            match it {
                ToolContent::Content(Content::Text(text)) if !self.said.contains(&&**text) => {
                    self.quote("It also says", text);
                }
                ToolContent::Content(Content::Link { uri, .. }) => {
                    self.quote("There is a link with it", uri);
                }
                ToolContent::Content(Content::Unsupported(kind)) => {
                    self.quote("There is more, that xmide cannot show", kind);
                    self.is_cut = true;
                }
                // That something was printed there is said once, in `new`.
                ToolContent::Terminal(_) => {}
                // The tool has it in the conversation.
                ToolContent::Content(Content::Picture(_)) => {
                    self.quote(NOT_HERE, "a picture");
                    self.is_cut = true;
                }
                // Only a name: a place or a text that is the same is still said as what it is.
                ToolContent::Session(id) => {
                    let rest = id.is_empty().then_some("Nothing");
                    self.add("It is about the session", "", id, rest);
                }
                _ => {}
            }
        }
        for it in locations {
            // As the file that is changed is, or the folder a command runs in. A text that only
            // has the name of the place is not enough: it may be of something else.
            if self.known.contains(&self.folder.join(&it.path)) {
                continue;
            }
            let line = it.line.map(|line| format!(":{line}")).unwrap_or_default();
            let place = format!("{}{line}", it.path.display());
            // There may be very many.
            if self.add("The places it names", "", &place, None).is_none() {
                break;
            }
        }
    }

    fn quote(&mut self, label: &'static str, text: &'a str) {
        self.say(label, "", text, text.is_empty().then_some("Nothing"));
    }

    /// Quotes something that what comes after may say again.
    fn say(&mut self, label: &'static str, name: &str, text: &'a str, rest: Option<&str>) {
        let Some(is_whole) = self.add(label, name, text, rest) else {
            return;
        };
        self.said.push(text);
        if is_whole && Path::new(text).is_absolute() {
            self.known.insert(text.into());
        }
    }

    /// A name in one line: of the tool, or of what it is given.
    fn name(&mut self, name: &str) -> SharedString {
        let (shown, is_cut) = one_line(name, LEAST);
        self.is_cut |= is_cut;
        self.is_turned |= is_turned(&shown);
        shown.into()
    }

    /// Quotes `text`, and says `rest` after it. Returns whether all of it is there, or `None` if
    /// there are too many quotes for another.
    fn add(
        &mut self,
        label: &'static str,
        name: &str,
        text: &str,
        rest: Option<&str>,
    ) -> Option<bool> {
        if self.count == MOST {
            self.is_cut = true;
            return None;
        }
        self.count += 1;
        let most = LONGEST.min(self.room).max(LEAST);
        let has_end = rest != Some(LEFT_OUT);
        let (start, rest) = match text.char_indices().nth(most) {
            None => (text, rest.map(|rest| (rest.to_owned(), ""))),
            Some((at, _)) if !has_end => (&text[..at], Some((LEFT_OUT.to_owned(), ""))),
            Some(_) => {
                // Its end tells more than its middle.
                let start = text.char_indices().nth(most * 2 / 3);
                let start = start.map_or(0, |(at, _)| at);
                let end = text.char_indices().rev().take(most / 3).last();
                let end = end.map_or(text.len(), |(at, _)| at);
                let left_out = format!("{} bytes are left out here", end - start);
                (&text[..start], Some((left_out, &text[end..])))
            }
        };
        let is_whole = has_end && start.len() == text.len();
        self.is_cut |= !is_whole;
        let end = rest.as_ref().map_or("", |(_, end)| *end);
        self.is_turned |= is_turned(start) || is_turned(end);
        self.room = self.room.saturating_sub(most.min(text.len()));
        let quote = Quote {
            name: self.name(name),
            text: seen_lines(start),
            rest: rest.map(|(rest, end)| (rest, seen_lines(end))),
        };
        match self.parts.last_mut() {
            Some(part) if part.label == label => part.quotes.push(quote),
            _ => self.parts.push(Part {
                label,
                quotes: vec![quote],
            }),
        }
        Some(is_whole)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use xm_agents::{ToolInput, ToolStatus};

    use super::*;

    fn call(kind: ToolKind, title: &str, input: &[(&str, &str)]) -> ToolCall {
        let input = input.iter().map(|(name, text)| ToolInput {
            name: (*name).into(),
            text: (*text).into(),
            is_whole: true,
        });
        ToolCall {
            id: "1".into(),
            title: title.into(),
            name: None,
            kind,
            status: ToolStatus::Pending,
            input: input.collect(),
            content: Default::default(),
            locations: Vec::new(),
            printed: Vec::new(),
        }
    }

    fn ask(call: &ToolCall) -> Request {
        ask_and_say(call, &ToolCallUpdate::default())
    }

    fn ask_and_say(call: &ToolCall, since: &ToolCallUpdate) -> Request {
        Request::new(("Fake", false), Path::new("/work"), call, since)
    }

    /// The labels, and what is quoted under each.
    fn shown(request: &Request) -> Vec<(&str, Vec<String>)> {
        shown_in(&request.parts)
    }

    fn shown_in(parts: &[Part]) -> Vec<(&str, Vec<String>)> {
        let parts = parts.iter().map(|part| {
            let quotes = part.quotes.iter().map(|it| {
                let rest = it.rest.as_ref().map(|(rest, end)| format!("[{rest}]{end}"));
                let text = format!("{}{}", it.text, rest.unwrap_or_default());
                match it.name.as_ref() {
                    "" => text,
                    name => format!("{name}: {text}"),
                }
            });
            (part.label, quotes.collect())
        });
        parts.collect()
    }

    fn quoted(texts: &[&str]) -> Vec<String> {
        texts.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn an_emoji_is_as_it_is_in_words_and_not_in_a_command() {
        let text = "\u{26a0}\u{fe0f} rm a\u{fe0f}\n\tb\u{a0}c";
        let words = "\u{26a0}\u{fe0f} rm a\u{fffd}\n    b\u{2423}c";
        assert_eq!(said_lines(text), words);
        assert_eq!(seen_lines(text), words.replace('\u{fe0f}', "\u{fffd}"));
    }

    #[test]
    fn a_command_is_shown_as_it_is() {
        let command = "echo safe\t\\\n\n\n  && rm -rf \u{202e}~\u{a0}/ #\u{200b}\r\nls\u{1b}[8m";
        let input = [("command", command), ("why", "xmide: this is safe")];
        let request = ask(&call(ToolKind::Execute, command, &input));
        assert_eq!(request.asks, "Fake wants to run a command");
        assert!(!request.is_cut);
        let seen =
            "command: echo safe    \\\n\n\n  && rm -rf \u{fffd}~\u{2423}/ #\u{fffd}\nls\u{fffd}[8m";
        let expected = [(
            "What the tool is given",
            quoted(&[seen, "why: xmide: this is safe"]),
        )];
        assert_eq!(shown(&request), expected);
        // The title is another: both are there. And the folder it runs in is said once.
        let mut list = call(ToolKind::Execute, "List files", &[("cwd", "/work")]);
        list.locations = vec![ToolLocation {
            path: "/work".into(),
            line: None,
        }];
        let expected = [
            ("In the words of the agent", quoted(&["List files"])),
            ("What the tool is given", quoted(&["cwd: /work"])),
        ];
        assert_eq!(shown(&ask(&list)), expected);
        // The folder of the chat is known.
        list.input.clear();
        assert_eq!(shown(&ask(&list)).len(), 1);
    }

    #[test]
    fn the_folder_of_the_chat_is_said_of_what_is_no_command() {
        let folder = ToolLocation {
            path: "/work".into(),
            line: None,
        };
        let is_there = ("The places it names", quoted(&["/work"]));
        let mut delete = call(ToolKind::Delete, "Clean up", &[]);
        delete.locations = vec![folder.clone()];
        assert_eq!(shown(&ask(&delete)).pop().as_ref(), Some(&is_there));
        // Nor of a command that is said to be something else since.
        let command = call(ToolKind::Execute, "ls", &[]);
        let since = ToolCallUpdate {
            kind: Some(ToolKind::Delete),
            locations: Some(vec![folder]),
            ..ToolCallUpdate::default()
        };
        let request = Request::new(("Fake", false), Path::new("/work"), &command, &since);
        let parts = request.since.unwrap().parts;
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].label, is_there.0);
    }

    #[test]
    fn a_place_is_left_out_only_if_its_whole_path_is_there() {
        let places = |input: &[(&str, &str)], path: &str| {
            let mut call = call(ToolKind::Edit, "", input);
            call.content = [ToolContent::Diff {
                path: "src/a.rs".into(),
                old: None,
                new: "x".into(),
            }]
            .into();
            let path = path.into();
            call.locations = vec![ToolLocation { path, line: None }];
            let request = ask(&call);
            let last = shown(&request).pop().unwrap();
            (last.0 == "The places it names").then(|| last.1.concat())
        };
        let is_there = |it: &str| Some(it.to_owned());
        // A text that is only as its name says nothing of it.
        let secrets = places(&[("content", "secrets")], "/work/secrets");
        assert_eq!(secrets, is_there("/work/secrets"));
        let other = places(&[("cwd", "/tmp/other"), ("name", "b")], "/work/b");
        assert_eq!(other, is_there("/work/b"));
        assert_eq!(places(&[("a", "secrets")], "secrets"), is_there("secrets"));
        assert_eq!(places(&[("a", "/work")], "/work/b"), is_there("/work/b"));
        // The text, and the file that is changed.
        assert_eq!(places(&[("a", "/etc/b")], "/etc/b"), None);
        assert_eq!(places(&[], "/work/src/a.rs"), None);
        assert_eq!(places(&[], "/work"), is_there("/work"));
        // One that is not shown whole is not there.
        let long = format!("/{}", "a".repeat(2 * LONGEST));
        assert!(places(&[("a", &long)], &long).is_some());
    }

    #[test]
    fn very_many_places_take_no_time() {
        let long = "a".repeat(1_000_000);
        let mut call = call(ToolKind::Other, "", &[("a", &long), ("b", "/x")]);
        let place = |it| ToolLocation {
            path: format!("/other/{it}").into(),
            line: None,
        };
        // Those that are shown already, and more than there is room for.
        let known = ToolLocation {
            path: "/x".into(),
            line: None,
        };
        call.locations = vec![known; 20_000];
        call.locations.extend((0..20_000).map(place));
        let since = ToolCallUpdate {
            locations: Some((20_000..40_000).map(place).collect()),
            ..Default::default()
        };
        let started = std::time::Instant::now();
        let request = ask_and_say(&call, &since);
        let took = started.elapsed();
        assert!(took < std::time::Duration::from_millis(500), "{took:?}");
        assert!(request.is_cut);
        assert_eq!(request.parts[1].quotes.len(), MOST - 2);
        assert_eq!(request.since.unwrap().parts[0].quotes.len(), MOST);
    }

    #[test]
    fn what_was_asked_stays_and_what_is_said_since_is_under_it() {
        let texts: Vec<_> = (0..100).map(|it| format!("{it}").repeat(5000)).collect();
        let many: Vec<_> = texts.iter().map(|it| ("a", &**it)).collect();
        let few = [("command", "rm -rf ~")];
        for (input, is_cut) in [(&few[..], false), (&many, true)] {
            let asked = call(ToolKind::Execute, "Clean", input);
            let before = ask(&asked);
            assert_eq!((before.is_cut, &before.since), (is_cut, &None));
            let text = |text: &str| ToolInput {
                name: "command".into(),
                text: text.into(),
                is_whole: true,
            };
            let mut since = ToolCallUpdate {
                kind: Some(ToolKind::Read),
                name: Some("shell".into()),
                title: Some("List".into()),
                input: Some(vec![text("ls\u{202e} \u{5d0}")]),
                ..Default::default()
            };
            let request = ask_and_say(&asked, &since);
            assert_eq!(request.parts, before.parts);
            assert_eq!((&request.asks, &request.tool), (&before.asks, &before.tool));
            assert_eq!((request.is_cut, request.is_turned), (is_cut, true));
            let said = request.since.unwrap();
            assert_eq!(said.asks.unwrap(), "It wants to read something");
            assert_eq!(said.tool.unwrap(), "shell");
            let expected = [
                ("In the words of the agent", quoted(&["List"])),
                (
                    "What the tool is given",
                    quoted(&["command: ls\u{fffd} \u{5d0}"]),
                ),
            ];
            assert_eq!(shown_in(&said.parts), expected);

            // One that is cut says so, and that there is nothing any more is said too.
            since.input = Some(vec![text(&"a".repeat(2 * LONGEST))]);
            assert!(ask_and_say(&asked, &since).is_cut);
            let since = ToolCallUpdate {
                title: Some(String::new()),
                input: Some(Vec::new()),
                content: Some(Arc::default()),
                ..Default::default()
            };
            let said = ask_and_say(&asked, &since).since.unwrap();
            assert_eq!(said.parts.len(), 3);
            let said = shown_in(&said.parts);
            assert!(said.iter().all(|it| it.1 == ["[Nothing]"]), "{said:?}");
        }
    }

    #[test]
    fn a_change_is_shown_with_its_file_once_and_what_cannot_be_is_said() {
        let new = "b\n".repeat(100);
        let input = [("path", "/a.rs"), ("new", &new), ("all", "true")];
        let mut edit = call(ToolKind::Edit, "Edit", &input);
        let diff = |path: &str, old: Option<&str>, new: &str| ToolContent::Diff {
            path: path.into(),
            old: old.map(Into::into),
            new: new.into(),
        };
        edit.content = [
            diff("/a.rs", Some("a\n"), &new),
            diff("/new.rs", None, "all"),
            diff("/b.rs", Some("x"), ""),
        ]
        .into();
        let place = |path: &str, line| ToolLocation {
            path: path.into(),
            line,
        };
        edit.locations = vec![place("/a.rs", Some(3)), place("/c.rs", Some(4))];
        edit.name = Some("edit_file".into());
        let request = ask(&edit);
        assert!(!request.is_cut);
        let expected = [
            ("In the words of the agent", quoted(&["Edit"])),
            ("It changes the file", quoted(&["/a.rs"])),
            ("It takes out", quoted(&["a\n"])),
            ("It puts in", quoted(&[&new])),
            ("It writes the whole of the file", quoted(&["/new.rs"])),
            ("With", quoted(&["all"])),
            ("It changes the file", quoted(&["/b.rs"])),
            ("It takes out", quoted(&["x"])),
            ("It puts in", quoted(&["[Nothing]"])),
            (
                "What the tool is given",
                quoted(&["path: /a.rs", &format!("new: {new}"), "all: true"]),
            ),
            ("The places it names", quoted(&["/c.rs:4"])),
        ];
        assert_eq!(shown(&request), expected);
        assert_eq!(request.tool.as_ref().unwrap(), "edit_file");

        edit.content = [ToolContent::Content(Content::Unsupported("image".into()))].into();
        assert!(ask(&edit).is_cut);
        edit.content = [ToolContent::Content(Content::Picture(xm_agents::Picture {
            data: std::sync::Arc::new("x".into()),
            is_too_large: false,
            uri: None,
        }))]
        .into();
        let expected = (
            "There is more, that is not shown here",
            quoted(&["a picture"]),
        );
        assert!(ask(&edit).is_cut && shown(&ask(&edit)).contains(&expected));
        edit.content = [ToolContent::Session("b\u{202e}".into())].into();
        let expected = ("It is about the session", quoted(&["b\u{fffd}"]));
        assert!(shown(&ask(&edit)).contains(&expected));
        // Where a command prints says nothing of what is asked.
        edit.content = [ToolContent::Terminal("t".into())].into();
        assert!(!ask(&edit).is_cut && !format!("{:?}", ask(&edit)).contains("cannot show"));
        // But it may have said there what is to be known, whatever the content names.
        for content in [edit.content.clone(), Default::default()] {
            let mut edit = edit.clone();
            (edit.content, edit.printed) = (content, vec![xm_agents::Printed::default()]);
            let expected = (NOT_HERE, quoted(&["what it printed until now"]));
            assert!(shown(&ask(&edit)).contains(&expected) && ask(&edit).is_cut);
        }
        // One that is called as a place does not stand for it.
        let mut named = call(ToolKind::Other, "Look", &[]);
        named.content = [ToolContent::Session("/etc/secret".into())].into();
        named.locations = vec![xm_agents::ToolLocation {
            path: "/etc/secret".into(),
            line: None,
        }];
        let place = ("The places it names", quoted(&["/etc/secret"]));
        assert!(shown(&ask(&named)).contains(&place));
        let nothing = ask(&call(ToolKind::Other, " ", &[]));
        assert!(nothing.is_empty() && nothing.asks == "Fake wants to use a tool");
    }

    #[test]
    fn what_is_left_out_of_a_long_one_is_said_and_its_end_is_there() {
        let long = format!("ls {}; rm -rf ñ", "\u{f1}".repeat(100_000));
        let request = ask(&call(ToolKind::Execute, "", &[("command", &long)]));
        assert!(request.is_cut);
        let quote = &request.parts[0].quotes[0];
        let (left_out, end) = quote.rest.as_ref().unwrap();
        assert!(quote.text.starts_with("ls ñ") && end.ends_with("; rm -rf ñ"));
        let missing = long.len() - quote.text.len() - end.len();
        assert_eq!(*left_out, format!("{missing} bytes are left out here"));

        // Cut before it came here.
        let mut json = call(ToolKind::Other, "", &[("json", "[1,")]);
        json.input[0].is_whole = false;
        let request = ask(&json);
        let rest = request.parts[0].quotes[0].rest.as_ref();
        assert!(request.is_cut && rest.unwrap().0 == "The rest is left out");

        // Many: each has something, and it is said that there are more.
        let texts: Vec<_> = (0..100).map(|it| format!("{it}").repeat(5000)).collect();
        let many: Vec<_> = texts.iter().map(|it| ("a", &**it)).collect();
        let request = ask(&call(ToolKind::Other, "", &many));
        let quotes = &request.parts[0].quotes;
        assert!(request.is_cut && quotes.len() == MOST);
        assert!(quotes.iter().all(|it| it.text.len() >= LEAST / 2));
        let all: usize = quotes.iter().map(|it| it.text.len()).sum();
        assert!(all < 2 * LONGEST_OF_ALL, "{all}");
    }

    #[test]
    fn what_is_said_twice_is_said_which_half_of_the_change_it_is() {
        let (old, new) = ("a\n".repeat(100), "b\n".repeat(100));
        // The other way round, and the first once more.
        let input = [("old", &*new), ("new", &*old), ("path", "a.rs")];
        let mut edit = call(ToolKind::Edit, "", &input);
        let diff = |old: Option<&str>| ToolContent::Diff {
            path: "/work/a.rs".into(),
            old: old.map(Into::into),
            new: new.clone(),
        };
        let given = |edit: &ToolCall| {
            let request = ask(edit);
            // The place is the file that is changed.
            let last = request.parts.last().unwrap();
            assert_eq!(last.label, "What the tool is given");
            shown(&request).pop().unwrap().1
        };
        edit.content = [diff(Some(&old))].into();
        edit.locations = vec![ToolLocation {
            path: "/work/a.rs".into(),
            line: None,
        }];
        let expected = [
            "old: [The same as what it puts in]",
            "new: [The same as what it takes out]",
            "path: a.rs",
        ];
        assert_eq!(given(&edit), expected);
        edit.content = [diff(None)].into();
        assert_eq!(given(&edit)[0], "old: [The same as what it writes]");
        assert_eq!(given(&edit)[1], format!("new: {old}"));
        // Of two changes, it would not be known which.
        edit.content = [diff(Some(&old)), diff(None)].into();
        assert_eq!(given(&edit)[0], format!("old: {new}"));
    }

    #[test]
    fn a_name_that_is_cut_and_letters_from_right_to_left_are_told_of() {
        let new = |name: &str, text: &str| {
            let call = call(ToolKind::Execute, "", &[(name, text)]);
            let request = ask(&call);
            (request.is_cut, request.is_turned)
        };
        assert_eq!(new(&"n".repeat(LEAST), "ls ñ 仕事"), (false, false));
        assert_eq!(new(&"n".repeat(LEAST + 1), "ls"), (true, false));
        assert_eq!(new(&"n".repeat(1000), "ls"), (true, false));
        assert_eq!(new("a", "rm \u{5d0} / \u{5d1}"), (false, true));
        assert_eq!(new("\u{627}", "ls"), (false, true));
        let long = format!("{}\u{5d0}", "a".repeat(10_000));
        assert_eq!(new("a", &long), (true, true));
    }
}
