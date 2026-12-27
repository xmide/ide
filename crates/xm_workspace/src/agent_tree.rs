//! The tree of the chat, in a tab: a card for the chat, and under it one for each of its subagents,
//! joined by lines (`agent_tree/place.rs` says where each is).
//!
//! It is the list of the Agents panel as a map: whose each is, how it goes and what it was given
//! to do, no more than is known. It is always the chat of the window: another one takes its place,
//! and without one the tab says so. Nothing of it is kept when the window closes, as the chat is
//! not.
//!
//! It is as wide as the tab and scrolls down, and only the cards in view are made. They are placed
//! again when one comes or goes, not when one goes on otherwise.

use std::collections::HashMap;
use std::ops::Range;

use gpui::{
    App, Context, Div, Entity, FocusHandle, Focusable, Hsla, LineFragment, Pixels, Render,
    SharedString, Subscription, UniformListScrollHandle, WeakEntity, Window, canvas, div,
    prelude::*, px, uniform_list,
};
use xm_agents::SessionKey;
use xm_editor::EditorOptions;
use xm_icons::{Icon, icon};
use xm_theme::{OneLine, ThemeColors};

use crate::Workspace;
use crate::agent_chat::{AgentChat, Chat, Name};
use crate::agents_panel::{in_words, name_in_line, state_in_word};
use crate::custom_editors::CustomEditorView;

mod place;

use place::{Cell, Placement, place};

/// A line of what a subagent was given to do, and its letters.
const SAID_LINE: Pixels = px(18.0);
const SAID_SIZE: Pixels = px(11.0);
/// A card, and what is over each for the lines.
const CARD_HEIGHT: Pixels = px(96.0);
const GAP: Pixels = px(20.0);
/// How wide a column is, with what is before its cards. Narrower only if one has no room.
const WIDTH: [Pixels; 2] = [px(236.0), px(320.0)];
/// How far in the cards of a column are, and each level more.
const STEP: f32 = 16.0;
const MARGIN: Pixels = px(14.0);
/// What a card has before and after its texts.
const PADDING: Pixels = px(10.0);
/// Where the line comes to a card, from its top: at its name.
const NAME_AT: Pixels = px(18.0);

pub(crate) struct AgentTree {
    chat: Entity<AgentChat>,
    focus_handle: FocusHandle,
    scroll: UniformListScrollHandle,
    /// The subagents as they were placed, each with how many are over it.
    rows: Vec<(SessionKey, usize)>,
    placement: Placement<SessionKey>,
    /// How wide the tab is. Nothing until it is known.
    width: Pixels,
    code_font: SharedString,
    /// How many times the cards were placed, and rows of them were made.
    #[cfg(test)]
    pub(crate) made: [usize; 2],
    _changed: Subscription,
}

impl Focusable for AgentTree {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl AgentTree {
    fn new(chat: Entity<AgentChat>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            rows: Vec::new(),
            placement: Placement::default(),
            width: px(0.0),
            code_font: SharedString::default(),
            #[cfg(test)]
            made: [0; 2],
            _changed: cx.observe(&chat, |_, _, cx| cx.notify()),
            chat,
        }
    }

    /// Those that are placed, in view or not.
    #[cfg(test)]
    pub(crate) fn placed(&self) -> std::collections::BTreeSet<SessionKey> {
        let cells = self.placement.columns.iter().flatten();
        cells.map(|it| it.key).collect()
    }

    /// Places the cards again if there are others, or the tab has room for more or fewer columns.
    fn follow(&mut self, cx: &App) {
        let columns = ((self.width - MARGIN * 2.0) / WIDTH[0]).max(1.0) as usize;
        let Some(chat) = self.chat.read(cx).chat() else {
            return;
        };
        let rows = chat.subagents().iter().map(|it| (it.key, it.depth));
        let is_same = self.placement.columns.len() == columns;
        if is_same && rows.clone().eq(self.rows.iter().copied()) {
            return;
        }
        self.rows = rows.collect();
        let before = match is_same {
            true => std::mem::take(&mut self.placement.branches),
            false => HashMap::new(),
        };
        self.placement = place(&self.rows, columns, &before);
        #[cfg(test)]
        {
            self.made[0] += 1;
        }
    }

    /// How many there are and how they go, always in view.
    fn render_header(chat: &Chat, colors: &ThemeColors) -> Div {
        let [all, asking, running] = in_words(chat);
        let asking = asking.map(|text| {
            let color = colors.notification_warning;
            let line = div().debug_selector(|| "agent-tree-asking".into());
            let line = line.flex().items_center().gap_1().text_color(color);
            line.child(icon(Icon::TriangleAlert, px(12.0), color))
                .child(text)
        });
        div()
            .flex_none()
            .px(MARGIN)
            .py_2()
            .flex()
            .flex_wrap()
            .gap_x_3()
            .border_b_1()
            .border_color(colors.border)
            .text_color(colors.text_muted)
            .child(all.unwrap_or_else(|| "The chat has no subagents".into()))
            .children(asking)
            .children(running)
    }

    /// The cards of these rows, and the lines that come to them or go past.
    fn render_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<Div> {
        let chat = self.chat.clone();
        let chat = chat.read(cx);
        let Some(chat) = chat.chat() else {
            return Vec::new();
        };
        let colors = xm_theme::colors(cx);
        let color = colors.text_muted.opacity(0.5);
        let room = self.width - MARGIN * 2.0;
        let width = (room / self.placement.columns.len() as f32).min(WIDTH[1]);
        let used = self.placement.used();
        // Over the middle of the cards that are there.
        let middle = MARGIN + (width * (used.start + used.end) as f32 + px(STEP)) / 2.0;
        let rows: Vec<_> = range
            .map(|row| {
                let root = div().relative().w_full().h(GAP + CARD_HEIGHT);
                let Some(row) = row.checked_sub(1) else {
                    let width = width - px(STEP);
                    let card = self.render_card(chat, None, width, &colors, cx);
                    return root.child(card.left(middle - width / 2.0));
                };
                let cells = self.placement.columns.iter().enumerate();
                let cells = cells.filter_map(|(column, cells)| {
                    let left = MARGIN + width * column as f32;
                    Some((left, cells.get(row)?))
                });
                // From the chat to the columns.
                let over = (row == 0).then(|| {
                    let at = |column: usize| MARGIN + px(STEP / 2.0) + width * column as f32;
                    let (first, last) = (at(used.start), at(used.end - 1));
                    let end = last.max(middle);
                    [
                        line(color, (middle, px(0.0)), (px(1.0), GAP / 2.0)),
                        line(color, (first, GAP / 2.0), (end - first, px(1.0))),
                    ]
                });
                root.children(over.into_iter().flatten())
                    .children(cells.flat_map(|(left, cell)| {
                        let in_by = px(STEP * (cell.level + 1) as f32);
                        let card = self.render_card(chat, Some(cell), width - in_by, &colors, cx);
                        let card = card.left(left + in_by);
                        let mut all = lines(cell, left, row == 0, color);
                        all.push(div().child(card));
                        all
                    }))
            })
            .collect();
        #[cfg(test)]
        {
            self.made[1] += rows.len();
        }
        rows
    }

    /// The card of a subagent, or that of the chat.
    fn render_card(
        &self,
        chat: &Chat,
        cell: Option<&Cell<SessionKey>>,
        width: Pixels,
        colors: &ThemeColors,
        cx: &App,
    ) -> Div {
        let its = cell.and_then(|cell| Some((cell, chat.subagents().get(cell.at)?)));
        let font = &self.code_font;
        let (id, name, state, said, under) = match its {
            Some((cell, it)) => (
                cell.at.to_string(),
                it.name(),
                it.state,
                chat.given(it),
                cell.under,
            ),
            None => {
                let name = Name {
                    text: chat.name.clone(),
                    is_its: false,
                    nth: None,
                };
                let all = self.rows.len();
                ("chat".into(), name, chat.own_state(), None, all)
            }
        };
        let whose = match its {
            Some((_, it)) => div()
                .flex_1()
                .min_w_0()
                .flex()
                .gap_1()
                .child(div().flex_none().child("Subagent of"))
                .child(name_in_line(chat.name_of(it.parent), font, colors)),
            None => div().flex_1().child("The chat"),
        };
        let first = div()
            .flex()
            .items_center()
            .gap_2()
            .child(name_in_line(name, font, colors).flex_1())
            .child(state_in_word(
                format!("agent-card-state-{id}"),
                state,
                colors,
            ));
        let second = div()
            .flex()
            .gap_2()
            .text_size(px(11.0))
            .text_color(colors.text_muted)
            .child(whose)
            .children((under > 0).then(|| div().flex_none().child(format!("{under} under it"))));
        let said = said.map(|it| {
            let said = div().debug_selector(|| format!("agent-card-said-{id}"));
            // Within the border of the card too.
            let lines = in_two_lines(&it, width - PADDING * 2.0 - px(2.0), font, cx);
            said.mt_1()
                .line_height(SAID_LINE)
                .text_size(SAID_SIZE)
                .font_family(font.clone())
                .children(lines.map(|it| div().one_line(it)))
        });
        div()
            .debug_selector(|| format!("agent-card-{id}"))
            .absolute()
            .top(GAP)
            .w(width)
            .h(CARD_HEIGHT)
            .px(PADDING)
            .py(px(7.0))
            .overflow_hidden()
            .rounded(xm_theme::CONTROL_RADIUS)
            .border_1()
            .border_color(match state.0 {
                "Needs you" => colors.notification_warning,
                _ => colors.surface_border,
            })
            .child(first)
            .child(second)
            .children(said)
    }
}

/// The first line of `text` where there is room for `width`, and all the rest for a second, which is
/// cut with a sign as it is drawn: GPUI has no safe way for more than one line.
pub(crate) fn in_two_lines(
    text: &str,
    width: Pixels,
    font: &SharedString,
    cx: &App,
) -> [String; 2] {
    let system = cx.text_system();
    let mut wrapper = system.line_wrapper(gpui::font(font.clone()), SAID_SIZE);
    let text_of = [LineFragment::text(text)];
    let end = wrapper.wrap_line(&text_of, width).next();
    let (first, rest) = text.split_at(end.map_or(text.len(), |it| it.ix));
    [first.trim_end().into(), rest.into()]
}

fn line(color: Hsla, (left, top): (Pixels, Pixels), (width, height): (Pixels, Pixels)) -> Div {
    let line = div().absolute().left(left).top(top);
    line.w(width).h(height).bg(color)
}

/// The lines beside a card in a column that starts at `left`: to it, and past it to others.
fn lines(cell: &Cell<SessionKey>, left: Pixels, is_first: bool, color: Hsla) -> Vec<Div> {
    let at = |level: usize| left + px(STEP * (level as f32 + 0.5));
    // The first of a column hangs from the line under the chat.
    let top = if is_first { GAP / 2.0 } else { px(0.0) };
    let (elbow, end) = (GAP + NAME_AT, GAP + CARD_HEIGHT);
    let past = (0..=cell.level).filter(|it| cell.goes_on & (1 << it) != 0);
    let past = past.map(|it| line(color, (at(it), top), (px(1.0), end - top)));
    let its = at(cell.level);
    past.chain([
        line(color, (its, top), (px(1.0), elbow - top)),
        line(color, (its, elbow), (px(STEP / 2.0), px(1.0))),
    ])
    .collect()
}

impl Render for AgentTree {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let window_id = window.window_handle().window_id();
        self.code_font = EditorOptions::of_window(window_id, None, cx).font_family;
        // How wide the tab is is known only when it is laid out.
        let this = cx.entity();
        let measure = canvas(
            move |bounds, _, cx| {
                let id = this.entity_id();
                this.update(cx, |this, cx| {
                    if this.width != bounds.size.width {
                        this.width = bounds.size.width;
                        // While the window is drawn a notify asks for no other frame.
                        cx.defer(move |cx| cx.notify(id));
                    }
                });
            },
            |_, (), _, _| {},
        );
        let is_known = self.width > px(0.0);
        if is_known {
            self.follow(cx);
        }
        let root = div()
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(12.0))
            .child(measure.absolute().size_full());
        let Some(chat) = self.chat.read(cx).chat() else {
            let none = "There is no chat with an agent. One that is started in the Agents panel is \
                        drawn here, with its subagents.";
            let none = div()
                .debug_selector(|| "agent-tree-none".into())
                .child(none);
            return root.child(none.p(MARGIN).text_color(colors.text_muted));
        };
        let cards = is_known.then(|| {
            let rows = cx.processor(|this, range, _, cx| this.render_rows(range, cx));
            let rows = uniform_list("agent-tree-rows", self.placement.rows() + 1, rows);
            rows.track_scroll(self.scroll.clone()).flex_1().min_h_0()
        });
        root.child(Self::render_header(chat, &colors))
            .children(cards)
    }
}

impl Workspace {
    /// Whether there is a chat with an agent in this window.
    pub(crate) fn has_agent_chat(&self, cx: &App) -> bool {
        let chat = self.agent_chat.as_ref();
        chat.is_some_and(|it| it.read(cx).chat().is_some())
    }

    /// Goes to the tab with the tree of the chat, opened first if there is none.
    pub fn show_agent_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.agent_tree.as_ref().and_then(WeakEntity::upgrade);
        let open = open.map(|tab| tab.entity_id());
        if let Some(view) = open.filter(|view| self.pane_of(*view, cx).is_some()) {
            return self.show_tab(view, window, cx);
        }
        let Some(chat) = self.agent_chat.clone() else {
            return;
        };
        let tab = cx.new(|cx| AgentTree::new(chat, cx));
        self.agent_tree = Some(tab.downgrade());
        let built = CustomEditorView::new(tab, cx);
        self.open_view_tab("Agent Tree", built, window, cx);
    }
}
