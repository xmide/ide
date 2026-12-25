//! The host side of a plugin view: the tree of UI nodes a plugin describes, kept by node id
//! and changed with patches (decision-8, `xm_plugin_api/wit/view.wit`).
//!
//! This crate has its own plain types, so the WebAssembly runtime is not needed to hold, check,
//! draw or test a tree. [`UiTree`] is the model: it holds the current nodes and
//! [`UiTree::apply`] changes them, refusing anything that would leave the tree malformed.
//! [`TreeView`] draws a tree with GPUI and reports what the user does in it as [`Event`]s.

mod canvas;
mod code;
mod image;
mod markdown_view;
mod table;
mod tree;
mod view;

use std::sync::Arc;

use gpui::{Modifiers, MouseButton};

pub use canvas::{Canvas, Command, PathStep, Position, Stroke, TextAlign};
pub use tree::{TableRows, TreeError, UiTree};
pub use view::TreeView;
pub use xm_theme::Color;

/// Identifies a node inside one view. Chosen by the plugin and stable for as long as the node
/// means the same thing.
pub type NodeId = u32;

/// A single-line text field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextInput {
    pub value: String,
    /// Shown, dimmed, while the field is empty.
    pub placeholder: Option<String>,
}

/// One column of a [`Table`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableColumn {
    pub title: String,
    /// How wide the column starts, in pixels.
    pub width: Option<u32>,
}

/// The order the rows of a [`Table`] are in: by the values of one column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableSort {
    /// The column's place in [`Table::columns`].
    pub column: u32,
    pub descending: bool,
}

/// A table whose rows are asked for in pages ([`Event::RowsNeeded`]) and given with
/// [`Patch::SetRows`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    pub columns: Vec<TableColumn>,
    pub row_count: u64,
    /// Whether the column titles are shown above the rows.
    pub header: bool,
    /// Names the data: the rows given are kept while the node has the same version.
    pub version: u64,
    /// Whether a click on a column title asks for another order ([`Event::SortRequested`]).
    pub sortable: bool,
    /// The order the rows are in, shown in the header.
    pub sorted_by: Option<TableSort>,
    /// Whether there is a filter field per column ([`Event::FilterRequested`]).
    pub filterable: bool,
}

/// A picture: PNG, JPEG, GIF, WebP or SVG (decision-41).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    /// What a file of it would have. Shared, as a batch of patches copies the nodes.
    pub data: Arc<[u8]>,
    /// How wide it is shown, in points, if not at its own size.
    pub width: Option<u32>,
}

/// Text of a language, which is only read (decision-91).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Code {
    /// Shared, as a batch of patches copies the nodes.
    pub text: Arc<str>,
    /// What people call its language: its id, its name or the ending of its files.
    pub language: Option<String>,
}

impl Default for Image {
    fn default() -> Self {
        Self {
            data: Arc::new([]),
            width: None,
        }
    }
}

/// What a node is. Containers lay out the node's children; the other kinds are leaves.
#[derive(Clone, Debug, PartialEq)]
pub enum NodeKind {
    /// Children stacked top to bottom.
    Column,
    /// Children placed left to right.
    Row,
    /// A run of plain text.
    Text(String),
    /// A push button with its label.
    Button(String),
    TextInput(TextInput),
    /// A scrollable vertical list; each child is one item.
    List,
    /// A table with many rows, which are not in the tree: see [`UiTree::row`].
    Table(Table),
    Image(Image),
    /// Markdown text, drawn with its format (decision-42).
    Markdown(String),
    /// Text that is only read, in an editor of its own (decision-91).
    Code(Code),
    Canvas(Canvas),
}

impl NodeKind {
    /// Whether nodes of this kind may have children.
    #[must_use]
    pub fn is_container(&self) -> bool {
        matches!(self, Self::Column | Self::Row | Self::List)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: NodeId,
    pub kind: NodeKind,
    /// In display order.
    pub children: Vec<NodeId>,
}

/// A whole view as a plugin sends it: `nodes` holds `root` and everything reachable from it.
#[derive(Clone, Debug, PartialEq)]
pub struct Tree {
    pub root: NodeId,
    pub nodes: Vec<Node>,
}

/// One change to a view's tree.
#[derive(Clone, Debug, PartialEq)]
pub enum Patch {
    /// Replaces the whole tree.
    SetTree(Tree),
    /// Adds a node, or replaces the kind and children of the node with the same id.
    SetNode(Node),
    /// Removes a node and everything below it.
    RemoveNode(NodeId),
    /// Gives rows of a table, from row `first` on, each as its cells.
    SetRows {
        node: NodeId,
        first: u64,
        rows: Vec<Vec<String>>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerAction {
    Moved,
    /// Out of the canvas, with no button down.
    Left,
    Pressed,
    Released,
}

/// Something the user did in a view.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A button or a list item was clicked.
    Click(NodeId),
    /// New text in a text input, after an edit by the user.
    InputChanged { node: NodeId, value: String },
    /// A table is about to show, or was asked to copy, `count` rows from row `first` that
    /// it does not have.
    RowsNeeded {
        node: NodeId,
        first: u64,
        count: u32,
    },
    /// A click on a column title of a sortable table asks for its rows in this order.
    SortRequested {
        node: NodeId,
        sort: Option<TableSort>,
    },
    /// New text in the filter field of a column of a table, after an edit by the user.
    FilterRequested {
        node: NodeId,
        column: u32,
        text: String,
    },
    /// A click on a link of a markdown text that is not one for the system to open.
    LinkClicked { node: NodeId, target: String },
    /// A canvas is shown for the first time, or has another size.
    CanvasResized {
        node: NodeId,
        width: f32,
        height: f32,
        /// How wide a character of the font of code is, at a size of 1.
        character_width: f32,
    },
    /// The pointer did something on a canvas that asks for it.
    CanvasPointer {
        node: NodeId,
        action: PointerAction,
        /// In the coordinates of the canvas's commands.
        position: Position,
        button: Option<MouseButton>,
        click_count: usize,
        modifiers: Modifiers,
    },
}
