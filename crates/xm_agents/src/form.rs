//! A form that an agent asks the user to fill in (`elicitation/create`, in the mode `form`): its
//! fields, and whether what is written in each is what the agent asks for.
//!
//! Nothing of a form is guessed. One with a field of a kind that is not known, or with more than
//! a person can be shown, has no fields and says why ([`Form::cannot`]): it can be refused or
//! put away, and not filled in. What is sent is only made here ([`Form::fill`]), once all of it
//! is right.
//!
//! What the agent gives to check a text with is data: a pattern that is not valid, or that takes
//! much to work with, is not used, and whoever shows the form says so.

use std::collections::BTreeSet;
use std::fmt::{self, Display};

use jiff::{Timestamp, civil::Date};
use regex::{Regex, RegexBuilder};
use serde_json::{Map, Number, Value};
use url::Url;

/// How many fields a form may have, how many choices all its lists together, how long each of its
/// texts may be in letters, and all of it in bytes. A default may be as long as all. All of it is
/// drawn again for each key.
const MOST_FIELDS: usize = 50;
const MOST_CHOICES: usize = 200;
const LONGEST_TEXT: usize = 2000;
const LARGEST: usize = 64 * 1024;
/// How large a pattern may be, as it is written and to work with.
const LONGEST_PATTERN: usize = 500;
const LARGEST_PATTERN: usize = 512 * 1024;

/// What the agent wants to know.
#[derive(Clone, Default)]
pub struct Form {
    pub title: Option<String>,
    pub description: Option<String>,
    /// In the order of the agent.
    pub fields: Vec<Field>,
    /// Why it cannot be filled in, if so. It has no fields then.
    pub cannot: Option<&'static str>,
    size: usize,
}

#[derive(Clone)]
pub struct Field {
    /// What the agent knows it by.
    pub name: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub is_required: bool,
    pub kind: FieldKind,
}

#[derive(Clone)]
pub enum FieldKind {
    Text {
        /// How many letters it has.
        length: Limits<u64>,
        format: Option<Format>,
        pattern: Option<Pattern>,
        default: Option<String>,
    },
    Number {
        limits: Limits<Real>,
        default: Option<Number>,
    },
    Whole {
        limits: Limits<i64>,
        default: Option<i64>,
    },
    YesOrNo {
        default: Option<bool>,
    },
    /// One of these. What is chosen first is its place.
    OneOf {
        choices: Vec<Choice>,
        default: Option<usize>,
    },
    SeveralOf {
        choices: Vec<Choice>,
        count: Limits<u64>,
        default: Vec<usize>,
    },
}

#[derive(Clone)]
pub struct Choice {
    /// What the agent is told.
    pub value: String,
    pub title: Option<String>,
    pub description: Option<String>,
}

/// The least and the most, both of them included.
#[derive(Clone)]
pub struct Limits<T> {
    least: Option<T>,
    most: Option<T>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Format {
    Email,
    Uri,
    Date,
    DateTime,
    /// One that this client does not know, and does not check.
    Other(String),
}

/// What a text has to have in it.
#[derive(Clone)]
pub struct Pattern {
    /// As the agent wrote it.
    pub said: String,
    /// `None` if it cannot be checked here.
    regex: Option<Regex>,
}

/// What the user put in a field.
pub enum Written {
    Text(String),
    /// The places of what is chosen in a list, or of yes (0) or no (1).
    Chosen(Vec<usize>),
}

/// A form that is filled in, and right.
pub struct Filled(pub(crate) Map<String, Value>);

/// What the user wrote is not in what is printed, nor is what the agent wrote for them.
impl fmt::Debug for Form {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Form with {} fields", self.fields.len())
    }
}

impl fmt::Debug for Filled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Filled with {} answers", self.0.len())
    }
}

/// Why a form is not read.
enum Flaw {
    /// It is not what the protocol says.
    Wrong(&'static str),
    /// It cannot be shown.
    Unshown(&'static str),
}

const UNKNOWN_KIND: Flaw = Flaw::Unshown("it has a kind of field that xmide does not know");

impl Form {
    /// Reads what is asked for. The error says what is wrong with it.
    pub(crate) fn read(schema: &Value) -> Result<Self, &'static str> {
        let fields = match &schema["properties"] {
            Value::Object(fields) => fields.clone(),
            Value::Null if schema.is_object() => Map::new(),
            _ => return Err("no requestedSchema with properties"),
        };
        let required = match &schema["required"] {
            Value::Null => &[][..],
            Value::Array(names) if names.iter().all(Value::is_string) => names,
            _ => return Err("what is required is no list of names"),
        };
        let mut form = Self {
            title: title(schema),
            description: text(schema, "description"),
            size: schema.to_string().len(),
            ..Self::default()
        };
        let cannot = |why| {
            Ok(Self {
                cannot: Some(why),
                size: 0,
                ..Self::default()
            })
        };
        if form.size > LARGEST {
            return cannot("it is too long");
        }
        if fields.len() > MOST_FIELDS {
            return cannot("it has too many fields");
        }
        let is_there = |it: &Value| it.as_str().is_some_and(|it| fields.contains_key(it));
        if !required.iter().all(is_there) {
            return cannot("it needs an answer that it has no field for");
        }
        for (name, field) in &fields {
            let is_required = required.iter().any(|it| it == name);
            match Field::read(name, field, is_required) {
                Ok(field) => form.fields.push(field),
                Err(Flaw::Wrong(why)) => return Err(why),
                Err(Flaw::Unshown(why)) => return cannot(why),
            }
        }
        let choices = form.fields.iter().map(|it| it.choices().len());
        if choices.sum::<usize>() > MOST_CHOICES {
            return cannot("it has too much to choose from");
        }
        if form
            .texts()
            .any(|it| it.chars().nth(LONGEST_TEXT).is_some())
        {
            return cannot("it is too long");
        }
        Ok(form)
    }

    /// All that the agent says in it, but for the defaults and the patterns.
    pub fn texts(&self) -> impl Iterator<Item = &str> {
        let its = [&self.title, &self.description].into_iter().flatten();
        its.map(String::as_str)
            .chain(self.fields.iter().flat_map(Field::texts))
    }

    /// What it takes of the size of the conversation while it waits.
    pub(crate) fn size(&self) -> usize {
        self.size
    }

    /// The answer to send, with what is `written` in each field, in order. If something is not
    /// right, what: for each field, or `None` if it is.
    ///
    /// # Errors
    /// If a field is not right, or the form cannot be filled in.
    pub fn fill(&self, written: &[Written]) -> Result<Filled, Vec<Option<String>>> {
        let checked = self.fields.iter().zip(written);
        let checked: Vec<_> = checked.map(|(field, it)| field.check(it)).collect();
        let is_whole = checked.len() == self.fields.len() && self.cannot.is_none();
        if !is_whole || checked.iter().any(Result::is_err) {
            return Err(checked.into_iter().map(Result::err).collect());
        }
        let answers = self.fields.iter().zip(checked);
        let answers = answers.filter_map(|(field, it)| Some((field.name.clone(), it.ok()??)));
        Ok(Filled(answers.collect()))
    }
}

impl Field {
    fn read(name: &str, said: &Value, is_required: bool) -> Result<Self, Flaw> {
        let default = &said["default"];
        let kind = match said["type"].as_str() {
            Some("string") => match choices(said, "oneOf")? {
                Some(choices) => FieldKind::OneOf {
                    default: choices.iter().position(|it| *default == *it.value),
                    choices,
                },
                None => FieldKind::Text {
                    length: Limits::read(said, ["minLength", "maxLength"], count)?,
                    format: text(said, "format").map(Format::read),
                    pattern: text(said, "pattern").map(Pattern::read),
                    default: default.as_str().map(Into::into),
                },
            },
            Some("number") => FieldKind::Number {
                limits: Limits::read(said, ["minimum", "maximum"], |it| it.as_f64().map(Real))?,
                default: default.as_number().cloned(),
            },
            Some("integer") => FieldKind::Whole {
                limits: Limits::read(said, ["minimum", "maximum"], whole)?,
                default: whole(default),
            },
            Some("boolean") => FieldKind::YesOrNo {
                default: default.as_bool(),
            },
            Some("array") => {
                let items = &said["items"];
                match items["type"].as_str() {
                    None | Some("string") => {}
                    Some(_) => return Err(UNKNOWN_KIND),
                }
                let choices = choices(items, "anyOf")?;
                let choices = choices.ok_or(Flaw::Wrong("a list of the form has no choices"))?;
                let chosen = default.as_array().into_iter().flatten();
                let place = |it: &Value| choices.iter().position(|choice| *it == *choice.value);
                let chosen: BTreeSet<_> = chosen.filter_map(place).collect();
                FieldKind::SeveralOf {
                    default: chosen.into_iter().collect(),
                    count: Limits::read(said, ["minItems", "maxItems"], count)?,
                    choices,
                }
            }
            Some(_) => return Err(UNKNOWN_KIND),
            None if said["type"].is_null() => {
                return Err(Flaw::Wrong("a field of the form has no type"));
            }
            None => return Err(UNKNOWN_KIND),
        };
        Ok(Self {
            name: name.into(),
            title: title(said),
            description: text(said, "description"),
            is_required,
            kind,
        })
    }

    fn texts(&self) -> impl Iterator<Item = &str> {
        let choices = self.choices().iter();
        let choices = choices.flat_map(|it| texts(&it.value, &it.title, &it.description));
        texts(&self.name, &self.title, &self.description).chain(choices)
    }

    /// What there is to choose from, but for yes and no.
    pub fn choices(&self) -> &[Choice] {
        match &self.kind {
            FieldKind::OneOf { choices, .. } | FieldKind::SeveralOf { choices, .. } => choices,
            _ => &[],
        }
    }

    /// What has to be put in it, in the words of xmide.
    pub fn wants(&self) -> String {
        let (what, limits) = match &self.kind {
            FieldKind::Text { length, format, .. } => {
                let what = match format {
                    Some(Format::Email) => "an email address",
                    Some(Format::Uri) => "a whole address, as https://example.com",
                    Some(Format::Date) => "a date, as 2026-12-31",
                    Some(Format::DateTime) => "a date and time, as 2026-12-31T18:30:00Z",
                    Some(Format::Other(_)) => "a text of a kind that xmide does not check",
                    None => "a text",
                };
                (what, length.words(" letters"))
            }
            FieldKind::Number { limits, .. } => ("a number", limits.words("")),
            FieldKind::Whole { limits, .. } => ("a whole number", limits.words("")),
            FieldKind::YesOrNo { .. } => ("yes or no", None),
            FieldKind::OneOf { .. } => ("one of these", None),
            FieldKind::SeveralOf { count, .. } => ("any of these", count.words("")),
        };
        let needed = match self.is_required {
            true => "Needed",
            false => "Not needed",
        };
        let limits = limits.map(|it| format!(", {it}")).unwrap_or_default();
        format!("{needed}: {what}{limits}")
    }

    /// The answer that `written` is: `None` if it is left out. The error says what is wrong
    /// with it, in the words of xmide.
    ///
    /// # Errors
    /// If it is not what the agent asks for.
    pub fn check(&self, written: &Written) -> Result<Option<Value>, String> {
        let nothing = match self.is_required {
            true => Err("This is needed".to_owned()),
            false => Ok(None),
        };
        match (written, &self.kind) {
            (
                Written::Text(text),
                FieldKind::Text {
                    length,
                    format,
                    pattern,
                    default,
                },
            ) => {
                let letters = text.chars().count() as u64;
                let wrong = if let Some(wanted) = length.missed(&letters, " letters") {
                    let has = counted(&letters, " letters");
                    Some(format!("It has {has}. It has to have {wanted}"))
                } else if let Some(wrong) = format.as_ref().and_then(|it| it.wrong(text)) {
                    Some(wrong.into())
                } else {
                    let is_other = pattern.as_ref().is_some_and(|it| !it.fits(text));
                    is_other.then(|| "It does not fit the pattern".into())
                };
                match (wrong, text.is_empty()) {
                    // What the agent proposed was taken away, and that is what it is told.
                    (None, true) if default.is_some() && !self.is_required => {
                        Ok(Some(String::new().into()))
                    }
                    (_, true) => nothing,
                    (Some(wrong), false) => Err(wrong),
                    (None, false) => Ok(Some(text.as_str().into())),
                }
            }
            (Written::Text(text), _) if text.trim().is_empty() => nothing,
            (Written::Text(text), FieldKind::Whole { limits, .. }) => {
                let number = text.trim().parse::<i64>();
                let number = number.map_err(|_| "Write a whole number, as 12")?;
                match limits.missed(&number, "") {
                    Some(wanted) => Err(format!("It has to be {wanted}")),
                    None => Ok(Some(number.into())),
                }
            }
            (Written::Text(text), FieldKind::Number { limits, .. }) => {
                let real = text.trim().parse().ok().filter(|it: &f64| it.is_finite());
                let real = real.ok_or("Write a number, as 1.5")?;
                match limits.missed(&Real(real), "") {
                    Some(wanted) => Err(format!("It has to be {wanted}")),
                    // A whole one as it was written, which the other cannot always be.
                    None => Ok(Some(match text.trim().parse::<i64>() {
                        Ok(whole) => whole.into(),
                        Err(_) => real.into(),
                    })),
                }
            }
            (Written::Chosen(chosen), FieldKind::YesOrNo { .. }) => match chosen[..] {
                [] => nothing,
                [at, ..] => Ok(Some((at == 0).into())),
            },
            (Written::Chosen(chosen), FieldKind::OneOf { choices, .. }) => {
                match chosen.first().and_then(|at| choices.get(*at)) {
                    None => nothing,
                    Some(choice) => Ok(Some(choice.value.as_str().into())),
                }
            }
            (
                Written::Chosen(chosen),
                FieldKind::SeveralOf {
                    choices,
                    count,
                    default,
                },
            ) => {
                let missed = count.missed(&(chosen.len() as u64), "");
                // None of them is an answer too, where one is needed or some were proposed.
                let is_said = self.is_required || (!default.is_empty() && missed.is_none());
                if chosen.is_empty() && !is_said {
                    return nothing;
                }
                if let Some(wanted) = missed {
                    return Err(format!("Choose {wanted}"));
                }
                let chosen = chosen.iter().filter_map(|at| choices.get(*at));
                Ok(Some(chosen.map(|it| it.value.as_str()).collect()))
            }
            _ => Err("This is no answer to it".into()),
        }
    }
}

impl<T: PartialOrd + Display> Limits<T> {
    /// Those that `said` has with these names. `read` gives none for what is no limit.
    fn read(said: &Value, names: [&str; 2], read: fn(&Value) -> Option<T>) -> Result<Self, Flaw> {
        let limit = |name: &str| match &said[name] {
            Value::Null => Ok(None),
            limit => match read(limit) {
                None => Err(Flaw::Wrong("a limit of the form is not one")),
                limit => Ok(limit),
            },
        };
        Ok(Self {
            least: limit(names[0])?,
            most: limit(names[1])?,
        })
    }

    /// They in words, if there are any.
    fn words(&self, of: &str) -> Option<String> {
        match (&self.least, &self.most) {
            (Some(least), Some(most)) if least == most => {
                Some(format!("just {}", counted(least, of)))
            }
            (Some(least), Some(most)) => Some(format!("from {least} to {}", counted(most, of))),
            (Some(least), None) => Some(format!("{} or more", counted(least, of))),
            (None, Some(most)) => Some(format!("{} or less", counted(most, of))),
            (None, None) => None,
        }
    }

    /// They in words, if `it` is not between them.
    fn missed(&self, it: &T, of: &str) -> Option<String> {
        let is_low = self.least.as_ref().is_some_and(|least| it < least);
        let is_high = self.most.as_ref().is_some_and(|most| it > most);
        self.words(of).filter(|_| is_low || is_high)
    }
}

/// So many of what `of` is the word for more than one of: "1 letter".
fn counted(count: &impl Display, of: &str) -> String {
    let count = count.to_string();
    let of = match &*count {
        "1" => of.trim_end_matches('s'),
        _ => of,
    };
    count + of
}

/// A number that may be not whole, in few letters however large it is.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
pub struct Real(f64);

impl Display for Real {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0.abs() {
            0.0 | 1e-6..1e15 => write!(f, "{}", self.0),
            _ => write!(f, "{:e}", self.0),
        }
    }
}

impl Format {
    fn read(name: String) -> Self {
        match name.as_str() {
            "email" => Self::Email,
            "uri" => Self::Uri,
            "date" => Self::Date,
            "date-time" => Self::DateTime,
            _ => Self::Other(name),
        }
    }

    /// What is wrong with `text`, if it is not of this kind.
    fn wrong(&self, text: &str) -> Option<&'static str> {
        let is_one_word = !text.contains(char::is_whitespace);
        let (is_it, wrong) = match self {
            Self::Email => {
                let parts: Vec<_> = text.split('@').collect();
                let is_it =
                    matches!(parts[..], [name, host] if !name.is_empty() && !host.is_empty());
                (is_it && is_one_word, "Write an address, as ana@example.com")
            }
            Self::Uri => (
                is_one_word && Url::parse(text).is_ok(),
                "Write a whole address, as https://example.com",
            ),
            Self::Date => (
                text.len() == 10 && text.parse::<Date>().is_ok(),
                "Write a date that there is, as 2026-12-31",
            ),
            Self::DateTime => (
                // With its place in the world, and without the name of that.
                text.as_bytes().get(10) == Some(&b'T')
                    && !text.contains('[')
                    && text.parse::<Timestamp>().is_ok(),
                "Write a date and time, as 2026-12-31T18:30:00Z",
            ),
            Self::Other(_) => (true, ""),
        };
        (!is_it).then_some(wrong)
    }
}

impl Pattern {
    fn read(said: String) -> Self {
        // It never takes more time than its size and that of the text say: it does not go back.
        let short = Some(&*said).filter(|it| it.len() <= LONGEST_PATTERN);
        let regex = short.and_then(as_ours).and_then(|it| {
            let mut regex = RegexBuilder::new(&it);
            regex.size_limit(LARGEST_PATTERN).build().ok()
        });
        Self { regex, said }
    }

    /// Whether what is written is checked with it.
    pub fn is_checked(&self) -> bool {
        self.regex.is_some()
    }

    fn fits(&self, text: &str) -> bool {
        self.regex.as_ref().is_none_or(|it| it.is_match(text))
    }
}

/// A pattern as JSON has them, which are those of JavaScript, written as the crate `regex` reads
/// them, where the same signs mean something else. `None` if it is not known how.
fn as_ours(said: &str) -> Option<String> {
    let mut ours = String::with_capacity(2 * said.len());
    let (mut in_class, mut before) = (false, ' ');
    let mut letters = said.chars();
    while let Some(it) = letters.next() {
        match it {
            // Letters and digits are those of ASCII.
            '\\' => match letters.next()? {
                'w' => ours.push_str("[0-9A-Za-z_]"),
                'W' => ours.push_str("[^0-9A-Za-z_]"),
                'd' => ours.push_str("[0-9]"),
                'D' => ours.push_str("[^0-9]"),
                other => ours.extend([it, other]),
            },
            '[' | '&' | '~' if in_class => ours.extend(['\\', it]),
            '-' if in_class && before == '-' => return None,
            _ => {
                in_class = it == '[' || (in_class && it != ']');
                ours.push(it);
            }
        }
        before = it;
    }
    Some(ours)
}

/// What there is to choose from in `said`: those with a title, in the list that is `titled`, or
/// else those of `enum`. `None` if there is neither.
fn choices(said: &Value, titled: &str) -> Result<Option<Vec<Choice>>, Flaw> {
    let read = |it: &Value| {
        // One without a title is only what the agent is told.
        let value = it.as_str().map(Into::into);
        Some(Choice {
            value: value.or_else(|| text(it, "const"))?,
            title: title(it),
            description: text(it, "description"),
        })
    };
    let list = match (&said[titled], &said["enum"]) {
        (Value::Null, Value::Null) => return Ok(None),
        (Value::Null, list) | (list, _) => list.as_array(),
    };
    let choices = list.and_then(|it| it.iter().map(read).collect::<Option<Vec<_>>>());
    match choices.ok_or(Flaw::Wrong("a choice of the form is not one"))? {
        none if none.is_empty() => Err(Flaw::Unshown("it has a list with nothing to choose")),
        choices => Ok(Some(choices)),
    }
}

/// What is said of a field or a choice.
fn texts<'a>(
    name: &'a str,
    title: &'a Option<String>,
    description: &'a Option<String>,
) -> impl Iterator<Item = &'a str> {
    let more = [title, description].into_iter().flatten();
    std::iter::once(name).chain(more.map(String::as_str))
}

fn title(said: &Value) -> Option<String> {
    text(said, "title").filter(|it| !it.trim().is_empty())
}

fn text(said: &Value, name: &str) -> Option<String> {
    said[name].as_str().map(Into::into)
}

/// A whole number, also one that is written as 3.0.
fn whole(said: &Value) -> Option<i64> {
    let is_exact = |it: &f64| it.fract() == 0.0 && it.abs() < 9e15;
    said.as_i64()
        .or_else(|| said.as_f64().filter(is_exact).map(|it| it as i64))
}

fn count(said: &Value) -> Option<u64> {
    whole(said)?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn form(properties: Value, required: Value) -> Form {
        let schema = json!({"type": "object", "properties": properties, "required": required});
        Form::read(&schema).unwrap()
    }

    /// The field that is said so.
    fn field(said: Value) -> Field {
        form(json!({"a": said}), json!(["a"])).fields.remove(0)
    }

    /// The answer, or what is wrong, in JSON.
    fn checked(field: &Field, written: Written) -> Value {
        match field.check(&written) {
            Ok(answer) => answer.unwrap_or_default(),
            Err(wrong) => json!({"wrong": wrong}),
        }
    }

    fn is_right(field: &Field, text: &str) -> bool {
        field.check(&Written::Text(text.into())).is_ok()
    }

    #[test]
    fn numbers_are_checked_and_sent_as_numbers() {
        let whole = field(json!({"type": "integer", "minimum": 1, "maximum": 10.0}));
        assert_eq!(whole.wants(), "Needed: a whole number, from 1 to 10");
        for (text, answer) in [
            (" 10 ", json!(10)),
            ("-3", json!({"wrong": "It has to be from 1 to 10"})),
            ("1.0", json!({"wrong": "Write a whole number, as 12"})),
            (
                "99999999999999999999",
                json!({"wrong": "Write a whole number, as 12"}),
            ),
            ("  ", json!({"wrong": "This is needed"})),
        ] {
            assert_eq!(checked(&whole, Written::Text(text.into())), answer);
        }
        let any = field(json!({"type": "integer"}));
        let largest = i64::MAX.to_string();
        assert_eq!(
            checked(&any, Written::Text(largest)),
            json!(i64::MAX),
            "nothing is lost"
        );
        let real = field(json!({"type": "number", "minimum": -0.5, "maximum": 1e300}));
        assert_eq!(real.wants(), "Needed: a number, from -0.5 to 1e300");
        for (text, answer) in [
            ("-0.5", json!(-0.5)),
            ("9007199254740993", json!(9_007_199_254_740_993_i64)),
            ("1e3", json!(1000.0)),
            ("-1", json!({"wrong": "It has to be from -0.5 to 1e300"})),
            ("1,5", json!({"wrong": "Write a number, as 1.5"})),
            ("inf", json!({"wrong": "Write a number, as 1.5"})),
            ("NaN", json!({"wrong": "Write a number, as 1.5"})),
        ] {
            assert_eq!(checked(&real, Written::Text(text.into())), answer, "{text}");
        }
    }

    #[test]
    fn a_text_has_its_length_its_format_and_its_pattern() {
        let short = field(json!({"type": "string", "minLength": 2, "maxLength": 3}));
        assert_eq!(short.wants(), "Needed: a text, from 2 to 3 letters");
        // Letters, and not bytes.
        assert!(is_right(&short, "\u{f1}\u{1f600}\u{f1}") && !is_right(&short, "abcd"));
        assert!(!is_right(&short, "a"));
        for (limits, wants, wrong) in [
            (json!([1, null]), "1 letter or more", ""),
            (
                json!([null, 1]),
                "1 letter or less",
                "It has 2 letters. It has to have 1 letter or less",
            ),
            (json!([2, 2]), "just 2 letters", ""),
            (
                json!([3, null]),
                "3 letters or more",
                "It has 2 letters. It has to have 3 letters or more",
            ),
        ] {
            let said = json!({"type": "string", "minLength": limits[0], "maxLength": limits[1]});
            let field = field(said);
            assert_eq!(field.wants(), format!("Needed: a text, {wants}"));
            let said = field.check(&Written::Text("ab".into())).err();
            assert_eq!(said.unwrap_or_default(), wrong);
        }
        let one = short.check(&Written::Text("a".into())).unwrap_err();
        assert!(one.starts_with("It has 1 letter. "), "{one}");
        for (format, right, wrong) in [
            (
                "email",
                &["a@b.example"][..],
                &["a", "@b", "a@", "a@b@c", "a b@c"][..],
            ),
            (
                "uri",
                &["https://a.example/b", "mailto:a@b.example"],
                &["a.example", "https://a b", "https://a.example/a b"],
            ),
            (
                "date",
                &["2028-02-29"],
                &["2026-02-29", "20260228", "2026-2-1", "today"],
            ),
            (
                "date-time",
                &["2026-12-31T18:30:00Z", "2026-12-31T18:30:00.5+02:00"],
                &[
                    "2026-12-31",
                    "2026-12-31T18:30:00",
                    "2026-12-31 18:30:00Z",
                    "2026-12-31T25:00:00Z",
                    "2026-12-31T18:30:00Z[UTC]",
                ],
            ),
            ("color", &["what xmide does not know"], &[]),
        ] {
            let field = field(json!({"type": "string", "format": format}));
            for (texts, is) in [(right, true), (wrong, false)] {
                for text in texts {
                    assert_eq!(is_right(&field, text), is, "{format}: {text}");
                }
            }
        }
        let pattern = field(json!({"type": "string", "pattern": "^[a-z]+$"}));
        assert!(is_right(&pattern, "abc") && !is_right(&pattern, "a1"));
        // As in JavaScript, and not as in Rust.
        for (said, right, wrong) in [
            ("^\\w{1,64}$", "a_1", "\u{f1}"),
            ("^[\\w.-]+$", "a-1.b", "a b"),
            ("^[^\\d]$", "\u{663}", "3"),
            ("^\\W\\D$", "\u{f1}\u{663}", "_a"),
            ("^\\D$", "\u{663}", "3"),
            ("^[[a&&b]+$", "[&ab", "c"),
            ("^\\\\w$", "\\w", "\\a"),
        ] {
            let field = field(json!({"type": "string", "pattern": said}));
            assert!(
                is_right(&field, right) && !is_right(&field, wrong),
                "{said}"
            );
        }
        // One that is not needed is left out when it is empty, whatever is asked of it.
        let schema = json!({"a": {"type": "string", "minLength": 2, "pattern": "x"}});
        let left = form(schema, Value::Null).fill(&[Written::Text(String::new())]);
        assert_eq!(left.unwrap().0.len(), 0);
        // But for what the agent proposed and the user took away.
        let proposed = |more: Value| {
            let mut said = json!({"type": "string", "default": "x"});
            said.as_object_mut()
                .unwrap()
                .extend([("minLength".to_owned(), more)]);
            let filled =
                form(json!({"a": said}), Value::Null).fill(&[Written::Text(String::new())]);
            Value::from(filled.unwrap().0)
        };
        assert_eq!(proposed(Value::Null), json!({"a": ""}));
        assert_eq!(proposed(json!(1)), json!({}));
        // Nor is that an answer where one is needed.
        let needed = field(json!({"type": "string", "default": "x"}));
        let empty = checked(&needed, Written::Text(String::new()));
        assert_eq!(empty, json!({"wrong": "This is needed"}));
    }

    #[test]
    fn a_pattern_that_costs_much_or_is_not_valid_is_not_used() {
        let long = "a".repeat(LONGEST_PATTERN + 1);
        let started = std::time::Instant::now();
        for said in [
            "(",
            "(?=a)b",
            "(a)\\1",
            "((\\w{1000}){1000}){1000}",
            "\\s{4000}",
            "[+--]",
            &"(".repeat(400),
            &long,
        ] {
            let field = field(json!({"type": "string", "pattern": said}));
            let FieldKind::Text { pattern, .. } = &field.kind else {
                panic!("no text");
            };
            assert!(!pattern.as_ref().unwrap().is_checked(), "{said}");
            assert!(is_right(&field, "b"));
        }
        // Those that others go back and back in.
        let text = "a".repeat(20_000) + "!";
        for said in ["^(a+)+$", "^(a|a)*$", "(.*a){12}$"] {
            let field = field(json!({"type": "string", "pattern": said}));
            assert!(!is_right(&field, &text), "{said}");
        }
        let took = started.elapsed();
        assert!(took.as_secs() < 5, "{took:?}");
    }

    #[test]
    fn what_is_chosen_is_told_by_its_value() {
        let titled = json!([{"const": "a", "title": "One"}, {"const": "b", "title": "Two"}]);
        let fields = json!({
            "sure": {"type": "boolean", "default": false},
            "one": {"type": "string", "oneOf": titled, "default": "b"},
            "plain": {"type": "string", "enum": ["x", "y"], "default": "z"},
            "some": {"type": "array", "items": {"anyOf": titled}, "default": ["b", 1, "c", "b"],
                "minItems": 1, "maxItems": 1},
            "any": {"type": "array", "items": {"type": "string", "enum": ["x", "y"]}},
        });
        let form = form(fields, json!(["sure", "plain", "any"]));
        // In the order of the agent.
        let names: Vec<_> = form.fields.iter().map(|it| &*it.name).collect();
        assert_eq!(names, ["sure", "one", "plain", "some", "any"]);
        let kinds = [&form.fields[1].kind, &form.fields[2].kind];
        assert!(matches!(
            kinds,
            [
                FieldKind::OneOf {
                    default: Some(1),
                    ..
                },
                FieldKind::OneOf { default: None, .. }
            ]
        ));
        assert!(
            matches!(&form.fields[3].kind, FieldKind::SeveralOf { default, .. } if default[..] == [1])
        );
        let fill = |chosen: [&[usize]; 5]| {
            let written = chosen.map(|it| Written::Chosen(it.to_vec()));
            form.fill(&written).map(|it| Value::from(it.0))
        };
        // None of several is an answer, and nothing said of what is not needed is none.
        assert_eq!(
            fill([&[1], &[], &[0], &[], &[]]).unwrap(),
            json!({"sure": false, "plain": "x", "any": []})
        );
        assert_eq!(
            fill([&[0], &[0], &[1], &[1], &[0, 1]]).unwrap(),
            json!({"sure": true, "one": "a", "plain": "y", "some": ["b"], "any": ["x", "y"]})
        );
        // Nor is none of what was proposed, where none can be said.
        let some = &form.fields[3];
        assert_eq!(some.check(&Written::Chosen(Vec::new())), Ok(None));
        let mut open = some.clone();
        if let FieldKind::SeveralOf { count, .. } = &mut open.kind {
            count.least = None;
        }
        assert_eq!(
            open.check(&Written::Chosen(Vec::new())),
            Ok(Some(json!([])))
        );
        let needed = || Some("This is needed".to_owned());
        assert_eq!(
            fill([&[], &[], &[], &[0, 1], &[]]).unwrap_err(),
            [needed(), None, needed(), Some("Choose just 1".into()), None]
        );
        // Not with less than all of them.
        assert!(form.fill(&[]).is_err());
    }

    #[test]
    fn what_is_no_form_is_refused_and_what_cannot_be_shown_says_why() {
        let read = |properties: Value| Form::read(&json!({"properties": properties}));
        for wrong in [
            json!([]),
            json!({"a": {}}),
            json!({"a": {"type": "string", "enum": [1]}}),
            json!({"a": {"type": "string", "enum": "x"}}),
            json!({"a": {"type": "string", "minLength": "x"}}),
            json!({"a": {"type": "string", "minLength": -1}}),
            json!({"a": {"type": "integer", "minimum": 1.5}}),
            json!({"a": {"type": "array", "items": {"type": "string"}}}),
        ] {
            assert!(read(wrong.clone()).is_err(), "{wrong}");
        }
        assert!(Form::read(&Value::Null).is_err());
        for required in [json!("a"), json!([1]), json!(["a", null])] {
            let schema = json!({"properties": {"a": {"type": "boolean"}}, "required": required});
            assert!(Form::read(&schema).is_err(), "{required}");
        }

        let many = |count: usize| {
            let fields = (0..count).map(|it| (format!("f{it}"), json!({"type": "boolean"})));
            Value::from(fields.collect::<Map<_, _>>())
        };
        let list = |count: usize| json!({"type": "string", "enum": vec!["x"; count]});
        let text = |length| json!({"type": "string", "const": "x", "title": "x".repeat(length)});
        let default = "x".repeat(LARGEST);
        for (fields, why) in [
            (json!({"a": {"type": "_color"}}), "kind"),
            (json!({"a": {"type": ["string", "null"]}}), "kind"),
            (
                json!({"a": {"type": "array", "items": {"type": "integer"}}}),
                "kind",
            ),
            (json!({"a": list(0)}), "nothing to choose"),
            (many(MOST_FIELDS + 1), "many"),
            (json!({"a": list(MOST_CHOICES), "b": list(1)}), "much"),
            (json!({"a": text(LONGEST_TEXT + 1)}), "long"),
            (
                json!({"a": {"type": "string", "enum": ["x".repeat(LONGEST_TEXT + 1)]}}),
                "long",
            ),
            (
                json!({"a": {"type": "string", "oneOf": [text(LONGEST_TEXT + 1)]}}),
                "long",
            ),
            (json!({"a": {"type": "string", "default": default}}), "long"),
        ] {
            let form = read(fields).unwrap();
            assert!(form.cannot.is_some_and(|it| it.contains(why)), "{why}");
            assert!(form.fields.is_empty() && form.fill(&[]).is_err());
        }
        // What waits for the user counts in the size of the conversation, all of it.
        let schema = json!({"properties": {"a": text(LONGEST_TEXT)}});
        assert_eq!(
            Form::read(&schema).unwrap().size(),
            schema.to_string().len()
        );
        // A title of nothing is none, and a number that is not exact is none.
        let said = json!({"a": {"type": "integer", "title": " ", "default": 1e16}});
        let field = read(said).unwrap().fields.remove(0);
        assert!(field.title.is_none());
        assert!(matches!(field.kind, FieldKind::Whole { default: None, .. }));
        let needs = Form::read(&json!({"required": ["a"]})).unwrap();
        assert!(needs.cannot.is_some());
        for fields in [
            many(MOST_FIELDS),
            json!({"a": list(MOST_CHOICES)}),
            json!({"a": text(LONGEST_TEXT)}),
            // One with nothing to say is a question of yes or no.
            json!({}),
        ] {
            assert_eq!(read(fields).unwrap().cannot, None);
        }
    }

    #[test]
    fn what_is_written_is_not_printed() {
        let form = form(
            json!({"a": {"type": "string", "default": "hidden"}}),
            Value::Null,
        );
        let filled = form.fill(&[Written::Text("hidden".into())]).unwrap();
        assert!(!format!("{form:?} {filled:?}").contains("hidden"));
    }
}
