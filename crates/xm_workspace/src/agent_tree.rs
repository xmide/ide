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
//!
//! One card is chosen, with the pointer or the keyboard, and stays so. A click or Enter opens its
//! conversation in the Agents panel, where also what it asks is answered. A card that has just come
//! where it is takes no click: that was for what was there before.
//!
//! What is under a card is folded by the user only: its card says then how many those are and how
//! they go. It is kept until there is another chat or the tab is closed.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, ClickEvent, Context, Div, Entity, FocusHandle, Focusable, Hsla, KeyDownEvent,
    LineFragment, MouseButton, Pixels, Render, ScrollStrategy, SharedString, Stateful,
    Subscription, UniformListScrollHandle, WeakEntity, Window, canvas, div, prelude::*, px,
    uniform_list,
};
use xm_agents::{ActivityKind, SessionKey};
use xm_editor::EditorOptions;
use xm_icons::{Icon, icon};
use xm_theme::{OneLine, ThemeColors};

use crate::Workspace;
use crate::agent_chat::{AgentChat, Chat, DESCRIPTION_LENGTH, Name};
use crate::agents_panel::{Whole, how_they_go, in_words, name_in_line, not_there, state_in_word};
use crate::custom_editors::CustomEditorView;
use crate::icon_button::Tooltip;

mod place;

use place::{Cell, Placement, place};

/// How long a card is where it is before a click is for it.
const NOT_YET: Duration = Duration::from_millis(500);
/// How much of what a subagent was given to do is shown beside the pointer, in letters.
const WHOLE_LENGTH: usize = 1000;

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

/// The chat has no key here: it has none until the agent is ready.
type Card = Option<SessionKey>;

/// Where a card is, its column and row, and since when.
type Spot = ((usize, usize), Instant);

pub(crate) struct AgentTree {
    workspace: WeakEntity<Workspace>,
    chat: Entity<AgentChat>,
    /// Which chat is drawn: the keys of another are for others.
    number: Option<u64>,
    focus_handle: FocusHandle,
    scroll: UniformListScrollHandle,
    /// The subagents as they were placed, each with how many are over it.
    rows: Vec<(SessionKey, usize)>,
    placement: Placement<SessionKey>,
    spots: HashMap<Card, Spot>,
    /// When all of them moved last, as in a tab that is wider now.
    moved: Option<Instant>,
    pub(crate) chosen: Card,
    /// Those that say what is under them in place of having it drawn there.
    folded: HashSet<SessionKey>,
    /// Whether they were folded or unfolded since the cards were placed.
    is_folded_anew: bool,
    /// The one that the button went down on, if the click is for it.
    pressed: Option<Card>,
    /// The rows that are in view.
    shown: Range<usize>,
    /// Where the cards are drawn. Nothing until it is known.
    area: Bounds<Pixels>,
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
    fn new(
        workspace: WeakEntity<Workspace>,
        chat: Entity<AgentChat>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            workspace,
            number: None,
            focus_handle: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            rows: Vec::new(),
            placement: Placement::default(),
            spots: HashMap::new(),
            moved: None,
            chosen: None,
            folded: HashSet::new(),
            is_folded_anew: false,
            pressed: None,
            shown: 0..0,
            area: Bounds::default(),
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

    #[cfg(test)]
    pub(crate) fn scroll_to_start(&self, cx: &mut Context<Self>) {
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    /// The row of the chosen card, and those that are in view.
    #[cfg(test)]
    pub(crate) fn chosen_row(&self) -> (usize, Range<usize>) {
        (self.spots[&self.chosen].0.1, self.shown.clone())
    }

    /// Places the cards again if there are others, or the tab has room for more or fewer columns.
    fn follow(&mut self, cx: &App) {
        let columns = ((self.area.size.width - MARGIN * 2.0) / WIDTH[0]).max(1.0) as usize;
        let Some(chat) = self.chat.read(cx).chat() else {
            return;
        };
        if self.number != Some(chat.number) {
            self.number = Some(chat.number);
            self.placement = Placement::default();
            self.spots.clear();
            (self.chosen, self.pressed) = (None, None);
            self.folded.clear();
        }
        let rows = chat.subagents().iter().map(|it| (it.key, it.depth));
        let is_same = self.placement.columns.len() == columns;
        let is_folded_anew = std::mem::take(&mut self.is_folded_anew);
        if is_same && !is_folded_anew && rows.clone().eq(self.rows.iter().copied()) {
            return;
        }
        let old = std::mem::replace(&mut self.rows, rows.collect());
        let branches = match is_same {
            true => std::mem::take(&mut self.placement.branches),
            false => HashMap::new(),
        };
        self.placement = place(&self.rows, &self.folded, columns, &branches);
        #[cfg(test)]
        {
            self.made[0] += 1;
        }
        let now = cx.background_executor().now();
        // The chat is over the middle of the columns that have something.
        let used = self.placement.used();
        let mut spots = vec![(None, (used.start + used.end, 0))];
        for (column, cells) in self.placement.columns.iter().enumerate() {
            let its = cells.iter().enumerate();
            spots.extend(its.map(|(row, it)| (Some(it.key), (column, row + 1))));
        }
        let before = std::mem::take(&mut self.spots);
        let spots = spots.into_iter().map(|(card, place)| {
            let since = before.get(&card).filter(|it| it.0 == place);
            (card, (place, since.map_or(now, |it| it.1)))
        });
        self.spots = spots.collect();
        let is_scrolled = self.scroll.0.borrow().base_handle.offset().y < px(0.0);
        if is_scrolled && self.shown.end > self.placement.rows() + 1 {
            // It is shorter than what was in view: it is scrolled.
            self.moved = Some(now);
        }
        let was_at = before.get(&self.chosen).map(|it| it.0);
        // In the place of one that is gone or folded, the one that had started it.
        self.chosen = self.drawn(&old, self.chosen);
        let is_at = self.spots.get(&self.chosen).map(|it| it.0);
        // The first and the last row can be in view in part.
        let is_whole = |row: usize| self.shown.start < row && row + 1 < self.shown.end;
        if was_at.is_some_and(|it| self.shown.contains(&it.1))
            && is_at.is_some_and(|it| !is_whole(it.1))
            && was_at != is_at
        {
            self.bring_in_view();
            self.moved = Some(now);
        }
    }

    /// This card or, if it is not drawn, the nearest over it that is.
    fn drawn(&self, rows: &[(SessionKey, usize)], mut card: Card) -> Card {
        while let Some(key) = card
            && !self.spots.contains_key(&card)
        {
            card = over(rows, key);
        }
        card
    }

    fn cell(&self, key: SessionKey) -> Option<&Cell<SessionKey>> {
        let mut cells = self.placement.columns.iter().flatten();
        cells.find(|it| it.key == key)
    }

    /// The branches that have something under them.
    fn branches(&self) -> impl Iterator<Item = SessionKey> {
        let pairs = self.rows.windows(2);
        pairs.filter_map(|it| (it[0].1 == 0 && it[1].1 > 0).then_some(it[0].0))
    }

    /// Whether what is under a card is folded. Of the chat, whether all branches are.
    fn is_folded(&self, card: Card) -> bool {
        match card {
            Some(key) => self.folded.contains(&key),
            None => self.branches().all(|it| self.folded.contains(&it)),
        }
    }

    /// Folds what is under a card, or unfolds it. Of the chat, all branches: they are placed anew.
    fn fold(&mut self, card: Card, cx: &mut Context<Self>) {
        match (card, self.is_folded(card)) {
            (Some(key), true) => {
                self.folded.remove(&key);
            }
            (Some(key), false) if self.cell(key).is_some_and(|it| it.under > 0) => {
                self.folded.insert(key);
            }
            (Some(_), false) => return,
            (None, true) => self.folded.clear(),
            (None, false) => {
                let all: Vec<_> = self.branches().collect();
                self.folded.extend(all);
            }
        }
        if card.is_none() {
            self.placement.branches.clear();
        }
        // This card stays where it is. What was chosen can be in it now, or go out of view.
        self.chosen = card;
        self.is_folded_anew = true;
        self.follow(cx);
        cx.notify();
    }

    fn bring_in_view(&self) {
        if let Some(((_, row), _)) = self.spots.get(&self.chosen) {
            self.scroll.scroll_to_item(*row, ScrollStrategy::Center);
        }
    }

    fn choose(&mut self, card: Card, cx: &mut Context<Self>) {
        self.chosen = card;
        self.bring_in_view();
        cx.notify();
    }

    /// Opens the conversation of a card. Of one that is gone since it was drawn nothing is opened.
    pub(crate) fn open(
        &mut self,
        card: Card,
        by_enter: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chat = self.chat.read(cx).chat();
        let is_there = |chat: &Chat| {
            // Another chat can have the same keys for others.
            let is_drawn = self.number == Some(chat.number);
            let mut rows = chat.subagents().iter();
            card.is_none() || is_drawn && rows.any(|it| Some(it.key) == card)
        };
        if chat.is_some_and(is_there) {
            self.chosen = card;
            cx.notify();
            let _ = self
                .workspace
                .update(cx, |it, cx| it.show_session(card, by_enter, window, cx));
        }
    }

    /// Whether a click is for this card: it did not just come where it is.
    fn is_settled(&self, card: Card, cx: &App) -> bool {
        let now = cx.background_executor().now();
        let is_old = |since: Instant| now.duration_since(since) >= NOT_YET;
        self.spots.get(&card).is_some_and(|it| is_old(it.1)) && self.moved.is_none_or(is_old)
    }

    /// The card that a key leads to: up and down in the column, where the first that one started is
    /// right under it, or as many as are in view; to the left the one that started it, and from one
    /// that the chat did, and to the right, the column beside.
    fn next(&self, key: &str) -> Option<Card> {
        let ((column, row), _) = *self.spots.get(&self.chosen)?;
        let card = |column: usize, row: usize| {
            let cells = self.placement.columns.get(column)?;
            let cell = cells.get(row.min(cells.len().checked_sub(1)?))?;
            Some(Some(cell.key))
        };
        // As many as have room, less one that stays in view.
        let page = (self.area.size.height / (GAP + CARD_HEIGHT)) as usize;
        let page = page.saturating_sub(1).max(1);
        let chosen = match (key, self.chosen) {
            ("home", _) => return Some(None),
            ("end", _) => {
                let last = self.rows.last().map(|it| it.0);
                return Some(self.drawn(&self.rows, last));
            }
            ("pagedown", None) => return card(self.placement.used().start, page - 1),
            ("down", None) => return self.rows.first().map(|it| Some(it.0)),
            (_, chosen) => chosen?,
        };
        match key {
            "up" if row == 1 => Some(None),
            "up" => card(column, row - 2),
            "down" => card(column, row),
            "pageup" if row <= page => Some(None),
            "pageup" => card(column, row - page - 1),
            "pagedown" => card(column, row + page - 1),
            "right" => (column + 1..self.placement.columns.len()).find_map(|it| card(it, row - 1)),
            "left" => match over(&self.rows, chosen) {
                Some(it) => Some(Some(it)),
                None => (0..column).rev().find_map(|it| card(it, row - 1)),
            },
            _ => None,
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        match event.keystroke.key.as_str() {
            // Not the one that is held since it opened the tab.
            "enter" if !event.is_held => self.open(self.chosen, true, window, cx),
            "enter" => {}
            "n" => self.go_to_asking(cx),
            "space" if !event.is_held => {
                self.fold(self.chosen, cx);
                // Also with nothing to fold: it is drawn now, not when something else changes.
                self.choose(self.chosen, cx);
            }
            "space" => {}
            key @ ("up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown") => {
                if let Some(card) = self.next(key) {
                    self.choose(card, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Chooses the next subagent that needs the user, and brings it in view: what it is in is
    /// unfolded.
    fn go_to_asking(&mut self, cx: &mut Context<Self>) {
        self.follow(cx);
        let rows = self.chat.read(cx).chat().map_or(&[][..], Chat::subagents);
        let at = rows.iter().position(|it| Some(it.key) == self.chosen);
        let (before, after) = rows.split_at(at.map_or(0, |it| it + 1));
        let mut all = after.iter().chain(before);
        if let Some(it) = all.find(|it| it.kind == ActivityKind::Waiting) {
            let card = Some(it.key);
            while let Some(key) = self.drawn(&self.rows, card)
                && Some(key) != card
            {
                self.folded.remove(&key);
                self.is_folded_anew = true;
                self.follow(cx);
            }
            self.choose(card, cx);
        }
    }

    /// All of what a card says, beside the pointer.
    pub(crate) fn whole(&self, card: Card, cx: &App) -> Option<Whole> {
        let chat = self.chat.read(cx).chat()?;
        let its = |key| chat.subagents().iter().find(|it| it.key == key);
        let (name, said, state) = match card {
            Some(key) => {
                let it = its(key)?;
                let mut state = format!("{}. {}", it.state.0, it.why);
                let folded = self.cell(key).map(|it| self.folded_in(chat, it));
                let folded: Vec<_> = folded.into_iter().flatten().flatten().collect();
                if !folded.is_empty() {
                    state += &format!(" Folded under it: {}.", folded.join(", "));
                }
                (chat.longer_name(it), chat.given(it, WHOLE_LENGTH), state)
            }
            None => (name_of(chat), [None, None], chat.own_state().0.into()),
        };
        Some(Whole {
            name,
            said,
            state,
            code_font: self.code_font.clone(),
        })
    }

    /// How many there are and how they go, always in view.
    fn render_header(chat: &Chat, colors: &ThemeColors, cx: &Context<Self>) -> Div {
        let [all, asking, running] = in_words(chat);
        let asking = asking.map(|text| {
            let color = colors.notification_warning;
            div()
                .id("agent-tree-asking")
                .debug_selector(|| "agent-tree-asking".into())
                .flex()
                .items_center()
                .gap_1()
                .text_color(color)
                .cursor_pointer()
                .hover(|it| it.underline())
                .tooltip(|_, cx| {
                    cx.new(|_| Tooltip("Go to the next one (N), and unfold what it is in".into()))
                        .into()
                })
                .on_click(cx.listener(|this, _, _, cx| this.go_to_asking(cx)))
                .child(icon(Icon::TriangleAlert, px(12.0), color))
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
            .children(not_there(chat).into_iter().flatten().map(|it| {
                let note = div().debug_selector(|| "agent-tree-not-there".into());
                note.child(it)
            }))
    }

    /// The cards of these rows, and the lines that come to them or go past.
    fn render_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<Div> {
        let chat = self.chat.clone();
        let chat = chat.read(cx);
        let Some(chat) = chat.chat() else {
            return Vec::new();
        };
        // It asks for the first one alone too, before those in view.
        self.shown = range.clone();
        let colors = xm_theme::colors(cx);
        let color = colors.text_muted.opacity(0.5);
        let room = self.area.size.width - MARGIN * 2.0;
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
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let its = cell.and_then(|cell| Some((cell, chat.subagents().get(cell.at)?)));
        let card: Card = its.map(|(_, it)| it.key);
        let font = &self.code_font;
        let (id, name, state, said, under) = match its {
            Some((cell, it)) => (
                cell.at.to_string(),
                it.name(),
                it.state,
                chat.given(it, DESCRIPTION_LENGTH),
                cell.under,
            ),
            None => {
                let (name, all) = (name_of(chat), self.rows.len());
                ("chat".into(), name, chat.own_state(), [None, None], all)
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
            .children((under > 0).then(|| self.render_toggle(card, under, &id, colors, cx)));
        let [asking, others] = its.map_or([None, None], |(cell, _)| self.folded_in(chat, cell));
        let is_asked = asking.is_some();
        let folded = (is_asked || others.is_some()).then(|| {
            let color = colors.notification_warning;
            let line = div().debug_selector(|| format!("agent-card-folded-{id}"));
            line.min_w_0()
                .flex()
                .items_center()
                .gap_1()
                .text_color(colors.text_muted)
                .children(asking.map(|it| {
                    let its = div().flex_none().flex().items_center().gap_1();
                    let sign = icon(Icon::TriangleAlert, px(11.0), color);
                    its.text_color(color).child(sign).child(it)
                }))
                .children(others.map(|it| div().min_w_0().one_line(it)))
        });
        let [said, last] = said;
        let said = said.map(|it| {
            let said = div().debug_selector(|| format!("agent-card-said-{id}"));
            // Within the border of the card too.
            let room = width - PADDING * 2.0 - px(2.0);
            let its = |it: String| div().min_w_0().font_family(font.clone()).one_line(it);
            let lines = match last {
                // One of the two lines is for those that are folded.
                _ if folded.is_some() => [its(it.into()), div()],
                None => in_two_lines(&it, room, font, cx).map(its),
                Some(last) => {
                    let line = div().flex().gap_1().text_color(colors.text_muted);
                    [its(it.into()), line.child("Last:").child(its(last.into()))]
                }
            };
            said.children(lines)
        });
        let third = div()
            .mt_1()
            .line_height(SAID_LINE)
            .text_size(SAID_SIZE)
            .children(said)
            .children(folded);
        let is_chosen = self.chosen == card;
        let hovered = colors.list_selection_background;
        let this = cx.weak_entity();
        div()
            .id(SharedString::from(format!("{card:?}")))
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
                _ if is_chosen => colors.accent,
                word if is_asked || word == "Needs you" => colors.notification_warning,
                _ => colors.surface_border,
            })
            .when(is_chosen, |it| it.bg(hovered))
            .cursor_pointer()
            .hover(move |it| it.bg(hovered))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.pressed = this.is_settled(card, cx).then_some(card);
                }),
            )
            .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                if this.pressed.take() == Some(card) && click.click_count() == 1 {
                    this.open(card, false, window, cx);
                }
            }))
            .tooltip(move |_, cx| {
                let whole = this.upgrade().and_then(|it| it.read(cx).whole(card, cx));
                match whole {
                    Some(whole) => cx.new(|_| whole).into(),
                    None => cx.new(|_| gpui::Empty).into(),
                }
            })
            .child(first)
            .child(second)
            .child(third)
    }

    /// How those go that are folded under a card, if they are.
    fn folded_in(&self, chat: &Chat, cell: &Cell<SessionKey>) -> [Option<String>; 2] {
        let its = chat.subagents().get(cell.at + 1..=cell.at + cell.under);
        let its = its.filter(|_| self.folded.contains(&cell.key));
        its.map_or([None, None], how_they_go)
    }

    /// How many are under a card, which folds and unfolds them: of the chat, all branches.
    fn render_toggle(
        &self,
        card: Card,
        under: usize,
        id: &str,
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let id = format!("agent-card-fold-{id}");
        let count = div().flex_none().id(SharedString::from(id.clone()));
        let text = format!("{under} under it");
        if card.is_none() && self.branches().next().is_none() {
            return count.child(text);
        }
        let (sign, title) = match (self.is_folded(card), card) {
            (true, None) => (Icon::ChevronRight, "Unfold all (Space)"),
            (true, _) => (Icon::ChevronRight, "Unfold what is under it (Space)"),
            (false, None) => (Icon::ChevronDown, "Fold all branches (Space)"),
            (false, _) => (Icon::ChevronDown, "Fold what is under it (Space)"),
        };
        let hovered = colors.border;
        count
            .debug_selector(|| id)
            .flex()
            .items_center()
            .gap_1()
            .rounded(px(3.0))
            .hover(move |it| it.bg(hovered))
            .tooltip(move |_, cx| cx.new(|_| Tooltip(title.into())).into())
            // The button went down on the card too. The click is for one of the two.
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.pressed.take() == Some(card) {
                    this.fold(card, cx);
                }
            }))
            .child(icon(sign, px(11.0), colors.text_muted))
            .child(text)
    }
}

/// The one that started this one, unless the chat did: each is after the one it is under.
fn over(rows: &[(SessionKey, usize)], key: SessionKey) -> Card {
    let at = rows.iter().position(|it| it.0 == key)?;
    let its = rows[..at].iter().rfind(|it| it.1 < rows[at].1);
    its.map(|it| it.0)
}

/// What the chat is called: the agent, which has its name from its plugin or the user.
fn name_of(chat: &Chat) -> Name {
    Name {
        text: chat.name.clone(),
        is_its: false,
        nth: None,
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
        // Where they are is known only when it is laid out.
        let this = cx.entity();
        let measure = canvas(
            move |bounds, _, cx| {
                let id = this.entity_id();
                this.update(cx, |this, cx| {
                    if this.area != bounds {
                        this.area = bounds;
                        this.moved = Some(cx.background_executor().now());
                        // While the window is drawn a notify asks for no other frame.
                        cx.defer(move |cx| cx.notify(id));
                    }
                });
            },
            |_, (), _, _| {},
        );
        let is_known = self.area.size.width > px(0.0);
        if is_known {
            self.follow(cx);
        }
        let root = div()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(12.0));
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
            rows.track_scroll(self.scroll.clone()).size_full()
        });
        let area = div().relative().flex_1().min_h_0();
        let area = area.child(measure.absolute().size_full());
        root.child(Self::render_header(chat, &colors, cx))
            .child(area.children(cards))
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
        let workspace = cx.weak_entity();
        let tab = cx.new(|cx| AgentTree::new(workspace, chat, cx));
        self.agent_tree = Some(tab.downgrade());
        let built = CustomEditorView::new(tab, cx);
        self.open_view_tab("Agent Tree", built, window, cx);
    }
}
