//! Choosing who pays for the chats of an agent. A key is paid by use, so it is asked about, for each
//! agent, and only a click says yes. The agent's own account comes back at once.

use gpui::{App, Context, KeyDownEvent, Task, WeakEntity, Window, prelude::*};
use xm_markdown::harmless;
use xm_project::{AcceptedProvider, AgentOptions, ApiKind, KeptProviders};
use xm_ssh::QuestionKind;

use super::super::AgentsTab;
use super::super::roles::{PLACINGS, next_row};
use crate::agent_chat::{OR, offered};
use crate::agents::shown_name;
use crate::agents_tab::providers::{host_of, official};
use crate::ssh_question::{AskedBy, Words, ask_in};
use crate::{Agents, DeclaredAgent, SessionStore, Workspace};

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
                options.use_provider(chosen);
                Ok(())
            };
            Agents::global(cx).update(cx, |it, cx| it.change_options(&key, change, cx))
        };
        let Some(id) = id else {
            let chosen = choose(None, cx);
            self.payer.problem = chosen.err().map(|why| (agent.key, why));
            return cx.notify();
        };
        self.payer.is_asked = true;
        let asked = ask_for_key(&agent, id.clone(), false, self.workspace.clone(), cx);
        cx.spawn(async move |this, cx| {
            let chosen = match asked.await {
                // Also if the tab was closed meanwhile.
                Ok(Some(offered)) => {
                    let chosen = cx.update(|cx| choose(Some((id, offered)), cx));
                    chosen.unwrap_or(Ok(()))
                }
                Ok(None) => Ok(()),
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

/// Asks the user whether `agent` may use the key of the provider `id`, for one chat or for all. Gives
/// back what they said yes to, if they did.
///
/// # Errors
/// Why it cannot be used, for the user.
pub(crate) fn ask_for_key(
    agent: &DeclaredAgent,
    id: String,
    is_for_one: bool,
    workspace: WeakEntity<Workspace>,
    cx: &App,
) -> Task<Result<Option<AcceptedProvider>, String>> {
    let kept = cx.try_global::<SessionStore>();
    let Some(kept) = kept.map(|it| KeptProviders::new(&it.0)) else {
        return Task::ready(Ok(None));
    };
    let in_variables = Agents::takes_in_variables(&agent.key, cx);
    let agent = shown_name(&agent.name);
    cx.spawn(async move |cx| {
        // As it is now, and not when it was read to be shown.
        let its = cx.background_spawn(async move {
            let provider = kept.read(&id)?;
            Ok::<_, String>((
                offered(&provider, in_variables)?,
                provider.name,
                provider.key.is_some(),
            ))
        });
        let (offered, key, has_key) = its.await?;
        let (words, yes) = match has_key {
            true => (
                in_words(&agent, &key, &offered, is_for_one, in_variables),
                "Use This Key",
            ),
            false => (
                without_key_in_words(&agent, &key, &offered, is_for_one),
                "Use It",
            ),
        };
        let buttons = ["Do Not Use It", yes];
        let kind = QuestionKind::YesOrNo;
        let asked = cx.update(|cx| {
            let workspace = workspace.upgrade()?;
            Some(ask_in(&workspace, words, kind, buttons, AskedBy::Xmide, cx))
        });
        let answer = match asked {
            Ok(Some(answer)) => answer.recv().await.ok().flatten(),
            _ => None,
        };
        Ok(answer.filter(|it| it == "yes").map(|_| offered))
    })
}

/// The question whether a provider on this computer may be used, which has no key.
pub(super) fn without_key_in_words(
    name: &str,
    provider: &str,
    offered: &AcceptedProvider,
    is_for_one: bool,
) -> Words {
    let (uses, in_it) = match is_for_one {
        true => (format!("Your next chat with {name} uses"), "it"),
        false => (format!("New chats with {name} use"), "them"),
    };
    let text = format!(
        "{uses} the provider {} at {}, on this computer. It has no key.\n\nAny program here can answer \
         there, and send on what you and the agent write: xmide does not know which one does, nor \
         whether {name} works with it as it is told. Your subscription is not to be used in {in_it}.",
        shown_name(provider),
        harmless(&offered.address)
    );
    Words {
        title: "Use a provider on this computer?".into(),
        folder: None,
        is_for_good: true,
        text: text.into(),
    }
}

/// The question whether the key may be used.
pub(super) fn in_words(
    name: &str,
    key: &str,
    offered: &AcceptedProvider,
    is_for_one: bool,
    in_variables: bool,
) -> Words {
    let (title, uses, in_it, not_asked) = match is_for_one {
        true => (
            "Pay this chat with a key?",
            format!("Your next chat with {name} uses"),
            "it",
            " You are not asked again for this key when you choose it for a chat with this agent.",
        ),
        false => (
            "Pay the chats of this agent with a key?",
            format!("New chats with {name} use"),
            "them",
            "",
        ),
    };
    // Nobody else says that it does: it is not asked, as others are.
    let (used, not_seen) = match in_variables {
        true => (
            "to be used",
            format!(
                " It gets the key in a variable, which every program that it starts gets too. xmide \
             cannot see whether {name} uses the key as it is told: its own settings, or those of a \
             project, may have it go elsewhere."
            ),
        ),
        false => ("used", String::new()),
    };
    let services = [ApiKind::Anthropic, ApiKind::OpenaiResponses].map(|it| official(it).1);
    let hosts = offered.address.split(OR).filter_map(host_of);
    let hosts: Vec<_> = hosts.map(|it| services.contains(&&*it)).collect();
    let whose = match &hosts[..] {
        all if all.iter().all(|it| *it) => "",
        [_] => {
            " This is not the address of Anthropic or OpenAI: whoever answers there gets the key, and all \
             that you and the agent write."
        }
        _ => {
            " Not all of these are of Anthropic or OpenAI: whoever answers where the agent goes gets the \
             key, and all that you and the agent write."
        }
    };
    let text = format!(
        "{uses} the key {} at {}. Whoever owns the key pays for each use.{whose}\n\nYour \
         subscription is not {used} in {in_it}. {name} and all it runs can read the key.{not_seen}{not_asked}",
        shown_name(key),
        harmless(&offered.address)
    );
    Words {
        title: title.into(),
        folder: None,
        // It costs money: not the answer that is expected.
        is_for_good: true,
        text: text.into(),
    }
}
