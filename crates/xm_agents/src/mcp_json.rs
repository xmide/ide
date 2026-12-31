//! What an agent that starts the servers of a project's `.mcp.json` by itself does about them, as its
//! plugin says (decision-148).

use serde_json::{Value, json};

use crate::greeting::AgentDetails;
use crate::updates::numbers;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct McpJsonRules {
    /// It reads the file of every folder above that of the chat too.
    pub above: bool,
    /// It starts none before the user said yes, or trusted the folder, in its own interface, and does
    /// not ask for that in a chat.
    pub own_yes: bool,
    /// How it is told not to start some of them.
    pub leave_out: Option<LeaveOut>,
}

/// How a session is asked for whose agent does not start some of the servers of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeaveOut {
    /// Where their names go in `_meta`: a list at the end of these keys, each in the one before.
    pub meta: Vec<String>,
    /// The program that does it, as it names itself, and since which version.
    pub by: String,
    pub from: String,
}

impl LeaveOut {
    /// Whether this one does it. An older one, or another program that the user chose, would start them
    /// all without a word.
    pub fn is_done_by(&self, agent: &AgentDetails) -> bool {
        let info = agent.info.as_ref().filter(|it| it.name == self.by);
        info.is_some_and(|it| is_at_least(&it.version, &self.from))
    }

    /// What a request has in `_meta` for these `names`.
    pub fn write(&self, names: &[String]) -> Value {
        let keys = self.meta.iter().rev();
        keys.fold(json!(names), |its, key| json!({ key: its }))
    }
}

/// Whether `version` is `from` or came after it. One of before a release, as `1.2.0-beta.1`, is older
/// than that.
fn is_at_least(version: &str, from: &str) -> bool {
    let (released, is_before) = match version.split_once('-') {
        Some((released, _)) => (released, true),
        None => (version, false),
    };
    let both = numbers(released).zip(numbers(from));
    both.is_some_and(|(its, from)| its > from || its == from && !is_before)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::greeting::Implementation;

    fn rules() -> LeaveOut {
        LeaveOut {
            meta: ["a", "b"].map(str::to_owned).into(),
            by: "acme".into(),
            from: "0.103.0".into(),
        }
    }

    #[test]
    fn only_that_program_from_that_version_does_it() {
        let of = |name: &str, version: &str| {
            let agent = AgentDetails {
                capabilities: Value::Null,
                info: Some(Implementation {
                    name: name.into(),
                    title: None,
                    version: version.into(),
                }),
                auth_methods: Vec::new(),
                meta: Value::Null,
            };
            let unnamed = AgentDetails {
                info: None,
                ..agent.clone()
            };
            assert!(!rules().is_done_by(&unnamed));
            rules().is_done_by(&agent)
        };
        for (version, is) in [
            ("0.103.0", true),
            ("0.120.2-preview.9", true),
            ("1.0.0", true),
            ("0.102.9", false),
            ("0.103.0-preview.1", false),
            ("0.103", false),
            ("v0.104.0", false),
            ("", false),
        ] {
            assert_eq!(of("acme", version), is, "{version}");
        }
        assert!(!of("other", "0.103.0"));
    }

    #[test]
    fn the_names_go_where_the_agent_looks_for_them() {
        let names = ["one".to_owned(), "t\"wo".to_owned()];
        let expected = json!({"a": {"b": ["one", "t\"wo"]}});
        assert_eq!(rules().write(&names), expected);
    }
}
