//! Choosing who pays for the chats of an agent. A key is paid by use, so it is asked about, for each
//! agent, and only a click says yes. The agent's own account comes back at once.

use gpui::{App, Context, KeyDownEvent, Window, prelude::*};
use xm_markdown::harmless;
use xm_project::{AcceptedProvider, AgentOptions, KeptProviders};
use xm_ssh::QuestionKind;

use super::super::AgentsTab;
use super::super::roles::{PLACINGS, next_row};
use crate::agent_chat::offered;
use crate::agents::shown_name;
use crate::ssh_question::{AskedBy, Words, ask_in};
use crate::{Agents, DeclaredAgent, SessionStore};

impl AgentsTab {
    /// Has the chosen agent paid by this from now on: a key only once the user said yes.
    pub(super) fn choose_payer(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.read_choice(cx);
        let agent = self.shown(cx).map(|it| it.0);
        let agent = agent.filter(|agent| {
            let mut rows = self.payers(agent, cx).into_iter();
            let row = rows.find(|it| it.id == id);
            row.is_some_and(|it| it.can_be_chosen && (!it.is_on || it.wrong.is_some()))
        });
        let Some(agent) = agent.filter(|_| !self.payer.is_asked) else {
            return;
        };
        self.payer.problem = None;
        let key = agent.key.clone();
        let choose = move |chosen: Option<(String, AcceptedProvider)>, cx: &mut App| {
            let change = |_: &DeclaredAgent, options: &mut AgentOptions| {
                (options.provider, options.accepted) = chosen.unzip();
                Ok(())
            };
            Agents::global(cx).update(cx, |it, cx| it.change_options(&key, change, cx))
        };
        let Some(id) = id else {
            let chosen = choose(None, cx);
            self.payer.problem = chosen.err().map(|why| (agent.key, why));
            return cx.notify();
        };
        let Some(sessions) = cx.try_global::<SessionStore>() else {
            return;
        };
        let kept = KeptProviders::new(&sessions.0);
        self.payer.is_asked = true;
        let workspace = self.workspace.clone();
        cx.spawn(async move |this, cx| {
            let its = id.clone();
            // As it is now, and not when the page read it.
            let its = cx.background_spawn(async move {
                let provider = kept.read(&its)?;
                Ok((offered(&provider)?, provider.name))
            });
            let chosen = match its.await {
                Ok((offered, key)) => {
                    let words = in_words(&agent, &key, &offered);
                    let buttons = ["Do Not Use It", "Use This Key"];
                    let kind = QuestionKind::YesOrNo;
                    let asked = cx.update(|cx| {
                        let workspace = workspace.upgrade()?;
                        Some(ask_in(&workspace, words, kind, buttons, AskedBy::Xmide, cx))
                    });
                    let answer = match asked {
                        Ok(Some(answer)) => answer.recv().await.ok().flatten(),
                        _ => None,
                    };
                    // Also if the tab was closed meanwhile.
                    let yes = answer.filter(|it| it == "yes").map(|_| (id, offered));
                    let chosen = yes.map(|it| cx.update(|cx| choose(Some(it), cx)));
                    chosen.and_then(Result::ok).unwrap_or(Ok(()))
                }
                Err(why) => Err(why),
            };
            let _ = this.update(cx, |this, cx| {
                this.payer.is_asked = false;
                this.payer.problem = chosen.err().map(|why| (agent.key, why));
                this.read_kept::<KeptProviders>(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The keyboard comes from what is over them, if there is something to choose.
    pub(in super::super) fn go_to_payers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let agent = self.shown(cx).map(|it| it.0);
        if agent.is_some_and(|it| !self.payers(&it, cx).is_empty()) {
            (self.payer.chosen, self.payer.to_place) = (0, PLACINGS);
            self.payer.focus.focus(window);
            cx.notify();
        }
    }

    pub(super) fn payer_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let agent = self.shown(cx).map(|it| it.0);
        let rows = agent.map_or(Vec::new(), |it| self.payers(&it, cx));
        let at = self.payer.chosen.min(rows.len().saturating_sub(1));
        let forward = match event.keystroke.key.as_str() {
            "down" => true,
            "up" => false,
            // One that is held down was meant for something else.
            "enter" | "space" if !event.is_held => {
                if let Some(row) = rows.into_iter().nth(at) {
                    self.choose_payer(row.id, cx);
                }
                return;
            }
            _ => return,
        };
        match next_row(rows.len(), at, forward, |_| true) {
            Some(next) => (self.payer.chosen, self.payer.to_place) = (next, PLACINGS),
            None if !forward => self.leave_payers(window, cx),
            None => {}
        }
        cx.notify();
    }
}

/// The question whether the key may be used.
pub(super) fn in_words(agent: &DeclaredAgent, key: &str, offered: &AcceptedProvider) -> Words {
    let name = shown_name(&agent.name);
    let key = shown_name(key);
    let text = format!(
        "New chats with {name} use the key {key} at {}. Whoever owns the key pays for each \
         use.\n\nYour subscription is not used in them. {name} and all it runs can read the key.",
        harmless(&offered.address)
    );
    Words {
        title: "Pay the chats of this agent with a key?".into(),
        folder: None,
        // It costs money: not the answer that is expected.
        is_for_good: true,
        text: text.into(),
    }
}
