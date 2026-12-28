//! A picture of the Agents panel over the window it is in, as large as fits and no larger than it
//! is. A click on it in the panel opens it.
//!
//! - It is decoded for that size through the queue of the others (`agent_pictures.rs`), and again
//!   if the window gets larger. The small one is shown until then, and what was decoded for it is
//!   let go when it closes.
//! - Escape and a click close it, and the keyboard goes back to where it was. Escape does so when
//!   it comes up: what is under it never has one that is held. It closes too when something else
//!   takes the keyboard, or when its chat is not shown any more.
//! - What the agent asks meanwhile does not close it, as the click or the key that comes next was
//!   for the picture. It is said, also for a chat that is not shown, and it can be answered half a
//!   second after it is in view again.
//! - It could be the picture of a window, or of a question of xmide. So it never reaches the edge
//!   of the window, which is dark around it, and under it is said what it is.

use std::sync::Arc;

use gpui::{
    AnyElement, App, ClickEvent, Context, DispatchPhase, FocusHandle, FontWeight, KeyDownEvent,
    KeyUpEvent, MouseButton, MouseDownEvent, ObjectFit, RenderImage, SharedString, Stateful,
    Subscription, Window, anchored, black, canvas, deferred, div, img, point, prelude::*, px,
    white,
};
use xm_agents::Picture;
use xm_editor::LastWritten;

use crate::agent_messages::{LINK_LENGTH, Of, SMALL_SIZE, words};
use crate::agent_pictures::{free, key_of};
use crate::agents_panel::AgentsPanel;

/// What is left free around it, and under it for what is said.
const MARGIN: f32 = 32.0;
const SAID_HEIGHT: f32 = 64.0;

pub(crate) struct Large {
    picture: Picture,
    /// In pixels.
    size: [u32; 2],
    pub(crate) shown: Option<Arc<RenderImage>>,
    /// For how many pixels it is to be decoded, if what is drawn has less than it is drawn with.
    pub(crate) due: Option<[u32; 2]>,
    /// The chat, or the subagent.
    of: Option<Of>,
    /// What had the keyboard, and whether that is in the panel.
    before: Option<(FocusHandle, bool)>,
    /// Escape went down.
    is_escaping: bool,
    _left: Subscription,
}

impl Large {
    pub(crate) fn data(&self) -> &Arc<String> {
        &self.picture.data
    }
}

/// How large one of this size is drawn in a window, and how many pixels that takes there.
fn fit(size: [u32; 2], window: [f32; 2], scale: f32) -> ([f32; 2], [u32; 2]) {
    let room = [window[0], window[1] - SAID_HEIGHT].map(|it| (it - 2.0 * MARGIN).max(1.0));
    let [width, height] = size.map(|it| it as f32);
    let fits = (room[0] / width).min(room[1] / height).min(1.0);
    let place = [width * fits, height * fits];
    let pixels = |at: usize| ((place[at] * scale).ceil() as u32).clamp(1, size[at]);
    (place.map(|it| it.max(1.0)), [pixels(0), pixels(1)])
}

impl AgentsPanel {
    /// Has a click on `place`, where a picture is drawn, open it.
    pub(crate) fn opens_picture(
        place: Stateful<gpui::Div>,
        picture: &Picture,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let picture = picture.clone();
        place
            .cursor_pointer()
            // The keyboard stays where it is, to go back there.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_picture(&picture, window, cx);
            }))
    }

    pub(crate) fn open_picture(
        &mut self,
        picture: &Picture,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(size) = self.pictures.size(key_of(&picture.data)) else {
            return;
        };
        let before = window.focused(cx);
        let before = before.map(|it| (it.clone(), self.focus_handle.contains(&it, window)));
        // That of the panel, which a question over the window can give it back to.
        window.focus(&self.focus_handle);
        let left = cx.on_blur(&self.focus_handle, window, |this, window, cx| {
            // It is so too when the window is not in front any more. If the panel is not in view,
            // nothing else hears it.
            if window.is_window_active() {
                this.drop_large_picture(cx);
            }
        });
        self.pictures.large = Some(Large {
            picture: picture.clone(),
            size,
            shown: None,
            due: None,
            of: self.shown_of(cx),
            before,
            is_escaping: false,
            _left: left,
        });
        cx.notify();
    }

    fn shown_of(&self, cx: &App) -> Option<Of> {
        let chat = self.chat.read(cx).chat()?;
        Some((chat.number, chat.open_subagent().map(|it| it.key)))
    }

    /// Closes it, and leaves the keyboard where it is.
    pub(crate) fn drop_large_picture(&mut self, cx: &mut Context<Self>) -> Option<Large> {
        let mut large = self.pictures.large.take()?;
        free(large.shown.take(), cx);
        self.ask_anew(cx);
        cx.notify();
        Some(large)
    }

    pub(crate) fn close_large_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(large) = self.drop_large_picture(cx) else {
            return;
        };
        // What had it in the panel may be gone, as a question.
        let is_there =
            |(it, is_ours): &(_, bool)| !is_ours || self.focus_handle.contains(it, window);
        let before = large.before.filter(is_there);
        let before = before.map_or_else(|| gpui::Focusable::focus_handle(self, cx), |it| it.0);
        window.focus(&before);
    }

    /// Closes it if it is not of what the panel shows now, or cannot be decoded.
    pub(crate) fn follow_large_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(large) = &self.pictures.large else {
            return;
        };
        // Something else has it, or the panel is in another window.
        if !self.focus_handle.is_focused(window) {
            self.drop_large_picture(cx);
        } else if large.of != self.shown_of(cx) || self.pictures.is_broken(key_of(large.data())) {
            self.close_large_picture(window, cx);
        }
    }

    /// No key is for what is under it.
    pub(crate) fn large_picture_key(
        &mut self,
        event: &KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(large) = &mut self.pictures.large {
            large.is_escaping |= event.keystroke.key == "escape";
            // They write nothing: what xmide asks now is not put beside a text, under this.
            LastWritten::is_over(cx);
            cx.stop_propagation();
        }
    }

    pub(crate) fn large_picture_key_up(
        &mut self,
        event: &KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_escaping = self
            .pictures
            .large
            .as_ref()
            .is_some_and(|it| it.is_escaping);
        if is_escaping && event.keystroke.key == "escape" {
            self.close_large_picture(window, cx);
        }
    }

    /// Keeps the rest of a double click, whose first closed one, from what is under it.
    pub(crate) fn render_click_over(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.weak_entity();
        let hears = move |event: &MouseDownEvent, phase, _: &mut Window, cx: &mut App| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.pictures.is_click_over &= event.click_count > 1;
                if this.pictures.is_click_over {
                    cx.stop_propagation();
                }
            });
        };
        let hears = canvas(
            |_, _, _| {},
            |_, (), window, _| window.on_mouse_event(hears),
        );
        hears.absolute().size_0()
    }

    /// The one that is open, over all of the window.
    pub(crate) fn render_large_picture(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let room = window.viewport_size();
        let small = self.pictures.small_of_large();
        let large = self.pictures.large.as_mut()?;
        let sides = [room.width, room.height].map(f32::from);
        let (place, wanted) = fit(large.size, sides, window.scale_factor());
        let shown = large.shown.clone().or(small);
        let is_enough = shown.as_ref().is_some_and(|it| {
            let has = [it.size(0).width, it.size(0).height].map(|it| it.0 as u32);
            // One side is rounded.
            (0..2).all(|at| has[at] + 1 >= wanted[at])
        });
        // Of the sizes that a window has while it gets larger, only the last counts.
        large.due = (!is_enough).then_some(wanted);
        let uri = large.picture.uri.as_ref();
        // What an agent asks has its room.
        let workspace = self.workspace.upgrade();
        let asks = workspace.and_then(|it| it.read(cx).who_asks(cx));
        let uri = uri.filter(|_| asks.is_none());
        let at = uri.map(|it| words(it, LINK_LENGTH)).map(|it| {
            let it = div().font_family(self.code_font.clone()).child(it);
            let it = it.debug_selector(|| "agent-picture-large-at".into());
            div().child("The agent says that it is at").child(it)
        });
        let asks = asks.map(|it| {
            let asks = div().debug_selector(|| "agent-picture-large-asks".into());
            asks.font_weight(FontWeight::BOLD).child(it)
        });
        self.work_on_pictures(cx);
        // One that is transparent is not seen on the window, whatever the theme.
        let mut back = xm_theme::colors(cx).editor_background;
        back.a = 1.0;
        // The others are the colours of no theme: what is under them is dark in all.
        let picture = div()
            .debug_selector(|| "agent-picture-large".into())
            .flex_none()
            .w(px(place[0] + 2.0))
            .h(px(place[1] + 2.0))
            .border_1()
            .border_color(white().opacity(0.6))
            .bg(back)
            // One side of it was rounded to a pixel.
            .children(shown.map(|it| img(it).size_full().object_fit(ObjectFit::Fill)));
        let what: SharedString = "A picture of the chat. Escape or a click closes it.".into();
        let said = div()
            .max_w(room.width - px(2.0 * MARGIN))
            .h(px(SAID_HEIGHT))
            .overflow_hidden()
            .text_center()
            .text_size(SMALL_SIZE)
            .text_color(white())
            .children(asks)
            .child(what)
            .children(at);
        let over = div()
            .id("agent-picture-over")
            .debug_selector(|| "agent-picture-over".into())
            .w(room.width)
            .h(room.height)
            .occlude()
            .bg(black().opacity(0.8))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                // The second of the double click that opened it.
                if event.click_count() == 1 {
                    this.close_large_picture(window, cx);
                    this.pictures.is_click_over = true;
                }
            }))
            .child(picture)
            .child(said);
        let over = anchored().position(point(px(0.0), px(0.0))).child(over);
        Some(deferred(over).with_priority(2).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_as_large_as_fits_and_no_larger_than_it_is() {
        let window = [1200.0, 900.0];
        let fit = |size, scale| fit(size, window, scale);
        assert_eq!(fit([40, 20], 2.0), ([40.0, 20.0], [40, 20]));
        // By the side that has less room.
        assert_eq!(fit([4000, 1000], 1.0), ([1136.0, 284.0], [1136, 284]));
        assert_eq!(fit([4000, 1000], 2.0).1, [2272, 568]);
        assert_eq!(fit([1000, 7720], 1.0).0, [100.0, 772.0]);
        // It has no more pixels than there are.
        assert_eq!(fit([1200, 300], 2.0).1, [1200, 300]);
        // One that is very long can be seen, and a window with no room at all is no error.
        assert_eq!(fit([1, 16_000], 1.0), ([1.0, 772.0], [1, 772]));
        let ([width, height], pixels) = super::fit([400, 400], [10.0, 10.0], 1.0);
        assert_eq!((width, height, pixels), (1.0, 1.0, [1, 1]));
    }
}
