//! The call hierarchy: what calls a function, and what it calls, as a server says.

use std::path::PathBuf;

use lsp_types::{
    CallHierarchyItem, CallHierarchyServerCapability, Position, Range, ServerCapabilities,
    SymbolKind,
};
use serde_json::Value;

use crate::file_path;

/// Whether a server answers `textDocument/prepareCallHierarchy` and what follows it.
pub fn provides_call_hierarchy(capabilities: &ServerCapabilities) -> bool {
    !matches!(
        capabilities.call_hierarchy_provider,
        None | Some(CallHierarchyServerCapability::Simple(false))
    )
}

/// Something that calls or is called: a function, a method.
#[derive(Clone, Debug, PartialEq)]
pub struct CallItem {
    pub name: String,
    /// More about it, such as its signature, if the server says.
    pub detail: Option<String>,
    pub kind: SymbolKind,
    /// The file it is in, and where its name starts there, in the server's units.
    pub path: PathBuf,
    pub place: Position,
    /// As the server gave it, which is what it is asked about with.
    pub raw: Value,
}

impl CallItem {
    /// `None` for what is no item, or is not in a file of this machine.
    fn read(raw: &Value) -> Option<Self> {
        let item: CallHierarchyItem = serde_json::from_value(raw.clone()).ok()?;
        Some(Self {
            name: item.name,
            detail: item.detail.filter(|detail| !detail.trim().is_empty()),
            kind: item.kind,
            path: file_path(&item.uri)?,
            place: item.selection_range.start,
            raw: raw.clone(),
        })
    }
}

/// The items of an answer to `textDocument/prepareCallHierarchy`: what the name asked
/// about is. Empty for no answer or something that is not one.
pub fn call_items(result: &Value) -> Vec<CallItem> {
    let items = result.as_array().map_or(&[][..], Vec::as_slice);
    items.iter().filter_map(CallItem::read).collect()
}

/// The calls of an answer to `callHierarchy/incomingCalls` (those made to the item asked
/// about, if `incoming`) or to `callHierarchy/outgoingCalls` (those it makes): who calls or
/// is called, and where the calls are written, which is in the file of the caller. Empty
/// for no answer or something that is not one.
pub fn calls(result: &Value, incoming: bool) -> Vec<(CallItem, Vec<Range>)> {
    let other = if incoming { "from" } else { "to" };
    let call = |call: &Value| {
        let ranges = serde_json::from_value(call["fromRanges"].clone());
        Some((CallItem::read(&call[other])?, ranges.unwrap_or_default()))
    };
    let calls = result.as_array().map_or(&[][..], Vec::as_slice);
    calls.iter().filter_map(call).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[cfg(unix)]
    #[test]
    fn items_and_calls_are_read_with_where_they_are() {
        let range = |line: u32, from: u32, to: u32| {
            json!({
                "start": {"line": line, "character": from},
                "end": {"line": line, "character": to},
            })
        };
        let item = |name: &str, uri: &str, line: u32| {
            json!({
                "name": name, "kind": 12, "detail": "fn()", "uri": uri, "data": {"id": name},
                "range": range(line, 0, 20), "selectionRange": range(line, 3, 7),
            })
        };
        let deal = item("deal", "file:///work/a.rs", 4);
        let found = call_items(&json!([
            deal,
            item("far", "https://example.com/a.rs", 1),
            7
        ]));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "deal");
        assert_eq!(found[0].detail.as_deref(), Some("fn()"));
        assert_eq!(found[0].kind, SymbolKind::FUNCTION);
        assert_eq!(found[0].path, PathBuf::from("/work/a.rs"));
        assert_eq!(found[0].place, Position::new(4, 3));
        // What it is asked about again with is all the server gave, its own data too.
        assert_eq!(found[0].raw, deal);
        assert_eq!(call_items(&Value::Null), []);

        let main = item("main", "file:///work/main.rs", 9);
        let answer = json!([
            {"from": main, "fromRanges": [range(10, 4, 8), range(12, 4, 8)]},
            {"from": item("no ranges", "file:///work/b.rs", 0)},
            {"to": main, "fromRanges": []},
        ]);
        let incoming = calls(&answer, true);
        let names: Vec<_> = incoming
            .iter()
            .map(|(item, _)| item.name.as_str())
            .collect();
        assert_eq!(names, ["main", "no ranges"]);
        assert_eq!(incoming[0].1.len(), 2);
        assert_eq!(incoming[0].1[1].start, Position::new(12, 4));
        assert_eq!(incoming[1].1, []);
        assert_eq!(calls(&answer, false).len(), 1);
        assert_eq!(calls(&Value::Null, true), []);

        let provides = |capabilities: Value| {
            provides_call_hierarchy(&serde_json::from_value(capabilities).unwrap())
        };
        assert!(provides(json!({"callHierarchyProvider": true})));
        assert!(provides(json!({"callHierarchyProvider": {}})));
        assert!(!provides(json!({"callHierarchyProvider": false})));
        assert!(!provides(json!({})));
        let client = serde_json::to_value(crate::client_capabilities()).unwrap();
        assert!(client["textDocument"]["callHierarchy"].is_object());
    }
}
