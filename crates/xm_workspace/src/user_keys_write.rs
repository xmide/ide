//! Changing the text of the user's file of keys: an entry goes, comes, or has other keys, and
//! all the rest stays as the user wrote it: comments, order, spaces, line endings.

use std::ops::Range;

use toml_edit::{Document, Table};
use xm_actions::{Binding, Unbinding};

use crate::user_keys::{read_binding, read_unbinding};

/// An entry of the file that says something, and where it is in the text.
struct Entry {
    says: Says,
    /// Its lines: the header and what it has. A comment before it is not among them.
    lines: Range<usize>,
    /// The value of `keys`, if it has it.
    keys: Option<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Says {
    Bind(Binding),
    Unbind(Unbinding),
}

/// The entries of `text` that can be read, in their order in it.
fn entries(text: &str) -> Result<Vec<Entry>, String> {
    let reason = |error: toml_edit::TomlError| format!("the file is not TOML: {}", error.message());
    let document = Document::parse(text).map_err(reason)?;
    let mut entries = Vec::new();
    for name in ["bind", "unbind"] {
        let tables = document.get(name).and_then(|it| it.as_array_of_tables());
        for table in tables.into_iter().flatten() {
            let Some(lines) = lines_of(text, table) else {
                continue;
            };
            let Ok(value) = toml::from_str::<toml::Value>(&text[lines.clone()]) else {
                continue;
            };
            let Some(value) = value.get(name).and_then(|it| it.get(0)) else {
                continue;
            };
            let says = match name {
                "bind" => read_binding(value).map(Says::Bind),
                _ => read_unbinding(value).map(Says::Unbind),
            };
            // One that is wrong stays: the user is told of it.
            let Ok(says) = says else { continue };
            entries.push(Entry {
                says,
                lines,
                keys: table.get("keys").and_then(|keys| keys.span()),
            });
        }
    }
    entries.sort_by_key(|entry| entry.lines.start);
    Ok(entries)
}

/// The lines a table is written in.
fn lines_of(text: &str, table: &Table) -> Option<Range<usize>> {
    let header = table.span()?;
    let values = table.iter().filter_map(|(_, value)| value.span());
    let end = values.map(|it| it.end).chain([header.end]).max()?;
    let start = text[..header.start].rfind('\n').map_or(0, |at| at + 1);
    let end = text[end..].find('\n').map_or(text.len(), |at| end + at + 1);
    Some(start..end)
}

/// `text` without the entries that `goes` says, and then with `added` at its end.
///
/// # Errors
/// If the text is not TOML.
pub(crate) fn with_entries(
    text: &str,
    goes: impl Fn(&Says) -> bool,
    added: &[Says],
) -> Result<String, String> {
    let mut left = text.to_owned();
    let gone = entries(text)?.into_iter().filter(|entry| goes(&entry.says));
    // From the end, for the places of the others to be right.
    for Entry { lines, .. } in gone.collect::<Vec<_>>().into_iter().rev() {
        let mut end = lines.end;
        // With an empty line after it, or at the end of the file with the one before.
        let empty = |rest: &str| rest.find('\n').filter(|at| rest[..*at].trim().is_empty());
        if let Some(line) = empty(&left[end..]) {
            end += line + 1;
        }
        left.replace_range(lines.start..end, "");
        if lines.start == left.len() {
            // At the end of the file: without the empty line before it.
            let kept = left.trim_end_matches(['\r', '\n']).len();
            let end = left[kept..]
                .find('\n')
                .map_or(left.len(), |at| kept + at + 1);
            left.truncate(end);
        }
    }
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    for says in added {
        if !left.is_empty() {
            left += if left.ends_with('\n') { "" } else { end };
            left += if left.ends_with("\n\n") || left.ends_with("\n\r\n") {
                ""
            } else {
                end
            };
        }
        left += &written(says).join(end);
        left += end;
    }
    Ok(left)
}

/// `text` with `keys` in place of those of the entry of `binding`, and of any that says the
/// same. `None` if there is none.
///
/// # Errors
/// If the text is not TOML.
pub(crate) fn with_other_keys(
    text: &str,
    binding: &Binding,
    keys: &str,
) -> Result<Option<String>, String> {
    let is_it = |entry: &Entry| matches!(&entry.says, Says::Bind(it) if it == binding);
    let its = entries(text)?.into_iter().filter(is_it);
    let places: Vec<_> = its.filter_map(|entry| entry.keys).collect();
    let mut changed = text.to_owned();
    for place in places.iter().rev() {
        changed.replace_range(place.clone(), &quoted(keys));
    }
    Ok((!places.is_empty()).then_some(changed))
}

fn quoted(text: &str) -> String {
    toml_edit::Value::from(text).to_string()
}

/// The lines of a new entry.
fn written(says: &Says) -> Vec<String> {
    let (name, keys, command, place) = match says {
        Says::Bind(it) => (
            "bind",
            Some(&it.keystrokes),
            Some(&it.action_id),
            it.context.as_ref(),
        ),
        Says::Unbind(it) => (
            "unbind",
            it.keystrokes.as_ref(),
            it.action_id.as_ref(),
            it.context.as_ref(),
        ),
    };
    let values = [("keys", keys), ("command", command), ("when", place)];
    let values = values
        .into_iter()
        .filter_map(|(key, value)| Some((key, value?)));
    let values = values.map(|(key, value)| format!("{key} = {}", quoted(value)));
    std::iter::once(format!("[[{name}]]"))
        .chain(values)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "# My keys.\n\n# The side bar.\n[[bind]]\nkeys = 'cmd-y' # easy\n\
                        command = \"side\"\n\n[[unbind]]\nkeys = \"cmd-b\"\n\n\
                        [[bind]]\ncommand = \"side\"\nkeys = 3\n\n# The last.\n[[bind]]\n\
                        keys = \"cmd-u\"\ncommand = \"up\"\nwhen = \"Editor\"";

    fn bind(keys: &'static str, command: &'static str, place: Option<&'static str>) -> Binding {
        Binding {
            keystrokes: keys.into(),
            action_id: command.into(),
            context: place.map(Into::into),
        }
    }

    #[test]
    fn entries_go_and_come_and_the_rest_stays() {
        let side = |says: &Says| matches!(says, Says::Bind(it) if it.action_id == "side");
        let added = [
            Says::Unbind(Unbinding {
                keystrokes: Some("cmd-k \"".into()),
                action_id: Some("side".into()),
                context: Some("everywhere".into()),
            }),
            Says::Bind(bind("cmd-\\", "split", Some("Editor"))),
        ];
        // The entry that is wrong stays, and so do the comments.
        let text = with_entries(FILE, side, &added).unwrap();
        assert_eq!(
            text,
            "# My keys.\n\n# The side bar.\n[[unbind]]\nkeys = \"cmd-b\"\n\n\
             [[bind]]\ncommand = \"side\"\nkeys = 3\n\n# The last.\n[[bind]]\n\
             keys = \"cmd-u\"\ncommand = \"up\"\nwhen = \"Editor\"\n\n\
             [[unbind]]\nkeys = 'cmd-k \"'\ncommand = \"side\"\nwhen = \"everywhere\"\n\n\
             [[bind]]\nkeys = 'cmd-\\'\ncommand = \"split\"\nwhen = \"Editor\"\n"
        );
        let all = with_entries(FILE, |_| true, &[]).unwrap();
        assert_eq!(
            all,
            "# My keys.\n\n# The side bar.\n[[bind]]\ncommand = \"side\"\nkeys = 3\n\n# The last.\n"
        );
        assert_eq!(with_entries(FILE, |_| false, &[]).unwrap(), FILE);

        let first = with_entries("", |_| true, &added[1..]).unwrap();
        assert_eq!(
            first,
            "[[bind]]\nkeys = 'cmd-\\'\ncommand = \"split\"\nwhen = \"Editor\"\n"
        );
        let dos = with_entries("# Mine\r\n", |_| true, &added[1..]).unwrap();
        assert!(
            dos.starts_with("# Mine\r\n\r\n[[bind]]\r\nkeys ="),
            "{dos:?}"
        );
        assert!(with_entries("[[bind", |_| true, &[]).is_err());
    }

    #[test]
    fn an_entry_has_other_keys_and_all_else_as_it_was() {
        let text = with_other_keys(FILE, &bind("cmd-y", "side", None), "cmd-k cmd-y");
        let expected = FILE.replace("'cmd-y' # easy", "\"cmd-k cmd-y\" # easy");
        assert_eq!(text, Ok(Some(expected)));
        let twice = FILE.replace("cmd-u", "cmd-y").replace("up", "side");
        let twice = twice.replace("\nwhen = \"Editor\"", "");
        let text = with_other_keys(&twice, &bind("cmd-y", "side", None), "cmd-i").unwrap();
        assert_eq!(text.unwrap().matches("cmd-i").count(), 2);
        // Not one with the same keys in another place.
        let other = with_other_keys(FILE, &bind("cmd-u", "up", None), "cmd-i");
        assert_eq!(other, Ok(None));
    }
}
