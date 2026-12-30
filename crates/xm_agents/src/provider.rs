//! A provider of models that the user has, given to an agent in place of its own account: an
//! address, and the key that is paid with. The way to say it is a draft of the protocol
//! ("Configurable LLM Providers"), so all that is known of it is here.
//!
//! It counts for the whole process of an agent, and is said before anything else but the greeting
//! ([`AgentSpec::provider`](crate::AgentSpec::provider)). The money of the user depends on it: an
//! agent that does not take the provider is not ready and ends, and never goes on with its own
//! account instead.
//!
//! An agent that does not know that part of the protocol can take it in variables of its environment,
//! which its plugin names (`provider_variables.rs`). It then says nothing of it, so nobody knows
//! whether it uses it; and never one that knows the protocol, as a file of a project can count more
//! than a variable, and send the key elsewhere.

use std::fmt;

use serde_json::{Value, json};
use url::{Host, Url};

use crate::ProviderVariables;
use crate::greeting::AgentDetails;

/// What an agent says that it takes one by.
const CAPABILITY: &str = "providers";

pub(crate) const LIST: &str = "providers/list";
pub(crate) const SET: &str = "providers/set";

/// The programming interface that an address has, by its name in the protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderKind {
    Anthropic,
    /// The protocol does not say which of the two that `OpenAI` has. Codex takes `Responses` alone.
    OpenAi,
    /// Its older one, Chat Completions. The protocol has no word for it.
    OpenAiChat,
}

impl ProviderKind {
    /// Whose interface it is, for the user.
    pub fn name(self) -> &'static str {
        match self {
            Self::Anthropic => "Anthropic",
            Self::OpenAi => "OpenAI",
            Self::OpenAiChat => "OpenAI (Chat Completions)",
        }
    }

    /// What the protocol calls it.
    fn word(self) -> Option<&'static str> {
        match self {
            Self::Anthropic => Some("anthropic"),
            Self::OpenAi => Some("openai"),
            Self::OpenAiChat => None,
        }
    }
}

/// The header that a key goes in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyHeader {
    /// `x-api-key`, of Anthropic.
    ApiKey,
    /// `Authorization: Bearer`, of all others.
    Bearer,
}

/// Always with a key: Claude sends the login of the user's subscription to an address that it is
/// given without one.
#[derive(Clone, PartialEq, Eq)]
pub struct Provider {
    /// The agent is given the first that it takes, and no other.
    ways: Vec<Way>,
    header: KeyHeader,
    key: String,
    /// For an agent that has to be told one.
    model: Option<String>,
    /// How the agent is given it, if not through the protocol.
    environment: Option<Environment>,
}

/// What of the environment of an agent is another with a provider.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Environment {
    /// The key is among them.
    set: Vec<(String, String)>,
    /// All that have to do with it, those that are set too.
    without: Vec<String>,
}

impl Environment {
    /// The variables of `its` that stay, and these. With those that the agent must not have from
    /// anybody else.
    pub fn over(&self, its: &[(String, String)]) -> (Vec<(String, String)>, &[String]) {
        let stays = its.iter().filter(|it| !self.without.contains(&it.0));
        (stays.chain(&self.set).cloned().collect(), &self.without)
    }
}

/// An address with its interface. A gateway has one for each kind of agent, and one key for all.
#[derive(Clone, PartialEq, Eq)]
struct Way {
    kind: ProviderKind,
    url: Url,
    /// The address as it was written: the protocol takes no other for the same.
    address: String,
}

impl Provider {
    /// # Errors
    /// Why it cannot be given to any agent, for the user, without the key or the address.
    pub fn new(
        kind: ProviderKind,
        address: &str,
        header: KeyHeader,
        key: &str,
    ) -> Result<Self, String> {
        if key.is_empty() {
            return Err("the provider has no key".into());
        }
        // Claude is given its headers as lines: a key with a line break would be two of them.
        if !key.chars().all(|it| it.is_ascii_graphic()) {
            return Err("the key has a space or a letter that none can have".into());
        }
        let one = Self {
            ways: Vec::new(),
            header,
            key: key.into(),
            model: None,
            environment: None,
        };
        one.with(kind, address)
    }

    /// The same with one more address, for an agent that takes none of those before.
    ///
    /// # Errors
    /// As of [`Self::new`].
    pub fn with(mut self, kind: ProviderKind, address: &str) -> Result<Self, String> {
        // A \\ is read as a / here, and by others not, who then find another host.
        let is_other = |it: char| it.is_whitespace() || it.is_control() || it == '\\';
        let is_plain = !address.contains(is_other);
        let url = Url::parse(address).ok().filter(|_| is_plain);
        let Some(url) = url.filter(|it| it.scheme() == "https" || is_here(it)) else {
            return Err("a key is only sent to https://, or to http:// on this computer".into());
        };
        if !url.username().is_empty() || url.password().is_some() {
            return Err("the address of the provider has a user or a password in it".into());
        }
        self.ways.push(Way {
            kind,
            url,
            address: address.into(),
        });
        Ok(self)
    }

    /// The same with the model that is to be used there.
    #[must_use]
    pub fn with_model(self, model: Option<String>) -> Self {
        Self { model, ..self }
    }

    /// The same for an agent that takes it in these variables, and not through the protocol. It is
    /// given the first address of a kind that it has some for.
    ///
    /// # Errors
    /// Why it cannot be given so, for the user.
    pub fn in_variables(self, all: &ProviderVariables) -> Result<Self, String> {
        let of = |way: &Way| all.kinds.iter().find(|it| it.0 == way.kind);
        let its = self.ways.iter().find_map(|way| Some((way, &of(way)?.1)));
        let Some((way, its)) = its else {
            return Err(self.of_no_kind());
        };
        let key = match self.header {
            KeyHeader::ApiKey => &its.key,
            KeyHeader::Bearer => its.bearer_key.as_ref().unwrap_or(&its.key),
        };
        let mut set = vec![
            (its.address.clone(), way.address.clone()),
            (key.clone(), self.key.clone()),
        ];
        if let Some(name) = &its.model {
            let Some(model) = &self.model else {
                return Err("the agent has to be told a model, and the provider has none".into());
            };
            set.push((name.clone(), model.clone()));
        }
        set.extend(its.env.clone());
        let environment = Some(Environment {
            set,
            without: all.names(),
        });
        Ok(Self {
            environment,
            ..self
        })
    }

    pub(crate) fn environment(&self) -> Option<&Environment> {
        self.environment.as_ref()
    }

    /// Why an agent does not take it that takes other kinds.
    fn of_no_kind(&self) -> String {
        let names: Vec<_> = self.ways.iter().map(|it| it.kind.name()).collect();
        let names = names.join(" or ");
        format!("it takes no provider with the interface of {names}")
    }

    fn header(&self) -> (&'static str, String) {
        match self.header {
            KeyHeader::ApiKey => ("x-api-key", self.key.clone()),
            KeyHeader::Bearer => ("Authorization", format!("Bearer {}", self.key)),
        }
    }

    /// What must not be read anywhere. The key alone is found in the value of its header too.
    pub(crate) fn secret(&self) -> &str {
        &self.key
    }

    /// Whether the agent takes it in the way that it is given.
    pub(crate) fn check_agent(&self, details: &AgentDetails) -> Result<(), String> {
        match (has_any(details), &self.environment) {
            (true, None) | (false, Some(_)) => Ok(()),
            (false, None) => Err("it does not take a provider of models from xmide".into()),
            (true, Some(_)) => Err(
                "it takes a provider of models through the protocol by now, and its plugin names \
                 variables for it. After a chat with its own sign-in xmide knows that, until it is \
                 closed"
                    .into(),
            ),
        }
    }

    /// What `providers/set` is asked with, by what the agent answered to `providers/list`.
    pub(crate) fn params(&self, answer: &Value) -> Result<Value, String> {
        let its = only_one(answer)?;
        let Some(id) = its["providerId"].as_str() else {
            return Err("it did not name its provider of models".into());
        };
        let Some(way) = self.ways.iter().find(|it| takes(its, it.kind)) else {
            return Err(self.of_no_kind());
        };
        let (header, value) = self.header();
        let (word, headers) = (way.kind.word(), json!({header: value}));
        Ok(json!({"providerId": id, "apiType": word, "baseUrl": way.address, "headers": headers}))
    }

    /// Whether it uses this one, by what it answered to `providers/list` after it took it.
    pub(crate) fn check_used(&self, answer: &Value) -> Result<(), String> {
        let current = &only_one(answer)?["current"];
        let address = current["baseUrl"].as_str().unwrap_or_default();
        let is_it = |it: &Way| {
            address.trim_end_matches('/') == it.address.trim_end_matches('/')
                && it.kind.word().is_some_and(|it| current["apiType"] == it)
        };
        match self.ways.iter().any(is_it) {
            true => Ok(()),
            false => Err("it took the provider of models, and does not say that it uses it".into()),
        }
    }
}

pub(crate) fn has_any(details: &AgentDetails) -> bool {
    details.supports(CAPABILITY)
}

/// The kinds that an agent takes, by what it answered to `providers/list`: those that
/// [`Provider::params`] does not refuse.
pub(crate) fn kinds(answer: &Value) -> Vec<ProviderKind> {
    let its = only_one(answer)
        .ok()
        .filter(|it| it["providerId"].is_string());
    let all = [ProviderKind::Anthropic, ProviderKind::OpenAi];
    let taken = all
        .into_iter()
        .filter(|it| its.is_some_and(|its| takes(its, *it)));
    taken.collect()
}

fn takes(its: &Value, kind: ProviderKind) -> bool {
    let mut supported = its["supported"].as_array().into_iter().flatten();
    supported.any(|it| kind.word().is_some_and(|word| it == word))
}

/// With another beside it, that one could go on with the user's account.
fn only_one(answer: &Value) -> Result<&Value, String> {
    match answer["providers"].as_array().map(Vec::as_slice) {
        Some([its]) => Ok(its),
        _ => Err("it does not have one place for a provider of models".into()),
    }
}

/// Whether it is an http:// of this computer: what is sent there is on no network.
fn is_here(url: &Url) -> bool {
    url.scheme() == "http"
        && match url.host() {
            Some(Host::Domain(name)) => name == "localhost",
            Some(Host::Ipv4(address)) => address.is_loopback(),
            Some(Host::Ipv6(address)) => address.is_loopback(),
            None => false,
        }
}

/// Neither the key, nor of an address more than its host.
impl fmt::Debug for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ways = self.ways.iter().map(|it| (it.kind, it.url.host_str()));
        f.debug_struct("Provider")
            .field("ways", &ways.collect::<Vec<_>>())
            .field("header", &self.header)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "hush-1";

    fn new(address: &str, key: &str) -> Result<Provider, String> {
        Provider::new(ProviderKind::Anthropic, address, KeyHeader::ApiKey, key)
    }

    #[test]
    fn one_without_a_key_is_refused_and_so_is_a_key_that_cannot_be_a_header() {
        assert_eq!(
            new("https://a.example", ""),
            Err("the provider has no key".into())
        );
        for key in [
            " ",
            "\n",
            "hu sh",
            "hush\n",
            "hush\nX-Other: 1",
            "h\u{fc}sh",
        ] {
            let why = new("https://a.example", key).unwrap_err();
            assert!(why.starts_with("the key has") && !why.contains("sh\n"));
            assert!(!why.contains("hu"), "{why}");
        }
    }

    #[test]
    fn a_key_goes_only_where_nobody_reads_it_on_the_way() {
        for address in [
            "https://a.example",
            "https://a.example:8443/v1/",
            "http://localhost:4000",
            "http://127.0.0.1:1/v1",
            "http://[::1]:1",
        ] {
            assert!(new(address, KEY).is_ok(), "{address}");
        }
        for address in [
            "",
            "a.example",
            "/v1",
            "http://a.example",
            "http://localhost.a.example",
            "http://192.168.1.2:11434",
            "http://0.0.0.0:1",
            "ftp://localhost",
            "file:///tmp/a",
            " https://a.example",
            "https://a.example\n",
            "https://a.exa\tmple",
            "https://me@a.example",
            "https://me:w0rd@a.example",
            "http://:w0rd@localhost",
            r"http://localhost\@a.example",
        ] {
            let why = new(address, KEY).unwrap_err();
            for part in [KEY, "w0rd", "a.example"] {
                assert!(!why.contains(part), "{why}");
            }
        }
    }

    #[test]
    fn the_only_provider_of_an_agent_is_set_if_it_takes_the_kind() {
        let list = |all: Value| json!({"providers": all});
        let main = json!({"providerId": "main", "supported": ["bedrock", "anthropic"],
            "required": false, "current": {"apiType": "bedrock", "baseUrl": "https://own"}});
        let of = |kind, header| Provider::new(kind, "https://a.example/v1/", header, KEY).unwrap();
        let anthropic = of(ProviderKind::Anthropic, KeyHeader::ApiKey);
        assert_eq!(
            anthropic.params(&list(json!([main]))),
            Ok(json!({"providerId": "main", "apiType": "anthropic",
                "baseUrl": "https://a.example/v1/", "headers": {"x-api-key": KEY}}))
        );
        let openai = of(ProviderKind::OpenAi, KeyHeader::Bearer);
        let its = json!([{"providerId": "x", "supported": ["openai"]}]);
        assert_eq!(
            openai.params(&list(its.clone())),
            Ok(json!({"providerId": "x", "apiType": "openai",
                "baseUrl": "https://a.example/v1/", "headers": {"Authorization": "Bearer hush-1"}}))
        );
        for (answer, why) in [
            (list(json!([main])), "the interface of OpenAI"),
            (list(json!([{"providerId": "x"}])), "of OpenAI"),
            (
                list(json!([{"providerId": "x", "supported": ["openai-x"]}])),
                "of OpenAI",
            ),
            (list(json!([{"supported": ["openai"]}])), "did not name"),
            (
                list(json!([{"providerId": "x", "supported": ["openai"]}, main])),
                "one place",
            ),
            (list(json!([])), "one place"),
            (Value::Null, "one place"),
        ] {
            let told = openai.params(&answer).unwrap_err();
            assert!(told.contains(why) && !told.contains(KEY), "{told}");
            assert!(!kinds(&answer).contains(&ProviderKind::OpenAi), "{answer}");
        }
        assert_eq!(kinds(&list(json!([main]))), [ProviderKind::Anthropic]);
        let both = json!([{"providerId": "x", "supported": ["openai", "anthropic"]}]);
        let all = [ProviderKind::Anthropic, ProviderKind::OpenAi];
        assert_eq!(kinds(&list(both.clone())), all);
        // Of several it is given the first that it takes, and is to use one of them.
        let gateway = anthropic.with(ProviderKind::OpenAi, "https://a.example/v2");
        let gateway = gateway.unwrap();
        for (its, kind, address) in [
            (&json!([main]), "anthropic", "https://a.example/v1/"),
            (&its, "openai", "https://a.example/v2"),
            (&both, "anthropic", "https://a.example/v1/"),
        ] {
            let given = gateway.params(&list(its.clone())).unwrap();
            assert_eq!(
                (&given["apiType"], &given["baseUrl"]),
                (&json!(kind), &json!(address))
            );
            let used = |kind: &str| {
                let current = json!({"apiType": kind, "baseUrl": address});
                gateway.check_used(&list(json!([{"providerId": "x", "current": current}])))
            };
            assert_eq!(used(kind), Ok(()));
            assert!(used("bedrock").is_err());
        }
        let none = list(json!([{"providerId": "x", "supported": ["bedrock"]}]));
        let why = gateway.params(&none).unwrap_err();
        assert!(why.ends_with("of Anthropic or OpenAI"), "{why}");
        let elsewhere = gateway.with(ProviderKind::OpenAi, "http://a.example");
        assert!(elsewhere.is_err());
    }

    #[test]
    fn an_agent_uses_it_only_if_it_says_so_after_it_took_it() {
        let one = new("https://a.example/v1/", KEY).unwrap();
        let used = |current: Value| {
            one.check_used(&json!({"providers": [{"providerId": "main", "current": current}]}))
        };
        let of = |kind: &str, address: &str| json!({"apiType": kind, "baseUrl": address});
        for address in ["https://a.example/v1/", "https://a.example/v1"] {
            assert_eq!(used(of("anthropic", address)), Ok(()));
        }
        for current in [
            Value::Null,
            json!({}),
            of("anthropic", "https://api.anthropic.com"),
            of("bedrock", "https://a.example/v1/"),
        ] {
            let why = used(current).unwrap_err();
            assert!(why.contains("does not say") && !why.contains("example"));
        }
        assert!(one.check_used(&json!({"providers": []})).is_err());
    }

    #[test]
    fn neither_the_key_nor_the_path_is_printed() {
        let one = new("https://a.example/pathed?asked", KEY).unwrap();
        let spec = crate::AgentSpec {
            provider: Some(one.clone()),
            ..crate::AgentSpec::default()
        };
        for printed in [format!("{one:?}"), format!("{spec:?} {spec:#?}")] {
            assert!(printed.contains("a.example") && printed.contains("Anthropic"));
            for part in ["hush", "pathed", "asked"] {
                assert!(!printed.contains(part), "{part} in {printed}");
            }
        }
    }
}
