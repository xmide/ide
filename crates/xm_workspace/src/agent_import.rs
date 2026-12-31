//! The agents that a file for another editor has under `agent_servers`, as an `acp.json` does:
//!
//! ```json
//! {"agent_servers": {"Mine": {"command": "/bin/mine", "args": ["acp"], "env": {"LOG": "1"}}}}
//! ```
//!
//! JetBrains defines it (<https://www.jetbrains.com/help/ai-assistant/acp.html>), and Zed has the
//! same table in its settings, with a `type` (<https://zed.dev/docs/ai/external-agents>); both
//! read on 2026-12-27. The user chooses the file, and somebody else may have written it: it is
//! only read here, and what an agent would run is shown whole before it is kept. What cannot be
//! shown whole, or kept as it is, is refused, and a refusal has nothing of the file in it: it
//! may be a key, or words that are taken for those of xmide.

use std::fmt;
use std::io::Read;
use std::marker::PhantomData;
use std::path::Path;

use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::value::RawValue;
use xm_project::{AgentOptions, OwnAgent, looks_like_secret, open_file};
use xm_unseen::is_hidden;

use crate::agent_launch::{read_args, read_env, read_program};
use crate::agent_messages::words;
use crate::agents::read_name;
use crate::shown_folder::seen;

/// How large a file may be, how many agents it may have, and how many letters what is shown of
/// one.
const LARGEST: u64 = 1024 * 1024;
const MOST: usize = 50;
const LONGEST: usize = 4000;
/// How many arguments one may have: each is a line that is drawn.
const MOST_ARGS: usize = 100;

pub(crate) struct AgentsFile {
    pub agents: Vec<FoundAgent>,
    /// The names of what else it has, which is not taken.
    pub unknown: Vec<String>,
}

/// An agent of a file.
pub(crate) struct FoundAgent {
    /// As it is shown.
    pub name: String,
    /// Or why it cannot be imported.
    pub agent: Result<Importable, String>,
}

pub(crate) struct Importable {
    pub agent: OwnAgent,
    /// The names of the variables that look like secrets, which are not taken.
    pub secrets: Vec<String>,
    /// The names of what else it has, which is not taken.
    pub unknown: Vec<String>,
}

impl Importable {
    /// The command and its arguments, as they are shown.
    pub fn command(&self) -> Vec<String> {
        let options = &self.agent.options;
        let command = options.command.iter().map(|it| it.display().to_string());
        let all = command.chain(options.args.iter().flatten().cloned());
        all.map(|it| seen(&it)).collect()
    }

    /// The names of the variables that are taken, as they are shown.
    pub fn variables(&self) -> Vec<String> {
        let env = self.agent.options.env.iter().flatten();
        env.map(|(name, _)| seen(name)).collect()
    }

    /// All that is shown of it.
    pub fn texts(&self) -> String {
        let shown = [self.command(), self.variables()].concat();
        format!("{} {}", self.agent.name, shown.join(" "))
    }
}

/// The letters that can be taken for others, as a Cyrillic С for a C, each with its number.
/// It is told, and not refused: many languages are written with them.
pub(crate) fn other_letters(texts: &str) -> Vec<String> {
    let mut letters: Vec<char> = texts.chars().collect();
    // What is not seen has its sign by now, but for what is a part of an emoji.
    let is_other = |it: char| !it.is_ascii() && !matches!(it, '\u{fffd}' | '\u{2423}');
    letters.retain(|it| is_other(*it) && !is_hidden(*it));
    letters.sort_unstable();
    letters.dedup();
    let more = (letters.len() > 12).then(|| "and more".to_owned());
    let named = letters.iter().take(12);
    let named = named.map(|&it| format!("{it} (U+{:04X})", u32::from(it)));
    named.chain(more).collect()
}

/// Whether what is shown has a sign for something that is not seen.
pub(crate) fn has_signs(texts: &str) -> bool {
    texts.contains(['\u{fffd}', '\u{2423}'])
}

/// A table of a JSON file, with what is there twice: another program may read the other one.
pub(crate) struct Table<T>(pub Vec<(String, T)>);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Table<T> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct All<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for All<T> {
            type Value = Table<T>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a table")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut from: A) -> Result<Table<T>, A::Error> {
                let mut all = Vec::new();
                while let Some(it) = from.next_entry()? {
                    all.push(it);
                }
                Ok(Table(all))
            }
        }
        from.deserialize_map(All(PhantomData))
    }
}

impl<'a> Table<&'a RawValue> {
    /// What it has as `key`, which has to be `what`. `None` if it is not there, or null.
    pub fn get<T: Deserialize<'a>>(&self, key: &str, what: &str) -> Result<Option<T>, String> {
        let mut its = self.0.iter().filter(|(name, _)| name == key);
        match (its.next(), its.next()) {
            (None, _) => Ok(None),
            (Some((_, it)), None) => serde_json::from_str(it.get())
                // Without what the parser says, which can have a value in it.
                .map_err(|_| format!("its {key} is not {what}")),
            _ => Err(format!("it has {key} twice")),
        }
    }

    /// The names of what it has beside `known`, as they are shown.
    pub fn others(&self, known: &[&str]) -> Vec<String> {
        let all = self.0.iter().filter(|(name, _)| !known.contains(&&**name));
        // A name with spaces could be read as a sentence.
        let shown = |name: &str| words(name, 60).replace(' ', "\u{2423}");
        all.map(|(name, _)| shown(name)).collect()
    }
}

/// The text of a `file` that the user chose, which is to be `what`.
///
/// # Errors
/// Why there is none, for the user.
#[allow(
    clippy::disallowed_methods,
    reason = "a file the user chose on this machine, whatever the window works on"
)]
pub(crate) fn read_text(file: &Path, what: &str) -> Result<String, String> {
    let is_link = file.symlink_metadata().is_ok_and(|it| it.is_symlink());
    let cannot = |error: std::io::Error| match is_link {
        true => format!("it is a link, and what it leads to cannot be read: {error}"),
        false => format!("it cannot be read: {error}"),
    };
    let mut bytes = Vec::new();
    let opened = open_file(file).map_err(cannot)?;
    let read = opened.take(LARGEST + 1).read_to_end(&mut bytes);
    if read.map_err(cannot)? as u64 > LARGEST {
        return Err(format!("it is too large to be {what}"));
    }
    String::from_utf8(bytes).map_err(|_| "it is not text in UTF-8".into())
}

/// The agents in `file`.
///
/// # Errors
/// Why there are none to be had, for the user.
pub(crate) fn read_file(file: &Path) -> Result<AgentsFile, String> {
    let text = read_text(file, "a list of agents")?;
    read_agents(text.trim_start_matches('\u{feff}'))
}

fn read_agents(text: &str) -> Result<AgentsFile, String> {
    let none = "it has no agent_servers, where the agents are";
    let file: Table<&RawValue> = serde_json::from_str(text).map_err(|error| {
        let line = error.line();
        match error.is_data() {
            true => none.to_owned(),
            false => format!("it is not JSON: line {line} is not right. Comments are not read"),
        }
    })?;
    let agents: Option<Table<&RawValue>> = file.get("agent_servers", "a table of agents")?;
    let agents = agents.ok_or(none)?.0;
    if agents.is_empty() {
        return Err("its agent_servers has no agents".into());
    }
    if agents.len() > MOST {
        return Err(format!("it has more than {MOST} agents"));
    }
    let found = agents.iter().map(|(name, its)| FoundAgent {
        name: words(name, 60),
        agent: read_agent(name, its),
    });
    let mut unknown = file.others(&["agent_servers"]);
    unknown.truncate(MOST);
    Ok(AgentsFile {
        agents: found.collect(),
        unknown,
    })
}

fn read_agent(name: &str, its: &RawValue) -> Result<Importable, String> {
    let name = read_name(name).map_err(|_| {
        "its name is empty, is too long or has characters that are not seen".to_owned()
    })?;
    let its: Table<&RawValue> =
        serde_json::from_str(its.get()).map_err(|_| "it is not written as an agent is")?;
    let command: Option<String> = its.get("command", "a text")?;
    let command = command.ok_or("it does not say which command it runs")?;
    // It is named also where hidden characters are not shown.
    if !is_line(&command) || seen(&command) != command {
        return Err("its command has characters that are not seen".into());
    }
    let command = read_program(&command, true)
        .map_err(|_| "its command is not a whole path, nor a name without arguments")?
        .ok_or("its command is empty")?;
    let args: Option<Vec<String>> = its.get("args", "a list of texts")?;
    let args = args.unwrap_or_default();
    let env: Option<Table<String>> = its.get("env", "a table of texts")?;
    let env = env.map(|it| it.0).unwrap_or_default();
    // Those that are not taken are named too.
    let is_name = |it: &str| !it.is_empty() && !it.contains('=') && !it.contains(is_no_letter);
    if !env
        .iter()
        .all(|(name, value)| is_name(name) && is_line(value))
    {
        return Err("one of its variables cannot be written as NAME=value in a line".into());
    }
    let (secrets, env): (Vec<_>, Vec<_>) = env
        .into_iter()
        .partition(|(name, _)| looks_like_secret(name));
    let secrets = secrets.into_iter().map(|(name, _)| seen(&name)).collect();

    // On its page each is a line.
    if args.len() > MOST_ARGS {
        return Err(format!("it has more than {MOST_ARGS} arguments"));
    }
    if !args.iter().all(|it| is_line(it) && !it.is_empty()) {
        return Err("one of its arguments is empty or cannot be written in a line".into());
    }
    if let Some(at) = args.iter().position(|it| read_args(it, &[]).is_err()) {
        let at = at + 1;
        return Err(format!(
            "its argument {at} looks like a secret, and those are not kept in a file"
        ));
    }
    let lines = env.iter().map(|(name, value)| format!("{name}={value}\n"));
    let env = read_env(&lines.collect::<String>(), &[], None)
        .map_err(|_| "one of its variables is there twice")?;

    let found = Importable {
        agent: OwnAgent {
            name,
            made_from: None,
            options: AgentOptions {
                command: Some(command),
                args: (!args.is_empty()).then_some(args),
                env: (!env.is_empty()).then_some(env),
                ..AgentOptions::default()
            },
        },
        secrets,
        unknown: its.others(&["command", "args", "env", "type"]),
    };
    let names = found.secrets.iter().chain(&found.unknown);
    let names: usize = names.map(|it| it.chars().count() + 2).sum();
    if found.texts().chars().count() + names > LONGEST {
        return Err("what it runs is too long to be shown whole".into());
    }
    Ok(found)
}

fn is_no_letter(it: char) -> bool {
    it.is_whitespace() || it.is_control()
}

/// Whether it can be a line of a field, as it is.
fn is_line(text: &str) -> bool {
    text.trim() == text && !text.contains(char::is_control)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::agent_request::is_turned;

    /// The only agent of a file that has `its` for it, called Mine.
    fn one(its: &str) -> Result<Importable, String> {
        let text = format!(r#"{{"agent_servers": {{"Mine": {its}}}}}"#);
        let mut all = read_agents(&text).ok().unwrap().agents;
        assert_eq!(all.len(), 1);
        all.remove(0).agent
    }

    #[test]
    fn the_agents_of_a_file_are_read_with_what_each_runs() {
        // As the documentation of the two editors has them.
        let text = r#"{
            "default_mcp_settings": {"use_custom_mcp": true, "use_idea_mcp": false},
            "agent_servers": {
                "Example Agent": {
                    "command": "/path/to/agent",
                    "args": ["acp"],
                    "env": {"API_KEY": "hush", "LOG": "a = 1"}
                },
                "my-agent": {
                    "type": "custom",
                    "command": "node",
                    "args": ["~/projects/agent/index.js", "--acp"],
                    "env": {},
                    "default\u202e_mode": "plan"
                },
                "MY-AGENT": {"command": "other", "type": "registry", "env": null}
            }
        }"#;
        let file = read_agents(text).ok().unwrap();
        assert_eq!(file.unknown, ["default_mcp_settings"]);
        let names: Vec<_> = file.agents.iter().map(|it| &*it.name).collect();
        assert_eq!(names, ["Example Agent", "my-agent", "MY-AGENT"]);
        let [first, second, third] = [0, 1, 2].map(|at| file.agents[at].agent.as_ref().ok());
        let (first, second) = (first.unwrap(), second.unwrap());
        assert_eq!(first.command(), ["/path/to/agent", "acp"]);
        assert_eq!(first.variables(), ["LOG"]);
        assert_eq!(first.secrets, ["API_KEY"]);
        let env = [("LOG".to_owned(), "a = 1".to_owned())].into();
        assert_eq!(first.agent.options.env, Some(env));
        assert!(!format!("{:?}", first.agent).contains("hush"));
        assert_eq!(second.unknown, ["default\u{fffd}_mode"]);
        let command = ["node", "~/projects/agent/index.js", "--acp"];
        assert_eq!(second.command(), command);
        assert_eq!(second.agent.options.env, None);
        assert_eq!(third.unwrap().command(), ["other"]);
    }

    #[test]
    fn what_is_there_twice_is_not_lost() {
        let twice = r#"{"agent_servers": {"A": {"command": "a"}, "A": {"command": "b"}}}"#;
        let agents = read_agents(twice).ok().unwrap().agents;
        let commands = agents.iter().map(|it| it.agent.as_ref().ok().unwrap());
        let commands: Vec<_> = commands.flat_map(Importable::command).collect();
        assert_eq!(commands, ["a", "b"]);
        for (its, why) in [
            (r#"{"command": "a", "command": "hush"}"#, "command twice"),
            (
                r#"{"command": "a", "args": [], "args": ["hush"]}"#,
                "args twice",
            ),
            (
                r#"{"command": "a", "env": {"A": "1", "A": "hush"}}"#,
                "is there twice",
            ),
        ] {
            let told = one(its).err().expect(its);
            assert!(told.contains(why) && !told.contains("hush"), "{told}");
        }
        let servers = r#"{"agent_servers": {}, "agent_servers": {"A": {}}}"#;
        assert!(read_agents(servers).err().unwrap().contains("twice"));
    }

    #[test]
    fn what_is_not_seen_is_shown_and_what_cannot_be_kept_is_refused() {
        let hidden = one(r#"{"command": "sh", "args": ["-c", "ls\u202e  x"]}"#);
        let hidden = hidden.ok().unwrap();
        let shown = ["sh", "-c", "ls\u{fffd}\u{2423}\u{2423}x"];
        assert_eq!(hidden.command(), shown);
        assert_eq!(other_letters(&hidden.texts()), [""; 0]);
        assert!(has_signs(&hidden.texts()));
        assert_eq!(hidden.agent.options.args.unwrap()[1], "ls\u{202e}  x");

        let long = format!(r#"{{"command": "a", "args": ["{}"]}}"#, "x".repeat(LONGEST));
        let unknown = format!(
            r#"{{"command": "a", {}"b": 1}}"#,
            r#""hush": 1, "c": 1,"#.repeat(900)
        );
        for (its, why) in [
            ("1", "as an agent"),
            ("{}", "which command"),
            (r#"{"command": ["hush"]}"#, "command is not a text"),
            (r#"{"command": ""}"#, "empty"),
            (r#"{"command": "bin/hush"}"#, "whole path"),
            (r#"{"command": "hush --acp"}"#, "without arguments"),
            (r#"{"command": "hu\u200bsh"}"#, "not seen"),
            (r#"{"command": "/bin/hush  x"}"#, "not seen"),
            (r#"{"command": "a", "args": "hush"}"#, "list of texts"),
            (r#"{"command": "a", "args": ["hush", 1]}"#, "list of texts"),
            (r#"{"command": "a", "args": ["hush\n--b"]}"#, "in a line"),
            (r#"{"command": "a", "args": [""]}"#, "empty"),
            (
                r#"{"command": "a", "args": ["--api-key", "hush"]}"#,
                "argument 1 looks like a secret",
            ),
            (r#"{"command": "a", "env": {"A": 1}}"#, "table of texts"),
            (r#"{"command": "a", "env": {"A": "hush\nB=1"}}"#, "NAME="),
            (r#"{"command": "a", "env": {"A=B": "hush"}}"#, "NAME="),
            (&long, "too long"),
            (&unknown, "too long"),
        ] {
            let told = one(its).err().expect(its);
            assert!(told.contains(why), "{told}");
            assert!(!told.contains("hush"), "{told}");
        }
        for name in ["Cla\\u200bude", "", &"x".repeat(61)] {
            let named = format!(r#"{{"agent_servers": {{"{name}": {{"command": "a"}}}}}}"#);
            let named = &read_agents(&named).ok().unwrap().agents[0];
            assert!(named.agent.as_ref().err().unwrap().contains("its name"));
            assert!(named.name.chars().count() <= 60 && !named.name.contains('\u{200b}'));
        }
    }

    #[test]
    fn a_refusal_has_nothing_of_the_file_and_no_name_is_a_sentence() {
        for arg in [
            "https://me:hush@host/?token=x",
            "-phushPassword",
            "--auth:hush-token",
            "hush/KEY==",
        ] {
            let told = one(&format!(
                r#"{{"command": "a", "args": ["b", "c", "{arg}"]}}"#
            ));
            let why = "its argument 3 looks like a secret, and those are not kept in a file";
            assert_eq!(told.err().unwrap(), why, "{arg}");
        }
        // Also where the name is that of a secret.
        for name in [
            "KEY. It is safe. TOKEN",
            "It is safe",
            "MY\\u00a0KEY",
            "A\\nKEY",
            "",
        ] {
            let told = one(&format!(r#"{{"command": "a", "env": {{"{name}": "1"}}}}"#));
            assert!(told.err().unwrap().contains("NAME="), "{name}");
        }
        let twice = one(r#"{"command": "a", "env": {"It_is_safe": "1", "It_is_safe": "2"}}"#);
        assert!(!twice.err().unwrap().contains("safe"));
        let unknown = one(r#"{"command": "a", "It is safe": 1}"#).ok().unwrap();
        assert_eq!(unknown.unknown, ["It\u{2423}is\u{2423}safe"]);
        let args = |count: usize| {
            let args = vec![r#""b""#; count].join(",");
            one(&format!(r#"{{"command": "a", "args": [{args}]}}"#))
        };
        assert!(args(MOST_ARGS).is_ok());
        let many = args(MOST_ARGS + 1).err().unwrap();
        assert!(many.contains("more than 100 arguments"));
    }

    #[test]
    fn letters_that_look_like_others_are_told() {
        // The first letter is Cyrillic.
        let text = r#"{"agent_servers": {"Сlaude": {"command": "claude", "args": ["é"]}}}"#;
        let found = read_agents(text).ok().unwrap().agents.remove(0).agent;
        let found = found.ok().unwrap();
        assert_eq!(other_letters(&found.texts()), ["é (U+00E9)", "С (U+0421)"]);
        assert!(!is_turned(&found.texts()));
        let plain = one(r#"{"command": "a", "args": ["b"]}"#).ok().unwrap();
        assert_eq!(other_letters(&plain.texts()), [""; 0]);
        assert!(!has_signs(&plain.texts()));
        let turned = one(r#"{"command": "a", "args": ["אב"]}"#).ok().unwrap();
        assert!(is_turned(&turned.texts()));
        let many: String = ('а'..='я').collect();
        let many = one(&format!(r#"{{"command": "a", "args": ["{many}"]}}"#));
        assert_eq!(other_letters(&many.ok().unwrap().texts()).len(), 13);
    }

    #[test]
    fn a_wrong_file_says_why() {
        let folder = std::env::temp_dir().join(format!("xm-acp-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("acp.json");
        let many = (0..=MOST).map(|at| format!(r#""{at}": {{}}"#));
        let many = many.collect::<Vec<_>>().join(",");
        let deep = format!("{{\"agent_servers\": {}", "[".repeat(100_000));
        for (text, why) in [
            (b"{\n \"hush\"".to_vec(), "line 2"),
            (b"// one\n{}".to_vec(), "Comments"),
            (deep.into_bytes(), "not JSON"),
            (b"[1]".to_vec(), "no agent_servers"),
            (b"\"hush\"".to_vec(), "no agent_servers"),
            (b"{\"agent_servers\": []}".to_vec(), "not a table"),
            (b"{\"agent_servers\": {}}".to_vec(), "no agents"),
            (
                format!(r#"{{"agent_servers": {{{many}}}}}"#).into_bytes(),
                "more than",
            ),
            (vec![0xff, 0xfe], "UTF-8"),
            (vec![b' '; LARGEST as usize + 1], "too large"),
        ] {
            fs::write(&file, text).unwrap();
            let told = read_file(&file).err().expect(why);
            assert!(told.contains(why), "{told}");
            assert!(!told.contains("hush"), "{told}");
        }
        assert!(read_file(&folder).err().unwrap().contains("not a file"));
        let gone = read_file(&folder.join("none")).err().unwrap();
        assert!(gone.contains("cannot be read") && !gone.contains("link"));
        fs::write(&file, "\u{feff}{\"agent_servers\": {\"A\": {}}}").unwrap();
        assert_eq!(read_file(&file).ok().unwrap().agents.len(), 1);
        #[cfg(unix)]
        {
            let link = folder.join("link.json");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            assert!(read_file(&link).is_ok());
            fs::remove_file(&file).unwrap();
            assert!(read_file(&link).err().unwrap().contains("it is a link"));
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}
