//! The Outline panel of the secondary side dock: the symbols of the file being edited, as
//! a tree, each with what kind of thing it is.
//!
//! What it lists is [`Workspace::outline`], which a language server of the file tells. The
//! row of the symbol the cursor is in is the selected one, and follows the cursor; the
//! panel itself only remembers which symbols the user closed, and what is typed in its
//! field, which leaves the symbols whose name has it, under those they are in.
//!
//! A click on a symbol shows it in the editor, and Enter does and goes there; a click on
//! the mark of a symbol that has others in it closes or opens it. Up and Down walk the
//! rows, Left closes a symbol or goes to the one it is in, Right opens it.

use std::collections::HashSet;
use std::ops::Range;

use gpui::{
    AnyElement, AnyView, App, ClickEvent, Context, Entity, FocusHandle, Focusable, KeyDownEvent,
    MouseButton, ScrollStrategy, SharedString, Subscription, UniformListScrollHandle, WeakEntity,
    Window, div, prelude::*, px, uniform_list,
};
use xm_editor::{Editor, EditorEvent};
use xm_icons::{Icon, icon};
use xm_lsp::lsp_types::SymbolKind;

use crate::lsp_outline::OutlineSymbol;
use crate::{AgentsPanel, SecondarySidePanelRegistry, Workspace};

/// What kind of thing a symbol is, in a word.
fn kind_word(kind: SymbolKind) -> &'static str {
    match kind {
        SymbolKind::FILE => "file",
        SymbolKind::MODULE => "module",
        SymbolKind::NAMESPACE => "namespace",
        SymbolKind::PACKAGE => "package",
        SymbolKind::CLASS => "class",
        SymbolKind::METHOD => "method",
        SymbolKind::PROPERTY => "property",
        SymbolKind::FIELD => "field",
        SymbolKind::CONSTRUCTOR => "constructor",
        SymbolKind::ENUM => "enum",
        SymbolKind::INTERFACE => "interface",
        SymbolKind::FUNCTION => "function",
        SymbolKind::VARIABLE => "variable",
        SymbolKind::CONSTANT => "constant",
        SymbolKind::STRING => "string",
        SymbolKind::NUMBER => "number",
        SymbolKind::BOOLEAN => "boolean",
        SymbolKind::ARRAY => "array",
        SymbolKind::OBJECT => "object",
        SymbolKind::KEY => "key",
        SymbolKind::NULL => "null",
        SymbolKind::ENUM_MEMBER => "enum member",
        SymbolKind::STRUCT => "struct",
        SymbolKind::EVENT => "event",
        SymbolKind::OPERATOR => "operator",
        SymbolKind::TYPE_PARAMETER => "type parameter",
        _ => "symbol",
    }
}

/// What tells each symbol from the others whatever its place in the text: its name after
/// those of the symbols it is in.
fn keys(symbols: &[OutlineSymbol]) -> Vec<String> {
    let mut around: Vec<&str> = Vec::new();
    let mut keys = Vec::with_capacity(symbols.len());
    for symbol in symbols {
        around.truncate(symbol.depth);
        around.push(&symbol.name);
        keys.push(around.join("\u{1}"));
    }
    keys
}

/// Whether the symbol at `index` has others in it: they come right after it.
fn has_inside(symbols: &[OutlineSymbol], index: usize) -> bool {
    let next = symbols.get(index + 1);
    next.is_some_and(|next| next.depth > symbols[index].depth)
}

/// The symbols to list, by their index: with a `filter`, those whose name has it,
/// whatever the case, and the symbols they are in; without one, all but those inside a
/// closed symbol.
fn listed(symbols: &[OutlineSymbol], closed: &HashSet<String>, filter: &str) -> Vec<usize> {
    let filter = filter.trim().to_lowercase();
    if !filter.is_empty() {
        let mut keep = vec![false; symbols.len()];
        for (index, symbol) in symbols.iter().enumerate() {
            if !symbol.name.to_lowercase().contains(&filter) {
                continue;
            }
            keep[index] = true;
            let mut depth = symbol.depth;
            for above in (0..index).rev() {
                if symbols[above].depth < depth {
                    keep[above] = true;
                    depth = symbols[above].depth;
                }
            }
        }
        return (0..symbols.len()).filter(|index| keep[*index]).collect();
    }
    let (mut rows, mut closed_at) = (Vec::new(), None);
    for (index, key) in keys(symbols).iter().enumerate() {
        let depth = symbols[index].depth;
        if closed_at.is_some_and(|closed| depth > closed) {
            continue;
        }
        rows.push(index);
        closed_at = closed.contains(key).then_some(depth);
    }
    rows
}

pub struct OutlinePanel {
    workspace: WeakEntity<Workspace>,
    filter_editor: Entity<Editor>,
    /// The symbols whose insides the user does not want to see, by their [`keys`].
    closed: HashSet<String>,
    /// The symbol whose row is the selected one, by its index.
    selected: Option<usize>,
    /// The symbol the cursor was in when the panel last looked.
    followed: Option<usize>,
    scroll_handle: UniformListScrollHandle,
    focus_handle: FocusHandle,
    _changed: Option<Subscription>,
    _filter_edited: Subscription,
}

impl OutlinePanel {
    /// The id the panel is registered under.
    pub const ID: &'static str = "outline";

    /// What to give [`SecondarySidePanelRegistry`]'s `register`.
    pub fn build() -> impl Fn(WeakEntity<Workspace>, &mut Window, &mut App) -> AnyView + 'static {
        |workspace, window, cx| {
            cx.new(|cx| {
                let filter_editor = cx.new(|cx| {
                    let mut editor = Editor::single_line(window, cx);
                    editor.set_placeholder("Filter symbols by name");
                    editor
                });
                let edited = cx.subscribe(&filter_editor, |_, _, event, cx| {
                    if matches!(event, EditorEvent::Edited) {
                        cx.notify();
                    }
                });
                let changed = workspace.upgrade();
                let changed = changed.map(|it| cx.observe(&it, |_, _, cx| cx.notify()));
                Self {
                    workspace,
                    filter_editor,
                    closed: HashSet::new(),
                    selected: None,
                    followed: None,
                    scroll_handle: UniformListScrollHandle::new(),
                    focus_handle: cx.focus_handle(),
                    _changed: changed,
                    _filter_edited: edited,
                }
            })
            .into()
        }
    }

    /// What to give [`SecondarySidePanelRegistry`]'s `set_focus`.
    pub fn focus() -> impl Fn(&AnyView, &mut Window, &mut App) + 'static {
        |view, window, cx| {
            if let Ok(panel) = view.clone().downcast::<Self>() {
                window.focus(&panel.read(cx).focus_handle);
            }
        }
    }

    fn symbols(&self, cx: &App) -> Vec<OutlineSymbol> {
        let workspace = self.workspace.upgrade();
        workspace.map_or_else(Vec::new, |it| it.read(cx).outline().to_vec())
    }

    /// The symbols the panel lists now, by their index.
    fn rows(&self, symbols: &[OutlineSymbol], cx: &App) -> Vec<usize> {
        let filter = self.filter_editor.read(cx).buffer().text();
        listed(symbols, &self.closed, &filter)
    }

    /// The row of the symbol the cursor is in becomes the selected one when the cursor
    /// goes into another symbol; of a symbol that is not listed, the nearest it is in.
    fn follow(&mut self, symbols: &[OutlineSymbol], rows: &[usize], cx: &App) {
        let workspace = self.workspace.upgrade();
        let at = workspace.and_then(|it| it.read(cx).outline_at_cursor(cx));
        if at == self.followed {
            return;
        }
        self.followed = at;
        let Some(mut at) = at.filter(|at| *at < symbols.len()) else {
            return;
        };
        while !rows.contains(&at) {
            let depth = symbols[at].depth;
            match symbols[..at].iter().rposition(|it| it.depth < depth) {
                Some(above) => at = above,
                None => return,
            }
        }
        self.selected = Some(at);
        if let Some(row) = rows.iter().position(|row| *row == at) {
            self.scroll_handle
                .scroll_to_item(row, ScrollStrategy::Center);
        }
    }

    fn set_open(&mut self, key: &str, open: bool, cx: &mut Context<Self>) {
        match open {
            true => self.closed.remove(key),
            false => self.closed.insert(key.to_owned()),
        };
        cx.notify();
    }

    /// Shows the symbol at `index` in the editor. The keyboard goes there only if
    /// `focus_editor`.
    fn go_to(
        &mut self,
        index: usize,
        focus_editor: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected = Some(index);
        let _ = self.workspace.update(cx, |workspace, cx| {
            workspace.go_to_outline_symbol(index, focus_editor, window, cx);
        });
        if !focus_editor {
            self.focus_handle.focus(window);
        }
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.secondary() && modifiers.number_of_modifiers() == 1 {
            // To the filter of the list, not to the text of a file.
            if event.keystroke.key == "f" {
                self.filter_editor.focus_handle(cx).focus(window);
                cx.stop_propagation();
            }
            return;
        }
        if modifiers.modified() {
            return;
        }
        let symbols = self.symbols(cx);
        let rows = self.rows(&symbols, cx);
        if rows.is_empty() {
            return;
        }
        let at = self
            .selected
            .and_then(|it| rows.iter().position(|row| *row == it));
        let keys = keys(&symbols);
        let next = match (event.keystroke.key.as_str(), at) {
            ("up", Some(at)) => at.saturating_sub(1),
            ("down", Some(at)) => (at + 1).min(rows.len() - 1),
            ("up" | "down", None) => 0,
            ("left" | "right", Some(at)) => {
                let symbol = rows[at];
                let open = event.keystroke.key == "right";
                let is_open = !self.closed.contains(&keys[symbol]);
                if has_inside(&symbols, symbol) && (open || is_open) {
                    self.set_open(&keys[symbol], open, cx);
                    at
                } else if open {
                    at
                } else {
                    // To the symbol it is in.
                    let depth = symbols[symbol].depth;
                    let above = rows[..at]
                        .iter()
                        .rposition(|row| symbols[*row].depth < depth);
                    above.unwrap_or(at)
                }
            }
            ("enter", Some(at)) => {
                self.go_to(rows[at], true, window, cx);
                return cx.stop_propagation();
            }
            _ => return,
        };
        self.selected = Some(rows[next]);
        self.scroll_handle.scroll_to_item(next, ScrollStrategy::Top);
        cx.notify();
        cx.stop_propagation();
    }

    fn render_rows(
        &self,
        symbols: &[OutlineSymbol],
        rows: &[usize],
        range: Range<usize>,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = xm_theme::colors(cx);
        let keys = keys(symbols);
        let render = |row: usize| {
            let index = *rows.get(row)?;
            let symbol = symbols.get(index)?;
            let key = keys[index].clone();
            let is_closed = self.closed.contains(&key);
            let mark = has_inside(symbols, index).then(|| {
                let mark = match is_closed {
                    true => Icon::ChevronRight,
                    false => Icon::ChevronDown,
                };
                div()
                    .id(("outline-mark", row))
                    .debug_selector(|| format!("outline-mark-{row}"))
                    .child(icon(mark, px(14.0), colors.text_muted))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_open(&key, is_closed, cx);
                        cx.stop_propagation();
                    }))
            });
            let detail = symbol.detail.clone().map(|detail| {
                let detail = div().text_color(colors.text_muted).child(detail);
                detail.overflow_hidden().whitespace_nowrap()
            });
            let line = div()
                .id(("outline-row", row))
                .debug_selector(|| format!("outline-row-{row}"))
                // All the width of the list, whatever it says: the kinds are in line.
                .w_full()
                .h(px(22.0))
                .pr_2()
                .pl(px(8.0 + 14.0 * symbol.depth as f32))
                .flex()
                .items_center()
                .gap_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .when(self.selected == Some(index), |line| {
                    line.bg(colors.list_selection_background)
                })
                .hover(|line| line.bg(colors.list_selection_background))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.go_to(index, false, window, cx);
                }))
                // Where the mark would be, for the names to be in line.
                .child(div().flex_none().w(px(14.0)).children(mark))
                .child(
                    div()
                        .flex_none()
                        .child(SharedString::from(symbol.name.clone())),
                )
                .children(detail)
                .child(div().flex_1())
                .child(
                    div()
                        .flex_none()
                        .text_color(colors.text_muted)
                        .child(kind_word(symbol.kind)),
                );
            Some(line.into_any_element())
        };
        range.filter_map(render).collect()
    }

    /// What the panel lists, for tests: each symbol after as many dots as it is deep and
    /// `+` if it is closed, with its kind; the selected one after a `>`.
    #[cfg(test)]
    pub(crate) fn row_texts(&self, cx: &App) -> Vec<String> {
        let symbols = self.symbols(cx);
        let keys = keys(&symbols);
        let text = |index: &usize| {
            let symbol = &symbols[*index];
            let selected = if self.selected == Some(*index) {
                "> "
            } else {
                ""
            };
            let closed = if self.closed.contains(&keys[*index]) {
                "+"
            } else {
                ""
            };
            let (dots, kind) = (".".repeat(symbol.depth), kind_word(symbol.kind));
            format!("{selected}{dots}{closed}{} ({kind})", symbol.name)
        };
        self.rows(&symbols, cx).iter().map(text).collect()
    }
}

impl Render for OutlinePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let symbols = self.symbols(cx);
        let rows = self.rows(&symbols, cx);
        self.follow(&symbols, &rows, cx);
        let field = xm_theme::field(cx)
            .debug_selector(|| "outline-filter".into())
            .child(div().flex_1().min_w_0().child(self.filter_editor.clone()));
        let said = match (symbols.is_empty(), rows.is_empty()) {
            (true, _) => Some("The symbols of the file being edited are listed here."),
            (false, true) => Some("No symbol has this in its name."),
            (false, false) => None,
        };
        let said = said.map(|said| div().p_2().text_color(colors.text_muted).child(said));
        let count = rows.len();
        let list = uniform_list(
            "outline",
            count,
            cx.processor(move |this, range, _, cx| this.render_rows(&symbols, &rows, range, cx)),
        );
        // The field is beside what has the keyboard for the list, not in it.
        let list = div()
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
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(said)
            .child(list.track_scroll(self.scroll_handle.clone()).flex_1());
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_xs()
            // Clear of the button the dock has over this corner.
            .child(div().p_2().pr(px(30.0)).child(field))
            .child(list)
    }
}

impl Workspace {
    /// Shows the Outline panel, and the secondary side dock it is in if that was hidden.
    pub fn show_outline(&mut self, cx: &mut Context<Self>) {
        let id = SharedString::from(OutlinePanel::ID);
        let registry = cx.try_global::<SecondarySidePanelRegistry>();
        if registry.is_some_and(|registry| registry.get(&id).is_some()) {
            self.select_secondary_panel(&id, cx);
        }
    }

    /// Shows the docks around the editor area when a folder opens. The secondary side
    /// dock stays hidden while the panels of the core are all it has: those are shown when
    /// asked for.
    pub(crate) fn show_docks_of_folder(&mut self, cx: &App) {
        let registry = cx.try_global::<SecondarySidePanelRegistry>();
        let own = [OutlinePanel::ID, AgentsPanel::ID];
        let other = |panel: &crate::SidePanel| !own.contains(&panel.id.as_ref());
        let secondary = registry.is_some_and(|registry| registry.iter().any(other));
        self.side_dock.show();
        self.bottom_dock.show();
        if secondary {
            self.secondary_dock.show();
        }
    }
}
