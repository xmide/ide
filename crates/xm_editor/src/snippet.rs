//! Snippets: a text with places to fill in, in the syntax language servers send (LSP).
//! Pure functions, no GPUI.
//!
//! - `$1`, `${1}`: a *stop*, a place the cursor goes to. Tab goes through them by number,
//!   and `$0` is where it ends; without one that is the end of the text.
//! - `${1:text}`: a stop with a *placeholder*, the text it has until something is written
//!   in its place. It can have stops inside it. The same number again, with nothing of
//!   its own, has the same text: they are written together.
//! - `${1|one,two|}`: a stop with choices. The first is its placeholder; the others are
//!   not offered.
//! - `$NAME`, `${NAME}`, `${NAME:default}`: a variable, replaced by its value, or by the
//!   default if it has none.
//! - `\$`, `\}` and `\\` are those characters, and `\,` and `\|` inside choices.
//!
//! A `$` that begins none of these is a `$`: what is not a snippet is written as it is.
//! The changes some snippets ask for (`${1/find/replace/}`) are not made: the stop or the
//! variable is as without them.

use std::collections::HashMap;
use std::ops::Range;

/// A snippet as it is written into a text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snippet {
    pub text: String,
    /// The stops in the order Tab goes through them, the last being where it ends. Each
    /// has the places of `text` that are written together, in the order of the text.
    pub stops: Vec<Vec<Range<usize>>>,
}

/// What a snippet is made of.
#[derive(Debug)]
enum Part {
    Text(String),
    /// A stop and its placeholder, if it has one of its own.
    Stop(u32, Option<Vec<Part>>),
}

/// Reads `source`. `variable` gives the value of a variable, or `None` if it has none.
pub fn parse(source: &str, variable: &dyn Fn(&str) -> Option<String>) -> Snippet {
    let mut reader = Reader {
        rest: source,
        variable,
    };
    let parts = reader.parts(false);
    // The placeholder of each number: the first that is given.
    let mut placeholders = HashMap::new();
    collect(&parts, &mut placeholders);
    let mut snippet = Snippet::default();
    let mut found = Vec::new();
    write(&parts, &placeholders, &mut snippet.text, &mut found);
    // By number, with 0 last, which is at the end of the text if it is nowhere.
    if !found.iter().any(|(number, _)| *number == 0) {
        found.push((0, snippet.text.len()..snippet.text.len()));
    }
    let mut numbers: Vec<u32> = found.iter().map(|(number, _)| *number).collect();
    numbers.sort_unstable_by_key(|number| (*number == 0, *number));
    numbers.dedup();
    for number in numbers {
        let of_number = found.iter().filter(|(it, _)| *it == number);
        let mut places: Vec<_> = of_number.map(|(_, place)| place.clone()).collect();
        places.sort_by_key(|place| (place.start, place.end));
        snippet.stops.push(places);
    }
    snippet
}

fn collect(parts: &[Part], placeholders: &mut HashMap<u32, String>) {
    for part in parts {
        if let Part::Stop(number, Some(inside)) = part {
            collect(inside, placeholders);
            if !placeholders.contains_key(number) {
                let mut text = String::new();
                write(inside, &HashMap::new(), &mut text, &mut Vec::new());
                placeholders.insert(*number, text);
            }
        }
    }
}

fn write(
    parts: &[Part],
    placeholders: &HashMap<u32, String>,
    text: &mut String,
    found: &mut Vec<(u32, Range<usize>)>,
) {
    for part in parts {
        match part {
            Part::Text(it) => text.push_str(it),
            Part::Stop(number, inside) => {
                let start = text.len();
                match inside {
                    Some(inside) => write(inside, placeholders, text, found),
                    None => text.push_str(placeholders.get(number).map_or("", |it| it)),
                }
                found.push((*number, start..text.len()));
            }
        }
    }
}

struct Reader<'a> {
    rest: &'a str,
    variable: &'a dyn Fn(&str) -> Option<String>,
}

impl<'a> Reader<'a> {
    /// Reads to the end, or `inside` braces to the `}` that closes them, which is left.
    fn parts(&mut self, inside: bool) -> Vec<Part> {
        let mut parts = Vec::new();
        let mut text = String::new();
        while let Some(next) = self.rest.chars().next() {
            if inside && next == '}' {
                break;
            }
            if next == '\\' {
                let escaped = self.rest[1..].chars().next();
                if let Some(escaped @ ('$' | '}' | '\\')) = escaped {
                    text.push(escaped);
                    self.rest = &self.rest[2..];
                    continue;
                }
            }
            if next == '$' {
                let before = self.rest;
                self.rest = &self.rest[1..];
                if let Some(part) = self.dollar() {
                    if !text.is_empty() {
                        parts.push(Part::Text(std::mem::take(&mut text)));
                    }
                    parts.push(part);
                    continue;
                }
                self.rest = before;
            }
            text.push(next);
            self.rest = &self.rest[next.len_utf8()..];
        }
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
        parts
    }

    /// What begins after a `$`, or `None`, with nothing read, if it begins nothing.
    fn dollar(&mut self) -> Option<Part> {
        let before = self.rest;
        let part = self.after_dollar();
        if part.is_none() {
            self.rest = before;
        }
        part
    }

    fn after_dollar(&mut self) -> Option<Part> {
        if let Some(number) = self.number() {
            return Some(Part::Stop(number, None));
        }
        if let Some(name) = self.name() {
            return Some(Part::Text((self.variable)(name).unwrap_or_default()));
        }
        self.rest = self.rest.strip_prefix('{')?;
        if let Some(number) = self.number() {
            let inside = match self.rest.chars().next()? {
                ':' => {
                    self.rest = &self.rest[1..];
                    Some(self.parts(true))
                }
                '|' => {
                    self.rest = &self.rest[1..];
                    Some(vec![Part::Text(self.first_choice()?)])
                }
                '/' => {
                    self.skip_change()?;
                    None
                }
                _ => None,
            };
            self.rest = self.rest.strip_prefix('}')?;
            return Some(Part::Stop(number, inside));
        }
        let name = self.name()?;
        let value = (self.variable)(name);
        let default = match self.rest.chars().next()? {
            ':' => {
                self.rest = &self.rest[1..];
                Some(self.parts(true))
            }
            '/' => {
                self.skip_change()?;
                None
            }
            _ => None,
        };
        self.rest = self.rest.strip_prefix('}')?;
        match (value, default) {
            (Some(value), _) => Some(Part::Text(value)),
            // Its stops are stops as any other.
            (None, Some(mut default)) if default.len() == 1 => default.pop(),
            (None, Some(default)) => {
                let mut text = String::new();
                write(&default, &HashMap::new(), &mut text, &mut Vec::new());
                Some(Part::Text(text))
            }
            (None, None) => Some(Part::Text(String::new())),
        }
    }

    fn number(&mut self) -> Option<u32> {
        let digits = self.rest.len()
            - self
                .rest
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .len();
        let number = self.rest[..digits].parse().ok()?;
        self.rest = &self.rest[digits..];
        Some(number)
    }

    fn name(&mut self) -> Option<&'a str> {
        let all: &'a str = self.rest;
        let is_start = |c: char| c == '_' || c.is_ascii_alphabetic();
        let first = all.chars().next().filter(|c| is_start(*c))?;
        let rest = &all[first.len_utf8()..];
        let more = rest.len()
            - rest
                .trim_start_matches(|c: char| c == '_' || c.is_ascii_alphanumeric())
                .len();
        let (name, rest) = all.split_at(1 + more);
        self.rest = rest;
        Some(name)
    }

    /// The first of `one,two|`, to after the `|` that ends them.
    fn first_choice(&mut self) -> Option<String> {
        let mut choices = vec![String::new()];
        let mut chars = self.rest.char_indices();
        while let Some((at, c)) = chars.next() {
            match c {
                '\\' => choices.last_mut()?.push(chars.next()?.1),
                ',' => choices.push(String::new()),
                '|' => {
                    self.rest = &self.rest[at + 1..];
                    return choices.into_iter().next();
                }
                c => choices.last_mut()?.push(c),
            }
        }
        None
    }

    /// Goes over `/find/replace/options`, to the `}` that is not escaped nor inside a
    /// `${...}` of what replaces.
    fn skip_change(&mut self) -> Option<()> {
        let mut depth = 0;
        let mut chars = self.rest.char_indices();
        while let Some((at, c)) = chars.next() {
            match c {
                '\\' => drop(chars.next()),
                '{' => depth += 1,
                '}' if depth == 0 => {
                    self.rest = &self.rest[at..];
                    return Some(());
                }
                '}' => depth -= 1,
                _ => {}
            }
        }
        None
    }
}

/// `source` as it is put in a line that begins with `indent`: its lines after the first
/// begin with it too, and each tab they are indented with is `level`, a level of
/// indentation as the file writes it.
pub fn indented(source: &str, indent: &str, level: &str) -> String {
    let mut lines = source.split('\n');
    let mut text = lines.next().unwrap_or_default().to_owned();
    for line in lines {
        let rest = line.trim_start_matches('\t');
        text.push('\n');
        // A line with nothing on it is left empty.
        if !rest.trim_end_matches('\r').is_empty() {
            text.push_str(indent);
            text.push_str(&level.repeat(line.len() - rest.len()));
        }
        text.push_str(rest);
    }
    text
}

#[cfg(test)]
// The places of a stop are a list of ranges, often of one.
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    fn read(source: &str) -> (String, Vec<Vec<Range<usize>>>) {
        let variable = |name: &str| match name {
            "TM_FILENAME" => Some("deck.rs".to_owned()),
            _ => None,
        };
        let snippet = parse(source, &variable);
        (snippet.text, snippet.stops)
    }

    #[test]
    fn stops_are_gone_through_by_number_and_end_at_zero() {
        // Without `$0` it ends at the end of the text.
        assert_eq!(read("plain"), ("plain".into(), vec![vec![5..5]]));
        let (text, stops) = read("for $2 in ${1} {$0}");
        assert_eq!(text, "for  in  {}");
        assert_eq!(stops, [vec![8..8], vec![4..4], vec![10..10]]);
    }

    #[test]
    fn a_placeholder_is_the_text_of_its_stop_and_of_those_with_its_number() {
        let (text, stops) = read("let ${1:name} = $1; ${2:f(${3:x})}");
        assert_eq!(text, "let name = name; f(x)");
        assert_eq!(stops[0], [4..8, 11..15]);
        // One inside another: the outer has the text of both.
        assert_eq!((&stops[1], &stops[2]), (&vec![17..21], &vec![19..20]));
        assert_eq!(stops[3], [21..21]);
        // The first of the choices.
        let (text, stops) = read("${1|pub\\,,priv|} fn");
        assert_eq!((text.as_str(), &stops[0]), ("pub, fn", &vec![0..4]));
    }

    #[test]
    fn variables_have_their_value_or_their_default() {
        assert_eq!(
            read("$TM_FILENAME|${TM_FILENAME}|${TM_FILENAME:x}").0,
            "deck.rs|deck.rs|deck.rs"
        );
        assert_eq!(
            read("[$NONE][${NONE}][${NONE:no ${1:one}}]").0,
            "[][][no one]"
        );
        // A change is not made: the value is as it is.
        assert_eq!(
            read("${TM_FILENAME/(.*)\\..+$/${1:/upcase}/}!").0,
            "deck.rs!"
        );
        assert_eq!(
            read("${1/a/b/g}!"),
            ("!".into(), vec![vec![0..0], vec![1..1]])
        );
    }

    #[test]
    fn what_is_escaped_or_begins_nothing_is_written_as_it_is() {
        assert_eq!(read("\\$1 \\} \\\\ \\n").0, "$1 } \\ \\n");
        assert_eq!(
            read("costs 5$ or $ 5, ${1:open").0,
            "costs 5$ or $ 5, ${1:open"
        );
        assert_eq!(read("${} ${1|a,b} $").0, "${} ${1|a,b} $");
        assert_eq!(read("${1:a\\}b}").0, "a}b");
    }

    #[test]
    fn the_lines_of_a_snippet_are_indented_as_the_line_it_is_put_in() {
        let source = "if $1 {\n\t$0\n\n\t\tdeep\n}";
        assert_eq!(
            indented(source, "  ", "    "),
            "if $1 {\n      $0\n\n          deep\n  }"
        );
        assert_eq!(indented("one\ta", "\t", "  "), "one\ta");
        assert_eq!(indented("a\r\n\tb", "", "\t"), "a\r\n\tb");
    }
}
