//! The header of a role that is a file of Markdown: YAML between two lines `---`.

use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;

use saphyr_parser::{Event, Parser, ScalarStyle, ScanError, Span};

use super::{DEEPEST, LONGEST_HEADER, RoleError, RoleField, RoleValue, line_of, short, too_deep};

/// What YAML takes for space, as Rust takes more: some of that can be in a word.
const SPACE: [char; 4] = [' ', '\t', '\r', '\n'];

/// Where the YAML of the header is in `text`: after the line that opens it, up to the one that
/// closes it. `None` if the first line does not open one, as every agent wants it.
///
/// # Errors
/// It is not closed, or is too long. Or it opens with more than the mark, as `---json`: some
/// agents read that as a header, so it cannot be taken for a file with none.
pub(super) fn find(text: &str) -> Result<Option<Range<usize>>, RoleError> {
    // A mark that some editors write before the text.
    let start = text.len() - text.trim_start_matches('\u{feff}').len();
    let mut at = start;
    let mut opened = None;
    for line in text[start..].split_inclusive('\n') {
        let is_mark = line.trim_end_matches(SPACE) == "---";
        match opened {
            None if is_mark => opened = Some(at + line.len()),
            None if line.starts_with("---") && !line.starts_with("----") => {
                let what = "the header opens in a way that xmide does not read";
                return Err(RoleError::at(what, 1));
            }
            None => return Ok(None),
            Some(from) if is_mark && at - from > LONGEST_HEADER => {
                return Err(RoleError::new("has a header longer than 64 KB"));
            }
            Some(from) if is_mark => return Ok(Some(from..at)),
            Some(_) => {}
        }
        at += line.len();
    }
    match opened {
        Some(_) => Err(RoleError::at("the header has no line --- at its end", 1)),
        None => Ok(None),
    }
}

/// Where the line that closes the header, which starts at `at`, ends.
pub(super) fn after(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |end| at + end + 1)
}

/// What the header at `at` of `text` has.
///
/// One that is not YAML is read as the agents read it, if that makes it so ([`forgiven`]).
///
/// # Errors
/// It is not YAML, is no table, or has what is not read here: references (`&`, `*`), which can
/// make a short text a very long one, tags (`!`), which are for programs, and tables that are
/// joined to another (`<<`), as some agents join them and others do not.
pub(super) fn fields(text: &str, at: Range<usize>) -> Result<Vec<RoleField>, RoleError> {
    let yaml = &text[at.clone()];
    let (parsed, masked) = if is_yaml(yaml) {
        (Cow::Borrowed(yaml), Vec::new())
    } else {
        // The brackets only if they have to be: they can be in a text of several lines too.
        let forgiven = |brackets| forgiven(yaml, brackets);
        let (parsed, masked) = Some(forgiven(false))
            .filter(|(parsed, _)| is_yaml(parsed))
            .unwrap_or_else(|| forgiven(true));
        (Cow::Owned(parsed), masked)
    };
    let mut header = Header {
        events: Parser::new_from_str(&parsed),
        text: yaml,
        masked,
        unmasked: 0,
        starts: yaml.char_indices().map(|(byte, _)| byte).collect(),
        end: 0,
        start: 0,
        items: Vec::new(),
    };
    let (mut event, mut span) = header.next()?;
    while matches!(event, Event::StreamStart | Event::DocumentStart(_)) {
        (event, span) = header.next()?;
    }
    let mut fields = match event {
        // Only comments, or nothing.
        Event::StreamEnd => return Ok(Vec::new()),
        Event::Scalar(text, ScalarStyle::Plain, 0, None) if text.is_empty() => Vec::new(),
        Event::MappingStart(..) => {
            header.check_plain(&event, span)?;
            header.fields()?
        }
        _ => return Err(header.error("the header is not a list of keys with values", span)),
    };
    for end in [Event::DocumentEnd, Event::StreamEnd] {
        let (event, span) = header.next()?;
        if event != end {
            return Err(header.error("the header goes on after its end", span));
        }
    }
    // What looked like a value was a part of another one, as of a text in quotes.
    if header.unmasked != header.masked.len() {
        return Err(RoleError::new("the header is not YAML"));
    }
    for field in &mut fields {
        field.start += at.start;
        for place in field.at.iter_mut().chain(&mut field.items) {
            *place = at.start + place.start..at.start + place.end;
        }
    }
    Ok(fields)
}

/// How long the text in quotes is that `text` starts with, if it does: the parser says that it goes
/// on over a comment beside it.
fn in_quotes(text: &str) -> Option<usize> {
    let mut rest = text.char_indices().peekable();
    let (_, quote) = rest.next_if(|(_, it)| matches!(it, '"' | '\''))?;
    while let Some((at, it)) = rest.next() {
        let is_two = |next: &(usize, char)| it == '\'' && next.1 == '\'';
        if quote == '"' && it == '\\' {
            rest.next();
        } else if it == quote && rest.next_if(is_two).is_none() {
            return Some(at + 1);
        }
    }
    None
}

fn is_yaml(text: &str) -> bool {
    Parser::new_from_str(text).all(|event| event.is_ok())
}

/// A header that is not YAML, changed to what those who wrote it meant, and where its values
/// are masked. Each character is still in its place, so what is found in one is there in the
/// other too.
///
/// - `description: Use it when: always`. A value of the first level, in the line of its key and
///   without quotes, is text up to the end of the line, if the line alone is not YAML. It is
///   masked with letters.
/// - A `]` or `}` alone in its line, under the key and not further in as YAML wants it. It
///   goes to the line before, if `brackets` says so.
fn forgiven(yaml: &str, brackets: bool) -> (String, Vec<Range<usize>>) {
    let mut parsed = String::with_capacity(yaml.len());
    let mut masked = Vec::new();
    let mut at = 0;
    for line in yaml.split_inclusive('\n') {
        if let Some(value) = value_in(line).filter(|_| !is_yaml(line)) {
            parsed += &line[..value.start];
            parsed.extend(line[value.clone()].chars().map(|_| 'x'));
            parsed += &line[value.end..];
            masked.push(at + value.start..at + value.end);
        } else {
            let before = parsed.trim_end_matches(['\r', '\n']).len();
            let last = parsed[..before].rfind('\n').map_or(0, |end| end + 1);
            // After a comment it would be a part of it.
            if brackets && matches!(line.trim(), "]" | "}") && !parsed[last..].contains('#') {
                let breaks = parsed.len() - before;
                parsed.truncate(before);
                parsed.extend(std::iter::repeat_n(' ', breaks));
            }
            parsed += line;
        }
        at += line.len();
    }
    (parsed, masked)
}

/// Where the value is in a line `key: value` of the first level, if it is one that can be text
/// without quotes: not in quotes or brackets, no block, no reference and no tag. Nor with a
/// `\r` in it, which ends a line in YAML: what is after it can be another key.
fn value_in(line: &str) -> Option<Range<usize>> {
    let (key, rest) = line.split_once(':')?;
    let is_key = |it: char| it.is_ascii_alphanumeric() || it == '_' || it == '-';
    if key.is_empty() || key.starts_with('-') || !key.chars().all(is_key) {
        return None;
    }
    let value = rest.trim_matches(SPACE);
    let is_other = value.starts_with(['"', '\'', '[', '{', '|', '>', '&', '*', '!', '#']);
    let is_one_line = !rest.trim_end_matches(SPACE).contains('\r');
    if value.is_empty() || is_other || !is_one_line || !rest.starts_with([' ', '\t']) {
        return None;
    }
    let start = line.len() - rest.trim_start_matches(SPACE).len();
    Some(start..start + value.len())
}

/// A header as it is read, one event after the other.
struct Header<'a> {
    events: Parser<'a, saphyr_parser::StrInput<'a>>,
    /// The header as it is written. What is parsed can be masked, with as many characters.
    text: &'a str,
    masked: Vec<Range<usize>>,
    /// How many of the masked were read, and have their text again.
    unmasked: usize,
    /// Where each character starts: the parser counts characters.
    starts: Vec<usize>,
    /// Where the last word that was read ended, in bytes.
    end: usize,
    /// Where the last key starts, and what the last list has that is the value of one.
    start: usize,
    items: Vec<Range<usize>>,
}

impl<'a> Header<'a> {
    fn next(&mut self) -> Result<(Event<'a>, Span), RoleError> {
        match self.events.next_event() {
            Some(Ok(event)) => Ok(event),
            Some(Err(error)) => Err(self.not_yaml(&error)),
            None => Err(RoleError::new("the header ends too early")),
        }
    }

    fn byte(&self, character: usize) -> usize {
        let start = self.starts.get(character).copied();
        start.unwrap_or(self.text.len())
    }

    /// The fields of the header, after the event that opens them.
    fn fields(&mut self) -> Result<Vec<RoleField>, RoleError> {
        let mut fields = Vec::new();
        let mut seen = HashSet::new();
        loop {
            let before = self.end;
            let Some(key) = self.key(&mut seen)? else {
                return Ok(fields);
            };
            // A key can be written without its colon, after a `?`, or not be written at all:
            // then there is no place.
            let rest = self.text[self.skipped(self.end)..].strip_prefix(':');
            let after = rest
                .filter(|rest| self.end > before && (rest.is_empty() || rest.starts_with(SPACE)))
                .map(|rest| self.text.len() - rest.len());
            let start = self.start;
            let (event, span) = self.next()?;
            let is_list = matches!(event, Event::SequenceStart(..));
            let is_empty = matches!(event, Event::Scalar(..)) && span.is_empty();
            let mut value = self.value(event, span, 1)?;
            let at = after.and_then(|after| match (&value, is_empty) {
                (RoleValue::Table(_), _) => None,
                (_, true) => Some(after..after),
                _ => self.place(self.skipped(after), is_list),
            });
            if let (RoleValue::Text(text), Some(at)) = (&mut value, &at) {
                self.unmask(text, at.start);
            }
            fields.push(RoleField {
                key,
                value,
                at,
                start,
                items: std::mem::take(&mut self.items),
            });
        }
    }

    /// The place of the value just read, which starts at `start`. `None` if a list goes on
    /// after its last word, with the mark of something that has nothing, or with what closes a
    /// table in one line after a last comma. What starts the line
    /// after a list and only looks like such a mark, as a `?` before a key, gives `None` too.
    fn place(&self, start: usize, is_list: bool) -> Option<Range<usize>> {
        let mut end = self.end;
        let next = |end| {
            let at = self.skipped(end);
            (at + 1, self.text[at..].chars().next())
        };
        let is_whole = if !is_list {
            true
        } else if self.text[start..].starts_with('[') {
            while let (after, Some(',' | ']' | '}')) = next(end) {
                end = after;
            }
            self.text[..end].ends_with(']')
        } else {
            !matches!(next(end).1, Some('-' | ':' | '?' | ',' | ']' | '}'))
        };
        (is_whole && start <= end).then_some(start..end)
    }

    /// Puts what is written at `start` in a text that was read from its mask. There can be
    /// more after it, from the lines below.
    fn unmask(&mut self, text: &mut String, start: usize) {
        let masked = self.masked.binary_search_by_key(&start, |it| it.start);
        if let Ok(found) = masked {
            let written = &self.text[self.masked[found].clone()];
            text.replace_range(..written.chars().count(), written);
            self.unmasked += 1;
        }
    }

    /// The next key of a table, or `None` at its end. `seen` has those before it.
    fn key(&mut self, seen: &mut HashSet<String>) -> Result<Option<String>, RoleError> {
        let (event, span) = self.next()?;
        self.check_plain(&event, span)?;
        let key = match event {
            Event::MappingEnd => {
                self.closed(span);
                return Ok(None);
            }
            Event::Scalar(key, ..) => {
                self.ended(span);
                self.start = self.byte(span.start.index());
                key.into_owned()
            }
            _ => return Err(self.error("a key is a list or a table", span)),
        };
        // It puts the fields of another table in this one, the name of the role too.
        if key == "<<" {
            let message = "has a table joined to another (<<), which xmide does not read";
            return Err(self.error(message, span));
        }
        match seen.insert(key.clone()) {
            true => Ok(Some(key)),
            false => {
                let message = format!("the key {:?} is there twice", short(&key));
                Err(self.error(message, span))
            }
        }
    }

    /// The first place from `at` on that is no space and no comment.
    fn skipped(&self, mut at: usize) -> usize {
        loop {
            let rest = self.text[at..].trim_start_matches(SPACE);
            at = self.text.len() - rest.len();
            if !rest.starts_with('#') {
                return at;
            }
            at += rest.find(['\r', '\n']).unwrap_or(rest.len());
        }
    }

    fn value(
        &mut self,
        event: Event<'a>,
        span: Span,
        depth: usize,
    ) -> Result<RoleValue, RoleError> {
        self.check_plain(&event, span)?;
        if depth > DEEPEST {
            return Err(too_deep(Some(self.line(span.start.index()))));
        }
        match event {
            Event::Scalar(text, style, ..) => {
                self.ended(span);
                Ok(match style {
                    ScalarStyle::Plain => plain(&text),
                    _ => RoleValue::Text(text.into_owned()),
                })
            }
            Event::SequenceStart(..) => {
                let mut items = Vec::new();
                loop {
                    let (event, span) = self.next()?;
                    if event == Event::SequenceEnd {
                        self.closed(span);
                        return Ok(RoleValue::List(items));
                    }
                    let start = self.byte(span.start.index());
                    items.push(self.value(event, span, depth + 1)?);
                    if depth == 1 {
                        self.items.push(start..self.end.max(start));
                    }
                }
            }
            Event::MappingStart(..) => {
                let mut entries = Vec::new();
                let mut seen = HashSet::new();
                while let Some(key) = self.key(&mut seen)? {
                    let (event, span) = self.next()?;
                    entries.push((key, self.value(event, span, depth + 1)?));
                }
                Ok(RoleValue::Table(entries))
            }
            _ => Err(self.error("a value was expected", span)),
        }
    }

    /// A word was read at `span`, if it is written.
    fn ended(&mut self, span: Span) {
        if !span.is_empty() {
            let end = self.byte(span.end.index());
            let start = self.byte(span.start.index());
            // A block of lines goes up to the next thing that is written.
            let all = self.text[start..end].trim_end_matches(SPACE);
            self.end = start + in_quotes(all).unwrap_or(all.len());
        }
    }

    /// A list or a table ended at `span`. With brackets it is at the last one or, after a last
    /// comma, somewhere from there on.
    fn closed(&mut self, span: Span) {
        let start = self.byte(span.start.index());
        if self.text[start..].starts_with([']', '}', ',']) {
            self.end = start + 1;
        }
    }

    fn not_yaml(&self, error: &ScanError) -> RoleError {
        let message = format!("the header is not YAML: {}", error.info());
        RoleError::at(message, self.line(error.marker().index()))
    }

    fn error(&self, message: impl Into<String>, span: Span) -> RoleError {
        RoleError::at(message, self.line(span.start.index()))
    }

    /// The line of the file that has this character of the header. The one that opens the
    /// header is before it.
    fn line(&self, character: usize) -> usize {
        1 + line_of(self.text.as_bytes(), self.byte(character))
    }

    fn check_plain(&self, event: &Event, span: Span) -> Result<(), RoleError> {
        let (anchor, tag) = match event {
            Event::Alias(_) => (1, &None),
            Event::Scalar(_, _, anchor, tag)
            | Event::SequenceStart(anchor, tag)
            | Event::MappingStart(anchor, tag) => (*anchor, tag),
            _ => return Ok(()),
        };
        if anchor != 0 {
            let message = "has a reference of YAML (& or *), which xmide does not read";
            return Err(self.error(message, span));
        }
        if tag.is_some() {
            let message = "has a tag of YAML (!), which xmide does not read";
            return Err(self.error(message, span));
        }
        Ok(())
    }
}

/// What a value without quotes is, as YAML 1.2 has it.
fn plain(text: &str) -> RoleValue {
    match text {
        "" | "~" | "null" | "Null" | "NULL" => RoleValue::Empty,
        "true" | "True" | "TRUE" => RoleValue::Flag(true),
        "false" | "False" | "FALSE" => RoleValue::Flag(false),
        _ if is_number(text) => RoleValue::Other(text.into()),
        _ => RoleValue::Text(text.into()),
    }
}

fn is_number(text: &str) -> bool {
    let in_base = |start, base| {
        let digits = text.strip_prefix(start);
        digits.is_some_and(|it| !it.is_empty() && it.chars().all(|it| it.is_digit(base)))
    };
    // Rust also takes the words inf and nan.
    let has_only = text
        .chars()
        .all(|it| it.is_ascii_digit() || "+-.eE".contains(it));
    in_base("0x", 16) || in_base("0o", 8) || (has_only && text.parse::<f64>().is_ok())
}
