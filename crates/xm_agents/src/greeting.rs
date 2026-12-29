//! The greeting (`initialize`): what this client says of itself, and what the agent answers.

use std::collections::HashSet;
use std::fmt;

use serde_json::{Value, json};

/// The version of the protocol this client speaks.
pub const PROTOCOL_VERSION: u64 = 1;

/// What an agent said of itself when it was connected.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentDetails {
    /// What it can do (`agentCapabilities`), as it said it, with the extensions it has
    /// (`_meta`). Asked with [`Self::supports`].
    pub capabilities: Value,
    /// Its name and version, if it gave them.
    pub info: Option<Implementation>,
    /// The ways to sign in to it, those that xmide does not know too.
    pub auth_methods: Vec<AuthMethod>,
    /// What it said outside the protocol, about the whole of its answer (`_meta`).
    pub meta: Value,
}

/// A program that speaks the protocol, as it names itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Implementation {
    pub name: String,
    /// Its name for a person.
    pub title: Option<String>,
    pub version: String,
}

/// A way to sign in to an agent.
#[derive(Clone, Debug, PartialEq)]
pub struct AuthMethod {
    /// What the agent knows it by.
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub kind: AuthKind,
    /// What the agent said of it outside the protocol (`_meta`).
    pub meta: Value,
}

/// Who does the work of signing in.
#[derive(Clone, PartialEq, Eq)]
pub enum AuthKind {
    /// The agent, when it is asked to (`authenticate`).
    Agent,
    /// The program of the agent, run in a terminal with these arguments after its own and
    /// these variables on top of its own.
    Terminal {
        args: Vec<String>,
        env: Vec<(String, String)>,
    },
    /// One that this client does not know, by its name in the protocol.
    Unknown(String),
}

/// The values of the variables can be secrets, so they are not in what is printed.
impl fmt::Debug for AuthKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Agent => f.write_str("Agent"),
            Self::Terminal { args, env } => {
                let names: Vec<_> = env.iter().map(|(name, _)| name).collect();
                let mut all = f.debug_struct("Terminal");
                all.field("args", args).field("env", &names).finish()
            }
            Self::Unknown(kind) => f.debug_tuple("Unknown").field(kind).finish(),
        }
    }
}

impl AgentDetails {
    /// Reads the answer to `initialize`. The error says what is wrong with the agent.
    pub(crate) fn read(answer: &Value) -> Result<Self, String> {
        match answer["protocolVersion"].as_u64() {
            Some(PROTOCOL_VERSION) => {}
            Some(version) => {
                return Err(format!(
                    "it speaks version {version} of the protocol, and xmide speaks version \
                     {PROTOCOL_VERSION}"
                ));
            }
            None => return Err("its answer to initialize names no protocol version".into()),
        }
        let methods = answer["authMethods"].as_array().into_iter().flatten();
        // One is asked for by its id: another with the same would be the first in disguise.
        let mut ids = HashSet::new();
        let methods = methods.filter_map(AuthMethod::read);
        let methods = methods.filter(|it| ids.insert(it.id.clone()));
        Ok(Self {
            capabilities: answer["agentCapabilities"].clone(),
            info: Implementation::read(&answer["agentInfo"]),
            auth_methods: methods.collect(),
            meta: answer["_meta"].clone(),
        })
    }

    /// Whether the agent said it has this capability, by its names in the protocol with a dot
    /// between them: `loadSession`, `sessionCapabilities.list`. Some are said with `true` and
    /// others with an object, which may be empty.
    pub fn supports(&self, capability: &str) -> bool {
        let mut said = &self.capabilities;
        for name in capability.split('.') {
            said = &said[name];
        }
        *said == Value::Bool(true) || said.is_object()
    }
}

impl Implementation {
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            name: text(value, "name")?,
            title: text(value, "title"),
            version: text(value, "version").unwrap_or_default(),
        })
    }
}

impl AuthMethod {
    /// `None` for one without an id: nobody could ask for it.
    fn read(value: &Value) -> Option<Self> {
        let id = text(value, "id")?;
        let kind = match value["type"].as_str() {
            None | Some("agent") => AuthKind::Agent,
            Some("terminal") => {
                let args = value["args"].as_array().into_iter().flatten();
                let env = value["env"].as_object().into_iter().flatten();
                AuthKind::Terminal {
                    args: args.filter_map(Value::as_str).map(str::to_string).collect(),
                    env: env
                        .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.into())))
                        .collect(),
                }
            }
            Some(other) => AuthKind::Unknown(other.into()),
        };
        Some(Self {
            name: text(value, "name").unwrap_or_else(|| id.clone()),
            description: text(value, "description"),
            id,
            kind,
            meta: value["_meta"].clone(),
        })
    }

    /// Whether xmide can offer it: it knows what to do with it.
    pub fn is_offered(&self) -> bool {
        !matches!(self.kind, AuthKind::Unknown(_))
    }
}

fn text(value: &Value, field: &str) -> Option<String> {
    value[field].as_str().map(str::to_string)
}

/// What `initialize` is asked with. A capability is declared when xmide does something with it
/// (decision-121): the program of the agent is run in a terminal, to sign in, the user is asked
/// what an agent wants of them, with a page or a form, an option can be a switch, and what a
/// command prints is shown (`printed.rs`), and so are notices and that the context is summed up
/// (`conversation/notices.rs`). xmide runs none for an agent (`terminal`). That
/// `subagents` are sessions of their own is said for who follows them.
pub(crate) fn params(subagents: bool) -> Value {
    let mut params = json!({
        "protocolVersion": PROTOCOL_VERSION,
        "clientCapabilities": {
            "auth": {"terminal": true},
            "elicitation": {"form": {}, "url": {}},
            "session": {"configOptions": {"boolean": {}}, "notices": {}, "compaction": {},
                "cursors": {}},
            "_meta": {"terminal_output_delta": true},
        },
        "clientInfo": {
            "name": "xmide",
            "title": "xmide",
            "version": env!("CARGO_PKG_VERSION"),
        },
    });
    if subagents {
        params["clientCapabilities"]["subagents"] = json!({});
    }
    params
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ways_to_sign_in_are_read_by_their_kind() {
        let answer = json!({"protocolVersion": 1, "authMethods": [
            {"id": "browser", "name": "Log in", "description": "In the browser",
                "_meta": {"theirs": 1}},
            {"id": "own", "type": "agent", "name": "Own"},
            {"id": "shell", "type": "terminal", "name": "In a terminal",
                "args": ["login", "--now"], "env": {"LOGIN": "hush"}},
            {"id": "plain", "type": "terminal", "description": null},
            {"id": "new", "type": "passkey", "name": "Passkey"},
            {"name": "it has no id"},
            {"id": "own", "type": "terminal", "name": "Another", "args": ["other"]},
        ]});
        let details = AgentDetails::read(&answer).unwrap();
        let method = |id: &str, name: &str, kind| AuthMethod {
            id: id.into(),
            name: name.into(),
            description: None,
            kind,
            meta: Value::Null,
        };
        let mut browser = method("browser", "Log in", AuthKind::Agent);
        browser.description = Some("In the browser".into());
        browser.meta = json!({"theirs": 1});
        let shell = AuthKind::Terminal {
            args: vec!["login".into(), "--now".into()],
            env: vec![("LOGIN".into(), "hush".into())],
        };
        let plain = AuthKind::Terminal {
            args: Vec::new(),
            env: Vec::new(),
        };
        let expected = [
            browser,
            method("own", "Own", AuthKind::Agent),
            method("shell", "In a terminal", shell),
            method("plain", "plain", plain),
            method("new", "Passkey", AuthKind::Unknown("passkey".into())),
        ];
        assert_eq!(details.auth_methods, expected);
        // What a variable has can be a secret.
        let printed = format!("{details:?}");
        assert!(printed.contains("[\"LOGIN\"]"), "{printed}");
        assert!(!printed.contains("hush"), "{printed}");
        let offered = details.auth_methods.iter().map(AuthMethod::is_offered);
        assert_eq!(offered.collect::<Vec<_>>(), [true, true, true, true, false]);
    }

    #[test]
    fn a_capability_is_said_with_true_or_with_an_object() {
        let answer = json!({"protocolVersion": 1, "agentCapabilities": {
            "loadSession": true,
            "promptCapabilities": {"image": true, "audio": false},
            "sessionCapabilities": {"list": {}, "close": null},
            "_meta": {"theirs": {"steering": true}},
        }});
        let details = AgentDetails::read(&answer).unwrap();
        for has in [
            "loadSession",
            "promptCapabilities.image",
            "sessionCapabilities.list",
            "_meta.theirs.steering",
        ] {
            assert!(details.supports(has), "{has}");
        }
        for has_not in [
            "promptCapabilities.audio",
            "sessionCapabilities.close",
            "sessionCapabilities.fork",
            "auth.logout",
            "loadSession.deeper",
        ] {
            assert!(!details.supports(has_not), "{has_not}");
        }
    }

    #[test]
    fn an_agent_that_says_little_is_taken_and_one_of_another_version_is_not() {
        let little = AgentDetails::read(&json!({"protocolVersion": 1})).unwrap();
        assert_eq!((little.info.clone(), little.auth_methods.len()), (None, 0));
        assert!(!little.supports("loadSession"));

        let refused = |answer: Value| AgentDetails::read(&answer).unwrap_err();
        assert_eq!(
            refused(json!({"protocolVersion": 2})),
            "it speaks version 2 of the protocol, and xmide speaks version 1"
        );
        let none = "its answer to initialize names no protocol version";
        assert_eq!(refused(json!({"protocolVersion": "2025-01-01"})), none);
        assert_eq!(refused(Value::Null), none);
    }
}
