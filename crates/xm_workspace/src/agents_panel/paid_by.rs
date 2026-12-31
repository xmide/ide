//! Who is paid for a chat, under the name of its agent; and what the user can do if the agent does
//! not get the key that it is to be paid by (`agent_chat/paid_by.rs`): try again, or have the agent's
//! own sign-in for this chat. Another is paid then, so only a click does that which was meant, as
//! with the account (`account.rs`), and no key of the keyboard.
//!
//! And who is to pay for the next chat, where one is started.

use std::time::{Duration, Instant};

use gpui::{
    ClickEvent, Context, Div, Focusable, MouseDownEvent, SharedString, Task, Window, div,
    prelude::*, px,
};
use xm_project::{AgentOptions, KeptProviders, ModelProvider};
use xm_theme::{OneLine, ThemeColors};

use super::AgentsPanel;
use super::choice::{Choice as Chosen, link, marked};
use crate::agent_chat::{AgentChat, Chat, offered};
use crate::agent_terminal::tell;
use crate::agents::shown_name;
use crate::agents_tab::payer::ask_for_key;
use crate::go_to_file::check_box;
use crate::{AgentKey, Agents, DeclaredAgent, NotificationLevel, SessionStore};

/// How long the buttons are there before a click counts.
const NOT_YET: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct Choice {
    /// The chat that it is offered in, and since when.
    shown: Option<(u64, Instant)>,
    /// Whether the button of the mouse went down when a click counts.
    is_pressed: bool,
}

/// Who can pay: a provider or the account of the agent, with its name.
pub(super) type Payer = (Option<String>, String);

/// Who is to pay for the next chat, where one is started: whoever is chosen on the page of its agent,
/// or for that chat alone another. Shown only of an agent that can be given a key that there is.
#[derive(Default)]
pub(super) struct Payers {
    /// Those that can be read.
    kept: Vec<(String, ModelProvider)>,
    /// Reads them.
    reading: Option<Task<()>>,
    /// What the user chose for the next chat with this agent.
    next: Option<(AgentKey, Option<String>)>,
    /// Whose payers are shown, to choose one.
    shown: Option<AgentKey>,
    is_asked: bool,
}

impl Payers {
    pub fn of(&self, key: &AgentKey, agents: &Agents) -> Vec<Payer> {
        let its = self.kept.iter().filter(|it| agents.may_take(key, &it.1));
        let its = its.map(|(id, it)| (Some(id.clone()), shown_name(&it.name)));
        let mut all: Vec<_> = its.collect();
        if !all.is_empty() {
            all.insert(0, (None, "Its own sign-in".into()));
        }
        all
    }

    pub fn is_shown(&self, key: &AgentKey) -> bool {
        self.shown.as_ref() == Some(key)
    }

    /// Who pays for the next one, and whether that is for it alone.
    fn next<'a>(&'a self, key: &AgentKey, agents: &'a Agents) -> (Option<&'a str>, bool) {
        match self.next.as_ref().filter(|it| it.0 == *key) {
            Some((_, it)) => (it.as_deref(), true),
            None => (agents.provider(key), false),
        }
    }

    /// The same for the user. Nothing if there is no choice.
    pub fn in_words(&self, key: &AgentKey, agents: &Agents) -> Option<String> {
        let all = self.of(key, agents);
        let (its, is_for_one) = self.next(key, agents);
        let name = all.iter().find(|it| it.0.as_deref() == its);
        let name = name.map_or("a key that cannot be used", |it| &it.1);
        let end = if is_for_one {
            ", for the next chat"
        } else {
            ""
        };
        (!all.is_empty()).then(|| format!("Paid by: {name}{end}"))
    }

    /// Of a chat that was not begun.
    pub fn put_back(&mut self, said: Option<(AgentKey, Option<String>)>) {
        if said.is_some() {
            self.next = said;
        }
    }

    /// The same as a chat with this agent is started, once.
    pub fn take_next(&mut self, key: &AgentKey) -> Option<Option<String>> {
        self.shown = None;
        Some(self.next.take_if(|it| it.0 == *key)?.1)
    }
}

impl AgentsPanel {
    pub(super) fn read_payers(&mut self, cx: &mut Context<Self>) {
        let Some(kept) = cx.try_global::<SessionStore>() else {
            return;
        };
        let kept = KeptProviders::new(&kept.0);
        let read = cx.background_spawn(async move { kept.all() });
        // In place of one that goes on, which may end after it with what was there before.
        self.payers.reading = Some(cx.spawn(async move |this, cx| {
            let read = read.await.into_iter();
            let _ = this.update(cx, |this, cx| {
                this.payers.kept = read.filter_map(|(id, it)| Some((id, it.ok()?))).collect();
                cx.notify();
            });
        }));
    }

    /// Shows who can pay for the next chat with it, or hides them.
    pub(super) fn show_payers(&mut self, key: AgentKey, cx: &mut Context<Self>) {
        self.payers.shown = (!self.payers.is_shown(&key)).then_some(key);
        // Another copy of the IDE may have changed them.
        self.read_payers(cx);
        cx.notify();
    }

    /// Has the next chat with this agent paid so: with a key once the user said yes to it.
    pub(super) fn choose_payer(
        &mut self,
        key: AgentKey,
        id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let agents = Agents::global(cx);
        agents.update(cx, |it, cx| it.read_provider(&key, cx));
        let Some(agent) = agents.read(cx).agent(&key).cloned() else {
            return;
        };
        if self.payers.is_asked {
            return;
        }
        let accepted = |id: &String| {
            let mut kept = self.payers.kept.iter();
            let its = kept.find(|it| it.0 == *id).map(|it| &it.1)?;
            let accepted = agents.read(cx).accepted_of(&key, id)?;
            let now = offered(its, agents.read(cx).is_in_variables(&key)).ok()?;
            accepted.allows(&now).then_some(())
        };
        let to_ask = id.clone().filter(|id| accepted(id).is_none());
        let Some(id) = to_ask else {
            (self.payers.next, self.payers.shown) = (Some((key, id)), None);
            return cx.notify();
        };
        self.payers.is_asked = true;
        let asked = ask_for_key(&agent, id.clone(), true, self.workspace.clone(), cx);
        cx.spawn(async move |this, cx| {
            let asked = asked.await;
            let _ = this.update(cx, |this, cx| {
                this.payers.is_asked = false;
                let chosen = asked.and_then(|yes| {
                    let Some(yes) = yes else { return Ok(false) };
                    let its = id.clone();
                    let change = |_: &DeclaredAgent, options: &mut AgentOptions| {
                        options.accept(its, yes);
                        Ok(())
                    };
                    let agents = Agents::global(cx);
                    agents.update(cx, |it, cx| it.change_options(&key, change, cx))?;
                    Ok(true)
                });
                match chosen {
                    Ok(true) => {
                        (this.payers.next, this.payers.shown) = (Some((key, Some(id))), None);
                    }
                    Ok(false) => {}
                    Err(why) => {
                        let text = format!("The key was not chosen: {why}.");
                        tell(NotificationLevel::Warning, text, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Who pays for the next chat with it, beside its chats of before.
    pub(super) fn render_payer_link(
        &self,
        key: &AgentKey,
        agents: &Agents,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let said = self.payers.in_words(key, agents)?;
        let choice = Chosen::Payers(key.clone());
        let id = format!("agent-payer-{}-{}", key.owner, key.id);
        let link = link(self.is_chosen(&choice), &xm_theme::colors(cx));
        let link = link.id(SharedString::from(id.clone()));
        let link = link
            .debug_selector(|| id)
            .text_color(xm_theme::colors(cx).text_muted)
            .max_w_full()
            .cursor_pointer()
            .hover(|it| it.underline())
            .on_click(cx.listener(move |this, _, window, cx| {
                // Beside it is a new chat.
                cx.stop_propagation();
                this.do_chosen(choice.clone(), window, cx);
            }));
        // On two lines in a narrow panel: that it is for one chat is at the end.
        Some(link.child(said))
    }

    /// Those who can, while they are shown.
    pub(super) fn render_payers(
        &self,
        key: &AgentKey,
        agents: &Agents,
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> Option<Div> {
        self.payers.is_shown(key).then_some(())?;
        let (now, _) = self.payers.next(key, agents);
        let all = self.payers.of(key, agents).into_iter().enumerate();
        let rows = all.map(|(at, (id, name))| {
            let mark = if id.as_deref() == now { "\u{2713}" } else { "" };
            let choice = Chosen::PaidBy(key.clone(), id);
            marked(div(), self.is_chosen(&choice), colors)
                .id(("agent-paid-by", at))
                .debug_selector(move || format!("agent-paid-by-{at}"))
                .flex()
                .items_center()
                .gap_2()
                .px_1()
                .py(px(3.0))
                .text_color(colors.text)
                .child(check_box(mark, cx))
                .child(div().flex_1().min_w_0().one_line(name))
                .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    if click.click_count() == 1 {
                        this.do_chosen(choice.clone(), window, cx);
                    }
                }))
        });
        Some(div().pl(px(20.0)).pt_1().children(rows))
    }

    pub(super) fn render_paid_by(&self, colors: &ThemeColors, cx: &Context<Self>) -> Option<Div> {
        let said = self.chat.read(cx).chat()?.paid_by()?;
        let line = div().debug_selector(|| "agent-paid-by".into());
        let line = line.text_size(px(11.0)).text_color(colors.text_muted);
        // As wide as the panel, and not only as what the buttons beside the name leave.
        let line = line.one_line(said);
        // Under the name, after the icon.
        Some(div().pl(px(36.0)).pr_3().pb(px(6.0)).child(line))
    }

    pub(super) fn render_key_choice(
        &mut self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let chat = self.chat.read(cx).chat();
        // One that is gone cannot be started again either way: the chat says so.
        let is_offered = |it: &&Chat| it.is_stopped_by_key() && !it.is_agent_gone();
        let Some(number) = chat.filter(is_offered).map(|it| it.number) else {
            self.paid_by.shown = None;
            return None;
        };
        if self.paid_by.shown.is_none_or(|it| it.0 != number) {
            self.paid_by.shown = Some((number, cx.background_executor().now()));
        }
        type Act = fn(&mut AgentChat, &mut Context<AgentChat>);
        let buttons = [
            ("agent-key-again", "Try Again", AgentChat::try_again as Act),
            (
                "agent-key-own",
                "Use Its Own Sign-in",
                AgentChat::use_own_sign_in as Act,
            ),
        ];
        let buttons = buttons.map(|(id, label, act)| {
            let button = xm_theme::button(false, cx)
                .id(id)
                .debug_selector(|| id.into());
            button.child(label).on_click(cx.listener(
                move |this, click: &ClickEvent, window: &mut Window, cx| {
                    if this.paid_by.is_pressed && click.click_count() == 1 {
                        this.chat.update(cx, act);
                        window.focus(&this.focus_handle(cx));
                    }
                },
            ))
        });
        let block = div()
            .on_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                let now = cx.background_executor().now();
                let choice = &mut this.paid_by;
                let is_old = |it: (u64, Instant)| now.duration_since(it.1) >= NOT_YET;
                choice.is_pressed = choice.shown.is_some_and(is_old) && !event.first_mouse;
                // The keyboard stays where the user writes.
                window.prevent_default();
            }))
            .flex_none()
            .px_3()
            .pt_2()
            .child(div().flex().flex_wrap().gap_2().children(buttons));
        let note = "Its own sign-in would be for this chat only.";
        Some(block.child(div().pt_1().text_color(colors.text_muted).child(note)))
    }
}
