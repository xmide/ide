//! Between the view types of the plugin API as the WebAssembly runtime gives them
//! (`xm_plugin_host::view`) and the ones `xm_ui_tree` holds and draws. The two sets say the
//! same thing; they are separate so `xm_ui_tree` does not need the runtime.

use xm_plugin_host::view as wit;
use xm_ui_tree as ui;

fn column(column: wit::TableColumn) -> ui::TableColumn {
    ui::TableColumn {
        title: column.title,
        width: column.width,
    }
}

fn node(node: wit::Node) -> ui::Node {
    let kind = match node.kind {
        wit::NodeKind::Column => ui::NodeKind::Column,
        wit::NodeKind::Row => ui::NodeKind::Row,
        wit::NodeKind::Text(text) => ui::NodeKind::Text(text),
        wit::NodeKind::Button(label) => ui::NodeKind::Button(label),
        wit::NodeKind::TextInput(input) => ui::NodeKind::TextInput(ui::TextInput {
            value: input.value,
            placeholder: input.placeholder,
        }),
        wit::NodeKind::List => ui::NodeKind::List,
        wit::NodeKind::Table(table) => ui::NodeKind::Table(ui::Table {
            columns: table.columns.into_iter().map(column).collect(),
            row_count: table.row_count,
            header: table.header,
            version: table.version,
            sortable: table.sortable,
            sorted_by: table.sorted_by.map(|sort| ui::TableSort {
                column: sort.column,
                descending: sort.descending,
            }),
            filterable: table.filterable,
        }),
    };
    ui::Node {
        id: node.id,
        kind,
        children: node.children,
    }
}

pub(crate) fn tree(tree: wit::Tree) -> ui::Tree {
    ui::Tree {
        root: tree.root,
        nodes: tree.nodes.into_iter().map(node).collect(),
    }
}

pub(crate) fn patch(patch: wit::Patch) -> ui::Patch {
    match patch {
        wit::Patch::SetTree(new) => ui::Patch::SetTree(tree(new)),
        wit::Patch::SetNode(new) => ui::Patch::SetNode(node(new)),
        wit::Patch::RemoveNode(id) => ui::Patch::RemoveNode(id),
        wit::Patch::SetRows(page) => ui::Patch::SetRows {
            node: page.node,
            first: page.first,
            rows: page.rows,
        },
    }
}

pub(crate) fn event(event: ui::Event) -> wit::Event {
    match event {
        ui::Event::Click(id) => wit::Event::Click(id),
        ui::Event::InputChanged { node, value } => {
            wit::Event::InputChanged(wit::InputChange { node, value })
        }
        ui::Event::RowsNeeded { node, first, count } => {
            wit::Event::RowsNeeded(wit::RowRange { node, first, count })
        }
        ui::Event::SortRequested { node, sort } => {
            let sort = sort.map(|sort| wit::TableSort {
                column: sort.column,
                descending: sort.descending,
            });
            wit::Event::SortRequested(wit::SortRequest { node, sort })
        }
        ui::Event::FilterRequested { node, column, text } => {
            wit::Event::FilterRequested(wit::FilterRequest { node, column, text })
        }
    }
}
