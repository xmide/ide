//! Who pays for the chats of the chosen agent, in the Agents tab under its sign-in: its own account,
//! or the key of a provider of models (decision-150), one of them.
//!
//! What the user said yes to is kept with the choice: the address, and which key it was, by a mark in
//! the file of the provider that is another with each. Once either is another the agent gets no key
//! until they say yes again (`agent_chat/paid_by.rs`).
//!
//! An agent says which kinds it takes only while it runs. Those it does not take have the reason in
//! the place of the box.

use gpui::{App, Context, Div, div, prelude::*, px};
use xm_agents::ProviderKind;
use xm_markdown::harmless;
use xm_project::KeptProviders;

use super::{AgentsTab, button, column, section, small};
use crate::DeclaredAgent;
use crate::agent_chat::{CHANGED, NOT_YET, given_as, offered};
use crate::agents::shown_name;
use crate::go_to_file::check_box;

const AGAIN: &str = "New chats do not start until you choose it again.";

/// A line of the page.
struct Row {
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
        let Some(kept) = &self.providers.list.kept else {
            return Vec::new();
        };
        let mut rows = vec![Row {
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
                Ok(provider) => (shown_name(&provider.name), given_as(provider).ok()),
                Err(_) if is_on => ("A key that cannot be used".into(), None),
                Err(_) => continue,
            };
            let read = its.as_ref().map_err(Clone::clone);
            let offered = read.and_then(|it| offered(it).map_err(Into::into));
            let is_taken = |it: &(ProviderKind, _, _)| {
                let kinds = agents.takes_providers(key);
                kinds.is_none_or(|all| all.contains(&it.0))
            };
            let why = match &offered {
                Err(why) => Some(format!("{why}.")),
                Ok(_) if given.as_ref().is_some_and(is_taken) => None,
                Ok(_) => Some("The agent says that it takes no key of this kind.".into()),
            };
            let wrong = match (&why, accepted) {
                (Some(_), _) => Some("New chats do not start: each says why.".into()),
                (None, None) => Some(format!("{NOT_YET} {AGAIN}")),
                (None, was) if was != offered.as_ref().ok() => Some(format!("{CHANGED} {AGAIN}")),
                _ => None,
            };
            let at = given.map(|(kind, address, _)| {
                let kind = kind.name();
                let address = harmless(address);
                format!("{kind}, at {address}. Whoever owns the key pays for each use.")
            });
            rows.push(Row {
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
        &self,
        at: usize,
        row: Row,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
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
        xm_theme::popup_row(false, cx)
            .id(("agents-payer", at))
            .debug_selector(move || format!("agents-payer-{at}-{state}"))
            .flex_none()
            .flex_col()
            .items_start()
            .whitespace_normal()
            .cursor_default()
            .py_1()
            .child(head.child(row.name))
            .children(words)
            .children(wrong)
    }

    pub(super) fn render_payers(
        &self,
        agent: &DeclaredAgent,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let (key, name) = (&agent.key, shown_name(&agent.name));
        let has_none = self.providers.list.kept.as_ref()?.is_empty();
        let agents = self.agents.read(cx);
        let (is_chosen, takes) = (agents.provider(key).is_some(), agents.takes_providers(key));
        let (is_known, takes_none) = (takes.is_some(), takes.is_some_and(<[_]>::is_empty));
        let rows = self.payers(agent, cx);
        let nothing = match takes_none {
            true if is_chosen => None,
            true => Some(format!("{name} says that it takes no key from xmide.")),
            false => rows.is_empty().then(|| {
                "Its own sign-in. You have no key of Anthropic or OpenAI that it could use.".into()
            }),
        };
        let all = button("agents-payer-all", "Model Providers", cx).on_click(
            cx.listener(|this, _, window, cx| this.open_list::<KeptProviders>(window, cx)),
        );
        let all = div().flex().child(all);
        if let Some(nothing) = nothing {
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
        let what = format!(
            "How new chats with {name} are paid. A chat that runs keeps what it started with, a key \
             too, until it ends."
        );
        let page = section("Who Pays", what, cx).debug_selector(|| "agents-payer".into());
        let rows: Vec<_> = rows
            .into_iter()
            .enumerate()
            .map(|(at, row)| self.render_payer(at, row, cx))
            .collect();
        let rows = column(0.0).children(rows);
        Some(
            page.child(rows)
                .children(not_known)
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
