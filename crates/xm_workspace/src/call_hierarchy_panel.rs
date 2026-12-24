//! The Hierarchy panel of the bottom dock: what calls a function, or what it calls, as a
//! tree whose nodes are asked for their calls when they are opened. Or, in the same way,
//! the types made from a type, or those it is made from.
//!
//! What it shows is the tree Show Call Hierarchy or Show Type Hierarchy last made
//! ([`Workspace::call_hierarchy`]), which stays until it is asked again. The panel itself
//! only remembers the nodes the user closed and the row they are on, and forgets both
//! when there is another tree to show. The words over the tree choose which calls it is
//! of: those made to each function, or those it makes.
//!
//! A click on a row shows where the call is written, and Enter does and goes there; a
//! click on the mark before a name opens or closes it. Up and Down walk the rows, Right
//! opens a node and Left closes it, or goes to the one it is under.

use std::collections::HashSet;
use std::ops::Range;

use gpui::{
    AnyElement, AnyView, App, ClickEvent, Context, FocusHandle, KeyDownEvent, MouseButton,
    ScrollStrategy, SharedString, Subscription, UniformListScrollHandle, WeakEntity, Window, div,
    prelude::*, px, uniform_list,
};
use xm_icons::{Icon, icon};

use crate::Workspace;
use crate::lsp_call_hierarchy::{CallHierarchy, Calls};

pub struct CallHierarchyPanel {
    workspace: WeakEntity<Workspace>,
    /// The tree the rest is about.
    shown: u64,
    /// The nodes whose calls the user does not want to see.
    closed: HashSet<usize>,
    /// The row the user is on.
    selected: Option<usize>,
    scroll_handle: UniformListScrollHandle,
    focus_handle: FocusHandle,
    _changed: Option<Subscription>,
}

impl CallHierarchyPanel {
    /// The id the panel is registered under.
    pub const ID: &'static str = "call-hierarchy";

    /// What to give [`BottomPanelRegistry::register`](crate::BottomPanelRegistry::register).
    pub fn build() -> impl Fn(WeakEntity<Workspace>, &mut Window, &mut App) -> AnyView + 'static {
        |workspace, _, cx| {
            cx.new(|cx| {
                let changed = workspace.upgrade();
                let changed = changed.map(|it| cx.observe(&it, |_, _, cx| cx.notify()));
                Self {
                    workspace,
                    shown: 0,
                    closed: HashSet::new(),
                    selected: None,
                    scroll_handle: UniformListScrollHandle::new(),
                    focus_handle: cx.focus_handle(),
                    _changed: changed,
                }
            })
            .into()
        }
    }

    /// What to give [`BottomPanelRegistry::set_focus`](crate::BottomPanelRegistry::set_focus).
    pub fn focus() -> impl Fn(&AnyView, &mut Window, &mut App) + 'static {
        |view, window, cx| {
            if let Ok(panel) = view.clone().downcast::<Self>() {
                window.focus(&panel.read(cx).focus_handle);
            }
        }
    }

    /// What `read` says of the tree, if there is one.
    fn with_tree<T>(&self, cx: &App, read: impl FnOnce(&CallHierarchy) -> T) -> Option<T> {
        let workspace = self.workspace.upgrade()?;
        workspace.read(cx).call_hierarchy().map(read)
    }

    /// Forgets what the user did to the tree that was there before this one.
    fn follow(&mut self, cx: &App) {
        let serial = self.with_tree(cx, |tree| tree.serial).unwrap_or_default();
        if serial != self.shown {
            self.shown = serial;
            self.closed.clear();
            self.selected = None;
        }
    }

    /// The nodes that have a row, from the top.
    fn rows(&self, cx: &App) -> Vec<usize> {
        let rows = self.with_tree(cx, |tree| tree.rows(&|node| self.closed.contains(&node)));
        rows.unwrap_or_default()
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = Some(index);
        cx.notify();
    }

    /// Opens a node, asking for its calls if nobody has, or closes it.
    fn set_open(&mut self, node: usize, open: bool, cx: &mut Context<Self>) {
        match open {
            true => {
                self.closed.remove(&node);
                let _ = self
                    .workspace
                    .update(cx, |workspace, cx| workspace.ask_calls(node, cx));
            }
            false => drop(self.closed.insert(node)),
        }
        cx.notify();
    }

    /// Whether the calls of a node are shown, or will be when the server has answered.
    fn is_open(&self, node: usize, cx: &App) -> bool {
        let asked = self.with_tree(cx, |tree| tree.nodes[node].calls != Calls::Unasked);
        asked == Some(true) && !self.closed.contains(&node)
    }

    /// What a click on a row or Enter does: shows where its call is written. The keyboard
    /// goes to the editor only if `focus_editor`.
    fn activate(
        &mut self,
        index: usize,
        focus_editor: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(node) = self.rows(cx).get(index).copied() else {
            return;
        };
        self.select(index, cx);
        let _ = self
            .workspace
            .update(cx, |workspace, cx| workspace.go_to_call(node, window, cx));
        if !focus_editor {
            self.focus_handle.focus(window);
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let rows = self.rows(cx);
        if rows.is_empty() {
            return;
        }
        let depth = |index: usize| self.with_tree(cx, |tree| tree.nodes[rows[index]].depth);
        let at = self.selected.filter(|at| *at < rows.len());
        let next = match (event.keystroke.key.as_str(), at) {
            ("up", Some(at)) => at.saturating_sub(1),
            ("down", Some(at)) => (at + 1).min(rows.len() - 1),
            ("up" | "down", None) => 0,
            ("right", Some(at)) => {
                self.set_open(rows[at], true, cx);
                at
            }
            ("left", Some(at)) if self.is_open(rows[at], cx) => {
                self.set_open(rows[at], false, cx);
                at
            }
            // To the one it is under.
            ("left", Some(at)) => {
                let above = (0..at).rev().find(|above| depth(*above) < depth(at));
                above.unwrap_or(at)
            }
            ("enter", Some(at)) => {
                self.activate(at, true, window, cx);
                return cx.stop_propagation();
            }
            _ => return,
        };
        self.select(next, cx);
        self.scroll_handle.scroll_to_item(next, ScrollStrategy::Top);
        cx.stop_propagation();
    }

    /// What a row says: the mark of whether it is open (none for a function known to have
    /// no calls), its name, what the server says more of it, and where choosing it goes.
    fn row_words(&self, node: usize, cx: &App) -> Option<(Option<bool>, [SharedString; 3])> {
        let open = self.is_open(node, cx);
        self.with_tree(cx, |tree| {
            let node = tree.nodes.get(node)?;
            let mark = match &node.calls {
                Calls::Known(calls) if calls.is_empty() => None,
                _ => Some(open),
            };
            let file = node
                .site
                .0
                .file_name()
                .unwrap_or_default()
                .to_string_lossy();
            let place = format!("{file}:{}", node.site.1.line + 1);
            let detail = node.item.detail.clone().unwrap_or_default();
            let words = [node.item.name.clone(), detail, place].map(SharedString::from);
            Some((mark, words))
        })?
    }

    fn render_rows(
        &self,
        rows: &[usize],
        range: Range<usize>,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = xm_theme::colors(cx);
        let render = |index: usize| {
            let node = *rows.get(index)?;
            let depth = self.with_tree(cx, |tree| tree.nodes[node].depth)?;
            let (mark, [name, detail, place]) = self.row_words(node, cx)?;
            let mark = match mark {
                Some(open) => {
                    let drawing = if open {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    };
                    div()
                        .id(("call-mark", index))
                        .debug_selector(|| format!("call-mark-{index}"))
                        .child(icon(drawing, px(14.0), colors.text_muted))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.select(index, cx);
                            this.set_open(node, !this.is_open(node, cx), cx);
                            this.focus_handle.focus(window);
                            cx.stop_propagation();
                        }))
                }
                None => div().id(("call-mark", index)).size(px(14.0)).flex_none(),
            };
            let line = div()
                .id(("call-row", index))
                .debug_selector(|| format!("call-row-{index}"))
                .h(px(22.0))
                .w_full()
                .pr_2()
                .pl(px(8.0 + 16.0 * depth as f32))
                .flex()
                .items_center()
                .gap_2()
                .overflow_hidden()
                .whitespace_nowrap()
                .when(self.selected == Some(index), |line| {
                    line.bg(colors.list_selection_background)
                })
                .hover(|line| line.bg(colors.list_selection_background))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.activate(index, false, window, cx);
                }))
                .child(mark)
                .child(name)
                .child(div().text_color(colors.text_muted).child(detail))
                .child(div().text_color(colors.text_muted).child(place));
            Some(line.into_any_element())
        };
        range.filter_map(render).collect()
    }

    /// The two ways the tree can be, which of them it is, and the name of what it starts
    /// from.
    fn summary(&self, cx: &App) -> Option<([&'static str; 2], bool, String)> {
        self.with_tree(cx, |tree| {
            let name = tree.nodes.first().map(|root| root.item.name.clone());
            (tree.kind.ways(), tree.incoming, name.unwrap_or_default())
        })
    }

    /// What the panel says, for tests: which calls of what, then the rows, each after two
    /// spaces for each node over it, then `>` if it is the selected one, and `+` if it can
    /// be opened or `-` if it is open.
    #[cfg(test)]
    pub(crate) fn row_texts(&self, cx: &App) -> Vec<String> {
        let text = |(index, node): (usize, &usize)| {
            let selected = if self.selected == Some(index) {
                "> "
            } else {
                ""
            };
            let depth = self.with_tree(cx, |tree| tree.nodes[*node].depth);
            let (mark, [name, detail, place]) = self.row_words(*node, cx)?;
            let mark = match mark {
                Some(true) => "- ",
                Some(false) => "+ ",
                None => "",
            };
            let indent = "  ".repeat(depth?);
            let words = [name, detail, place].map(|it| it.to_string());
            let words: Vec<_> = words.into_iter().filter(|it| !it.is_empty()).collect();
            Some(format!("{indent}{selected}{mark}{}", words.join(" | ")))
        };
        let summary = self.summary(cx).map(|([to, from], incoming, name)| {
            format!("{} {name}", if incoming { to } else { from })
        });
        let rows = self.rows(cx);
        let rows = rows.iter().enumerate().filter_map(text);
        summary.into_iter().chain(rows).collect()
    }
}

impl Render for CallHierarchyPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow(cx);
        let colors = xm_theme::colors(cx);
        let rows = self.rows(cx);
        let summary = match self.summary(cx) {
            Some(([to, from], incoming, name)) => {
                // The two ways the tree can be: the one it is in the colour of text.
                let way = |title: &'static str, of_incoming: bool| {
                    let chosen = incoming == of_incoming;
                    div()
                        .id(title)
                        .debug_selector(|| format!("calls-{title}"))
                        .px_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .when(chosen, |way| {
                            way.text_color(colors.text)
                                .bg(colors.list_selection_background)
                        })
                        .hover(|way| way.text_color(colors.text))
                        .child(title)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            let _ = this.workspace.update(cx, |workspace, cx| {
                                workspace.set_call_direction(of_incoming, cx);
                            });
                            this.focus_handle.focus(window);
                        }))
                };
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(way(to, true))
                    .child(way(from, false))
                    .child(div().pl_1().text_color(colors.text).child(name))
            }
            None => div().child("Show Call Hierarchy and Show Type Hierarchy show them here."),
        };
        let list = uniform_list(
            "call-hierarchy",
            rows.len(),
            cx.processor(move |this, range, _, cx| this.render_rows(&rows, range, cx)),
        );
        div()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    // Not to the dock around it.
                    this.focus_handle.focus(window);
                    cx.stop_propagation();
                }),
            )
            .size_full()
            .flex()
            .flex_col()
            .text_xs()
            .child(summary.p_2().text_color(colors.text_muted))
            .child(list.track_scroll(self.scroll_handle.clone()).flex_1())
    }
}
