//! The user's own servers of the Model Context Protocol (TASK-182), as a session is asked for with
//! them, beside the tools of xmide (`served.rs`). The agent starts them or connects to them, and
//! xmide has no part in what they say to each other.
//!
//! There are agents that refuse the whole session for one server of a kind that they do not take,
//! or for two that they give the same name. So those are left out before the agent is asked, and
//! the session says which and why ([`Session::left_out`](crate::Session::left_out)).

use std::fmt;

use serde_json::{Value, json};
use url::Url;

use crate::greeting::AgentDetails;
use crate::tools::ToolSet;

/// How the names of what xmide itself lends begin, once they are as in [`folded`].
const OF_XMIDE: &str = "xmide_";

/// What a session is given when it is asked for: the tools of xmide, and the user's own servers.
/// Both only if the agent takes them.
#[derive(Clone, Debug, Default)]
pub struct Given {
    pub tools: Vec<ToolSet>,
    pub servers: Vec<UserServer>,
    /// What the request has beside that, outside the protocol (`_meta`). `null` for nothing.
    pub meta: Value,
}

impl From<Vec<ToolSet>> for Given {
    fn from(tools: Vec<ToolSet>) -> Self {
        Self {
            tools,
            ..Self::default()
        }
    }
}

/// A server that the user has.
#[derive(Clone, PartialEq, Eq)]
pub struct UserServer {
    /// What the agent knows it by, and shows with each of its tools.
    pub name: String,
    pub reached: Reached,
}

/// How the agent reaches a server. The values of variables and headers can be secrets.
#[derive(Clone, PartialEq, Eq)]
pub enum Reached {
    /// The agent starts it. The command is a whole path, as the protocol wants.
    Program {
        command: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
    },
    /// The agent connects to it.
    Address {
        kind: AddressKind,
        url: String,
        headers: Vec<(String, String)>,
        /// Whether the address is a secret itself, with its host.
        is_secret: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddressKind {
    Http,
    /// The older one, that few agents take.
    Sse,
}

/// A server that the agent was not told of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftOut {
    pub name: String,
    pub why: WhyLeftOut,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WhyLeftOut {
    /// The agent does not say that it takes servers of this kind.
    Kind(AddressKind),
    /// Agents would take its name for the name of this one, which is given.
    SameName(String),
    /// Its name begins as those of the tools of xmide, and it would pass for one of them.
    NameOfXmide,
}

/// Neither the values of variables and headers, nor what else can have a key in it: arguments,
/// and an address after its host.
impl fmt::Debug for UserServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = |of: &[(String, String)]| -> Vec<_> {
            of.iter().map(|(name, _)| name.clone()).collect()
        };
        let mut all = f.debug_struct("UserServer");
        all.field("name", &self.name);
        match &self.reached {
            Reached::Program { command, args, env } => all
                .field("command", command)
                .field("args", &format_args!("{} of them", args.len()))
                .field("env", &names(env)),
            Reached::Address {
                kind,
                url,
                headers,
                is_secret,
            } => {
                let url = Url::parse(url).ok().filter(|_| !is_secret);
                let host = url.as_ref().and_then(Url::host_str);
                all.field("kind", kind)
                    .field("host", &host)
                    .field("headers", &names(headers))
            }
        }
        .finish()
    }
}

impl UserServer {
    /// The values of its variables, or of its headers, and its address if that is a secret: whole,
    /// and its host and what comes after that alone, as agents say what did not answer.
    pub(crate) fn values(&self) -> impl Iterator<Item = &str> {
        let (named, address) = match &self.reached {
            Reached::Program { env, .. } => (env, None),
            Reached::Address {
                headers,
                url,
                is_secret,
                ..
            } => (headers, is_secret.then_some(url)),
        };
        let parts = address.into_iter().flat_map(|url| {
            let (_, rest) = url.split_once("://").unwrap_or_default();
            let (host, path) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
            // Many leave the port out.
            let host = host.split_once(':').map_or(host, |it| it.0);
            [url.as_str(), host, if path == "/" { "" } else { path }]
        });
        // Most programs have the same, which xmide puts there: what did not start would not be told.
        let is_program = matches!(self.reached, Reached::Program { .. });
        let named = named.iter();
        let named = named.filter(move |(name, _)| !is_program || name != "PATH");
        named.map(|(_, value)| value.as_str()).chain(parts)
    }

    /// As a session is asked for with it.
    pub(crate) fn declare(&self) -> Value {
        let list = |named: &[(String, String)]| -> Value {
            let named = named.iter();
            named
                .map(|(name, value)| json!({"name": name, "value": value}))
                .collect()
        };
        match &self.reached {
            // The only kind that has no `type`.
            Reached::Program { command, args, env } => {
                json!({"name": self.name, "command": command, "args": args, "env": list(env)})
            }
            Reached::Address {
                kind, url, headers, ..
            } => {
                json!({"type": kind.word(), "name": self.name, "url": url,
                    "headers": list(headers)})
            }
        }
    }
}

impl AddressKind {
    /// Its name in the protocol.
    fn word(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Sse => "sse",
        }
    }

    /// Whether the agent says that it takes servers of this kind.
    pub fn is_taken_by(self, agent: &AgentDetails) -> bool {
        agent.supports(&format!("mcpCapabilities.{}", self.word()))
    }
}

/// Which of `servers` an agent is given, in their order, and which not. It `takes` some kinds, and
/// is given servers of these `names` already. Of two that it would take for the same, the first is
/// given. A program is taken by every agent.
pub(crate) fn choose(
    servers: Vec<UserServer>,
    names: Vec<String>,
    takes: impl Fn(AddressKind) -> bool,
) -> (Vec<UserServer>, Vec<LeftOut>) {
    let mut names: Vec<_> = names.into_iter().map(|it| (folded(&it), it)).collect();
    let (mut given, mut left_out) = (Vec::new(), Vec::new());
    for server in servers {
        let name = folded(&server.name);
        let same = names.iter().find(|(it, _)| *it == name);
        let why = match (&server.reached, same) {
            _ if name.starts_with(OF_XMIDE) => WhyLeftOut::NameOfXmide,
            (Reached::Address { kind, .. }, _) if !takes(*kind) => WhyLeftOut::Kind(*kind),
            (_, Some((_, same))) => WhyLeftOut::SameName(same.clone()),
            _ => {
                names.push((name, server.name.clone()));
                given.push(server);
                continue;
            }
        };
        let name = server.name;
        left_out.push(LeftOut { name, why });
    }
    (given, left_out)
}

/// A name without what agents change in it: Codex has `_` for a space, and for `-` in the names of
/// tools. Upper and lower case are the same, as the user would not tell the two apart either.
fn folded(name: &str) -> String {
    let same = |it: char| match it {
        '-' => '_',
        it if it.is_whitespace() => '_',
        it => it,
    };
    name.to_lowercase().chars().map(same).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(name: &str) -> UserServer {
        UserServer {
            name: name.into(),
            reached: Reached::Program {
                command: "/bin/server".into(),
                args: vec!["--key".into(), "argued".into()],
                env: vec![("TOKEN".into(), "hush".into())],
            },
        }
    }

    fn address(name: &str, kind: AddressKind) -> UserServer {
        UserServer {
            name: name.into(),
            reached: Reached::Address {
                kind,
                url: "https://user:word@a.example/pathed?key=asked".into(),
                headers: vec![("Authorization".into(), "Bearer hush".into())],
                is_secret: false,
            },
        }
    }

    /// The names of what is given, and what is left out.
    fn chosen(
        servers: Vec<UserServer>,
        names: &[&str],
        takes: impl Fn(AddressKind) -> bool,
    ) -> (Vec<String>, Vec<(String, WhyLeftOut)>) {
        let names = names.iter().map(ToString::to_string).collect();
        let (given, left_out) = choose(servers, names, takes);
        let given = given.into_iter().map(|it| it.name).collect();
        let left_out = left_out.into_iter().map(|it| (it.name, it.why)).collect();
        (given, left_out)
    }

    #[test]
    fn a_kind_that_the_agent_does_not_take_is_left_out() {
        use AddressKind::{Http, Sse};
        let all = || vec![address("h", Http), program("p"), address("s", Sse)];
        let out = |name: &str, kind| (name.to_owned(), WhyLeftOut::Kind(kind));
        let given = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
        let is_http = |it| it == Http;
        assert_eq!(
            chosen(all(), &[], |_| true),
            (given(&["h", "p", "s"]), vec![])
        );
        assert_eq!(
            chosen(all(), &[], is_http),
            (given(&["h", "p"]), vec![out("s", Sse)])
        );
        assert_eq!(
            chosen(all(), &[], |_| false),
            (given(&["p"]), vec![out("h", Http), out("s", Sse)])
        );
        // One that is left out keeps its name from nobody.
        let both = vec![address("a", Sse), program("a")];
        assert_eq!(
            chosen(both, &[], is_http),
            (given(&["a"]), vec![out("a", Sse)])
        );
    }

    #[test]
    fn of_names_that_agents_take_for_the_same_the_first_is_given() {
        let same = |name: &str, other: &str| {
            let why = WhyLeftOut::SameName(other.into());
            (name.to_owned(), why)
        };
        for (one, other) in [
            ("git hub", "git_hub"),
            ("git\u{a0}hub", "git hub"),
            ("git-hub", "git_hub"),
            ("GitHub", "github"),
            ("\u{c9}t\u{e9}", "\u{e9}t\u{e9}"),
            ("a", "a"),
        ] {
            let both = vec![program(one), program(other), program("b")];
            let expected = (vec![one.into(), "b".into()], vec![same(other, one)]);
            assert_eq!(chosen(both, &[], |_| true), expected);
        }
        let (given, left_out) = chosen(vec![program("Look")], &["look"], |_| true);
        assert_eq!((given, left_out), (vec![], vec![same("Look", "look")]));
        let differ = vec![program("github"), program("github2"), program("git.hub")];
        assert_eq!(chosen(differ, &[], |_| true).1, []);
    }

    #[test]
    fn none_passes_for_the_tools_of_xmide() {
        for name in [
            "xmide-editor",
            "XMIDE-x",
            "xmide editor",
            "Xmide_",
            "xmide-",
        ] {
            let expected = (vec![], vec![(name.into(), WhyLeftOut::NameOfXmide)]);
            assert_eq!(chosen(vec![program(name)], &[], |_| true), expected);
        }
        let others = vec![program("xmide"), program("xmider"), program("my-xmide-x")];
        assert_eq!(chosen(others, &[], |_| true).1, []);
    }

    #[test]
    fn each_is_declared_as_the_protocol_has_it() {
        let named = |name: &str, value: &str| json!([{"name": name, "value": value}]);
        assert_eq!(
            program("p").declare(),
            json!({"name": "p", "command": "/bin/server", "args": ["--key", "argued"],
                "env": named("TOKEN", "hush")})
        );
        for (kind, word) in [(AddressKind::Http, "http"), (AddressKind::Sse, "sse")] {
            assert_eq!(
                address("a", kind).declare(),
                json!({"type": word, "name": "a",
                    "url": "https://user:word@a.example/pathed?key=asked",
                    "headers": named("Authorization", "Bearer hush")})
            );
        }
    }

    #[test]
    fn what_can_be_a_secret_is_not_printed() {
        let given = Given {
            tools: Vec::new(),
            servers: vec![program("p"), address("a", AddressKind::Http)],
            meta: Value::Null,
        };
        for printed in [format!("{given:?}"), format!("{given:#?}")] {
            for secret in ["hush", "argued", "word", "pathed", "asked"] {
                assert!(!printed.contains(secret), "{secret} in {printed}");
            }
            for told in ["/bin/server", "TOKEN", "a.example", "Authorization"] {
                assert!(printed.contains(told), "{told} not in {printed}");
            }
        }
    }

    #[test]
    fn the_path_of_the_user_is_no_secret() {
        let env = [("PATH", "/usr/bin:/bin"), ("KEY", "hush")];
        let env = env.map(|(name, value)| (name.into(), value.into()));
        let server = UserServer {
            name: "a".into(),
            reached: Reached::Program {
                command: "/bin/a".into(),
                args: Vec::new(),
                env: env.into(),
            },
        };
        assert_eq!(server.values().collect::<Vec<_>>(), ["hush"]);
        // A header of that name is another thing.
        let mut server = address("a", AddressKind::Http);
        if let Reached::Address { headers, .. } = &mut server.reached {
            headers[0].0 = "PATH".into();
        }
        assert_eq!(server.values().collect::<Vec<_>>(), ["Bearer hush"]);
    }

    #[test]
    fn an_address_that_is_a_secret_is_one_in_all_its_parts() {
        let of = |address: &str| {
            let mut server = address_of(address);
            if let Reached::Address { headers, .. } = &mut server.reached {
                headers.clear();
            }
            assert!(!format!("{server:?}").contains("a.example"), "{server:?}");
            server.values().map(str::to_owned).collect::<Vec<_>>()
        };
        let whole = "https://a.example:1/s/hush/mcp?x=1";
        assert_eq!(of(whole), [whole, "a.example", "/s/hush/mcp?x=1"]);
        assert_eq!(
            of("https://a.example?hush"),
            ["https://a.example?hush", "a.example", "?hush"]
        );
        // A / alone is in every path.
        let whole = "https://a.example/";
        assert_eq!(of(whole), [whole, "a.example", ""]);
        // One that is none is told, as it says what did not answer.
        let open = address("a", AddressKind::Http);
        assert_eq!(open.values().collect::<Vec<_>>(), ["Bearer hush"]);
    }

    /// One whose address is a secret.
    fn address_of(address: &str) -> UserServer {
        let mut server = self::address("a", AddressKind::Http);
        if let Reached::Address { url, is_secret, .. } = &mut server.reached {
            (*url, *is_secret) = (address.into(), true);
        }
        server
    }
}
