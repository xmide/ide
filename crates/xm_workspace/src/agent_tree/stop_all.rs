//! What is over the tree for all chats: New Chat, and Stop All while one can be told to stop.
//!
//! Stop All does with each chat what Stop on its card does, and asks nothing first either: a chat
//! can go on after it. It is for those that were seen at work when the button went down. One that
//! begins in that moment is not stopped by a second click that was for the others.

use std::time::Instant;

use gpui::{
    App, Bounds, ClickEvent, Context, Div, MouseButton, Pixels, Stateful, Window, canvas,
    prelude::*,
};
use xm_theme::ThemeColors;

use super::{AgentTree, Card, NOT_YET, word_button};
use crate::Workspace;
use crate::agent_chat::Chat;
use crate::icon_button::Tooltip;

impl AgentTree {
    /// The chats that can be told to stop.
    fn chats_to_stop(&self) -> impl Iterator<Item = Card> {
        self.stops.keys().filter(|it| it.key.is_none()).copied()
    }

    fn stop_all(&mut self, pressed: Instant, cx: &mut Context<Self>) {
        for card in self.chats_to_stop().collect::<Vec<_>>() {
            self.tell_to_stop(card, pressed, cx);
        }
        cx.notify();
    }

    /// What Stop All does, if there is something to stop.
    pub(crate) fn how_to_stop_all(&self, cx: &App) -> Option<String> {
        let chats = self.chats(cx);
        let its = chats
            .iter()
            .filter(|it| self.stops.contains_key(&it.card()));
        Chat::stop_all_in_words(&its.map(|it| it.chat).collect::<Vec<_>>())
    }

    /// Stop All, while there is something to stop.
    pub(super) fn render_stop_all(
        &self,
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        self.chats_to_stop().next()?;
        let this = cx.weak_entity();
        let button = word_button("agent-tree-stop-all".into(), "Stop All", 1.0, colors)
            .tooltip(move |_, cx| {
                let how = this.upgrade();
                let how = how.and_then(|it| it.read(cx).how_to_stop_all(cx));
                cx.new(|_| Tooltip(how.unwrap_or_default().into())).into()
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let now = cx.background_executor().now();
                    // The cards and the counts can move below, and it stays where it is.
                    let is_old = |since| now.duration_since(since) >= NOT_YET;
                    let is_there = this.buttons.is_some_and(|it| is_old(it.1));
                    this.pressed_all = is_there.then_some(now);
                }),
            )
            .on_click(cx.listener(|this, click: &ClickEvent, _, cx| {
                if let Some(pressed) = this.pressed_all.take()
                    && click.click_count() == 1
                {
                    this.stop_all(pressed, cx);
                }
            }));
        Some(button)
    }

    /// Keeps since when the buttons are where they are: they can come under the pointer.
    pub(super) fn look_where_buttons_are(cx: &Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity();
        let look = move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| {
                if this.buttons.is_none_or(|it| it.0 != bounds.origin) {
                    this.buttons = Some((bounds.origin, cx.background_executor().now()));
                }
            });
        };
        canvas(look, |_, (), _, _| {}).absolute().size_full()
    }

    /// As the plus over the panel. The tree stays where it is.
    pub(super) fn render_new_chat(
        &self,
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let title = "Choose an agent for another chat, in the Agents panel";
        word_button("agent-tree-new-chat".into(), "New Chat", 1.0, colors)
            .tooltip(move |_, cx| cx.new(|_| Tooltip(title.into())).into())
            .on_click(cx.listener(|this, _, window, cx| {
                let _ = this
                    .workspace
                    .update(cx, |it, cx| it.start_agent_chat(window, cx));
            }))
    }
}

impl Workspace {
    /// Whether there is a chat that can be told to stop.
    pub(crate) fn can_stop_agents(&self, cx: &App) -> bool {
        let chats = self.agent_chats.as_ref();
        chats.is_some_and(|it| it.read(cx).can_stop())
    }

    /// Tells the agent of each chat of this window to stop it, with its subagents.
    pub(crate) fn stop_agents(&mut self, cx: &mut Context<Self>) {
        let chats: Vec<_> = self.all_agent_chats(cx).cloned().collect();
        for chat in chats {
            chat.update(cx, |it, cx| {
                if let Some(number) = it.chat().map(|it| it.number) {
                    it.stop_of(number, None, cx);
                }
            });
        }
    }
}
