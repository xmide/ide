//! The markdown nodes of a view: lets the user select and copy their text and follow their
//! links (decision-42). `xm_markdown` reads the text and draws it.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, ClipboardItem, Context, CursorStyle, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Window, div, prelude::*,
};
use xm_markdown::{Look, Markdown, Place, is_for_the_system, link_tooltip};
use xm_theme::ThemeColors;

use crate::{Event, NodeId, NodeKind, TreeView};

/// What a markdown node keeps while it exists.
pub(crate) struct MarkdownState {
    source: String,
    text: Markdown,
    focus: FocusHandle,
    /// Where the selection started, and where it reaches.
    selection: Option<(Place, Place)>,
    /// Whether the button that started the selection is still down.
    selecting: bool,
    /// The link the button went down on, and the one under the pointer.
    pressed: Option<Arc<str>>,
    hovered: Option<Arc<str>>,
}

impl MarkdownState {
    /// The selection with its first place first, if there is something in it.
    fn selected(&self) -> Option<(Place, Place)> {
        let (one, other) = self.selection?;
        (one != other).then(|| (one.min(other), one.max(other)))
    }
}

impl TreeView {
    /// Makes `markdowns` match the tree's markdown nodes: a text is read again only when it
    /// is another one.
    pub(crate) fn sync_markdowns(&mut self, cx: &mut Context<Self>) {
        let nodes = self.tree.nodes().filter_map(|node| match &node.kind {
            NodeKind::Markdown(source) => Some((node.id, source)),
            _ => None,
        });
        let mut before = std::mem::take(&mut self.markdowns);
        for (id, source) in nodes {
            let state = before.remove(&id);
            let state = match state {
                Some(state) if state.source == *source => state,
                state => MarkdownState {
                    source: source.clone(),
                    text: Markdown::new(source, cx),
                    focus: state.map_or_else(|| cx.focus_handle(), |state| state.focus),
                    selection: None,
                    selecting: false,
                    pressed: None,
                    hovered: None,
                },
            };
            self.markdowns.insert(id, state);
        }
    }

    /// Colours the code in the texts again, as more may be known of its languages. What is
    /// selected stays so.
    pub(crate) fn highlight_markdowns(&mut self, cx: &mut Context<Self>) {
        for state in self.markdowns.values_mut() {
            if state.text.highlight_again(cx) {
                cx.notify();
            }
        }
    }

    /// The button went down in the text: a selection starts there, and the ones of other
    /// nodes go.
    fn press_markdown(
        &mut self,
        id: NodeId,
        place: Place,
        link: Option<Arc<str>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for state in self.markdowns.values_mut() {
            state.selection = None;
        }
        if let Some(state) = self.markdowns.get_mut(&id) {
            state.selection = Some((place, place));
            state.selecting = true;
            state.pressed = link;
            state.focus.focus(window);
        }
        cx.notify();
    }

    /// The pointer moved over the text.
    fn hover_markdown(
        &mut self,
        id: NodeId,
        place: Place,
        link: Option<Arc<str>>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.markdowns.get_mut(&id) else {
            return;
        };
        if let Some((_, reached)) = state.selection.as_mut().filter(|_| state.selecting)
            && *reached != place
        {
            *reached = place;
            cx.notify();
        }
        if state.hovered != link {
            state.hovered = link;
            cx.notify();
        }
    }

    /// The button went up over the text: follows the link it went down on, if it is still
    /// there and nothing was selected.
    fn release_markdown(&mut self, id: NodeId, link: Option<Arc<str>>, cx: &mut Context<Self>) {
        let Some(state) = self.markdowns.get_mut(&id) else {
            return;
        };
        let selecting = std::mem::take(&mut state.selecting);
        let pressed = state.pressed.take();
        if state.selected().is_some() {
            // Not a click on what the text is in, such as the item of a list.
            if selecting {
                cx.stop_propagation();
            }
            return;
        }
        let Some(target) = pressed.filter(|pressed| link.as_ref() == Some(pressed)) else {
            return;
        };
        cx.stop_propagation();
        if is_for_the_system(&target) {
            cx.open_url(&target);
        } else {
            let target = target.to_string();
            cx.emit(Event::LinkClicked { node: id, target });
        }
    }

    fn copy_markdown(&self, id: NodeId, cx: &mut Context<Self>) {
        let state = self.markdowns.get(&id);
        let selected = state.and_then(|state| Some((state, state.selected()?)));
        if let Some((state, (from, to))) = selected {
            let text = state.text.text_between(from, to);
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn select_all_markdown(&mut self, id: NodeId, cx: &mut Context<Self>) {
        if let Some(state) = self.markdowns.get_mut(&id)
            && let Some(end) = state.text.end()
        {
            state.selection = Some(((0, 0), end));
            cx.notify();
        }
    }

    pub(crate) fn render_markdown(
        &self,
        id: NodeId,
        in_row: bool,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(state) = self.markdowns.get(&id) else {
            return div().into_any_element();
        };
        let look = Look {
            font: &self.font,
            code_font: self.code_font.clone(),
            size: self.font_size,
            colors,
        };
        let (drawn, shown) = state.text.draw(state.selected(), &look);
        let text = Rc::new(shown);
        let (pressed, moved, released) = (text.clone(), text.clone(), text);

        div()
            .id(("ui-markdown", id as usize))
            .debug_selector(|| format!("ui-node-{id}"))
            .track_focus(&state.focus)
            .flex()
            .flex_col()
            .flex_none()
            .min_w_0()
            .when(in_row, |this| this.flex_1())
            .cursor(match state.hovered {
                Some(_) => CursorStyle::PointingHand,
                None => CursorStyle::IBeam,
            })
            .when_some(state.hovered.clone(), |this, target| {
                this.tooltip(link_tooltip(target))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if let Some(place) = pressed.place_at(event.position) {
                        let link = pressed.link_at(event.position);
                        this.press_markdown(id, place, link, window, cx);
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if let Some(place) = moved.place_at(event.position) {
                    this.hover_markdown(id, place, moved.link_at(event.position), cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseUpEvent, _, cx| {
                    this.release_markdown(id, released.link_at(event.position), cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |this, _, _, _| {
                    if let Some(state) = this.markdowns.get_mut(&id) {
                        state.selecting = false;
                    }
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if !event.keystroke.modifiers.secondary() {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "c" => this.copy_markdown(id, cx),
                    "a" => this.select_all_markdown(id, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            // The Edit menu, which is not a key.
            .on_action(cx.listener(move |this, _: &xm_editor::Copy, _, cx| {
                this.copy_markdown(id, cx);
            }))
            .on_action(cx.listener(move |this, _: &xm_editor::SelectAll, _, cx| {
                this.select_all_markdown(id, cx);
            }))
            .children(drawn)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{Entity, Modifiers, Pixels, Point, TestAppContext, VisualTestContext, point, px};

    use super::*;
    use crate::{Node, Patch, Tree};

    fn markdown(id: NodeId, text: &str) -> Node {
        Node {
            id,
            kind: NodeKind::Markdown(text.into()),
            children: Vec::new(),
        }
    }

    type Events = Rc<RefCell<Vec<Event>>>;

    /// A window with a list (1) of markdown nodes (from 2 on), and what it reports.
    fn open<'a>(
        texts: &[&str],
        cx: &'a mut TestAppContext,
    ) -> (Entity<TreeView>, Events, &'a mut VisualTestContext) {
        cx.update(xm_theme::init);
        let mut nodes: Vec<_> = (2..)
            .zip(texts)
            .map(|(id, text)| markdown(id, text))
            .collect();
        nodes.push(Node {
            id: 1,
            kind: NodeKind::List,
            children: nodes.iter().map(|node| node.id).collect(),
        });
        let events = Events::default();
        let seen = events.clone();
        let (view, cx) = cx.add_window_view(|window, cx| {
            cx.subscribe(&cx.entity(), move |_, _, event: &Event, _| {
                seen.borrow_mut().push(event.clone());
            })
            .detach();
            TreeView::new(Tree { root: 1, nodes }, window, cx).unwrap()
        });
        (view, events, cx)
    }

    /// A point in the first characters of a node, and one past the end of its text.
    fn ends(selector: &'static str, cx: &mut VisualTestContext) -> [Point<Pixels>; 2] {
        let bounds = cx.debug_bounds(selector).expect("the node is drawn");
        let inside = point(px(1.0), px(5.0));
        [bounds.origin + inside, bounds.bottom_right() - inside]
    }

    fn drag(from: Point<Pixels>, to: Point<Pixels>, cx: &mut VisualTestContext) {
        let (button, none) = (MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_down(from, button, none);
        cx.simulate_mouse_move(to, Some(button), none);
        cx.simulate_mouse_up(to, button, none);
    }

    fn copied(cx: &mut VisualTestContext) -> Option<String> {
        cx.simulate_keystrokes("cmd-c");
        cx.read_from_clipboard()?.text()
    }

    #[gpui::test]
    fn a_link_is_opened_or_reported_by_what_it_names(cx: &mut TestAppContext) {
        let texts = [
            "[a note](note.md) here",
            "[a site](HTTPS://example.com/a)",
            "[a program](other:run)",
            "plain",
        ];
        let (_view, events, cx) = open(&texts, cx);
        let click = |selector, cx: &mut VisualTestContext| {
            let [start, _] = ends(selector, cx);
            cx.simulate_click(start, Modifiers::default());
        };
        let clicked = |node, target: &str| Event::LinkClicked {
            node,
            target: target.into(),
        };
        click("ui-node-2", cx);
        click("ui-node-4", cx);
        assert_eq!(cx.opened_url(), None);
        click("ui-node-3", cx);
        assert_eq!(cx.opened_url().as_deref(), Some("HTTPS://example.com/a"));
        // A click on the rest of the text is one on the item of the list.
        click("ui-node-5", cx);
        let expected = [
            clicked(2, "note.md"),
            clicked(4, "other:run"),
            Event::Click(5),
        ];
        assert_eq!(*events.borrow(), expected);
    }

    #[gpui::test]
    fn code_is_coloured_when_its_language_becomes_known(cx: &mut TestAppContext) {
        use xm_markdown::CodeHighlighter;
        use xm_text::{HighlightSpan, SyntaxKind};

        let (view, _, cx) = open(&["```late\nfn f\n```", "Other"], cx);
        let [start, end] = ends("ui-node-2", cx);
        drag(start, end, cx);
        let texts = |cx: &mut VisualTestContext| {
            view.read_with(cx, |view, _| {
                [2, 3].map(|id| view.markdowns[&id].text.clone())
            })
        };
        let before = texts(cx);
        cx.update(|_, cx| {
            cx.set_global(CodeHighlighter(|_, _| {
                Some(Arc::new(|_| {
                    vec![HighlightSpan::new(0..2, SyntaxKind::Keyword)]
                }))
            }));
        });
        cx.run_until_parked();
        let after = texts(cx);
        assert!(before[0] != after[0] && before[1] == after[1]);
        // Still selected.
        assert_eq!(copied(cx).as_deref(), Some("fn f"));
    }

    #[gpui::test]
    fn the_text_is_selected_with_the_mouse_and_copied(cx: &mut TestAppContext) {
        let first = "[A](x.md) **title**\n\n- one\n- `two`\n\n---";
        let (view, events, cx) = open(&[first, "Other"], cx);
        let [start, end] = ends("ui-node-2", cx);
        drag(start, end, cx);
        let text = "A title\n\n• one\n• two\n\n";
        assert_eq!(copied(cx).as_deref(), Some(text));
        // Back to front, and starting on a link, which is not followed.
        drag(end, start, cx);
        assert_eq!(copied(cx).as_deref(), Some(text));
        drag(start, end, cx);
        assert!(events.borrow().is_empty(), "{:?}", events.borrow());

        // In a table the pointer is in the nearest cell of its row.
        let table = "| one | two |\n|:--|--:|\n| [3](x.md) | a longer one |\n| | 6 |";
        view.update_in(cx, |view, window, cx| {
            view.apply([Patch::SetNode(markdown(2, table))], window, cx)
        })
        .unwrap();
        cx.run_until_parked();
        let table = cx.debug_bounds("markdown-table").unwrap();
        let node = cx.debug_bounds("ui-node-2").unwrap();
        assert!(table.size.width < node.size.width / 2.0, "{table:?}");
        let height = table.size.height / 3.0;
        let at = |right: bool, row: f32| {
            let x = if right {
                table.right() - px(12.0)
            } else {
                table.left() + px(6.0)
            };
            point(x, table.top() + height * (row + 0.5))
        };
        drag(at(false, 0.0), at(false, 2.0), cx);
        assert_eq!(copied(cx).as_deref(), Some("one\ttwo\n3\ta longer one\n"));
        drag(at(false, 1.0), table.bottom_right(), cx);
        assert_eq!(copied(cx).as_deref(), Some("3\ta longer one\n\t6"));
        assert!(events.borrow().is_empty(), "{:?}", events.borrow());
        cx.simulate_click(
            at(false, 1.0) + point(px(6.0), px(0.0)),
            Modifiers::default(),
        );
        let clicked = Event::LinkClicked {
            node: 2,
            target: "x.md".into(),
        };
        assert_eq!(events.take(), [clicked]);

        // One selection at a time: the one of the other node goes.
        let [start, _] = ends("ui-node-3", cx);
        cx.simulate_click(start, Modifiers::default());
        cx.simulate_keystrokes("cmd-a");
        assert_eq!(copied(cx).as_deref(), Some("Other"));
        let selected = |view: &Entity<TreeView>, cx: &mut VisualTestContext| {
            view.read_with(cx, |view, _| {
                [2, 3].map(|id| view.markdowns[&id].selected().is_some())
            })
        };
        assert_eq!(selected(&view, cx), [false, true]);

        // The same text keeps the selection; another one does not.
        for (text, kept) in [("Other", true), ("Another", false)] {
            view.update_in(cx, |view, window, cx| {
                view.apply([Patch::SetNode(markdown(3, text))], window, cx)
            })
            .unwrap();
            assert_eq!(selected(&view, cx), [false, kept]);
        }
    }
}
