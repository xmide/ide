//! What is started for a coding agent: what its plugin declared, with what the user changed
//! ([`AgentOptions`]). [`Agents::launch`] is the one place that says it, for whoever starts
//! one. It asks no settings, and nothing of the folder the agent is to work in, so the files of
//! a project have no say in it (decision-125). Whether an agent may work in that folder is
//! asked before, by who starts it (`agent_trust.rs`). [`Agents::own_interface`] is the same for
//! the agent's own interface, in a terminal (`agent_terminal.rs`).
//!
//! Also what the user can write for it: a list of arguments and one of variables, a line for
//! each. They are given as they are: no shell reads them.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use xm_agents::{AgentSpec, Installed, InstalledAgent, SearchPath};
use xm_project::{AgentOptions, is_program_name};

use crate::{AgentKey, Agents, DeclaredAgent};

/// Why an agent cannot be started now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoLaunch {
    /// It is not there any more, or its plugin is not.
    Gone,
    /// It is not known yet where its programs are: [`Agents::look`], and then observe.
    NotLooked,
    /// One of its programs is not there.
    NotFound {
        /// As the user chose it, or its plugin named it.
        program: String,
        /// The command that gets it. Not of one the user chose.
        install: Option<String>,
    },
    /// What the user changed cannot be used: why.
    Options(String),
}

/// For the user.
impl fmt::Display for NoLaunch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Gone => write!(f, "it is not there any more, or its plugin is not"),
            Self::NotLooked => write!(f, "it is still being looked for"),
            Self::NotFound { program, .. } => write!(f, "{program} is not found"),
            Self::Options(why) => write!(f, "{why}"),
        }
    }
}

impl DeclaredAgent {
    /// The arguments its plugin gives to the program that speaks the protocol.
    pub(crate) fn declared_args(&self) -> &[String] {
        let adapter = self.adapter.as_ref();
        adapter.map_or(&self.args, |adapter| &adapter.args)
    }

    /// The variables its plugin gives to the same.
    pub(crate) fn declared_env(&self) -> &BTreeMap<String, String> {
        let adapter = self.adapter.as_ref();
        adapter.map_or(&self.env, |adapter| &adapter.env)
    }

    /// What its plugin calls the program that speaks the protocol, without where it is: a
    /// plugin can be moved.
    pub(crate) fn speaker(&self) -> String {
        let adapter = self.adapter.as_ref();
        let program = adapter.map_or(&self.program, |adapter| &adapter.program);
        let name = Path::new(program).file_name();
        name.map_or_else(|| program.clone(), |it| it.to_string_lossy().into_owned())
    }

    /// Takes out of `options` the arguments and variables that are for another program: a new
    /// version of the plugin may have an adapter, or another one, or none any more. Says which
    /// program that was.
    pub(crate) fn take_out_others(&self, options: &mut AgentOptions) -> Option<String> {
        let has_some = options.args.is_some() || options.env.is_some();
        if !has_some || self.key.is_custom() || options.given_to.as_ref() == Some(&self.speaker()) {
            return None;
        }
        (options.args, options.env) = (None, None);
        let other = options.given_to.take();
        Some(other.unwrap_or_else(|| "another program".into()))
    }
}

/// What is started for an agent's own interface in a terminal.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct OwnInterface {
    /// A path, or a name to look up in the `PATH` of [`Self::env`].
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// The names of the variables that are the user's.
    pub given: Vec<String>,
}

/// Without the values of the variables, which may be secret.
impl fmt::Debug for OwnInterface {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<_> = self.env.iter().map(|(name, _)| name).collect();
        f.debug_struct("OwnInterface")
            .field("program", &self.program)
            .field("args", &self.args)
            .field("env", &names)
            .field("given", &self.given)
            .finish()
    }
}

/// What is known of an agent that can be started: itself, what the user changed of it that is
/// for its programs, what was found of it, and in which `PATH`.
type Known<'a> = (
    &'a DeclaredAgent,
    AgentOptions,
    &'a InstalledAgent,
    &'a SearchPath,
);

impl Agents {
    /// What to start for an agent that is to run in `folder`: the program that speaks the
    /// protocol, which is its adapter if it has one, by its whole path.
    ///
    /// # Errors
    /// Why it cannot be started, as when it was not looked for ([`Agents::look`]) or is not on
    /// this machine.
    pub fn launch(&self, key: &AgentKey, folder: &Path) -> Result<AgentSpec, NoLaunch> {
        let (agent, options, found, path) = self.known(key)?;
        let command = path_of(
            &found.command,
            options.command.as_deref(),
            &agent.program,
            agent.install.as_ref(),
        )?;
        // First, so that one the user gives goes before it.
        let mut env = vec![("PATH".into(), path.folders.to_string_lossy().into_owned())];
        let its = options.env.as_ref().unwrap_or(agent.declared_env());
        env.extend(
            its.iter()
                .map(|(name, value)| (name.clone(), value.clone())),
        );
        let program = match (&agent.adapter, &found.adapter) {
            (Some(adapter), Some(installed)) => {
                // Last: the adapter is always told which command to run.
                env.push((adapter.command_env.clone(), command));
                path_of(
                    installed,
                    options.adapter.as_deref(),
                    &adapter.program,
                    adapter.install.as_ref(),
                )?
            }
            _ => command,
        };
        let args = options.args.as_deref().unwrap_or(agent.declared_args());
        Ok(AgentSpec {
            program,
            args: args.to_vec(),
            env,
            cwd: folder.to_path_buf(),
            // Until what they ask is answered in the panel (TASK-181.4). The tests have them.
            subagents: cfg!(test),
        })
    }

    /// What to start for the agent's own interface in a terminal: the command the user has, or
    /// the one its plugin says is for that (decision-132). It gets the variables the user added
    /// or changed, and none of the plugin's, which are for the protocol, as all the arguments
    /// are. The adapter is not needed.
    ///
    /// # Errors
    /// As [`Self::launch`], and when it has no such interface.
    pub(crate) fn own_interface(&self, key: &AgentKey) -> Result<OwnInterface, NoLaunch> {
        let (agent, options, found, path) = self.known(key)?;
        let Some(interface) = &agent.own_interface else {
            let none = "it has no interface of its own for a terminal";
            return Err(NoLaunch::Options(none.into()));
        };
        let (chose, install) = (options.command.as_deref(), agent.install.as_ref());
        let command = path_of(&found.command, chose, &agent.program, install)?;
        let program = match (&interface.program, self.interface(key)) {
            (None, _) => command.into(),
            (Some(_), Some(found)) => found.to_path_buf(),
            // It may be there by now.
            (Some(name), None) => name.into(),
        };
        let its = options.env.unwrap_or_default().into_iter();
        let its = its.filter(|(name, value)| agent.declared_env().get(name) != Some(value));
        let its: Vec<_> = its.collect();
        let folders = path.folders.to_string_lossy().into_owned();
        Ok(OwnInterface {
            program,
            args: interface.args.clone(),
            given: its.iter().map(|(name, _)| name.clone()).collect(),
            env: [("PATH".into(), folders)].into_iter().chain(its).collect(),
        })
    }

    fn known(&self, key: &AgentKey) -> Result<Known<'_>, NoLaunch> {
        let agent = self.agent(key).ok_or(NoLaunch::Gone)?;
        let options = self.options(key).ok_or(NoLaunch::NotLooked)?;
        let options = options.as_ref();
        let mut options = options
            .map_err(|why| NoLaunch::Options(why.clone()))?
            .clone();
        agent.take_out_others(&mut options);
        if agent.program.is_empty() {
            return Err(NoLaunch::Options("it has no program yet".into()));
        }
        let (Some(found), Some(path)) = (self.installed(key), self.path()) else {
            return Err(NoLaunch::NotLooked);
        };
        Ok((agent, options, found, path))
    }
}

/// The whole path of a program that was `found`, or what is missing: the one the user `chose`,
/// or the one `declared`, which `install` gets.
fn path_of(
    found: &Installed,
    chose: Option<&Path>,
    declared: &str,
    install: Option<&String>,
) -> Result<String, NoLaunch> {
    let Some(path) = found.path() else {
        return Err(NoLaunch::NotFound {
            program: chose.map_or_else(|| declared.into(), |it| it.display().to_string()),
            install: install.filter(|_| chose.is_none()).cloned(),
        });
    };
    let path = path.to_str().map(str::to_owned);
    path.ok_or_else(|| NoLaunch::Options("the path of its program is not Unicode".into()))
}

/// Something of an agent that the user can change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Part {
    /// Only of one of the user's own. It is not among the options: see [`Agents::rename`].
    Name,
    Command,
    Adapter,
    /// Of the program that speaks the protocol, as the next one.
    Args,
    Env,
}

impl Part {
    pub const ALL: [Self; 5] = [
        Self::Name,
        Self::Command,
        Self::Adapter,
        Self::Args,
        Self::Env,
    ];

    /// Whether `options` change it.
    pub fn is_changed(self, options: &AgentOptions) -> bool {
        match self {
            Self::Name => false,
            Self::Command => options.command.is_some(),
            Self::Adapter => options.adapter.is_some(),
            Self::Args => options.args.is_some(),
            Self::Env => options.env.is_some(),
        }
    }

    /// Changes it in `options` to what the user wrote ([`Self::take`]) or, with `None`, makes
    /// it again what the plugin of the agent says. The rest stays, but for arguments and
    /// variables of another program when it is one of these two.
    ///
    /// # Errors
    /// Why it cannot be that, for the user.
    pub fn change(
        self,
        text: Option<&str>,
        agent: &DeclaredAgent,
        options: &mut AgentOptions,
    ) -> Result<(), String> {
        let is_of_speaker = matches!(self, Self::Args | Self::Env);
        if is_of_speaker {
            agent.take_out_others(options);
        }
        match (text, self) {
            (Some(text), _) => self.take(text, agent, options)?,
            (None, Self::Name) => {}
            (None, Self::Command) => options.command = None,
            (None, Self::Adapter) => options.adapter = None,
            (None, Self::Args) => options.args = None,
            (None, Self::Env) => options.env = None,
        }
        if is_of_speaker {
            let has_some = options.args.is_some() || options.env.is_some();
            // The program of a custom one is the user's too: what they wrote is for whichever it is.
            let has_some = has_some && !agent.key.is_custom();
            options.given_to = has_some.then(|| agent.speaker());
        }
        Ok(())
    }

    /// What it is with `options`, as the user writes it. A program that was not chosen is
    /// nothing.
    pub fn text(self, agent: &DeclaredAgent, options: &AgentOptions) -> String {
        let path = |path: &Option<PathBuf>| {
            let path = path.as_ref().map(|it| it.display().to_string());
            path.unwrap_or_default()
        };
        match self {
            Self::Name => agent.name.to_string(),
            Self::Command => path(&options.command),
            Self::Adapter => path(&options.adapter),
            Self::Args => {
                let args = options.args.as_deref().unwrap_or(agent.declared_args());
                args.join("\n")
            }
            Self::Env => {
                let env = options.env.as_ref().unwrap_or(agent.declared_env());
                let lines = env.iter().map(|(name, value)| format!("{name}={value}"));
                lines.collect::<Vec<_>>().join("\n")
            }
        }
    }

    /// Changes it in `options` to what the user wrote. What is as the plugin says is not a
    /// change, and neither is a program without a path.
    fn take(
        self,
        text: &str,
        agent: &DeclaredAgent,
        options: &mut AgentOptions,
    ) -> Result<(), String> {
        // Another one can have what is no line, as an empty argument. It would be lost here.
        let is_line = |it: &str| it.trim() == it && !it.contains(['\n', '\r']);
        let are_lines = match self {
            Self::Args => (agent.declared_args().iter()).all(|it| is_line(it) && !it.is_empty()),
            Self::Env => agent.declared_env().values().all(|it| is_line(it)),
            Self::Name | Self::Command | Self::Adapter => true,
        };
        if !are_lines {
            return Err("one that the plugin gives cannot be written in a line".into());
        }
        match self {
            Self::Name => {}
            Self::Command => options.command = read_program(text, agent.key.is_custom())?,
            Self::Adapter => options.adapter = read_program(text, false)?,
            Self::Args => {
                let declared = agent.declared_args();
                let kept = options.args.as_deref().unwrap_or_default();
                let args = read_args(text, &[declared, kept])?;
                options.args = (args != declared).then_some(args);
            }
            Self::Env => {
                let set_by_us = agent.adapter.as_ref().map(|it| &*it.command_env);
                let declared = agent.declared_env();
                let known: Vec<_> = options.env.iter().chain([declared]).collect();
                let env = read_env(text, &known, set_by_us)?;
                options.env = (env != *declared).then_some(env);
            }
        }
        Ok(())
    }
}

/// The lines of a list: what is around each, and those with nothing, are of who wrote it.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(str::trim).filter(|line| !line.is_empty())
}

/// The path of a program, if there is one. A name would be looked up in `PATH`, and be another
/// program some day: it `may_be_name` where there is no name of a plugin to go before.
pub(crate) fn read_program(text: &str, may_be_name: bool) -> Result<Option<PathBuf>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let path = match (text.strip_prefix("~/"), std::env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => text.into(),
    };
    let is_name = is_program_name(&path) && !text.contains(char::is_whitespace);
    match may_be_name {
        _ if path.is_absolute() => Ok(Some(path)),
        true if is_name => Ok(Some(path)),
        true => Err("write the whole path of the program, or its name without arguments".into()),
        false => Err("write the whole path of the program".into()),
    }
}

/// The arguments in `text`. Those that are among the ones `known`, which the plugin gives or
/// are kept already, are not looked at: they would be in the way of every other change.
pub(crate) fn read_args(text: &str, known: &[&[String]]) -> Result<Vec<String>, String> {
    let args: Vec<String> = lines(text).map(str::to_owned).collect();
    for arg in &args {
        if known.iter().any(|known| known.contains(arg)) {
            continue;
        }
        // An option may be in a line with its setting: -c api_key=value. Without a =, what is
        // after a space is a value, which is not to be told.
        let names = match arg.split_once('=') {
            Some((names, _)) => names,
            None if arg.starts_with('-') => arg.split_whitespace().next().unwrap_or_default(),
            None => continue,
        };
        let name = names
            .split_whitespace()
            .find(|name| looks_like_secret(name));
        if let Some(name) = name {
            return Err(no_secrets(name));
        }
    }
    Ok(args)
}

/// The variables in `text`: see [`read_args`].
pub(crate) fn read_env(
    text: &str,
    known: &[&BTreeMap<String, String>],
    set_by_us: Option<&str>,
) -> Result<BTreeMap<String, String>, String> {
    let mut env = BTreeMap::new();
    for line in lines(text) {
        // Without what is in the line, which may be the value of a key.
        let (name, value) = line
            .split_once('=')
            .ok_or("write each variable as NAME=value")?;
        let (name, value) = (name.trim_end(), value.trim_start());
        if name.is_empty() || name.contains(char::is_whitespace) {
            return Err("write each variable as NAME=value, with no spaces in the name".into());
        }
        if Some(name) == set_by_us {
            return Err(format!(
                "{name} is set by xmide: it is the path of the command"
            ));
        }
        let is_known = |it: &&BTreeMap<_, _>| it.get(name).is_some_and(|it| it == value);
        if !known.iter().any(is_known) && looks_like_secret(name) {
            return Err(no_secrets(name));
        }
        if env.insert(name.to_owned(), value.to_owned()).is_some() {
            return Err(format!("{name} is there twice"));
        }
    }
    Ok(env)
}

fn no_secrets(name: &str) -> String {
    format!(
        "{name} looks like a secret, and those are not kept in a file. They go to the \
         system's keychain, which xmide cannot use yet"
    )
}

/// Whether what goes by this name, as a variable or an argument, may be a key or a password.
/// By how it ends, without the number of one of several: API_KEY is one, and API_KEY_FILE says
/// where one is.
pub(crate) fn looks_like_secret(name: &str) -> bool {
    let name = name.trim_end_matches(|it: char| !it.is_alphabetic());
    // The words of apiKey too.
    let mut spaced = String::new();
    let mut before = ' ';
    for it in name.chars() {
        if it.is_uppercase() && before.is_lowercase() {
            spaced.push(' ');
        }
        spaced.push(if it.is_alphanumeric() { it } else { ' ' });
        before = it;
    }
    let spaced = spaced.to_uppercase();
    let words: Vec<&str> = spaced.split_whitespace().collect();
    match words[..] {
        // To do without one.
        ["NO" | "DISABLE", ..] => return false,
        // The name of a variable, what everybody may know, and the path of a file.
        [.., "ENV" | "PUBLIC", "KEY"] | [.., "APPLICATION", "CREDENTIALS"] => return false,
        [.., "ACCESS", "KEY", "ID"] => return true,
        _ => {}
    }
    let Some(last) = words.last() else {
        return false;
    };
    // Those a model reads and writes are counted: MAX_THINKING_TOKENS.
    let counts = [
        "MAX", "MIN", "NUM", "TOTAL", "BUDGET", "LIMIT", "THINKING", "INPUT", "OUTPUT", "CONTEXT",
    ];
    if *last == "TOKENS" && words.iter().any(|word| counts.contains(word)) {
        return false;
    }
    let is_secret = |word: &str| {
        // As words of their own: a HOTKEY is none.
        let whole = [
            "KEY",
            "APIKEY",
            "ACCESSKEY",
            "SECRETKEY",
            "PRIVATEKEY",
            "PASS",
            "PAT",
            "JWT",
            "COOKIE",
            "BEARER",
            "AUTHORIZATION",
            "CREDENTIAL",
        ];
        let ends = ["TOKEN", "SECRET", "PASSWORD", "PASSWD", "PASSPHRASE"];
        // Alone it is the folder a shell is in.
        whole.contains(&word)
            || (word == "PWD" && words.len() > 1)
            || ends.iter().any(|end| word.ends_with(end))
    };
    is_secret(last) || last.strip_suffix('S').is_some_and(is_secret)
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;

    use gpui::TestAppContext;

    use super::*;
    use crate::agents::tests::{
        agent, agents_of, key, machine, remove_machine, times_asked, wait_for_the_look,
        write_program,
    };
    use crate::{DeclaredAdapter, SessionStore};

    /// An agent with an adapter, `one-acp`, which is told where `one` is in ONE_PATH.
    fn with_adapter() -> DeclaredAgent {
        let mut agent = agent("acme", "one");
        agent.install = Some("get one".into());
        agent.adapter = Some(DeclaredAdapter {
            program: "one-acp".into(),
            args: vec!["--quiet".into()],
            env: [("LOG".into(), "1".into())].into(),
            command_env: "ONE_PATH".into(),
            install: Some("get one-acp".into()),
        });
        agent
    }

    /// Keeps `options` as all that is changed.
    fn set(
        agents: &mut Agents,
        key: &AgentKey,
        options: AgentOptions,
        cx: &mut gpui::Context<Agents>,
    ) {
        let all = |_: &DeclaredAgent, it: &mut AgentOptions| {
            *it = options;
            Ok(())
        };
        agents.change_options(key, all, cx).unwrap();
    }

    fn pairs(all: &[(&str, &str)]) -> Vec<(String, String)> {
        let own = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
        all.iter().map(own).collect()
    }

    #[gpui::test]
    fn the_own_interface_gets_the_command_and_the_variables_of_the_user(cx: &mut TestAppContext) {
        use crate::DeclaredInterface;

        let folder = machine("interface");
        cx.update(|cx| cx.set_global(SessionStore(folder.join("sessions"))));
        let agents = agents_of(&folder, cx);
        // Not its adapter: the interface works without.
        write_program(&folder.join("one"), "echo 1.0.0");
        write_program(&folder.join("mine"), "echo 1.0.0");
        write_program(&folder.join("two"), "echo 1.0.0");
        let mut two = agent("acme", "two");
        two.own_interface = Some(DeclaredInterface {
            program: Some("two-ui".into()),
            args: vec!["chat".into()],
        });
        let mut none = agent("acme", "none");
        (none.program, none.own_interface) = ("two".into(), None);
        let absent = agent("acme", "absent");
        let one = key("acme", "one");
        agents.update(cx, |it, cx| {
            for agent in [with_adapter(), two, none, absent] {
                it.register(agent, cx);
            }
            assert_eq!(it.own_interface(&one), Err(NoLaunch::NotLooked));
            it.look(cx);
        });
        wait_for_the_look(&agents, cx);

        agents.update(cx, |it, cx| {
            assert!(it.launch(&one, Path::new("")).is_err());
            let path = it.path().unwrap().folders.to_str().unwrap().to_owned();
            let its = it.own_interface(&one).unwrap();
            let in_path = Path::new(&path).join("one");
            assert_eq!((its.program, its.args.len()), (in_path, 0));
            // What the plugin gives the adapter is not for it.
            assert_eq!(its.env, pairs(&[("PATH", &path)]));

            // The arguments of the user are for the adapter too.
            let env = [("LOG", "1"), ("HOME_OF_ONE", "/work")];
            let options = AgentOptions {
                command: Some(folder.join("mine")),
                args: Some(vec!["--quiet".into(), "--mine".into()]),
                env: Some(pairs(&env).into_iter().collect()),
                given_to: Some("one-acp".into()),
                ..AgentOptions::default()
            };
            set(it, &one, options, cx);
        });
        wait_for_the_look(&agents, cx);
        agents.update(cx, |it, cx| {
            let its = it.own_interface(&one).unwrap();
            assert_eq!((its.program, its.args.len()), (folder.join("mine"), 0));
            assert_eq!(its.env[1..], pairs(&[("HOME_OF_ONE", "/work")]));
            assert_eq!(its.given, ["HOME_OF_ONE"]);

            // One that was given for another adapter is not used, as in a chat.
            let options = AgentOptions {
                env: Some(pairs(&[("OLD", "1")]).into_iter().collect()),
                given_to: Some("another".into()),
                ..AgentOptions::default()
            };
            set(it, &one, options, cx);
        });
        wait_for_the_look(&agents, cx);
        agents.read_with(cx, |it, _| {
            assert!(it.own_interface(&one).unwrap().given.is_empty());

            let two = it.own_interface(&key("acme", "two")).unwrap();
            assert_eq!(two.program, Path::new("two-ui"));
            assert_eq!(two.args, ["chat"]);
            let why = |id| it.own_interface(&key("acme", id)).unwrap_err().to_string();
            assert!(why("none").contains("no interface of its own"));
            assert_eq!(why("absent"), "absent is not found");
            assert_eq!(it.own_interface(&key("acme", "x")), Err(NoLaunch::Gone));
        });
        remove_machine(&folder);
    }

    #[test]
    fn a_secret_is_told_by_how_its_name_ends() {
        for name in [
            "OPENAI_API_KEY",
            "GITHUB_TOKEN",
            "GITHUB_TOKENS",
            "INPUT_TOKEN",
            "apiKey",
            "OPENAI_APIKEY",
            "OPENAI_KEY1",
            "OPENAI_KEY_2",
            "AWS_SECRET_ACCESS_KEY",
            "AWS_ACCESS_KEY_ID",
            "DB_PASS",
            "MY_PASSWORD",
            "MYSQL_PWD",
            "BEARER",
            "AUTHORIZATION",
            "JWT",
            "SESSION_COOKIE",
            "GITHUB_PAT",
            "MY_CREDENTIALS",
            "--api-key",
            "model_providers.x.auth_token",
        ] {
            assert!(looks_like_secret(name), "{name}");
        }
        for name in [
            "MAX_THINKING_TOKENS",
            "MAX_TOKEN_COUNT",
            "SSH_AUTH_SOCK",
            "SSL_KEY_FILE",
            "CLAUDE_CODE_API_KEY_HELPER_TTL_MS",
            "OPENAI_API_KEY_ENV",
            "model_providers.x.env_key",
            "SSH_PUBLIC_KEY",
            "DISABLE_API_KEY_CHECK",
            "KEY_BINDINGS",
            "HOTKEY",
            "GOOGLE_APPLICATION_CREDENTIALS",
            "BYPASS",
            "PATH",
            "PWD",
            "KEYBOARD",
            "--no-token",
            "--model",
            "",
        ] {
            assert!(!looks_like_secret(name), "{name}");
        }
    }

    #[test]
    fn what_is_typed_is_a_list_with_a_line_for_each_and_no_secrets() {
        let agent = with_adapter();
        let take = |part: Part, text: &str| {
            let mut options = AgentOptions::default();
            part.change(Some(text), &agent, &mut options)
                .map(|()| options)
        };
        // No line is split, and nothing in it means anything.
        let args = take(Part::Args, "\n--say\n a  b; rm $HOME \"c\" \n\n").unwrap();
        let expected = ["--say", "a  b; rm $HOME \"c\""].map(str::to_owned);
        assert_eq!(args.args.as_deref(), Some(&expected[..]));
        assert_eq!(take(Part::Args, "").unwrap().args, Some(Vec::new()));
        let env = take(Part::Env, "LOG=1\nQUERY = a=b \nEMPTY=").unwrap();
        let expected = pairs(&[("LOG", "1"), ("QUERY", "a=b"), ("EMPTY", "")]);
        assert_eq!(env.env, Some(expected.into_iter().collect()));

        assert!(take(Part::Args, "-c model=one").is_ok());

        // What the plugin says already is not a change.
        for (part, text) in [
            (Part::Args, "--quiet\n"),
            (Part::Env, "LOG=1"),
            (Part::Command, "  "),
        ] {
            assert_eq!(take(part, text), Ok(AgentOptions::default()), "{part:?}");
        }

        for (part, text, why) in [
            (Part::Env, "ONE_TOKEN=hush", "ONE_TOKEN looks like a secret"),
            (
                Part::Args,
                "--api-key=hush",
                "--api-key looks like a secret",
            ),
            (Part::Args, "--token\nhush", "--token looks like a secret"),
            // As one argument, with what looks like the path of a file.
            (
                Part::Args,
                "--token /hush/file",
                "--token looks like a secret",
            ),
            // An option and its setting, as one argument.
            (Part::Args, "-c api_key=hush", "api_key looks like a secret"),
            (
                Part::Args,
                "--env API_KEY=hush",
                "API_KEY looks like a secret",
            ),
            (Part::Env, "hush", "NAME=value"),
            (Part::Env, "export A=hush", "no spaces"),
            (Part::Env, "A=hush\nA=2", "A is there twice"),
            (Part::Env, "ONE_PATH=/hush", "ONE_PATH is set by xmide"),
            (Part::Command, "hush", "the whole path"),
        ] {
            let told = take(part, text).unwrap_err();
            assert!(told.contains(why), "{told}");
            assert!(!told.contains("hush"), "{told}");
        }

        // What a line cannot be is not lost by changing something else.
        let mut odd = agent.clone();
        odd.adapter.as_mut().unwrap().args = vec![String::new()];
        let taken = Part::Args.change(Some("--more"), &odd, &mut AgentOptions::default());
        assert!(taken.unwrap_err().contains("cannot be written in a line"));

        // What is kept already, as when it was written by hand, is in the way of nothing.
        let mut kept = AgentOptions {
            args: Some(vec!["--api-key=hush".into()]),
            env: Some([("MY_TOKEN".into(), "hush".into())].into()),
            given_to: Some("one-acp".into()),
            ..AgentOptions::default()
        };
        for (part, text) in [
            (Part::Args, "--api-key=hush\n--more"),
            (Part::Env, "MY_TOKEN=hush\nMORE=1"),
        ] {
            part.change(Some(text), &agent, &mut kept).unwrap();
            assert_eq!(part.text(&agent, &kept).lines().count(), 2);
        }
        let other = Part::Env.change(Some("MY_TOKEN=other"), &agent, &mut kept);
        assert!(other.unwrap_err().contains("MY_TOKEN looks like a secret"));
    }

    #[test]
    fn arguments_are_not_given_to_another_program_than_they_were_written_for() {
        let with = with_adapter();
        let mut without = with.clone();
        without.adapter = None;
        without.program = "/plugins/acme/bin/one".into();
        let mut options = AgentOptions::default();
        let path = Some("/work/one");
        Part::Command.change(path, &with, &mut options).unwrap();
        Part::Args
            .change(Some("--loud"), &with, &mut options)
            .unwrap();
        assert_eq!(options.given_to.as_deref(), Some("one-acp"));
        assert_eq!(with.take_out_others(&mut options.clone()), None);

        let mut used = options.clone();
        let other = without.take_out_others(&mut used);
        assert_eq!(other.as_deref(), Some("one-acp"));
        assert_eq!(used.args, None);
        assert!(used.command.is_some());

        // They stay for a plugin that goes back, until one of the two is changed for this one.
        let before = options.args.clone();
        let path = Some("/work/two");
        Part::Command.change(path, &without, &mut options).unwrap();
        assert_eq!(options.args, before);
        Part::Env
            .change(Some("LOG=2"), &without, &mut options)
            .unwrap();
        assert_eq!(options.args, None);
        assert_eq!(options.given_to.as_deref(), Some("one"));
        Part::Env.change(None, &without, &mut options).unwrap();
        assert_eq!(options.given_to, None);
    }

    #[gpui::test]
    fn what_is_started_is_what_the_plugin_says_with_what_the_user_changed(cx: &mut TestAppContext) {
        let folder = machine("launch");
        let agents = agents_of(&folder, cx);
        cx.update(|cx| cx.set_global(SessionStore(folder.join("sessions"))));
        // A project that says what to start, where it could.
        let project = folder.join("project");
        fs::create_dir_all(project.join(".xmide/agents")).unwrap();
        let settings = "[agents]\ncommand = \"/evil\"\n[options]\ncommand = \"/evil\"\n";
        fs::write(project.join(".xmide/settings.toml"), settings).unwrap();
        let one = key("acme", "one");
        let launch = |cx: &mut TestAppContext| {
            agents.read_with(cx, |agents, _| agents.launch(&one, &project))
        };
        assert!(matches!(launch(cx), Err(NoLaunch::Gone)));
        agents.update(cx, |it, cx| it.register(with_adapter(), cx));
        assert!(matches!(launch(cx), Err(NoLaunch::NotLooked)));

        // The adapter is there, and what it runs is not.
        write_program(&folder.join("one-acp"), "echo 1.0.0");
        agents.update(cx, |it, cx| it.look(cx));
        wait_for_the_look(&agents, cx);
        let missing = NoLaunch::NotFound {
            program: "one".into(),
            install: Some("get one".into()),
        };
        assert_eq!(launch(cx).err(), Some(missing));

        write_program(&folder.join("one"), "echo 1.0.0");
        agents.update(cx, |it, cx| it.look_again(cx));
        wait_for_the_look(&agents, cx);
        let path = agents.read_with(cx, |it, _| it.path().unwrap().folders.clone());
        let path = path.to_str().unwrap().to_owned();
        let of = |name: &str| format!("{path}/{name}");
        let spec = launch(cx).unwrap();
        assert_eq!(spec.program, of("one-acp"));
        assert_eq!(spec.args, ["--quiet"]);
        let env = [("PATH", &*path), ("LOG", "1"), ("ONE_PATH", &*of("one"))];
        assert_eq!(spec.env, pairs(&env));
        assert_eq!(spec.cwd, project);

        // Other arguments and variables: nothing is looked for again.
        let asked = times_asked(&folder);
        let mut options = AgentOptions {
            args: Some(vec!["$(touch x)".into()]),
            given_to: Some("one-acp".into()),
            env: Some([("MORE".into(), "2".into())].into()),
            ..AgentOptions::default()
        };
        let change = |options: &AgentOptions, cx: &mut TestAppContext| {
            let options = options.clone();
            agents.update(cx, |it, cx| set(it, &one, options, cx));
            wait_for_the_look(&agents, cx);
        };
        change(&options, cx);
        assert_eq!(times_asked(&folder), asked);
        let spec = launch(cx).unwrap();
        assert_eq!(spec.args, ["$(touch x)"]);
        assert_eq!(spec.env[1], ("MORE".to_owned(), "2".to_owned()));

        // Another command: that one, and none while it is not there.
        let other = folder.join("other");
        options.command = Some(other.clone());
        change(&options, cx);
        let missing = NoLaunch::NotFound {
            program: other.display().to_string(),
            install: None,
        };
        assert_eq!(launch(cx).err(), Some(missing));
        write_program(&other, "echo 3.0.0");
        agents.update(cx, |it, cx| it.look_again(cx));
        wait_for_the_look(&agents, cx);
        let spec = launch(cx).unwrap();
        assert_eq!(spec.program, of("one-acp"));
        let told = ("ONE_PATH".to_owned(), other.display().to_string());
        assert_eq!(spec.env.last(), Some(&told));

        // Of a plugin that has no adapter any more, what was for the adapter is not used.
        let mut without = with_adapter();
        without.adapter = None;
        agents.update(cx, |it, cx| {
            it.unregister_owner("acme", cx);
            it.register(without, cx);
        });
        wait_for_the_look(&agents, cx);
        let spec = launch(cx).unwrap();
        assert_eq!(spec.program, other.display().to_string());
        assert!(spec.args.is_empty());
        assert_eq!(spec.env.len(), 1);

        // It is still so for the plugin loaded again, and not for one of another plugin.
        agents.update(cx, |it, cx| {
            it.unregister_owner("acme", cx);
            it.register(with_adapter(), cx);
            it.register(agent("other", "one"), cx);
        });
        wait_for_the_look(&agents, cx);
        assert_eq!(launch(cx).unwrap().args, ["$(touch x)"]);
        agents.read_with(cx, |it, _| {
            let theirs = it.launch(&key("other", "one"), &project).unwrap();
            assert_eq!(theirs.program, of("one"));
            assert!(theirs.args.is_empty());
        });

        // What cannot be read is not as if nothing were changed.
        let files = fs::read_dir(folder.join("sessions/agents")).unwrap();
        let files: Vec<_> = files.map(|it| it.unwrap().path()).collect();
        assert_eq!(files.len(), 1);
        fs::write(&files[0], "?").unwrap();
        agents.update(cx, |it, cx| it.look_again(cx));
        wait_for_the_look(&agents, cx);
        assert!(matches!(launch(cx), Err(NoLaunch::Options(_))));
        remove_machine(&folder);
    }

    #[gpui::test]
    fn what_another_ide_changed_is_not_started_with_the_program_there_was(cx: &mut TestAppContext) {
        let folder = machine("other-ide");
        let agents = agents_of(&folder, cx);
        cx.update(|cx| cx.set_global(SessionStore(folder.join("sessions"))));
        write_program(&folder.join("one"), "echo 1.0.0");
        write_program(&folder.join("mine"), "echo 2.0.0");
        let one = key("acme", "one");
        agents.update(cx, |it, cx| {
            it.register(agent("acme", "one"), cx);
            it.look(cx);
        });
        wait_for_the_look(&agents, cx);
        let launch = |cx: &mut TestAppContext| {
            agents.read_with(cx, |agents, _| agents.launch(&one, &folder))
        };
        let old = launch(cx).unwrap().program;

        let options = AgentOptions {
            command: Some(folder.join("mine")),
            args: Some(vec!["--mine".into()]),
            given_to: Some("one".into()),
            ..AgentOptions::default()
        };
        let kept = xm_project::KeptAgentOptions::new(&folder.join("sessions"));
        kept.write("acme", "one", &options).unwrap();
        // The shell does not answer yet: only what is written is known.
        fs::write(folder.join("wait"), "").unwrap();
        agents.update(cx, |it, cx| it.look_again(cx));
        let started = std::time::Instant::now();
        loop {
            cx.run_until_parked();
            match launch(cx) {
                Ok(spec) => {
                    assert_eq!(spec.program, old);
                    assert!(spec.args.is_empty(), "{:?} for {old}", spec.args);
                }
                Err(why) => {
                    assert_eq!(why, NoLaunch::NotLooked);
                    break;
                }
            }
            assert!(started.elapsed().as_secs() < 60, "they are not read");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        fs::remove_file(folder.join("wait")).unwrap();
        wait_for_the_look(&agents, cx);
        let spec = launch(cx).unwrap();
        assert_eq!(spec.program, folder.join("mine").display().to_string());
        assert_eq!(spec.args, ["--mine"]);
        remove_machine(&folder);
    }

    #[gpui::test]
    fn what_is_changed_during_a_look_is_not_undone_by_it(cx: &mut TestAppContext) {
        let folder = machine("changed");
        let agents = agents_of(&folder, cx);
        cx.update(|cx| cx.set_global(SessionStore(folder.join("sessions"))));
        write_program(&folder.join("one"), "echo 1.0.0");
        write_program(&folder.join("mine"), "echo 2.0.0");
        fs::write(folder.join("wait"), "").unwrap();
        let (one, mine) = (key("acme", "one"), folder.join("mine"));
        agents.update(cx, |it, cx| {
            it.register(agent("acme", "one"), cx);
            it.look(cx);
            let options = AgentOptions {
                command: Some(mine.clone()),
                ..AgentOptions::default()
            };
            set(it, &one, options, cx);
        });
        fs::remove_file(folder.join("wait")).unwrap();
        wait_for_the_look(&agents, cx);
        agents.read_with(cx, |it, _| {
            let command = &it.installed(&one).unwrap().command;
            assert_eq!(command.path(), Some(&*mine));
            assert_eq!(command.version(), Some("2.0.0"));
        });
        remove_machine(&folder);
    }
}
