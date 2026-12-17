//! Draws the markdown nodes of a view, and lets the user select and copy their text and
//! follow their links (decision-42).

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, ClipboardItem, Context, CursorStyle, FocusHandle, Font, FontStyle, FontWeight,
    Global, Hsla, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, SharedString, StrikethroughStyle, StyledText, TextLayout, TextRun, UnderlineStyle,
    Window, div, font, prelude::*, px,
};
use xm_editor::settings::FONT_FAMILY;
use xm_text::HighlightSpan;
use xm_theme::ThemeColors;

use crate::markdown::{Block, BlockKind, Level, Place, Style, read, text_between};
use crate::{Event, NodeId, NodeKind, TreeView};

/// How much larger than the text around them headings are, by their level.
const HEADING_SIZES: [f32; 6] = [1.7, 1.4, 1.2, 1.1, 1.0, 1.0];
/// How far in the text of a list item starts.
const ITEM_INDENT: Pixels = px(22.0);
/// Lists and quotes further in than this are drawn as deep as this.
const MAX_LEVELS: usize = 12;

/// Says what the pieces of a code are, given the name of its language and the code, or `None`
/// if it does not know the language. A GPUI global, set by whoever knows languages: without
/// it, blocks of code have one colour.
pub struct CodeHighlighter(pub fn(&str, &str, &App) -> Option<Vec<HighlightSpan>>);

impl Global for CodeHighlighter {}

/// The blocks of a text, with those of code highlighted if their language is known.
fn read_highlighted(source: &str, cx: &App) -> Vec<Block> {
    let mut blocks = read(source);
    if let Some(CodeHighlighter(highlight)) = cx.try_global() {
        for block in &mut blocks {
            let language = block.language.as_ref();
            if let Some(spans) = language.and_then(|it| highlight(it, &block.text, cx)) {
                block.highlight(&spans);
            }
        }
    }
    blocks
}

/// What a markdown node keeps while it exists.
pub(crate) struct MarkdownState {
    source: String,
    blocks: Rc<[Block]>,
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

/// Shows where a link leads.
struct LinkTarget(SharedString);

impl Render for LinkTarget {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        div()
            .max_w(px(480.0))
            .px_2()
            .py_1()
            .rounded_sm()
            .border_1()
            .border_color(colors.elevated_border)
            .bg(colors.elevated_background)
            .text_color(colors.text)
            .text_sm()
            .child(self.0.clone())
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
                    blocks: read_highlighted(source, cx).into(),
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
            let text = text_between(&state.blocks, from, to);
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn select_all_markdown(&mut self, id: NodeId, cx: &mut Context<Self>) {
        if let Some(state) = self.markdowns.get_mut(&id)
            && let Some(last) = state.blocks.last()
        {
            let end = (state.blocks.len() - 1, last.text.len());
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
        let selected = state.selected();
        let mut layouts = Vec::with_capacity(state.blocks.len());
        let mut drawn = Vec::with_capacity(state.blocks.len());
        for (index, block) in state.blocks.iter().enumerate() {
            let selected = selected.and_then(|(from, to)| {
                let start = if index == from.0 { from.1 } else { 0 };
                let end = if index == to.0 {
                    to.1
                } else {
                    block.text.len()
                };
                (from.0 <= index && index <= to.0).then_some(start..end)
            });
            let runs = runs(block, selected, &self.font, colors);
            let text = StyledText::new(block.text.clone()).with_runs(runs);
            layouts.push(text.layout().clone());
            let next = state.blocks.get(index + 1).map(|next| next.kind);
            let is_close = (block.kind, next) == (BlockKind::Tight, Some(BlockKind::Tight));
            let space = if is_close { px(3.0) } else { px(9.0) };
            drawn.push(self.render_block(block, text, space, colors));
        }
        let text = Rc::new(Shown {
            blocks: state.blocks.clone(),
            layouts,
        });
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
                let target = SharedString::from(target);
                this.tooltip(move |_, cx| cx.new(|_| LinkTarget(target.clone())).into())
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

    /// A block with the bars of the quotes and the bullets of the lists it is in. The `space`
    /// after it is inside it, so the bar of a quote has no gaps.
    fn render_block(
        &self,
        block: &Block,
        text: StyledText,
        space: Pixels,
        colors: &ThemeColors,
    ) -> AnyElement {
        let size = match block.kind {
            BlockKind::Heading(level) => HEADING_SIZES[usize::from(level) - 1],
            _ => 1.0,
        };
        let content = div().flex_1().min_w_0().pb(space);
        let content = match block.kind {
            BlockKind::Rule => {
                // Its text, which is empty, keeps the place of the block in the selection.
                let line = div().absolute().top_1_2().left_0().right_0().h(px(1.0));
                let place = div().relative().child(text);
                content.child(place.child(line.bg(colors.border)))
            }
            BlockKind::Code => content.child(
                div()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .bg(code_background(colors))
                    .child(text),
            ),
            _ => content.child(text),
        };
        let levels = block.levels.iter().take(MAX_LEVELS).map(|level| {
            let level_of = div().flex_none();
            match level {
                Level::Quote => level_of.w(px(3.0)).mr(px(10.0)).bg(colors.border),
                Level::Item(marker) => level_of
                    .min_w(ITEM_INDENT)
                    .pr(px(6.0))
                    .text_color(colors.text_muted)
                    .children(marker.clone()),
            }
        });
        div()
            .flex()
            .flex_row()
            .min_w_0()
            .text_size(self.font_size * size)
            .children(levels)
            .child(content)
            .into_any_element()
    }
}

/// The blocks of a node as they are on screen, to find what is under the pointer.
struct Shown {
    blocks: Rc<[Block]>,
    layouts: Vec<TextLayout>,
}

impl Shown {
    /// The place in the text nearest to a point.
    fn place_at(&self, point: Point<Pixels>) -> Option<Place> {
        let below = |layout: &TextLayout| point.y < layout.bounds().bottom();
        let Some(index) = self.layouts.iter().position(below) else {
            let last = self.blocks.len().checked_sub(1)?;
            return Some((last, self.blocks[last].text.len()));
        };
        let (layout, text) = (&self.layouts[index], &self.blocks[index].text);
        let at = match layout.index_for_position(point) {
            Err(nearest) => nearest.min(text.len()),
            // The side of the character that is nearer.
            Ok(at) => {
                let next = at + text[at..].chars().next().map_or(0, char::len_utf8);
                let sides = [at, next].map(|side| layout.position_for_index(side));
                match sides {
                    [Some(left), Some(right)]
                        if left.y == right.y && point.x > (left.x + right.x) / 2.0 =>
                    {
                        next
                    }
                    _ => at,
                }
            }
        };
        Some((index, at))
    }

    /// The link whose text is at a point.
    fn link_at(&self, point: Point<Pixels>) -> Option<Arc<str>> {
        let mut blocks = self.blocks.iter().zip(&self.layouts);
        let (block, layout) = blocks.find(|(_, layout)| layout.bounds().contains(&point))?;
        let at = layout.index_for_position(point).ok()?;
        let mut pieces = block.pieces.iter();
        pieces
            .find(|(range, _)| range.contains(&at))?
            .1
            .link
            .clone()
    }
}

/// Whether a link is one the system opens. Any other is the plugin's to follow: the text may
/// come from anywhere, and other schemes can start other programs.
fn is_for_the_system(target: &str) -> bool {
    let scheme = target.split_once(':').map(|(scheme, _)| scheme);
    let known = ["http", "https", "mailto"];
    scheme.is_some_and(|scheme| known.iter().any(|known| scheme.eq_ignore_ascii_case(known)))
}

/// Behind code. Seen on any background of the theme, which a view can be on several of.
fn code_background(colors: &ThemeColors) -> Hsla {
    colors.text.opacity(0.1)
}

/// How each piece of a block's text is drawn, with the selected part marked.
fn runs(
    block: &Block,
    selected: Option<Range<usize>>,
    base: &Font,
    colors: &ThemeColors,
) -> Vec<TextRun> {
    let is_code = block.kind == BlockKind::Code;
    let is_quote = block.levels.contains(&Level::Quote);
    let selected = selected.unwrap_or(0..0);
    let mut runs = Vec::new();
    for (range, style) in &block.pieces {
        let Style {
            strong,
            emphasis,
            strikethrough,
            code,
            link,
            syntax,
        } = style;
        let color = match (link, syntax) {
            (Some(_), _) => colors.accent,
            (None, Some(kind)) => colors.syntax.color(*kind),
            (None, None) if is_quote => colors.text_muted,
            (None, None) => colors.text,
        };
        let mut font = match is_code || *code {
            true => font(FONT_FAMILY),
            false => base.clone(),
        };
        if *strong || matches!(block.kind, BlockKind::Heading(_)) {
            font.weight = FontWeight::BOLD;
        }
        if *emphasis {
            font.style = FontStyle::Italic;
        }
        let cut = |at: usize| at.clamp(range.start, range.end);
        let (from, to) = (cut(selected.start), cut(selected.end));
        for (part, is_selected) in [
            (range.start..from, false),
            (from..to, true),
            (to..range.end, false),
        ] {
            if part.is_empty() {
                continue;
            }
            let background = code.then_some(code_background(colors));
            runs.push(TextRun {
                len: part.len(),
                font: font.clone(),
                color,
                background_color: match is_selected {
                    true => Some(colors.editor_selection),
                    false => background,
                },
                underline: link.is_some().then_some(UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(color),
                    wavy: false,
                }),
                strikethrough: strikethrough.then_some(StrikethroughStyle {
                    thickness: px(1.0),
                    color: Some(color),
                }),
            });
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, point};
    use xm_text::SyntaxKind;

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

    #[gpui::test]
    fn pieces_are_drawn_in_the_colours_of_the_theme(cx: &mut TestAppContext) {
        cx.update(xm_theme::init);
        let colors = cx.update(|cx| xm_theme::colors(cx));
        let drawn = |source: &str, selected| {
            let base = font("Base");
            runs(&read(source)[0], selected, &base, &colors)
        };
        let heading = drawn("# Title", None);
        assert_eq!(heading[0].font.weight, FontWeight::BOLD);
        assert_eq!(heading[0].color, colors.text);
        let link = &drawn("[a](b)", None)[0];
        assert_eq!(
            (link.color, link.underline.is_some()),
            (colors.accent, true)
        );
        assert_eq!(drawn("> said", None)[0].color, colors.text_muted);
        let code = &drawn("`a`", None)[0];
        assert_eq!(code.font.family, FONT_FAMILY);
        assert_eq!(code.background_color, Some(code_background(&colors)));
        assert_eq!(drawn("```\na\n```", None)[0].font.family, FONT_FAMILY);
        // Code in a language that is known, in the colours of the editor.
        cx.update(|cx| {
            cx.set_global(CodeHighlighter(|language, code, _| {
                let keyword = HighlightSpan::new(0..code.len() - 1, SyntaxKind::Keyword);
                (language == "known").then(|| vec![keyword])
            }));
        });
        let code = |language: &str| {
            let source = format!("> ```{language}\n> abc\n> ```");
            let blocks = cx.update(|cx| read_highlighted(&source, cx));
            let runs = runs(&blocks[0], Some(0..1), &font("Base"), &colors);
            let part = |run: &TextRun| (run.len, run.color, run.background_color.is_some());
            assert!(runs.iter().all(|run| run.font.family == FONT_FAMILY));
            runs.iter().map(part).collect::<Vec<_>>()
        };
        let (keyword, rest) = (colors.syntax.color(SyntaxKind::Keyword), colors.text_muted);
        let expected = [(1, keyword, true), (1, keyword, false), (1, rest, false)];
        assert_eq!(code("known"), expected);
        for other in ["other", ""] {
            assert_eq!(code(other), [(1, rest, true), (2, rest, false)]);
        }
        // What is selected, across two pieces.
        let parts = drawn("ab*cd*", Some(1..3));
        let parts = parts.iter().map(|run| (run.len, run.background_color));
        let marked = Some(colors.editor_selection);
        let expected = [(1, None), (1, marked), (1, marked), (1, None)];
        assert_eq!(parts.collect::<Vec<_>>(), expected);
    }
}
