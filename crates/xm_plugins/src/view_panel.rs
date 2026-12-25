//! What the IDE shows for a plugin view in a dock, or for one of a plugin's editors in a tab:
//! the plugin's tree once it has arrived, and a short message until then or if it never does.

use gpui::{
    App, BorrowAppContext, Context, Entity, FocusHandle, Focusable, Subscription, Window, div,
    prelude::*, px,
};
use xm_plugin_host::EditorInstanceId;
use xm_ui_tree::{Event, Patch, Tree, TreeError, TreeView, UiTree};

use crate::{Plugins, convert};

/// What a panel shows: a view of the plugin, by its id in the manifest, or one open instance
/// of one of its editors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    View(String),
    Editor(EditorInstanceId),
}

const LOADING: &str = "Loading…";
const FAILED: &str = "This view could not be loaded.";

enum Content {
    /// The plugin has been asked for the tree and has not answered.
    Loading,
    /// The plugin failed, or its tree was malformed. Why is in a notification.
    Failed,
    Tree {
        view: Entity<TreeView>,
        /// Sends what the user does in the tree to the plugin.
        _events: Subscription,
    },
}

/// What a dock shows for one view of one plugin in one window, or what a tab shows for one
/// instance of one of its editors.
pub struct PluginViewPanel {
    plugin_id: String,
    shown: Shown,
    content: Content,
    /// Has the keyboard focus of a tab until something inside the tree takes it.
    focus_handle: FocusHandle,
}

impl PluginViewPanel {
    pub(crate) fn new(plugin_id: String, shown: Shown, cx: &mut Context<Self>) -> Self {
        // A tab says nothing when it closes: its view is dropped, and that is how the plugin
        // learns that the editor is closed.
        if let Shown::Editor(instance) = shown {
            let plugin_id = plugin_id.clone();
            cx.on_release(move |_, cx| {
                if cx.has_global::<Plugins>() {
                    cx.update_global::<Plugins, _>(|plugins, _| {
                        plugins.editor_closed(&plugin_id, instance);
                    });
                }
            })
            .detach();
        }
        Self {
            plugin_id,
            shown,
            content: Content::Loading,
            focus_handle: cx.focus_handle(),
        }
    }

    /// The tree on screen, once the plugin has given one.
    #[must_use]
    pub fn tree<'a>(&self, cx: &'a App) -> Option<&'a UiTree> {
        match &self.content {
            Content::Tree { view, .. } => Some(view.read(cx).tree()),
            Content::Loading | Content::Failed => None,
        }
    }

    /// What draws the tree.
    #[must_use]
    pub fn tree_view(&self) -> Option<&Entity<TreeView>> {
        match &self.content {
            Content::Tree { view, .. } => Some(view),
            Content::Loading | Content::Failed => None,
        }
    }

    /// The message shown in place of the tree, if any.
    #[must_use]
    pub fn message(&self) -> Option<&'static str> {
        match self.content {
            Content::Loading => Some(LOADING),
            Content::Failed => Some(FAILED),
            Content::Tree { .. } => None,
        }
    }

    /// The plugin answered `render-view` or `open-editor`. Only a panel still waiting takes the answer.
    ///
    /// # Errors
    /// If the tree is malformed; the panel then says it could not be loaded.
    pub(crate) fn show_tree(
        &mut self,
        tree: Tree,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), TreeError> {
        if !matches!(self.content, Content::Loading) {
            return Ok(());
        }
        cx.notify();
        // Checked here because building the view cannot fail half way.
        if let Err(error) = UiTree::new(tree.clone()) {
            self.content = Content::Failed;
            return Err(error);
        }
        let view = cx.new(|cx| TreeView::new(tree, window, cx).expect("the tree was checked"));
        let events = cx.subscribe(&view, |panel, _, event: &Event, cx| {
            if let Some(plugins) = cx.try_global::<Plugins>() {
                let event = convert::event(event.clone());
                plugins.send_event(&panel.plugin_id, &panel.shown, event);
            }
        });
        self.content = Content::Tree {
            view,
            _events: events,
        };
        Ok(())
    }

    /// The text to read of the tree, if it has one, gets the focus that the panel has: its
    /// keys, as those of Find, work at once.
    fn focus_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus_handle.is_focused(window)
            && let Content::Tree { view, .. } = &self.content
            && let Some(code) = view.read(cx).code_focus(cx)
        {
            code.focus(window);
        }
    }

    /// The plugin could not answer `render-view` or `open-editor`.
    pub(crate) fn show_failure(&mut self, cx: &mut Context<Self>) {
        if matches!(self.content, Content::Loading) {
            self.content = Content::Failed;
            cx.notify();
        }
    }

    /// The plugin's `update-view`, or its editor `update`. Dropped while there is no tree to change.
    ///
    /// # Errors
    /// If the batch would leave the tree malformed; nothing changes then.
    pub(crate) fn apply(
        &mut self,
        patches: Vec<Patch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), TreeError> {
        match &self.content {
            Content::Tree { view, .. } => {
                let had_focus = view.read(cx).code_has_focus(window, cx);
                view.update(cx, |view, cx| view.apply(patches, window, cx))?;
                // The text that had it is gone: keys reach nothing through what is not there.
                if had_focus && !view.read(cx).code_has_focus(window, cx) {
                    self.focus_handle.focus(window);
                }
                Ok(())
            }
            Content::Loading | Content::Failed => Ok(()),
        }
    }
}

impl Render for PluginViewPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // However it came to have the focus, and whenever the text came.
        if self.focus_handle.is_focused(window) {
            cx.defer_in(window, Self::focus_code);
        }
        let panel = div().size_full().track_focus(&self.focus_handle);
        match &self.content {
            Content::Tree { view, .. } => panel.child(view.clone()),
            Content::Loading | Content::Failed => panel
                .p(px(8.0))
                .text_color(xm_theme::colors(cx).text_muted)
                .children(self.message()),
        }
    }
}

impl Focusable for PluginViewPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Focusable, TestAppContext, VisualTestContext};
    use xm_actions::{ActionRegistry, Keymap};
    use xm_ui_tree::{Code, Node, NodeKind};

    use super::*;

    /// What the panel is in, which counts the times it is asked to undo.
    struct Around {
        panel: Entity<PluginViewPanel>,
        undone: usize,
    }

    impl Render for Around {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let undo = cx.listener(|this, _: &xm_editor::Undo, _, _| this.undone += 1);
            div().size_full().on_action(undo).child(self.panel.clone())
        }
    }

    #[gpui::test]
    fn the_focus_of_a_panel_goes_to_its_text_to_read_and_back(cx: &mut TestAppContext) {
        cx.update(|cx| {
            xm_theme::init(cx);
            let mut registry = ActionRegistry::new();
            xm_editor::register_actions(&mut registry).unwrap();
            let keymap = xm_editor::bind_default_keys(Keymap::new());
            let keymap = keymap.bind("cmd-z", "editor.undo");
            keymap.install(&registry, cx).unwrap();
        });
        let (around, cx) = cx.add_window_view(|_, cx| Around {
            panel: cx.new(|cx| PluginViewPanel::new("acme.a".into(), Shown::View("a".into()), cx)),
            undone: 0,
        });
        let panel = around.read_with(cx, |around, _| around.panel.clone());
        let node = |id, kind| Node {
            id,
            kind,
            children: Vec::new(),
        };
        let text = |text: &str| NodeKind::Text(text.into());
        let code = |text: &str| {
            NodeKind::Code(Code {
                text: text.into(),
                language: None,
            })
        };
        // It is in front while the plugin has nothing to read yet.
        cx.update(|window, cx| panel.focus_handle(cx).focus(window));
        panel.update_in(cx, |panel, window, cx| {
            let nodes = vec![node(1, text("Loading"))];
            panel
                .show_tree(Tree { root: 1, nodes }, window, cx)
                .unwrap();
        });
        let set = |kind: NodeKind, cx: &mut VisualTestContext| {
            panel.update_in(cx, |panel, window, cx| {
                let patch = Patch::SetNode(node(1, kind));
                panel.apply(vec![patch], window, cx).unwrap();
            });
            cx.run_until_parked();
        };
        // Whether the text has the focus, and the panel itself.
        let focus = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                let panel = panel.read(cx);
                let in_code = panel
                    .tree_view()
                    .unwrap()
                    .read(cx)
                    .code_has_focus(window, cx);
                (in_code, panel.focus_handle.is_focused(window))
            })
        };
        assert_eq!(focus(cx), (false, true));
        // It comes later, is another, goes, and comes back: keys always reach something. To
        // undo is for what the panel is in.
        for (undone, (kind, expected)) in [
            (code("one"), (true, false)),
            (code("two"), (true, false)),
            (text("Loading"), (false, true)),
            (code("three"), (true, false)),
        ]
        .into_iter()
        .enumerate()
        {
            set(kind, cx);
            assert_eq!(focus(cx), expected);
            cx.simulate_keystrokes("cmd-z");
            assert_eq!(around.read_with(cx, |it, _| it.undone), undone + 1);
        }
    }
}
