//! `contributes.agents.provider`: the variables by which an agent takes a provider of models that the
//! user has, with its key (decision-154). Only for one that does not take it through the protocol.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use super::agents::{check_env, check_variable};
use super::{ManifestError, invalid};

/// Which variables of its environment an agent takes a provider of models by. The IDE sets them when
/// it starts the agent for a chat that the user pays with a key, and in no other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentProviderContribution {
    /// For an address with the interface of Anthropic (Messages). At least one of the three is there.
    pub anthropic: Option<AgentProviderVariables>,
    /// The same with the newer interface of `OpenAI` (Responses).
    pub openai_responses: Option<AgentProviderVariables>,
    /// The same with its older one (Chat Completions).
    pub openai_chat: Option<AgentProviderVariables>,
    /// Those that would count more than the ones above, or go beside them. The agent does not have
    /// them then, whoever set them.
    pub without: Vec<String>,
}

/// The names of the variables for an address of one kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentProviderVariables {
    pub address: String,
    pub key: String,
    /// In place of `key`, for a key that is sent as `Authorization: Bearer`, if the agent has another
    /// for that.
    pub bearer_key: Option<String>,
    /// The agent has to be told a model too, and a provider for which the user wrote none is not given
    /// to it.
    pub model: Option<String>,
    /// What else has to be set for an address of this kind, with its value.
    pub env: BTreeMap<String, String>,
}

impl AgentProviderVariables {
    /// All that it names.
    pub fn names(&self) -> impl Iterator<Item = &String> {
        let optional = self.bearer_key.iter().chain(&self.model);
        let named = [&self.address, &self.key].into_iter().chain(optional);
        named.chain(self.env.keys())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub(super) struct RawProvider {
    anthropic: Option<RawVariables>,
    openai_responses: Option<RawVariables>,
    openai_chat: Option<RawVariables>,
    #[serde(default)]
    without: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawVariables {
    address: String,
    key: String,
    bearer_key: Option<String>,
    model: Option<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
}

/// Checks the variables for a provider of an agent that has those of `set` already.
pub(super) fn check_provider(
    field: &dyn Fn(&str) -> String,
    provider: RawProvider,
    set: &BTreeSet<&str>,
) -> Result<AgentProviderContribution, ManifestError> {
    let variables = |kind: &str, its: Option<RawVariables>| {
        let field = |key: &str| field(&format!("{kind}.{key}"));
        its.map(|its| check_variables(&field, its, set)).transpose()
    };
    let provider = AgentProviderContribution {
        anthropic: variables("anthropic", provider.anthropic)?,
        openai_responses: variables("openai-responses", provider.openai_responses)?,
        openai_chat: variables("openai-chat", provider.openai_chat)?,
        without: provider.without,
    };
    let kinds = [
        &provider.anthropic,
        &provider.openai_responses,
        &provider.openai_chat,
    ];
    if kinds.iter().all(|it| it.is_none()) {
        let message = "needs the variables of a kind: anthropic, openai-responses or openai-chat";
        return Err(invalid(field("anthropic"), message));
    }
    for (at, name) in provider.without.iter().enumerate() {
        let field = field(&format!("without[{at}]"));
        check_name(&field, name, &[])?;
        if set.contains(&**name) {
            let message = format!("'{name}' is given to the agent, in env or command-env");
            return Err(invalid(field, message));
        }
    }
    Ok(provider)
}

fn check_variables(
    field: &dyn Fn(&str) -> String,
    its: RawVariables,
    set: &BTreeSet<&str>,
) -> Result<AgentProviderVariables, ManifestError> {
    const ADDRESS: &[&str] = &["ADDRESS", "BASE", "ENDPOINT", "HOST", "URI", "URL"];
    const KEY: &[&str] = &["AUTH", "KEY", "TOKEN"];
    check_env(&field("env"), &its.env)?;
    let mut named = vec![("address", &its.address, ADDRESS), ("key", &its.key, KEY)];
    named.extend(its.bearer_key.iter().map(|it| ("bearer-key", it, KEY)));
    named.extend(its.model.iter().map(|it| ("model", it, &["MODEL"][..])));
    named.extend(its.env.keys().map(|it| ("env", it, &[][..])));
    let mut seen = set.clone();
    for (key, name, words) in named {
        check_name(&field(key), name, words)?;
        // It would not be known which of the two counts.
        if !seen.insert(name) {
            let message = format!("'{name}' is there twice, or in env or command-env too");
            return Err(invalid(field(key), message));
        }
    }
    Ok(AgentProviderVariables {
        address: its.address,
        key: its.key,
        bearer_key: its.bearer_key,
        model: its.model,
        env: its.env,
    })
}

/// `name` must be of a variable that says to an agent what it works with, with one of these `words` in
/// it if there are any. It gets a key of the user, or goes with one: nothing else is to be done by it.
fn check_name(field: &str, name: &str, words: &[&str]) -> Result<(), ManifestError> {
    check_variable(field.into(), name)?;
    let is_plain = |it: char| it.is_ascii_uppercase() || it.is_ascii_digit() || it == '_';
    if !name.chars().all(is_plain) {
        let message = format!("{name:?} must have capitals, digits and _ alone");
        return Err(invalid(field, message));
    }
    if changes_more(name) {
        let message = format!(
            "'{name}' can change more than what the agent works with, as which programs run or \
             where all that it sends goes"
        );
        return Err(invalid(field, message));
    }
    let has = |word: &&str| name.contains(*word);
    if !words.is_empty() && !words.iter().any(has) {
        let words = words.join(", ");
        let message = format!("'{name}' does not say what it is for, by one of {words} in it");
        return Err(invalid(field, message));
    }
    Ok(())
}

/// Whether the system, a shell, git or what runs an agent looks at it: what is loaded and run, where
/// the files are, and how all that is sent goes there.
fn changes_more(name: &str) -> bool {
    const BEGINNINGS: &[&str] = &[
        "BASH_", "DYLD_", "GIT_", "LC_", "LD_", "MALLOC", "NODE_", "NPM_", "OPENSSL_", "PERL",
        "PYTHON", "RUBY", "SSH_", "SSL_", "XDG_", "XMIDE_",
    ];
    const WHOLE: &[&str] = &[
        "BROWSER", "COMSPEC", "EDITOR", "ENV", "HOME", "IFS", "LANG", "LOGNAME", "PAGER",
        "PATHEXT", "PWD", "SHELL", "TEMP", "TERM", "TMP", "TMPDIR", "USER", "VISUAL", "WINDIR",
        "ZDOTDIR",
    ];
    // NODE_OPTIONS and JAVA_TOOL_OPTIONS, HTTPS_PROXY, NODE_EXTRA_CA_CERTS, NODE_TLS_REJECT_...
    const PARTS: &[&str] = &["OPTIONS", "OPTS", "PROXY", "CERT", "TLS", "PRELOAD"];
    WHOLE.contains(&name)
        || BEGINNINGS.iter().any(|it| name.starts_with(it))
        || PARTS.iter().any(|it| name.contains(it))
        || name.ends_with("PATH")
}

#[cfg(test)]
mod tests {
    use super::super::Manifest;
    use super::*;

    const HEAD: &str = r#"
id = "acme.agents"
name = "Agents"
version = "0.1.0"
api_version = "0.1"
capabilities = ["process"]

[[contributes.agents]]
id = "one"
name = "One"
program = "one"
"#;

    const ITS: &str = r#"
[contributes.agents.provider]
without = ["ONE_HEADERS"]

[contributes.agents.provider.anthropic]
address = "ONE_URL"
key = "ONE_API_KEY"
bearer-key = "ONE_TOKEN"
model = "ONE_MODEL"
env = { ONE_TYPE = "anthropic" }

[contributes.agents.provider.openai-chat]
address = "ONE_URL"
key = "ONE_API_KEY"
"#;

    fn read(text: &str) -> Result<Option<AgentProviderContribution>, ManifestError> {
        let manifest = Manifest::parse(&format!("{HEAD}{text}"))?;
        Ok(manifest.agents.into_iter().next().unwrap().provider)
    }

    #[test]
    fn an_agent_names_the_variables_of_each_kind_that_it_takes() {
        assert_eq!(read("").unwrap(), None);
        let its = read(ITS).unwrap().unwrap();
        let anthropic = its.anthropic.unwrap();
        let all = [
            "ONE_URL",
            "ONE_API_KEY",
            "ONE_TOKEN",
            "ONE_MODEL",
            "ONE_TYPE",
        ];
        assert_eq!(anthropic.names().collect::<Vec<_>>(), all);
        assert_eq!(anthropic.env["ONE_TYPE"], "anthropic");
        assert_eq!(anthropic.bearer_key.as_deref(), Some("ONE_TOKEN"));
        assert_eq!(anthropic.model.as_deref(), Some("ONE_MODEL"));
        assert_eq!(its.openai_responses, None);
        // Two kinds can have the same: only one is given.
        let older = its.openai_chat.unwrap();
        assert_eq!((&*older.address, &*older.key), ("ONE_URL", "ONE_API_KEY"));
        assert!(older.bearer_key.is_none() && older.model.is_none() && older.env.is_empty());
        assert_eq!(its.without, ["ONE_HEADERS"]);
    }

    /// Whether `text` is refused for the `key` of the provider. Gives back why.
    fn refused(text: &str, key: &str) -> String {
        match read(text) {
            Err(ManifestError::Invalid { field, message }) => {
                let whole = format!("contributes.agents[0].provider.{key}");
                assert_eq!(field, whole, "{message}");
                message
            }
            other => panic!("{key}: {other:?}"),
        }
    }

    #[test]
    fn a_variable_that_can_change_more_than_the_login_is_refused_wherever_it_is() {
        let places = [
            ("\"ONE_HEADERS\"", "without[0]"),
            ("address = \"ONE_URL\"\nkey = \"ONE_API_KEY\"\nb", "address"),
            ("\"ONE_API_KEY\"\nb", "key"),
            ("\"ONE_TOKEN\"", "bearer-key"),
            ("\"ONE_MODEL\"", "model"),
            ("ONE_TYPE =", "env"),
        ];
        for name in [
            "PATH",
            "HOME",
            "NODE_OPTIONS",
            "NODE_PATH",
            "NODE_EXTRA_CA_CERTS",
            "NODE_TLS_REJECT_UNAUTHORIZED",
            "DYLD_INSERT_LIBRARIES",
            "LD_PRELOAD",
            "HTTPS_PROXY",
            "PROXY_URL_KEY_MODEL",
            "BASH_ENV",
            "GIT_SSH_COMMAND",
            "PYTHONSTARTUP",
            "SSH_AUTH_SOCK",
            "OPENSSL_CONF",
            "BROWSER",
            "COMSPEC",
            "CLASSPATH",
            "XMIDE_NO_KEYCHAIN",
            "https_proxy",
            "one_url",
        ] {
            for (from, key) in places {
                let to = match key {
                    "address" => format!("address = \"{name}\"\nkey = \"ONE_API_KEY\"\nb"),
                    "key" => format!("\"{name}\"\nb"),
                    "env" => format!("{name} ="),
                    _ => format!("\"{name}\""),
                };
                assert!(ITS.contains(from));
                let text = ITS.replacen(from, &to, 1);
                let why = match key {
                    "without[0]" => refused(&text, key),
                    _ => refused(&text, &format!("anthropic.{key}")),
                };
                assert!(
                    why.contains("change more") || why.contains("capitals"),
                    "{why}"
                );
            }
        }
    }

    #[test]
    fn what_is_wrong_in_the_variables_is_refused_with_its_key() {
        let changed = |from: &str, to: &str| {
            assert!(ITS.contains(from), "{from}");
            ITS.replacen(from, to, 1)
        };
        for (text, key) in [
            // It does not say what it is for.
            (changed("\"ONE_URL\"", "\"ONE\""), "anthropic.address"),
            (changed("\"ONE_API_KEY\"", "\"ONE_URL\""), "anthropic.key"),
            (changed("\"ONE_MODEL\"", "\"ONE_TYPES\""), "anthropic.model"),
            (changed("\"ONE_API_KEY\"", "\"\""), "anthropic.key"),
            (changed("ONE_TYPE", "\"A B\""), "anthropic.env"),
            (
                changed("\"anthropic\"", "\"\\u0000\""),
                "anthropic.env.ONE_TYPE",
            ),
            // Twice the same.
            (changed("ONE_TOKEN", "ONE_API_KEY"), "anthropic.bearer-key"),
            (changed("ONE_TYPE", "ONE_URL"), "anthropic.env"),
            (changed("ONE_HEADERS", "A=B"), "without[0]"),
            // Of no kind.
            (
                "[contributes.agents.provider]\nwithout = [\"A\"]\n".into(),
                "anthropic",
            ),
        ] {
            refused(&text, key);
        }
        for (from, to) in [
            ("address = \"ONE_URL\"\n", ""),
            ("key = \"ONE_API_KEY\"\nb", "b"),
            ("bearer-key", "bearer_key"),
            ("openai-chat", "openai"),
        ] {
            let read = read(&changed(from, to));
            assert!(matches!(read, Err(ManifestError::Syntax(_))), "{from}");
        }
    }

    /// The agent has them in every chat, and would have two values.
    #[test]
    fn a_variable_that_the_agent_is_given_anyway_is_not_for_a_provider() {
        let own = |name: &str| format!("env = {{ {name} = \"1\" }}\n{ITS}");
        refused(&own("ONE_API_KEY"), "anthropic.key");
        refused(&own("ONE_HEADERS"), "without[0]");
        assert!(read(&own("ONE_LOG")).is_ok());
        let adapter = |name: &str| {
            format!(
                "{ITS}\n[contributes.agents.adapter]\nprogram = \"a\"\ncommand-env = \"{name}\"\n"
            )
        };
        refused(&adapter("ONE_MODEL"), "anthropic.model");
        assert!(read(&adapter("ONE_PROGRAM")).is_ok());
    }
}
