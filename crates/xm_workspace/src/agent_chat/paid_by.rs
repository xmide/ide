//! What the agent of a chat is paid by: the account that it has itself, or a provider of models that
//! the user chose for it, with a key that is paid by use (decision-150).
//!
//! The key is read from the keychain before the agent is started, and the agent has it before it
//! counts as ready (`xm_agents::Provider`). If that cannot be, there is no session, and the chat says
//! why. Nothing here goes from one to the other by itself. Whatever starts an agent for a chat comes
//! through [`AgentChat::run`], which starts none without the key that it is to have.
//!
//! The file and the keychain are read on other threads, as for connectors (`connectors.rs`).

use std::fmt;

use futures::FutureExt;
use gpui::{AppContext, AsyncApp, Context, WeakEntity};
use xm_agents::{AUTH_REQUIRED, Failure, KeyHeader, Provider, ProviderKind, ResponseError};
use xm_project::{ApiKind, KeptProviders, KeySent, ModelProvider};

use super::connectors::{PATIENCE, check_secret, read_secret};
use super::{AgentChat, Chat, Problem};
use crate::agents::shown_name;
use crate::secrets::{SecretError, SecretOwner};
use crate::shown_folder::folder_name;
use crate::{AgentTrust, Agents, SessionStore};

/// What the key of a provider is called in the keychain.
pub(crate) const KEY_SECRET: &str = "key";

/// Whose the key of the provider `id` is.
pub(crate) fn key_owner(id: &str) -> SecretOwner {
    SecretOwner {
        kind: "provider",
        id: id.to_owned(),
    }
}

#[derive(Default)]
pub(super) enum PaidBy {
    /// The agent's own account, as no provider is chosen for it.
    #[default]
    Account,
    Key(Key),
}

/// The key of a provider, without its value.
pub(super) struct Key {
    /// Of the provider.
    pub id: String,
    /// What the user calls that, once its file was read.
    name: Option<String>,
    /// Whether the keychain takes long to give it.
    is_waited_for: bool,
}

/// Why an agent does not get a key. Nothing here is secret.
#[derive(Debug, PartialEq, Eq)]
enum NoKey {
    /// Its file, for the reason that is there with its path.
    File(String),
    /// No agent can be given one like this: what is wrong with it.
    Provider(String),
    Secret(SecretError),
    NoAnswer,
    /// The user changed it, or chose another, while the keychain was asked.
    Changed,
}

impl fmt::Display for NoKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(why) | Self::Provider(why) => write!(f, "{why}."),
            Self::Secret(why) => write!(f, "{why}"),
            Self::NoAnswer => write!(f, "The system's keychain did not answer."),
            Self::Changed => write!(f, "It was changed or removed meanwhile."),
        }
    }
}

/// The only address of `provider` that an agent takes, as the protocol names it. The older interface
/// of `OpenAI` is for none.
fn way(provider: &ModelProvider) -> Result<(ProviderKind, &str), NoKey> {
    let ways = provider.ways.iter().filter_map(|(kind, address)| {
        let kind = match kind {
            ApiKind::Anthropic => ProviderKind::Anthropic,
            ApiKind::OpenaiResponses => ProviderKind::OpenAi,
            ApiKind::OpenaiChat => return None,
        };
        Some((kind, address.as_str()))
    });
    match ways.collect::<Vec<_>>()[..] {
        [way] => Ok(way),
        [] => Err("It has no address of a kind that agents take"),
        _ => Err("It has several addresses, and xmide cannot choose one yet"),
    }
    .map_err(|why| NoKey::Provider(why.into()))
}

/// Reads the provider `id` and its key. Tells `chat`, the one with this number, what it is called
/// and that the keychain is waited for.
async fn read(
    kept: KeptProviders,
    id: String,
    chat: (&WeakEntity<AgentChat>, u64),
    cx: &mut AsyncApp,
) -> Result<Provider, NoKey> {
    let owner = key_owner(&id);
    let look = move || {
        // Before it is read: if it is written after this it is seen to be another.
        let written = kept.written(&id);
        (kept.read(&id), written)
    };
    let tell = |cx: &mut AsyncApp, change: &dyn Fn(&mut Key)| {
        let (this, number) = chat;
        let _ = this.update(cx, |this, cx| {
            let paid_by = this.chat_mut(number).map(|it| &mut it.paid_by);
            if let Some(PaidBy::Key(key)) = paid_by {
                change(key);
                cx.notify();
            }
        });
    };
    let first = look.clone();
    let looked = cx.background_spawn(async move { first() }).await;
    let provider = looked.0.as_ref();
    let provider = provider.map_err(|why| NoKey::File(why.clone()))?;
    tell(cx, &|it| it.name = Some(provider.name.clone()));
    let (kind, address) = way(provider)?;
    let header = match provider.key {
        Some(KeySent::XApiKey) => KeyHeader::ApiKey,
        Some(KeySent::Bearer) => KeyHeader::Bearer,
        None => {
            let none = "It has no key, and xmide cannot give an agent one like that yet";
            return Err(NoKey::Provider(none.into()));
        }
    };
    let late = cx.background_executor().timer(PATIENCE).shared();
    let is_waiting = |cx: &mut AsyncApp| tell(cx, &|it| it.is_waited_for = true);
    let secret = read_secret(&owner, KEY_SECRET, &late, is_waiting, cx).await;
    tell(cx, &|it| it.is_waited_for = false);
    let secret = secret.ok_or(NoKey::NoAnswer)?.map_err(NoKey::Secret)?;
    // The user had time to change it, and the key can be for the address that it has now.
    let now = cx.background_spawn(async move { look() }).await;
    if now != looked {
        return Err(NoKey::Changed);
    }
    let wrong =
        |why: String| NoKey::Provider(format!("What the system's keychain has is wrong: {why}"));
    check_secret("the key", &secret, false).map_err(wrong)?;
    Provider::new(kind, address, header, secret.expose()).map_err(wrong)
}

impl Chat {
    fn key(&self) -> Option<&Key> {
        match &self.paid_by {
            PaidBy::Key(key) => Some(key),
            PaidBy::Account => None,
        }
    }

    /// Whether it is paid by a key, and the account of the agent has nothing to do with it.
    pub fn has_key(&self) -> bool {
        self.key().is_some()
    }

    /// The key as the user calls it, if its provider could be read.
    pub(super) fn key_name(&self) -> Option<String> {
        Some(shown_name(self.key()?.name.as_deref()?))
    }

    /// What the chat says all the time of who is paid. Nothing if no key was chosen for the agent.
    pub fn paid_by(&self) -> Option<String> {
        match &self.paid_by {
            PaidBy::Account => None,
            PaidBy::Key(_) => Some(match (self.key_name(), &self.problem) {
                (Some(name), _) => format!("Key: {name}"),
                (None, Some(_)) => "Key: not known".into(),
                (None, None) => "Key: \u{2026}".into(),
            }),
        }
    }

    /// Whether the agent is not started yet, as its key is looked for.
    pub(super) fn is_key_looked_for(&self) -> bool {
        self.has_key() && self.running.is_none() && self.making.is_some()
    }

    /// That the keychain is waited for, if it takes long.
    pub(super) fn waits_for_key(&self) -> Option<String> {
        self.key().filter(|it| it.is_waited_for)?;
        Some(format!(
            "Waiting for the system's keychain, which has the key {}. It may be asking you, in a \
             window of its own. After {} minutes the chat is given up, and you can leave it with the \
             cross above.",
            self.key_name().unwrap_or_default(),
            PATIENCE.as_secs() / 60
        ))
    }

    /// That the agent refused something, if it can be for its key.
    pub(super) fn refused_with_key(&self, error: &ResponseError) -> Option<Problem> {
        let key = self.key_name().filter(|_| error.code == AUTH_REQUIRED)?;
        let text = format!(
            "{} did not go on: the key {key} may have been refused.",
            self.name
        );
        Some(Problem::said(text, &error.to_string()))
    }

    /// The same of an agent that did not start or make a session.
    pub(super) fn failed_with_key(&self, failure: &Failure) -> Option<Problem> {
        let (name, key) = (&self.name, self.key_name()?);
        let is_ready = self.running.as_ref()?.sessions.agent().details().is_some();
        match failure {
            // The error is ours, or what it answered when it was given the key.
            Failure::AgentEnded(exit) if !is_ready => {
                let text = format!("{name} was not given the key {key}, so there is no chat.");
                Some(Problem::said(text, exit.error.as_deref()?))
            }
            Failure::Refused(error) => self.refused_with_key(error),
            _ => None,
        }
    }
}

impl AgentChat {
    /// Looks for the key that the agent of the chat is to have, and starts it with that.
    pub(super) fn look_for_key(&mut self, cx: &mut Context<Self>) {
        let kept = cx.try_global::<SessionStore>();
        let kept = kept.map(|it| KeptProviders::new(&it.0));
        let workspace = self.workspace.clone();
        let Some(chat) = &mut self.chat else {
            return;
        };
        let PaidBy::Key(Key { id, .. }) = &chat.paid_by else {
            return;
        };
        let (number, folder, id) = (chat.number, chat.folder.clone(), id.clone());
        chat.making = Some(cx.spawn(async move |this, cx| {
            let read = match kept {
                Some(kept) => read(kept, id.clone(), (&this, number), cx).await,
                None => Err(NoKey::File("there is no folder of providers".into())),
            };
            // After it: the keychain may have asked the user something, for minutes.
            let looked = workspace.read_with(cx, |it, cx| it.agent_trust(&folder, cx));
            let Ok(looked) = looked else {
                return;
            };
            let is_trusted = looked.await == AgentTrust::Yes(folder.clone());
            let _ = this.update(cx, |this, cx| {
                let agents = Agents::global(cx);
                let Some(chat) = this.chat_mut(number) else {
                    return;
                };
                cx.notify();
                if !is_trusted {
                    let folder = folder_name(&folder);
                    chat.problem = Some(format!(
                        "Agents may not work in {folder} any more, so {} was not started.",
                        chat.name
                    ));
                    return;
                }
                let is_same = agents.read(cx).provider(&chat.agent) == Some(&*id);
                match read.and_then(|it| is_same.then_some(it).ok_or(NoKey::Changed)) {
                    Ok(provider) => this.run(Some(provider), cx),
                    Err(why) => chat.has_no_key(&why),
                }
            });
        }));
        cx.notify();
    }
}

impl Chat {
    fn has_no_key(&mut self, why: &NoKey) {
        let which = self.key_name().map_or(String::new(), |it| format!(" {it}"));
        self.problem = Some(format!(
            "{} was not started, as it cannot be given its key{which}. {why}",
            self.name
        ));
    }
}

impl PaidBy {
    /// What a chat is paid by with an agent that has this provider, if the user did not say it.
    pub fn of(provider: Option<&str>) -> Self {
        provider.map_or(Self::Account, |id| {
            Self::Key(Key {
                id: id.to_owned(),
                name: None,
                is_waited_for: false,
            })
        })
    }
}
