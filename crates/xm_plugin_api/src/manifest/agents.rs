//! `contributes.agents`: the coding agents a plugin makes known (decision-122).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::agent_instructions::{
    AgentInstructionsContribution, RawInstructions, check_instructions,
};
use super::agent_mcp_json::{AgentMcpJsonContribution, RawMcpJson, check_mcp_json};
use super::agent_project_commands::{
    AgentProjectCommandsContribution, RawProjectCommands, check_project_commands,
};
use super::agent_project_rules::{
    AgentProjectRulesContribution, RawProjectRules, check_project_rules,
};
use super::agent_provider::{AgentProviderContribution, RawProvider, check_provider};
use super::agent_roles::{AgentRolesContribution, RawRoles, check_roles};
use super::agent_skills::{AgentSkillsContribution, RawSkills, check_skills};
use super::agent_updates::{AgentUpdatesContribution, RawUpdates, check_updates};
use super::{
    Capability, ManifestError, check_icon, check_install, check_line, check_local_id,
    check_program, check_seen, check_title, invalid, program_path,
};

/// The most characters of what an agent does without asking: it is read, and not looked up.
const MAX_UNASKED: usize = 500;
/// And of what is said of getting it: it is read beside a command, or in place of one.
const MAX_ON_INSTALL: usize = 300;
/// The most characters of the address of a page: it is shown whole.
const MAX_PAGE: usize = 200;

/// A coding agent the IDE starts and talks to itself, with the Agent Client Protocol on the
/// standard input and output of a program (decision-121): its own program, or an adapter
/// that stands before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentContribution {
    /// Unique within the plugin.
    pub id: String,
    /// What the user reads.
    pub name: String,
    /// The path of its icon, as [`super::Manifest::icon`].
    pub icon: Option<PathBuf>,
    /// The icon for dark themes, if it is not the same one.
    pub icon_dark: Option<PathBuf>,
    /// The agent's own command, which the user has or installs, named as the program of a
    /// language server ([`super::LanguageServerContribution::program`]).
    pub program: String,
    /// What makes the program speak the protocol. Empty with an adapter, which speaks it.
    pub args: Vec<String>,
    /// Added to the environment of the program when it speaks the protocol. Empty with an
    /// adapter, which has its own.
    pub env: BTreeMap<String, String>,
    /// Where the files of its subagents are, if it has them.
    pub roles: Option<AgentRolesContribution>,
    /// The files with instructions that it reads by itself, if its plugin names them.
    pub instructions: Option<AgentInstructionsContribution>,
    /// Where its skills are, if it has them and its plugin says it.
    pub skills: Option<AgentSkillsContribution>,
    /// Whether it can sign in by itself to the service of a connector with an address. `None` if its
    /// plugin does not say.
    pub connector_sign_in: Option<bool>,
    /// Whether it takes the servers of tools that a chat comes with. `None` if its plugin does not say.
    pub takes_connectors: Option<bool>,
    /// Whether it gives itself the servers of tools that the `.mcp.json` of a project names. `None` if
    /// its plugin does not say.
    pub reads_mcp_json: Option<bool>,
    /// What it does about them, if it does and its plugin says more.
    pub mcp_json: Option<AgentMcpJsonContribution>,
    /// Where the files of a project name commands that it runs without asking the user in a chat.
    pub project_commands: Vec<AgentProjectCommandsContribution>,
    /// Where they can have rules by which it does things without asking the user.
    pub project_rules: Vec<AgentProjectRulesContribution>,
    /// The variables by which it takes a provider of models, if it takes one so.
    pub provider: Option<AgentProviderContribution>,
    /// What it does without asking the user first, as it comes, in the words of its plugin: one line
    /// of plain text. `None` if its plugin does not say, which is not that it asks.
    pub unasked: Option<String>,
    /// Where its newest version is found and how it is updated, if its plugin says it.
    pub updates: Option<AgentUpdatesContribution>,
    /// The command that gets the program, one line, shown to the user.
    pub install: Option<String>,
    /// What that command brings or changes besides, in the words of the plugin: one line of plain
    /// text. `None` if its plugin does not say, which is not that there is nothing.
    pub install_brings: Option<String>,
    /// Without such a command, how the program is got.
    pub how_to_install: Option<AgentHowToInstall>,
    /// The program that speaks the protocol for an agent whose own does not.
    pub adapter: Option<AgentAdapterContribution>,
    /// What the user works with in a terminal, if the agent has that (decision-132).
    pub own_interface: Option<AgentInterfaceContribution>,
}

/// How the user gets an agent for which there is no command that the IDE can run.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentHowToInstall {
    /// In the words of the plugin, one line of plain text: why there is none, and what to do.
    pub says: String,
    /// The page of its maker: an address of `https` with nothing in it that could make it seem
    /// another.
    pub page: Option<String>,
}

/// The command that opens the agent's own interface in a terminal.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentInterfaceContribution {
    /// Named as the program of a language server. `None` if it is the agent's own command, also
    /// when the user chose another for it.
    pub program: Option<String>,
    pub args: Vec<String>,
    /// In place of `args`, what opens a past chat there: one of them has [`Self::CHAT`]. `None` if its
    /// plugin does not say.
    pub resume: Option<Vec<String>>,
}

/// The program that speaks the Agent Client Protocol for an agent, and runs the agent's own
/// command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentAdapterContribution {
    /// Named as the program of a language server.
    pub program: String,
    pub args: Vec<String>,
    /// Added to the environment of the adapter.
    pub env: BTreeMap<String, String>,
    /// The variable of its environment that tells it where the agent's own command is. The
    /// IDE always sets it, and does not start the adapter without the command: some bring a
    /// copy of their own, and would run that one instead of the user's.
    pub command_env: String,
    /// The command that gets the adapter, one line, shown to the user.
    pub install: Option<String>,
    /// As [`AgentContribution::install_brings`], of the command that gets the adapter.
    pub install_brings: Option<String>,
}

impl AgentContribution {
    /// The agent's own command, for a plugin installed in `folder`; see
    /// [`super::LanguageServerContribution::program_path`].
    #[must_use]
    pub fn program_path(&self, folder: &Path) -> PathBuf {
        program_path(&self.program, folder)
    }
}

impl AgentInterfaceContribution {
    /// Stands for the agent's name for the chat, in the argument that has it.
    pub const CHAT: &str = "{id}";

    /// The program, if it is not the agent's command, for a plugin installed in `folder`; see
    /// [`super::LanguageServerContribution::program_path`].
    #[must_use]
    pub fn program_path(&self, folder: &Path) -> Option<PathBuf> {
        let program = self.program.as_ref();
        program.map(|program| program_path(program, folder))
    }
}

impl AgentAdapterContribution {
    /// The adapter to start, for a plugin installed in `folder`; see
    /// [`super::LanguageServerContribution::program_path`].
    #[must_use]
    pub fn program_path(&self, folder: &Path) -> PathBuf {
        program_path(&self.program, folder)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawAgent {
    id: String,
    name: String,
    icon: Option<String>,
    icon_dark: Option<String>,
    program: String,
    args: Option<Vec<String>>,
    env: Option<BTreeMap<String, String>>,
    roles: Option<RawRoles>,
    instructions: Option<RawInstructions>,
    skills: Option<RawSkills>,
    #[serde(rename = "connector-sign-in")]
    connector_sign_in: Option<bool>,
    #[serde(rename = "takes-connectors")]
    takes_connectors: Option<bool>,
    #[serde(rename = "reads-mcp-json")]
    reads_mcp_json: Option<bool>,
    #[serde(rename = "mcp-json")]
    mcp_json: Option<RawMcpJson>,
    #[serde(default, rename = "project-commands")]
    project_commands: Vec<RawProjectCommands>,
    #[serde(default, rename = "project-rules")]
    project_rules: Vec<RawProjectRules>,
    provider: Option<RawProvider>,
    unasked: Option<String>,
    updates: Option<RawUpdates>,
    install: Option<String>,
    #[serde(rename = "install-brings")]
    install_brings: Option<String>,
    #[serde(rename = "how-to-install")]
    how_to_install: Option<AgentHowToInstall>,
    adapter: Option<RawAdapter>,
    terminal: Option<Vec<String>>,
    #[serde(rename = "terminal-resume")]
    terminal_resume: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAdapter {
    program: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(rename = "command-env")]
    command_env: String,
    install: Option<String>,
    #[serde(rename = "install-brings")]
    install_brings: Option<String>,
}

/// Checks the agents of a manifest that declares `capabilities`.
pub(super) fn check_agents(
    agents: Vec<RawAgent>,
    capabilities: &[Capability],
) -> Result<Vec<AgentContribution>, ManifestError> {
    if !agents.is_empty() && !capabilities.contains(&Capability::Process) {
        let message = "an agent needs the capability 'process'";
        return Err(invalid("capabilities", message));
    }
    let mut seen = HashSet::new();
    let checked = agents.into_iter().enumerate().map(|(index, agent)| {
        let field = |key: &str| format!("contributes.agents[{index}].{key}");
        check_local_id(field("id"), &agent.id, &mut seen)?;
        check_agent(&field, agent)
    });
    checked.collect()
}

fn check_agent(
    field: &dyn Fn(&str) -> String,
    agent: RawAgent,
) -> Result<AgentContribution, ManifestError> {
    check_title(field("name"), &agent.name)?;
    let icon = |key: &str, icon: Option<String>| {
        icon.map(|icon| check_icon(&field(key), &icon)).transpose()
    };
    let (light, dark) = (
        icon("icon", agent.icon)?,
        icon("icon_dark", agent.icon_dark)?,
    );
    if light.is_none() && dark.is_some() {
        let message = "needs an icon for light themes too";
        return Err(invalid(field("icon_dark"), message));
    }
    check_program(field("program"), &agent.program)?;
    check_install(field("install"), agent.install.as_deref())?;
    check_brings(field, &agent.install, &agent.install_brings)?;
    if let Some(how) = &agent.how_to_install {
        if agent.install.is_some() {
            let message = "is for an agent without install, the command that gets it";
            return Err(invalid(field("how-to-install"), message));
        }
        check_line(field("how-to-install.says"), &how.says, MAX_ON_INSTALL)?;
        if let Some(page) = &how.page {
            check_page(field("how-to-install.page"), page)?;
        }
    }
    if let Some(unasked) = &agent.unasked {
        check_line(field("unasked"), unasked, MAX_UNASKED)?;
    }
    // They are of the program that speaks the protocol: there would be two places to look.
    if agent.adapter.is_some() {
        for (key, is_there) in [("args", agent.args.is_some()), ("env", agent.env.is_some())] {
            if is_there {
                let message = format!("with an adapter they are the adapter's: adapter.{key}");
                return Err(invalid(field(key), message));
            }
        }
    }
    let args = agent.args.unwrap_or_default();
    check_args(&field("args"), &args)?;
    let env = agent.env.unwrap_or_default();
    check_env(&field("env"), &env)?;
    let roles = agent.roles.map(|roles| {
        let field = |key: &str| field(&format!("roles.{key}"));
        check_roles(&field, roles)
    });
    let roles = roles.transpose()?;
    let instructions = agent.instructions.map(|its| {
        let field = |key: &str| field(&format!("instructions.{key}"));
        check_instructions(&field, its)
    });
    let instructions = instructions.transpose()?;
    let skills = agent.skills.map(|its| {
        let field = |key: &str| field(&format!("skills.{key}"));
        check_skills(&field, its)
    });
    let skills = skills.transpose()?;
    let updates = agent.updates.map(|its| {
        let field = |key: &str| field(&format!("updates.{key}"));
        check_updates(&field, its)
    });
    let updates = updates.transpose()?;
    let mcp_json = agent.mcp_json.map(|its| {
        let field = |key: &str| field(&format!("mcp-json{key}"));
        check_mcp_json(&field, its, agent.reads_mcp_json)
    });
    let mcp_json = mcp_json.transpose()?;
    let project_commands =
        check_project_commands(&field("project-commands"), agent.project_commands)?;
    let project_rules = check_project_rules(&field("project-rules"), agent.project_rules)?;
    let adapter = agent.adapter.map(|adapter| {
        let field = |key: &str| field(&format!("adapter.{key}"));
        check_adapter(&field, adapter)
    });
    let adapter = adapter.transpose()?;
    let provider = agent.provider.map(|provider| {
        let field = |key: &str| field(&format!("provider.{key}"));
        let command_env = adapter.as_ref().map(|it| &it.command_env);
        let its = adapter.as_ref().map_or(&env, |it| &it.env);
        let set: BTreeSet<_> = its.keys().chain(command_env).map(|it| &**it).collect();
        check_provider(&field, provider, &set)
    });
    let provider = provider.transpose()?;
    let mut own_interface = match agent.terminal {
        Some(command) => check_interface(&field("terminal"), command, &agent.program)?,
        // The command alone. One that speaks the protocol with no arguments and no adapter does
        // nothing else.
        None => {
            let is_there = adapter.is_some() || !args.is_empty();
            is_there.then(AgentInterfaceContribution::default)
        }
    };
    if let Some(args) = agent.terminal_resume {
        let field = field("terminal-resume");
        check_resume(&field, &args)?;
        let none = || {
            invalid(
                field,
                "there is no interface in a terminal to open a chat in",
            )
        };
        own_interface.as_mut().ok_or_else(none)?.resume = Some(args);
    }
    Ok(AgentContribution {
        id: agent.id,
        name: agent.name,
        icon: light,
        icon_dark: dark,
        program: agent.program,
        args,
        env,
        roles,
        instructions,
        skills,
        connector_sign_in: agent.connector_sign_in,
        takes_connectors: agent.takes_connectors,
        reads_mcp_json: agent.reads_mcp_json,
        mcp_json,
        project_commands,
        project_rules,
        provider,
        unasked: agent.unasked,
        updates,
        install: agent.install,
        install_brings: agent.install_brings,
        how_to_install: agent.how_to_install,
        adapter,
        own_interface,
    })
}

/// `brings` says what the command `install`, which is beside it, brings besides.
fn check_brings(
    field: &dyn Fn(&str) -> String,
    install: &Option<String>,
    brings: &Option<String>,
) -> Result<(), ManifestError> {
    let field = field("install-brings");
    match brings {
        Some(_) if install.is_none() => {
            let message = "is what the command of install brings besides, and there is none";
            Err(invalid(field, message))
        }
        Some(brings) => check_line(field, brings, MAX_ON_INSTALL),
        None => Ok(()),
    }
}

/// `page`, which the user can open, must lead where it seems to: its server is a name of plain
/// letters, with nothing before or after it, and the rest has no sign that is read as another.
fn check_page(field: String, page: &str) -> Result<(), ManifestError> {
    check_line(field.clone(), page, MAX_PAGE)?;
    let rest = page.strip_prefix("https://");
    let host = rest.and_then(|it| it.split(['/', '?', '#']).next());
    let is_part = |it: &str| {
        let is_letter = |it: char| it.is_ascii_lowercase() || it.is_ascii_digit() || it == '-';
        // One with xn-- has letters that are not these, and can pass for others.
        !it.is_empty() && it.chars().all(is_letter) && !it.starts_with("xn--")
    };
    let is_host = host
        .and_then(|it| it.rsplit_once('.'))
        .is_some_and(|(name, end)| {
            // A number is an address too, also one written with an x.
            name.split('.').all(is_part)
                && end.chars().all(|it| it.is_ascii_lowercase())
                && !end.is_empty()
        });
    let is_plain = |it: char| it.is_ascii_graphic() && !"\\\"<>^`{|}".contains(it);
    if !is_host || !page.chars().all(is_plain) {
        let message = "must be an address as https://example.com/page: with the name of its server in \
                       small letters from a to z, digits and '-', no user, password or port, and no \
                       spaces or signs that an address cannot have";
        return Err(invalid(field, message));
    }
    Ok(())
}

/// `command`, the list at `field`, is a program and its arguments, or nothing if there is none.
/// The page of the agent shows it to the user. `own` is the agent's own command.
fn check_interface(
    field: &str,
    command: Vec<String>,
    own: &str,
) -> Result<Option<AgentInterfaceContribution>, ManifestError> {
    for (at, part) in command.iter().enumerate() {
        check_seen(&format!("{field}[{at}]"), part)?;
    }
    let mut args = command.into_iter();
    let Some(program) = args.next() else {
        return Ok(None);
    };
    check_program(format!("{field}[0]"), &program)?;
    Ok(Some(AgentInterfaceContribution {
        program: (program != own).then_some(program),
        args: args.collect(),
        resume: None,
    }))
}

/// `args`, the list at `field`, have one place for the name of a chat. No other is known, so that
/// one of a newer IDE is refused and not given to the program as it is.
fn check_resume(field: &str, args: &[String]) -> Result<(), ManifestError> {
    const CHAT: &str = AgentInterfaceContribution::CHAT;
    let mut places = 0;
    for (at, arg) in args.iter().enumerate() {
        let field = format!("{field}[{at}]");
        check_seen(&field, arg)?;
        places += arg.matches(CHAT).count();
        if arg.replace(CHAT, "").contains(['{', '}']) {
            let message =
                format!("{arg:?} has a brace that is not of {CHAT}, the only place there is");
            return Err(invalid(field, message));
        }
    }
    if places != 1 {
        let message = format!("{CHAT}, where the name of the chat goes, must be there once");
        return Err(invalid(field, message));
    }
    Ok(())
}

fn check_adapter(
    field: &dyn Fn(&str) -> String,
    adapter: RawAdapter,
) -> Result<AgentAdapterContribution, ManifestError> {
    check_program(field("program"), &adapter.program)?;
    check_install(field("install"), adapter.install.as_deref())?;
    check_brings(field, &adapter.install, &adapter.install_brings)?;
    check_args(&field("args"), &adapter.args)?;
    check_env(&field("env"), &adapter.env)?;
    let name = &adapter.command_env;
    check_variable(field("command-env"), name)?;
    if adapter.env.contains_key(name) {
        let message = format!("'{name}' is in adapter.env too: the IDE sets it");
        return Err(invalid(field("command-env"), message));
    }
    Ok(AgentAdapterContribution {
        program: adapter.program,
        args: adapter.args,
        env: adapter.env,
        command_env: adapter.command_env,
        install: adapter.install,
        install_brings: adapter.install_brings,
    })
}

/// `args`, the list at `field`, must be ones a process can be started with.
fn check_args(field: &str, args: &[String]) -> Result<(), ManifestError> {
    match args.iter().position(|arg| arg.contains('\0')) {
        Some(at) => {
            let message = "an argument cannot hold the character 0";
            Err(invalid(format!("{field}[{at}]"), message))
        }
        None => Ok(()),
    }
}

/// `env`, the table at `field`, must be one a process can be started with.
pub(super) fn check_env(field: &str, env: &BTreeMap<String, String>) -> Result<(), ManifestError> {
    for (name, value) in env {
        check_variable(field.into(), name)?;
        if value.contains('\0') {
            let message = "a variable cannot hold the character 0";
            return Err(invalid(format!("{field}.{name}"), message));
        }
    }
    Ok(())
}

/// `name` must be one the environment can have, on any system.
pub(super) fn check_variable(field: String, name: &str) -> Result<(), ManifestError> {
    let is_odd = |it: char| it == '=' || it.is_whitespace() || it.is_control();
    if name.is_empty() || name.contains(is_odd) {
        let message = format!("{name:?} must be the name of a variable, without '=' or spaces");
        return Err(invalid(field, message));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::Manifest;
    use super::*;

    /// A plugin that is only its manifest, with an agent of each shape.
    const CATALOG: &str = r#"
id = "acme.agents"
name = "Agents"
version = "0.1.0"
api_version = "0.1"
capabilities = ["process"]

[[contributes.agents]]
id = "claude"
name = "Claude Agent"
icon = "icons/claude.svg"
icon_dark = "icons/claude-dark.svg"
program = "claude"
install = "npm install -g @anthropic-ai/claude-code"

[contributes.agents.adapter]
program = "claude-agent-acp"
command-env = "CLAUDE_CODE_EXECUTABLE"
install = "npm install -g @agentclientprotocol/claude-agent-acp"

[[contributes.agents]]
id = "codex"
name = "Codex"
program = "codex"
install = "npm install -g @openai/codex"

[contributes.agents.adapter]
program = "bin/codex-acp"
args = ["--quiet"]
env = { LOG = "" }
command-env = "CODEX_PATH"

[[contributes.agents]]
id = "opencode"
name = "OpenCode"
icon = "icons/opencode.png"
program = "opencode"
args = ["acp"]
env = { MODE = "a b", ON = "1" }
install = "npm install -g opencode-ai"

[[contributes.agents]]
id = "bridge"
name = "Bridge"
program = "bin/bridge"
"#;

    /// `CATALOG` with `from` replaced by `to`, which must be there.
    fn changed(from: &str, to: &str) -> String {
        assert!(CATALOG.contains(from), "{from}");
        CATALOG.replacen(from, to, 1)
    }

    #[test]
    fn an_agent_speaks_the_protocol_itself_or_has_an_adapter() {
        let agents = Manifest::parse(CATALOG).unwrap().agents;
        let [claude, codex, opencode, bridge] = &agents[..] else {
            panic!("{agents:?}");
        };

        assert_eq!(
            (claude.id.as_str(), claude.name.as_str()),
            ("claude", "Claude Agent")
        );
        assert_eq!(claude.program, "claude");
        assert_eq!(
            claude.install.as_deref(),
            Some("npm install -g @anthropic-ai/claude-code")
        );
        assert_eq!(
            claude.adapter,
            Some(AgentAdapterContribution {
                program: "claude-agent-acp".into(),
                args: vec![],
                env: BTreeMap::new(),
                command_env: "CLAUDE_CODE_EXECUTABLE".into(),
                install: Some("npm install -g @agentclientprotocol/claude-agent-acp".into()),
                install_brings: None,
            })
        );

        let adapter = codex.adapter.as_ref().unwrap();
        assert_eq!(adapter.args, ["--quiet"]);
        assert_eq!(adapter.env, BTreeMap::from([("LOG".into(), String::new())]));
        assert_eq!(adapter.command_env, "CODEX_PATH");
        // How to get one of the two can be left out.
        assert_eq!(adapter.install, None);
        // Named as other programs: in the PATH, or in the folder of the plugin.
        let folder = Path::new("/plugins/agents");
        assert_eq!(codex.program_path(folder), Path::new("codex"));
        assert_eq!(adapter.program_path(folder), folder.join("bin/codex-acp"));

        assert_eq!(opencode.args, ["acp"]);
        let env = [("MODE", "a b"), ("ON", "1")];
        let env = env.map(|(name, value)| (name.to_string(), value.to_string()));
        assert_eq!(opencode.env, BTreeMap::from(env));
        assert_eq!(opencode.adapter, None);

        // Only a program that does nothing but speak the protocol has no interface.
        let own = agents.iter().map(|it| it.own_interface.clone());
        let alone = || Some(AgentInterfaceContribution::default());
        assert_eq!(own.collect::<Vec<_>>(), [alone(), alone(), alone(), None]);
        assert!(bridge.args.is_empty() && bridge.env.is_empty() && bridge.install.is_none());
    }

    /// Without the key it is not known, which is neither of the two.
    #[test]
    fn an_agent_can_say_what_it_does_about_connectors() {
        let codex = "program = \"codex\"\n";
        let of = |line: &str| {
            let text = changed(codex, &format!("{codex}{line}\n"));
            let of_codex = |it: Manifest| it.agents[1].connector_sign_in;
            Manifest::parse(&text).map(of_codex)
        };
        assert_eq!(of("connector-sign-in = true").unwrap(), Some(true));
        assert_eq!(of("connector-sign-in = false").unwrap(), Some(false));
        assert_eq!(of("").unwrap(), None);
        let of = |line: &str| {
            let text = changed(codex, &format!("{codex}{line}\n"));
            Manifest::parse(&text).map(|it| it.agents[1].takes_connectors)
        };
        assert_eq!(of("takes-connectors = true").unwrap(), Some(true));
        assert_eq!(of("takes-connectors = false").unwrap(), Some(false));
        assert_eq!(of("").unwrap(), None);
        assert!(of("takes-connectors = 'no'").is_err());
        let of = |line: &str| {
            let text = changed(codex, &format!("{codex}{line}\n"));
            Manifest::parse(&text).map(|it| it.agents[1].reads_mcp_json)
        };
        assert_eq!(of("reads-mcp-json = true").unwrap(), Some(true));
        assert_eq!(of("").unwrap(), None);
        for other in ["connector-sign-in = 'no'", "connector_sign_in = true"] {
            assert!(of(other).is_err(), "{other}");
        }
    }

    /// Without the key it is not known, which is not that it asks.
    #[test]
    fn an_agent_can_say_what_it_does_without_asking() {
        let codex = "program = \"codex\"\n";
        let of = |words: &str| {
            let text = changed(codex, &format!("{codex}unasked = \"{words}\"\n"));
            let of_codex = |it: Manifest| it.agents[1].unasked.clone();
            Manifest::parse(&text).map(of_codex)
        };
        let most = "\u{e9}".repeat(MAX_UNASKED);
        for words in ["Runs commands. <b>It</b> *asks* before the rest.", &most] {
            assert_eq!(of(words).unwrap().as_deref(), Some(words));
        }
        let more = format!("{most}e");
        for (words, why) in [
            (" ", "must not be empty"),
            ("Runs commands.\\nIt asks.", "must be one line"),
            ("Runs \u{202e}commands", "is not seen as it is"),
            (&more, "at most 500 characters"),
        ] {
            let said = of(words).unwrap_err().to_string();
            assert!(
                said.contains(why) && said.contains("agents[1].unasked"),
                "{said}"
            );
        }
        assert_eq!(Manifest::parse(CATALOG).unwrap().agents[1].unasked, None);
    }

    #[test]
    fn what_a_command_brings_besides_is_said_beside_it() {
        let own = "install = \"npm install -g @anthropic-ai/claude-code\"\n";
        let its = "install = \"npm install -g @agentclientprotocol/claude-agent-acp\"\n";
        let of = |line: &str, words: &str| {
            let text = changed(line, &format!("{line}install-brings = \"{words}\"\n"));
            Manifest::parse(&text).map(|it| it.agents[0].clone())
        };
        let most = "\u{e9}".repeat(MAX_ON_INSTALL);
        let agent = of(own, &most).unwrap();
        assert_eq!(agent.install_brings, Some(most.clone()));
        assert_eq!(agent.adapter.unwrap().install_brings, None);
        let adapter = of(its, "A program too.").unwrap().adapter.unwrap();
        assert_eq!(adapter.install_brings.as_deref(), Some("A program too."));
        for (line, key) in [(own, "agents[0]."), (its, "agents[0].adapter.")] {
            for (words, why) in [
                (" ", "must not be empty"),
                ("One.\\nTwo.", "must be one line"),
                ("One \u{202e}two", "is not seen as it is"),
                (&format!("{most}e"), "at most 300 characters"),
            ] {
                let said = of(line, words).unwrap_err().to_string();
                let is_said = said.contains(why) && said.contains(&format!("{key}install-brings"));
                assert!(is_said, "{said}");
            }
            // Without a command there is nothing that brings it.
            let text = changed(line, "install-brings = 'A program too.'\n");
            let said = Manifest::parse(&text).unwrap_err().to_string();
            assert!(said.contains(&format!("{key}install-brings")), "{said}");
        }
    }

    #[test]
    fn an_agent_without_a_command_can_say_how_it_is_got() {
        let own = "install = \"npm install -g @openai/codex\"\n";
        let of = |its: &str| {
            let text = changed(own, &format!("how-to-install = {{ {its} }}\n"));
            Manifest::parse(&text).map(|it| it.agents[1].how_to_install.clone().unwrap())
        };
        assert_eq!(of("says = 'By a script.'").unwrap().page, None);
        for page in [
            "https://example.com",
            "https://a-b.docs.example.com/@one/two?a=b&c=%20#three",
        ] {
            let how = of(&format!("says = 'By a script.', page = '{page}'")).unwrap();
            assert_eq!(
                (&*how.says, how.page.as_deref()),
                ("By a script.", Some(page))
            );
        }
        let long = format!("https://example.com/{}", "a".repeat(MAX_PAGE));
        for page in [
            "",
            "http://example.com",
            "HTTPS://example.com",
            "https:/example.com",
            "https://",
            "https://example",
            "https://example.com:8443/",
            "https://bank.com@example.com/",
            "https://:x@example.com/",
            "https://example.com\\\\@bank.com/",
            "https://example.com./",
            "https://a..example.com/",
            "https://Example.com/",
            "https://xn--pple-43d.com/",
            "https://\u{430}pple.com/",
            "https://127.0.0.1/",
            "https://0x7f.0x1/",
            "https://example.com/a b",
            "https://example.com/\u{202e}a",
            "https://example.com/\u{e9}",
            "https://example.com/<a>",
            "file:///etc/hosts",
            "javascript:alert(1)",
            &long,
        ] {
            let said = of(&format!("says = 'By a script.', page = \"{page}\""));
            let said = said.expect_err(page).to_string();
            assert!(said.contains("how-to-install.page"), "{page}: {said}");
        }
        for (its, key) in [
            ("says = ' '", "how-to-install.says"),
            ("says = \"One.\\nTwo.\"", "how-to-install.says"),
            (&format!("says = '{long}{long}'"), "how-to-install.says"),
            ("page = 'https://example.com'", "says"),
            ("says = 'One.', url = 'https://example.com'", "url"),
        ] {
            let said = of(its).unwrap_err().to_string();
            assert!(said.contains(key), "{its}: {said}");
        }
        // Not beside a command: the user would not know which of the two to take.
        let both = changed(
            own,
            &format!("{own}how-to-install = {{ says = 'By a script.' }}\n"),
        );
        let said = Manifest::parse(&both).unwrap_err().to_string();
        assert!(said.contains("agents[1].how-to-install"), "{said}");
    }

    #[test]
    fn an_agent_can_say_what_opens_a_past_chat_in_its_own_interface() {
        let codex = "program = \"codex\"\n";
        let of = |lines: &str| {
            let text = changed(codex, &format!("{codex}{lines}\n"));
            let its = |it: Manifest| it.agents[1].own_interface.clone();
            Manifest::parse(&text).map(its)
        };
        let resume = |args: &str| of(&format!("terminal-resume = {args}"));
        // With the command alone, and beside another command, whose arguments stay.
        let its = resume("['resume', '{id}']").unwrap().unwrap();
        assert_eq!((its.program, its.args), (None, vec![]));
        assert_eq!(its.resume.unwrap(), ["resume", "{id}"]);
        let its = of("terminal = ['ui', 'chat']\nterminal-resume = ['--chat={id}', '']");
        let its = its.unwrap().unwrap();
        assert_eq!(
            (its.program.unwrap(), its.args),
            ("ui".into(), vec!["chat".into()])
        );
        assert_eq!(its.resume.unwrap(), ["--chat={id}", ""]);

        for (args, field) in [
            ("[]", "terminal-resume"),
            ("['resume']", "terminal-resume"),
            ("['{id}', '{id}']", "terminal-resume"),
            ("['{id}{id}']", "terminal-resume"),
            ("['{id}', '{folder}']", "terminal-resume[1]"),
            ("['{ id }']", "terminal-resume[0]"),
            ("['{{id}}']", "terminal-resume[0]"),
            ("['{id}', 'a\u{202e}b']", "terminal-resume[1]"),
            ("['{id}', \"a\\nb\"]", "terminal-resume[1]"),
        ] {
            let error = resume(args).unwrap_err().to_string();
            assert!(error.contains(field), "{args}: {error}");
        }
        assert!(resume("'{id}'").is_err());
        // One with no interface has nothing to open it in.
        let none = of("terminal = []\nterminal-resume = ['{id}']").unwrap_err();
        assert!(none.to_string().contains("no interface"), "{none}");
        let bridge = "program = \"bin/bridge\"\n";
        let text = changed(bridge, &format!("{bridge}terminal-resume = ['{{id}}']\n"));
        assert!(Manifest::parse(&text).is_err());
    }

    #[test]
    fn an_agent_can_say_what_opens_its_own_interface() {
        let bridge = "program = \"bin/bridge\"\n";
        let interface = |terminal: &str| {
            let text = changed(bridge, &format!("{bridge}terminal = {terminal}\n"));
            Manifest::parse(&text).map(|it| it.agents[3].own_interface.clone())
        };
        let chat = interface("['bridge-ui', 'chat', '']").unwrap().unwrap();
        assert_eq!(chat.program.as_deref(), Some("bridge-ui"));
        assert_eq!(chat.args, ["chat", ""]);
        let folder = Path::new("/plugins/agents");
        assert_eq!(chat.program_path(folder), Some("bridge-ui".into()));
        // Its own command, which the user can have chosen another for.
        let own = interface("['bin/bridge', 'chat']").unwrap().unwrap();
        assert_eq!((own.program, own.args), (None, vec!["chat".into()]));
        assert_eq!(own.resume, None);

        // One with arguments can have none.
        let args = "args = [\"acp\"]\n";
        let text = changed(args, &format!("{args}terminal = []\n"));
        let agents = Manifest::parse(&text).unwrap().agents;
        assert_eq!(agents[2].own_interface, None);

        for (terminal, at) in [
            ("['']", 0),
            ("['../bridge']", 0),
            ("['bridge', 'a\u{202e}b']", 1),
            ("['bridge', \"a\\nb\"]", 1),
            ("['bridge', \"\\u0000\"]", 1),
        ] {
            match interface(terminal) {
                Err(ManifestError::Invalid { field, .. }) => {
                    assert_eq!(field, format!("contributes.agents[3].terminal[{at}]"));
                }
                other => panic!("{terminal}: {other:?}"),
            }
        }
        assert!(matches!(
            interface("'bridge'"),
            Err(ManifestError::Syntax(_))
        ));
    }

    #[test]
    fn the_icons_of_agents_are_files_of_the_plugin() {
        let manifest = Manifest::parse(CATALOG).unwrap();
        let claude = &manifest.agents[0];
        assert_eq!(claude.icon.as_deref(), Some(Path::new("icons/claude.svg")));
        let dark = Path::new("icons/claude-dark.svg");
        assert_eq!(claude.icon_dark.as_deref(), Some(dark));
        assert_eq!(manifest.agents[1].icon, None);
        let files: Vec<_> = manifest.files().map(PathBuf::as_path).collect();
        let icons = [
            "icons/claude.svg",
            "icons/claude-dark.svg",
            "icons/opencode.png",
        ];
        assert_eq!(files, icons.map(Path::new));
    }

    #[test]
    fn an_agent_needs_the_capability_to_run_programs() {
        for capabilities in ["", "capabilities = [\"network\"]\n"] {
            let text = changed("capabilities = [\"process\"]\n", capabilities);
            let error = Manifest::parse(&text).unwrap_err().to_string();
            let expected =
                "xmide-plugin.toml: capabilities: an agent needs the capability 'process'";
            assert_eq!(error, expected);
        }
    }

    #[test]
    fn what_is_wrong_in_an_agent_is_refused_with_its_key() {
        let opencode = "program = \"opencode\"\n";
        let args = "args = [\"acp\"]\n";
        let env = "env = { MODE = \"a b\", ON = \"1\" }";
        let install = "install = \"npm install -g opencode-ai\"";
        let codex = "program = \"codex\"\n";
        let adapter = "program = \"bin/codex-acp\"\n";
        let log = "env = { LOG = \"\" }";
        let told = "command-env = \"CODEX_PATH\"";
        let long = format!("install = \"{}\"", "x".repeat(201));
        let cases = [
            (changed("id = \"codex\"", "id = \"Codex\""), "[1].id"),
            (changed("id = \"codex\"", "id = \"claude\""), "[1].id"),
            (changed("name = \"Codex\"", "name = \" \""), "[1].name"),
            (
                changed("icon = \"icons/claude.svg\"", "icon = \"../claude.svg\""),
                "[0].icon",
            ),
            (
                changed("icons/claude-dark.svg", "icons/claude-dark.jpeg"),
                "[0].icon_dark",
            ),
            // Dark alone: a light theme would have none.
            (
                changed("icon = \"icons/claude.svg\"\n", ""),
                "[0].icon_dark",
            ),
            (changed(opencode, "program = \"\"\n"), "[2].program"),
            (changed(opencode, "program = \"../open\"\n"), "[2].program"),
            (changed(install, "install = \"\""), "[2].install"),
            (changed(install, "install = \"a\\nb\""), "[2].install"),
            (changed(install, &long), "[2].install"),
            (changed(env, "env = { \"\" = \"1\" }"), "[2].env"),
            (changed(env, "env = { \"A=B\" = \"1\" }"), "[2].env"),
            (changed(env, "env = { \"A B\" = \"1\" }"), "[2].env"),
            (changed(env, "env = { \"A\\u0007\" = \"1\" }"), "[2].env"),
            (changed(env, "env = { A = \"\\u0000\" }"), "[2].env.A"),
            (
                changed(args, "args = [\"acp\", \"a\\u0000\"]\n"),
                "[2].args[1]",
            ),
            (
                changed("args = [\"--quiet\"]", "args = [\"\\u0000\"]"),
                "[1].adapter.args[0]",
            ),
            // What speaks the protocol is the adapter, also where they say nothing.
            (changed(codex, &format!("{codex}{args}")), "[1].args"),
            (changed(codex, &format!("{codex}args = []\n")), "[1].args"),
            (changed(codex, &format!("{codex}{log}\n")), "[1].env"),
            (
                changed(adapter, "program = \"../codex-acp\"\n"),
                "[1].adapter.program",
            ),
            (
                changed(adapter, &format!("{adapter}install = \" \"\n")),
                "[1].adapter.install",
            ),
            (changed(log, "env = { \"A=\" = \"\" }"), "[1].adapter.env"),
            (
                changed(told, "command-env = \"\""),
                "[1].adapter.command-env",
            ),
            (
                changed(told, "command-env = \"CODEX PATH\""),
                "[1].adapter.command-env",
            ),
            // The IDE sets that one: it would not be known which of the two wins.
            (
                changed(told, "command-env = \"LOG\""),
                "[1].adapter.command-env",
            ),
        ];
        for (text, key) in cases {
            match Manifest::parse(&text) {
                Err(ManifestError::Invalid { field, message }) => {
                    assert_eq!(field, format!("contributes.agents{key}"), "{message}");
                }
                other => panic!("{key}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_line_with_characters_that_are_not_seen_is_refused() {
        let install = "npm install -g opencode-ai";
        // One of each kind: the soft hyphen, joined and filled, zero width, the direction,
        // the separators of lines and paragraphs, those of notes, variants, tags, an empty sign,
        // one of music, and two spaces that are not the usual one.
        for hidden in [
            '\u{ad}',
            '\u{34f}',
            '\u{3164}',
            '\u{180e}',
            '\u{200b}',
            '\u{200d}',
            '\u{2060}',
            '\u{feff}',
            '\u{61c}',
            '\u{200f}',
            '\u{202e}',
            '\u{2066}',
            '\u{2028}',
            '\u{2029}',
            '\u{fffa}',
            '\u{fe0f}',
            '\u{e0041}',
            '\u{2800}',
            '\u{1d173}',
            '\u{a0}',
            '\u{3000}',
        ] {
            let text = changed(install, &format!("npm install{hidden} -g x"));
            match Manifest::parse(&text) {
                Err(ManifestError::Invalid { field, message }) => {
                    assert_eq!(field, "contributes.agents[2].install");
                    let code = format!("U+{:04X}", u32::from(hidden));
                    assert!(message.contains(&code), "{message}");
                }
                other => panic!("{hidden:?}: {other:?}"),
            }
        }
        // In what may be a command the sign that is right in an emoji is not taken either.
        let emoji = changed(install, "npm install \u{2764}\u{fe0f}");
        assert!(Manifest::parse(&emoji).is_err());
        // Letters of any language are seen.
        assert!(Manifest::parse(&changed(install, "instálalo — 安装")).is_ok());
    }

    /// The examples an author copies are taken: those of the guide, and that of the format.
    #[test]
    fn the_examples_that_are_written_down_are_read() {
        let head = "id = \"a.b\"\nname = \"B\"\nversion = \"0.1.0\"\napi_version = \"0.1\"\n";
        let ids = |text: &str| {
            let manifest = Manifest::parse(&format!("{head}{text}")).unwrap();
            let agents = manifest.agents.into_iter();
            let ids = agents.map(|it| (it.id, it.adapter.is_some()));
            ids.collect::<Vec<_>>()
        };
        let both = [("opencode".to_string(), false), ("codex".to_string(), true)];

        let guide = include_str!("../../README.md");
        let (_, section) = guide.split_once("\n## Coding agents\n").unwrap();
        let (section, _) = section.split_once("\n## ").unwrap();
        let blocks = section.split("```toml\n").skip(1);
        let blocks = blocks.map(|it| it.split_once("```").unwrap().0);
        // Two have the same table: that with `reads`, or with a folder for a variable, is of another agent.
        // So is that with no command.
        let others = ["\nreads = ", "\"~\" = ", "how-to-install = "];
        let is_other = |it: &&str| others.iter().any(|other| it.contains(other));
        let (other, its): (Vec<_>, Vec<_>) = blocks.partition(is_other);
        assert_eq!(ids(&its.concat()), both);
        let agent =
            "capabilities = [\"process\"]\n[[contributes.agents]]\nid = \"omp\"\nname = \"O\"";
        let other = format!("{agent}\nprogram = \"omp\"\n{}", other.concat());
        assert_eq!(ids(&other), [("omp".to_string(), false)]);

        let format = include_str!("../manifest.rs");
        let (_, format) = format.split_once("//! [[contributes.agents]]").unwrap();
        let (format, _) = format.split_once("//! [contributes.decorations]").unwrap();
        let lines = format.lines().map(|it| it.trim_start_matches("//!"));
        let lines = lines.collect::<Vec<_>>().join("\n");
        let text = format!("capabilities = [\"process\"]\n[[contributes.agents]]{lines}");
        assert_eq!(ids(&text), both);
    }

    #[test]
    fn keys_an_agent_does_not_have_or_lacks_are_refused_by_name() {
        let codex = "program = \"codex\"\n";
        let told = "command-env = \"CODEX_PATH\"";
        for (text, key) in [
            (
                changed(codex, "program = \"codex\"\nversion = \"1\"\n"),
                "version",
            ),
            (changed(told, "command_env = \"CODEX_PATH\""), "command_env"),
            // Without it the adapter could run a copy of its own.
            (changed(&format!("{told}\n"), ""), "command-env"),
            (changed(codex, ""), "program"),
            (changed("program = \"bin/codex-acp\"\n", ""), "program"),
            (changed("name = \"Codex\"\n", ""), "name"),
            (changed("LOG = \"\"", "LOG = 1"), "LOG"),
        ] {
            match Manifest::parse(&text) {
                Err(ManifestError::Syntax(message)) => assert!(message.contains(key), "{message}"),
                other => panic!("{key}: {other:?}"),
            }
        }
    }
}
