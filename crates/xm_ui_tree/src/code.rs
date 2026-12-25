//! The code nodes of a view: text of a language in an editor of its own, which is only read
//! (decision-91). It searches, selects, copies and scrolls as the editor of a file.

use std::time::Duration;

use gpui::{AnyElement, App, Context, Entity, FocusHandle, Focusable, Task, Window, prelude::*};
use xm_editor::Editor;
use xm_markdown::CodeHighlighter;
use xm_text::Buffer;
use xm_theme::ThemeColors;

use crate::{Code, NodeId, NodeKind, TreeView};

/// How long after more is known of languages the texts are coloured again.
const AGAIN_AFTER: Duration = Duration::from_millis(200);

/// What a code node keeps while it exists.
pub(crate) struct CodeState {
    code: Code,
    editor: Entity<Editor>,
    /// Finding out what its pieces are, away from the thread of the interface.
    colouring: Option<Task<()>>,
}

impl TreeView {
    /// Makes `codes` match the tree's code nodes. An editor stays for as long as its node,
    /// also when it has another text.
    pub(crate) fn sync_codes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let nodes = self.tree.nodes().filter_map(|node| match &node.kind {
            NodeKind::Code(code) => Some((node.id, code.clone())),
            _ => None,
        });
        let nodes: Vec<_> = nodes.collect();
        let mut before = std::mem::take(&mut self.codes);
        for (id, code) in nodes {
            let state = match before.remove(&id) {
                Some(state) if state.code == code => state,
                Some(state) => {
                    let document = state.editor.read(cx).document().clone();
                    document.update(cx, |document, cx| document.reload(&code.text, cx));
                    Self::coloured(state.editor, code, cx)
                }
                None => {
                    let editor = cx.new(|cx| {
                        let mut editor = Editor::new(Buffer::from(&*code.text), window, cx);
                        editor.set_read_only(true);
                        editor
                    });
                    Self::coloured(editor, code, cx)
                }
            };
            self.codes.insert(id, state);
        }
    }

    /// Colours the texts again, as more may be known of their languages. Many things are
    /// known one after another as the IDE starts, and a long text takes a while: once they
    /// are.
    pub(crate) fn colour_codes(&mut self, cx: &mut Context<Self>) {
        for state in self.codes.values_mut() {
            state.colouring = Self::colour(&state.editor, &state.code, AGAIN_AFTER, cx);
        }
    }

    fn coloured(editor: Entity<Editor>, code: Code, cx: &mut Context<Self>) -> CodeState {
        let colouring = Self::colour(&editor, &code, Duration::ZERO, cx);
        CodeState {
            code,
            editor,
            colouring,
        }
    }

    /// Colours what `editor` shows, which is `code`, after `delay`. Until it is done, a text
    /// has the colours that it had, and a new one none.
    fn colour(
        editor: &Entity<Editor>,
        code: &Code,
        delay: Duration,
        cx: &mut Context<Self>,
    ) -> Option<Task<()>> {
        let highlighter = cx.try_global::<CodeHighlighter>().map(|it| it.0);
        let language = code.language.as_deref().zip(highlighter);
        let highlight = language.and_then(|(language, highlighter)| highlighter(language, cx));
        let Some(highlight) = highlight else {
            editor.update(cx, |editor, cx| editor.set_highlights(Vec::new(), cx));
            return None;
        };
        let (editor, text) = (editor.downgrade(), code.text.clone());
        Some(cx.spawn(async move |_, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let spans = cx.background_spawn(async move { highlight(&text) }).await;
            let _ = editor.update(cx, |editor, cx| editor.set_highlights(spans, cx));
        }))
    }

    /// The first text of the view that is in an editor to read it: what has the focus when
    /// the view gets it, so that its keys work at once.
    #[must_use]
    pub fn code_focus(&self, cx: &App) -> Option<FocusHandle> {
        let id = self.first_code(self.tree.root().id)?;
        Some(self.codes.get(&id)?.editor.focus_handle(cx))
    }

    /// Whether the focus is in one of those texts, or in what looks for something in it.
    #[must_use]
    pub fn code_has_focus(&self, window: &Window, cx: &App) -> bool {
        let mut editors = self
            .codes
            .values()
            .map(|state| state.editor.focus_handle(cx));
        editors.any(|focus| focus.contains_focused(window, cx))
    }

    fn first_code(&self, id: NodeId) -> Option<NodeId> {
        if matches!(self.tree.node(id)?.kind, NodeKind::Code(_)) {
            return Some(id);
        }
        let mut children = self.tree.children(id);
        children.find_map(|child| self.first_code(child.id))
    }

    pub(crate) fn render_code(&self, id: NodeId, in_row: bool, colors: &ThemeColors) -> AnyElement {
        let editor = self.codes.get(&id).map(|state| state.editor.clone());
        gpui::div()
            .debug_selector(|| format!("ui-node-{id}"))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .when(in_row, |this| this.h_full())
            .overflow_hidden()
            .rounded(xm_theme::CONTROL_RADIUS)
            .border_1()
            .border_color(colors.border)
            .children(editor)
            .into_any_element()
    }

    /// The editor of a code node.
    #[must_use]
    pub fn code_editor(&self, id: NodeId) -> Option<&Entity<Editor>> {
        self.codes.get(&id).map(|state| &state.editor)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui::{TestAppContext, VisualTestContext};
    use xm_actions::{ActionRegistry, Keymap};
    use xm_markdown::Highlight;
    use xm_text::{HighlightSpan, SyntaxKind};

    use super::*;
    use crate::{Node, Patch, Tree};

    fn code(text: &str, language: Option<&str>) -> NodeKind {
        NodeKind::Code(Code {
            text: text.into(),
            language: language.map(str::to_owned),
        })
    }

    fn node(id: NodeId, kind: NodeKind, children: &[NodeId]) -> Node {
        let children = children.to_vec();
        Node { id, kind, children }
    }

    /// A view with a label and a text under it, in a window of 400 by 300.
    fn open(kind: NodeKind, cx: &mut TestAppContext) -> (Entity<TreeView>, &mut VisualTestContext) {
        cx.update(|cx| {
            xm_theme::init(cx);
            let mut registry = ActionRegistry::new();
            xm_editor::register_actions(&mut registry).unwrap();
            let keymap = xm_editor::bind_default_keys(Keymap::new());
            keymap.install(&registry, cx).unwrap();
        });
        let tree = Tree {
            root: 1,
            nodes: vec![
                node(1, NodeKind::Column, &[2, 3]),
                node(2, NodeKind::Text("Above".into()), &[]),
                node(3, kind, &[]),
            ],
        };
        let (view, cx) = cx.add_window_view(|window, cx| TreeView::new(tree, window, cx).unwrap());
        cx.simulate_resize(gpui::size(gpui::px(400.0), gpui::px(300.0)));
        cx.run_until_parked();
        (view, cx)
    }

    #[gpui::test]
    fn a_text_is_read_searched_and_copied_but_not_changed(cx: &mut TestAppContext) {
        let text = "one\ntwo\nthree\n".repeat(200);
        let (view, cx) = open(code(&text, None), cx);
        // It takes what the label leaves.
        let bounds = cx.debug_bounds("ui-node-3").unwrap();
        assert!(bounds.top() > gpui::px(16.0) && bounds.bottom() > gpui::px(290.0));
        assert!(bounds.right() > gpui::px(390.0));

        let editor = view.read_with(cx, |view, _| view.code_editor(3).unwrap().clone());
        cx.update(|window, cx| view.read(cx).code_focus(cx).unwrap().focus(window));
        cx.simulate_keystrokes("x cmd-f");
        cx.simulate_input("three");
        cx.simulate_keystrokes("enter escape cmd-c");
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some("three"));
        let shown = |cx: &VisualTestContext| editor.read_with(cx, |it, _| it.buffer().text());
        assert!(shown(cx) == text);

        // The same text again leaves the editor as it is, with what is selected; another
        // is shown in it, and a node that is gone takes it away.
        let set = |kind: NodeKind, cx: &mut VisualTestContext| {
            view.update_in(cx, |view, window, cx| {
                let patch = Patch::SetNode(node(3, kind, &[]));
                view.apply([patch], window, cx).unwrap();
            });
            cx.run_until_parked();
        };
        set(code(&text, None), cx);
        cx.simulate_keystrokes("cmd-c");
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some("three"));
        set(code("four", None), cx);
        assert_eq!(shown(cx), "four");
        set(NodeKind::Text("none".into()), cx);
        view.read_with(cx, |view, cx| {
            assert!(view.code_editor(3).is_none() && view.code_focus(cx).is_none());
        });
    }

    #[gpui::test]
    fn a_text_has_the_colours_of_its_language_when_it_is_known(cx: &mut TestAppContext) {
        let (view, cx) = open(code("abc", Some("late")), cx);
        let colours = |cx: &VisualTestContext| {
            view.read_with(cx, |view, cx| {
                let editor = view.code_editor(3).unwrap().read(cx);
                let ranges = editor.highlights().iter().map(|span| span.range.clone());
                ranges.collect::<Vec<_>>()
            })
        };
        assert!(colours(cx).is_empty());
        // Its grammar is there now.
        cx.update(|_, cx| {
            cx.set_global(CodeHighlighter(|language, _| {
                (language == "late").then(|| -> Highlight {
                    Arc::new(|code| vec![HighlightSpan::new(0..code.len(), SyntaxKind::Keyword)])
                })
            }));
        });
        cx.executor().advance_clock(AGAIN_AFTER);
        cx.run_until_parked();
        assert_eq!(colours(cx), Vec::from_iter(Some(0..3)));
        for (kind, expected) in [
            (code("abcde", Some("late")), Some(0..5)),
            (code("abcde", Some("other")), None),
            (code("ab", Some("late")), Some(0..2)),
            (code("ab", None), None),
        ] {
            view.update_in(cx, |view, window, cx| {
                let patch = Patch::SetNode(node(3, kind, &[]));
                view.apply([patch], window, cx).unwrap();
            });
            cx.run_until_parked();
            assert_eq!(colours(cx), Vec::from_iter(expected));
        }
    }
}
