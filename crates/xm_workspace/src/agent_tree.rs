//! The tree of the chats of the window, in a tab: a card for each chat, and under it one for each of
//! its subagents, joined by lines (`agent_tree/place.rs` says where each is).
//!
//! It is the list of the Agents panel as a map: whose each is, how it goes and what it was given to
//! do, and how far its plan is, no more than is known. With one chat that is at the top, over the
//! columns; with several each begins a branch. Without one the tab says so. Nothing of it is kept
//! when the window closes, as the chats are not.
//!
//! It is as wide as the tab and scrolls down, and only the cards in view are made. They are placed
//! again when one comes or goes, not when one goes on otherwise.
//!
//! One card is chosen, with the pointer or the keyboard, and stays so. A click or Enter opens its
//! conversation in the Agents panel, where also what it asks is answered. A card that has just come
//! where it is takes no click: that was for what was there before.
//!
//! What is under a card is folded by the user only: its card says then how many those are and how
//! they go. It is kept until the chat is left or the tab is closed.
//!
//! A count over the tree leaves only the cards of that state, and those over them. One that goes on
//! to another state stays, paler, until the user does something about it: nothing goes away from
//! under the pointer.
//!
//! The cards have some sizes (`agent_tree/size.rs`), which are kept with the tab: the smaller they
//! are, the more columns have room. GPUI tells nothing of a pinch on the trackpad.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, ClickEvent, Context, Div, Entity, EntityId, FocusHandle, Focusable, FontWeight,
    Hsla, KeyDownEvent, LineFragment, MouseButton, Pixels, Point, Render, ScrollDelta,
    ScrollStrategy, ScrollWheelEvent, SharedString, Stateful, Subscription, TouchPhase,
    UniformListScrollHandle, WeakEntity, Window, canvas, div, point, prelude::*, px, uniform_list,
};
use xm_agents::SessionKey;
use xm_editor::EditorOptions;
use xm_icons::{Icon, icon};
use xm_theme::{OneLine, ThemeColors};

use crate::Workspace;
use crate::agent_chat::{AgentChat, Chat, DESCRIPTION_LENGTH, FAILED, NAME_LENGTH, Name, Subagent};
use crate::agent_chats::AgentChats;
use crate::agent_plan::progress_line;
use crate::agents_panel::{
    NEEDS_YOU, State, Whole, asking_and_others, how_they_go, in_states, in_words, name_in_line,
    not_there, plan_beside, state_in_count, state_in_word,
};
use crate::custom_editors::CustomEditorView;
use crate::icon_button::{Tooltip, row_button};

mod place;
mod size;
mod stop_all;

use place::{Cell, Placement, place};
use size::{NORMAL, SIZES, Says, Size};

/// How long a card is where it is before a click is for it.
const NOT_YET: Duration = Duration::from_millis(500);
/// How much of what a subagent was given to do is shown beside the pointer, in letters.
const WHOLE_LENGTH: usize = 1000;

/// A line of what a subagent was given to do, and its letters, in the normal size.
const SAID_LINE: f32 = 18.0;
const SAID_SIZE: f32 = 11.0;
const MARGIN: Pixels = px(14.0);
/// What a card has before and after its texts.
const PADDING: Pixels = px(10.0);
/// How wide a card is at least that has Stop on it, in the normal size: with less its name has no
/// room, and in the end the state has none.
const FOR_STOP: f32 = 190.0;
/// How far the fingers scroll on a trackpad, with Command, for each next size.
const FOR_A_SIZE: Pixels = px(80.0);
/// Once they have left it, it goes on by itself, with less than this between its events.
const GOES_ON: Duration = Duration::from_millis(200);

/// Which chat a card is of: its place in the window, and which it was there.
type ChatId = (EntityId, u64);

/// Two chats can have the same keys. The card of a chat has none: the chat has none until the agent
/// is ready.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Card {
    chat: ChatId,
    pub(crate) key: Option<SessionKey>,
}

/// A chat that is drawn, and how it goes itself.
struct One<'a> {
    id: ChatId,
    chat: &'a Chat,
    state: State,
}

impl One<'_> {
    fn card(&self) -> Card {
        self.of(None)
    }

    fn of(&self, key: Option<SessionKey>) -> Card {
        Card { chat: self.id, key }
    }

    fn cards(&self) -> impl Iterator<Item = (Card, State)> {
        let its = self.chat.subagents().iter();
        let its = its.map(|it| (self.of(Some(it.key)), it.state));
        std::iter::once((self.card(), self.state)).chain(its)
    }
}

impl One<'_> {
    /// Those that can be told to stop.
    fn stops(&self) -> impl Iterator<Item = Card> {
        let own = self.chat.can_stop().then(|| self.card());
        let its = self.chat.subagents().iter();
        let its = its.filter(|it| self.chat.can_stop_subagent(it));
        own.into_iter().chain(its.map(|it| self.of(Some(it.key))))
    }
}

/// The cards that have a place in the columns, each with how many are over it there: with one chat,
/// which is over them, its subagents, and with several each chat with its own.
fn rows(chats: &[One]) -> impl Iterator<Item = (Card, usize)> {
    let several = chats.len() > 1;
    chats.iter().flat_map(move |one| {
        let its = one.chat.subagents().iter();
        let its = its.map(move |it| (one.of(Some(it.key)), it.depth + usize::from(several)));
        let own = several.then(|| (one.card(), 0));
        own.into_iter().chain(its)
    })
}

/// What a card in the columns is of: its chat, the subagent if it is one, and those under it.
fn its<'a, 'b>(
    chats: &'b [One<'a>],
    cell: &Cell<Card>,
) -> Option<(&'b One<'a>, Option<&'a Subagent>, &'a [Subagent])> {
    let several = usize::from(chats.len() > 1);
    let at = chats.iter().position(|it| it.id == cell.key.chat)?;
    let before = chats[..at].iter();
    let before: usize = before.map(|it| it.chat.subagents().len() + several).sum();
    let (one, all) = (&chats[at], chats[at].chat.subagents());
    // Its chat is over them.
    let first = (cell.at + 1).checked_sub(before + several)?;
    let it = match cell.key.key {
        Some(_) => Some(all.get(first.checked_sub(1)?)?),
        None => None,
    };
    Some((one, it, all.get(first..first + cell.under)?))
}

/// Where a card is, its column and row, and since when.
type Spot = ((usize, usize), Instant);

/// That only the cards of one state are drawn, with those over them.
struct Filter {
    state: State,
    /// Those that were of it since it was chosen, and what needed the user and was gone to.
    kept: HashSet<Card>,
    /// How many columns there were before, and where the branches were.
    before: (usize, HashMap<Card, usize>),
}

pub(crate) struct AgentTree {
    workspace: WeakEntity<Workspace>,
    chats: Entity<AgentChats>,
    /// The chat with an agent that was shown last.
    shown_chat: Option<ChatId>,
    /// Those that are drawn and, if it is only one, its card: that has no place in the columns.
    drawn: Vec<ChatId>,
    root: Option<Card>,
    focus_handle: FocusHandle,
    scroll: UniformListScrollHandle,
    /// The cards as they were placed, each with how many are over it.
    rows: Vec<(Card, usize)>,
    placement: Placement<Card>,
    spots: HashMap<Card, Spot>,
    /// When all of them moved last, as in a tab that is wider now.
    moved: Option<Instant>,
    pub(crate) chosen: Option<Card>,
    /// When one was chosen last by something else than the user.
    was_led: Option<Instant>,
    /// Those that can be told to stop, and since when.
    stops: HashMap<Card, Instant>,
    /// Those that say what is under them in place of having it drawn there.
    folded: HashSet<Card>,
    filter: Option<Filter>,
    /// Whether they were folded, unfolded or filtered since the cards were placed.
    is_folded_anew: bool,
    /// Which of the sizes they have.
    pub(crate) size: usize,
    /// Whether all of it was asked for: it is said if it has no room.
    is_all_asked: bool,
    /// How far it was scrolled for the next size, whether the fingers were last there for that, and
    /// when it last went on by itself.
    scrolled: Pixels,
    is_for_size: bool,
    went_on: Option<Instant>,
    /// What stayed where it is when the size changed last: for which place, how far all was
    /// scrolled then, and which part of which card it is.
    stayed: Option<(Point<Pixels>, Pixels, Option<Card>, f32)>,
    /// The one that the button went down on, if the click is for it.
    pressed: Option<Card>,
    pressed_at: Instant,
    /// When the button went down on Stop All, if the click is for it.
    pressed_all: Option<Instant>,
    /// Where the buttons for all are, and since when.
    buttons: Option<(Point<Pixels>, Instant)>,
    /// The rows that are in view.
    shown: Range<usize>,
    /// Where the cards are drawn. Nothing until it is known.
    area: Bounds<Pixels>,
    code_font: SharedString,
    /// How many times the cards were placed, and rows of them were made.
    #[cfg(test)]
    pub(crate) made: [usize; 2],
    _shown: Subscription,
    /// To each chat, in view or not: the tab is drawn only while it is in view itself.
    changed: Vec<Subscription>,
}

impl Focusable for AgentTree {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl AgentTree {
    fn new(
        workspace: WeakEntity<Workspace>,
        chats: Entity<AgentChats>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            workspace,
            shown_chat: None,
            drawn: Vec::new(),
            root: None,
            focus_handle: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            rows: Vec::new(),
            placement: Placement::default(),
            spots: HashMap::new(),
            moved: None,
            chosen: None,
            was_led: None,
            stops: HashMap::new(),
            folded: HashSet::new(),
            filter: None,
            is_folded_anew: false,
            size: NORMAL,
            is_all_asked: false,
            scrolled: px(0.0),
            is_for_size: false,
            went_on: None,
            stayed: None,
            pressed: None,
            pressed_at: cx.background_executor().now(),
            pressed_all: None,
            buttons: None,
            shown: 0..0,
            area: Bounds::default(),
            code_font: SharedString::default(),
            #[cfg(test)]
            made: [0; 2],
            _shown: cx.observe(&chats, |this, _, cx| this.listen(cx)),
            changed: Vec::new(),
            chats,
        };
        this.listen(cx);
        this
    }

    /// There can be other chats now, or another one is shown: that, or its subagent that is read, is
    /// the chosen one then, unless one of its is already.
    fn listen(&mut self, cx: &mut Context<Self>) {
        let chats = self.chats.read(cx);
        let all: Vec<_> = chats.in_order().cloned().collect();
        let listen = |it| cx.observe(it, |_, _, cx| cx.notify());
        self.changed = all.iter().map(listen).collect();
        cx.notify();
        let Some(card) = self.shown_card(cx) else {
            return;
        };
        let is_another = self.shown_chat.replace(card.chat) != Some(card.chat);
        if is_another && self.chosen.is_none_or(|it| it.chat != card.chat) {
            let mut chosen = Some(card);
            if self.area.size.width > px(0.0) {
                self.follow(cx);
                // It can be folded in another, or not be shown by the filter.
                chosen = self.nearest(&self.rows, card).or(self.chosen);
            }
            // The cards can be scrolled by it, under the pointer.
            let now = Some(cx.background_executor().now());
            (self.was_led, self.moved) = (now, now);
            self.choose(chosen, cx);
        }
    }

    /// The card of what is seen in the panel, if that is a chat with an agent.
    fn shown_card(&self, cx: &App) -> Option<Card> {
        let shown = self.chats.read(cx).chat();
        let chat = shown.read(cx).chat()?;
        Some(Card {
            chat: (shown.entity_id(), chat.number),
            key: chat.open_subagent().map(|it| it.key),
        })
    }

    /// The chats that have an agent, in the order of the line over the panel.
    fn chats<'a>(&self, cx: &'a App) -> Vec<One<'a>> {
        let all = self.chats.read(cx).in_order().filter_map(|it| {
            let (id, it) = (it.entity_id(), it.read(cx));
            let chat = it.chat()?;
            Some(One {
                id: (id, chat.number),
                chat,
                // What waits to be sent asks something in the chat too.
                state: match it.is_message_asked {
                    true => (NEEDS_YOU, Icon::TriangleAlert),
                    false => chat.own_state(),
                },
            })
        });
        all.collect()
    }

    /// How many rows are over the columns.
    fn top(&self) -> usize {
        usize::from(self.root.is_some())
    }

    fn row_count(&self) -> usize {
        self.placement.rows() + self.top()
    }

    /// Those that are placed, in view or not.
    #[cfg(test)]
    pub(crate) fn placed(&self) -> std::collections::BTreeSet<SessionKey> {
        let cells = self.placement.columns.iter().flatten();
        cells.filter_map(|it| it.key.key).collect()
    }

    /// The ones of each column, from the top: which chat, by its place, and which session.
    #[cfg(test)]
    pub(crate) fn columns_of(&self, cx: &App) -> Vec<Vec<(usize, Option<SessionKey>)>> {
        let chats = self.chats(cx);
        let place = |it: &Card| chats.iter().position(|one| one.id == it.chat).unwrap();
        let of = |it: &Vec<Cell<Card>>| it.iter().map(|it| (place(&it.key), it.key.key)).collect();
        self.placement.columns.iter().map(of).collect()
    }

    /// The chosen one: which chat, by its place, and the name of the subagent if it is one.
    #[cfg(test)]
    pub(crate) fn chosen_one(&self, cx: &App) -> Option<(usize, SharedString)> {
        let (chats, chosen) = (self.chats(cx), self.chosen?);
        let at = chats.iter().position(|it| it.id == chosen.chat)?;
        let name = chosen.key.map(|it| chats[at].chat.name_of(it).text);
        Some((at, name.unwrap_or_default()))
    }

    /// How many need the user, as it is said over the tree.
    #[cfg(test)]
    pub(crate) fn asking(&self, cx: &App) -> usize {
        let all = self.all_states(None, cx).into_iter();
        all.filter(|it| it.0.0 == NEEDS_YOU).map(|it| it.1).sum()
    }

    #[cfg(test)]
    pub(crate) fn card_at_row(&self, at: usize) -> Card {
        self.rows[at].0
    }

    /// As the key for Stop.
    #[cfg(test)]
    pub(crate) fn press_stop(&mut self, cx: &mut Context<Self>) {
        self.stop_chosen(cx);
    }

    /// What is beside the pointer at this card.
    #[cfg(test)]
    pub(crate) fn whole_of(&self, at: usize, cx: &App) -> Whole {
        self.whole(self.rows[at].0, cx).unwrap()
    }

    /// The card of a session of the chat that is shown.
    #[cfg(test)]
    pub(crate) fn card_of(&self, key: Option<SessionKey>) -> Card {
        let chat = self.shown_chat.unwrap();
        Card { chat, key }
    }

    #[cfg(test)]
    pub(crate) fn scroll_to_start(&self, cx: &mut Context<Self>) {
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    /// The row of the chosen card, and those that are in view.
    #[cfg(test)]
    pub(crate) fn chosen_row(&self) -> (usize, Range<usize>) {
        (self.spots[&self.chosen.unwrap()].0.1, self.shown.clone())
    }

    #[cfg(test)]
    pub(crate) fn left_out(&self) -> Option<usize> {
        self.filter.as_ref().map(|_| self.placement.left_out)
    }

    #[cfg(test)]
    pub(crate) fn is_in_view(&self, card: Card) -> bool {
        self.shown.contains(&self.spots[&card].0.1)
    }

    #[cfg(test)]
    pub(crate) fn is_all_in_view(&self) -> bool {
        self.shown.start == 0 && self.has_room(self.size())
    }

    /// Places the cards again if there are others, or the tab has room for more or fewer columns.
    fn follow(&mut self, cx: &App) {
        let columns = self.columns(self.size());
        let chats = self.chats(cx);
        if chats.is_empty() {
            return;
        }
        let now = cx.background_executor().now();
        let stops = chats.iter().flat_map(One::stops);
        let stops = stops.map(|it| (it, *self.stops.get(&it).unwrap_or(&now)));
        self.stops = stops.collect();
        let ids = chats.iter().map(|it| it.id);
        if !ids.clone().eq(self.drawn.iter().copied()) {
            let before = std::mem::replace(&mut self.drawn, ids.collect());
            let is_there = |it: &Card| self.drawn.contains(&it.chat);
            if !before.iter().any(|it| self.drawn.contains(it)) {
                self.filter = None;
            }
            self.folded.retain(is_there);
            if let Some(filter) = &mut self.filter {
                filter.kept.retain(is_there);
            }
            let root = (chats.len() == 1).then(|| chats[0].card());
            if self.root != root {
                self.root = root;
                // Its place too if there is nothing else, and what begins a branch, are others now.
                self.placement = Placement::default();
                self.moved = Some(now);
            }
        }
        if let Some(Filter { state, kept, .. }) = &mut self.filter {
            let all = chats.iter().flat_map(One::cards);
            // The only chat has its place anyway.
            let all = all.filter(|it| it.1.0 == state.0 && Some(it.0) != self.root);
            for (card, _) in all {
                self.is_folded_anew |= kept.insert(card);
            }
        }
        let rows = rows(&chats);
        let is_same = self.placement.columns.len() == columns;
        let is_folded_anew = std::mem::take(&mut self.is_folded_anew);
        let rows: Vec<_> = rows.collect();
        if is_same && !is_folded_anew && rows == self.rows {
            return;
        }
        let old = std::mem::replace(&mut self.rows, rows);
        let branches = match is_same {
            true => std::mem::take(&mut self.placement.branches),
            false => HashMap::new(),
        };
        self.placement = self.place(columns, &branches);
        #[cfg(test)]
        {
            self.made[0] += 1;
        }
        // The chat is over the middle of the columns that have something.
        let used = self.placement.used();
        let root = self.root.map(|it| (it, (used.start + used.end, 0)));
        let (mut spots, top) = (Vec::from_iter(root), self.top());
        for (column, cells) in self.placement.columns.iter().enumerate() {
            let its = cells.iter().enumerate();
            spots.extend(its.map(|(row, it)| (it.key, (column, row + top))));
        }
        let before = std::mem::take(&mut self.spots);
        let spots = spots.into_iter().map(|(card, place)| {
            let since = before.get(&card).filter(|it| it.0 == place);
            (card, (place, since.map_or(now, |it| it.1)))
        });
        self.spots = spots.collect();
        let is_scrolled = self.scroll.0.borrow().base_handle.offset().y < px(0.0);
        if is_scrolled && self.shown.end > self.row_count() {
            // It is shorter than what was in view: it is scrolled.
            self.moved = Some(now);
        }
        let place = |card: Option<Card>, spots: &HashMap<Card, Spot>| Some(spots.get(&card?)?.0);
        let was_at = place(self.chosen, &before);
        // In the place of one that is gone or folded, the one that had started it. Of a chat that is
        // gone or not shown by the filter, the one that is seen in the panel, or the first.
        let first = || self.rows.iter().map(|it| it.0).find(|it| self.is_drawn(it));
        let seen = || self.shown_card(cx).filter(|it| self.is_drawn(it));
        let chosen = self.chosen.and_then(|it| self.nearest(&old, it));
        let chosen = chosen.or(self.root).or_else(seen).or_else(first);
        if std::mem::replace(&mut self.chosen, chosen) != chosen {
            self.was_led = Some(now);
        }
        let is_at = place(self.chosen, &self.spots);
        if before.is_empty() {
            // The tab was opened: the chat that is shown can be far down.
            self.bring_in_view();
        }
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

    fn place(&self, columns: usize, before: &HashMap<Card, usize>) -> Placement<Card> {
        let kept = self.filter.as_ref().map(|it| &it.kept);
        place(&self.rows, &self.folded, kept, columns, before)
    }

    /// Leaves only the cards of a state, with those over them, or draws all again. With other cards
    /// all have other places, and then those that they had.
    fn filter(&mut self, state: Option<State>, cx: &mut Context<Self>) {
        self.follow(cx);
        let columns = self.placement.columns.len();
        let its = std::mem::take(&mut self.placement.branches);
        let before = self.filter.take().map_or((columns, its), |it| it.before);
        match state {
            None if before.0 == columns => self.placement.branches = before.1,
            None => {}
            Some(state) => {
                self.filter = Some(Filter {
                    state,
                    kept: HashSet::new(),
                    before,
                });
            }
        }
        self.is_folded_anew = true;
        self.follow(cx);
        self.moved = Some(cx.background_executor().now());
        self.choose(self.chosen, cx);
    }

    /// The states to filter by. Those that need the user are gone to, one after the other.
    fn states(&self, cx: &App) -> Vec<(State, usize)> {
        // It can be taken away also when there is none any more.
        let its = self.filter.as_ref().map(|it| it.state);
        let mut states = self.all_states(its, cx);
        states.retain(|it| it.0.0 != NEEDS_YOU);
        states
    }

    /// How many cards there are of each state. One chat alone is always there, and counts only if
    /// the user has something to do about it.
    fn all_states(&self, also: Option<State>, cx: &App) -> Vec<(State, usize)> {
        let chats = self.chats(cx);
        let is_counted = |(card, state): &(Card, State)| {
            chats.len() > 1 || card.key.is_some() || [NEEDS_YOU, FAILED].contains(&state.0)
        };
        let all = chats.iter().flat_map(One::cards).filter(is_counted);
        in_states(all.map(|it| it.1), also)
    }

    /// To the next state, and after the last to all.
    fn next_state(&mut self, cx: &mut Context<Self>) {
        let states = self.states(cx);
        let its = self.filter.as_ref().map(|it| it.state.0);
        let at = states.iter().position(|it| Some(it.0.0) == its);
        let next = states.get(at.map_or(0, |it| it + 1));
        self.filter(next.map(|it| it.0), cx);
    }

    /// Why a card is drawn that is not of the state that is filtered by. One that needs the user is
    /// as always, and so is one that such are folded in.
    fn why_there(&self, chats: &[One], cell: &Cell<Card>) -> Option<String> {
        let filter = self.filter.as_ref()?;
        let (one, it, under) = its(chats, cell)?;
        let state = it.map_or(one.state, |it| it.state).0;
        let is_over = under.iter().any(|it| it.state.0 == filter.state.0);
        let is_folded = self.folded.contains(&cell.key);
        if state == NEEDS_YOU || state == filter.state.0 || is_folded && is_over {
            return None;
        }
        // Of one that is there for itself what is under it can be the reason too.
        Some(match filter.kept.contains(&cell.key) && !is_over {
            true => format!(
                "It is not \u{201c}{}\u{201d}, and is there until all are placed anew (F).",
                filter.state.0
            ),
            false => "It is there for what is under it.".into(),
        })
    }

    fn is_drawn(&self, card: &Card) -> bool {
        self.spots.contains_key(card)
    }

    /// This card or, if it is not drawn, the nearest over it that is.
    fn nearest(&self, rows: &[(Card, usize)], mut card: Card) -> Option<Card> {
        while !self.is_drawn(&card) {
            card = over(rows, card)?;
        }
        Some(card)
    }

    fn cell(&self, card: Card) -> Option<&Cell<Card>> {
        let mut cells = self.placement.columns.iter().flatten();
        cells.find(|it| it.key == card)
    }

    fn size(&self) -> &'static Size {
        &SIZES[self.size]
    }

    /// How many columns there is room for.
    fn columns(&self, size: &Size) -> usize {
        ((self.area.size.width - MARGIN * 2.0) / px(size.width[0])).max(1.0) as usize
    }

    /// How wide each is.
    fn width(&self) -> Pixels {
        let room = self.area.size.width - MARGIN * 2.0;
        let width = room / self.placement.columns.len().max(1) as f32;
        width.min(px(self.size().width[1]))
    }

    /// Whether there is room for Stop on a card that is so wide.
    fn has_button(&self, width: Pixels) -> bool {
        let size = self.size();
        size.says == Says::Given && width >= px(FOR_STOP * size.by)
    }

    /// Whether all of it is in view in a size, without scrolling.
    fn has_room(&self, size: &Size) -> bool {
        let columns = self.columns(size);
        // The branches stay where they are if there are as many.
        let rows = match columns == self.placement.columns.len() {
            true => self.placement.rows(),
            false => self.place(columns, &HashMap::new()).rows(),
        };
        px(size.row() * (rows + self.top()) as f32) <= self.area.size.height
    }

    /// Draws all in another size. The card at `place` stays there or, without one, the chosen card
    /// or, if that is not in view, what is in the middle.
    fn resize(&mut self, size: usize, place: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        self.follow(cx);
        cx.notify();
        if size == self.size || self.placement.columns.is_empty() {
            return;
        }
        let (from, height) = (
            self.scroll.0.borrow().base_handle.offset().y,
            self.area.size.height,
        );
        let row_of = |this: &Self, card: Option<Card>| {
            let spot = card.and_then(|it| this.spots.get(&it));
            spot.map_or(0, |it| it.0.1) as f32
        };
        let old = px(self.size().row());
        let new = px(SIZES[size].row());
        // From the top of what is in view, as all that follows.
        let its = old * (row_of(self, self.chosen) + 0.5) + from;
        let is_chosen = place.is_none() && its >= px(0.0) && its <= height;
        let place = place.unwrap_or_else(|| self.area.center());
        let (card, part, at) = match is_chosen {
            true => (self.chosen, 0.5, its),
            false => {
                let at = place.y - self.area.top();
                // With other columns there is another card at the place. If nothing moved since, it
                // is still the one of the step before: else the tree goes away, step by step.
                let same = self.stayed.filter(|it| (it.0, it.1) == (place, from));
                let same = same.filter(|it| it.2.is_some_and(|it| self.is_drawn(&it)));
                let (card, part) = same.map(|it| (it.2, it.3)).unwrap_or_else(|| {
                    let row = (at - from) / old;
                    let card = self.card_at(place.x, row as usize);
                    (card, row - row_of(self, card))
                });
                (card, part, at)
            }
        };
        self.size = size;
        self.moved = Some(cx.background_executor().now());
        self.follow(cx);
        // The chosen one was in view in part, maybe.
        let at = match is_chosen {
            true => at.min(height - new / 2.0).max(new / 2.0),
            false => at,
        };
        let least = height - new * self.row_count() as f32;
        let to = at - new * (row_of(self, card) + part);
        let mut scroll = self.scroll.0.borrow_mut();
        // That one was to be brought in view, wherever.
        scroll.deferred_scroll_to_item = None;
        let to = to.max(least).min(px(0.0));
        scroll.base_handle.set_offset(point(px(0.0), to));
        self.stayed = (!is_chosen).then_some((place, to, card, part));
    }

    /// The card in this row of the column at `x`, or the nearest over it.
    fn card_at(&self, x: Pixels, row: usize) -> Option<Card> {
        let used = self.placement.used();
        let column = ((x - self.area.left() - MARGIN) / self.width()).max(0.0) as usize;
        let cells = &self.placement.columns[column.clamp(used.start, used.end - 1)];
        let row = row.min((cells.len() + self.top()).saturating_sub(1));
        match row.checked_sub(self.top()) {
            Some(row) => cells.get(row).map(|it| it.key),
            None => self.root,
        }
    }

    /// To the next size, if there is one.
    fn step(&mut self, is_larger: bool, place: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        self.is_all_asked = false;
        let size = match is_larger {
            true => (self.size + 1).min(SIZES.len() - 1),
            false => self.size.saturating_sub(1),
        };
        self.resize(size, place, cx);
    }

    /// The largest size up to the normal one in which all of it is in view, or else the smallest.
    /// All are placed anew: where the branches are since long can need more room.
    fn show_all(&mut self, cx: &mut Context<Self>) {
        self.placement.branches.clear();
        if let Some(filter) = &mut self.filter {
            filter.kept.clear();
        }
        self.is_folded_anew = true;
        self.follow(cx);
        self.is_all_asked = true;
        let mut sizes = (0..=NORMAL).rev();
        let size = sizes.find(|it| self.has_room(&SIZES[*it]));
        self.resize(size.unwrap_or(0), None, cx);
    }

    /// With Command it is for another size: of a wheel each notch, of a trackpad each part of the
    /// way of the fingers, and not what goes on without them.
    fn scroll_wheel(&mut self, event: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let went_on = self.went_on.take();
        let went_on = went_on.is_some_and(|it| now.duration_since(it) < GOES_ON);
        let goes_on = match event.touch_phase {
            TouchPhase::Started => {
                self.scrolled = px(0.0);
                false
            }
            TouchPhase::Moved => went_on,
            TouchPhase::Ended => true,
        };
        self.went_on = goes_on.then_some(now);
        let is_for_size = event.modifiers.secondary();
        if !goes_on {
            self.is_for_size = is_for_size;
        }
        if !is_for_size {
            // What goes on of a way for a size does not scroll when Command is let go.
            if goes_on && self.is_for_size && matches!(event.delta, ScrollDelta::Pixels(_)) {
                cx.stop_propagation();
            }
            return;
        }
        cx.stop_propagation();
        let by = match event.delta {
            ScrollDelta::Lines(by) => px(by.y),
            ScrollDelta::Pixels(_) if goes_on => return,
            ScrollDelta::Pixels(by) => {
                self.scrolled += by.y;
                if self.scrolled.abs() < FOR_A_SIZE {
                    return;
                }
                std::mem::take(&mut self.scrolled)
            }
        };
        if by != px(0.0) {
            self.step(by > px(0.0), Some(event.position), cx);
        }
    }

    /// The branches that have something under them.
    fn branches(&self) -> impl Iterator<Item = Card> {
        let pairs = self.rows.windows(2);
        pairs.filter_map(|it| (it[0].1 == 0 && it[1].1 > 0).then_some(it[0].0))
    }

    /// Whether what is under a card is folded. Without one, and of the only chat, whether all
    /// branches are.
    fn is_folded(&self, card: Option<Card>) -> bool {
        match card.filter(|_| card != self.root) {
            Some(card) => self.folded.contains(&card),
            None => self.branches().all(|it| self.folded.contains(&it)),
        }
    }

    /// Folds what is under a card, or unfolds it. Without one, and of the only chat, all branches:
    /// they are placed anew.
    fn fold(&mut self, card: Option<Card>, cx: &mut Context<Self>) {
        match (card.filter(|_| card != self.root), self.is_folded(card)) {
            (Some(card), true) => {
                self.folded.remove(&card);
            }
            (Some(card), false) if self.cell(card).is_some_and(|it| it.under > 0) => {
                self.folded.insert(card);
            }
            (Some(_), false) => return,
            (None, is_folded) => {
                match is_folded {
                    true => self.folded.clear(),
                    false => {
                        let all: Vec<_> = self.branches().collect();
                        self.folded.extend(all);
                    }
                }
                self.placement.branches.clear();
            }
        }
        // This card stays where it is. What was chosen can be in it now, or go out of view.
        self.chosen = card.or(self.chosen);
        self.is_folded_anew = true;
        self.follow(cx);
        cx.notify();
    }

    fn bring_in_view(&self) {
        if let Some(((_, row), _)) = self.chosen.and_then(|it| self.spots.get(&it)) {
            self.scroll.scroll_to_item(*row, ScrollStrategy::Center);
        }
    }

    fn choose(&mut self, card: Option<Card>, cx: &mut Context<Self>) {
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
        let chats = self.chats(cx);
        let its = chats.iter().find(|it| it.id == card.chat);
        if its.is_some_and(|it| it.cards().any(|it| it.0 == card)) {
            self.chosen = Some(card);
            cx.notify();
            let _ = self.workspace.update(cx, |it, cx| {
                it.show_session(card.chat.0, card.key, by_enter, window, cx);
            });
        }
    }

    /// Whether a click is for this card: it did not just come where it is.
    fn is_settled(&self, card: Card, cx: &App) -> bool {
        let now = cx.background_executor().now();
        let is_old = |since: Instant| now.duration_since(since) >= NOT_YET;
        self.spots.get(&card).is_some_and(|it| is_old(it.1)) && self.moved.is_none_or(is_old)
    }

    /// Tells the agent of this card to stop it, with what is under it. Not if that could not be
    /// seen yet when the key or the button went down.
    fn stop(&mut self, card: Card, pressed: Instant, cx: &mut Context<Self>) {
        self.chosen = Some(card);
        self.tell_to_stop(card, pressed, cx);
        cx.notify();
    }

    fn tell_to_stop(&self, card: Card, pressed: Instant, cx: &mut Context<Self>) {
        let since = self.stops.get(&card);
        if since.is_some_and(|it| pressed.duration_since(*it) >= NOT_YET) {
            let its = |it: &&Entity<AgentChat>| it.entity_id() == card.chat.0;
            let chat = self.chats.read(cx).in_order().find(its).cloned();
            if let Some(chat) = chat {
                chat.update(cx, |it, cx| it.stop_of(card.chat.1, card.key, cx));
            }
        }
    }

    /// Stops the chosen one if it is in view, or else brings it there. Not one that was just chosen
    /// by something else than the user.
    fn stop_chosen(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let is_led = |it: Instant| now.duration_since(it) < NOT_YET;
        let Some(card) = self.chosen.filter(|_| !self.was_led.is_some_and(is_led)) else {
            return;
        };
        let row = self.spots.get(&card).map(|it| it.0.1);
        match row.is_some_and(|it| self.shown.contains(&it)) {
            true => self.stop(card, now, cx),
            false => self.choose(Some(card), cx),
        }
    }

    /// The card that a key leads to: up and down in the column, where the first that one started is
    /// right under it, or as many as are in view; to the left the one that started it, and from one
    /// that the chat did, and to the right, the column beside.
    fn next(&self, key: &str) -> Option<Card> {
        let chosen = self.chosen?;
        let ((column, row), _) = *self.spots.get(&chosen)?;
        let card = |column: usize, row: usize| {
            let cells = self.placement.columns.get(column)?;
            let cell = cells.get(row.min(cells.len().checked_sub(1)?))?;
            Some(cell.key)
        };
        let drawn = self.rows.iter().map(|it| it.0);
        let mut drawn = drawn.filter(|it| self.is_drawn(it));
        // As many as have room, less one that stays in view.
        let page = (self.area.size.height / px(self.size().row())) as usize;
        let page = page.saturating_sub(1).max(1);
        let row = match (key, row.checked_sub(self.top())) {
            ("home", _) => return self.root.or_else(|| drawn.next()),
            ("end", _) => return drawn.next_back(),
            // It is over them.
            ("pagedown", None) => return card(self.placement.used().start, page - 1),
            ("down", None) => return drawn.next(),
            (_, row) => row?,
        };
        match key {
            "up" => match row.checked_sub(1) {
                Some(row) => card(column, row),
                None => self.root,
            },
            "down" => card(column, row + 1),
            "pageup" => match row.checked_sub(page) {
                Some(row) => card(column, row),
                None => self.root.or_else(|| card(column, 0)),
            },
            "pagedown" => card(column, row + page),
            "right" => (column + 1..self.placement.columns.len()).find_map(|it| card(it, row)),
            "left" => {
                over(&self.rows, chosen).or_else(|| (0..column).rev().find_map(|it| card(it, row)))
            }
            _ => None,
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (held, key) = (event.keystroke.modifiers, event.keystroke.key.as_str());
        match key {
            // On some keyboards one of these is with Shift, or the other.
            "+" | "=" if held.secondary() => self.step(true, None, cx),
            "-" if held.secondary() => self.step(false, None, cx),
            "0" if held.secondary() => {
                self.is_all_asked = false;
                self.resize(NORMAL, None, cx);
            }
            // As macOS has it for what is to stop. One that is held stops one.
            "." if held.secondary() && !event.is_held => self.stop_chosen(cx),
            "." if held.secondary() => {}
            _ if held.modified() => return,
            "f" => self.show_all(cx),
            "s" => self.next_state(cx),
            "escape" if self.filter.is_some() => self.filter(None, cx),
            // Not the one that is held since it opened the tab.
            "enter" => {
                if let Some(card) = self.chosen.filter(|_| !event.is_held) {
                    self.open(card, true, window, cx);
                }
            }
            "a" if !event.is_held => self.fold(None, cx),
            "a" => {}
            "n" => self.go_to_asking(cx),
            "space" if !event.is_held && self.chosen.is_some() => {
                self.fold(self.chosen, cx);
                // Also with nothing to fold: it is drawn now, not when something else changes.
                self.choose(self.chosen, cx);
            }
            "space" => {}
            "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown" => {
                if let Some(card) = self.next(key) {
                    self.choose(Some(card), cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Chooses the next one that needs the user, and brings it in view: what it is in is unfolded, and
    /// it is drawn though it is not of the state that is filtered by.
    fn go_to_asking(&mut self, cx: &mut Context<Self>) {
        self.follow(cx);
        let chats = self.chats(cx);
        let all: Vec<_> = chats.iter().flat_map(One::cards).collect();
        let at = all.iter().position(|it| Some(it.0) == self.chosen);
        let (before, after) = all.split_at(at.map_or(0, |it| it + 1));
        let mut all = after.iter().chain(before);
        if let Some(&(card, _)) = all.find(|it| it.1.0 == NEEDS_YOU) {
            if let Some(filter) = &mut self.filter {
                self.is_folded_anew = filter.kept.insert(card);
                self.follow(cx);
            }
            while let Some(over) = self.nearest(&self.rows, card)
                && over != card
            {
                self.folded.remove(&over);
                self.is_folded_anew = true;
                self.follow(cx);
            }
            self.choose(Some(card), cx);
        }
    }

    /// All of what a card says, beside the pointer.
    pub(crate) fn whole(&self, card: Card, cx: &App) -> Option<Whole> {
        let chats = self.chats(cx);
        let one = chats.iter().find(|it| it.id == card.chat)?;
        let chat = one.chat;
        let it = |key| chat.subagents().iter().find(|it| it.key == key);
        let it = match card.key {
            Some(key) => Some(it(key)?),
            None => None,
        };
        let (name, said, mut state) = match it {
            Some(it) => {
                let mut state = format!("{}. {}", it.state.0, it.why);
                if chat.is_never_stopped_alone(it) {
                    state += " Its agent does not let it be stopped alone.";
                }
                (chat.longer_name(it), chat.given(it, WHOLE_LENGTH), state)
            }
            None if self.root.is_some() => {
                (Name::ours(&chat.name), [None, None], one.state.0.into())
            }
            None => {
                let state = format!("{}. Chat with {}.", one.state.0, chat.name);
                (chat.own_name(WHOLE_LENGTH), [None, None], state)
            }
        };
        let plan = chat.plan_of(it);
        state += &plan_beside(plan.as_ref());
        if let Some(cell) = self.cell(card) {
            let folded = self.folded_in(&chats, cell).into_iter().flatten();
            let folded: Vec<_> = folded.collect();
            if !folded.is_empty() {
                state += &format!(" Folded under it: {}.", folded.join(", "));
            }
            if let Some(why) = self.why_there(&chats, cell) {
                state += &format!(" {why}");
            }
        }
        // Where there is no button on it.
        let level = self.cell(card).map_or(0, |it| it.level);
        let width = self.width() - px(self.size().step) * (level + 1) as f32;
        if !self.has_button(width)
            && let Some(stop) = self.how_to_stop(card, cx)
        {
            state += &format!(" {stop}");
        }
        // How far its plan is, is in the place of whose it is.
        let is_whose_seen = self.size().says == Says::Given && plan.is_none();
        let over = it.filter(|_| !is_whose_seen);
        Some(Whole {
            name,
            over: over.map(|it| chat.name_of(it.parent)),
            said,
            state,
            code_font: self.code_font.clone(),
        })
    }

    /// What Stop does with this card and what is under it, if it is there.
    pub(crate) fn how_to_stop(&self, card: Card, cx: &App) -> Option<String> {
        self.stops.get(&card)?;
        let chats = self.chats(cx);
        let one = chats.iter().find(|it| it.id == card.chat)?;
        let words = one.chat.stop_in_words(card.key)?;
        Some(format!("{words} (Command .)"))
    }

    /// How many chats there are, from two on, and how many subagents.
    pub(crate) fn how_many(&self, cx: &App) -> String {
        let chats = self.chats(cx);
        let its: Vec<_> = chats.iter().map(|it| it.chat).collect();
        let [all, ..] = in_words(&its);
        match (chats.len(), all) {
            (1, all) => all.unwrap_or_else(|| "The chat has no subagents".into()),
            (count, Some(all)) => format!("{count} chats, {all}"),
            (count, None) => format!("{count} chats"),
        }
    }

    /// How many there are and how they go, always in view.
    fn render_header(&self, chats: &[One], colors: &ThemeColors, cx: &Context<Self>) -> Div {
        let its: Vec<_> = chats.iter().map(|it| it.chat).collect();
        let [asking, _] = asking_and_others(self.all_states(None, cx));
        let not_there = not_there(&its);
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
        let its = self.filter.as_ref().map(|it| it.state.0);
        let states = self.states(cx).into_iter().map(|(state, count)| {
            let is_its = its == Some(state.0);
            let (title, to) = match is_its {
                true => ("Show all again (Escape)", None),
                false => ("Show only these, and what they are under (S)", Some(state)),
            };
            let hovered = colors.list_selection_background;
            state_in_count(state, count, colors)
                .id(state.0)
                .debug_selector(|| format!("agent-tree-state-{}", state.0))
                .px_1()
                .rounded(px(3.0))
                .cursor_pointer()
                .when(is_its, |it| {
                    it.bg(hovered).child(icon(Icon::X, px(11.0), colors.text))
                })
                .hover(move |it| it.bg(hovered))
                .tooltip(move |_, cx| cx.new(|_| Tooltip(title.into())).into())
                .on_click(cx.listener(move |this, _, _, cx| this.filter(to, cx)))
        });
        let left_out = its.map(|_| {
            let note = div().debug_selector(|| "agent-tree-left-out".into());
            note.text_color(colors.text)
                .child(format!("{} not shown", self.placement.left_out))
        });
        let button = |id: &str, title: &str, drawing, is_larger: bool, last: usize| {
            row_button(id.into(), title.into(), drawing, cx)
                .when(self.size == last, |it| it.opacity(0.4))
                .on_click(cx.listener(move |this, _, _, cx| this.step(is_larger, None, cx)))
        };
        let smaller = "Smaller (Command -), all in view (F)";
        let smaller = button("agent-tree-smaller", smaller, Icon::Minus, false, 0);
        let larger = "Larger (Command +), normal (Command 0)";
        let last = SIZES.len() - 1;
        let larger = button("agent-tree-larger", larger, Icon::Plus, true, last);
        let fold = self.branches().next().map(|_| {
            let title = match self.is_folded(None) {
                true => "Unfold all (A)",
                false => "Fold all (A)",
            };
            let id = "agent-tree-fold-all";
            row_button(id.into(), title.into(), Icon::ChevronsDownUp, cx)
                .when(self.is_folded(None), |it| {
                    it.bg(colors.list_selection_background)
                })
                .on_click(cx.listener(|this, _, _, cx| this.fold(None, cx)))
        });
        let is_too_long = self.is_all_asked && self.size == 0 && !self.has_room(self.size());
        let line = div().flex().flex_wrap().gap_x_3();
        let line = line
            .child(self.how_many(cx))
            .children(asking)
            .children(states)
            .children(left_out)
            .children(not_there.into_iter().flatten().map(|it| {
                let note = div().debug_selector(|| "agent-tree-not-there".into());
                note.child(it)
            }))
            .children(is_too_long.then(|| {
                let note = div().debug_selector(|| "agent-tree-too-long".into());
                note.child("Not all of it has room, however small. Folded it needs less (A)")
            }));
        // Over the counts, which have more lines or fewer. What comes and goes moves no other.
        let buttons = div()
            .flex()
            .items_center()
            .relative()
            .child(Self::look_where_buttons_are(cx))
            .child(self.render_new_chat(colors, cx))
            .children(self.render_stop_all(colors, cx).map(|it| it.ml_2()))
            .child(div().flex_1())
            .children(fold)
            .child(smaller)
            .child(larger);
        div()
            .flex_none()
            .px(MARGIN)
            .py_1()
            .border_b_1()
            .border_color(colors.border)
            .text_color(colors.text_muted)
            .child(buttons)
            .child(line)
    }

    /// The cards of these rows, and the lines that come to them or go past.
    fn render_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<Div> {
        let app: &App = cx;
        let chats = self.chats(app);
        // It asks for the first one alone too, before those in view.
        self.shown = range.clone();
        let colors = xm_theme::colors(cx);
        let color = colors.text_muted.opacity(0.5);
        let (size, width) = (self.size(), self.width());
        let (step, gap) = (px(size.step), px(size.gap));
        let used = self.placement.used();
        // Over the middle of the cards that are there.
        let middle = MARGIN + (width * (used.start + used.end) as f32 + step) / 2.0;
        let rows: Vec<_> = range
            .map(|row| {
                let root = div().relative().w_full().h(px(size.row()));
                let Some(row) = row.checked_sub(self.top()) else {
                    let width = width - step;
                    let card = self.render_card(&chats, None, width, &colors, cx);
                    return root.children(card.map(|it| it.left(middle - width / 2.0)));
                };
                let cells = self.placement.columns.iter().enumerate();
                let cells = cells.filter_map(|(column, cells)| {
                    let left = MARGIN + width * column as f32;
                    Some((left, cells.get(row)?))
                });
                // From the chat to the columns.
                let over = (row == 0 && self.root.is_some()).then(|| {
                    let at = |column: usize| MARGIN + step / 2.0 + width * column as f32;
                    let (first, last) = (at(used.start), at(used.end - 1));
                    let end = last.max(middle);
                    [
                        line(color, (middle, px(0.0)), (px(1.0), gap / 2.0)),
                        line(color, (first, gap / 2.0), (end - first, px(1.0))),
                    ]
                });
                root.children(over.into_iter().flatten())
                    .children(cells.flat_map(|(left, cell)| {
                        let in_by = step * (cell.level + 1) as f32;
                        let card = self.render_card(&chats, Some(cell), width - in_by, &colors, cx);
                        let card = card.map(|it| div().child(it.left(left + in_by)));
                        // None come to a chat, nor go from one to the next.
                        let first = usize::from(self.root.is_none());
                        let mut all = lines(cell, size, left, (first, row == 0), color);
                        all.extend(card);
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

    /// The card of a subagent or a chat. Without a cell it is that of the only chat.
    fn render_card(
        &self,
        chats: &[One],
        cell: Option<&Cell<Card>>,
        width: Pixels,
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let (one, it, under) = match cell {
            Some(cell) => its(chats, cell)?,
            None => (chats.first()?, None, &[][..]),
        };
        let chat = one.chat;
        let card = one.of(it.map(|it| it.key));
        let (font, size) = (&self.code_font, self.size());
        let id = cell.map_or("chat".into(), |it| it.at.to_string());
        let (name, state, said) = match it {
            Some(it) => (
                it.name(),
                it.state,
                match size.says {
                    Says::Given => chat.given(it, DESCRIPTION_LENGTH),
                    _ => [None, None],
                },
            ),
            None if cell.is_none() => (Name::ours(&chat.name), one.state, [None, None]),
            None => (chat.own_name(NAME_LENGTH), one.state, [None, None]),
        };
        let whose = match it {
            Some(it) => div()
                .debug_selector(|| format!("agent-card-whose-{id}"))
                .flex()
                .gap_1()
                .child(div().flex_none().child("Subagent of"))
                .child(name_in_line(chat.name_of(it.parent), font, colors)),
            None if cell.is_none() => div().child("The chat"),
            None => div().one_line(format!("Chat with {}", chat.name)),
        };
        let plan = chat.plan_of(it).map(|it| {
            let plan = div().debug_selector(|| format!("agent-card-plan-{id}"));
            plan.text_color(colors.text_muted).child(progress_line(&it))
        });
        // In the place of whose subagent it is, which the lines of the tree say too. Nothing else
        // says with which agent a chat is, but a line is free where nothing was given to do.
        let (whose, plan) = match plan {
            Some(plan) if it.is_some() || size.says != Says::Given => (plan, None),
            plan => (whose, plan),
        };
        let folded = cell.map(|it| self.folded_in(chats, it));
        let [asking, others] = folded.unwrap_or_default();
        let under = match cell {
            Some(_) => under.len(),
            None => self.rows.len(),
        };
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
        let word = state.0;
        let state = state_in_word(format!("agent-card-state-{id}"), state, colors);
        let first = div().flex().items_center().gap_2();
        let name = name_in_line(name, font, colors).flex_1();
        // Under each other in a column, chats are told from subagents.
        let is_chat = it.is_none() && cell.is_some();
        let first = first.child(name.when(is_chat, |it| it.font_weight(FontWeight::SEMIBOLD)));
        // Before the state, which so stays where it is. A smaller card has no room for it.
        let has_stop = self.has_button(width) && self.stops.contains_key(&card);
        let stop = has_stop.then(|| self.render_stop(card, &id, colors, cx));
        // The smaller it is, the more is in the place of what is less.
        let (first, second, folded) = match (size.says, folded) {
            (Says::Nothing, _) => (first, state, None),
            (Says::Whose, Some(it)) => (first.child(state), it, None),
            (_, it) => (first.children(stop).child(state), whose, it),
        };
        let toggle =
            (under > 0).then(|| self.render_toggle(card, under, &id, is_asked, colors, cx));
        let second = div()
            .flex()
            .gap_2()
            .text_size(px(11.0 * size.by))
            .text_color(colors.text_muted)
            .child(second.flex_1().min_w_0())
            .children(toggle);
        let [said, last] = said;
        let said_size = px(SAID_SIZE * size.by);
        let said = said.map(|it| {
            let said = div().debug_selector(|| format!("agent-card-said-{id}"));
            // Within the border of the card too.
            let room = width - PADDING * 2.0 - px(2.0);
            let its = |it: String| div().min_w_0().font_family(font.clone()).one_line(it);
            let lines = match last {
                // One of the two lines is for those that are folded.
                _ if folded.is_some() => [its(it.into()), div()],
                None => in_two_lines(&it, room, said_size, font, cx).map(its),
                Some(last) => {
                    let line = div().flex().gap_1().text_color(colors.text_muted);
                    [its(it.into()), line.child("Last:").child(its(last.into()))]
                }
            };
            said.children(lines)
        });
        let third = div()
            .mt_1()
            .line_height(px(SAID_LINE * size.by))
            .text_size(said_size)
            .children(said)
            .children(plan)
            .children(folded);
        let is_chosen = self.chosen == Some(card);
        let is_pale = cell.is_some_and(|it| self.why_there(chats, it).is_some());
        let hovered = colors.list_selection_background;
        let this = cx.weak_entity();
        let root = div()
            .id(SharedString::from(format!("{card:?}")))
            .debug_selector(|| format!("agent-card-{id}"))
            .absolute()
            .top(px(size.gap))
            .w(width)
            .h(px(size.height))
            .px(PADDING)
            .py(px(size.padding))
            .text_size(px(12.0 * size.by))
            .overflow_hidden()
            .rounded(xm_theme::CONTROL_RADIUS)
            .border_1()
            .border_color(match word {
                _ if is_chosen => colors.accent,
                word if is_asked || word == "Needs you" => colors.notification_warning,
                _ => colors.surface_border,
            })
            .when(is_chosen, |it| it.bg(hovered))
            .when(is_pale, |it| it.opacity(0.6))
            .cursor_pointer()
            .hover(move |it| it.bg(hovered))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.pressed = this.is_settled(card, cx).then_some(card);
                    this.pressed_at = cx.background_executor().now();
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
            .child(third);
        Some(root)
    }

    /// How those go that are folded under a card, if they are.
    fn folded_in(&self, chats: &[One], cell: &Cell<Card>) -> [Option<String>; 2] {
        let under = its(chats, cell).filter(|_| self.folded.contains(&cell.key));
        under.map_or([None, None], |it| how_they_go(it.2))
    }

    fn render_stop(
        &self,
        card: Card,
        id: &str,
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let id = format!("agent-card-stop-{id}");
        let this = cx.weak_entity();
        word_button(id, "Stop", self.size().by, colors)
            .tooltip(move |_, cx| {
                let how = this.upgrade();
                let how = how.and_then(|it| it.read(cx).how_to_stop(card, cx));
                cx.new(|_| Tooltip(how.unwrap_or_default().into())).into()
            })
            // As with what folds: the click is for one of the two.
            .on_click(cx.listener(move |this, click: &ClickEvent, _, cx| {
                if this.pressed.take() == Some(card) && click.click_count() == 1 {
                    this.stop(card, this.pressed_at, cx);
                }
            }))
    }

    /// How many are under a card, which folds and unfolds them: of the chat, all branches.
    fn render_toggle(
        &self,
        card: Card,
        under: usize,
        id: &str,
        is_asked: bool,
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        // How they go is only beside the pointer then, but for this.
        let is_small = self.size().says == Says::Nothing;
        let asked = (is_small && is_asked).then(|| {
            let sign = div().debug_selector(|| format!("agent-card-asked-{id}"));
            sign.child(icon(
                Icon::TriangleAlert,
                px(11.0),
                colors.notification_warning,
            ))
        });
        let id = format!("agent-card-fold-{id}");
        let count = div().flex_none().id(SharedString::from(id.clone()));
        let text = match is_small {
            true => under.to_string(),
            false => format!("{under} under it"),
        };
        let is_root = Some(card) == self.root;
        if is_root && self.branches().next().is_none() {
            return count.child(text);
        }
        let (sign, title) = match (self.is_folded(Some(card)), is_root) {
            (true, true) => (Icon::ChevronRight, "Unfold all (Space)"),
            (true, _) => (Icon::ChevronRight, "Unfold what is under it (Space)"),
            (false, true) => (Icon::ChevronDown, "Fold all branches (Space)"),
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
                    this.fold(Some(card), cx);
                }
            }))
            .child(icon(sign, px(11.0), colors.text_muted))
            .child(text)
            .children(asked)
    }
}

/// A small button that is a word.
fn word_button(id: String, title: &'static str, by: f32, colors: &ThemeColors) -> Stateful<Div> {
    let hovered = colors.border;
    div()
        .id(SharedString::from(id.clone()))
        .debug_selector(|| id)
        .flex_none()
        .px_1()
        .rounded(px(3.0))
        .border_1()
        .border_color(colors.surface_border)
        .text_size(px(11.0 * by))
        .text_color(colors.text)
        .cursor_pointer()
        .hover(move |it| it.bg(hovered))
        .child(title)
}

/// The one that this one is under in the columns: each is after it.
fn over(rows: &[(Card, usize)], card: Card) -> Option<Card> {
    let at = rows.iter().position(|it| it.0 == card)?;
    let its = rows[..at].iter().rfind(|it| it.1 < rows[at].1);
    its.map(|it| it.0)
}

/// The first line of `text` where there is room for `width`, and all the rest for a second, which is
/// cut with a sign as it is drawn: GPUI has no safe way for more than one line.
pub(crate) fn in_two_lines(
    text: &str,
    width: Pixels,
    size: Pixels,
    font: &SharedString,
    cx: &App,
) -> [String; 2] {
    let system = cx.text_system();
    let mut wrapper = system.line_wrapper(gpui::font(font.clone()), size);
    let text_of = [LineFragment::text(text)];
    let end = wrapper.wrap_line(&text_of, width).next();
    let (first, rest) = text.split_at(end.map_or(text.len(), |it| it.ix));
    [first.trim_end().into(), rest.into()]
}

fn line(color: Hsla, (left, top): (Pixels, Pixels), (width, height): (Pixels, Pixels)) -> Div {
    let line = div().absolute().left(left).top(top);
    line.w(width).h(height).bg(color)
}

/// The lines beside a card in a column that starts at `left`: to it, and past it to others. There are
/// none for the levels before `first`.
fn lines(
    cell: &Cell<Card>,
    size: &Size,
    left: Pixels,
    (first, is_first): (usize, bool),
    color: Hsla,
) -> Vec<Div> {
    let at = |level: usize| left + px(size.step * (level as f32 + 0.5));
    // The first of a column hangs from the line under the chat.
    let top = if is_first {
        px(size.gap / 2.0)
    } else {
        px(0.0)
    };
    let (elbow, end) = (px(size.gap + size.name_at()), px(size.row()));
    let past = (first..=cell.level).filter(|it| cell.goes_on & (1 << it) != 0);
    let past = past.map(|it| line(color, (at(it), top), (px(1.0), end - top)));
    let its = at(cell.level);
    let own = (cell.level >= first).then(|| {
        [
            line(color, (its, top), (px(1.0), elbow - top)),
            line(color, (its, elbow), (px(size.step / 2.0), px(1.0))),
        ]
    });
    past.chain(own.into_iter().flatten()).collect()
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
        let app: &App = cx;
        let chats = self.chats(app);
        if chats.is_empty() {
            let none = "There is no chat with an agent. One that is started in the Agents panel is \
                        drawn here, with its subagents.";
            let none = div()
                .debug_selector(|| "agent-tree-none".into())
                .child(none);
            let none = none.p(MARGIN).text_color(colors.text_muted);
            let new = self.render_new_chat(&colors, cx);
            return root.child(none).child(div().flex().px(MARGIN).child(new));
        }
        let cards = is_known.then(|| {
            let rows = cx.processor(|this, range, _, cx| this.render_rows(range, cx));
            let rows = uniform_list("agent-tree-rows", self.row_count(), rows);
            rows.track_scroll(self.scroll.clone()).size_full()
        });
        // Over the cards, which would be scrolled first.
        let wheel = div().absolute().top_0().left_0().size_full();
        let wheel = wheel.on_scroll_wheel(cx.listener(Self::scroll_wheel));
        let area = div().relative().flex_1().min_h_0();
        let area = area.child(measure.absolute().size_full());
        root.child(self.render_header(&chats, &colors, cx))
            .child(area.children(cards).child(wheel))
    }
}

impl Workspace {
    /// Whether there is a chat with an agent in this window.
    pub(crate) fn has_agent_chat(&self, cx: &App) -> bool {
        let mut chats = self.all_agent_chats(cx);
        chats.any(|it| it.read(cx).chat().is_some())
    }

    /// Goes to the tab with the tree of the chats, opened first if there is none.
    pub fn show_agent_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.agent_tree.as_ref().and_then(WeakEntity::upgrade);
        let open = open.map(|tab| tab.entity_id());
        if let Some(view) = open.filter(|view| self.pane_of(*view, cx).is_some()) {
            return self.show_tab(view, window, cx);
        }
        let Some(chats) = self.agent_chats.clone() else {
            return;
        };
        let workspace = cx.weak_entity();
        let tab = cx.new(|cx| AgentTree::new(workspace, chats, cx));
        self.agent_tree = Some(tab.downgrade());
        let built = CustomEditorView::new(tab, cx);
        self.open_view_tab("Agent Tree", built, window, cx);
    }
}
