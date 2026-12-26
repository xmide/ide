//! Changing one value in the text of a settings file. All the rest of the text stays as the
//! user wrote it: comments, order, spaces, line endings.

use std::ops::Range;

use toml_edit::{Array, Document, DocumentMut, InlineTable, Item, TableLike};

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
    let document = Document::parse(text).map_err(not_toml)?;
    // A map may be written as a group, with a header or with dots.
    if matches!(value, None | Some(Value::Map(_))) && is_table(document.as_table(), key) {
        return edited(text, |table| {
            remove(table, key)?;
            value.map_or(Ok(()), |value| insert(table, key, to_toml(value)))
        });
    }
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
    let has_group = match group {
        "" => !document.as_table().is_empty(),
        _ => has_group(document.as_table(), group),
    };
    if has_group {
        return edited(text, |table| insert(table, key, value));
    }
    // At the end, not by the library: in a file of only comments it would go before them.
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut added = text.to_owned();
    if !text.is_empty() {
        let is_ended = text.ends_with('\n');
        added += if is_ended { "" } else { end };
        added += end;
    }
    if !group.is_empty() {
        added += &format!("[{group}]{end}");
    }
    added += &format!("{name} = {value}{end}");
    // A group around it may be written in a way that takes no header for what is in it.
    let is_there = Document::parse(added.as_str())
        .is_ok_and(|document| matches!(find(document.as_table(), key, false), Ok(Some(_))));
    match is_there {
        true => Ok(added),
        false => edited(text, |table| insert(table, key, value)),
    }
}

fn not_toml(error: toml_edit::TomlError) -> String {
    format!("the file is not TOML: {}", error.message())
}

/// `text` with `value` as what the map `key` has for `name` or, with `None`, without that
/// name in it. The map is made if it is not there.
///
/// # Errors
/// As [`with_value`].
pub(crate) fn with_entry(
    text: &str,
    key: &str,
    name: &str,
    value: Option<&Value>,
) -> Result<String, String> {
    let mut document: DocumentMut = text.parse().map_err(not_toml)?;
    if item_mut(document.as_table_mut(), key).is_none() {
        let Some(value) = value else {
            return Ok(text.to_owned());
        };
        let one = Value::Map([(name.to_owned(), value.clone())].into());
        return with_value(text, key, Some(&one));
    }
    edited(text, |table| {
        let item = item_mut(table, key);
        if let Some(map) = item.and_then(Item::as_table_like_mut) {
            match value {
                Some(value) => drop(map.insert(name, Item::Value(to_toml(value)))),
                None => drop(map.remove(name)),
            }
            // In braces, this puts the spaces of a new one as those of the others.
            map.fmt();
            return Ok(());
        }
        Err(format!("the file has '{key}' as a value"))
    })
}

/// What `table` has as `key`, a value or a group, however its groups are written.
fn item_mut<'a>(table: &'a mut dyn TableLike, key: &str) -> Option<&'a mut Item> {
    if table.contains_key(key) {
        return table.get_mut(key);
    }
    let (name, rest) = group_of(&*table, key)?;
    item_mut(table.get_mut(&name)?.as_table_like_mut()?, rest)
}

/// Whether `table` has `key` as a group that is not in braces.
fn is_table(table: &dyn TableLike, key: &str) -> bool {
    table.iter().any(|(name, item)| match inside(key, name) {
        _ if name == key => item.is_table(),
        Some(rest) => item
            .as_table_like()
            .is_some_and(|inner| is_table(inner, rest)),
        None => false,
    })
}

/// Whether `table` has the group `group`, however it is written.
fn has_group(table: &dyn TableLike, group: &str) -> bool {
    let mut inner = table
        .iter()
        .filter_map(|(name, item)| Some((name, item.as_table_like()?)));
    inner.any(|(name, inner)| {
        name == group || inside(group, name).is_some_and(|rest| has_group(inner, rest))
    })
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
    // The groups that are not there yet, the innermost first.
    let mut names = key.split('.').rev();
    let name = names.next().unwrap_or(key);
    let (name, value) = names.fold((name, value), |(name, value), group| {
        let inner = InlineTable::from_iter([(name, value)]);
        (group, inner.into())
    });
    table.insert(name, Item::Value(value));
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

/// The library writes a text with line breaks in as many lines, and in a file with those of
/// Windows it would have these when it is read again: so they are written as `\n`.
fn text_to_toml(text: &str) -> toml_edit::Value {
    if !text.contains(['\n', '\r']) {
        return text.into();
    }
    let mut written = String::from('"');
    for it in text.chars() {
        match it {
            '"' | '\\' => written.extend(['\\', it]),
            '\n' => written += "\\n",
            '\r' => written += "\\r",
            '\t' => written += "\\t",
            it if it.is_control() => written += &format!("\\u{:04X}", u32::from(it)),
            it => written.push(it),
        }
    }
    written.push('"');
    written.parse().unwrap_or_else(|_| text.into())
}

fn to_toml(value: &Value) -> toml_edit::Value {
    match value {
        Value::Bool(it) => (*it).into(),
        Value::Integer(it) => (*it).into(),
        // As the user would write it: `14`, not `14.0`.
        Value::Number(it) if it.fract() == 0.0 && it.abs() < 1e15 => (*it as i64).into(),
        Value::Number(it) => (*it).into(),
        Value::Text(it) => text_to_toml(it),
        Value::List(all) => all
            .iter()
            .map(|it| text_to_toml(it))
            .collect::<Array>()
            .into(),
        Value::Map(all) => {
            let all = all
                .iter()
                .map(|(name, value)| (name.as_str(), to_toml(value)));
            InlineTable::from_iter(all).into()
        }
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
    fn a_text_keeps_its_line_breaks_in_any_file() {
        let text = "one\ntwo\r\n\t\"3\" \\ \u{1}\u{7f}ñ";
        for file in [
            "",
            "a = 1\n",
            "a = 1\r\n",
            "[b]\r\nc = 'x'\r\n",
            "b = { c = 'x' }\r\n",
        ] {
            let list = Value::List(vec![text.into(), "plain".into()]);
            for value in [Value::Text(text.into()), list] {
                let written = with_value(file, "b.c", Some(&value)).unwrap();
                let table: toml::Table = toml::from_str(&written).unwrap();
                let read = Value::from_toml(&table["b"]["c"]);
                assert_eq!(read, Some(value), "{written}");
            }
        }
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
    fn a_group_inside_another_is_made_when_it_is_not_there() {
        let key = "languages.rust.editor.size";
        let header = "\n[languages.rust.editor]\nsize = 2\n";
        for text in [
            "# Mine\n[languages.go.editor]\nsize = 1\n",
            "[languages]\ngo.editor.size = 1\n\n[editor]\nsize = 3\n",
            "languages.go.editor.size = 1\n",
            "[languages.rust]\nfiles.x = 1\n",
        ] {
            assert_eq!(set(text, key, 2), format!("{text}{header}"));
        }
        // Where it is there already, and where it cannot have a header.
        assert_eq!(
            set("[languages.rust]\neditor.font = 'A'\n", key, 2),
            "[languages.rust]\neditor.font = 'A'\neditor.size = 2\n"
        );
        assert_eq!(
            set("languages = { go = { size = 1 } }\n", key, 2),
            "languages = { go = { size = 1 }, rust = { editor = { size = 2 } } }\n"
        );
        let wrong = with_value("languages = 1\n", key, Some(&Value::Integer(2)));
        assert_eq!(wrong.unwrap_err(), "the file has 'languages' as a value");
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
    fn a_name_of_a_map_is_written_and_taken_out_where_the_map_is() {
        let text = |value: &str| Value::Text(value.into());
        let entry = |file: &str, name: &str, value: Option<&str>| {
            let value = value.map(text);
            with_entry(file, "a.opens", name, value.as_ref()).unwrap()
        };
        // The map is made, in its group if there is one.
        assert_eq!(
            entry("", "*.md", Some("text")),
            "[a]\nopens = { \"*.md\" = \"text\" }\n"
        );
        assert_eq!(
            entry("# Mine\n[a]\nx = 1 # one\n", "b", Some("c")),
            "# Mine\n[a]\nx = 1 # one\nopens = { b = \"c\" }\n"
        );
        // In braces, under a header and with dots: one more, another value, one less.
        for (file, added, changed, left) in [
            (
                "[a]\nopens = { b = \"c\" } # all\nx = 1\n",
                "[a]\nopens = { b = \"c\", \"*.md\" = \"text\" } # all\nx = 1\n",
                "[a]\nopens = { b = \"d\" } # all\nx = 1\n",
                "[a]\nopens = {} # all\nx = 1\n",
            ),
            (
                "# Mine\n[a.opens]\nb = \"c\"\n\n[z]\nx = 1\n",
                "# Mine\n[a.opens]\nb = \"c\"\n\"*.md\" = \"text\"\n\n[z]\nx = 1\n",
                "# Mine\n[a.opens]\nb = \"d\"\n\n[z]\nx = 1\n",
                "# Mine\n[a.opens]\n\n[z]\nx = 1\n",
            ),
            (
                "[a]\nx = 1\nopens.b = \"c\"\n",
                "[a]\nx = 1\nopens.b = \"c\"\nopens.\"*.md\" = \"text\"\n",
                "[a]\nx = 1\nopens.b = \"d\"\n",
                "[a]\nx = 1\n",
            ),
        ] {
            assert_eq!(entry(file, "*.md", Some("text")), added);
            assert_eq!(entry(file, "b", Some("d")), changed);
            assert_eq!(entry(file, "b", None), left);
            assert_eq!(entry(file, "other", None), file);
        }
        assert_eq!(entry("x = 1\n", "b", None), "x = 1\n");
        let wrong = with_entry("[a]\nopens = 1\n", "a.opens", "b", Some(&text("c")));
        assert_eq!(wrong.unwrap_err(), "the file has 'a.opens' as a value");
    }

    #[test]
    fn a_whole_map_is_written_and_taken_out_however_it_is_written() {
        let lists = |all: &[(&str, &[&str])]| {
            let list = |it: &[&str]| Value::List(it.iter().map(|one| (*one).into()).collect());
            let all = all
                .iter()
                .map(|(name, value)| ((*name).to_owned(), list(value)));
            Value::Map(all.collect())
        };
        let map = lists(&[("*.dart", &["$1.g.dart", "$1.part.dart"]), ("b", &[])]);
        let written = "nests = { \"*.dart\" = [\"$1.g.dart\", \"$1.part.dart\"], b = [] }\n";
        assert_eq!(with_value("", "nests", Some(&map)).unwrap(), written);
        assert_eq!(
            with_value("nests = { c = [] }\n", "nests", Some(&map)).unwrap(),
            written
        );
        let headed = "x = 1\n\n[nests]\nc = []\n\n[z]\ny = 2\n";
        let left: toml::Table = with_value(headed, "nests", None).unwrap().parse().unwrap();
        assert_eq!(left, "x = 1\n[z]\ny = 2\n".parse().unwrap());
        let set: toml::Table = with_value(headed, "nests", Some(&map))
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(
            set,
            format!("x = 1\n{written}[z]\ny = 2\n").parse().unwrap()
        );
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
