//! Changing the text of a role: a value is put in the place of the one there is, and all the rest
//! stays as it was written.
//!
//! What was made is read again, and has to be the same role but for what was asked. So a text of
//! which this knows too little is not changed wrongly: the user is told to do it in the file.

use std::borrow::Cow;
use std::ops::Range;

use super::{RoleField, RoleFile, RoleFormat, RoleValue, RoleWriteError, header, toml};

/// A mark that some editors write before the text.
const MARK: char = '\u{feff}';

/// Words that some reader of YAML takes for something else than a text.
const WORDS: [&str; 13] = [
    "y", "n", "yes", "no", "on", "off", "true", "false", "null", "nan", "inf", "infinity", "none",
];

impl RoleFile {
    pub(super) fn format(&self) -> RoleFormat {
        match self.body {
            Some(_) => RoleFormat::Markdown,
            None => RoleFormat::Toml,
        }
    }

    /// The same role with other values: those of `fields`, where `None` takes a key out with its
    /// line. A new key goes after the others. A value that is as it was is not written again.
    ///
    /// # Errors
    /// [`RoleWriteError::ByHand`], if it has to be changed in the file.
    pub fn changed(&self, fields: &[(String, Option<RoleValue>)]) -> Result<Self, RoleWriteError> {
        let mut all = fields.iter();
        all.try_fold(self.clone(), |file, (key, value)| {
            file.with(key, value.as_ref())
        })
    }

    /// The same role with other instructions, for a format that has them after the header. Their
    /// lines end as those of the file.
    ///
    /// # Errors
    /// As [`Self::changed`].
    pub fn with_body(&self, body: &str) -> Result<Self, RoleWriteError> {
        let Some(at) = &self.body else {
            return Err(by_hand("it has the instructions in a key"));
        };
        if lines(&self.text[at.clone()], "\n") == lines(body, "\n") {
            return Ok(self.clone());
        }
        let (end, before) = (self.line_end(), &self.text[..at.start]);
        let body = lines(body, end);
        let text = if at.start > 0 {
            // The line that closes the header can be the last one, without an end.
            let end = if before.ends_with('\n') { "" } else { end };
            format!("{before}{end}{body}")
        } else if body.starts_with("---") {
            // It would be read as the header, so there has to be one.
            format!("---{end}---{end}{body}")
        } else {
            body.clone()
        };
        self.checked(text, None, Some(&body))
    }

    fn with(&self, key: &str, value: Option<&RoleValue>) -> Result<Self, RoleWriteError> {
        let mut value = value.cloned();
        let field = self.fields.iter().find(|field| field.key == key);
        if let Some(RoleValue::Text(text)) = &mut value {
            if let Some(RoleValue::Text(its)) = field.map(|field| &field.value)
                && lines(its, "\n") == lines(text, "\n")
            {
                return Ok(self.clone());
            }
            // TOML has the ends of its lines in the text.
            *text = match self.format() {
                RoleFormat::Toml => lines(text, self.line_end()),
                RoleFormat::Markdown => lines(text, "\n"),
            };
        }
        let text = match (field, &mut value) {
            (None, None) => return Ok(self.clone()),
            (Some(field), Some(value)) if field.value == *value => return Ok(self.clone()),
            (None, Some(value)) => self.with_new(key, value)?,
            (Some(field), value) => {
                let place = field.at.clone();
                let at = place.ok_or_else(|| by_hand("its place in the file is not sure"))?;
                match value {
                    Some(value) => {
                        let (written, end) = self.instead(field, &at, value)?;
                        let before = before_value(&self.text[..at.start], &written);
                        format!("{before}{written}{}", &self.text[end..])
                    }
                    None => self.without(field, &at)?,
                }
            }
        };
        self.checked(text, Some((key, value.as_ref())), None)
    }

    /// Reads `text`, which has to be this role but for the key and the body that are given.
    fn checked(
        &self,
        text: String,
        changed: Option<(&str, Option<&RoleValue>)>,
        body: Option<&str>,
    ) -> Result<Self, RoleWriteError> {
        let now = Self::parse(text, self.format()).map_err(|error| by_hand(&error.to_string()))?;
        let others = self
            .fields
            .iter()
            .filter(|it| changed.is_none_or(|(key, _)| it.key != key));
        let mut wanted: Vec<_> = others.map(|it| (&*it.key, &it.value)).collect();
        wanted.extend(changed.and_then(|(key, value)| Some((key, value?))));
        let is_same = now.fields.len() == wanted.len()
            && wanted.iter().all(|(key, it)| now.value(key) == Some(it));
        let plain = |body: Option<&str>| body.map(|it| it.trim_start_matches(MARK).to_owned());
        if is_same && plain(now.body()) == plain(body.or(self.body())) {
            Ok(now)
        } else {
            Err(by_hand("it is written in a way that xmide cannot change"))
        }
    }

    /// How its lines end: as the first one.
    fn line_end(&self) -> &'static str {
        let first = self.text.split_inclusive('\n').next();
        match first.is_some_and(|line| line.ends_with("\r\n")) {
            true => "\r\n",
            false => "\n",
        }
    }

    /// Where the line that has `at` starts, after the mark of the file.
    fn line_start(&self, at: usize) -> usize {
        let mark = self.text.len() - self.text.trim_start_matches(MARK).len();
        let before = self.text[..at].rfind('\n');
        before.map_or(mark, |end| end + 1)
    }

    fn with_new(&self, key: &str, value: &RoleValue) -> Result<String, RoleWriteError> {
        let (format, end, text) = (self.format(), self.line_end(), &self.text);
        let written = written(value, "", format)?;
        if format == RoleFormat::Toml {
            let is_bare = |it: char| it.is_ascii_alphanumeric() || it == '_' || it == '-';
            let key = match !key.is_empty() && key.chars().all(is_bare) {
                true => key.to_owned(),
                false => quoted(key),
            };
            let at = toml::end(text);
            let (before, after) = text.split_at(at);
            let is_ended = before.trim_start_matches(MARK).is_empty() || before.ends_with('\n');
            let start = if is_ended { "" } else { end };
            return Ok(format!("{before}{start}{key} = {written}{end}{after}"));
        }
        let key = match is_plain(key) && !key.contains(' ') {
            true => key.to_owned(),
            false => quoted(key),
        };
        let line = match written.is_empty() {
            true => format!("{key}:{end}"),
            false => format!("{key}: {written}{end}"),
        };
        Ok(match header::find(text).ok().flatten() {
            Some(at) => {
                // All keys start in the same column.
                let first = self.fields.first();
                let indent = first.map_or("", |it| &text[self.line_start(it.start)..it.start]);
                format!("{}{indent}{line}{}", &text[..at.end], &text[at.end..])
            }
            None => {
                let (mark, body) = text.split_at(self.line_start(0));
                format!("{mark}---{end}{line}---{end}{body}")
            }
        })
    }

    /// Without the lines of a key, and with them what is said beside its value.
    fn without(&self, field: &RoleField, at: &Range<usize>) -> Result<String, RoleWriteError> {
        let (text, start) = (&self.text, self.line_start(field.start));
        if !text[start..field.start].trim().is_empty() {
            return Err(by_hand("it is in one line with others"));
        }
        let end = text[at.end..].find('\n');
        let end = end.map_or(text.len(), |end| at.end + end + 1);
        Ok(format!("{}{}", &text[..start], &text[end..]))
    }

    /// What is written for `value` in the place `at` of that of `field`, as that was written, and
    /// where what it replaces ends: after the comment beside the last name, if others come after
    /// that. What is asked for is changed if names in a list go where they are in one text.
    fn instead(
        &self,
        field: &RoleField,
        at: &Range<usize>,
        value: &mut RoleValue,
    ) -> Result<(String, usize), RoleWriteError> {
        let (format, text) = (self.format(), &self.text[at.clone()]);
        let in_place = |written: String| (written, at.end);
        let lost = || by_hand("it has comments, which would be lost or be beside something else");
        let RoleValue::List(old) = &field.value else {
            if let (RoleValue::List(new), RoleValue::Text(_)) = (&*value, &field.value)
                && let Some(names) = in_one_text(new)
            {
                *value = RoleValue::Text(names);
            }
            return match has_comment(&field.value, text, format) {
                true => Err(lost()),
                false => written(value, text, format).map(in_place),
            };
        };
        let items = &field.items;
        let new = match &*value {
            RoleValue::List(new) if items.len() == old.len() => &**new,
            _ => &[],
        };
        let (Some(first), Some(last)) = (items.first(), items.last()) else {
            // It has nothing, or something without a place.
            return match old.is_empty() && !text.contains('#') {
                true => written(value, "", format).map(in_place),
                false => Err(by_hand("its list has more than names")),
            };
        };
        let (head, mut tail) = (
            &self.text[at.start..first.start],
            self.text[last.end..at.end].to_owned(),
        );
        let between = items.windows(2);
        let gaps: Vec<&str> = between
            .map(|it| &self.text[it[0].end..it[1].start])
            .collect();
        let is_in_brackets = head.starts_with('[');
        // One in a line of its own over the first name can be said of it, and one beside the key or
        // the bracket is of the list.
        let mut above = self.text[field.start..first.start].lines().skip(1);
        let is_above = above.any(|line| line.trim_start().starts_with('#'));
        // What is beside the last name in a list of lines is said of it.
        let rest = self.text[at.end..].lines().next().unwrap_or_default();
        let beside = if is_in_brackets { &*tail } else { rest };

        // Each name that stays is written as it was, with what is between it and the next.
        let mut left: Vec<Option<&RoleValue>> = old.iter().map(Some).collect();
        let places: Vec<Option<usize>> = new
            .iter()
            .map(|it| {
                let place = left.iter().position(|old| *old == Some(it))?;
                left[place] = None;
                Some(place)
            })
            .collect();
        let is_kept = |gap: usize| {
            let mut pairs = places.windows(2);
            pairs.any(|it| it[0] == Some(gap) && it[1] == Some(gap + 1))
        };
        let mut gone = gaps.iter().enumerate().filter(|(gap, _)| !is_kept(*gap));
        let is_first_kept = places.first() == Some(&Some(0));
        // The last name takes what is beside it along, in its line, if others come after it.
        let its_place = places.iter().position(|it| *it == Some(old.len() - 1));
        let is_followed = its_place.is_some_and(|it| it + 1 < places.len());
        let line = beside.find(['\r', '\n']).unwrap_or(beside.len());
        let (its_line, below) = beside.split_at(line);
        let is_moved = is_followed && its_line.contains('#');
        let mut left = left.iter().zip(items);
        if gone.any(|(_, gap)| gap.contains('#'))
            || left.any(|(it, at)| {
                it.is_some_and(|it| has_comment(it, &self.text[at.clone()], format))
            })
            || (!is_first_kept && is_above)
            || (its_place.is_none() && beside.contains('#'))
            || (is_followed && below.contains('#'))
            || (new.is_empty() && head.contains('#'))
        {
            return Err(lost());
        }
        if new.is_empty() {
            return written(value, "", format).map(in_place);
        }
        let mut end = at.end;
        let its_line = its_line.to_owned();
        if is_moved && is_in_brackets {
            tail = below.to_owned();
        } else if is_moved {
            end += line;
        }
        if format == RoleFormat::Markdown && tail.ends_with("\n]") {
            // Read all the same, but no YAML.
            tail.insert(tail.len() - 1, ' ');
        }
        let gap = gaps.iter().find(|gap| !gap.contains('#'));
        let gap = gap.map(|gap| (*gap).to_owned()).unwrap_or_else(|| {
            let indent = &self.text[self.line_start(at.start)..at.start];
            match (is_in_brackets, head.rfind('\n')) {
                (true, Some(line)) => format!(",{}{}", self.line_end(), &head[line + 1..]),
                (true, None) => ", ".to_owned(),
                (false, _) => format!("{}{indent}{head}", self.line_end()),
            }
        });
        // Nothing can come after a comment in its line.
        let next = match (is_in_brackets, gap.rfind('\n')) {
            (false, _) => gap.clone(),
            (true, Some(line)) => format!("{}{}", self.line_end(), &gap[line + 1..]),
            (true, None) => {
                let indent = &self.text[self.line_start(field.start)..field.start];
                format!("{}{indent}  ", self.line_end())
            }
        };
        let has_comma = !is_in_brackets || its_line.trim_start().starts_with(',');
        let after_its = format!("{}{its_line}{next}", if has_comma { "" } else { "," });
        let mut all = head.to_owned();
        for (nth, value) in new.iter().enumerate() {
            all += &match places[nth] {
                Some(place) => self.text[items[place].clone()].to_owned(),
                None => item(value, &self.text[first.clone()], format)?,
            };
            all += match (places[nth], places.get(nth + 1)) {
                (_, None) => &tail,
                (Some(place), _) if is_moved && place == old.len() - 1 => &after_its,
                (Some(place), Some(Some(next))) if *next == place + 1 => gaps[place],
                _ => &gap,
            };
        }
        Ok((all, end))
    }
}

/// What goes before `written`, a value, of the text that is `before` its place: in YAML there has
/// to be space, and what was in lines below the key can come beside it.
fn before_value<'a>(before: &'a str, written: &str) -> Cow<'a, str> {
    if written.is_empty() || written.starts_with("- ") {
        return before.into();
    }
    let key = before.trim_end();
    let is_below = key.ends_with(':') && before[key.len()..].contains('\n');
    let before = if is_below { key } else { before };
    match before.ends_with([':', '\n', '\r']) {
        true => format!("{before} ").into(),
        false => before.into(),
    }
}

pub(super) fn by_hand(why: &str) -> RoleWriteError {
    RoleWriteError::ByHand(why.to_owned())
}

/// `text` with every line ended as `end`.
fn lines(text: &str, end: &str) -> String {
    let text = text.replace("\r\n", "\n");
    match end {
        "\n" => text,
        _ => text.replace('\n', end),
    }
}

/// Whether what is written for `value` may have a comment in it, and not beside it.
fn has_comment(value: &RoleValue, written: &str, format: RoleFormat) -> bool {
    match value {
        RoleValue::List(_) | RoleValue::Table(_) => written.contains('#'),
        // After the mark that opens a block of lines.
        _ => {
            let first = written.lines().next().unwrap_or_default();
            format == RoleFormat::Markdown && first.starts_with(['|', '>']) && first.contains('#')
        }
    }
}

/// Names as some agents have them in one text, if none has a comma. Not if there are none: a text
/// with nothing can be taken for no list, which allows everything.
fn in_one_text(names: &[RoleValue]) -> Option<String> {
    if names.is_empty() {
        return None;
    }
    let names = names.iter().map(|it| match it {
        RoleValue::Text(name) if !name.contains(',') && !name.is_empty() => Some(&**name),
        _ => None,
    });
    let names: Vec<&str> = names.collect::<Option<_>>()?;
    Some(names.join(", "))
}

/// What is written for a value, in quotes as those of `old`, what was there.
fn written(value: &RoleValue, old: &str, format: RoleFormat) -> Result<String, RoleWriteError> {
    let is_toml = format == RoleFormat::Toml;
    Ok(match value {
        RoleValue::Empty if !is_toml => String::new(),
        RoleValue::Empty | RoleValue::Table(_) => {
            return Err(by_hand("it is no text, number or list"));
        }
        RoleValue::Flag(flag) => flag.to_string(),
        RoleValue::Other(other) => other.clone(),
        RoleValue::List(items) => {
            let items = items.iter().map(|it| item(it, "", format));
            format!("[{}]", items.collect::<Result<Vec<_>, _>>()?.join(", "))
        }
        RoleValue::Text(text) => {
            let is_seen = |it: char| it == '\t' || !is_unseen(it);
            let is_block = is_toml && text.contains('\n');
            if is_block {
                let is_seen = lines(text, "\n")
                    .chars()
                    .all(|it| it == '\n' || is_seen(it));
                let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
                let fits = is_seen && !text.contains("'''") && !text.ends_with('\'');
                match old.starts_with("'''") && fits {
                    true => format!("'''{end}{text}'''"),
                    false => format!("\"\"\"{end}{}\"\"\"", in_lines(text)),
                }
            } else if old.starts_with('\'') && !text.contains('\'') && text.chars().all(is_seen) {
                format!("'{text}'")
            } else if !is_toml && !old.starts_with('"') && is_plain(text) {
                text.clone()
            } else {
                quoted(text)
            }
        }
    })
}

/// What is written for a value in a list.
fn item(value: &RoleValue, old: &str, format: RoleFormat) -> Result<String, RoleWriteError> {
    match value {
        RoleValue::Text(text) if format == RoleFormat::Markdown => {
            // In brackets these are something else.
            let is_odd = text.contains([',', '?', '\'', '"', '&', '%', '!', '=']);
            let is_literal = old.starts_with('\'') && !text.contains('\'');
            match is_odd && !is_literal {
                true => Ok(quoted(text)),
                false => written(value, old, format),
            }
        }
        RoleValue::Text(_) | RoleValue::Flag(_) | RoleValue::Other(_) => {
            // Never in several lines.
            match value {
                RoleValue::Text(text) if text.contains('\n') => Ok(quoted(text)),
                _ => written(value, old, format),
            }
        }
        _ => Err(by_hand("its list has more than names")),
    }
}

/// Whether every reader of YAML takes `text`, without quotes, for that text. Fewer than could be:
/// quotes are never wrong.
fn is_plain(text: &str) -> bool {
    let is_easy =
        |it: char| (it.is_alphanumeric() && !is_unseen(it)) || " _-.,/()'\"*+=@!?;&%".contains(it);
    text.starts_with(char::is_alphabetic)
        && !text.ends_with(' ')
        && text.chars().all(is_easy)
        && !WORDS.contains(&&*text.to_lowercase())
}

/// `text` in the quotes that YAML and TOML both have, in one line, with nothing in it that is not
/// seen.
fn quoted(text: &str) -> String {
    let mut all = String::from('"');
    for it in text.chars() {
        match it {
            '"' | '\\' => all.extend(['\\', it]),
            '\n' => all += "\\n",
            '\r' => all += "\\r",
            '\t' => all += "\\t",
            _ => escape(it, &mut all),
        }
    }
    all.push('"');
    all
}

/// What goes between the three quotes of a text of TOML that has several lines.
fn in_lines(text: &str) -> String {
    let mut all = String::new();
    let mut rest = text.chars().peekable();
    while let Some(it) = rest.next() {
        match it {
            '\\' => all += "\\\\",
            // Three of them would end it, and so would one at the end.
            '"' if matches!(rest.peek(), None | Some('"')) => all += "\\\"",
            '\r' if rest.peek() != Some(&'\n') => all += "\\r",
            '\n' | '\r' | '\t' => all.push(it),
            _ => escape(it, &mut all),
        }
    }
    all
}

fn escape(it: char, all: &mut String) {
    // In a word or a sign of several characters these are right.
    let is_joined = matches!(it, '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}');
    match u32::from(it) {
        _ if !is_unseen(it) || is_joined => all.push(it),
        code @ 0..=0xffff => *all += &format!("\\u{code:04X}"),
        code => *all += &format!("\\U{code:08X}"),
    }
}

/// Whether `it` is not seen, or changes how those around it are. As the check of manifests has it
/// (`is_hidden` in `xm_plugin_api`), with the controls and what is no character.
pub(super) fn is_unseen(it: char) -> bool {
    it.is_control()
        || matches!(
            it,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{2800}' | '\u{3164}'
            | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}' | '\u{ffa0}' | '\u{fff9}'..='\u{fffb}' | '\u{fffe}'..='\u{ffff}'
            | '\u{e0000}'..='\u{e0fff}'
        )
}
