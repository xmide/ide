//! What the agent of a chat is paid by: the account that it has itself, or a provider of models that
//! the user chose for it, with a key that is paid by use (decision-150).
//!
//! The key is read from the keychain before the agent is started, and the agent has it before it
//! counts as ready (`xm_agents::Provider`). If that cannot be, there is no session: the chat says why,
//! and the user tries again or takes the agent's own sign-in, for that chat alone. Nothing here goes
//! from one to the other by itself. Whatever starts an agent for a chat comes through
//! [`AgentChat::run`], which starts none without the key that it is to have.
//!
//! The file and the keychain are read on other threads, as for connectors (`connectors.rs`).

use std::fmt;

use futures::FutureExt;
use gpui::{AppContext, AsyncApp, Context, WeakEntity};
use serde_json::json;
use xm_agents::{
    AUTH_REQUIRED, Failure, KeyHeader, Provider, ProviderKind, ResponseError, Session,
};
use xm_project::{AcceptedProvider, ApiKind, KeptProviders, KeySent, ModelProvider, Payer};

use super::connectors::{PATIENCE, check_secret, read_secret};
use super::{AgentChat, Aim, Chat, ChatState, Problem};
use crate::agents::shown_name;
use crate::secrets::{SavedFor, Secret, SecretError, SecretOwner};
use crate::shown_folder::folder_name;
use crate::{AgentKey, AgentTrust, Agents, SessionStore};

/// What the key of a provider is called in the keychain.
pub(crate) const KEY_SECRET: &str = "key";

/// What an agent is given as the key of a provider on this computer that has none: with nothing it may
/// send its own login there.
const NO_KEY: &str = "no-key-is-needed-here";

pub(crate) const NO_KEY_AND_FAR: &str =
    "It has no key, and only an address on this computer can be without";

/// Whose the key of the provider `id` is.
pub(crate) fn key_owner(id: &str) -> SecretOwner {
    SecretOwner {
        kind: "provider",
        id: id.to_owned(),
    }
}

/// What the key of `provider` was saved for: its addresses, each with its kind, and the mark that it
/// got then. So neither another address nor a file from before gets it. One without a key has nothing
/// that an address could be right or wrong for.
pub(crate) fn key_saved_for(provider: &ModelProvider) -> SavedFor {
    let ways = provider.key.map(|_| &provider.ways);
    SavedFor::new(json!({"mark": provider.key_saved, "ways": ways}))
}

#[derive(Default)]
pub(super) enum PaidBy {
    /// The agent's own account, as no provider is chosen for it.
    #[default]
    Account,
    /// The same though one is chosen: the user said so, for this chat.
    AccountHere,
    /// Of the provider that is chosen for the agent, or for this chat alone.
    Key(Key),
}

/// The key of a provider, without its value.
pub(super) struct Key {
    /// Of the provider.
    pub id: String,
    /// It is for this chat, whatever is chosen for its agent.
    is_here: bool,
    /// What the user calls that and its address, once its file was read.
    name: Option<String>,
    address: String,
    /// The agent is given it in variables, and says nothing of it.
    is_unseen: bool,
    /// It has none, as it is on this computer.
    is_without: bool,
    /// Whether the keychain takes long to give it.
    is_waited_for: bool,
    /// Whether it could not be given, so that no agent was started.
    is_missing: bool,
}

/// Why an agent does not get a key. Nothing here is secret.
#[derive(Debug, PartialEq, Eq)]
enum NoKey {
    Removed,
    /// Its key is being changed, or a save of it did not end.
    HalfSaved,
    /// Its file, for the reason that is there with its path.
    File(String),
    /// No agent can be given one like this: what is wrong with it.
    Provider(String),
    /// The user did not say yes to it as it is now, with what is another ([`not_accepted`]).
    NotAccepted(&'static str),
    Secret(SecretError),
    NoAnswer,
    /// The user changed it, or chose another, while the keychain was asked.
    Changed,
}

impl fmt::Display for NoKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Removed => write!(f, "It was removed: see Model Providers in the Agents tab."),
            Self::HalfSaved => f.write_str(
                "It is being saved, or a save of it did not end: see Model Providers in the Agents \
                 tab.",
            ),
            Self::File(why) | Self::Provider(why) => write!(f, "{why}."),
            Self::NotAccepted(why) => {
                write!(f, "{why} See Who Pays on its page, in the Agents tab.")
            }
            Self::Secret(why) => write!(f, "{why}"),
            Self::NoAnswer => write!(f, "The system's keychain did not answer."),
            Self::Changed => write!(f, "It was changed or removed meanwhile."),
        }
    }
}

/// Of a provider that the user said yes to.
const CHANGED: &str = "Its key or its address was changed since you said yes.";
const NOT_YET: &str = "You did not say yet that this agent may use it.";
const IN_VARIABLES: &str =
    "The agent is given it in a variable by now, and you did not say yes to that yet.";

/// Why what the user said yes to does not count for this, if it does not.
pub(crate) fn not_accepted(
    was: Option<&AcceptedProvider>,
    now: &AcceptedProvider,
) -> Option<&'static str> {
    let Some(was) = was else {
        return Some(NOT_YET);
    };
    let told = AcceptedProvider {
        in_variables: true,
        ..was.clone()
    };
    match (was.allows(now), told.allows(now)) {
        (true, _) => None,
        (false, true) => Some(IN_VARIABLES),
        (false, false) => Some(CHANGED),
    }
}

/// Addresses, each with its interface.
type Ways<'a> = Vec<(ProviderKind, &'a str)>;

/// The addresses of `provider` that an agent can be given, each with its interface, and how its key is
/// sent there. It is given the first that it takes. The older interface of `OpenAI` is only for one that
/// takes it `in_variables` ([`Agents::is_in_variables`]): the protocol has no word for it.
///
/// # Errors
/// Why no agent can be given it, for the user.
pub(crate) fn given_as(
    provider: &ModelProvider,
    in_variables: bool,
) -> Result<(Ways<'_>, KeyHeader), &'static str> {
    if provider.half_saved {
        return Err(
            "It is being saved, or a save of it did not end: then type its key again, in Model \
             Providers",
        );
    }
    let header = match provider.key {
        Some(KeySent::XApiKey) => KeyHeader::ApiKey,
        Some(KeySent::Bearer) => KeyHeader::Bearer,
        // What it is given for it is no key.
        None if provider.is_on_this_computer() => KeyHeader::Bearer,
        None => return Err(NO_KEY_AND_FAR),
    };
    let ways = provider.ways.iter().filter_map(|(kind, address)| {
        let kind = match kind {
            ApiKind::Anthropic => ProviderKind::Anthropic,
            ApiKind::OpenaiResponses => ProviderKind::OpenAi,
            ApiKind::OpenaiChat if in_variables => ProviderKind::OpenAiChat,
            ApiKind::OpenaiChat => return None,
        };
        Some((kind, address.as_str()))
    });
    match ways.collect::<Vec<_>>() {
        ways if ways.is_empty() => Err("It has no address of a kind that agents take"),
        ways => Ok((ways, header)),
    }
}

/// Between the addresses of a provider that has several. No address has a space.
pub(crate) const OR: &str = " or ";

/// What the user says yes to with `provider`: where the key goes, and which one it is. Of several
/// addresses all, as which one an agent takes is known for sure only when it is given the key.
///
/// # Errors
/// As of [`given_as`].
pub(crate) fn offered(
    provider: &ModelProvider,
    in_variables: bool,
) -> Result<AcceptedProvider, &'static str> {
    given_as(provider, in_variables).map(|(ways, _)| {
        let all: Vec<_> = ways.into_iter().map(|it| it.1).collect();
        AcceptedProvider {
            address: all.join(OR),
            key_saved: provider.key_saved.clone(),
            // Of one without a key the same is said however it is given.
            in_variables: in_variables && provider.key.is_some(),
        }
    })
}

/// Reads the provider `id` and its key, if it is what the user `accepted`. Tells `chat`, the one with
/// this number, what it is called and that the keychain is waited for.
async fn read(
    kept: KeptProviders,
    id: String,
    accepted: Option<AcceptedProvider>,
    in_variables: bool,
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
    let provider = match &looked {
        (Ok(provider), _) => provider,
        (Err(_), None) => return Err(NoKey::Removed),
        (Err(why), _) => return Err(NoKey::File(why.clone())),
    };
    tell(cx, &|it| {
        it.name = Some(provider.name.clone());
        it.is_unseen = in_variables;
        it.is_without = provider.key.is_none();
    });
    if provider.half_saved {
        return Err(NoKey::HalfSaved);
    }
    let unfit = |why: &str| NoKey::Provider(why.into());
    let (ways, header) = given_as(provider, in_variables).map_err(unfit)?;
    let now = offered(provider, in_variables).map_err(unfit)?;
    tell(cx, &|it| it.address = now.address.clone());
    if let Some(why) = not_accepted(accepted.as_ref(), &now) {
        return Err(NoKey::NotAccepted(why));
    }
    let secret = match provider.key {
        None => Secret::new(NO_KEY.into()),
        Some(_) => {
            let late = cx.background_executor().timer(PATIENCE).shared();
            let is_waiting = |cx: &mut AsyncApp| tell(cx, &|it| it.is_waited_for = true);
            let saved_for = key_saved_for(provider);
            let secret = read_secret(&owner, KEY_SECRET, &saved_for, &late, is_waiting, cx).await;
            tell(cx, &|it| it.is_waited_for = false);
            secret.ok_or(NoKey::NoAnswer)?.map_err(NoKey::Secret)?
        }
    };
    // The user had time to change it, and the key can be for the address that it has now.
    let now = cx.background_spawn(async move { look() }).await;
    if now != looked {
        return Err(NoKey::Changed);
    }
    let wrong =
        |why: String| NoKey::Provider(format!("What the system's keychain has is wrong: {why}"));
    check_secret("the key", &secret, false).map_err(wrong)?;
    let mut ways = ways.into_iter();
    let (kind, address) = ways.next().ok_or(NoKey::Changed)?;
    let first = Provider::new(kind, address, header, secret.expose());
    ways.try_fold(first.map_err(wrong)?, |all, (kind, address)| {
        all.with(kind, address)
    })
    .map(|it| it.with_model(provider.model.clone()))
    .map_err(wrong)
}

/// Whether `key` can be given to an agent for all addresses of `provider`.
///
/// # Errors
/// Why not, without the key.
pub(crate) fn check_key(provider: &ModelProvider, key: &Secret) -> Result<(), String> {
    check_secret("the key", key, false)?;
    // A short one is a word that a server on this computer does not look at.
    let is_in = |it: &String| key.expose().len() > 11 && it.contains(key.expose());
    if provider.ways.values().any(is_in) {
        return Err("the key is in its address, for all to read: it is given apart".into());
    }
    // Which kind and header it is makes no difference for what can be one.
    let (kind, header) = (ProviderKind::Anthropic, KeyHeader::Bearer);
    let check = |it: &String| Provider::new(kind, it, header, key.expose()).map(drop);
    provider.ways.values().try_for_each(check)
}

impl Chat {
    fn key(&self) -> Option<&Key> {
        match &self.paid_by {
            PaidBy::Key(key) => Some(key),
            PaidBy::Account | PaidBy::AccountHere => None,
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

    /// The same in a sentence.
    pub(super) fn key_in_words(&self) -> Option<String> {
        let what = match self.key()?.is_without {
            true => "provider",
            false => "key",
        };
        Some(format!("the {what} {}", self.key_name()?))
    }

    /// Whose quota it is that is used up, as far as that is known.
    pub(super) fn whose_quota(&self) -> String {
        match (
            self.key_in_words(),
            self.key().is_some_and(|it| it.is_unseen),
        ) {
            (Some(key), false) => key,
            (Some(key), true) => format!("{key} or of its own account"),
            (None, _) => "your account".into(),
        }
    }

    /// Where what is said in it goes, if that is not the account of the agent.
    pub(super) fn payer(&self) -> Option<Payer> {
        let key = self.key()?;
        Some(Payer {
            provider: key.id.clone(),
            address: key.address.clone(),
        })
    }

    /// What the chat says all the time of who is paid. Nothing if no key was chosen for the agent.
    pub fn paid_by(&self) -> Option<String> {
        match &self.paid_by {
            PaidBy::Account => None,
            PaidBy::AccountHere => Some("Its own sign-in, for this chat".into()),
            PaidBy::Key(key) => Some(match (self.key_name(), &self.problem) {
                // That it uses it nobody says.
                (Some(_), _) if key.is_unseen && self.running.is_some() => {
                    format!("Given {}", self.key_in_words()?)
                }
                (Some(name), _) if key.is_without => format!("Provider: {name}"),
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
        let key = self
            .key_in_words()
            .filter(|_| error.code == AUTH_REQUIRED)?;
        let text = format!("{} did not go on: {key} may have been refused.", self.name);
        Some(Problem::said(text, &error.to_string()))
    }

    /// The same of an agent that did not start or make a session.
    pub(super) fn failed_with_key(&self, failure: &Failure) -> Option<Problem> {
        let (name, key) = (&self.name, self.key_in_words()?);
        let is_ready = self.running.as_ref()?.sessions.agent().details().is_some();
        match failure {
            // The error is ours, or what it answered when it was given the key.
            Failure::AgentEnded(exit) if !is_ready => {
                let what = match self.key()?.is_unseen {
                    true => "did not start with",
                    false => "was not given",
                };
                let text = format!("{name} {what} {key}, so there is no chat.");
                Some(Problem::said(text, exit.error.as_deref()?))
            }
            Failure::Refused(error) => self.refused_with_key(error),
            _ => None,
        }
    }

    /// Whether the chat came to nothing in a way that may be for its key: the user can try again, or
    /// have the agent's own sign-in for it. Not once something was said that would be lost.
    pub fn is_stopped_by_key(&self) -> bool {
        let Some(key) = self.key() else {
            return false;
        };
        if self.problem.is_some() {
            return key.is_missing;
        }
        let was_made = self.session().is_some_and(Session::was_made);
        let is_refused = self.is_list_refused() || self.refused_prompt(AUTH_REQUIRED).is_some();
        self.state() == ChatState::Over && !was_made || is_refused && self.is_fresh()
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
        let PaidBy::Key(Key { id, is_here, .. }) = &chat.paid_by else {
            return;
        };
        let (number, folder, id) = (chat.number, chat.folder.clone(), id.clone());
        let (is_here, agent) = (*is_here, chat.agent.clone());
        // One for a single chat is none for the others.
        let accepted = move |agents: &Agents, id: &str| match is_here {
            true => agents.accepted_of(&agent, id).cloned(),
            false => agents.accepted(&agent).cloned(),
        };
        let agents = Agents::global(cx).read(cx);
        let was = accepted(agents, &id);
        let in_variables = agents.is_in_variables(&chat.agent);
        chat.making = Some(cx.spawn(async move |this, cx| {
            let read = match kept {
                Some(kept) => {
                    let chat = (&this, number);
                    read(kept, id.clone(), was.clone(), in_variables, chat, cx).await
                }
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
                agents.update(cx, |it, cx| it.read_provider(&chat.agent, cx));
                let agents = agents.read(cx);
                let is_same = (is_here || agents.provider(&chat.agent) == Some(&*id))
                    && accepted(agents, &id) == was
                    && agents.is_in_variables(&chat.agent) == in_variables;
                let read = read.and_then(|it| is_same.then_some(it).ok_or(NoKey::Changed));
                let variables = agents.provider_variables(&chat.agent);
                let given = read.and_then(|it| match variables {
                    Some(its) => it.in_variables(its).map_err(|why| {
                        NoKey::Provider(format!("What is in Model Providers does not do: {why}"))
                    }),
                    None => Ok(it),
                });
                match given {
                    Ok(provider) => this.run(Some(provider), cx),
                    Err(why) => chat.has_no_key(&why),
                }
            });
        }));
        cx.notify();
    }

    /// Starts the chat again without the key that is chosen for its agent. Only by a click of the
    /// user on what says so.
    pub fn use_own_sign_in(&mut self, cx: &mut Context<Self>) {
        let before = self.last_number;
        self.try_again(cx);
        self.pay_since(before, None);
    }

    /// As [`Self::start`], for a chat that is paid by this provider, or by the account of its agent,
    /// whatever is chosen for that.
    pub fn start_paid_by(
        &mut self,
        agent: AgentKey,
        aim: Aim,
        provider: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let before = self.last_number;
        self.start(agent, aim, cx);
        self.pay_since(before, provider);
    }

    /// The same of the chat that was started after the one with this number, if one was. Its agent is
    /// started later, once the folder was looked at.
    fn pay_since(&mut self, before: u64, provider: Option<&str>) {
        if let Some(chat) = self.chat.as_mut().filter(|it| it.number > before) {
            chat.paid_by = PaidBy::here(provider);
        }
    }

    /// Starts the chat again, with what the agent refused in the box.
    pub fn try_again(&mut self, cx: &mut Context<Self>) {
        self.unsent = (self.chat.as_ref()).and_then(|it| it.refused_prompt(AUTH_REQUIRED));
        self.start_again(cx);
    }
}

impl Chat {
    fn has_no_key(&mut self, why: &NoKey) {
        let which = match self.key() {
            Some(key) if key.is_without => self.key_in_words(),
            _ => self.key_name().map(|it| format!("its key {it}")),
        };
        let which = which.unwrap_or_else(|| "its key".into());
        self.problem = Some(format!(
            "{} was not started, as it cannot be given {which}. {why}",
            self.name
        ));
        if let PaidBy::Key(key) = &mut self.paid_by {
            key.is_missing = true;
        }
    }
}

impl PaidBy {
    /// Of one chat, as the user said for that.
    pub fn here(provider: Option<&str>) -> Self {
        match Self::of(provider) {
            Self::Key(key) => Self::Key(Key {
                is_here: true,
                ..key
            }),
            _ => Self::AccountHere,
        }
    }

    /// What the user said for the chat alone, if they did.
    pub fn said(&self) -> Option<Option<&str>> {
        match self {
            Self::AccountHere => Some(None),
            Self::Key(key) if key.is_here => Some(Some(&key.id)),
            Self::Account | Self::Key(_) => None,
        }
    }

    /// What a chat is paid by with an agent that has this provider, if the user did not say it.
    pub fn of(provider: Option<&str>) -> Self {
        provider.map_or(Self::Account, |id| {
            Self::Key(Key {
                id: id.to_owned(),
                is_here: false,
                name: None,
                address: String::new(),
                is_unseen: false,
                is_without: false,
                is_waited_for: false,
                is_missing: false,
            })
        })
    }
}
