//! What can be used in the conversation with an agent, with the pointer and with the keyboard.
//!
//! Each such thing is drawn with [`AgentsPanel::thing`], or is a link of a text, and is known by
//! that alone. Nothing is noted of what is drawn: when a key asks for the next thing the rows are
//! made, one after the other, up to the first that has one, and each is noted with what it does,
//! which is what a click and Enter do.
//!
//! The keyboard comes here from the start of the box, with the key that goes to that start, and
//! goes back with Escape. Nothing that answers, sends or stops something is among the things: an
//! answer, a form, the ways to sign in and Stop are not in the conversation.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, Focusable, KeyDownEvent, KeyUpEvent,
    ListOffset, Pixels, SharedString, Stateful, Window, canvas, div, outline, prelude::*, px,
};
use xm_markdown::{Markdown, Shown, is_for_the_system, shown_target};
use xm_theme::ThemeColors;

use crate::Workspace;
use crate::activity_bar::PanelDock;
use crate::agent_chat::Chat;
use crate::agent_messages::Row;
use crate::agents_panel::{AgentsPanel, EDIT};

/// How long after another was chosen in the place of one that is gone Enter does nothing.
const NOT_YET: Duration = Duration::from_millis(500);
/// A key that is held comes again sooner than this. One that does not was let go in another program.
const REPEATED: Duration = Duration::from_secs(2);
/// How far a page goes at most: what is further away was not measured.
const PAGE: Pixels = px(900.0);
/// In how many frames at most what was chosen comes in view.
const FRAMES: u8 = 5;
/// How many lines of an address are shown: the conversation is over it, and the box under it.
const ADDRESS: usize = 5;
/// An address with more letters can be cut in them.
const LONG: usize = 80;

type Does = dyn Fn(&mut AgentsPanel, &ClickEvent, &mut Window, &mut Context<AgentsPanel>);

struct Thing {
    id: SharedString,
    /// Where a link leads.
    target: Option<Arc<str>>,
    does: Rc<Does>,
}

#[derive(Clone)]
struct Chosen {
    /// `None` for the line of the plan and the edited files, which is over the conversation and so
    /// before all rows.
    row: Option<Row>,
    /// Which it is of its row.
    nth: usize,
    id: SharedString,
    target: Option<Arc<str>>,
}

#[derive(Default)]
pub(crate) struct Things {
    /// Those of the row that is made to know of them. Nothing is noted of one that is drawn.
    made: RefCell<Option<Vec<Thing>>>,
    /// Whether the keyboard goes through them: not after a click, which only selects text.
    is_by_key: bool,
    /// Whether the end was in view when they came: Escape goes back there.
    was_at_end: bool,
    /// Where they were, if they came to an edit from elsewhere: there it goes back then.
    was_at: Option<ListOffset>,
    chosen: Option<Chosen>,
    /// When it came to be chosen, if not by a key.
    since: Option<Instant>,
    /// When Enter or Space came last to it, if it is down. It is used when the key is up again: held
    /// on, it would be for what was opened, as a file.
    pressed: Option<Instant>,
    /// For how many frames more it is brought in view. None once the user scrolls.
    to_show: u8,
    /// Whether it was in view when it was drawn last.
    is_seen: bool,
    /// From where to where it was drawn last, if it was.
    drawn: Rc<Cell<Option<(Pixels, Pixels)>>>,
}

/// Where the user came to an edit from.
#[derive(Clone, Copy)]
pub(crate) struct Back {
    /// The end was in view.
    is_end: bool,
    at: ListOffset,
}

impl Things {
    /// Whether the conversation stays where it is, also while the agent writes at its end.
    pub fn is_by_key(&self) -> bool {
        self.is_by_key
    }

    /// The user goes elsewhere: the chosen one is not brought back in view.
    pub fn scrolled(&mut self) {
        self.to_show = 0;
    }

    /// Where Escape goes, while the user is at an edit.
    pub fn way_back(&self) -> Option<Back> {
        let is_end = self.was_at_end;
        self.was_at.map(|at| Back { is_end, at })
    }

    /// The user is at an edit, and came from there.
    pub fn set_way_back(&mut self, back: Back) {
        (self.is_by_key, self.was_at_end, self.was_at) = (true, back.is_end, Some(back.at));
    }

    pub fn leave(&mut self) {
        (self.is_by_key, self.was_at) = (false, None);
        self.choose(None);
    }

    #[cfg(test)]
    pub fn chosen_id(&self) -> Option<String> {
        self.chosen.as_ref().map(|it| it.id.to_string())
    }

    #[cfg(test)]
    pub fn target(&self) -> Option<String> {
        Some(self.chosen.as_ref()?.target.as_ref()?.to_string())
    }

    #[cfg(test)]
    pub fn drawn(&self) -> Option<(Pixels, Pixels)> {
        self.drawn.get().filter(|_| self.is_seen)
    }

    pub fn is_chosen(&self, id: &str) -> bool {
        self.chosen.as_ref().is_some_and(|it| it.id == id)
    }

    fn is_at_edit(&self) -> bool {
        let chosen = self.chosen.as_ref();
        chosen.is_some_and(|it| it.id.starts_with(EDIT))
    }

    fn choose(&mut self, chosen: Option<Chosen>) {
        (self.chosen, self.is_seen, self.pressed) = (chosen, false, None);
    }
}

impl AgentsPanel {
    /// Has a click on `it`, or Enter once it is chosen, do this. The name is of nothing else.
    pub(crate) fn thing(
        &self,
        id: String,
        it: Div,
        cx: &Context<Self>,
        does: impl Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let (id, does) = (SharedString::from(id), Rc::new(does));
        let chosen = self.messages.things.chosen.as_ref();
        let mark = chosen.filter(|it| it.id == id).map(|it| {
            // Not on the letters, where there is room beside them.
            let beside = px(if it.row.is_some() { 3.0 } else { 0.0 });
            let around = move |it: Bounds<Pixels>| {
                let more = gpui::size(beside * 2.0, px(0.0));
                Bounds::new(it.origin - gpui::point(beside, px(0.0)), it.size + more)
            };
            self.mark(move |it| vec![around(it)], cx)
        });
        if let Some(made) = &mut *self.messages.things.made.borrow_mut() {
            made.push(Thing {
                id: id.clone(),
                target: None,
                does: does.clone(),
            });
        }
        it.id(id.clone())
            .debug_selector(|| id.into())
            .relative()
            .cursor_pointer()
            .on_click(cx.listener(move |this, click, window, cx| does(this, click, window, cx)))
            .children(mark)
    }

    /// A line that opens and closes a thought, a plan or a summary.
    pub(crate) fn fold(
        &self,
        id: String,
        line: Div,
        entry: usize,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.thing(id, line, cx, move |this, _, _, cx| {
            this.messages.toggle(entry);
            cx.notify();
        })
    }

    /// Notes the links of a text that a click opens. Gives back the mark of the chosen one, to be
    /// drawn after the text, over all of it.
    pub(crate) fn links(
        &self,
        row: Row,
        text: &Markdown,
        shown: &Rc<Shown>,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (things, mut mark) = (&self.messages.things, None);
        let mut made = things.made.borrow_mut();
        // The others draw it every time, and need nothing of this.
        if made.is_none() && things.chosen.is_none() {
            return None;
        }
        let links = text.links().into_iter();
        let links = links.filter_map(|it| Some((address(&it.target)?, it)));
        for (nth, (target, link)) in links.enumerate() {
            // One that leads elsewhere is another, as when the agent goes on with an address.
            let id = format!("agent-link-{}-{}-{nth}-{}", row.0, row.1, link.target);
            if things.is_chosen(&id) {
                let shown = shown.clone();
                mark = Some(self.mark(move |_| shown.lines_of(&link), cx));
            }
            if let Some(made) = &mut *made {
                made.push(Thing {
                    id: id.into(),
                    target: Some(target.as_str().into()),
                    does: Rc::new(move |_, _, _, cx| cx.open_url(&target)),
                });
            }
        }
        mark
    }

    /// The frame around the chosen one, which is not told by a colour only, over what it is in.
    fn mark(
        &self,
        lines: impl FnOnce(Bounds<Pixels>) -> Vec<Bounds<Pixels>> + 'static,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (drawn, color) = (
            self.messages.things.drawn.clone(),
            xm_theme::colors(cx).accent,
        );
        let find = move |all: Bounds<Pixels>, _: &mut Window, _: &mut App| {
            let lines = lines(all);
            let ends = lines.first().zip(lines.last());
            drawn.set(ends.map(|(first, last)| (first.top(), last.bottom())));
            lines
        };
        canvas(find, move |_, lines, window, _| {
            for line in lines {
                window.paint_quad(outline(line, color, gpui::BorderStyle::Solid));
            }
        })
        .absolute()
        .inset_0()
        .into_any_element()
    }

    /// Knows whether the chosen one is in view now, and has it there until the user scrolls: what
    /// is over it can grow, as a picture that is read.
    fn thing_was_drawn(&mut self, cx: &mut Context<Self>) {
        let (list, things) = (self.messages.list(), &mut self.messages.things);
        let (view, drawn) = (list.viewport_bounds(), things.drawn.get());
        // The line of the plan always is.
        let is_line = things.chosen.as_ref().is_some_and(|it| it.row.is_none());
        let is_in_view = |it: (Pixels, Pixels)| it.0 < view.bottom() && it.1 > view.top();
        things.is_seen = drawn.is_some_and(|it| is_line || is_in_view(it));
        if things.to_show == 0 || is_line {
            return;
        }
        // Its start, if there is no room for all of it.
        let by = drawn.map(|(top, bottom)| {
            let (above, below) = (top - view.top(), bottom - view.bottom());
            above.min(below.max(px(0.0)))
        });
        if by == Some(px(0.0)) {
            things.to_show = FRAMES;
            return;
        }
        things.to_show -= 1;
        match by {
            Some(by) => list.scroll_by(by),
            None => self.bring_row(),
        }
        cx.notify();
    }

    /// What can be used at a place: the first is over the conversation, the others are its rows.
    fn things_at(
        &mut self,
        place: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Thing> {
        self.messages.things.made.replace(Some(Vec::new()));
        let seen = self.chat.read(cx).chat().and_then(Chat::seen);
        match place.checked_sub(1) {
            None => drop(self.render_plan_line(&xm_theme::colors(cx), window, cx)),
            // A text is long to read.
            Some(row)
                if seen.is_some_and(|it| self.messages.is_only_text(row, it.conversation()))
                    && !self.is_edited_at(row, cx) => {}
            Some(row) => drop(self.render_message(row, window, cx)),
        }
        self.messages.things.made.take().unwrap_or_default()
    }

    /// Chooses the first one from a place on, or the last one before it. If there is none the
    /// choice stays. Thousands of rows are some milliseconds.
    fn look_for(
        &mut self,
        from: usize,
        is_down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut down = from..self.messages.rows().len() + 1;
        let mut up = (0..from).rev();
        let nth = if is_down { 0 } else { usize::MAX };
        while let Some(place) = if is_down { down.next() } else { up.next() } {
            let its = self.things_at(place, window, cx);
            if let Some(found) = self.as_chosen(place, &its, nth) {
                return self.choose_thing(Some(found), cx);
            }
        }
    }

    /// The one with this number at a place, or the last.
    fn as_chosen(&self, place: usize, its: &[Thing], nth: usize) -> Option<Chosen> {
        let nth = nth.min(its.len().checked_sub(1)?);
        Some(Chosen {
            row: self.row_at(place),
            nth,
            id: its[nth].id.clone(),
            target: its[nth].target.clone(),
        })
    }

    /// The nearest to a place of those in view, of its row the one with this number.
    fn nearest_thing(
        &mut self,
        place: usize,
        nth: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Chosen> {
        let mut view: Vec<_> = self.places_in_view().collect();
        view.sort_by_key(|it| it.abs_diff(place));
        view.into_iter().find_map(|place| {
            let its = self.things_at(place, window, cx);
            self.as_chosen(place, &its, nth)
        })
    }

    fn row_at(&self, place: usize) -> Option<Row> {
        let row = self.messages.rows().get(place.checked_sub(1)?);
        Some(row.copied().unwrap_or((usize::MAX, 0)))
    }

    fn place_of(&self, row: Option<Row>) -> usize {
        let rows = self.messages.rows();
        row.map_or(0, |row| 1 + rows.partition_point(|it| *it < row))
    }

    /// The places in view, which stay there.
    fn places_in_view(&mut self) -> Range<usize> {
        self.messages.stay();
        let list = self.messages.list();
        let (first, bottom) = (
            list.logical_scroll_top().item_ix,
            list.viewport_bounds().bottom(),
        );
        let is_in_view = |row: &usize| {
            let bounds = list.bounds_for_item(*row);
            bounds.is_some_and(|it| it.top() < bottom)
        };
        let count = (first..self.messages.rows().len()).take_while(is_in_view);
        first + 1..first + 1 + count.count()
    }

    /// Gives the conversation the keyboard, at the last thing that is in view.
    pub(crate) fn go_to_things(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The past chats have its place while one is chosen of them.
        if self.is_listing(cx) || self.chat.read(cx).chat().is_none() {
            return;
        }
        window.focus(self.messages.focus());
        self.messages.things.was_at_end = self.messages.is_at_end();
        let last = self.nearest_thing(usize::MAX, usize::MAX, window, cx);
        self.messages.things.is_by_key = true;
        self.choose_thing(last, cx);
    }

    /// Gives the conversation the keyboard at an entry, wherever that is. Escape goes back from
    /// there: to `back`, or without it to what was seen before.
    pub(crate) fn go_to_entry_by_key(
        &mut self,
        entry: usize,
        back: Option<Back>,
        window: &mut Window,
    ) {
        window.focus(self.messages.focus());
        let back = back.unwrap_or_else(|| Back {
            is_end: self.messages.is_at_end(),
            at: self.messages.list().logical_scroll_top(),
        });
        self.messages.things.leave();
        self.messages.things.set_way_back(back);
        // What is above it can grow: it stays where it is all the same.
        self.messages.stay();
        self.messages.go_to_entry(entry);
    }

    fn choose_thing(&mut self, chosen: Option<Chosen>, cx: &mut Context<Self>) {
        self.messages.things.since = None;
        self.messages.things.choose(chosen);
        self.messages.things.to_show = FRAMES;
        self.bring_row();
        cx.notify();
    }

    /// Has the row of the chosen one in view, at least in part.
    fn bring_row(&mut self) {
        let chosen = self.messages.things.chosen.as_ref();
        let place = chosen.map(|it| self.place_of(it.row));
        let Some(row) = place.and_then(|it| it.checked_sub(1)) else {
            return;
        };
        // What was not measured has no height yet.
        let (list, view) = (self.messages.list(), self.places_in_view());
        if row >= view.end && list.bounds_for_item(row).is_none() {
            list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.0),
            });
        } else if !view.contains(&(row + 1)) {
            list.scroll_to_reveal_item(row);
        }
    }

    /// The next one, or the one before: of the chosen one if that is in view, else of what is.
    fn step_thing(&mut self, is_down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let things = &self.messages.things;
        let is_there = things.is_seen || things.to_show > 0;
        let chosen = things.chosen.clone().filter(|_| is_there);
        let view = self.places_in_view();
        let mut from = if is_down { view.start } else { view.end };
        if let Some(chosen) = chosen {
            let place = self.place_of(chosen.row);
            match (place, is_down) {
                // From the line to what is in view, which can be far down.
                (0, true) if chosen.nth + 1 >= self.things_at(0, window, cx).len() => {}
                _ => {
                    let its = self.things_at(place, window, cx);
                    let nth = match is_down {
                        true => Some(chosen.nth + 1).filter(|it| *it < its.len()),
                        false => chosen.nth.checked_sub(1),
                    };
                    if let Some(nth) = nth {
                        return self.choose_thing(self.as_chosen(place, &its, nth), cx);
                    }
                    from = place + usize::from(is_down);
                }
            }
        }
        self.look_for(from, is_down, window, cx);
    }

    /// The keys of the conversation that select nothing.
    pub(crate) fn thing_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (key, held) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        if held.modified() && (key, held) != ("tab", gpui::Modifiers::shift()) {
            return;
        }
        match key {
            "down" | "up" | "tab" => {
                self.messages.things.is_by_key = true;
                self.step_thing(key == "down" || key == "tab" && !held.shift, window, cx);
            }
            "home" | "end" => {
                self.messages.things.is_by_key = true;
                match key {
                    "home" => self.look_for(1, true, window, cx),
                    _ => self.look_for(self.messages.rows().len() + 1, false, window, cx),
                }
            }
            "pageup" | "pagedown" => {
                self.places_in_view();
                self.messages.things.scrolled();
                let list = self.messages.list();
                let page = (list.viewport_bounds().size.height * 0.9).min(PAGE);
                list.scroll_by(if key == "pageup" { -page } else { page });
            }
            "enter" | "space" if !event.is_held => self.press_thing(cx),
            "enter" | "space" => {
                let pressed = &mut self.messages.things.pressed;
                *pressed = pressed.map(|_| cx.background_executor().now());
            }
            // While a subagent is read it goes back to the chat.
            "escape" if !self.is_reading() => {
                if !event.is_held {
                    let was_at = self.messages.things.was_at;
                    self.messages.things.leave();
                    if std::mem::take(&mut self.messages.things.was_at_end) {
                        self.messages.go_to_end();
                    } else if let Some(at) = was_at {
                        self.messages.list().scroll_to(at);
                    }
                    // To what the agent asks, if it does: no key answers it that was not for it.
                    window.focus(&self.focus_handle(cx));
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Enter or Space is down. If the chosen one is out of view it only comes back there.
    fn press_thing(&mut self, cx: &mut Context<Self>) {
        let (things, now) = (&mut self.messages.things, cx.background_executor().now());
        let is_new = things
            .since
            .is_some_and(|it| now.duration_since(it) < NOT_YET);
        let Some(chosen) = things.chosen.clone().filter(|_| !is_new) else {
            return;
        };
        match things.is_seen {
            true => things.pressed = Some(now),
            false => self.choose_thing(Some(chosen), cx),
        }
    }

    /// The key is up again: does what a click does, if the same one is chosen still.
    pub(crate) fn thing_key_up(
        &mut self,
        event: &KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !["enter", "space"].contains(&event.keystroke.key.as_str()) {
            return;
        }
        let (things, now) = (&mut self.messages.things, cx.background_executor().now());
        let pressed = things.pressed.take();
        let is_it = pressed.is_some_and(|it| now.duration_since(it) < REPEATED) && things.is_seen;
        let Some(chosen) = things.chosen.clone().filter(|_| is_it) else {
            return;
        };
        let its = self.things_at(self.place_of(chosen.row), window, cx);
        if let Some(it) = its.into_iter().find(|it| it.id == chosen.id) {
            (it.does)(self, &ClickEvent::default(), window, cx);
        }
    }

    /// Has the choice where the thing is now or, if that is gone, at the nearest one. To be called
    /// before the conversation is drawn.
    pub(crate) fn follow_things(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A picture that is shown large gives the keyboard back.
        let is_here = self.messages.focus().is_focused(window) || self.pictures.large.is_some();
        if !is_here {
            self.messages.things.leave();
        }
        let Some(chosen) = self.messages.things.chosen.clone() else {
            return;
        };
        self.messages.things.drawn.set(None);
        let this = cx.weak_entity();
        cx.defer(move |cx| drop(this.update(cx, |it, cx| it.thing_was_drawn(cx))));
        let place = self.place_of(chosen.row);
        let rows = self.messages.rows().iter().enumerate();
        let entry = chosen.row.map(|it| it.0);
        // What came out of a tool can have other rows by now.
        let of_entry = rows.filter(|(_, it)| Some(it.0) == entry);
        let of_entry: Vec<_> = of_entry.map(|(row, _)| 1 + row).collect();
        for at in std::iter::once(place).chain(of_entry) {
            if at > self.messages.rows().len() {
                continue;
            }
            let its = self.things_at(at, window, cx);
            if let Some(nth) = its.iter().position(|it| it.id == chosen.id) {
                self.messages.things.chosen = self.as_chosen(at, &its, nth);
                return;
            }
        }
        let near = self.nearest_thing(place, chosen.nth, window, cx);
        self.messages.things.choose(near);
        self.messages.things.since = Some(cx.background_executor().now());
    }

    /// What the keys do while the keyboard is in the conversation, and where a link leads: its text
    /// can say anything.
    pub(crate) fn render_things_line(
        &self,
        name: &SharedString,
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let things = &self.messages.things;
        let chat = self.chat.read(cx).chat().filter(|_| things.is_by_key)?;
        let asks = !self.is_reading() && Chat::waiting(chat) > 0;
        let asks = asks.then(|| {
            let asks = div().text_color(colors.notification_warning);
            asks.child(format!("{name} asks you: Escape goes there"))
        });
        let target = things.chosen.as_ref().map(|it| it.target.clone());
        let said = match target {
            Some(Some(its)) => {
                let target = div()
                    .font_family(self.code_font.clone())
                    .line_clamp(ADDRESS)
                    .text_ellipsis()
                    .child(shown_target(&its));
                let said = match said_host(&its) {
                    Some(host) => format!("Enter opens, at {host}:"),
                    None => "Enter opens:".into(),
                };
                div().child(said).child(target.text_color(colors.text))
            }
            Some(None) if things.is_at_edit() => {
                div().child("Enter asks whether to edit it in a new chat, Escape goes back")
            }
            Some(None) => div().child("Enter opens or closes it, Escape goes back"),
            None => div().child("Up and Down go to what can be opened"),
        };
        let line = div().debug_selector(|| "agent-things".into());
        let line = line.flex_none().px_3().pt_1().text_color(colors.text_muted);
        Some(
            line.border_t_1()
                .border_color(colors.border)
                .children(asks)
                .child(said),
        )
    }
}

impl Workspace {
    /// Shows the Agents panel, with the keyboard on what can be opened in its conversation.
    pub(crate) fn show_agent_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dock = PanelDock::Secondary;
        self.select_secondary_panel(&AgentsPanel::ID.into(), cx);
        let show = |it: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            it.show_agent_conversation(window, cx);
        };
        if self.in_dock_window(dock, window, cx, show) {
            return;
        }
        if let Some(panel) = self.shown_agents_panel(window, cx) {
            panel.update(cx, |it, cx| it.go_to_things(window, cx));
        }
    }
}

/// The address that is opened for a link, if the system opens it: as a browser reads it, with the
/// name of its host in Latin letters. The system reads some in another way, as one with `\@`.
pub(crate) fn address(target: &str) -> Option<String> {
    let url = url::Url::parse(target).ok();
    // Not one that is of these only without the tab in the middle of its scheme.
    let url = url.filter(|_| is_for_the_system(target));
    url.map(String::from)
}

/// The host of an address that does not show it at a glance: it is long, or something else is
/// before it. Of a long host the end, which says whose it is.
pub(crate) fn said_host(target: &str) -> Option<String> {
    let url = url::Url::parse(target).ok()?;
    let is_plain = url.username().is_empty() && url.password().is_none();
    let host = url.host_str()?;
    let hidden = host.chars().count().saturating_sub(LONG / 2);
    let is_hard = !is_plain || target.chars().nth(LONG).is_some();
    let more = if hidden > 0 { "\u{2026}" } else { "" };
    let port = url.port().map(|it| format!(":{it}")).unwrap_or_default();
    let end: String = host.chars().skip(hidden).collect();
    is_hard.then(|| format!("{more}{end}{port}"))
}
