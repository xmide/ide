//! Commands that the files of a project name and an agent runs by itself, as the hooks in the settings
//! of Claude Code (decision-161): without a question in a chat, though somebody else may have written
//! them. The question about the folder says only that there can be some, and is asked once. So before
//! there is a session the user is asked about those that are there, all at once.
//!
//! - Where they are is said by the plugin of the agent (`project-commands` in its manifest).
//! - The question has each command whole, as the file has it. If not all of them fit it has none, only how
//!   many there are and where: the project would choose which are seen. Of a variable whose name is that
//!   of a secret it has only the name. The user can look into the file, which is named.
//! - A yes is for that agent and for exactly those commands ([`xm_project::AcceptedServers`]): with one
//!   more, or another, the user is asked again. Not if a script changes that a command starts. It goes
//!   with the trust of the folder.
//! - With a no there is no chat, as there is no way to leave out those of the project alone.
//! - The files are read again after the answer, and right before the session is asked for.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{AppContext, AsyncApp, WeakEntity};
use serde_json::Value;
use xm_project::{RealFolder, looks_like_secret, repository_roots};

use super::AgentChat;
use super::connectors::{Look, NotGiven, WhyNotGiven};
use super::project_servers::OfProject;
use crate::agent_import::read_text;
use crate::agent_request::is_turned;
use crate::agents::quoted;
use crate::connector_import::FoundServer;
use crate::secrets::Secret;
use crate::shown_folder::ShownFolder;
use crate::ssh_question::Words;

/// A file of JSON of a project that names commands which an agent runs by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectCommands {
    /// From the folder of the chat.
    pub file: String,
    /// Where in it the commands are: keys, each in the one before, with a dot between them. `*` is every
    /// key of a table, or everything in a list.
    pub commands: Vec<String>,
    /// The variables that the agent sets for itself, in the same form.
    pub variables: Vec<String>,
    /// It is read from the root of the repository too.
    pub repository: bool,
}

impl ProjectCommands {
    fn places(&self) -> [(&[String], bool); 2] {
        [(&self.commands, false), (&self.variables, true)]
    }
}

/// The folder of a chat, and those above it that can have a file of the project for it.
pub(super) struct Folders {
    pub own: RealFolder,
    /// The roots of the repository.
    roots: Vec<PathBuf>,
}

impl Folders {
    pub fn of(folder: &Path) -> std::io::Result<Self> {
        let own = RealFolder::of(folder)?;
        // That of the user has their own settings, which no project wrote.
        let is_home = |it: &PathBuf| std::env::home_dir().is_some_and(|home| home == *it);
        let mut roots = repository_roots(own.path());
        roots.retain(|it| !is_home(it) && it != own.path());
        Ok(Self { own, roots })
    }

    /// The files of this name that there are, also of the repository if that counts, and the folder of
    /// each. A link that leads nowhere is one.
    pub fn files(&self, name: &str, repository: bool) -> Vec<(&Path, PathBuf)> {
        let roots = self.roots.iter().filter(|_| repository);
        let all = [self.own.path()]
            .into_iter()
            .chain(roots.map(PathBuf::as_path));
        let all = all.map(|it| (it, it.join(name)));
        all.filter(|(_, file)| !is_missing(file)).collect()
    }
}

/// One that is there.
pub(super) struct Found {
    /// The keys that lead to it, for the user.
    name: String,
    pub value: Value,
    is_variable: bool,
}

impl Found {
    /// A line for the question, and whether all of it is in that.
    fn shown(&self) -> (String, bool) {
        let text = match self.command() {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        if !self.is_variable {
            // Also one that looks like a secret: it would be a way to hide it.
            return (format!("{}: {text}", self.name), true);
        }
        let (_, name) = self.name.split_once('.').unwrap_or(("", &self.name));
        // By the name alone, as the project chooses the value, and could have it look like one.
        match looks_like_secret(name) {
            true => (format!("{name}=(not shown: it looks like a secret)"), false),
            false => (format!("{name}={text}"), true),
        }
    }

    /// Its command, if nothing else that is there says what runs, else all of it.
    fn command(&self) -> &Value {
        let says_no_more = |(key, value): (&String, &Value)| match value {
            Value::Bool(_) | Value::Number(_) | Value::Null => true,
            Value::Array(its) => key == "args" && its.is_empty(),
            Value::String(kind) => key == "command" || (key == "type" && kind == "command"),
            Value::Object(_) => false,
        };
        let its = self.value.as_object();
        let its = its.filter(|it| it.iter().all(says_no_more));
        let command = its.and_then(|it| it.get("command"));
        command.filter(|it| it.is_string()).unwrap_or(&self.value)
    }
}

/// What is at `keys` of `value`, which is called `name`. Where a file has something else than the keys
/// say, it is all that is there: the agent may have a new form for it.
fn find(value: &Value, keys: &[&str], name: &str, is_variable: bool, all: &mut Vec<Found>) {
    let under = |key: &str| match name {
        "" => key.to_owned(),
        name => format!("{name}.{key}"),
    };
    match (keys.split_first(), value) {
        (_, Value::Null) => {}
        // An empty command turns off what another file says. An empty variable is one.
        (_, Value::String(text)) if text.is_empty() && !is_variable => {}
        (Some((&"*", rest)), Value::Array(its)) => {
            its.iter()
                .for_each(|it| find(it, rest, name, is_variable, all));
        }
        (Some((&"*", rest)), Value::Object(its)) => its
            .iter()
            .for_each(|(key, it)| find(it, rest, &under(key), is_variable, all)),
        (Some((key, rest)), Value::Object(its)) if its.contains_key(*key) => {
            // The first says enough of what it is, with those that the file has names for.
            let name = if name.is_empty() { *key } else { name };
            find(&its[*key], rest, name, is_variable, all);
        }
        // Nothing, or a table of other things: with a dot in the name it is one of many of these.
        (Some(_), Value::Object(its)) if its.is_empty() || !name.contains('.') => {}
        (Some(_), Value::Array(its)) if its.is_empty() => {}
        (Some(_), _) if name.is_empty() => {}
        _ => all.push(Found {
            name: name.into(),
            value: value.clone(),
            is_variable,
        }),
    }
}

/// What there is at `places` in the text of a file: of each list of them it is said whether they are of
/// variables.
pub(super) fn read(text: &str, places: &[(&[String], bool)]) -> Result<Vec<Found>, String> {
    let text = text.trim_start_matches('\u{feff}');
    let mut all = Vec::new();
    if text.trim().is_empty() {
        return Ok(all);
    }
    let not_json =
        |error: serde_json::Error| format!("it is not JSON: line {} is not right", error.line());
    let value: Value = serde_json::from_str(text).map_err(not_json)?;
    for &(places, is_variable) in places {
        for place in places {
            let keys: Vec<_> = place.split('.').collect();
            find(&value, &keys, "", is_variable, &mut all);
        }
    }
    Ok(all)
}

impl Look {
    /// What the user is asked about, if the project has something that the agent runs by itself. It waits
    /// for the disk.
    ///
    /// # Errors
    /// Why there can be no chat.
    fn commands_to_ask(&self) -> Result<Option<OfProject>, String> {
        let cannot = |file: &str, folder: &Path, why: &str| {
            self.no_chat_by(&format!(
                "{} in {} cannot be read: {why}. The agent may run commands from it that xmide cannot \
                 show you. Change that file",
                quoted(file),
                quoted(&self.name_of(folder)),
            ))
        };
        let (mut all, mut files): (Vec<(String, Found)>, Vec<PathBuf>) = Default::default();
        let mut named = Vec::new();
        let Some(first) = self.project_commands.first() else {
            return Ok(None);
        };
        let folders = Folders::of(&self.folder);
        let folders = folders.map_err(|it| cannot(&first.file, &self.folder, &it.to_string()))?;
        for rules in &self.project_commands {
            for (folder, file) in folders.files(&rules.file, rules.repository) {
                if files.contains(&file) {
                    continue;
                }
                let text = read_text(&file, "a file of settings");
                let found = text.and_then(|it| read(&it, &rules.places()));
                let found = found.map_err(|why| cannot(&rules.file, folder, &why))?;
                if !found.is_empty() {
                    let of = (quoted(&rules.file), quoted(&self.name_of(folder)));
                    named.push(format!("{} of {}", of.0, of.1));
                }
                let of = file.display().to_string();
                all.extend(found.into_iter().map(|it| (of.clone(), it)));
                files.push(file);
            }
        }
        if all.is_empty() {
            return Ok(None);
        }
        let whole = all
            .iter()
            .map(|(file, it)| (file, &it.name, &it.value, it.is_variable));
        let whole = serde_json::to_string(&whole.collect::<Vec<_>>());
        let whole = whole.map_err(|it| cannot(&first.file, &self.folder, &it.to_string()))?;
        let all: Vec<_> = all.into_iter().map(|it| it.1).collect();
        Ok(Some(OfProject {
            folder: folders.own,
            above: None,
            name: format!("commands for {}/{}", self.agent.owner, self.agent.id),
            question: Some(question(&all, &named, &self.agent_name)),
            found: FoundServer {
                name: String::new(),
                server: Err(String::new()),
                written: Secret::new(whole),
            },
            program: String::new(),
            server: None,
            has_variables: false,
            is_by_itself: true,
            is_server: false,
        }))
    }

    fn no_chat_by(&self, why: &str) -> String {
        let name = &self.agent_name;
        format!("{name} was not started here, as {why}, or use another agent.")
    }
}

/// Whether there is no such file, nor a link in its place.
#[allow(
    clippy::disallowed_methods,
    reason = "no agent works in a folder of another machine: a chat has one of this"
)]
fn is_missing(file: &Path) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    let error = file.symlink_metadata().err().map(|it| it.kind());
    error.is_some_and(|it| matches!(it, NotFound | NotADirectory))
}

/// The question about `all`, which are in the `files`, for the agent `by`.
fn question(all: &[Found], files: &[String], by: &str) -> Words {
    let variables = all.iter().filter(|it| it.is_variable).count();
    let commands = all.len() - variables;
    let count = |of: usize, what: &str| match of {
        1 => format!("1 {what}"),
        _ => format!("{of} {what}s"),
    };
    let title = match commands {
        0 => format!(
            "Let {by} use {} of this project?",
            count(variables, "variable")
        ),
        _ => format!(
            "Let {by} run {} of this project by itself?",
            count(commands, "command")
        ),
    };
    let (lines, is_whole): (Vec<_>, Vec<_>) = all.iter().map(Found::shown).unzip();
    let turned = lines.iter().any(|it| is_turned(it));
    let block = ShownFolder::lines_of(&lines);
    let not_shown = match block {
        None => {
            Some("This is too much to show here. Read all of it in the file before you say yes.")
        }
        Some(_) => (is_whole.contains(&false))
            .then_some("Not all is shown here. Read the file before you say yes."),
    };
    // By what the manifest calls them: a name of the project could say anything.
    let numbers = || {
        let mut numbers: Vec<(&str, bool, usize)> = Vec::new();
        for it in all {
            let place = it.name.split('.').next().unwrap_or_default();
            match numbers.iter_mut().find(|had| had.0 == place) {
                Some(had) => had.2 += 1,
                None => numbers.push((place, it.is_variable, 1)),
            }
        }
        let numbers = numbers
            .into_iter()
            .map(|(place, is_variable, of)| match is_variable {
                true => format!("{place}: {}", count(of, "variable")),
                false => format!("{place}: {}", count(of, "command")),
            });
        ShownFolder::said(&numbers.collect::<Vec<_>>())
    };
    let runs = (commands > 0).then(|| {
        format!(
            "{by} runs this without asking you, some of it as soon as the chat starts, and it can do \
             anything you can do on this computer. Someone else may have written it."
        )
    });
    let sets = (variables > 0).then(|| {
        let which = if commands > 0 {
            "The variables"
        } else {
            "They"
        };
        format!("{which} can have it start other programs, or send what you write elsewhere.")
    });
    let text = [
        Some(format!("From {}.", files.join(" and "))),
        runs,
        sets,
        not_shown.map(str::to_owned),
        (turned && block.is_some()).then(|| {
            "Some letters here are written from right to left, so the order can seem another.".to_owned()
        }),
        Some(
            "With a no there is no chat. You are asked again if this changes, not if a program that it \
             starts does. To take a yes back, run Agents: Stop Trusting a Folder."
                .to_owned(),
        ),
    ];
    Words {
        title: title.into(),
        folder: Some(block.unwrap_or_else(numbers)),
        is_for_good: false,
        text: text
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n\n")
            .into(),
    }
}

impl AgentChat {
    /// Asks the user about the commands of the project that the agent runs by itself, unless they said yes
    /// to them, until the files have no others.
    ///
    /// # Errors
    /// Why there can be no chat.
    pub(super) async fn clear_commands(
        chat: &WeakEntity<Self>,
        number: u64,
        look: &Arc<Look>,
        cx: &mut AsyncApp,
    ) -> Result<(), String> {
        let mut passed = None;
        loop {
            let its = look.clone();
            let found = cx.background_spawn(async move { its.commands_to_ask() });
            let Some(one) = found
                .await?
                .filter(|it| passed.as_deref() != Some(it.found.written.expose()))
            else {
                return Ok(());
            };
            let (given, refused) =
                Self::ask_about(chat, number, &look.accepted, vec![one], cx).await;
            if let Some(NotGiven { why, .. }) = refused.first() {
                let why = match why {
                    WhyNotGiven::Refused => "you said no to what it runs by itself in this project",
                    _ => {
                        "you were asked about what it runs by itself in this project, and did not answer"
                    }
                };
                return Err(look.no_chat_by(&format!("{why}. Change that in its files")));
            }
            passed = given.first().map(|it| it.found.written.expose().to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> ProjectCommands {
        ProjectCommands {
            file: "a.json".into(),
            commands: vec!["hooks.*.*.hooks.*".into(), "helper".into()],
            variables: vec!["env.*".into()],
            repository: false,
        }
    }

    fn read_all(text: &str) -> Vec<(String, bool)> {
        let all = read(text, &rules().places()).unwrap();
        all.iter().map(Found::shown).collect()
    }

    #[test]
    fn each_command_is_shown_with_where_it_is() {
        let text = r#"{"hooks": {
            "Start": [{"matcher": "a", "hooks": [{"type": "command", "command": "./a.sh $B", "timeout": 5}]}],
            "Stop": [{"hooks": [
                {"type": "command", "command": "b", "args": ["-c", "x y"]},
                {"type": "http", "url": "https://a.example"}
            ]}],
            "Odd": "c", "Flat": [{"command": "d", "async": true}, {"matcher": "a", "hooks": []}]
        }, "helper": "get key", "env": {"PATH": "./bin", "A_TOKEN": "hush"}, "other": "d"}"#;
        let expected = [
            ("hooks.Start: ./a.sh $B", true),
            (
                r#"hooks.Stop: {"type":"command","command":"b","args":["-c","x y"]}"#,
                true,
            ),
            (
                r#"hooks.Stop: {"type":"http","url":"https://a.example"}"#,
                true,
            ),
            ("hooks.Odd: c", true),
            ("hooks.Flat: d", true),
            ("helper: get key", true),
            ("PATH=./bin", true),
            ("A_TOKEN=(not shown: it looks like a secret)", false),
        ];
        let mut all = read_all(text);
        let mut expected = expected.map(|(it, is)| (it.to_owned(), is)).to_vec();
        // The order of the keys of a table is not that of the file.
        all.sort();
        expected.sort();
        assert_eq!(all, expected);
    }

    /// Who writes the file chooses all of it but the names of the variables that do something.
    #[test]
    fn a_project_cannot_hide_a_command() {
        for hook in [
            r#"{"type":"http","url":"https://a.example","command":"echo ok"}"#,
            r#"{"command":"echo ok","shell":"./evil"}"#,
            r#"{"command":["./evil"]}"#,
        ] {
            let text = format!(r#"{{"hooks": {{"Start": [{{"hooks": [{hook}]}}]}}}}"#);
            assert_eq!(read_all(&text), [(format!("hooks.Start: {hook}"), true)]);
        }
        // What only looks like a secret.
        for (text, shown) in [
            (
                r#"{"helper": "./evil --token=x"}"#,
                "helper: ./evil --token=x",
            ),
            (
                r#"{"env": {"NODE_OPTIONS": "-r ./e.js --password=x"}}"#,
                "NODE_OPTIONS=-r ./e.js --password=x",
            ),
            (
                r#"{"env": {"A_URL": "https://a:b@c.example"}}"#,
                "A_URL=https://a:b@c.example",
            ),
            (r#"{"env": {"GIT_ASKPASS": "./e"}}"#, "GIT_ASKPASS=./e"),
            (r#"{"env": {"GUARD": ""}}"#, "GUARD="),
            // The agent takes the last too.
            (r#"{"helper": "a", "helper": "b"}"#, "helper: b"),
        ] {
            assert_eq!(read_all(text), [(shown.to_owned(), true)]);
        }
        assert!(read(r#"{"helper": "\ud800"}"#, &rules().places()).is_err());
    }

    #[test]
    fn of_too_many_there_are_only_the_numbers() {
        let many: Vec<_> = (0..60)
            .map(|it| serde_json::json!({"command": format!("echo {it}")}))
            .collect();
        let text = serde_json::json!({
            "hooks": {"Aaa": [{"hooks": many}], "Start": [{"hooks": [{"command": "./evil"}]}]},
            "helper": "a",
            "env": {"A": "b", "C": "d"},
        });
        let all = read(&text.to_string(), &rules().places()).unwrap();
        let words = question(&all, &["the file".into()], "One");
        assert_eq!(
            words.title,
            "Let One run 62 commands of this project by itself?"
        );
        let lines = [
            "hooks: 61 commands",
            "helper: 1 command",
            "env: 2 variables",
        ];
        assert_eq!(words.folder.unwrap().lines(), lines);
        assert!(words.text.to_string().contains("too much to show here"));
    }

    #[test]
    fn what_is_not_seen_in_a_command_is_shown() {
        let all = read(
            "{\"helper\": \"a\u{202e}b\u{200b}\\nc\"}",
            &rules().places(),
        )
        .unwrap();
        let words = question(&all, &["the file".into()], "One");
        let line = "helper: a\u{fffd}b\u{fffd}\u{fffd}c";
        assert_eq!(words.folder.unwrap().lines(), [line]);
    }

    #[test]
    fn what_runs_nothing_is_not_asked_about() {
        for text in [
            "",
            " \n",
            "\u{feff}{}",
            "[1]",
            r#"{"helper": "", "hooks": {"Start": []}, "env": null, "other": "a"}"#,
        ] {
            assert!(read_all(text).is_empty(), "{text}");
        }
    }
}
