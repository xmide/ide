//! The providers of models that the user has a key of, or that run on this computer, to be given to
//! agents in place of their own accounts. A file for each on this machine, as a connector has
//! (`connectors.rs`) and for the same reasons:
//!
//! ```toml
//! name = "Work"
//! key = "x-api-key"
//!
//! [ways]
//! anthropic = "https://api.anthropic.com"
//! ```
//!
//! The key itself is never here: `key` says how it is sent, and that it is in the keychain of the
//! system, under the id of the provider, which is the name of its file. Without `key` there is none,
//! as with a model on this computer, and it is given to no agent if it is anywhere else. One provider
//! can have several ways, as a gateway has one address for each kind of agent and one key for all.
//! `model` is only for agents that have to be told one.
//!
//! Which agents use it is not here either: that is kept with the agent.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::connectors::web_address;
use crate::kept_files::{KeptFiles, not_written, one_more, text_of, writing};

/// In characters.
const NAME_LENGTH: usize = 40;
const MODEL_LENGTH: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelProvider {
    /// What the user calls it. A chat says by it who is paid.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<KeySent>,
    /// The key in the keychain may not be for the address here: they are being saved, or a save of
    /// them did not end. No agent is given it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub half_saved: bool,
    /// Another with each key that is saved, as the key itself is in no file: who said yes to one is
    /// asked about the next. See [`Self::with_new_key`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_saved: Option<String>,
    /// The model that an agent is told to use there, if it has to be told one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The address of each kind that it has.
    pub ways: BTreeMap<ApiKind, String>,
}

/// How a key is sent to a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeySent {
    /// In a header of that name, as Anthropic has it.
    XApiKey,
    /// As `Authorization: Bearer`, as all others do.
    Bearer,
}

/// The programming interface of an address, by which an agent can use it or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApiKind {
    Anthropic,
    /// The newer one of `OpenAI`, and the only one that Codex takes.
    OpenaiResponses,
    /// The older one, which most others have too.
    OpenaiChat,
}

impl ModelProvider {
    /// The same with a key that is saved now.
    #[must_use]
    pub fn with_new_key(self) -> Self {
        Self {
            key_saved: Some(one_more()),
            ..self
        }
    }

    /// Whether nothing that is sent to it leaves this computer by itself.
    pub fn is_on_this_computer(&self) -> bool {
        let is_here = |it: &String| Url::parse(it).is_ok_and(|it| is_here(&it));
        self.ways.values().all(is_here)
    }

    /// Whether it can be kept and given to an agent.
    ///
    /// # Errors
    /// Why not, for the user, without any address.
    pub fn check(&self) -> Result<(), String> {
        let (name, length) = (&self.name, self.name.chars().count());
        if name.is_empty() {
            return Err("it has no name".into());
        }
        if length > NAME_LENGTH || name.trim() != name || name.contains(char::is_control) {
            return Err(format!(
                "its name is to be one line of at most {NAME_LENGTH} letters, with no space around"
            ));
        }
        if self.ways.is_empty() {
            return Err("it has no address".into());
        }
        if let Some(model) = &self.model {
            let is_plain = model.chars().all(|it| it.is_ascii_graphic());
            if model.is_empty() || model.len() > MODEL_LENGTH || !is_plain || is_key(model) {
                return Err(format!(
                    "its model is to be one word of at most {MODEL_LENGTH} plain letters, as who has \
                     the address calls it"
                ));
            }
        }
        let mut addresses = self.ways.values();
        addresses.try_for_each(|it| check_address(it, self.key.is_some()))
    }
}

fn is_key(text: &str) -> bool {
    text.get(..3)
        .is_some_and(|it| it.eq_ignore_ascii_case("sk-"))
}

fn check_address(text: &str, has_key: bool) -> Result<(), String> {
    let url = web_address(text)?;
    // It is read as a / here, and by others not, who then find another host.
    if text.contains('\\') {
        return Err("its address has a \\ in it".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("its address has a user or a password in it: a key is given apart".into());
    }
    // An agent puts the rest of each address after it, and a key is often there.
    if url.query().is_some() || url.fragment().is_some() {
        return Err("its address has a ? or a #, and nothing can come after them".into());
    }
    // One that is read as another than it looks: a letter that looks like another or is not seen,
    // %2e for a dot, 0x7f.1 for 127.0.0.1, or no // at all.
    let host = url.host_str().unwrap_or_default();
    let plain = format!("{}://{host}", url.scheme());
    let begins = text.get(..plain.len());
    if !text.is_ascii() || !begins.is_some_and(|it| it.eq_ignore_ascii_case(&plain)) {
        return Err(
            "its address has letters that can be taken for others, or that change where it \
                    goes: write it with plain ones, and a name with others as xn--"
                .into(),
        );
    }
    if text.split('/').any(is_key) {
        return Err("its address has a key in it, for all to read: a key is given apart".into());
    }
    match has_key && url.scheme() != "https" && !is_here(&url) {
        true => Err("a key is only sent to https://, or to http:// on this computer".into()),
        false => Ok(()),
    }
}

/// Whether what is sent there leaves this computer.
fn is_here(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => name == "localhost",
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

/// Where they are written.
#[derive(Debug, Clone)]
pub struct KeptProviders(KeptFiles);

impl KeptProviders {
    /// Those written in the folder `sessions`.
    pub fn new(sessions: &Path) -> Self {
        Self(KeptFiles::new(sessions, "providers"))
    }

    /// The ids of all there are, the oldest first, each with what it is or why its file cannot
    /// be used. A folder that cannot be read is told as a provider with no id.
    pub fn all(&self) -> Vec<(String, Result<ModelProvider, String>)> {
        self.0.all(|id| self.read(id))
    }

    /// The file of one, to open it.
    pub fn file(&self, id: &str) -> PathBuf {
        self.0.file(id)
    }

    /// When the file of one was written last.
    pub fn written(&self, id: &str) -> Option<SystemTime> {
        self.0.written(id)
    }

    /// # Errors
    /// Why its file cannot be used, for the user, as when it is not there any more.
    pub fn read(&self, id: &str) -> Result<ModelProvider, String> {
        let read = self.0.read(id).and_then(|provider: ModelProvider| {
            provider.check()?;
            Ok(provider)
        });
        read.map_err(|why| format!("{} cannot be used: {why}", self.0.file(id).display()))
    }

    /// Keeps one more, and gives its id, which no other has or had. Its key goes in the keychain
    /// by that.
    ///
    /// # Errors
    /// Why not, for the user.
    pub fn add(&self, provider: &ModelProvider) -> Result<String, String> {
        let _alone = writing();
        let text = self.checked(None, provider)?;
        self.0.add(&text).map_err(not_written)
    }

    /// Writes what the user made of the provider `id`, which was `was` when they began.
    ///
    /// # Errors
    /// Why not, for the user, as when it was changed or removed since, or cannot be read. Its file
    /// is as it was then.
    pub fn write(
        &self,
        id: &str,
        was: &ModelProvider,
        provider: &ModelProvider,
    ) -> Result<(), String> {
        let _alone = writing();
        let text = self.checked(Some(id), provider)?;
        if self.read(id)? != *was {
            return Err("it was changed meanwhile, in another window or by hand".into());
        }
        self.0.write(id, &text).map_err(not_written)
    }

    /// Takes one away, if it is still what [`Self::all`] gave, or gone. Its key is not here: it is
    /// to be taken out of the keychain before.
    ///
    /// # Errors
    /// Why its file is still there, for the user.
    pub fn remove(&self, id: &str, was: &Result<ModelProvider, String>) -> Result<(), String> {
        let _alone = writing();
        if self.all().iter().any(|(its, now)| its == id && now != was) {
            return Err("it was changed meanwhile, in another window or by hand".into());
        }
        let not_removed = |error| format!("it cannot be removed: {error}");
        self.0.remove(id).map_err(not_removed)
    }

    /// What is written of one, if it can be kept as `id`, or as a new one.
    fn checked(&self, id: Option<&str>, provider: &ModelProvider) -> Result<String, String> {
        provider.check()?;
        let known = provider.name.to_lowercase();
        let all = self.all().into_iter().filter(|it| Some(&*it.0) != id);
        let mut others = all.filter_map(|it| it.1.ok());
        if let Some(other) = others.find(|it| it.name.to_lowercase() == known) {
            let name = other.name;
            return Err(format!(
                "another one is called {name}, and nobody could tell which one is paid"
            ));
        }
        text_of(provider)
    }
}

#[cfg(test)]
mod tests;
