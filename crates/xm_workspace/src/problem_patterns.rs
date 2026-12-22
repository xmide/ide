//! Reading the problems a program writes in its output.
//!
//! Compilers and linters without a language server only print what they find. How each writes
//! it is known by a plugin, which says it in its manifest (decision-76): one regular
//! expression for each of the lines a problem takes, with named groups for its parts.
//! [`ProblemPatterns`] is a GPUI global with those of all the plugins, and an
//! [`OutputReader`] reads what one program prints with the ones that are for it. What is
//! done with the problems is in `run_problems.rs`.

use std::sync::Arc;

use gpui::Global;
use regex::{Captures, Regex};

use crate::Severity;
use crate::diagnostics::Problem;

/// A line longer than this is not one a person reads: only its start is looked at.
const MAX_LINE: usize = 4096;

/// How some program writes a problem.
#[derive(Debug)]
pub struct ProblemPattern {
    pub owner: String,
    /// The ids of the owner's project kinds in which programs write so.
    pub projects: Vec<String>,
    /// What the problems are said to be found by.
    pub source: String,
    /// How bad one is if its text does not say.
    pub severity: Severity,
    /// An expression for each of the lines of a problem, which follow each other. Their
    /// groups `file`, `line`, `column`, `end_line`, `end_column`, `severity`, `code` and
    /// `message` are its parts.
    pub lines: Vec<Regex>,
    /// Whether the last line can come again, for another problem with the same start.
    pub repeats: bool,
}

/// How the programs of each kind of project write problems, as plugins say.
#[derive(Default)]
pub struct ProblemPatterns(Vec<Arc<ProblemPattern>>);

impl Global for ProblemPatterns {}

impl ProblemPatterns {
    pub fn register(&mut self, pattern: ProblemPattern) {
        self.0.push(Arc::new(pattern));
    }

    /// `owner` says nothing any more, as when a plugin is unloaded.
    pub fn unregister_owner(&mut self, owner: &str) {
        self.0.retain(|it| it.owner != owner);
    }

    pub fn iter(&self) -> impl Iterator<Item = &Arc<ProblemPattern>> {
        self.0.iter()
    }
}

/// A problem as a program wrote it. Lines and characters are from zero.
#[derive(Debug, PartialEq)]
pub(crate) struct Written {
    pub(crate) file: String,
    pub(crate) line: u32,
    /// Without one it is about the whole line.
    pub(crate) column: Option<u32>,
    /// The line and the character after its last one.
    pub(crate) end: Option<(u32, u32)>,
    pub(crate) problem: Problem,
}

/// The parts of a problem read so far.
#[derive(Clone, Default)]
struct Parts([Option<String>; 8]);

const PARTS: [&str; 8] = [
    "file",
    "line",
    "column",
    "end_line",
    "end_column",
    "severity",
    "code",
    "message",
];

impl Parts {
    fn add(&mut self, line: &Captures) {
        for (part, name) in self.0.iter_mut().zip(PARTS) {
            if let Some(found) = line.name(name) {
                *part = Some(found.as_str().trim().to_owned());
            }
        }
    }

    /// The problem they say, if they say one: where it is, and what.
    fn written(self, pattern: &ProblemPattern) -> Option<Written> {
        let [
            file,
            line,
            column,
            end_line,
            end_column,
            severity,
            code,
            message,
        ] = self.0;
        let there = |it: &String| !it.is_empty();
        // Programs count from one.
        let number = |it: Option<String>| Some(it?.parse::<u32>().ok()?.saturating_sub(1));
        let line = number(line)?;
        let end = number(end_column).map(|column| (number(end_line).unwrap_or(line), column));
        let severity = severity.as_deref().and_then(severity_called);
        Some(Written {
            file: file.filter(there)?,
            line,
            column: number(column),
            end,
            problem: Problem {
                severity: severity.unwrap_or(pattern.severity),
                code: code.filter(there),
                ..Problem::error(message.filter(there)?, &pattern.source)
            },
        })
    }
}

/// What programs call how bad a problem is.
fn severity_called(name: &str) -> Option<Severity> {
    let name = name.to_ascii_lowercase();
    let is = |starts: &[&str]| starts.iter().any(|start| name.starts_with(start));
    match name.as_str() {
        "e" | "f" => Some(Severity::Error),
        "w" => Some(Severity::Warning),
        _ if is(&["err", "fatal"]) => Some(Severity::Error),
        _ if is(&["warn"]) => Some(Severity::Warning),
        _ if is(&["info", "note"]) => Some(Severity::Information),
        _ if is(&["hint", "help"]) => Some(Severity::Hint),
        _ => None,
    }
}

/// Where the reading of one pattern is.
struct Reading {
    pattern: Arc<ProblemPattern>,
    /// How many lines of a problem were found, and what they said.
    at: usize,
    parts: Parts,
}

impl Reading {
    fn line(&mut self, line: &str) -> Option<Written> {
        let mut found = self.pattern.lines[self.at].captures(line);
        if found.is_none() && self.at > 0 {
            // It was something else, and this line may start a problem.
            (self.at, self.parts) = (0, Parts::default());
            found = self.pattern.lines[0].captures(line);
        }
        let found = found?;
        if self.at + 1 < self.pattern.lines.len() {
            self.parts.add(&found);
            self.at += 1;
            return None;
        }
        let mut parts = match self.pattern.repeats {
            // What the lines before said is also for the next one.
            true => self.parts.clone(),
            false => {
                self.at = 0;
                std::mem::take(&mut self.parts)
            }
        };
        parts.add(&found);
        parts.written(&self.pattern)
    }
}

/// Reads what one program prints.
#[derive(Default)]
pub(crate) struct OutputReader {
    readings: Vec<Reading>,
    /// The line being printed.
    line: String,
}

impl OutputReader {
    pub(crate) fn new(patterns: impl Iterator<Item = Arc<ProblemPattern>>) -> Self {
        let reading = |pattern| Reading {
            pattern,
            at: 0,
            parts: Parts::default(),
        };
        Self {
            readings: patterns.map(reading).collect(),
            line: String::new(),
        }
    }

    /// The problems whose last line ends in `text`, which goes on where the last one ended.
    pub(crate) fn read(&mut self, text: &str) -> Vec<Written> {
        let mut found = Vec::new();
        if self.readings.is_empty() {
            return found;
        }
        for piece in text.split_inclusive('\n') {
            let room = MAX_LINE.saturating_sub(self.line.len());
            self.line
                .push_str(&piece[..piece.floor_char_boundary(room)]);
            if piece.ends_with('\n') {
                found.extend(self.end_line());
            }
        }
        found
    }

    /// The program ended: so did its last line.
    pub(crate) fn end_line(&mut self) -> Vec<Written> {
        let line = without_colors(self.line.trim_end());
        self.line.clear();
        let readings = self.readings.iter_mut();
        readings.filter_map(|reading| reading.line(&line)).collect()
    }
}

/// `line` without the escape sequences that colour it in a terminal.
fn without_colors(line: &str) -> String {
    let mut pieces = line.split("\u{1b}[");
    let mut plain = pieces.next().unwrap_or_default().to_owned();
    for piece in pieces {
        let end = piece.find(|c: char| ('@'..='~').contains(&c));
        plain.push_str(end.map_or("", |end| &piece[end + 1..]));
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reader(severity: Severity, repeats: bool, lines: &[&str]) -> OutputReader {
        let lines = lines.iter().map(|line| Regex::new(line).unwrap());
        let pattern = ProblemPattern {
            owner: "acme".into(),
            projects: vec!["deck".into()],
            source: "check".into(),
            severity,
            lines: lines.collect(),
            repeats,
        };
        OutputReader::new([Arc::new(pattern)].into_iter())
    }

    /// The place, how bad it is, the code and the message of each.
    fn said(found: Vec<Written>) -> Vec<String> {
        let one = |it: Written| {
            let Problem {
                severity,
                code,
                message,
                ..
            } = it.problem;
            let code = code.unwrap_or_default();
            let place = format!("{}:{}:{:?}", it.file, it.line, it.column);
            format!("{place} {severity:?} {code} {message}")
        };
        found.into_iter().map(one).collect()
    }

    #[test]
    fn a_problem_of_several_lines_is_read_however_its_text_arrives() {
        let lines = [
            r"^(?<severity>error|warning)(\[(?<code>\w+)\])?: (?<message>.+)$",
            r"^ *--> (?<file>.+):(?<line>\d+):(?<column>\d+)$",
        ];
        let text = "   Compiling demo\r\nwarning: unused: é\r\n --> src/a.rs:1:5\r\n  |\r\n\
                    error: not one\nerror[E0308]: \u{1b}[1mmismatched\u{1b}[0m types\n    \
                    --> C:/b.rs:12:9\nerror: no place\n";
        let expected = [
            "src/a.rs:0:Some(4) Warning  unused: é",
            "C:/b.rs:11:Some(8) Error E0308 mismatched types",
        ];
        let mut whole = reader(Severity::Error, false, &lines);
        assert_eq!(said(whole.read(text)), expected);
        let mut pieces = reader(Severity::Error, false, &lines);
        let each = text.chars().flat_map(|c| pieces.read(&c.to_string()));
        assert_eq!(said(each.collect()), expected);
        // The last line may have no end.
        assert!(whole.read("error: late\n --> c.rs:3:1").is_empty());
        assert_eq!(said(whole.end_line()), ["c.rs:2:Some(0) Error  late"]);
    }

    #[test]
    fn the_last_line_can_repeat_and_parts_can_be_missing() {
        let lines = [
            r"^(?<file>/.+)$",
            r"^ +(?<line>\d+)(:(?<column>\d+))? +(?<severity>\w+) +(?<message>.+?)( {2,}(?<code>\S+))?$",
        ];
        let mut listed = reader(Severity::Warning, true, &lines);
        let text = "/a.js\n  1:2  error  Bad  no-bad\n  4  odd  Strange\n\n  5:1  error  Of none\n\
                    /b.js\n  0:0  warning  Early\n";
        let expected = [
            "/a.js:0:Some(1) Error no-bad Bad",
            "/a.js:3:None Warning  Strange",
            "/b.js:0:Some(0) Warning  Early",
        ];
        assert_eq!(said(listed.read(text)), expected);

        let one =
            r"^(?<file>\w+)\((?<line>\d+),(?<column>\d+),(?<end_column>\d+)\): (?<message>.*)$";
        let mut spans = reader(Severity::Hint, false, &[one]);
        let [found] = &spans.read("a(2,3,7): x\na(2,3,7): \n")[..] else {
            panic!("not one");
        };
        assert_eq!((found.column, found.end), (Some(2), Some((1, 6))));
        assert_eq!(found.problem.severity, Severity::Hint);
        assert_eq!(found.problem.source.as_deref(), Some("check"));
        // A line without an end does not grow for ever.
        spans.read(&"é".repeat(MAX_LINE));
        assert!(spans.line.len() <= MAX_LINE);
    }
}
