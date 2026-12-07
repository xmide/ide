//! Draws a [`UiTree`] with GPUI and reports what the user does in it.

use std::collections::HashMap;

use gpui::{
    AnyElement, Context, Entity, EventEmitter, SharedString, Subscription, Window, div, prelude::*,
    px,
};
use xm_editor::{Editor, EditorEvent};
use xm_theme::ThemeColors;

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
    tree: UiTree,
    /// One per text-input node, by node id, kept for as long as the node exists: this is
    /// what lets the typed text, the cursor and the focus survive changes around it.
    inputs: HashMap<NodeId, InputState>,
}

impl EventEmitter<Event> for TreeView {}

impl TreeView {
    /// # Errors
    /// If the tree is malformed.
    pub fn new(tree: Tree, window: &mut Window, cx: &mut Context<Self>) -> Result<Self, TreeError> {
        let mut view = Self {
            tree: UiTree::new(tree)?,
            inputs: HashMap::new(),
        };
        view.sync_inputs(window, cx);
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
                .gap(px(6.0))
                .min_w_0()
                .min_h_0()
                .when(in_row, |this| this.flex_1())
                .children(self.render_children(node, false, colors, cx))
                .into_any_element(),
            NodeKind::Row => div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .min_w_0()
                .children(self.render_children(node, true, colors, cx))
                .into_any_element(),
            NodeKind::Text(text) => div().child(SharedString::from(text)).into_any_element(),
            NodeKind::Button(label) => div()
                .id(element_id("ui-button"))
                .debug_selector(|| format!("ui-node-{id}"))
                .flex_none()
                .px(px(10.0))
                .py(px(3.0))
                .rounded_sm()
                .bg(colors.button_background)
                .text_color(colors.button_foreground)
                .cursor_pointer()
                .hover(|this| this.opacity(0.85))
                .on_click(cx.listener(move |_, _, _window, cx| cx.emit(Event::Click(id))))
                .child(SharedString::from(label))
                .into_any_element(),
            NodeKind::TextInput(_) => div()
                .debug_selector(|| format!("ui-node-{id}"))
                .px_2()
                .py_1()
                .rounded_sm()
                .bg(colors.input_background)
                .when(in_row, |this| this.flex_1().min_w(px(40.0)))
                .children(self.inputs.get(&id).map(|input| input.editor.clone()))
                .into_any_element(),
            // Only what the table is, for now: its rows are not drawn yet.
            NodeKind::Table(table) => {
                let titles: Vec<_> = table.columns.iter().map(|c| c.title.as_str()).collect();
                let summary = format!("{} ({} rows)", titles.join(" | "), table.row_count);
                div().child(SharedString::from(summary)).into_any_element()
            }
            NodeKind::List => {
                let hover = colors.list_selection_background;
                let items = self.tree.children(id).map(|item| {
                    let item_id = item.id;
                    div()
                        .id(("ui-list-item", item_id as usize))
                        .debug_selector(|| format!("ui-node-{item_id}"))
                        .px_2()
                        .py(px(2.0))
                        .rounded_sm()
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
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
        cx.update(|cx| {
            xm_theme::init(cx);
            let mut registry = ActionRegistry::new();
            xm_editor::register_actions(&mut registry).unwrap();
            let keymap = xm_editor::bind_default_keys(Keymap::new());
            keymap.install(&registry, cx).unwrap();
        });
        let (view, cx) =
            cx.add_window_view(|window, cx| TreeView::new(sample(), window, cx).unwrap());
        let events = Events::default();
        let seen = events.clone();
        cx.update(|_, cx| {
            cx.subscribe(&view, move |_, event: &Event, _| {
                seen.borrow_mut().push(event.clone())
            })
            .detach();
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
}
