//! The fields of a role that is a file of TOML.

use toml_edit::{Document, Item, Table, TableLike, Value};

use super::{DEEPEST, RoleError, RoleField, RoleValue, line_of, too_deep};

/// What the file has.
///
/// # Errors
/// It is not TOML.
pub(super) fn fields(text: &str) -> Result<Vec<RoleField>, RoleError> {
    let document = Document::parse(text).map_err(|error| RoleError {
        message: format!("is not TOML: {}", error.message().trim_end()),
        line: error.span().map(|at| line_of(text.as_bytes(), at.start)),
    })?;
    let fields = document.as_table().iter().map(|(key, item)| {
        let written = item.as_value().filter(|value| !value.is_inline_table());
        let items = item.as_array().into_iter().flatten();
        let start = document.as_table().key(key).and_then(|key| key.span());
        Ok(RoleField {
            key: key.to_owned(),
            value: of_item(text, item, 1)?,
            at: written.and_then(Value::span),
            start: start.map_or(0, |at| at.start),
            items: items.filter_map(Value::span).collect(),
        })
    });
    fields.collect()
}

/// Where a new key goes in a file that is TOML: after the line of the last one that is in no
/// table, or before the first table.
pub(super) fn end(text: &str) -> usize {
    let Ok(document) = Document::parse(text) else {
        return text.len();
    };
    let table = document.as_table();
    if let Some(last) = last_value(table) {
        return text[last..]
            .find('\n')
            .map_or(text.len(), |end| last + end + 1);
    }
    let headers = table.iter().filter_map(|(key, _)| table.key(key)?.span());
    let first = headers.map(|at| at.start).min();
    first.map_or(text.len(), |at| {
        text[..at].rfind('\n').map_or_else(
            || text.len() - text.trim_start_matches('\u{feff}').len(),
            |end| end + 1,
        )
    })
}

/// Where the last value ends that is written before the first table: with dots, as `a.b = 1`, it
/// is in a table that has no line of its own.
fn last_value(table: &Table) -> Option<usize> {
    let ends = table.iter().filter_map(|(_, item)| match item {
        Item::Value(value) => value.span().map(|at| at.end),
        Item::Table(table) if table.is_dotted() => last_value(table),
        _ => None,
    });
    ends.max()
}

fn of_item(text: &str, item: &Item, depth: usize) -> Result<RoleValue, RoleError> {
    match item {
        Item::None => Ok(RoleValue::Empty),
        Item::Value(value) => of_value(text, value, depth),
        Item::Table(table) => of_table(text, table, depth),
        Item::ArrayOfTables(tables) => {
            let tables = tables.iter().map(|table| of_table(text, table, depth + 1));
            tables.collect::<Result<_, _>>().map(RoleValue::List)
        }
    }
}

fn of_value(text: &str, value: &Value, depth: usize) -> Result<RoleValue, RoleError> {
    Ok(match value {
        Value::String(string) => RoleValue::Text(string.value().clone()),
        Value::Boolean(flag) => RoleValue::Flag(*flag.value()),
        Value::Integer(_) | Value::Float(_) | Value::Datetime(_) => {
            let written = value.span().and_then(|at| text.get(at));
            RoleValue::Other(written.unwrap_or_default().to_owned())
        }
        Value::Array(_) if depth > DEEPEST => return Err(too_deep(None)),
        Value::Array(items) => {
            let items = items.iter().map(|item| of_value(text, item, depth + 1));
            RoleValue::List(items.collect::<Result<_, _>>()?)
        }
        Value::InlineTable(table) => of_table(text, table, depth)?,
    })
}

fn of_table(text: &str, table: &dyn TableLike, depth: usize) -> Result<RoleValue, RoleError> {
    if depth > DEEPEST {
        return Err(too_deep(None));
    }
    let entries = table
        .iter()
        .map(|(key, item)| Ok((key.to_owned(), of_item(text, item, depth + 1)?)));
    entries.collect::<Result<_, _>>().map(RoleValue::Table)
}
