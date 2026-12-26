//! Cuts a long text that arrives bit by bit into parts, each read and drawn by itself: when
//! more comes, only the last part is read again, and of those out of view nothing is drawn.
//!
//! A part is cut when the text goes on for longer than [`LONGEST`], and where is looked for in
//! that much of it alone: so it is the same however the text arrives. Where the blocks of a
//! Markdown text start is what its reader says ([`starts`]), the reader the parts are drawn
//! with. The first of these there is:
//!
//! - Where a block starts that is in no other. What is cut there reads as it did whole.
//! - Where an item starts, or a block in one or in a quote, the outermost there is.
//! - At a line of the block of code or the table that goes on for all of it.
//! - At any other line, or where it is long enough.
//!
//! The next part is read with what it needs of what it was cut out of: the line that opens the
//! block of code, or the header of the table ([`Part::before`]), and without what its lines
//! start with because of the items and quotes they are in ([`Part::inside`]).
//!
//! What still reads as something else, all in texts with something of more than some 4 KB:
//! - A link whose address is said in another part, as `[name]: address`.
//! - A list whose numbers do not follow each other in the text, as when all are 1: it goes on
//!   from the one that is written there.
//! - A block of code in an item that is not closed there: it goes on after the item, and can
//!   have a line in it that keeps two lists apart ([`BETWEEN_LISTS`]).
//! - What goes on inside an item or a quote is drawn less far in than it was.
//! - A paragraph, or HTML, of more than 8 KB: a mark that is open at the cut is not closed.
//! - A table whose header has more than 2 KB, whose rows are text from the cut on.
//! - A block of code that is one line of nearly 8 KB: an empty one is after it.

use std::ops::Range;

use xm_markdown::{Start, StartKind, starts};

/// How much is looked at to find where a part ends, in bytes, and the longest there is.
const LONGEST: usize = 8 * 1024;
/// A part is as long as this, if it can end later.
const LONG: usize = 4 * 1024;
/// Nor is it cut before this, unless there is no other place.
const SHORT: usize = 1024;
/// How much of a line says what it is: no mark is longer.
const KNOWN: usize = 256;
/// The address of a link that nothing leads to. It ends a list, and nothing is drawn of it. Its
/// name is one that nobody writes: in brackets in the text it would be drawn as a link.
const BETWEEN_LISTS: &str = "\n[xmide-between-lists]: #\n\n";
/// How much is kept of the line that opens a block of code: its marks and the language.
const OPENING: usize = 64;
/// How long the header of a table can be to be said again.
const HEADER: usize = 2 * 1024;

/// A part of a text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Part {
    pub range: Range<usize>,
    /// What is read before it: the line that opened the block of code it starts inside of, or
    /// the header of the table. Whole lines.
    before: String,
    /// The columns of that table, which are the first cells that are read.
    pub columns: usize,
    /// What its lines start with, up to the first that does not: the spaces and `>` of the
    /// items and quotes it is cut out of. They are not read.
    inside: String,
    /// What is between it and the part before it, when both are copied.
    pub joint: &'static str,
}

/// A line of what is read of a part.
struct Line {
    /// Where it is in what is read.
    at: usize,
    /// Where it starts in the text. `None` for one of [`Part::before`].
    from: Option<usize>,
    /// How much of [`Part::inside`] it started with, which was left out.
    inside: usize,
}

/// `line` without what it starts with of `inside`, and how much of that this is: all, or less
/// for one that is less far in, which is of something around it.
fn without<'a>(line: &'a str, inside: &str) -> (&'a str, usize) {
    let mut rest = line;
    for (at, it) in inside.char_indices() {
        if let Some(after) = rest.strip_prefix(it) {
            rest = after;
            continue;
        }
        if it == ' ' && rest.starts_with('\t') {
            // As far in as the rest of them, more or less.
            return (&rest[1..], inside.len());
        }
        if rest.trim().is_empty() && !inside[at..].contains('>') {
            // An empty line says nothing. One after a quote does.
            return (rest, inside.len());
        }
        // What is left of a quote is read with its marks, if it is all of it.
        return match quote_in(&inside[..at]) {
            Some(quote) => (&line[quote..], quote),
            None => (rest, at),
        };
    }
    (rest, inside.len())
}

/// Where the marks of a quote start in what a line starts with, if there is nothing after them
/// that is of something in the quote.
fn quote_in(leading: &str) -> Option<usize> {
    let start = leading.find('>')?;
    let is_all = leading[start..]
        .split('>')
        .all(|it| it.is_empty() || it == " ");
    let is_first = leading[..start].chars().all(|it| it == ' ');
    (is_all && is_first).then_some(start)
}

/// Whether a line starts an item with a number.
fn is_numbered(line: &str) -> bool {
    let rest = line.trim_start_matches(|it: char| it.is_ascii_digit());
    rest.len() < line.len() && rest.starts_with(['.', ')'])
}

/// `text`, up to `most` bytes of it.
fn up_to(text: &str, most: usize) -> &str {
    let mut end = most.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

impl Part {
    /// What is to be read of `text`, which is the whole.
    pub fn source(&self, text: &str) -> String {
        self.read(&text[self.range.clone()]).0
    }

    /// What is to be read of `its`, the text from where it starts, and the lines of that.
    fn read(&self, its: &str) -> (String, Vec<Line>) {
        let mut source = self.before.clone();
        let mut lines = Vec::new();
        let mut at = 0;
        for line in self.before.split_inclusive('\n') {
            let (from, inside) = (None, self.inside.len());
            lines.push(Line { at, from, inside });
            at += line.len();
        }
        let (mut inside, mut from) = (self.inside.len(), 0);
        for line in its.split_inclusive('\n') {
            let (rest, left_out) = without(line, &self.inside[..inside]);
            if left_out < inside && is_numbered(rest) {
                // Of a list around the one before it, that would go on with the numbers of
                // that: something that is not drawn is between them.
                let (at, from) = (source.len(), None);
                lines.push(Line {
                    at,
                    from,
                    inside: left_out,
                });
                source.push_str(BETWEEN_LISTS);
            }
            inside = left_out;
            lines.push(Line {
                at: source.len(),
                from: Some(self.range.start + from),
                inside,
            });
            source.push_str(rest);
            from += line.len();
        }
        (source, lines)
    }

    /// The part that follows this one, which ends where that starts. There is more of `text`
    /// than a part may have.
    fn next(&self, text: &str) -> Self {
        let start = self.range.start;
        let all = up_to(&text[start..], LONGEST);
        // Without the last line if there is little of it: what it is may be said later in it.
        let whole = all.rfind('\n').map_or("", |end| &all[..=end]);
        let whole = match all.len() - whole.len() >= KNOWN {
            true => all,
            false => whole,
        };
        let (source, lines) = self.read(whole);
        let starts = starts(&source);
        // The line that something is in the first of, if that is a line of this text, and how
        // far from the start of it.
        let line_of = |it: &Start| {
            let line = lines.partition_point(|line| line.at <= it.range.start) - 1;
            (line, it.range.start - lines[line].at)
        };
        let length = |line: &Line| line.from.map_or(0, |from| from - start);

        // How far each line has only what it can start with before something in it. Looked at
        // once: a line can start thousands of quotes.
        let is_leading = |it: char| matches!(it, ' ' | '\t' | '>');
        let leading = lines.iter().map(|line| {
            let its = &source[line.at..];
            its.len() - its.trim_start_matches(is_leading).len()
        });
        let leading: Vec<_> = leading.collect();
        let mut places: Vec<_> = starts.iter().map(|it| (it, line_of(it))).collect();
        places.retain(|(_, (line, column))| {
            length(&lines[*line]) >= SHORT && *column <= leading[*line]
        });
        let outermost = places.iter().map(|it| it.0.depth).min();
        places.retain(|it| Some(it.0.depth) == outermost);
        let first = places.iter().find(|it| length(&lines[it.1.0]) >= LONG);
        if let Some((what, (line, column))) = first.or(places.last()) {
            let (at, from) = (lines[*line].at, lines[*line].from.unwrap_or(start));
            let before = text[..from].lines().next_back();
            let is_apart =
                before.is_none_or(|it| it.chars().all(|it| it.is_whitespace() || it == '>'));
            let joint = match what.kind {
                StartKind::Item if !is_apart => "\n",
                _ => "\n\n",
            };
            let (inside, _) = self.inside_of(&lines[*line], &source[at..at + column]);
            return Self::starting(from, inside, joint);
        }

        // In the block that goes on until the end: at the last line for code, but for a table
        // at the first that is far enough, as each cell is drawn by itself.
        let last = lines.iter().rposition(|it| length(it) >= SHORT);
        let goes_on = starts.iter().rev().find(|it| {
            let reaches = last.is_some_and(|last| it.range.end > lines[last].at);
            reaches && matches!(it.kind, StartKind::Code | StartKind::Table(_))
        });
        if let (Some(last), Some(block)) = (last, goes_on) {
            return self.going_on(block, line_of(block), last, &source, &lines);
        }
        let line = all.rfind('\n').map_or(0, |end| end + 1);
        if line >= SHORT {
            let inside = lines.last().map_or(0, |it| it.inside);
            let inside = self.inside[..inside].to_owned();
            return Self::starting(start + line, inside, "\n");
        }
        Self {
            range: start + all.len()..start + all.len(),
            joint: "",
            // It is still in the block of code, if all this is.
            before: match starts.first() {
                Some(it) if it.kind == StartKind::Code => self.before.clone(),
                _ => String::new(),
            },
            ..Self::default()
        }
    }

    fn starting(at: usize, inside: String, joint: &'static str) -> Self {
        Self {
            range: at..at,
            inside,
            joint,
            ..Self::default()
        }
    }

    /// What the lines start with of something that starts after `leading` in a line, beside
    /// what is left out of it now, and from where on `leading` is read with it: the marks of a
    /// quote are, as they are in each line.
    fn inside_of(&self, line: &Line, leading: &str) -> (String, usize) {
        let from = quote_in(leading).unwrap_or(leading.len());
        let mut inside = self.inside[..line.inside].to_owned();
        // The mark of an item is as wide as what the other lines of it have there.
        let as_spaces = |it| if matches!(it, '>' | '\t') { it } else { ' ' };
        inside.extend(leading[..from].chars().map(as_spaces));
        (inside, from)
    }

    /// The part that starts inside `block`, a block of code or a table, whose first line is
    /// `line` from `column` on, at the line `last` of what is read or before it.
    fn going_on(
        &self,
        block: &Start,
        (line, column): (usize, usize),
        last: usize,
        source: &str,
        lines: &[Line],
    ) -> Self {
        let line_at = |line: usize| {
            let end = lines.get(line + 1).map_or(source.len(), |it| it.at);
            &source[lines[line].at..end]
        };
        let (inside, from) = match lines[line].from {
            Some(_) => self.inside_of(&lines[line], &line_at(line)[..column]),
            None => (self.inside.clone(), 0),
        };
        let opening = &line_at(line)[from..];
        let is_fence = |it: &str| {
            let it = it.trim_start_matches([' ', '>']);
            it.starts_with("```") || it.starts_with("~~~")
        };
        let mut at = last;
        let (mut before, mut columns) = (String::new(), 0);
        if let StartKind::Table(its) = block.kind {
            let is_far = |it: &Line| it.from.is_some_and(|it| it - self.range.start >= LONG);
            at = lines.iter().position(is_far).unwrap_or(last).min(last);
            let second = line_at(line + 1);
            let second = second.get(from..).unwrap_or(second);
            if opening.len() + second.len() <= HEADER {
                (before, columns) = (format!("{opening}{second}"), its);
            }
        } else if is_fence(opening) {
            before = format!("{}\n", up_to(opening.trim_end(), OPENING));
            // The line that closes it is not alone in a part, if there is a line before it to
            // be cut at.
            let length = |line: &Line| line.from.map_or(0, |it| it - self.range.start);
            if is_fence(line_at(at)) && length(&lines[at - 1]) >= SHORT {
                at -= 1;
            }
        }
        Self {
            before,
            columns,
            ..Self::starting(lines[at].from.unwrap_or(self.range.start), inside, "\n")
        }
    }

    /// The part that follows this one in a text that is no Markdown.
    fn next_plain(&self, text: &str) -> Self {
        let start = self.range.start;
        let all = up_to(&text[start..], LONGEST);
        let from = up_to(all, LONG).len();
        let line = all[from..].find('\n').map(|end| from + end + 1);
        let line = line.or_else(|| Some(all[..from].rfind('\n')? + 1));
        match line {
            Some(line) => Self::starting(start + line, String::new(), "\n"),
            None => Self::starting(start + all.len(), String::new(), ""),
        }
    }
}

/// The parts of `text` from where `last` starts: the last one there was when the text was
/// shorter, or a default one at the beginning. There is at least one.
pub(crate) fn cut(text: &str, last: Part, is_markdown: bool) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut part = last;
    while text.len() - part.range.start > LONGEST {
        let mut next = match is_markdown {
            true => part.next(text),
            false => part.next_plain(text),
        };
        // It always goes on, whatever the text is.
        if next.range.start <= part.range.start {
            let end = part.range.start + up_to(&text[part.range.start..], LONGEST).len();
            next = Part::starting(end, String::new(), "");
        }
        part.range.end = next.range.start;
        parts.push(std::mem::replace(&mut part, next));
    }
    part.range.end = text.len();
    parts.push(part);
    parts
}

#[cfg(test)]
mod tests {
    use xm_markdown::Markdown;

    use super::*;

    fn whole(text: &str) -> Vec<Part> {
        cut(text, Part::default(), true)
    }

    /// A text with all that matters to where it is cut.
    fn long() -> String {
        let mut text = String::new();
        for at in 0..60 {
            let line = format!("Line {at} of a text with \u{e9} and `code`.\n");
            text += &format!(
                "## Part {at}\n\n{}\n- one\n\n  more\n\n- two\n\n",
                line.repeat(3)
            );
            if at % 20 == 5 {
                let code = "    let a = 1;\n\nlet b = 2; // ```\n~~~\n".repeat(400);
                text += &format!("````rust,ignore\n{code}`````\n\n");
            }
            if at % 20 == 9 {
                text += &"no end \u{1f469}".repeat(2000);
                text += "\n\n";
            }
        }
        text
    }

    #[test]
    fn a_text_is_cut_the_same_however_it_arrives() {
        let text = long();
        let parts = whole(&text);
        assert!(parts.len() > 15, "{}", parts.len());
        for step in [1000, 4099, 20_000] {
            let mut arrived: Vec<Part> = Vec::new();
            let mut end = 0;
            while end < text.len() {
                end = (end + step).min(text.len());
                let now = up_to(&text, end);
                let last = arrived.pop().unwrap_or_default();
                let more = cut(now, last, true);
                arrived.extend(more);
                assert_eq!(arrived.last().unwrap().range.end, now.len());
            }
            assert_eq!(arrived, parts, "{step}");
        }
    }

    #[test]
    fn the_parts_are_the_whole_text_and_none_is_too_long() {
        for (text, is_markdown) in [(long(), true), (long(), false)] {
            let parts = cut(&text, Part::default(), is_markdown);
            let mut end = 0;
            for part in &parts {
                assert_eq!(part.range.start, end);
                end = part.range.end;
                assert!(part.range.len() <= LONGEST, "{part:?}");
            }
            assert_eq!(end, text.len());
        }
        assert_eq!(whole("").len(), 1);
        assert_eq!(whole("a\n\nb").len(), 1);
    }

    #[test]
    fn a_block_of_code_goes_on_as_code_and_ends_where_it_does() {
        let text = format!("```rust x\n{}```\n\nAfter\n", "let a = 1;\n\n".repeat(1500));
        let parts = whole(&text);
        assert!(parts.len() > 1);
        assert_eq!(parts[0].before, "");
        for part in &parts[1..] {
            assert_eq!(part.before, "```rust x\n");
            assert_eq!(part.joint, "\n");
            let source = part.source(&text);
            assert!(source.starts_with("```rust x\n"));
            assert!(source[10..].trim_start().starts_with("let a = 1;\n"));
        }
        let last = parts.last().unwrap();
        assert!(last.source(&text).ends_with("```\n\nAfter\n"));
    }

    /// What `text` is as it is read whole, and as it is read in its parts: the texts of its
    /// blocks, where a mark that is not read as one stays, with the bullets of its items.
    fn read_both_ways(text: &str, cx: &mut gpui::App) -> (String, String, usize) {
        let read = |source: &str, columns: usize, cx: &mut gpui::App| {
            let read = Markdown::new(source, cx);
            let end = read.end().filter(|end| columns <= end.0);
            end.map_or_else(String::new, |end| read.text_between((columns, 0), end))
        };
        let parts = whole(text);
        let mut joined = String::new();
        for part in &parts {
            joined += part.joint;
            joined += &read(&part.source(text), part.columns, cx);
        }
        (read(text, 0, cx), joined, parts.len())
    }

    #[gpui::test]
    fn a_text_reads_in_its_parts_as_it_does_whole(cx: &mut gpui::TestAppContext) {
        let prose = "Some *words* of an answer.\n\n".repeat(200);
        let code = "let a = 1; // *x*\n";
        let texts = [
            // Fences that a look at each line takes for others.
            format!(
                "Do:\n\n- ```bash\n  ls\n  ```\n\nThen:\n\n{prose}{prose}\n```rust\n{code}```\n\n{prose}"
            ),
            format!("1. ```bash\n   ls\n   ```\n\n{prose}{prose}"),
            format!(
                "```python\ndef f():\n    \"\"\"\n    ```\n    *x*\n    \"\"\"\n```\n\n{prose}{prose}"
            ),
            format!("{prose}~~~~\n```\n~~~\n{}~~~~\n\n{prose}", code.repeat(900)),
            // Tables.
            format!(
                "{prose}| Name | What |\n|---|:-:|\n{}\n{prose}",
                "| a *name* | what it is |\n".repeat(900)
            ),
            format!(
                "> | Name | What |\n> |---|---|\n{}\n{prose}",
                "> | a *name* | what it is |\n".repeat(900)
            ),
            // Lists.
            format!(
                "{prose}{}\nAfter",
                "- item with *words*\n  and more\n".repeat(900)
            ),
            (1..900)
                .map(|at| format!("{at}. An item with *words*\n\n"))
                .collect(),
            // Quotes.
            format!(
                "> ```rust\n{}> ```\n\n{prose}",
                format!("> {code}").repeat(900)
            ),
            format!("{}\n{prose}", "> Some *words*\n>\n".repeat(900)),
        ];
        cx.update(|cx| {
            for text in &texts {
                let (whole, parts, count) = read_both_ways(text, cx);
                assert!(count > 1, "{}", &text[..60]);
                let same = whole.lines().zip(parts.lines()).take_while(|(a, b)| a == b);
                let same = same.count();
                let around = |it: &str| {
                    let lines = it.lines().skip(same.saturating_sub(2)).take(5);
                    lines.map(str::to_owned).collect::<Vec<_>>()
                };
                let (one, other) = (around(&whole), around(&parts));
                assert!(whole == parts, "{one:#?} {other:#?} in {}", &text[..60]);
            }
        });
    }

    #[gpui::test]
    fn what_is_in_an_item_goes_on_as_what_it_is(cx: &mut gpui::TestAppContext) {
        let code = "      let a = 1; // *x*\n".repeat(900);
        let nested = "    - nested *item*\n".repeat(900);
        let table = "   | a *name* | b |\n".repeat(900);
        let texts = [
            (
                format!("1. a\n    - b\n\n      ```rust\n{code}      ```\n\nAfter *it*"),
                900,
                "let a = 1; // *x*",
            ),
            (
                format!("- a\n{nested}- b\n\nAfter *it*"),
                900,
                "\u{2022} nested item",
            ),
            (
                format!("1. a\n\n   | c | d |\n   |---|---|\n{table}\nAfter *it*"),
                900,
                "a name\tb",
            ),
        ];
        cx.update(|cx| {
            for (text, count, line) in &texts {
                let (_, parts, cuts) = read_both_ways(text, cx);
                assert!(cuts > 1);
                let same = parts.lines().filter(|it| it.trim() == *line).count();
                assert_eq!(same, *count, "{line}");
                assert!(parts.ends_with("After it"), "{line}");
            }
        });
    }

    /// Numbers that are the same each time, and look like none in particular.
    struct Random(u64);

    impl Random {
        fn below(&mut self, most: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as usize % most
        }

        fn one_of<'a>(&mut self, all: &[&'a str]) -> &'a str {
            all[self.below(all.len())]
        }
    }

    fn go_on(parts: &[Part], text: &str) {
        let mut end = 0;
        for (at, part) in parts.iter().enumerate() {
            assert_eq!(part.range.start, end);
            assert!(part.range.end > end || at + 1 == parts.len(), "{part:?}");
            assert!(part.range.len() <= LONGEST);
            end = part.range.end;
        }
        assert_eq!(end, text.len());
    }

    #[test]
    fn a_block_of_code_of_one_long_line_is_gone_past() {
        for length in 8150..8200 {
            for after in ["More of it here.\n\n", "After it, some words. "] {
                let line = "x".repeat(length);
                let text = format!("```json\n{line}\n```\nAfter it.\n\n{}", after.repeat(500));
                go_on(&whole(&text), &text);
            }
        }
    }

    #[test]
    fn whatever_the_text_is_each_part_starts_after_the_one_before() {
        let marks = [
            "|",
            "`",
            "```",
            "~~~",
            ">",
            "> ",
            "- ",
            "* ",
            "1. ",
            "#",
            "\n",
            "\n",
            "\n\n",
            "\t",
            "    ",
            "  ",
            " ",
            "a",
            "word ",
            "\u{e9}",
            "\u{1f469}",
            "<div>",
            "<!--",
            "-->",
            "[a]: b",
            "[x](y)",
            "|-|-|\n",
            "|a|b|\n",
            "---\n",
            "===\n",
            "\\",
            "\r\n",
            "&amp;",
        ];
        for seed in 1..200 {
            let mut random = Random(seed * 7919 + 13);
            let few: Vec<_> = (0..2 + random.below(6))
                .map(|_| random.one_of(&marks))
                .collect();
            let mut text = String::new();
            while text.len() < 30_000 {
                let mark = random.one_of(&few);
                let is_long = random.below(40) == 0;
                let times = if is_long {
                    random.below(9000 / mark.len())
                } else {
                    1
                };
                text += &mark.repeat(times);
            }
            let parts = whole(&text);
            go_on(&parts, &text);
            // And they are the same as the text arrives.
            let (mut arrived, mut end) = (Vec::new(), 0);
            while end < text.len() {
                end = (end + 700 + random.below(3000)).min(text.len());
                let last = arrived.pop().unwrap_or_default();
                arrived.extend(cut(up_to(&text, end), last, true));
            }
            assert!(arrived == parts, "{few:?}");
        }
    }

    #[test]
    fn a_line_that_starts_thousands_of_quotes_is_cut_in_time() {
        let text = format!("{}a\n\n", ">".repeat(3000)).repeat(340);
        let started = std::time::Instant::now();
        go_on(&whole(&text), &text);
        // Ten seconds, when each quote looked at all that is before it.
        assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
    }

    #[gpui::test]
    fn what_follows_something_long_in_an_item_is_what_it_was(cx: &mut gpui::TestAppContext) {
        let code = "      let a = 1;\n".repeat(700);
        let text = format!(
            "1. Do\n    - this\n\n      ```rust\n{code}      ```\n    - then *that*\n    - [-] and \
             *that*\n2. Last\n"
        );
        cx.update(|cx| {
            let (_, parts, count) = read_both_ways(&text, cx);
            assert!(count > 1);
            let last: Vec<_> = parts.lines().rev().take(3).map(str::trim).collect();
            assert_eq!(
                last,
                ["2. Last", "\u{2022} [-] and that", "\u{2022} then that"]
            );
        });
    }

    /// A block of a document, with others in it up to some depth.
    fn block(random: &mut Random, depth: usize) -> String {
        let number = random.below(1000);
        let count = [3, 30, 300][random.below(3)];
        // `text` in an item or a quote: what its first line and the others start with.
        let within = |text: &str, first: &str, others: &str| {
            let lines = text.split_inclusive('\n').enumerate();
            let lines = lines.map(|(at, line)| match (at, line) {
                (0, _) => format!("{first}{line}"),
                (_, "\n") => format!("{}\n", others.trim_end()),
                _ => format!("{others}{line}"),
            });
            lines.collect::<String>()
        };
        match random.below(if depth < 3 { 10 } else { 6 }) {
            0 => format!("Words {number} of *some* text with `code`.\n"),
            1 => format!("Words {number} of a text\nin two lines, **b**\nor three.\n"),
            2 => format!("## Title {number}\n"),
            3 => {
                let lines = [
                    "let a = 1;\n",
                    "\n",
                    "    # *no* title\n",
                    "    ```\n",
                    "- x\n",
                ];
                let lines = (0..count).map(|at| lines[(at * 7 + number) % 5]);
                format!("```rust\n{}```\n", lines.collect::<String>())
            }
            4 => {
                let rows = (0..count).map(|at| format!("| r{at} | *what* it is |\n"));
                format!("| A | B |\n|---|---|\n{}", rows.collect::<String>())
            }
            5 => "***\n".into(),
            kind @ 6..=8 => {
                let items = (0..1 + count / 8).map(|at| {
                    let mark = if kind == 6 {
                        format!("{}. ", at + 1)
                    } else {
                        "- ".into()
                    };
                    let mut text = format!("Item {at} {number}\n");
                    if random.below(3) == 0 {
                        text += &format!("\n{}", block(random, depth + 1));
                    }
                    within(&text, &mark, &" ".repeat(mark.len())) + "\n"
                });
                items.collect()
            }
            _ => {
                let blocks = (0..1 + count / 15).map(|_| block(random, depth + 1) + "\n");
                within(&blocks.collect::<String>(), "> ", "> ")
            }
        }
    }

    #[gpui::test]
    fn documents_read_in_their_parts_as_they_do_whole(cx: &mut gpui::TestAppContext) {
        // Without the space, and the numbers of the items, which are those that are written.
        let lines = |text: &str| {
            let lines = text.lines().map(|line| {
                let line: String = line.split_whitespace().collect();
                let rest = line.trim_start_matches(|it: char| it.is_ascii_digit());
                rest.strip_prefix('.').unwrap_or(&line).to_owned()
            });
            lines.filter(|it| !it.is_empty()).collect::<Vec<_>>()
        };
        cx.update(|cx| {
            for seed in 1..80 {
                let mut random = Random(seed * 104_729 + 7);
                let mut text = String::new();
                while text.len() < 30_000 {
                    text += &format!("{}\n", block(&mut random, 0));
                }
                let (whole, parts, _) = read_both_ways(&text, cx);
                let (whole, parts) = (lines(&whole), lines(&parts));
                let other = whole.iter().zip(&parts).position(|(a, b)| a != b);
                let other = other.map(|at| (&whole[at], &parts[at]));
                assert_eq!(other, None, "{seed}");
                assert_eq!(whole.len(), parts.len(), "{seed}");
            }
        });
    }

    #[gpui::test]
    fn the_numbers_of_a_list_are_its_own_after_one_in_it(cx: &mut gpui::TestAppContext) {
        let inner: String = (1..500)
            .map(|at| format!("   {at}. Inner *item*\n"))
            .collect();
        let text = format!("1. One\n{inner}2. Two\n3. Three\n");
        cx.update(|cx| {
            let (_, parts, count) = read_both_ways(&text, cx);
            assert!(count > 1);
            assert!(parts.contains("499. Inner item"), "{parts}");
            assert!(parts.ends_with("2. Two\n3. Three"), "{parts}");
        });
    }

    #[test]
    fn a_text_is_cut_between_paragraphs_that_are_not_in_a_list() {
        let list = "- a\n\n  in it\n\n".repeat(100);
        let text = format!(
            "{}\n{list}\nOut{}",
            "word ".repeat(900),
            " and".repeat(1800)
        );
        let parts = whole(&text);
        let starts = parts.iter().map(|it| &text[it.range.clone()][..3]);
        assert_eq!(starts.collect::<Vec<_>>(), ["wor", "- a", "Out"]);
        assert_eq!(parts[1].joint, "\n\n");
    }
}
