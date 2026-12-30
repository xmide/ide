//! What must not be read in an error of an agent: the values that it was given with the servers of
//! the user (`user_servers.rs`), as agents like to say what they could not use.
//!
//! A value is found as it is and as JSON writes it, also in JSON that is a text in another one:
//! with any number of `\` before a character, and with `\n` or `\u00e9` for one. Of a value like
//! `Bearer abc` the part after the first word is found alone too, and of any the beginning where the
//! text was cut. What an agent made of a value in another way is not found: another part of it, or
//! how base64 or an address writes it.

use std::collections::BTreeMap;

use serde_json::Value;
use xm_process::rpc::{RequestError, ResponseError};

/// What is there in place of a value.
const HIDDEN: &str = "[hidden]";

/// How many characters a value has that is hidden wherever it is. A shorter one, as the 1 of
/// `DEBUG=1`, is hidden only where it stands alone: it is in half of all words, and says nothing
/// inside them.
const LONG_ENOUGH: usize = 3;

/// How many characters of a value are hidden where the text was cut after them.
const CUT_LENGTH: usize = 4;

const MOST_MARKS: usize = 64;

/// `text` without these values, as an error of an agent is.
pub fn without_secrets<'a>(text: &str, values: impl Iterator<Item = &'a str>) -> String {
    Secrets::default().with(values).hide(text)
}

/// Values to be hidden. Not printed by anything: it has no `Debug`.
#[derive(Default)]
pub(crate) struct Secrets {
    /// By their first character, as there can be hundreds of them and a long text. The longest
    /// first, as one can be in another.
    values: BTreeMap<char, Vec<Vec<char>>>,
}

impl Secrets {
    #[cfg(test)]
    fn new<'a>(values: impl Iterator<Item = &'a str>) -> Self {
        Self::default().with(values)
    }

    /// These and more. All are looked for at once: hidden one set after the other, a short value of
    /// the first can cut a longer one of the next, whose rest nobody would know.
    pub fn with<'a>(&self, values: impl Iterator<Item = &'a str>) -> Self {
        let mut all: Vec<_> = self.values.values().flatten().cloned().collect();
        for value in values {
            // Agents leave out what is around it.
            let value = value.trim();
            let after = value.split_once(char::is_whitespace);
            let after = after.map(|(_, after)| after.trim_start());
            let both = [Some(value), after].into_iter().flatten();
            all.extend(both.map(|it| it.chars().collect::<Vec<_>>()));
        }
        all.sort_by(|one, other| other.len().cmp(&one.len()).then_with(|| one.cmp(other)));
        all.dedup();
        let mut values = BTreeMap::<_, Vec<_>>::new();
        for value in all {
            if let Some(first) = value.first() {
                values.entry(*first).or_default().push(value);
            }
        }
        Self { values }
    }

    /// The answer to a request that they were in, without them if it is an error.
    pub fn hide_in(&self, answer: Result<Value, RequestError>) -> Result<Value, RequestError> {
        answer.map_err(|error| match error {
            RequestError::Response(error) => RequestError::Response(ResponseError {
                code: error.code,
                message: self.hide(&error.message),
                data: error.data.map(|it| self.hide_in_value(it)),
            }),
            RequestError::Closed => RequestError::Closed,
        })
    }

    /// What an agent says when a server did not start, without them: a notice, or a tool call that
    /// failed, which is how Codex says it. Only in the words of these: a value like `text` or an
    /// id would be hidden where it means something else.
    pub fn hide_in_update(&self, update: &mut Value) {
        if self.values.is_empty() {
            return;
        }
        let hide = |text: Option<&mut Value>| {
            if let Some(Value::String(text)) = text {
                *text = self.hide(text);
            }
        };
        let kind = update["sessionUpdate"].as_str().unwrap_or_default();
        let is_call = ["tool_call", "tool_call_update"].contains(&kind);
        if kind == "notice" || is_call && update["status"] == "failed" {
            hide(update.get_mut("title"));
            hide(update.get_mut("description"));
            let content = update.get_mut("content").and_then(Value::as_array_mut);
            for it in content.into_iter().flatten() {
                hide(it.pointer_mut("/content/text"));
            }
        }
    }

    fn hide_in_value(&self, value: Value) -> Value {
        match value {
            Value::Null => Value::Null,
            Value::String(text) => self.hide(&text).into(),
            Value::Array(items) => {
                let items = items.into_iter();
                items.map(|it| self.hide_in_value(it)).collect()
            }
            Value::Object(fields) => {
                let fields = fields.into_iter();
                fields
                    .map(|(name, it)| (self.hide(&name), self.hide_in_value(it)))
                    .collect()
            }
            // An agent may have read `8080` as a number.
            Value::Bool(_) | Value::Number(_) => {
                let text = value.to_string();
                match self.hide(&text) == text {
                    true => value,
                    false => HIDDEN.into(),
                }
            }
        }
    }

    pub fn hide(&self, text: &str) -> String {
        let text: Vec<_> = text.chars().collect();
        let mut clean = String::with_capacity(text.len());
        let mut at = 0;
        while at < text.len() {
            if let Some(end) = self.end_of_hidden(&text, at) {
                clean.push_str(HIDDEN);
                at = end;
            } else {
                // What does not begin with the first `\` of some does not with the others either.
                let next = at + marks_at(&text[at..]).max(1);
                clean.extend(&text[at..next]);
                at = next;
            }
        }
        clean
    }

    /// Where what is hidden from `at` on ends in `text`, if a value begins there: with those that
    /// begin inside it and go on after it.
    fn end_of_hidden(&self, text: &[char], at: usize) -> Option<usize> {
        let mut end = self.end_of_one(text, at)?;
        let mut inside = at + 1;
        while inside < end {
            end = end.max(self.end_of_one(text, inside).unwrap_or(end));
            inside += 1;
        }
        Some(end)
    }

    /// Where the value ends that begins in `text` at `at`, if there is one.
    fn end_of_one(&self, text: &[char], at: usize) -> Option<usize> {
        let end = |values: &Vec<Vec<char>>| values.iter().find_map(|it| end_of(it, text, at));
        match text[at] {
            // Any can come after it.
            '\\' => self.values.values().find_map(end),
            first => self.values.get(&first).and_then(end),
        }
    }

    /// The byte `from` of `text`, or the end of the value that it is in.
    pub fn after_one_at(&self, text: &str, from: usize) -> usize {
        let chars: Vec<_> = text.chars().collect();
        let (mut at, mut byte) = (0, 0);
        while byte < from {
            let end = self.end_of_hidden(&chars, at).unwrap_or(at + 1);
            byte += chars[at..end].iter().map(|it| it.len_utf8()).sum::<usize>();
            at = end;
        }
        byte
    }
}

/// How many `\` there are at the start of `text`. Not more than JSON in JSON six times has: a
/// text of nothing else would be gone through again and again.
fn marks_at(text: &[char]) -> usize {
    let marks = text.iter().take(MOST_MARKS);
    marks.take_while(|it| **it == '\\').count()
}

/// Where `value` ends in `text`, if it is there from `start` on, or where the text was cut in it.
fn end_of(value: &[char], text: &[char], start: usize) -> Option<usize> {
    let mut at = start;
    let mut left = value;
    while !left.is_empty() {
        let Some((size, rest)) = next_of(left, &text[at..]) else {
            let after = &text[at + marks_at(&text[at..])..];
            let is_cut = matches!(after, [] | ['\u{2026}', ..] | ['.', '.', '.', ..]);
            return (is_cut && value.len() - left.len() >= CUT_LENGTH).then_some(at);
        };
        at += size;
        left = rest;
    }
    let is_apart = |it: Option<&char>| it.is_none_or(|it| !it.is_alphanumeric());
    let stands_alone = || is_apart(text[..start].last()) && is_apart(text.get(at));
    (value.len() >= LONG_ENOUGH || stands_alone()).then_some(at)
}

/// How many characters of `text` stand for the first of `value`, or for all the `\` that it begins
/// with, and what comes after it in `value`.
fn next_of<'a>(value: &'a [char], text: &[char]) -> Option<(usize, &'a [char])> {
    let (&wanted, rest) = value.split_first()?;
    let marks = marks_at(text);
    if wanted == '\\' {
        // How many `\` stand for one depends on how often it was written as JSON.
        let more = marks_at(rest);
        return (marks > more).then(|| (marks, &rest[more..]));
    }
    let size = match text.get(marks)? {
        it if *it == wanted => 1,
        it if marks > 0 => escaped(*it, &text[marks..], wanted)?,
        _ => return None,
    };
    Some((marks + size, rest))
}

/// How many characters of `text`, which comes after a `\` and begins with `first`, stand for
/// `wanted`.
fn escaped(first: char, text: &[char], wanted: char) -> Option<usize> {
    let short = match wanted {
        '\n' => 'n',
        '\r' => 'r',
        '\t' => 't',
        '\u{8}' => 'b',
        '\u{c}' => 'f',
        _ => '\0',
    };
    if first == short {
        return Some(1);
    }
    let mut units = [0; 2];
    let mut at = 0;
    for (number, unit) in wanted.encode_utf16(&mut units).iter().enumerate() {
        if number > 0 {
            let marks = marks_at(&text[at..]);
            (marks > 0).then_some(())?;
            at += marks;
        }
        let digits: String = text.get(at + 1..at + 5)?.iter().collect();
        let is_it = text[at] == 'u' && u16::from_str_radix(&digits, 16) == Ok(*unit);
        is_it.then_some(())?;
        at += 5;
    }
    Some(at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hide(values: &[&str], text: &str) -> String {
        Secrets::new(values.iter().copied()).hide(text)
    }

    /// As JSON may write it: only letters of ASCII.
    fn in_ascii(text: &str) -> String {
        let mut all = String::new();
        for it in Value::from(text).to_string().chars() {
            match it.is_ascii() {
                true => all.push(it),
                false => {
                    for unit in it.encode_utf16(&mut [0; 2]) {
                        all += &format!("\\u{unit:04X}");
                    }
                }
            }
        }
        all
    }

    #[test]
    fn a_value_is_hidden_as_it_is_and_as_json_writes_it() {
        for value in [
            "hush-1",
            "a\"b\"c",
            "a\\b",
            "\\\\share\\n",
            "ends\\",
            "\"quoted\"",
            "one\ntwo\tthree\r",
            "\u{8}\u{c}\u{1}x",
            "caf\u{e9} \u{1f600}!",
            "a/b",
        ] {
            let once = Value::from(value).to_string();
            let twice = Value::from(once.clone()).to_string();
            let ascii = in_ascii(value);
            let ascii_twice = in_ascii(&ascii);
            let slashes = once.replace('/', "\\/");
            for written in [value.trim(), &once, &twice, &ascii, &ascii_twice, &slashes] {
                let clean = hide(&[value], &format!("bad: {written}, {written}."));
                let around = clean.replace(HIDDEN, "");
                // What is left is of who wrote it: marks, and the space that is not looked for.
                let rest = around.trim_matches(|it: char| "bad: ,.\\\"rn".contains(it));
                assert_eq!(rest, "", "{written} of {value:?} is {clean}");
                assert_eq!(clean.matches(HIDDEN).count(), 2, "{clean}");
            }
        }
    }

    #[test]
    fn what_comes_after_the_first_word_is_hidden_alone_too() {
        let clean = hide(
            &["Bearer  abc.def"],
            "Bearer  abc.def / bearer abc.def / Bearer x",
        );
        assert_eq!(clean, "[hidden] / bearer [hidden] / Bearer x");
        // The longest first, whatever their order.
        let clean = hide(&["abc", "abcdef", "bc"], "abcdef abc xbcx bc");
        assert_eq!(clean, "[hidden] [hidden] xbcx [hidden]");
    }

    #[test]
    fn a_short_value_is_hidden_only_where_it_stands_alone() {
        let clean = hide(&["1", "on"], "DEBUG=1, port 8001: \"on\" one ion 1");
        assert_eq!(
            clean,
            "DEBUG=[hidden], port 8001: \"[hidden]\" one ion [hidden]"
        );
        assert_eq!(hide(&["abc"], "xabcx"), "x[hidden]x");
        // Nothing is hidden for a value that is not there.
        assert_eq!(hide(&["", "  ", "\n"], "a  b\nc"), "a  b\nc");
    }

    #[test]
    fn the_beginning_of_a_value_is_hidden_where_the_text_was_cut() {
        for (text, clean) in [
            ("bad: hush-hu", "bad: [hidden]"),
            ("hush...", "[hidden]..."),
            ("bad: hush-hu... (23 more)", "bad: [hidden]... (23 more)"),
            ("bad: hush-\u{2026}", "bad: [hidden]\u{2026}"),
            (r#"{"a":"hush-hush\"#, r#"{"a":"[hidden]\"#),
            // Another word, too little of it, and what is only like it.
            ("hush-hum it, hus... hus", "hush-hum it, hus... hus"),
            ("hush. hush, hush.", "hush. hush, hush."),
        ] {
            assert_eq!(hide(&["hush-hush\"1"], text), clean, "{text}");
        }
    }

    #[test]
    fn one_that_goes_on_after_the_end_of_another_is_hidden_whole() {
        let values = ["my-git", "github_pat"];
        assert_eq!(hide(&values, "my-github_pat."), "[hidden].");
        assert_eq!(hide(&values, "my-git my-hub"), "[hidden] my-hub");
        let secrets = Secrets::new(values.into_iter());
        assert_eq!(secrets.after_one_at("my-github_pat.", 7), 13);
    }

    #[test]
    fn what_is_kept_of_a_text_does_not_begin_inside_a_value() {
        let secrets = Secrets::new(["hush\nh\u{e9}sh"].into_iter());
        let text = "\u{e9} hush\nh\u{e9}sh and";
        let (start, end) = (3, 13);
        assert_eq!(&text[start..end], "hush\nh\u{e9}sh");
        for from in [0, 2, start, end, end + 1, text.len()] {
            assert_eq!(secrets.after_one_at(text, from), from);
        }
        for from in [start + 1, start + 5, end - 1] {
            assert_eq!(secrets.after_one_at(text, from), end);
        }
    }

    #[test]
    fn many_values_in_a_long_answer_take_no_time() {
        let values: Vec<_> = (0..600).map(|it| format!("Bearer key-{it}")).collect();
        let values: Vec<_> = values.iter().map(String::as_str).collect();
        let text = "plain \"words\" ".repeat(100_000) + "key-599";
        let started = std::time::Instant::now();
        assert!(hide(&values, &text).ends_with(HIDDEN));
        assert!(started.elapsed().as_secs() < 20);
    }

    #[test]
    fn a_long_answer_of_marks_takes_no_time() {
        let text = format!("{}x hush", "\\".repeat(100_000));
        let started = std::time::Instant::now();
        assert!(hide(&["hush", "\\h"], &text).ends_with(HIDDEN));
        assert!(started.elapsed().as_secs() < 10);
    }

    #[test]
    fn what_is_said_of_a_server_that_did_not_start_is_cleaned_in_its_words_only() {
        let secrets = Secrets::new(["hush", "notice", "text", "failed"].into_iter());
        let said = |update: Value| {
            let mut update = update;
            secrets.hide_in_update(&mut update);
            update
        };
        let notice = json!({"sessionUpdate": "notice", "severity": "error", "title": "no hush",
            "description": "hush, hush"});
        let clean = json!({"sessionUpdate": "notice", "severity": "error", "title": "no [hidden]",
            "description": "[hidden], [hidden]"});
        assert_eq!(said(notice), clean);
        for kind in ["tool_call", "tool_call_update"] {
            let call = |status: &str, word: &str| {
                json!({"sessionUpdate": kind, "toolCallId": "hush", "status": status,
                    "title": word, "content": [{"type": "content",
                        "content": {"type": "text", "text": word}}, {"type": "terminal"}]})
            };
            assert_eq!(said(call("failed", "hush")), call("failed", HIDDEN));
            // What a tool did is what the user is to see.
            let done = call("completed", "hush");
            assert_eq!(said(done.clone()), done);
        }
        let answer = json!({"sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "hush"}});
        assert_eq!(said(answer.clone()), answer);
    }

    #[test]
    fn an_error_is_cleaned_in_all_its_parts() {
        let secrets = Secrets::new(["hush", "8080", "true"].into_iter());
        let answer = |message: &str, data| {
            let message = message.into();
            Err(RequestError::Response(ResponseError {
                code: 8080,
                message,
                data,
            }))
        };
        let data = json!({"env": [{"value": "hush"}], "hush": {"a": 8080, "b": 80801, "c": true},
            "d": false, "e": null, "text": "{\"k\":\"hush\"}"});
        let clean = json!({"env": [{"value": HIDDEN}], HIDDEN: {"a": HIDDEN, "b": HIDDEN,
            "c": HIDDEN}, "d": false, "e": null, "text": "{\"k\":\"[hidden]\"}"});
        assert_eq!(
            secrets.hide_in(answer("no hush", Some(data))),
            answer("no [hidden]", Some(clean))
        );
        assert_eq!(secrets.hide_in(answer("no", None)), answer("no", None));
        let closed = secrets.hide_in(Err(RequestError::Closed));
        assert_eq!(closed, Err(RequestError::Closed));
        // What is no error is what the agent answered.
        assert_eq!(secrets.hide_in(Ok(json!("hush"))), Ok(json!("hush")));
        let nothing = Secrets::default();
        assert_eq!(nothing.hide_in(answer("a", None)), answer("a", None));
    }
}
