//! Changing one value in the text of a settings file. All the rest of the text stays as the
//! user wrote it: comments, order, spaces, line endings.

use std::ops::Range;

use toml_edit::{Array, Document, DocumentMut, Item, TableLike};

use crate::Value;

/// Where a setting is in the text of a file.
struct Found {
    key: Range<usize>,
    value: Range<usize>,
    /// In a table in braces, with others in the same line.
    inline: bool,
}

/// `text` with `value` as that of the setting `key` or, with `None`, without the setting.
///
/// # Errors
/// Why it cannot be done, for the user: the text is not TOML, or has something else there.
pub(crate) fn with_value(text: &str, key: &str, value: Option<&Value>) -> Result<String, String> {
    let wrong = |error: toml_edit::TomlError| format!("the file is not TOML: {}", error.message());
    let document = Document::parse(text).map_err(wrong)?;
    let found = find(document.as_table(), key, false)?;
    let Some(value) = value else {
        return match found {
            None => Ok(text.to_owned()),
            Some(found) if found.inline => edited(text, |table| remove(table, key)),
            Some(found) => {
                let start = text[..found.key.start].rfind('\n').map_or(0, |at| at + 1);
                let rest = &text[found.value.end..];
                let rest = rest.find('\n').map_or("", |at| &rest[at + 1..]);
                Ok(format!("{}{rest}", &text[..start]))
            }
        };
    };
    let value = to_toml(value);
    if let Some(Found { value: old, .. }) = found {
        return Ok(format!("{}{value}{}", &text[..old.start], &text[old.end..]));
    }
    let (group, name) = key.rsplit_once('.').unwrap_or(("", key));
    let first = key.split('.').next().unwrap_or_default();
    let has_group = !group.is_empty() && document.as_table().contains_key(first);
    if has_group || (group.is_empty() && !document.as_table().is_empty()) {
        return edited(text, |table| insert(table, key, value));
    }
    // At the end, not by the library: in a file of only comments it would go before them.
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut text = text.to_owned();
    if !text.is_empty() {
        let is_ended = text.ends_with('\n');
        text += if is_ended { "" } else { end };
        text += end;
    }
    if !group.is_empty() {
        text += &format!("[{group}]{end}");
    }
    Ok(text + &format!("{name} = {value}{end}"))
}

/// The setting `key` of `table`, however its groups are written: as headers, with dots, in
/// braces or in quotes.
fn find(table: &dyn TableLike, key: &str, inline: bool) -> Result<Option<Found>, String> {
    for (name, item) in table.iter() {
        if name == key {
            let place = table.key(name).and_then(|key| key.span()).zip(item.span());
            let place = place.filter(|_| item.is_value());
            let (key, value) = place.ok_or_else(|| format!("the file has '{key}' as a group"))?;
            return Ok(Some(Found { key, value, inline }));
        }
        if let (Some(rest), Some(inner)) = (inside(key, name), item.as_table_like())
            && let Some(found) = find(inner, rest, inline || item.is_inline_table())?
        {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// What is left of `key` in the group `name`, if it is in it.
fn inside<'a>(key: &'a str, name: &str) -> Option<&'a str> {
    key.strip_prefix(name)?.strip_prefix('.')
}

/// The name of the group of `table` that `key` is in, with the rest of the key.
fn group_of<'a>(table: &dyn TableLike, key: &'a str) -> Option<(String, &'a str)> {
    let mut names = table.iter().map(|(name, _)| name);
    names.find_map(|name| Some((name.to_owned(), inside(key, name)?)))
}

/// `text` after a change the library makes, with the line endings it had.
fn edited(
    text: &str,
    change: impl FnOnce(&mut dyn TableLike) -> Result<(), String>,
) -> Result<String, String> {
    let mut document: DocumentMut = text.parse().map_err(|error| format!("{error}"))?;
    change(document.as_table_mut())?;
    let edited = document.to_string();
    Ok(match text.contains("\r\n") {
        true => edited.replace("\r\n", "\n").replace('\n', "\r\n"),
        false => edited,
    })
}

fn insert(table: &mut dyn TableLike, key: &str, mut value: toml_edit::Value) -> Result<(), String> {
    if let Some((name, rest)) = group_of(table, key) {
        let item = table.get_mut(&name);
        // In braces, the space before the closing one is the last value's.
        if let Some(inline) = item.as_deref().and_then(Item::as_inline_table)
            && let Some((_, last)) = inline.iter().last()
            && let Some(space) = last.decor().suffix()
        {
            value.decor_mut().set_suffix(space.clone());
        }
        if let Some(inline) = item.and_then(Item::as_inline_table_mut)
            && let Some((_, last)) = inline.iter_mut().last()
        {
            last.decor_mut().set_suffix("");
        }
        let inner = table.get_mut(&name).and_then(Item::as_table_like_mut);
        let inner = inner.ok_or_else(|| format!("the file has '{name}' as a value"))?;
        return insert(inner, rest, value);
    }
    table.insert(key, Item::Value(value));
    Ok(())
}

fn remove(table: &mut dyn TableLike, key: &str) -> Result<(), String> {
    if table.remove(key).is_none()
        && let Some((name, rest)) = group_of(table, key)
        && let Some(inner) = table.get_mut(&name).and_then(Item::as_table_like_mut)
    {
        return remove(inner, rest);
    }
    Ok(())
}

fn to_toml(value: &Value) -> toml_edit::Value {
    match value {
        Value::Bool(it) => (*it).into(),
        Value::Integer(it) => (*it).into(),
        // As the user would write it: `14`, not `14.0`.
        Value::Number(it) if it.fract() == 0.0 && it.abs() < 1e15 => (*it as i64).into(),
        Value::Number(it) => (*it).into(),
        Value::Text(it) => it.as_str().into(),
        Value::List(all) => all.iter().map(String::as_str).collect::<Array>().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(text: &str, key: &str, value: i64) -> String {
        with_value(text, key, Some(&Value::Integer(value))).unwrap()
    }

    fn reset(text: &str, key: &str) -> String {
        with_value(text, key, None).unwrap()
    }

    #[test]
    fn a_value_is_changed_where_it_is_and_nothing_else() {
        for text in [
            "# Mine\n[editor] # code\n  size   =  4  # small\nfont = 'A'\n",
            "wrap = true\neditor.size = 4\r\n\r\n# end",
            "editor = { font = 'A', size = 4 } # both\n",
            "\"editor.size\" = 4",
        ] {
            let expected = text.replacen('4', "12", 1);
            assert_eq!(set(text, "editor.size", 12), expected);
        }
        // Also one of a wrong type.
        assert_eq!(
            set("size = [\n 'a',\n]\nb = 1\n", "size", 2),
            "size = 2\nb = 1\n"
        );
    }

    #[test]
    fn a_new_value_goes_in_its_group() {
        assert_eq!(set("", "editor.size", 4), "[editor]\nsize = 4\n");
        assert_eq!(set("", "size", 4), "size = 4\n");
        let text = "# How to write it\n# [editor]";
        let expected = "# How to write it\n# [editor]\n\n[editor]\nsize = 4\n";
        assert_eq!(set(text, "editor.size", 4), expected);

        let text = "[editor]\r\nfont = 'A' # nice\r\n\r\n# other\r\n[files]\r\nx = 1\r\n";
        let expected = text.replace("# nice\r\n", "# nice\r\nsize = 4\r\n");
        assert_eq!(set(text, "editor.size", 4), expected);
        let text = "editor.font = 'A'\n\n[files]\nx = 1\n";
        let expected = text.replace("'A'\n", "'A'\neditor.size = 4\n");
        assert_eq!(set(text, "editor.size", 4), expected);
        let text = "editor = { font = 'A' }\n";
        assert_eq!(
            set(text, "editor.size", 4),
            "editor = { font = 'A', size = 4 }\n"
        );
        // Before the groups: after one it would be in it.
        assert_eq!(
            set("[files]\nx = 1\n", "size", 4),
            "size = 4\n[files]\nx = 1\n"
        );
    }

    #[test]
    fn a_value_is_taken_out_with_its_line() {
        let text = "# Mine\n[editor]\n# the size\nsize = 4 # small\nfont = 'A'\n";
        let expected = "# Mine\n[editor]\n# the size\nfont = 'A'\n";
        assert_eq!(reset(text, "editor.size"), expected);
        assert_eq!(
            reset("a = 1\r\neditor.size = [\r\n1]", "editor.size"),
            "a = 1\r\n"
        );
        let text = "editor = { size = 4, font = 'A' }\n";
        let left: toml::Table = reset(text, "editor.size").parse().unwrap();
        assert_eq!(left, "editor = { font = 'A' }".parse().unwrap());
        assert_eq!(reset("a = 1 # one", "editor.size"), "a = 1 # one");
    }

    #[test]
    fn what_cannot_be_changed_is_refused() {
        let wrong = |text| with_value(text, "a.b", Some(&Value::Bool(true))).unwrap_err();
        assert!(wrong("a = \n").starts_with("the file is not TOML: "));
        assert_eq!(wrong("[a.b]\nc = 1\n"), "the file has 'b' as a group");
        assert_eq!(wrong("a = 1\n"), "the file has 'a' as a value");
    }

    #[test]
    fn values_are_written_as_a_person_would() {
        let written = |value| with_value("", "x", Some(&value)).unwrap();
        assert_eq!(written(Value::Number(14.0)), "x = 14\n");
        assert_eq!(written(Value::Number(1.5)), "x = 1.5\n");
        assert_eq!(written(Value::Text("a b".into())), "x = \"a b\"\n");
        let list = Value::List(vec!["*.rs".into(), "{a,b}".into()]);
        assert_eq!(written(list), "x = [\"*.rs\", \"{a,b}\"]\n");
    }
}
