//! `contributes.agents.mcp-json`: what an agent does that starts the servers of a project's `.mcp.json`
//! by itself (decision-148). Only where it does, and only what its maker says or its source shows: with
//! `leave-out` xmide relies on it that the agent starts none that it was told not to.

use serde::Deserialize;

use super::{ManifestError, check_line, invalid};

/// How many keys lead to the names, and how long each is, and the name of a program.
const MOST_KEYS: usize = 10;
const LONGEST: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentMcpJsonContribution {
    /// It reads the file of every folder above that of the chat too.
    pub above: bool,
    /// It starts none before the user said yes, or trusted the folder, in its own interface, and does
    /// not ask for that in a chat.
    pub own_yes: bool,
    /// How it is told not to start some of them.
    pub leave_out: Option<AgentLeaveOut>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentLeaveOut {
    /// Where a list of their names goes in `_meta` of the request for a session: these keys, each in the
    /// one before.
    pub meta: Vec<String>,
    /// The program that does it, as it names itself in its answer to `initialize`.
    pub by: String,
    /// The first version of it that does.
    pub from: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub(super) struct RawMcpJson {
    above: Option<bool>,
    own_yes: Option<bool>,
    leave_out: Option<AgentLeaveOut>,
}

/// `reads` is what is said of whether the agent reads the file.
pub(super) fn check_mcp_json(
    field: &dyn Fn(&str) -> String,
    raw: RawMcpJson,
    reads: Option<bool>,
) -> Result<AgentMcpJsonContribution, ManifestError> {
    if reads != Some(true) {
        let message = "is of an agent that reads the file itself: it needs reads-mcp-json = true";
        return Err(invalid(field(""), message));
    }
    let own_yes = raw.own_yes.unwrap_or_default();
    if let Some(its) = &raw.leave_out {
        if own_yes {
            let message =
                "is not for an agent that waits for a yes of its own: it would start none";
            return Err(invalid(field(".leave-out"), message));
        }
        let is_key = |it: &String| !it.is_empty() && it.len() <= LONGEST;
        if its.meta.is_empty() || its.meta.len() > MOST_KEYS || !its.meta.iter().all(is_key) {
            let message = format!("must be 1 to {MOST_KEYS} keys, each of 1 to {LONGEST} letters");
            return Err(invalid(field(".leave-out.meta"), message));
        }
        check_line(field(".leave-out.by"), &its.by, LONGEST)?;
        let is_number = |it: &str| it.parse::<u32>().is_ok() && !it.starts_with('+');
        if its.from.split('.').count() != 3 || !its.from.split('.').all(is_number) {
            let message = "must be a version of three numbers, as 1.2.3";
            return Err(invalid(field(".leave-out.from"), message));
        }
    }
    Ok(AgentMcpJsonContribution {
        above: raw.above.unwrap_or_default(),
        own_yes,
        leave_out: raw.leave_out,
    })
}

#[cfg(test)]
mod tests {
    use super::super::Manifest;
    use super::*;

    const LEAVES_OUT: &str =
        "leave-out = { meta = [\"a\", \"b\"], by = \"acme\", from = \"1.2.3\" }\n";

    fn parse(reads: &str, text: &str) -> Result<AgentMcpJsonContribution, ManifestError> {
        let text = format!(
            r#"
id = "acme.agents"
name = "Agents"
version = "0.1.0"
api_version = "0.1"
capabilities = ["process"]
[[contributes.agents]]
id = "one"
name = "One"
program = "one"
{reads}
[contributes.agents.mcp-json]
{text}"#
        );
        Manifest::parse(&text).map(|it| it.agents[0].mcp_json.clone().unwrap())
    }

    #[test]
    fn it_is_said_how_an_agent_is_told_not_to_start_some() {
        let reads = "reads-mcp-json = true";
        let its = parse(reads, &format!("above = true\n{LEAVES_OUT}")).unwrap();
        let leave_out = AgentLeaveOut {
            meta: vec!["a".into(), "b".into()],
            by: "acme".into(),
            from: "1.2.3".into(),
        };
        let expected = AgentMcpJsonContribution {
            above: true,
            own_yes: false,
            leave_out: Some(leave_out),
        };
        assert_eq!(its, expected);
        let its = parse(reads, "own-yes = true").unwrap();
        assert!(its.own_yes && !its.above && its.leave_out.is_none());
    }

    #[test]
    fn what_cannot_be_is_refused() {
        for reads in ["", "reads-mcp-json = false"] {
            let error = parse(reads, "above = true").unwrap_err().to_string();
            assert!(error.contains("needs reads-mcp-json = true"), "{error}");
        }
        let changed = |from: &str, to: &str| {
            assert!(LEAVES_OUT.contains(from));
            LEAVES_OUT.replace(from, to)
        };
        for (text, about) in [
            (
                format!("own-yes = true\n{LEAVES_OUT}"),
                "mcp-json.leave-out",
            ),
            (changed("[\"a\", \"b\"]", "[]"), "leave-out.meta"),
            (changed("\"b\"", "\"\""), "leave-out.meta"),
            (changed("acme", ""), "leave-out.by"),
            (changed("1.2.3", "1.2"), "leave-out.from"),
            (changed("1.2.3", "1.2.3-beta"), "leave-out.from"),
            (changed("1.2.3", "1.+2.3"), "leave-out.from"),
            (changed(", from = \"1.2.3\"", ""), "from"),
            ("own_yes = true".into(), "own_yes"),
        ] {
            let error = parse("reads-mcp-json = true", &text).unwrap_err();
            assert!(error.to_string().contains(about), "{text}: {error}");
        }
    }
}
