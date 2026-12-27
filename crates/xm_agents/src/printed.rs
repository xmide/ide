//! What a command that an agent runs prints, and how it ended (decision-137).
//!
//! The protocol has only terminals that the client runs, and xmide runs no commands for an agent.
//! So the adapters say what their own commands print in keys of `_meta` of the tool call, if the
//! client says that it takes them (`terminal_output_delta`, in `greeting.rs`). The content of the
//! tool names the terminal, and may do so before or after.
//!
//! - `terminal_output_delta`: more of it. `terminal_output`: all of it, in place of what was there.
//! - `terminal_exit`: how it ended, as far as the agent knows.
//!
//! The end is kept, with the codes of a terminal as they came: one can be cut in two.

use serde_json::Value;

use crate::content::{HELD, take, take_text};

/// How much of what a command prints is kept, in bytes, and how much more there may be before it is
/// cut again: what is kept is moved each time.
const MAX_SIZE: usize = 512 * 1024;
const MORE: usize = 64 * 1024;
/// How far a line is looked for to start with, where the text is cut.
const MAX_LINE: usize = 8 * 1024;
/// How many terminals of a tool call are kept. The adapters have one for each.
const MAX_TERMINALS: usize = 16;

/// What a command printed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Printed {
    /// The agent's name for the terminal.
    pub terminal: String,
    /// The end of it, with the codes of a terminal.
    pub text: String,
    /// How many lines before that are not kept, if something is not. The last of them may go on
    /// in the text: with 0 all of it is of one line.
    pub left_out: Option<usize>,
    /// How the command ended, once it did.
    pub ended: Option<Ended>,
    /// Higher each time something is said of it: whether it is the same is seen without its text.
    pub revision: u64,
}

/// How a command ended: nothing is there that the agent does not know.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ended {
    pub code: Option<i64>,
    pub signal: Option<String>,
}

/// Something that is said of a terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrintedUpdate {
    terminal: String,
    said: Said,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Said {
    More(String),
    Whole(String),
    Ended(Ended),
}

impl PrintedUpdate {
    /// Reads what `_meta` of a tool call says of terminals.
    pub(crate) fn read_all(meta: &mut Value) -> Vec<Self> {
        let mut read = |key: &str, said: fn(&mut Value) -> Option<Said>| {
            let mut it = take(meta, key)?;
            Some(Self {
                terminal: take_text(&mut it, "terminal_id")?,
                said: said(&mut it)?,
            })
        };
        let all = [
            read("terminal_output", |it| {
                take_text(it, "data").map(Said::Whole)
            }),
            read("terminal_output_delta", |it| {
                take_text(it, "data").map(Said::More)
            }),
            read("terminal_exit", |it| {
                Some(Said::Ended(Ended {
                    code: it["exit_code"].as_i64(),
                    signal: take_text(it, "signal").filter(|it| !it.is_empty()),
                }))
            }),
        ];
        all.into_iter().flatten().collect()
    }

    /// Whether it is only how a command ended, which is said also when there is no room.
    pub(crate) fn is_end(&self) -> bool {
        matches!(self.said, Said::Ended(_))
    }

    /// What it would add, at most: no more is kept of a text, however long it is.
    pub(crate) fn size(&self) -> usize {
        HELD + self.terminal.len()
            + match &self.said {
                Said::More(text) | Said::Whole(text) => text.len().min(MAX_SIZE + MORE),
                Said::Ended(it) => it.size(),
            }
    }

    /// How much of what is there goes for this, in bytes.
    pub(crate) fn replaces(&self, all: &[Printed]) -> usize {
        let is_it = |it: &&Printed| it.terminal == self.terminal;
        match self.said {
            Said::Whole(_) => all.iter().find(is_it).map_or(0, |it| it.text.len()),
            Said::More(_) | Said::Ended(_) => 0,
        }
    }

    /// Has the terminals of a tool call as this says.
    pub(crate) fn apply(self, all: &mut Vec<Printed>) {
        let at = all.iter().position(|it| it.terminal == self.terminal);
        let at = at.unwrap_or_else(|| {
            all.push(Printed {
                terminal: self.terminal,
                ..Printed::default()
            });
            all.len() - 1
        });
        all[at].revision += 1;
        match self.said {
            Said::More(text) => all[at].add(&text),
            Said::Whole(text) => {
                (all[at].text, all[at].left_out) = (String::new(), None);
                all[at].add(&text);
            }
            // That it is not known takes nothing back.
            Said::Ended(it) if it == Ended::default() && all[at].ended.is_some() => {}
            Said::Ended(it) => all[at].ended = Some(it),
        }
        all.truncate(MAX_TERMINALS);
    }
}

impl Ended {
    fn size(&self) -> usize {
        self.signal.as_ref().map_or(0, String::len)
    }
}

impl Printed {
    fn add(&mut self, text: &str) {
        self.text.push_str(text);
        if self.text.len() <= MAX_SIZE + MORE {
            return;
        }
        let from = self.text.ceil_char_boundary(self.text.len() - MAX_SIZE);
        let near = &self.text[from..self.text.ceil_char_boundary(from + MAX_LINE)];
        // In a line that is very long, not in a code: it would be letters without its start.
        let at = near.find('\n').or_else(|| near.find(' '));
        let from = from + at.map_or(0, |it| it + 1);
        let lines = self.text[..from].matches('\n').count();
        self.left_out = Some(self.left_out.unwrap_or(0) + lines);
        self.text.drain(..from);
        // It has the room of the longest there was, which nobody counts.
        self.text.shrink_to(MAX_SIZE + MORE);
    }

    pub(crate) fn size(&self) -> usize {
        let ended = self.ended.as_ref().map_or(0, Ended::size);
        HELD + self.terminal.len() + self.text.len() + ended
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn apply(all: &mut Vec<Printed>, mut meta: Value) {
        let read = PrintedUpdate::read_all(&mut meta);
        read.into_iter().for_each(|it| it.apply(all));
    }

    fn more(text: &str) -> Value {
        json!({"terminal_output_delta": {"terminal_id": "t", "data": text}})
    }

    #[test]
    fn what_is_printed_grows_or_is_said_whole() {
        let mut all = Vec::new();
        for text in ["a\u{1b}[3", "1mb\r", "\nc"] {
            apply(&mut all, more(text));
        }
        assert_eq!(all[0].text, "a\u{1b}[31mb\r\nc");
        apply(
            &mut all,
            json!({"terminal_output": {"terminal_id": "t", "data": "d"},
                "terminal_exit": {"terminal_id": "t", "exit_code": 2, "signal": null}}),
        );
        apply(&mut all, more("e"));
        // Said again by one that does not know.
        let unknown = json!({"terminal_id": "t", "exit_code": null, "signal": null});
        apply(&mut all, json!({"terminal_exit": unknown}));
        let ended = Ended {
            code: Some(2),
            signal: None,
        };
        let expected = Printed {
            terminal: "t".into(),
            text: "de".into(),
            left_out: None,
            ended: Some(ended),
            revision: 7,
        };
        assert_eq!(all, [expected]);
        // Another terminal has its own, and what says nothing is nothing.
        let killed = json!({"terminal_id": "u", "exit_code": null, "signal": "SIGTERM"});
        apply(&mut all, json!({"terminal_exit": killed}));
        let signal = all[1].ended.as_ref().unwrap().signal.clone();
        assert_eq!(
            (all[0].text.as_str(), signal),
            ("de", Some("SIGTERM".into()))
        );
        for meta in [
            json!(null),
            json!({"terminal_output": "a", "terminal_info": {"terminal_id": "v"}}),
            json!({"terminal_output_delta": {"terminal_id": "t"}, "terminal_exit": {}}),
        ] {
            let before = all.clone();
            apply(&mut all, meta);
            assert_eq!(all, before);
        }
        for id in 0..100 {
            apply(
                &mut all,
                json!({"terminal_exit": {"terminal_id": id.to_string()}}),
            );
        }
        assert_eq!(all.len(), MAX_TERMINALS);
    }

    #[test]
    fn the_end_is_kept_and_what_is_left_out_is_counted() {
        let mut all = Vec::new();
        let line = |it: usize| format!("{it} {}\n", "\u{e9}".repeat(40));
        let count = 20_000;
        let mut cuts = std::collections::BTreeSet::new();
        for it in 0..count {
            apply(&mut all, more(&line(it)));
            cuts.extend(all[0].left_out);
        }
        // What is kept is not moved for each piece.
        assert!((10..=30).contains(&cuts.len()), "{}", cuts.len());
        let printed = &all[0];
        assert!((MAX_SIZE - MAX_LINE..=MAX_SIZE + MORE).contains(&printed.text.len()));
        let left_out = printed.left_out.unwrap();
        assert!(printed.text.starts_with(&line(left_out)));
        assert_eq!(left_out + printed.text.matches('\n').count(), count);
        assert_eq!(printed.size(), HELD + 1 + printed.text.len());

        // One line: it is cut where no code of a terminal is.
        let mut all = Vec::new();
        let coloured = "\u{1b}[31mred\u{1b}[0m ".repeat(100_000);
        apply(&mut all, more(&(coloured + "\n")));
        assert!(all[0].text.starts_with("\u{1b}[31mred") && all[0].text.ends_with(" \n"));
        assert_eq!(all[0].left_out, Some(0));
        // One without a place to cut it, whole or in what is said again.
        let long = "\u{e9}".repeat(MAX_SIZE);
        apply(
            &mut all,
            json!({"terminal_output": {"terminal_id": "t", "data": long}}),
        );
        assert!(all[0].text.len() == MAX_SIZE && all[0].left_out == Some(0));
        assert!(all[0].text.capacity() <= MAX_SIZE + MORE);
        apply(
            &mut all,
            json!({"terminal_output": {"terminal_id": "t", "data": "a"}}),
        );
        assert_eq!((&*all[0].text, all[0].left_out), ("a", None));
    }
}
