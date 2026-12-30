//! Who pays for the chats of the chosen agent, in the Agents tab under its sign-in: its own account,
//! or the key of a provider of models (decision-150), one of them.
//!
//! What the user said yes to is kept with the choice: the address, and which key it was, by a mark in
//! the file of the provider that is another with each. Once either is another the agent gets no key
//! until they say yes again (`agent_chat/paid_by.rs`). How it is chosen is in
//! `payer/choose.rs`.
//!
//! An agent says which kinds it takes only while it runs. Those it does not take have the reason in
//! the place of the box.

use gpui::{App, Context, Div, FocusHandle, Focusable, Window, div, prelude::*, px};
use xm_markdown::harmless;
use xm_project::KeptProviders;

use super::{AgentsTab, button, column, section, small};
use crate::agent_chat::{given_as, not_accepted, offered};
use crate::agents::shown_name;
use crate::go_to_file::check_box;
use crate::{AgentKey, DeclaredAgent};

mod choose;

pub(crate) use choose::ask_for_key;

pub(super) struct PayerPart {
    /// The row that Enter chooses.
    chosen: usize,
    focus: FocusHandle,
    /// In how many of the next frames the page still goes to that row.
    to_place: u8,
    is_asked: bool,
    /// Why it was not chosen for this agent.
    problem: Option<(AgentKey, String)>,
}

impl PayerPart {
    pub fn new(cx: &mut Context<AgentsTab>) -> Self {
        Self {
            chosen: 0,
            focus: cx.focus_handle(),
            to_place: 0,
            is_asked: false,
            problem: None,
        }
    }
}

const AGAIN: &str = "New chats do not start until you choose it again.";

/// A line of the page.
struct Row {
    /// Of the provider. `None` for the agent's own account.
    id: Option<String>,
    name: String,
    /// What pays now.
    is_on: bool,
    /// Where the key goes, and why it cannot be chosen.
    words: Vec<String>,
    can_be_chosen: bool,
    /// Why no new chat starts though it is what pays.
    wrong: Option<String>,
}

impl AgentsTab {
    /// Another copy of the IDE may have chosen one for this agent.
    pub(super) fn read_choice(&self, cx: &mut Context<Self>) {
        if let Some(key) = &self.chosen {
            self.agents.update(cx, |it, cx| it.read_provider(key, cx));
        }
    }

    /// The agent's own account and the providers. Of those that cannot be read, or are gone, only
    /// the chosen one. Nothing if there is none but its own account.
    fn payers(&self, agent: &DeclaredAgent, cx: &App) -> Vec<Row> {
        let (agents, key) = (self.agents.read(cx), &agent.key);
        let (chosen, accepted) = (agents.provider(key), agents.accepted(key));
        let in_variables = agents.is_in_variables(key);
        let Some(kept) = &self.providers.list.kept else {
            return Vec::new();
        };
        let mut rows = vec![Row {
            id: None,
            name: "Its own sign-in".into(),
            is_on: chosen.is_none(),
            words: vec!["A subscription, if you are signed in with one.".into()],
            can_be_chosen: true,
            wrong: None,
        }];
        let gone = chosen.filter(|id| !kept.iter().any(|it| it.0 == *id));
        let gone = gone.map(|id| (id.to_owned(), Err("It was removed".into())));
        for (id, its) in kept.iter().chain(&gone) {
            let is_on = chosen == Some(id);
            let (name, given) = match its {
                Ok(provider) => (
                    shown_name(&provider.name),
                    given_as(provider, in_variables).ok(),
                ),
                Err(_) if is_on => ("A key that cannot be used".into(), None),
                Err(_) => continue,
            };
            let read = its.as_ref().map_err(Clone::clone);
            let offered = read.and_then(|it| offered(it, in_variables).map_err(Into::into));
            let why = match &offered {
                Err(why) => Some(format!("{why}.")),
                Ok(_) => {
                    let why = its.as_ref().ok().and_then(|it| agents.takes_not(key, it));
                    why.map(|it| format!("{it}."))
                }
            };
            let wrong = match (&why, &offered) {
                (None, Ok(now)) => not_accepted(accepted, now).map(|it| format!("{it} {AGAIN}")),
                _ => Some("New chats do not start: each says why.".into()),
            };
            let takes = agents.takes_providers(key);
            let model = its.as_ref().ok().and_then(|it| it.model.as_deref());
            let model = model.filter(|_| in_variables);
            let model = model.map_or(String::new(), |it| format!(", with the model {it}"));
            let at = given.map(|(ways, _)| {
                // The one that it is given. If that is not known, or is none, all there are.
                let first = takes
                    .as_ref()
                    .and_then(|all| ways.iter().find(|it| all.contains(&it.0)));
                let ways = first.map_or_else(|| ways.clone(), |it| vec![*it]);
                let ways = ways.iter().map(|(kind, address)| {
                    let kind = kind.name();
                    format!("{kind}, at {}", harmless(address))
                });
                let ways = ways.collect::<Vec<_>>().join("; or ");
                let pays = match its.as_ref().is_ok_and(|it| it.key.is_none()) {
                    true => {
                        "It has no key: nothing is paid here, but what answers there can send it on"
                    }
                    false => "Whoever owns the key pays for each use",
                };
                format!("{ways}{model}. {pays}.")
            });
            rows.push(Row {
                id: Some(id.clone()),
                name,
                is_on,
                can_be_chosen: why.is_none(),
                words: at.into_iter().chain(why).collect(),
                wrong: wrong.filter(|_| is_on),
            });
        }
        if rows.len() == 1 {
            rows.clear();
        }
        rows
    }

    fn render_payer(
        &mut self,
        at: usize,
        row: Row,
        has_keyboard: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let is_chosen = has_keyboard && at == self.payer.chosen;
        let place = is_chosen.then(|| self.put_in_page(false, |it| &mut it.payer.to_place, cx));
        let has_box = row.is_on || row.can_be_chosen;
        let (mark, state) = match (row.is_on, has_box) {
            (true, _) => ("\u{2713}", "on"),
            (false, true) => ("", "off"),
            (false, false) => ("", "none"),
        };
        let wrong = row.wrong.map(|it| {
            div()
                .debug_selector(|| "agents-payer-wrong".into())
                .w_full()
                .pl(px(22.0))
                .text_color(xm_theme::colors(cx).notification_warning)
                .child(it)
        });
        // Under the name, beside the box.
        let words = row.words.into_iter();
        let words: Vec<_> = words
            .map(|it| small(cx).w_full().pl(px(22.0)).child(it))
            .collect();
        let head = div().flex().items_center().gap_2();
        let head = head.when(!has_box, |it| it.pl(px(22.0)));
        let head = head.children(has_box.then(|| check_box(mark, cx)));
        let id = row.id;
        xm_theme::popup_row(is_chosen, cx)
            .id(("agents-payer", at))
            .debug_selector(move || format!("agents-payer-{at}-{state}"))
            .relative()
            .flex_none()
            .flex_col()
            .items_start()
            .whitespace_normal()
            .when(!has_box, |it| it.cursor_default())
            .py_1()
            .children(place.flatten())
            .child(head.child(row.name))
            .children(words)
            .children(wrong)
            .on_click(cx.listener(move |this: &mut Self, _, window, cx| {
                this.payer.chosen = at;
                this.payer.focus.focus(window);
                this.choose_payer(id.clone(), cx);
                cx.notify();
            }))
    }

    pub(super) fn render_payers(
        &mut self,
        agent: &DeclaredAgent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let (key, name) = (&agent.key, shown_name(&agent.name));
        let has_none = self.providers.list.kept.as_ref()?.is_empty();
        let agents = self.agents.read(cx);
        let (is_chosen, takes) = (agents.provider(key).is_some(), agents.takes_providers(key));
        let (is_known, takes_none) = (takes.is_some(), takes.is_some_and(|it| it.is_empty()));
        let variables = agents.provider_variables(key).map(|its| {
            format!(
                "What you choose from Model Providers {name} gets in variables: {}. What you gave \
                 these yourself, on this page or in the shell, does not count in such a chat. With \
                 its own sign-in it does, so a key of yours in them may be what pays. Whether {name} \
                 uses what it gets xmide cannot see.",
                its.names().join(", ")
            )
        });
        let variables = variables.map(|it| line("agents-payer-variables", it, cx));
        let rows = self.payers(agent, cx);
        let nothing = match takes_none {
            true if is_chosen => None,
            true => Some(format!("{name} says that it takes no key from xmide.")),
            false => rows
                .is_empty()
                .then(|| "Its own sign-in. You have no key that it could use.".into()),
        };
        let all = button("agents-payer-all", "Model Providers", cx).on_click(
            cx.listener(|this, _, window, cx| this.open_list::<KeptProviders>(window, cx)),
        );
        let all = div().flex().child(all);
        let has_keyboard = self.payer.focus.is_focused(window);
        if let Some(nothing) = nothing {
            if has_keyboard {
                let search = self.query.focus_handle(cx);
                window.defer(cx, move |window, _| search.focus(window));
            }
            // Of no use to somebody without a key.
            let line = (!takes_none || !has_none).then(|| line("agents-payer-none", nothing, cx));
            return line.map(|it| section("Who Pays", "", cx).child(it).child(all));
        }
        let not_known = (!is_known).then(|| {
            let text = format!(
                "Not every agent takes a key from xmide, nor one of each kind. xmide knows what \
                 {name} takes once it has run."
            );
            line("agents-payer-not-known", text, cx)
        });
        let copied = is_chosen.then(|| {
            let text = "An agent that you duplicate from it has the same key chosen, and you are \
                        asked for it apart.";
            line("agents-payer-copied", text.into(), cx)
        });
        let problem = self.payer.problem.as_ref().filter(|it| it.0 == *key);
        let problem = problem.map(|(_, why)| {
            div()
                .debug_selector(|| "agents-payer-problem".into())
                .text_color(xm_theme::colors(cx).notification_error)
                .child(format!("Not chosen: {why}."))
        });
        let what = format!(
            "How new chats with {name} are paid. A chat that runs keeps what it started with, a key \
             too, until it ends. A past chat is opened with what paid it, also with a key that is \
             not chosen here any more: remove that in Model Providers if it is not to pay again."
        );
        let page = section("Who Pays", what, cx).debug_selector(|| "agents-payer".into());
        let rows: Vec<_> = rows
            .into_iter()
            .enumerate()
            .map(|(at, row)| self.render_payer(at, row, has_keyboard, cx))
            .collect();
        let rows = column(0.0)
            .track_focus(&self.payer.focus)
            .on_key_down(cx.listener(Self::payer_key))
            .children(rows);
        Some(
            page.child(rows)
                .children(problem)
                .children(not_known)
                .children(variables)
                .children(copied)
                .child(all),
        )
    }
}

fn line(selector: &'static str, text: String, cx: &App) -> Div {
    small(cx)
        .debug_selector(move || selector.into())
        .child(text)
}

#[cfg(all(test, unix))]
mod tests;
