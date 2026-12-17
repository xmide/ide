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
//!
//! How wide the columns are and the order they are shown in are the user's, and stay in
//! the IDE: the edge of a column title is dragged to resize it, a title is dragged onto
//! another to move its column there. The plugin is not told, and columns keep being named
//! by their place in the node's list.
//!
//! Cells are selected as a rectangle, with the mouse or, once the table has the keyboard,
//! with the arrow keys, and copied as tab-separated text. Rows of the selection that the
//! tree does not hold are asked for first, and the copy is made when they have come; a
//! line under the rows says so meanwhile.

use std::collections::HashSet;
use std::ops::{Range, RangeInclusive};

use gpui::{
    AnyElement, ClipboardItem, Context, Div, DragMoveEvent, Empty, Entity, EntityId, FocusHandle,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, ScrollStrategy,
    SharedString, Subscription, UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use xm_editor::{Editor, EditorEvent};
use xm_theme::ThemeColors;

use crate::{Event, NodeId, NodeKind, Table, TableSort, TreeView};

const FILTER_HEIGHT: Pixels = px(28.0);
/// How wide the part of a column title that resizes its column is, at its right edge.
const EDGE: Pixels = px(6.0);
/// The narrowest a column can be made.
const MIN_WIDTH: Pixels = px(30.0);
/// Rows are asked for in pages of this many, at page boundaries.
const PAGE: u64 = 100;
/// How many rows before and after those in view are asked for as well.
const MARGIN: u64 = 50;
/// How many rows before and after those in view are kept; the others are forgotten.
const KEEP: u64 = 2000;
/// Rows that are missing for a copy are asked for in runs of this many.
const COPY_PAGE: u64 = 1000;
/// The most rows copied at once: they are all held, and put on the clipboard as one text.
const COPY_LIMIT: u64 = 100_000;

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
    /// The titles of the columns `order` and `widths` are for: with other columns, both
    /// start again.
    titles: Vec<String>,
    /// The columns in the order they are shown, each as its place in the node's list.
    order: Vec<usize>,
    /// The width the user gave each column, by its place in the node's list.
    widths: Vec<Option<Pixels>>,
    /// Has the keyboard once a cell was pressed.
    focus: FocusHandle,
    /// Where the selection was started and where it reaches now: the cells of the
    /// rectangle between the two are selected.
    selection: Option<(Cell, Cell)>,
    /// The rows drawn last.
    in_view: Range<u64>,
    /// Whether what those rows need is still to be settled, after the frame.
    settling: bool,
    /// A copy that waits for rows asked of the plugin: the rows, and the columns by their
    /// place in the node's list, in the order to copy them.
    copying: Option<(RangeInclusive<u64>, Vec<usize>)>,
    /// What the line under the rows says about the last copy, if there is something to say.
    status: Option<SharedString>,
}

/// A cell on screen: its row, and its column counted as shown, from the left.
type Cell = (u64, usize);

impl TableState {
    /// The rows and the shown columns of the selected cells.
    fn selected(&self) -> Option<(RangeInclusive<u64>, RangeInclusive<usize>)> {
        let (from, to) = self.selection?;
        let rows = from.0.min(to.0)..=from.0.max(to.0);
        Some((rows, from.1.min(to.1)..=from.1.max(to.1)))
    }

    /// The columns in the order they are shown: each one's place in the node's list, and
    /// its width if it has one, the user's before the node's.
    fn columns(&self, table: &Table) -> Vec<(usize, Option<Pixels>)> {
        let shown = self.order.iter().filter_map(|&place| {
            let asked = table
                .columns
                .get(place)?
                .width
                .map(|width| px(width as f32));
            Some((place, self.widths.get(place).copied().flatten().or(asked)))
        });
        shown.collect()
    }
}

/// What is carried while a column title is dragged to move its column, and drawn under the
/// pointer.
#[derive(Clone)]
struct DraggedColumn {
    of: (EntityId, NodeId),
    place: usize,
    title: SharedString,
}

impl Render for DraggedColumn {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        div()
            .px_2()
            .rounded_sm()
            .bg(colors.list_selection_background)
            .text_color(colors.text)
            .child(self.title.clone())
    }
}

/// What is carried while the edge of a column title is dragged to resize its column.
#[derive(Clone, Copy)]
struct ResizedColumn {
    of: (EntityId, NodeId),
    place: usize,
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
                let titles = table.columns.iter().map(|column| column.title.clone());
                Some((node.id, table.version, fields, titles.collect()))
            }
            _ => None,
        });
        let tables: Vec<(NodeId, u64, usize, Vec<String>)> = tables.collect();
        self.tables
            .retain(|id, _| tables.iter().any(|(table, ..)| table == id));
        for (id, version, fields, titles) in tables {
            let state = self.tables.entry(id).or_insert_with(|| TableState {
                scroll: UniformListScrollHandle::new(),
                version,
                asked: HashSet::new(),
                filters: Vec::new(),
                titles: Vec::new(),
                order: Vec::new(),
                widths: Vec::new(),
                focus: cx.focus_handle(),
                selection: None,
                in_view: 0..0,
                settling: false,
                copying: None,
                status: None,
            });
            if state.titles != titles || state.order.len() != titles.len() {
                state.order = (0..titles.len()).collect();
                state.widths = vec![None; titles.len()];
                state.titles = titles;
                state.selection = None;
                (state.copying, state.status) = (None, None);
            }
            if state.version != version {
                state.version = version;
                state.asked.clear();
                // Other data: the cells that were selected are not there any more.
                state.selection = None;
                (state.copying, state.status) = (None, None);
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
        // Rows may have come that a copy was waiting for.
        let waiting = self
            .tables
            .iter()
            .filter(|(_, state)| state.copying.is_some());
        for id in waiting.map(|(id, _)| *id).collect::<Vec<_>>() {
            self.finish_copy(id, true, cx);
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

    /// Shows the dragged column where the column at `onto` is; the ones between move over.
    fn move_column(
        &mut self,
        id: NodeId,
        dragged: &DraggedColumn,
        onto: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.tables.get_mut(&id) else {
            return;
        };
        let shown_at = |place| state.order.iter().position(|shown| *shown == place);
        let (Some(from), Some(to)) = (shown_at(dragged.place), shown_at(onto)) else {
            return;
        };
        if dragged.of == (cx.entity_id(), id) && from != to {
            let column = state.order.remove(from);
            state.order.insert(to, column);
            cx.notify();
        }
    }

    /// Makes the column being resized as wide as the pointer is far from its left edge.
    fn resize_column(
        &mut self,
        id: NodeId,
        drag: &DragMoveEvent<ResizedColumn>,
        place: usize,
        cx: &mut Context<Self>,
    ) {
        let resized = *drag.drag(cx);
        let width = (drag.event.position.x - drag.bounds.left()).max(MIN_WIDTH);
        let widths = self.tables.get_mut(&id).map(|state| &mut state.widths);
        let Some(given) = widths.and_then(|widths| widths.get_mut(place)) else {
            return;
        };
        if (resized.of, resized.place) == ((cx.entity_id(), id), place) {
            *given = Some(width);
            cx.notify();
        }
    }

    /// Selects a cell, or with `extend` everything from where the selection started to
    /// that cell, and gives the table the keyboard.
    fn select_cell(
        &mut self,
        id: NodeId,
        cell: Cell,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.tables.get_mut(&id) else {
            return;
        };
        let started = state.selection.filter(|_| extend);
        state.selection = Some((started.map_or(cell, |(from, _)| from), cell));
        // Another selection: a copy that was waiting is given up.
        (state.copying, state.status) = (None, None);
        state.focus.focus(window);
        cx.notify();
    }

    /// The pointer is over a cell with the button down: a selection being made in this
    /// table reaches that cell.
    fn drag_to_cell(
        &mut self,
        id: NodeId,
        cell: Cell,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.tables.get(&id);
        let reaches = state.filter(|state| state.focus.is_focused(window));
        let reaches = reaches.and_then(|state| Some(state.selection?.1));
        if reaches.is_some_and(|reaches| reaches != cell) && !cx.has_active_drag() {
            self.select_cell(id, cell, true, window, cx);
        }
    }

    /// A key pressed while the table has the keyboard: the arrows move the selection, or
    /// with shift extend it, and the copy key copies it.
    fn table_key(
        &mut self,
        id: NodeId,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(NodeKind::Table(table)) = self.tree.node(id).map(|node| &node.kind) else {
            return;
        };
        let state = self.tables.get(&id);
        let Some(state) = state.filter(|state| state.focus.is_focused(window)) else {
            return;
        };
        let (key, modifiers) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        let (rows, columns) = match key {
            "c" if modifiers.secondary() => {
                cx.stop_propagation();
                return self.copy_cells(id, cx);
            }
            "a" if modifiers.secondary() => {
                cx.stop_propagation();
                return self.select_all_cells(id, cx);
            }
            "up" => (-1, 0),
            "down" => (1, 0),
            "left" => (0, -1),
            "right" => (0, 1),
            _ => return,
        };
        let Some((_, (row, column))) = state.selection else {
            return;
        };
        let row = row.saturating_add_signed(rows);
        let column = column.saturating_add_signed(columns);
        let last = (
            table.row_count.saturating_sub(1),
            table.columns.len().saturating_sub(1),
        );
        let cell = (row.min(last.0), column.min(last.1));
        // The row reached is brought into view.
        let at = usize::try_from(cell.0).unwrap_or(usize::MAX);
        if cell.0 < state.in_view.start {
            state.scroll.scroll_to_item(at, ScrollStrategy::Top);
        } else if cell.0 + 1 >= state.in_view.end {
            state.scroll.scroll_to_item(at, ScrollStrategy::Bottom);
        }
        cx.stop_propagation();
        self.select_cell(id, cell, modifiers.shift, window, cx);
    }

    /// Selects every cell of the table.
    fn select_all_cells(&mut self, id: NodeId, cx: &mut Context<Self>) {
        let Some(NodeKind::Table(table)) = self.tree.node(id).map(|node| &node.kind) else {
            return;
        };
        let last = (
            table.row_count.checked_sub(1),
            table.columns.len().checked_sub(1),
        );
        if let (Some(state), (Some(row), Some(column))) = (self.tables.get_mut(&id), last) {
            state.selection = Some(((0, 0), (row, column)));
            (state.copying, state.status) = (None, None);
            cx.notify();
        }
    }

    /// Copies the selected cells: at once if the tree holds their rows, else once the
    /// plugin has given the ones that are missing, which are asked for here. Too many rows
    /// are not copied. The line under the rows says what is not done yet, or not at all.
    fn copy_cells(&mut self, id: NodeId, cx: &mut Context<Self>) {
        let Some(NodeKind::Table(table)) = self.tree.node(id).map(|node| &node.kind) else {
            return;
        };
        let (Some(held), Some(state)) = (self.tree.rows(id), self.tables.get_mut(&id)) else {
            return;
        };
        let Some((rows, columns)) = state.selected() else {
            return;
        };
        let count = rows.end() - rows.start() + 1;
        cx.notify();
        if count > COPY_LIMIT {
            let said =
                format!("{count} rows are selected: at most {COPY_LIMIT} are copied at once");
            (state.copying, state.status) = (None, Some(said.into()));
            return;
        }
        let shown = state.columns(table);
        let places = shown.get(columns).unwrap_or_default().iter();
        state.copying = Some((rows.clone(), places.map(|&(place, _)| place).collect()));
        let Some(missing) = held.missing(*rows.start()..rows.end() + 1) else {
            return self.finish_copy(id, false, cx);
        };
        state.status = Some(format!("Loading {count} rows to copy…").into());
        for first in missing.clone().step_by(COPY_PAGE as usize) {
            let count = COPY_PAGE.min(missing.end - first) as u32;
            cx.emit(Event::RowsNeeded {
                node: id,
                first,
                count,
            });
        }
    }

    /// Makes the copy that is waiting, if the tree now holds every row of it: tab-separated
    /// text, a line per row. `waited` says the user was told to wait, and is now told it
    /// is done.
    fn finish_copy(&mut self, id: NodeId, waited: bool, cx: &mut Context<Self>) {
        let (Some(held), Some(state)) = (self.tree.rows(id), self.tables.get_mut(&id)) else {
            return;
        };
        let Some((rows, places)) = &state.copying else {
            return;
        };
        let lines = rows.clone().map(|row| {
            let cells = held.row(row)?;
            // A tab or a line break inside a cell would read as another cell or row.
            let text = |place: &usize| {
                let cell = cells.get(*place);
                cell.map(|cell| cell.replace(['\t', '\n', '\r'], " "))
            };
            let line = places.iter().map(|place| text(place).unwrap_or_default());
            Some(line.collect::<Vec<_>>().join("\t"))
        });
        let Some(lines) = lines.collect::<Option<Vec<_>>>() else {
            return;
        };
        let said = format!("Copied {} rows", lines.len());
        cx.write_to_clipboard(ClipboardItem::new_string(lines.join("\n")));
        (state.copying, state.status) = (None, waited.then(|| said.into()));
        cx.notify();
    }

    /// What the line under the rows of a table says, if it is shown.
    #[cfg(test)]
    pub(crate) fn table_status(&self, id: NodeId) -> Option<String> {
        let status = self.tables.get(&id)?.status.as_ref();
        status.map(ToString::to_string)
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
        let Some(state) = self.tables.get(&id) else {
            return div().into_any_element();
        };
        let sortable = table.sortable;
        let of = (cx.entity_id(), id);
        let hover = colors.list_selection_background;
        let columns = state.columns(table);
        let titles = columns.iter().map(|&(place, width)| {
            let column = &table.columns[place];
            let index = place as u32;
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
            let dragged = DraggedColumn {
                of,
                place,
                title: column.title.clone().into(),
            };
            // Over the title, so a press on it resizes: it does not sort or move.
            let edge = div()
                .id(("ui-table-edge", place))
                .debug_selector(|| format!("ui-table-{id}-edge-{place}"))
                .absolute()
                .top_0()
                .right_0()
                .h_full()
                .w(EDGE)
                .cursor_col_resize()
                .occlude()
                .on_drag(ResizedColumn { of, place }, |_, _, _, cx| cx.new(|_| Empty));
            cell(width)
                .id(("ui-table-title", place))
                .relative()
                .debug_selector(|| format!("ui-table-{id}-title-{place}"))
                .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                .drag_over::<DraggedColumn>(move |style, _, _, _| style.bg(hover))
                .on_drop(
                    cx.listener(move |this, dragged: &DraggedColumn, _window, cx| {
                        this.move_column(id, dragged, place, cx);
                    }),
                )
                .on_drag_move(cx.listener(
                    move |this, drag: &DragMoveEvent<ResizedColumn>, _window, cx| {
                        this.resize_column(id, drag, place, cx);
                    },
                ))
                .child(edge)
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
        let header = row(cx)
            .border_b_1()
            .border_color(colors.border)
            .text_color(colors.text_muted)
            .children(titles.collect::<Vec<_>>());
        let filters = (!state.filters.is_empty()).then(|| {
            let fields = columns.iter().map(|&(place, width)| {
                let field = state.filters.get(place).map(|field| {
                    div()
                        .px_1()
                        .rounded_sm()
                        .bg(colors.input_background)
                        .child(field.editor.clone())
                });
                cell(width)
                    .debug_selector(|| format!("ui-table-{id}-filter-{place}"))
                    .children(field)
            });
            row(cx).h(FILTER_HEIGHT).children(fields)
        });
        let row_count = usize::try_from(table.row_count).unwrap_or(usize::MAX);
        let rows = uniform_list(
            ("ui-table", id as usize),
            row_count,
            cx.processor(move |this, range, _window, cx| this.render_table_rows(id, range, cx)),
        )
        .flex_1();
        let scroll = state.scroll.clone();
        div()
            .id(("ui-table-node", id as usize))
            .track_focus(&state.focus)
            .on_key_down(cx.listener(move |this, event, window, cx| {
                this.table_key(id, event, window, cx);
            }))
            // Edit > Copy, which is not a key.
            .on_action(cx.listener(move |this, _: &xm_editor::Copy, _window, cx| {
                this.copy_cells(id, cx);
            }))
            .on_action(
                cx.listener(move |this, _: &xm_editor::SelectAll, _window, cx| {
                    this.select_all_cells(id, cx);
                }),
            )
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .children(table.header.then_some(header))
            .children(filters)
            .child(rows.track_scroll(scroll))
            .children(state.status.clone().map(|status| {
                row(cx)
                    .px_2()
                    .border_t_1()
                    .border_color(colors.border)
                    .text_color(colors.text_muted)
                    .child(status)
            }))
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
        let colors = xm_theme::colors(cx);
        let Some(state) = self.tables.get_mut(&id) else {
            return Vec::new();
        };
        // The list also draws its first row alone, to measure it, before it draws the rows
        // in view: what the view needs is settled once, after the frame, from the range
        // given last.
        state.in_view = in_view.clone();
        if !std::mem::replace(&mut state.settling, true) {
            let view = cx.entity().downgrade();
            cx.defer(move |cx| drop(view.update(cx, |view, cx| view.ask_for_rows(id, cx))));
        }
        let (columns, selected) = (state.columns(&table), state.selected());
        // A cell of a row, loaded or not: selected by a press, or by dragging over it.
        let cell_at = |row: u64, column: usize, width| {
            let selected = selected.as_ref();
            let chosen = selected
                .is_some_and(|(rows, columns)| rows.contains(&row) && columns.contains(&column));
            let at = (row, column);
            cell(width)
                .debug_selector(|| format!("ui-table-{id}-cell-{row}-{column}"))
                .when(chosen, |cell| cell.bg(colors.list_selection_background))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.select_cell(id, at, event.modifiers.shift, window, cx);
                    }),
                )
                .on_mouse_move(
                    cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                        if event.pressed_button == Some(MouseButton::Left) {
                            this.drag_to_cell(id, at, window, cx);
                        }
                    }),
                )
        };
        let shown = columns.iter().enumerate();
        let rows = in_view.map(|index| match self.tree.row(id, index) {
            Some(cells) => {
                let cells = shown.clone().map(|(column, &(place, width))| {
                    let text = cells.get(place).cloned().unwrap_or_default();
                    cell_at(index, column, width).child(SharedString::from(text))
                });
                row(cx)
                    .debug_selector(|| format!("ui-table-{id}-row-{index}"))
                    .children(cells)
            }
            None => {
                let cells = shown
                    .clone()
                    .map(|(column, &(_, width))| cell_at(index, column, width).child("…"));
                row(cx)
                    .debug_selector(|| format!("ui-table-{id}-missing-{index}"))
                    .text_color(colors.text_muted)
                    .children(cells)
            }
        });
        rows.map(IntoElement::into_any_element).collect()
    }

    /// Asks for the pages around the rows drawn last that are not all there and were not
    /// asked for yet, and forgets the rows and the requests far from view.
    fn ask_for_rows(&mut self, id: NodeId, cx: &mut Context<Self>) {
        let row_count = match self.tree.node(id).map(|node| &node.kind) {
            Some(NodeKind::Table(table)) => table.row_count,
            _ => return,
        };
        let (Some(held), Some(state)) = (self.tree.rows_mut(id), self.tables.get_mut(&id)) else {
            return;
        };
        state.settling = false;
        let in_view = state.in_view.clone();
        let rows_of = |page: u64| page * PAGE..((page + 1) * PAGE).min(row_count);
        // Nothing is forgotten while a copy waits for rows: it may need those.
        if state.copying.is_none() {
            let keep = in_view.start.saturating_sub(KEEP)..in_view.end.saturating_add(KEEP);
            held.forget_outside(keep.clone());
            state.asked.retain(|page| {
                let rows = rows_of(*page);
                rows.start < keep.end && keep.start < rows.end
            });
        }
        let wanted = in_view.start.saturating_sub(MARGIN)..(in_view.end + MARGIN).min(row_count);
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

/// A row of the table, or its header: cells side by side.
fn row(cx: &gpui::App) -> Div {
    div()
        .flex()
        .w_full()
        .h(xm_theme::sizes(cx).row_height)
        .items_center()
        .min_w_0()
}

/// A cell of a column: as wide as the column if it has a width, else a share of the rest.
fn cell(width: Option<Pixels>) -> Div {
    let cell = div().px_2().overflow_hidden().whitespace_nowrap();
    match width {
        Some(width) => cell.w(width).flex_none(),
        None => cell.flex_1().min_w_0(),
    }
}
