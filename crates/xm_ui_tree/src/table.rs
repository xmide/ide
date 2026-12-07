//! Draws a table node: its header, and only the rows in view.
//!
//! The rows are not in the tree (decision-20). A `uniform_list` says which rows are in
//! view; those the tree was given are drawn, the others as rows that are not loaded yet.
//! While drawing, the pages around what is in view that are not all there are asked for
//! with [`Event::RowsNeeded`], each once, and the rows far from view are forgotten, so a
//! table of a million rows costs what is around the screen.
//!
//! The table never sorts or filters: a click on a column title and an edit of a filter
//! field are requests to the plugin ([`Event::SortRequested`], [`Event::FilterRequested`]),
//! which answers with the node set again (decision-21).

use std::collections::HashSet;
use std::ops::Range;

use gpui::{
    AnyElement, Context, Div, Entity, Pixels, ScrollStrategy, SharedString, Subscription,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use xm_editor::{Editor, EditorEvent};
use xm_theme::ThemeColors;

use crate::{Event, NodeId, NodeKind, Table, TableColumn, TableSort, TreeView};

const ROW_HEIGHT: Pixels = px(22.0);
const FILTER_HEIGHT: Pixels = px(28.0);
/// Rows are asked for in pages of this many, at page boundaries.
const PAGE: u64 = 100;
/// How many rows before and after those in view are asked for as well.
const MARGIN: u64 = 50;
/// How many rows before and after those in view are kept; the others are forgotten.
const KEEP: u64 = 2000;

/// What a table node keeps while it exists.
pub(crate) struct TableState {
    scroll: UniformListScrollHandle,
    /// The version of the data the pages below were asked of.
    version: u64,
    /// The pages asked for and not forgotten since: they are not asked for again.
    asked: HashSet<u64>,
    /// The filter field of each column of a filterable table. They stay, with their text,
    /// while the node is set again.
    filters: Vec<FilterField>,
}

struct FilterField {
    editor: Entity<Editor>,
    /// The field's text as last reported, so only real changes are reported.
    text: String,
    _subscription: Subscription,
}

impl TreeView {
    /// Makes `tables` match the tree's table nodes. A table whose data has another version
    /// is asked for its rows again; a filterable one has a filter field per column.
    pub(crate) fn sync_tables(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tables = self.tree.nodes().filter_map(|node| match &node.kind {
            NodeKind::Table(table) => {
                let fields = if table.filterable {
                    table.columns.len()
                } else {
                    0
                };
                Some((node.id, table.version, fields))
            }
            _ => None,
        });
        let tables: Vec<(NodeId, u64, usize)> = tables.collect();
        self.tables
            .retain(|id, _| tables.iter().any(|(table, ..)| table == id));
        for (id, version, fields) in tables {
            let state = self.tables.entry(id).or_insert_with(|| TableState {
                scroll: UniformListScrollHandle::new(),
                version,
                asked: HashSet::new(),
                filters: Vec::new(),
            });
            if state.version != version {
                state.version = version;
                state.asked.clear();
            }
            state.filters.truncate(fields);
            for column in state.filters.len()..fields {
                let editor = cx.new(|cx| {
                    let mut editor = Editor::single_line(window, cx);
                    editor.set_placeholder("Filter");
                    editor
                });
                let subscription = cx.subscribe(&editor, move |view, editor, event, cx| {
                    if matches!(event, EditorEvent::Edited) {
                        view.filter_edited(id, column, editor.read(cx).buffer().text(), cx);
                    }
                });
                state.filters.push(FilterField {
                    editor,
                    text: String::new(),
                    _subscription: subscription,
                });
            }
        }
    }

    /// The text of a filter field may have changed: asks for that filter if it did.
    fn filter_edited(&mut self, id: NodeId, column: usize, text: String, cx: &mut Context<Self>) {
        let state = self.tables.get_mut(&id);
        let Some(field) = state.and_then(|state| state.filters.get_mut(column)) else {
            return;
        };
        if field.text != text {
            field.text.clone_from(&text);
            let column = column as u32;
            cx.emit(Event::FilterRequested {
                node: id,
                column,
                text,
            });
        }
    }

    /// Scrolls a table node so that `row` is at the top of what is in view.
    pub fn scroll_table_to(&mut self, id: NodeId, row: u64, cx: &mut Context<Self>) {
        if let Some(state) = self.tables.get(&id) {
            let row = usize::try_from(row).unwrap_or(usize::MAX);
            state.scroll.scroll_to_item(row, ScrollStrategy::Top);
            cx.notify();
        }
    }

    pub(crate) fn render_table(
        &self,
        id: NodeId,
        table: &Table,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sortable = table.sortable;
        let titles = table.columns.iter().enumerate().map(|(index, column)| {
            let index = index as u32;
            // The order shown is the one the node says; a click asks for the next one:
            // ascending, descending, then none.
            let order = table.sorted_by.filter(|sort| sort.column == index);
            let arrow = order.map_or("", |sort| if sort.descending { " ▼" } else { " ▲" });
            let next = match order {
                Some(TableSort {
                    descending: true, ..
                }) => None,
                order => Some(TableSort {
                    column: index,
                    descending: order.is_some(),
                }),
            };
            cell(column)
                .id(("ui-table-title", index as usize))
                .debug_selector(|| format!("ui-table-{id}-title-{index}"))
                .when(sortable, |this| {
                    this.cursor_pointer()
                        .on_click(cx.listener(move |_, _, _window, cx| {
                            cx.emit(Event::SortRequested {
                                node: id,
                                sort: next,
                            });
                        }))
                })
                .child(SharedString::from(format!("{}{arrow}", column.title)))
        });
        let header = row()
            .border_b_1()
            .border_color(colors.border)
            .text_color(colors.text_muted)
            .children(titles.collect::<Vec<_>>());
        let fields = self.tables.get(&id).map(|state| &state.filters);
        let filters = fields.filter(|fields| !fields.is_empty()).map(|fields| {
            let fields = table.columns.iter().zip(fields).enumerate();
            row()
                .h(FILTER_HEIGHT)
                .children(fields.map(|(index, (column, field))| {
                    let field = div()
                        .px_1()
                        .rounded_sm()
                        .bg(colors.input_background)
                        .child(field.editor.clone());
                    cell(column)
                        .debug_selector(|| format!("ui-table-{id}-filter-{index}"))
                        .child(field)
                }))
        });
        let row_count = usize::try_from(table.row_count).unwrap_or(usize::MAX);
        let rows = uniform_list(
            ("ui-table", id as usize),
            row_count,
            cx.processor(move |this, range, _window, cx| this.render_table_rows(id, range, cx)),
        )
        .flex_1();
        let scroll = self.tables.get(&id).map(|state| state.scroll.clone());
        div()
            .id(("ui-table-node", id as usize))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .children(table.header.then_some(header))
            .children(filters)
            .children(scroll.map(|scroll| rows.track_scroll(scroll)))
            .into_any_element()
    }

    /// The rows of a table that are in view, and what that view needs: the pages around
    /// it asked for, the rows far from it forgotten.
    fn render_table_rows(
        &mut self,
        id: NodeId,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(NodeKind::Table(table)) = self.tree.node(id).map(|node| node.kind.clone()) else {
            return Vec::new();
        };
        let in_view = range.start as u64..(range.end as u64).min(table.row_count);
        self.ask_for_rows(id, &table, &in_view, cx);
        let muted = xm_theme::colors(cx).text_muted;
        let rows = in_view.map(|index| match self.tree.row(id, index) {
            Some(cells) => {
                let cells = table
                    .columns
                    .iter()
                    .zip(cells.iter().chain(EMPTY.iter().cycle()));
                let cells = cells
                    .map(|(column, text)| cell(column).child(SharedString::from(text.clone())));
                row()
                    .debug_selector(|| format!("ui-table-{id}-row-{index}"))
                    .children(cells)
            }
            None => {
                let cells = table.columns.iter().map(|column| cell(column).child("…"));
                row()
                    .debug_selector(|| format!("ui-table-{id}-missing-{index}"))
                    .text_color(muted)
                    .children(cells)
            }
        });
        rows.map(IntoElement::into_any_element).collect()
    }

    /// Asks for the pages around the rows in view that are not all there and were not
    /// asked for yet, and forgets the rows and the requests far from view.
    fn ask_for_rows(
        &mut self,
        id: NodeId,
        table: &Table,
        in_view: &Range<u64>,
        cx: &mut Context<Self>,
    ) {
        let (Some(held), Some(state)) = (self.tree.rows_mut(id), self.tables.get_mut(&id)) else {
            return;
        };
        let rows_of = |page: u64| page * PAGE..((page + 1) * PAGE).min(table.row_count);
        let keep = in_view.start.saturating_sub(KEEP)..in_view.end.saturating_add(KEEP);
        held.forget_outside(keep.clone());
        state.asked.retain(|page| {
            let rows = rows_of(*page);
            rows.start < keep.end && keep.start < rows.end
        });
        let wanted =
            in_view.start.saturating_sub(MARGIN)..(in_view.end + MARGIN).min(table.row_count);
        if wanted.is_empty() {
            return;
        }
        for page in wanted.start / PAGE..=(wanted.end - 1) / PAGE {
            let rows = rows_of(page);
            if held.missing(rows.clone()).is_some() && state.asked.insert(page) {
                cx.emit(Event::RowsNeeded {
                    node: id,
                    first: rows.start,
                    count: (rows.end - rows.start) as u32,
                });
            }
        }
    }
}

/// The cell of a row that has fewer cells than the table has columns.
static EMPTY: [String; 1] = [String::new()];

/// A row of the table, or its header: cells side by side.
fn row() -> Div {
    div().flex().h(ROW_HEIGHT).items_center().min_w_0()
}

/// A cell as wide as its column: the width the column asks for, or a share of the rest.
fn cell(column: &TableColumn) -> Div {
    let cell = div().px_2().overflow_hidden().whitespace_nowrap();
    match column.width {
        Some(width) => cell.w(px(width as f32)).flex_none(),
        None => cell.flex_1().min_w_0(),
    }
}
