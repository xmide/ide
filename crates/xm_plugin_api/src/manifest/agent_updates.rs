//! `contributes.agents.updates`: where the newest version of an agent is found, and how it is updated
//! (decision-158).
//!
//! It makes xmide ask a server and offer to run a program. So a server cannot be named, only a package
//! of one that xmide knows, and the program is the agent's own.

use serde::Deserialize;

use super::agents::check_variable;
use super::{ManifestError, check_seen, invalid};

/// How long a channel may be, and the name of a package, as npm has it.
const LONGEST_CHANNEL: usize = 60;
const LONGEST_PACKAGE: usize = 214;
/// How many arguments the update may have.
const MOST_ARGS: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentUpdatesContribution {
    /// The package of npm that has the agent's own command, not its adapter.
    pub npm: String,
    /// The channel of it whose version is the newest: what npm calls a tag.
    pub channel: String,
    /// The arguments with which the agent's own program updates itself, in whichever way it was
    /// installed. Empty if its plugin does not say.
    pub run: Vec<String>,
    /// The variable with which the user keeps the agent from being updated.
    pub blocked_by: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub(super) struct RawUpdates {
    npm: String,
    channel: Option<String>,
    run: Option<Vec<String>>,
    blocked_by: Option<String>,
}

pub(super) fn check_updates(
    field: &dyn Fn(&str) -> String,
    raw: RawUpdates,
) -> Result<AgentUpdatesContribution, ManifestError> {
    if !is_package(&raw.npm) {
        let message = format!(
            "{:?} must be the name of a package of npm, as @scope/name or name, in lowercase",
            raw.npm
        );
        return Err(invalid(field("npm"), message));
    }
    let channel = raw.channel.unwrap_or_else(|| "latest".into());
    let is_plain = |it: char| it.is_ascii_alphanumeric() || "._-".contains(it);
    if channel.is_empty() || channel.len() > LONGEST_CHANNEL || !channel.chars().all(is_plain) {
        let message = format!("must be 1 to {LONGEST_CHANNEL} letters, digits, '.', '_' or '-'");
        return Err(invalid(field("channel"), message));
    }
    // Without any the program would do what it always does.
    if let Some(run) = raw
        .run
        .as_ref()
        .filter(|it| it.is_empty() || it.len() > MOST_ARGS)
    {
        let message = format!("must have 1 to {MOST_ARGS} arguments, not {}", run.len());
        return Err(invalid(field("run"), message));
    }
    let run = raw.run.unwrap_or_default();
    for (at, arg) in run.iter().enumerate() {
        check_seen(&format!("{}[{at}]", field("run")), arg)?;
    }
    if let Some(name) = &raw.blocked_by {
        check_variable(field("blocked-by"), name)?;
    }
    Ok(AgentUpdatesContribution {
        npm: raw.npm,
        channel,
        run,
        blocked_by: raw.blocked_by,
    })
}

/// Whether npm takes `name` for a new package. It is a part of an address: with these characters it
/// can be no other place of the server.
fn is_package(name: &str) -> bool {
    let is_part = |it: &str| {
        let is_plain =
            |it: char| it.is_ascii_lowercase() || it.is_ascii_digit() || "._-".contains(it);
        !it.is_empty() && !it.starts_with(['.', '_']) && it.chars().all(is_plain)
    };
    let its = match name.strip_prefix('@') {
        Some(scoped) => scoped
            .split_once('/')
            .is_some_and(|(scope, it)| is_part(scope) && is_part(it)),
        None => is_part(name),
    };
    its && name.len() <= LONGEST_PACKAGE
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

    fn parse(text: &str) -> Result<AgentUpdatesContribution, ManifestError> {
        let text = format!("{HEAD}[contributes.agents.updates]\n{text}");
        Manifest::parse(&text).map(|it| it.agents[0].updates.clone().unwrap())
    }

    #[test]
    fn a_package_is_enough_and_the_rest_can_be_said() {
        let some = parse("npm = 'one'").unwrap();
        assert_eq!((&*some.npm, &*some.channel), ("one", "latest"));
        assert!(some.run.is_empty() && some.blocked_by.is_none());
        let all = parse(
            "npm = '@one-1/two.x_y'\nchannel = 'stable'\nrun = ['self', 'update']\n\
             blocked-by = 'NO_UPDATES'",
        );
        let all = all.unwrap();
        assert_eq!((&*all.npm, &*all.channel), ("@one-1/two.x_y", "stable"));
        assert_eq!(all.run, ["self", "update"]);
        assert_eq!(all.blocked_by.as_deref(), Some("NO_UPDATES"));
        assert_eq!(Manifest::parse(HEAD).unwrap().agents[0].updates, None);
    }

    #[test]
    fn no_other_place_can_be_asked() {
        let long = "a".repeat(215);
        for name in [
            "",
            "One",
            "a/b",
            "@a",
            "@/b",
            "@a/",
            "@a/b/c",
            "@a/../b",
            "..",
            ".a",
            "_a",
            "a?b",
            "a#b",
            "a%2fb",
            "a b",
            "a\\\\b",
            "a@1",
            "\u{430}",
            "https://a.example",
            &long,
        ] {
            let Err(ManifestError::Invalid { field, message }) =
                parse(&format!("npm = \"{name}\""))
            else {
                panic!("{name}");
            };
            assert_eq!(field, "contributes.agents[0].updates.npm");
            assert!(message.contains("a package of npm"), "{message}");
        }
    }

    #[test]
    fn what_makes_no_sense_is_refused() {
        let many = ["'a'"; 11].join(", ");
        for (line, key) in [
            ("channel = ''".to_owned(), "channel"),
            ("channel = 'a/b'".into(), "channel"),
            ("run = []".into(), "run"),
            (format!("run = [{many}]"), "run"),
            ("run = ['a', \"b\\u200B\"]".into(), "run[1]"),
            ("run = [\"a\\nb\"]".into(), "run[0]"),
            ("blocked-by = 'A=B'".into(), "blocked-by"),
        ] {
            match parse(&format!("npm = 'one'\n{line}")) {
                Err(ManifestError::Invalid { field, .. }) => {
                    assert_eq!(field, format!("contributes.agents[0].updates.{key}"));
                }
                other => panic!("{line}: {other:?}"),
            }
        }
        for (text, word) in [
            ("channel = 'latest'", "npm"),
            ("npm = 'one'\nurl = 'https://a.example'", "url"),
            ("npm = 'one'\nrun = 'one update'", "run"),
        ] {
            let why = parse(text).unwrap_err().to_string();
            assert!(why.contains(word), "{why}");
        }
    }
}
