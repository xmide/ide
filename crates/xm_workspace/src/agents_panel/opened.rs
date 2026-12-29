//! A list that a line over the conversation opens, as that of the subagents and that of the files
//! that were edited: it has the keyboard while it is open, and gives it back.

use gpui::{
    Context, Corner, Div, FocusHandle, Focusable, IntoElement, Pixels, ScrollStrategy, Stateful,
    Subscription, UniformListScrollHandle, Window, anchored, deferred, div, point, prelude::*, px,
};

use super::AgentsPanel;
use crate::agent_messages::SMALL_SIZE;
use crate::agent_things::Back;

const WIDTH: Pixels = px(320.0);
const HEIGHT: Pixels = px(340.0);

pub(super) struct Opened {
    pub(super) focus: FocusHandle,
    /// What had the keyboard, and the question that it is of, if it is of one.
    before: Option<FocusHandle>,
    question: Option<usize>,
    /// Where Escape goes from an edit, if it was opened there.
    pub(super) back: Option<Back>,
    pub(super) scroll: UniformListScrollHandle,
    _left: [Subscription; 2],
}

/// Takes one of the lists out of the panel, which closes it, if it is open.
pub(super) type TakeOut = fn(&mut AgentsPanel) -> Option<Opened>;

/// Where a key goes from the row `at` of so many. `None` for a key that goes nowhere.
pub(super) fn step(key: &str, at: Option<usize>, count: usize) -> Option<usize> {
    let last = count.saturating_sub(1);
    Some(match key {
        "down" => at.map_or(0, |it| (it + 1).min(last)),
        "up" => at.map_or(last, |it| it.saturating_sub(1)),
        "home" => 0,
        "end" => last,
        _ => return None,
    })
}

/// The place of a list under its line, which is drawn over what is under that.
pub(super) fn under_line(list: impl IntoElement) -> Div {
    let place = anchored()
        .anchor(Corner::TopLeft)
        .snap_to_window_with_margin(px(8.0))
        .offset(point(px(0.0), px(2.0)));
    let start = div().absolute().bottom_0().left_2();
    start.child(deferred(place.child(list)).with_priority(1))
}

/// How high the rows of a list can be, all together.
pub(super) fn most_height(window: &Window) -> Pixels {
    HEIGHT.min(window.viewport_size().height * 0.5)
}

/// How high they are.
pub(super) fn list_height(row: Pixels, count: usize, window: &Window) -> Pixels {
    (row * count as f32).min(most_height(window))
}

impl AgentsPanel {
    /// Gives the keyboard to a list that opens at the row `at`, in the place of the one that is open.
    /// `take_out` takes it out.
    pub(super) fn open_list(
        &mut self,
        at: usize,
        take_out: TakeOut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Opened {
        let (focus, scroll) = (cx.focus_handle(), UniformListScrollHandle::new());
        scroll.scroll_to_item(at, ScrollStrategy::Top);
        // Or in that of the other list, whose keyboard goes with it.
        let before = self.children.list.take().map(|it| it.opened);
        let before = before.or(self.edited.take().map(|it| it.opened));
        let before = before.map(|it| (it.before, it.question, it.back));
        let (before, question, back) = before.unwrap_or_else(|| {
            let is_in_it = self.question_focus.contains_focused(window, cx);
            let question = self.question.as_ref().filter(|_| is_in_it);
            let back = self.messages.things.way_back();
            (window.focused(cx), question.map(|it| it.number), back)
        });
        // The keyboard went elsewhere, and stays there. This is heard while the window is drawn.
        let left = [
            cx.on_focus_out(&focus, window, move |this, _, _, cx| {
                take_out(this);
                let panel = cx.weak_entity();
                cx.defer(move |cx| drop(panel.update(cx, |_, cx| cx.notify())));
            }),
            // To another window: it stays in the panel, where the shortcuts work, as with the
            // options (`agent_options.rs`).
            cx.observe_window_activation(window, move |this, window, cx| {
                if !window.is_window_active() && take_out(this).is_some() {
                    window.focus(&this.focus_handle);
                    cx.notify();
                }
            }),
        ];
        window.focus(&focus);
        cx.notify();
        Opened {
            focus,
            before,
            question,
            back,
            scroll,
            _left: left,
        }
    }

    pub(super) fn close_list(
        &mut self,
        take_out: TakeOut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(list) = take_out(self) {
            // One that came meanwhile does not get it, nor one that is in the place of another.
            let now = self.question.as_ref().map(|it| it.number);
            let is_there = list.question.is_none() || list.question == now;
            let before = list.before.filter(|_| is_there);
            window.focus(&before.unwrap_or_else(|| self.prompt.focus_handle(cx)));
            if let Some(back) = list.back {
                self.messages.things.set_way_back(back);
            }
            cx.notify();
        }
    }

    /// What is around the rows of a list.
    pub(super) fn list_popup(
        &self,
        id: &'static str,
        focus: &FocusHandle,
        take_out: TakeOut,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        xm_theme::popup(cx)
            .id(id)
            .debug_selector(|| id.into())
            .track_focus(focus)
            .occlude()
            // It is for closing the list, and for nothing that is there.
            .on_mouse_down_out(cx.listener(move |this, _, window, cx| {
                this.close_list(take_out, window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }))
            .on_any_mouse_down(|_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .w(WIDTH.min(window.viewport_size().width - px(16.0)))
            .p(xm_theme::POPUP_PADDING)
            .text_size(SMALL_SIZE)
    }
}
