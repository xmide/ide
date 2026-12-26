//! The fields of a role that is a file of TOML.

use toml_edit::{Document, Item, TableLike, Value};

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
        Ok(RoleField {
            key: key.to_owned(),
            value: of_item(text, item, 1)?,
            at: written.and_then(Value::span),
        })
    });
    fields.collect()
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
