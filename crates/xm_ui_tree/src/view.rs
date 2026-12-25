//! Draws a [`UiTree`] with GPUI and reports what the user does in it.

use std::collections::HashMap;

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, Font, Pixels, SharedString, Subscription,
    Window, div, prelude::*, px,
};
use xm_editor::settings::observe_settings;
use xm_editor::{Editor, EditorEvent, EditorOptions};
use xm_theme::ThemeColors;

#[cfg(test)]
use crate::TableSort;
use crate::canvas::CanvasState;
use crate::code::CodeState;
use crate::image::ImageState;
use crate::markdown_view::MarkdownState;
use crate::table::TableState;
use crate::{Event, Node, NodeId, NodeKind, Patch, TextInput, Tree, TreeError, UiTree};

/// What a text-input node keeps while it exists: the field the user types in.
struct InputState {
    editor: Entity<Editor>,
    /// The value the plugin gave last. The field's text is replaced only when the plugin
    /// gives another one, not every time the tree changes.
    given: String,
    /// The field's text as last reported, so only real changes are reported.
    text: String,
    _subscription: Subscription,
}

/// A view showing one plugin view's tree. It emits an [`Event`] for every click on a button
/// or list item and every edit of a text input; its owner sends them to the plugin and gives
/// the plugin's patches to [`TreeView::apply`].
pub struct TreeView {
    pub(crate) tree: UiTree,
    /// One per text-input node, by node id, kept for as long as the node exists: this is
    /// what lets the typed text, the cursor and the focus survive changes around it.
    inputs: HashMap<NodeId, InputState>,
    /// One per table node, by node id: where it is scrolled to and what was asked for.
    pub(crate) tables: HashMap<NodeId, TableState>,
    /// One per image node, by node id: its picture.
    pub(crate) images: HashMap<NodeId, ImageState>,
    /// One per markdown node, by node id: its text as it was read, and its selection.
    pub(crate) markdowns: HashMap<NodeId, MarkdownState>,
    /// One per code node, by node id: the editor its text is in.
    pub(crate) codes: HashMap<NodeId, CodeState>,
    /// One per canvas node, by node id: what was built of its drawing.
    pub(crate) canvases: HashMap<NodeId, CanvasState>,
    /// The font around the view, as of this draw.
    pub(crate) font: Font,
    pub(crate) font_size: Pixels,
    /// The font of code: the editor's, in the settings of the window.
    pub(crate) code_font: SharedString,
    _settings: [Option<Subscription>; 2],
}

impl EventEmitter<Event> for TreeView {}

fn code_font(window: &Window, cx: &App) -> SharedString {
    EditorOptions::of_window(window.window_handle().window_id(), None, cx).font_family
}

impl TreeView {
    /// # Errors
    /// If the tree is malformed.
    pub fn new(tree: Tree, window: &mut Window, cx: &mut Context<Self>) -> Result<Self, TreeError> {
        let mut view = Self {
            tree: UiTree::new(tree)?,
            inputs: HashMap::new(),
            tables: HashMap::new(),
            images: HashMap::new(),
            markdowns: HashMap::new(),
            codes: HashMap::new(),
            canvases: HashMap::new(),
            font: window.text_style().font(),
            font_size: window.rem_size(),
            code_font: code_font(window, cx),
            _settings: observe_settings(cx, |_, cx| cx.notify()),
        };
        cx.on_release(|view, cx| view.forget_images(cx)).detach();
        cx.observe_global::<xm_markdown::CodeHighlighter>(|view, cx| {
            view.highlight_markdowns(cx);
            view.colour_codes(cx);
        })
        .detach();
        view.sync_inputs(window, cx);
        view.sync_tables(window, cx);
        view.sync_images(window, cx);
        view.sync_markdowns(cx);
        view.sync_codes(window, cx);
        view.sync_canvases(cx);
        Ok(view)
    }

    /// The tree on screen.
    #[must_use]
    pub fn tree(&self) -> &UiTree {
        &self.tree
    }

    /// The text of a text-input node as the user sees it now.
    #[must_use]
    pub fn input_text(&self, id: NodeId) -> Option<&str> {
        self.inputs.get(&id).map(|input| input.text.as_str())
    }

    /// Changes the tree with a batch of patches and redraws.
    ///
    /// # Errors
    /// If the batch would leave the tree malformed; nothing changes then.
    pub fn apply(
        &mut self,
        patches: impl IntoIterator<Item = Patch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), TreeError> {
        self.tree.apply(patches)?;
        self.sync_inputs(window, cx);
        self.sync_tables(window, cx);
        self.sync_images(window, cx);
        self.sync_markdowns(cx);
        self.sync_codes(window, cx);
        self.sync_canvases(cx);
        cx.notify();
        Ok(())
    }

    /// Makes `inputs` match the tree's text-input nodes: a field for each new node, a new
    /// text where the plugin gave another value, nothing left for nodes that are gone.
    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted: Vec<(NodeId, TextInput)> = self
            .tree
            .nodes()
            .filter_map(|node| match &node.kind {
                NodeKind::TextInput(input) => Some((node.id, input.clone())),
                _ => None,
            })
            .collect();
        self.inputs
            .retain(|id, _| wanted.iter().any(|(wanted, _)| wanted == id));

        for (id, wanted) in wanted {
            let input = self.inputs.entry(id).or_insert_with(|| {
                let editor = cx.new(|cx| Editor::single_line(window, cx));
                let subscription = cx.subscribe(&editor, move |view, editor, event, cx| {
                    if matches!(event, EditorEvent::Edited) {
                        view.input_edited(id, editor.read(cx).buffer().text(), cx);
                    }
                });
                InputState {
                    editor,
                    given: String::new(),
                    text: String::new(),
                    _subscription: subscription,
                }
            });
            if input.given != wanted.value {
                input.given.clone_from(&wanted.value);
                // Recorded before the field changes, so this is not reported as an edit.
                input.text.clone_from(&wanted.value);
                let document = input.editor.read(cx).document().clone();
                document.update(cx, |document, cx| document.reload(&wanted.value, cx));
            }
            input.editor.update(cx, |editor, cx| {
                editor.set_placeholder(wanted.placeholder.unwrap_or_default());
                cx.notify();
            });
        }
    }

    /// The text of a field may have changed: reports it if it did.
    fn input_edited(&mut self, id: NodeId, text: String, cx: &mut Context<Self>) {
        let Some(input) = self.inputs.get_mut(&id) else {
            return;
        };
        if input.text != text {
            input.text.clone_from(&text);
            cx.emit(Event::InputChanged {
                node: id,
                value: text,
            });
        }
    }

    /// The element for a node and everything below it. `in_row` says whether its parent
    /// places its children side by side, which decides in which direction it may grow.
    fn render_node(
        &self,
        node: &Node,
        in_row: bool,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = node.id;
        let element_id = |name: &'static str| (name, id as usize);
        match &node.kind {
            NodeKind::Column => div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .min_w_0()
                .min_h_0()
                // A table, a code, or a canvas without one, has no height of its own: the
                // column takes the room there is, and it what the other children leave.
                .when(in_row || self.has_filling(node), |this| this.flex_1())
                .children(self.render_children(node, false, colors, cx))
                .into_any_element(),
            NodeKind::Row => div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .children(self.render_children(node, true, colors, cx))
                .into_any_element(),
            NodeKind::Text(text) => div().child(SharedString::from(text)).into_any_element(),
            NodeKind::Button(label) => xm_theme::button(true, cx)
                .id(element_id("ui-button"))
                .debug_selector(|| format!("ui-node-{id}"))
                .hover(|this| this.opacity(0.85))
                .on_click(cx.listener(move |_, _, _window, cx| cx.emit(Event::Click(id))))
                .child(SharedString::from(label))
                .into_any_element(),
            NodeKind::TextInput(_) => xm_theme::field(cx)
                .debug_selector(|| format!("ui-node-{id}"))
                .when(in_row, |this| this.flex_1().min_w(px(40.0)))
                .children(self.inputs.get(&id).map(|input| {
                    let editor = input.editor.clone();
                    div().flex_1().min_w_0().child(editor)
                }))
                .into_any_element(),
            NodeKind::Table(table) => self.render_table(id, table, colors, cx),
            NodeKind::Image(_) => self.render_image(id, colors),
            NodeKind::Canvas(canvas) => self.render_canvas(id, canvas, colors, cx),
            NodeKind::Code(_) => self.render_code(id, in_row, colors),
            NodeKind::Markdown(_) => self.render_markdown(id, in_row, colors, cx),
            NodeKind::List => {
                let hover = colors.list_selection_background;
                let items = self.tree.children(id).map(|item| {
                    let item_id = item.id;
                    div()
                        .id(("ui-list-item", item_id as usize))
                        .debug_selector(|| format!("ui-node-{item_id}"))
                        .px_2()
                        .py(px(3.0))
                        .rounded(xm_theme::CONTROL_RADIUS)
                        .cursor_pointer()
                        .hover(move |this| this.bg(hover))
                        .on_click(
                            cx.listener(move |_, _, _window, cx| cx.emit(Event::Click(item_id))),
                        )
                        .child(self.render_node(item, false, colors, cx))
                });
                let items: Vec<_> = items.collect();
                div()
                    .id(element_id("ui-list"))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_y_scroll()
                    .children(items)
                    .into_any_element()
            }
        }
    }

    /// Whether one of the node's children takes the height there is.
    fn has_filling(&self, node: &Node) -> bool {
        let mut children = self.tree.children(node.id);
        children.any(|child| match &child.kind {
            NodeKind::Table(_) | NodeKind::Code(_) => true,
            NodeKind::Canvas(canvas) => canvas.height.is_none(),
            _ => false,
        })
    }

    fn render_children(
        &self,
        node: &Node,
        in_row: bool,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let children = self.tree.children(node.id);
        children
            .map(|child| self.render_node(child, in_row, colors, cx))
            .collect()
    }
}

impl Render for TreeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let around = window.text_style();
        self.font = around.font();
        let code_font = code_font(window, cx);
        if self.code_font != code_font {
            self.code_font = code_font;
            self.forget_told_sizes();
        }
        self.font_size = around.font_size.to_pixels(window.rem_size());
        div()
            .size_full()
            .flex()
            .flex_col()
            .p(px(8.0))
            .text_color(colors.text)
            .child(self.render_node(self.tree.root(), false, &colors, cx))
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use xm_actions::{ActionRegistry, Keymap};

    use super::*;

    fn node(id: NodeId, kind: NodeKind, children: &[NodeId]) -> Node {
        Node {
            id,
            kind,
            children: children.to_vec(),
        }
    }

    fn text(id: NodeId, text: &str) -> Node {
        node(id, NodeKind::Text(text.into()), &[])
    }

    fn input(id: NodeId, value: &str) -> Node {
        let input = TextInput {
            value: value.into(),
            placeholder: Some("Your name".into()),
        };
        node(id, NodeKind::TextInput(input), &[])
    }

    /// A column (1) of: a row (7) with a text input (2) and a button (3), a text (8) and a
    /// list (4) of two texts (5, 6).
    fn sample() -> Tree {
        Tree {
            root: 1,
            nodes: vec![
                node(1, NodeKind::Column, &[7, 8, 4]),
                node(7, NodeKind::Row, &[2, 3]),
                input(2, ""),
                node(3, NodeKind::Button("Greet".into()), &[]),
                text(8, ""),
                node(4, NodeKind::List, &[5, 6]),
                text(5, "one"),
                text(6, "two"),
            ],
        }
    }

    type Events = Rc<RefCell<Vec<Event>>>;

    /// A window showing the sample tree, and the events its view emits from now on.
    fn open(cx: &mut TestAppContext) -> (Entity<TreeView>, Events, &mut VisualTestContext) {
        open_tree(sample(), cx)
    }

    fn open_tree(
        tree: Tree,
        cx: &mut TestAppContext,
    ) -> (Entity<TreeView>, Events, &mut VisualTestContext) {
        cx.update(|cx| {
            xm_theme::init(cx);
            let mut registry = ActionRegistry::new();
            xm_editor::register_actions(&mut registry).unwrap();
            let keymap = xm_editor::bind_default_keys(Keymap::new());
            keymap.install(&registry, cx).unwrap();
        });
        let events = Events::default();
        let seen = events.clone();
        // Listening from before the first draw, as the view's owner does: a table asks for
        // its rows while it is drawn.
        let (view, cx) = cx.add_window_view(|window, cx| {
            cx.subscribe(&cx.entity(), move |_, _, event: &Event, _| {
                seen.borrow_mut().push(event.clone());
            })
            .detach();
            TreeView::new(tree, window, cx).unwrap()
        });
        (view, events, cx)
    }

    fn click(selector: &'static str, cx: &mut VisualTestContext) {
        let bounds = cx.debug_bounds(selector).expect("the node is drawn");
        cx.simulate_click(bounds.center(), Modifiers::default());
    }

    fn apply(view: &Entity<TreeView>, patch: Patch, cx: &mut VisualTestContext) {
        view.update_in(cx, |view, window, cx| view.apply([patch], window, cx))
            .unwrap();
        cx.run_until_parked();
    }

    fn input_text(view: &Entity<TreeView>, cx: &mut VisualTestContext) -> Option<String> {
        view.read_with(cx, |view, _| view.input_text(2).map(str::to_owned))
    }

    #[gpui::test]
    fn a_field_and_a_button_side_by_side_line_up(cx: &mut TestAppContext) {
        cx.update(xm_theme::init);
        let build = |window: &mut Window, cx: &mut Context<TreeView>| {
            TreeView::new(sample(), window, cx).unwrap()
        };
        let (_view, cx) = cx.add_window_view(build);
        cx.run_until_parked();
        let [field, button] = ["ui-node-2", "ui-node-3"].map(|it| cx.debug_bounds(it).unwrap());
        assert_eq!(
            (field.top(), field.bottom()),
            (button.top(), button.bottom())
        );
        assert!(field.size.width > px(0.0) && field.right() <= button.left());
    }

    #[gpui::test]
    fn clicks_on_buttons_and_list_items_are_reported(cx: &mut TestAppContext) {
        let (_view, events, cx) = open(cx);
        click("ui-node-3", cx);
        click("ui-node-6", cx);
        click("ui-node-5", cx);
        assert_eq!(
            *events.borrow(),
            [Event::Click(3), Event::Click(6), Event::Click(5)]
        );
    }

    #[gpui::test]
    fn a_text_input_reports_edits_and_keeps_its_state_across_patches(cx: &mut TestAppContext) {
        let (view, events, cx) = open(cx);
        let changed = |value: &str| Event::InputChanged {
            node: 2,
            value: value.into(),
        };

        click("ui-node-2", cx);
        cx.simulate_input("Ad");
        assert_eq!(*events.borrow(), [changed("A"), changed("Ad")]);
        assert_eq!(input_text(&view, cx).as_deref(), Some("Ad"));

        // Another node changes, as after a click on Greet: the field keeps its text, its
        // cursor and the focus, so typing goes on where it was.
        apply(&view, Patch::SetNode(text(8, "Hello, Ad")), cx);
        cx.simulate_input("a");
        assert_eq!(events.borrow().last(), Some(&changed("Ada")));

        // The plugin sets the field's node again with the value it gave before: nothing to
        // take. With another value: the field shows it, and that is not reported as an edit.
        events.borrow_mut().clear();
        apply(&view, Patch::SetNode(input(2, "")), cx);
        assert_eq!(input_text(&view, cx).as_deref(), Some("Ada"));
        apply(&view, Patch::SetNode(input(2, "Bob")), cx);
        assert_eq!(input_text(&view, cx).as_deref(), Some("Bob"));
        assert!(events.borrow().is_empty(), "{:?}", events.borrow());

        // A refused batch changes nothing; a field whose node is gone is forgotten.
        let before = view.read_with(cx, |view, _| view.tree().clone());
        let refused = view.update_in(cx, |view, window, cx| {
            view.apply([Patch::RemoveNode(2)], window, cx)
        });
        assert_eq!(
            refused,
            Err(TreeError::MissingChild {
                parent: 7,
                child: 2
            })
        );
        assert_eq!(view.read_with(cx, |view, _| view.tree().clone()), before);
        apply(&view, Patch::SetNode(node(7, NodeKind::Row, &[3])), cx);
        assert_eq!(input_text(&view, cx), None);
    }

    /// A column (1) with a text (2) and a table (3) of two columns and `row_count` rows.
    fn with_table(row_count: u64, version: u64) -> Tree {
        let column = |title: &str, width| crate::TableColumn {
            title: title.into(),
            width,
        };
        let table = crate::Table {
            columns: vec![column("n", Some(80)), column("name", None)],
            row_count,
            header: true,
            version,
            ..Default::default()
        };
        Tree {
            root: 1,
            nodes: vec![
                node(1, NodeKind::Column, &[2, 3]),
                text(2, "Results"),
                node(3, NodeKind::Table(table), &[]),
            ],
        }
    }

    /// The rows `first..first + count` of the table, as its plugin would give them.
    fn rows(first: u64, count: u64) -> Patch {
        let row = |row: u64| vec![row.to_string(), format!("row {row}")];
        Patch::SetRows {
            node: 3,
            first,
            rows: (first..first + count).map(row).collect(),
        }
    }

    /// The rows asked for since the last call, as `first..end`.
    fn asked(events: &Events, cx: &mut VisualTestContext) -> Vec<std::ops::Range<u64>> {
        cx.run_until_parked();
        let events = std::mem::take(&mut *events.borrow_mut());
        let asked = events.into_iter().map(|event| match event {
            Event::RowsNeeded {
                node: 3,
                first,
                count,
            } => first..first + u64::from(count),
            other => panic!("{other:?}"),
        });
        asked.collect()
    }

    #[gpui::test]
    fn a_table_asks_for_the_rows_around_what_is_in_view_once(cx: &mut TestAppContext) {
        let (view, events, cx) = open_tree(with_table(1_000_000, 1), cx);
        let drawn = |selector: &'static str, cx: &mut VisualTestContext| {
            cx.debug_bounds(selector).is_some()
        };

        // The first rows are in view: their pages are asked for, and they show as not
        // loaded. Drawing again asks nothing more.
        let first = asked(&events, cx);
        assert_eq!(first.first(), Some(&(0..100)));
        assert!(first.iter().all(|rows| rows.end <= 300), "{first:?}");
        assert!(drawn("ui-table-3-missing-0", cx) && !drawn("ui-table-3-row-0", cx));
        view.update(cx, |_, cx| cx.notify());
        assert_eq!(asked(&events, cx), []);

        // Given, they are drawn; rows that are still to come stay as they were.
        apply(&view, rows(0, 20), cx);
        assert!(drawn("ui-table-3-row-0", cx) && drawn("ui-table-3-row-19", cx));
        assert!(drawn("ui-table-3-missing-20", cx));
        assert_eq!(asked(&events, cx), []);

        // Far away, other pages are needed, and the rows left behind are forgotten.
        view.update(cx, |view, cx| view.scroll_table_to(3, 500_000, cx));
        let far = asked(&events, cx);
        assert!(far.contains(&(500_000..500_100)), "{far:?}");
        assert!(far.iter().all(|rows| rows.start >= 499_900), "{far:?}");
        assert!(drawn("ui-table-3-missing-500000", cx));
        view.read_with(cx, |view, _| {
            assert!(view.tree().rows(3).unwrap().is_empty())
        });

        // Back at the top, what was forgotten is asked for again.
        view.update(cx, |view, cx| view.scroll_table_to(3, 0, cx));
        assert_eq!(asked(&events, cx).first(), Some(&(0..100)));

        // Other data in the same table: everything in view is asked for anew.
        apply(&view, rows(0, 100), cx);
        assert_eq!(asked(&events, cx).iter().find(|rows| rows.start == 0), None);
        apply(&view, Patch::SetTree(with_table(1_000_000, 2)), cx);
        assert_eq!(asked(&events, cx).first(), Some(&(0..100)));
    }

    /// The table of `with_table`, of ten rows, that can be sorted and filtered.
    fn sorted(version: u64, sorted_by: Option<TableSort>) -> Node {
        let mut table = with_table(10, version).nodes.remove(2);
        if let NodeKind::Table(table) = &mut table.kind {
            (table.sortable, table.filterable, table.sorted_by) = (true, true, sorted_by);
        }
        table
    }

    /// What was asked of the plugin since the last call, the rows aside.
    fn requests(events: &Events, cx: &mut VisualTestContext) -> Vec<Event> {
        cx.run_until_parked();
        let mut events = std::mem::take(&mut *events.borrow_mut());
        events.retain(|event| !matches!(event, Event::RowsNeeded { .. }));
        events
    }

    #[gpui::test]
    fn a_click_on_a_column_title_asks_for_the_next_order(cx: &mut TestAppContext) {
        // A table that is not sortable asks nothing.
        let (view, events, cx) = open_tree(with_table(10, 1), cx);
        click("ui-table-3-title-0", cx);
        assert_eq!(requests(&events, cx), []);

        let by = |column, descending| Some(TableSort { column, descending });
        let asked = |sort| vec![Event::SortRequested { node: 3, sort }];
        // Unsorted: ascending. Nothing is sorted until the plugin sets the node, so a
        // request it does not follow is made again by the next click.
        apply(&view, Patch::SetNode(sorted(1, None)), cx);
        click("ui-table-3-title-0", cx);
        click("ui-table-3-title-0", cx);
        assert_eq!(
            requests(&events, cx),
            [asked(by(0, false)), asked(by(0, false))].concat()
        );
        // Ascending: descending, and ascending for another column. Descending: unsorted.
        apply(&view, Patch::SetNode(sorted(2, by(0, false))), cx);
        click("ui-table-3-title-0", cx);
        click("ui-table-3-title-1", cx);
        assert_eq!(
            requests(&events, cx),
            [asked(by(0, true)), asked(by(1, false))].concat()
        );
        apply(&view, Patch::SetNode(sorted(3, by(0, true))), cx);
        click("ui-table-3-title-0", cx);
        assert_eq!(requests(&events, cx), asked(None));
    }

    #[gpui::test]
    fn a_filter_field_reports_edits_and_keeps_its_text(cx: &mut TestAppContext) {
        let (view, events, cx) = open_tree(with_table(10, 1), cx);
        assert!(cx.debug_bounds("ui-table-3-filter-1").is_none());
        apply(&view, Patch::SetNode(sorted(1, None)), cx);
        let asked = |text: &str| Event::FilterRequested {
            node: 3,
            column: 1,
            text: text.into(),
        };

        click("ui-table-3-filter-1", cx);
        cx.simulate_input("ro");
        assert_eq!(requests(&events, cx), [asked("r"), asked("ro")]);

        // The plugin follows with other data: the field keeps its text and the focus.
        apply(&view, Patch::SetNode(sorted(2, None)), cx);
        cx.simulate_input("w");
        assert_eq!(requests(&events, cx), [asked("row")]);
    }

    /// Presses at `from`, moves to `to` and lets go there.
    fn drag(
        from: gpui::Point<gpui::Pixels>,
        to: gpui::Point<gpui::Pixels>,
        cx: &mut VisualTestContext,
    ) {
        let (left, none) = (gpui::MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_down(from, left, none);
        // A drag starts once the pointer has moved some way from where it was pressed.
        let part_way = gpui::point((from.x + to.x) / 2.0, to.y);
        cx.simulate_mouse_move(part_way, left, none);
        cx.simulate_mouse_move(to, left, none);
        cx.simulate_mouse_up(to, left, none);
        cx.run_until_parked();
    }

    #[gpui::test]
    fn columns_are_resized_and_moved_by_dragging_in_the_header(cx: &mut TestAppContext) {
        let (view, events, cx) = open_tree(with_table(10, 1), cx);
        apply(&view, Patch::SetNode(sorted(1, None)), cx);
        apply(&view, rows(0, 10), cx);
        let bounds = |selector: &'static str, cx: &mut VisualTestContext| {
            cx.debug_bounds(selector).expect("drawn")
        };
        let width = |selector, cx: &mut VisualTestContext| bounds(selector, cx).size.width;
        assert_eq!(width("ui-table-3-title-0", cx), px(80.0));

        // The edge of a title dragged 40 px to the right: the column is that much wider,
        // in the header, the filters and the rows, and nothing was asked of the plugin.
        let edge = bounds("ui-table-3-edge-0", cx).center();
        drag(edge, edge + gpui::point(px(40.0), px(0.0)), cx);
        let left = bounds("ui-table-3-title-0", cx).left();
        let wide = edge.x + px(40.0) - left;
        assert_eq!(width("ui-table-3-title-0", cx), wide);
        assert_eq!(width("ui-table-3-filter-0", cx), wide);
        assert_eq!(bounds("ui-table-3-title-1", cx).left(), left + wide);
        // Far to the left: no narrower than the least.
        let edge = bounds("ui-table-3-edge-0", cx).center();
        drag(edge, edge - gpui::point(px(500.0), px(0.0)), cx);
        assert_eq!(width("ui-table-3-title-0", cx), px(30.0));
        assert_eq!(requests(&events, cx), []);

        // The second title dragged onto the first: its column is shown first, with its
        // cells, and is still the second for the plugin.
        let (first, second) = ("ui-table-3-title-0", "ui-table-3-title-1");
        drag(bounds(second, cx).center(), bounds(first, cx).center(), cx);
        assert_eq!(bounds(second, cx).left(), left);
        assert!(bounds(first, cx).left() > left);
        assert_eq!(requests(&events, cx), []);
        click(second, cx);
        let sort = Some(TableSort {
            column: 1,
            descending: false,
        });
        assert_eq!(
            requests(&events, cx),
            [Event::SortRequested { node: 3, sort }]
        );

        // Set again with the same columns, the table keeps both; with others, neither.
        apply(&view, Patch::SetNode(sorted(2, None)), cx);
        assert_eq!(bounds(second, cx).left(), left);
        assert_eq!(width(first, cx), px(30.0));
        let mut other = sorted(3, None);
        if let NodeKind::Table(table) = &mut other.kind {
            table.columns[1].title = "label".into();
        }
        apply(&view, Patch::SetNode(other), cx);
        assert_eq!(bounds(first, cx).left(), left);
        assert_eq!(width(first, cx), px(80.0));
    }

    /// What is on the clipboard, after putting `before` there and pressing the copy key.
    fn copied(before: &str, cx: &mut VisualTestContext) -> String {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(before.into()));
        cx.simulate_keystrokes("cmd-c");
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap()
    }

    #[gpui::test]
    fn cells_are_selected_with_the_mouse_and_the_keyboard_and_copied(cx: &mut TestAppContext) {
        let (view, events, cx) = open_tree(with_table(1000, 1), cx);
        apply(&view, rows(0, 10), cx);
        let at = |selector: &'static str, cx: &mut VisualTestContext| {
            cx.debug_bounds(selector).expect("drawn").center()
        };
        let (left, none) = (gpui::MouseButton::Left, Modifiers::default());

        // Nothing selected: nothing copied. A press selects a cell; with shift, the
        // rectangle from there to the cell pressed.
        assert_eq!(copied("before", cx), "before");
        click("ui-table-3-cell-1-0", cx);
        assert_eq!(copied("", cx), "1");
        let cell = at("ui-table-3-cell-3-1", cx);
        cx.simulate_click(cell, Modifiers::shift());
        assert_eq!(copied("", cx), "1\trow 1\n2\trow 2\n3\trow 3");

        // Dragging from a cell to another selects the rectangle between them.
        let (from, to) = (at("ui-table-3-cell-5-1", cx), at("ui-table-3-cell-4-0", cx));
        cx.simulate_mouse_down(from, left, none);
        cx.simulate_mouse_move(to, left, none);
        cx.simulate_mouse_up(to, left, none);
        assert_eq!(copied("", cx), "4\trow 4\n5\trow 5");

        // The arrows move the selection and stop at the edges; with shift they extend it.
        click("ui-table-3-cell-0-0", cx);
        cx.simulate_keystrokes("up left down right right");
        assert_eq!(copied("", cx), "row 1");
        cx.simulate_keystrokes("shift-left shift-down");
        assert_eq!(copied("", cx), "1\trow 1\n2\trow 2");

        // Columns are copied as they are shown; a tab in a cell would read as two cells.
        let tabbed = Patch::SetRows {
            node: 3,
            first: 2,
            rows: vec![vec!["2".into(), "a\tb".into()]],
        };
        apply(&view, tabbed, cx);
        let (first, second) = ("ui-table-3-title-0", "ui-table-3-title-1");
        drag(at(second, cx), at(first, cx), cx);
        assert_eq!(copied("", cx), "row 1\t1\na b\t2");

        // A selection that reaches rows that are not loaded is not copied.
        cx.simulate_keystrokes("shift-down shift-down shift-down shift-down shift-down");
        cx.simulate_keystrokes("shift-down shift-down shift-down");
        assert_eq!(copied("before", cx), "before");
        // Other data: nothing is selected any more.
        apply(&view, Patch::SetTree(with_table(1000, 2)), cx);
        apply(&view, rows(0, 100), cx);
        assert_eq!(copied("before", cx), "before");
        assert_eq!(requests(&events, cx), []);
    }

    #[gpui::test]
    fn a_copy_waits_for_the_rows_that_are_not_loaded(cx: &mut TestAppContext) {
        let (view, events, cx) = open_tree(with_table(5000, 1), cx);
        apply(&view, rows(0, 10), cx);
        let status =
            |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.table_status(3));

        // From row 2 to row 4005, which is far from the rows that were given.
        click("ui-table-3-cell-2-0", cx);
        view.update(cx, |view, cx| view.scroll_table_to(3, 4000, cx));
        asked(&events, cx);
        let far = cx.debug_bounds("ui-table-3-cell-4005-1").expect("drawn");
        cx.simulate_click(far.center(), Modifiers::shift());

        // Nothing is copied yet: the rows missing are asked for, in runs, and the table
        // says it is waiting.
        assert_eq!(copied("before", cx), "before");
        // (Rows 2 to 9 were forgotten when the table was scrolled away from them.)
        assert_eq!(
            asked(&events, cx),
            [2..1002, 1002..2002, 2002..3002, 3002..4002, 4002..4006]
        );
        assert_eq!(status(cx).as_deref(), Some("Loading 4004 rows to copy…"));

        // Rows come, and none is forgotten on the way, though far from view; with the
        // last ones the copy is made.
        apply(&view, rows(2, 3008), cx);
        view.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        assert_eq!(copied("before", cx), "before");
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".into()));
        apply(&view, rows(3010, 996), cx);
        let text = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 4004);
        assert_eq!((lines[0], lines[4003]), ("2\trow 2", "4005\trow 4005"));
        assert_eq!(status(cx).as_deref(), Some("Copied 4004 rows"));

        // Another selection: the line goes. A copy that is given up is not made later.
        cx.simulate_click(far.center(), Modifiers::default());
        assert_eq!(status(cx), None);
        view.update(cx, |view, cx| view.scroll_table_to(3, 0, cx));
        cx.run_until_parked();
        click("ui-table-3-cell-0-0", cx);
        view.update(cx, |view, cx| view.scroll_table_to(3, 4900, cx));
        cx.run_until_parked();
        let far = cx.debug_bounds("ui-table-3-cell-4905-0").expect("drawn");
        cx.simulate_click(far.center(), Modifiers::shift());
        assert_eq!(copied("before", cx), "before");
        cx.simulate_click(far.center(), Modifiers::default());
        apply(&view, rows(0, 5000), cx);
        let text = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(text.as_deref(), Some("before"));
    }

    #[gpui::test]
    fn every_cell_is_selected_at_once_and_too_many_rows_are_not_copied(cx: &mut TestAppContext) {
        let (view, events, cx) = open_tree(with_table(30, 1), cx);
        apply(&view, rows(0, 30), cx);
        click("ui-table-3-cell-4-1", cx);
        cx.simulate_keystrokes("cmd-a");
        let text = copied("", cx);
        assert_eq!(text.lines().count(), 30);
        assert_eq!(text.lines().last(), Some("29\trow 29"));
        assert_eq!(view.read_with(cx, |view, _| view.table_status(3)), None);

        // A million rows: said, not copied, and not asked of the plugin.
        apply(&view, Patch::SetTree(with_table(1_000_000, 2)), cx);
        asked(&events, cx);
        click("ui-table-3-cell-4-1", cx);
        cx.simulate_keystrokes("cmd-a");
        assert_eq!(copied("before", cx), "before");
        assert_eq!(asked(&events, cx), []);
        let status = view.read_with(cx, |view, _| view.table_status(3));
        let said = "1000000 rows are selected: at most 100000 are copied at once";
        assert_eq!(status.as_deref(), Some(said));
    }

    #[gpui::test]
    fn the_arrows_bring_the_row_they_reach_into_view(cx: &mut TestAppContext) {
        let (view, _events, cx) = open_tree(with_table(1000, 1), cx);
        apply(&view, rows(0, 200), cx);
        click("ui-table-3-cell-0-0", cx);
        for _ in 0..150 {
            cx.simulate_keystrokes("down");
        }
        assert_eq!(copied("", cx), "150");
        // The row is drawn where a press finds it: the row pressed is the one selected.
        click("ui-table-3-cell-150-1", cx);
        assert_eq!(copied("", cx), "row 150");
        for _ in 0..150 {
            cx.simulate_keystrokes("up");
        }
        click("ui-table-3-cell-0-1", cx);
        assert_eq!(copied("", cx), "row 0");
    }

    #[gpui::test]
    fn far_from_the_top_rows_are_kept_and_not_asked_for_at_every_frame(cx: &mut TestAppContext) {
        let (view, events, cx) = open_tree(with_table(1_000_000, 1), cx);
        view.update(cx, |view, cx| view.scroll_table_to(3, 500_000, cx));
        let pages = asked(&events, cx);
        for page in pages.iter().filter(|page| page.start >= 499_900) {
            apply(&view, rows(page.start, page.end - page.start), cx);
        }
        // Drawn again and again: the list measures its first row each time, which must
        // not be taken for the rows in view.
        for _ in 0..3 {
            view.update(cx, |_, cx| cx.notify());
            assert_eq!(asked(&events, cx), []);
        }
        let held = view.read_with(cx, |view, _| view.tree().row(3, 500_000).is_some());
        assert!(held);
    }

    #[gpui::test]
    fn a_short_table_asks_for_the_rows_it_has(cx: &mut TestAppContext) {
        let (view, events, cx) = open_tree(with_table(30, 1), cx);
        assert_eq!(
            asked(&events, cx),
            vec![std::ops::Range { start: 0, end: 30 }]
        );
        apply(&view, rows(0, 30), cx);
        assert_eq!(asked(&events, cx), []);
        assert!(cx.debug_bounds("ui-table-3-row-29").is_some());
        assert!(cx.debug_bounds("ui-table-3-row-30").is_none());

        // No rows: nothing to ask for.
        apply(&view, Patch::SetTree(with_table(0, 2)), cx);
        assert_eq!(asked(&events, cx), []);
    }
}
