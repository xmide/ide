//! `xmide-plugin.toml`, format v0:
//!
//! ```toml
//! id = "acme.hello"            # publisher.name: lowercase letters, digits and '-'
//! name = "Hello"               # shown to the user
//! version = "1.2.0"            # the plugin's own version: major.minor.patch
//! api_version = "0.1"          # the plugin API it is written against
//! entry = "hello.wasm"         # the WebAssembly component, inside the plugin's folder.
//!                              # Optional: a plugin without one is only its manifest and
//!                              # its files, and contributes nothing that calls its code:
//!                              # kinds of project, languages, language servers, debuggers
//!                              # and agents (decision-57)
//! capabilities = ["process"]   # optional: what it may do beyond the API ("fs", "process",
//!                              # "network"), or be given ("text": what the user writes)
//! icon = "icon.svg"            # optional: a square .svg or .png inside the plugin's folder
//!                              # (decision-40)
//! icon_dark = "icon-dark.svg"  # optional, only with an icon: the one for dark themes
//!
//! [[contributes.commands]]     # optional, any number
//! id = "say-hello"             # unique in this plugin; the action id is "acme.hello.say-hello"
//! title = "Say Hello"          # shown in the command palette
//! key = "cmd-alt-h"            # optional default key binding
//!
//! [[contributes.views]]        # optional, any number
//! id = "greetings"             # unique in this plugin
//! title = "Greetings"
//! location = "side-panel"      # or "secondary-side-panel", the dock on the right,
//!                              # or "bottom-panel", a tab of the dock at the bottom
//! projects = ["cargo"]         # optional: the project kinds, declared below, it is for; it
//!                              # is shown only while the open folder has such a project
//!                              # (decision-63)
//!
//! [[contributes.views.buttons]]  # optional, at most four, only for a "side-panel": buttons
//!                              # in the header over the view above (decision-47)
//! command = "say-hello"        # what a click runs: a command declared above
//! icon = "rotate-cw"           # one of the IDE's, by name: see ICONS
//! title = "Greet Again"        # optional: said with the pointer over it; without it, the
//!                              # title of the command
//!
//! [[contributes.editors]]      # optional, any number: custom editors (decision-12)
//! id = "notebook"              # unique in this plugin
//! title = "Notebook"           # shown where the user chooses an editor
//! patterns = ["*.ipynb"]       # the file names it opens: '*' any run, '?' one character
//! priority = "default"         # optional: "default" opens such files, "option" is only
//!                              # offered for them
//! text = false                 # optional: true if it works on the file's text, which the
//!                              # IDE then reads, saves and undoes (decision-14)
//!
//! [[contributes.projects]]     # optional, any number: kinds of project (decision-25)
//! id = "cargo"                 # unique in this plugin
//! markers = ["Cargo.lock"]     # a folder that holds a file or folder named so is one;
//!                              # the same patterns as for editors
//! outer-markers = ["Cargo.toml"]  # optional: as markers, but only for a folder that is
//!                              # in no other project of this kind (decision-53)
//!
//! [[contributes.languages]]    # optional, any number: languages (decision-28)
//! id = "rust"                  # the language's id, the same for every plugin
//! patterns = ["*.rs"]          # the names of its files; the same patterns as for editors
//! name = "Rust"                # optional: what the user reads; the id without it
//! grammar = "grammars/rust.wasm"  # optional: its tree-sitter grammar as WebAssembly, a
//!                              # file inside the plugin's folder (decision-57); with it,
//! highlights = "queries/rust/highlights.scm"  # the query that says what to colour
//! grammar-name = "rust"        # optional, only with a grammar: what the grammar calls
//!                              # itself, as in the tree_sitter_<name> it exports; without
//!                              # it, the id with '_' for '-'
//! indent_after = [":"]         # optional: what a line that opens a block ends with, besides
//!                              # an opening bracket (decision-45)
//! line_comment = "//"          # optional: what starts a comment up to the end of the line,
//! block_comment = ["/*", "*/"] # and what starts and ends one anywhere (decision-74)
//! not_closed = ["'"]           # optional: opening brackets and quotes that do not bring
//!                              # their closing one when typed (decision-75)
//! icon = "icons/rust.svg"      # optional: the picture of its files where files are listed,
//! icon_dark = "icons/rust-dark.svg"  # and another for dark themes: as the plugin's own
//!                              # icon above (decision-68)
//!
//! [[contributes.language-servers]]  # optional, any number: language servers the IDE
//!                              # starts itself (decision-29); needs the capability "process"
//! id = "rust-analyzer"         # unique in this plugin
//! languages = ["rust"]         # the languages it serves, declared above
//! projects = ["cargo"]         # the project kinds, declared above, in whose roots it runs
//! program = "rust-analyzer"    # a name looked up in PATH, an absolute path, or a path
//!                              # with folders, inside the plugin's folder
//! args = ["--stdio"]           # optional
//! install = "rustup component add rust-analyzer"  # optional: how to get the program, a
//!                              # line shown to the user when it is not there (decision-81)
//!
//! [contributes.language-servers.settings]  # optional: the settings the server is given, of
//!                              # any shape without dates (decision-70). With it, also
//!                              # empty, the server is told it can ask for them
//! rust-analyzer.check.command = "clippy"
//!
//! # Also of a language server (decision-84):
//! commands = ["rust-analyzer.runSingle"]  # optional: the commands of the server that the
//!                              # plugin runs. A lens or a code action that names one is
//!                              # given to it (`run-server-command`), not to the server
//! [contributes.language-servers.experimental]  # optional: what the server is told this
//!                              # client can do under `experimental`, of any shape without
//!                              # dates: how it learns of those commands is its own matter
//! commands = { commands = ["rust-analyzer.runSingle"] }
//!
//! # And of one that checks only what is saved in the editor:
//! check-again = "rust-analyzer/runFlycheck"  # optional: the notification of its own that
//!                              # makes it check all, sent with `{}` once files that another
//!                              # program changed on disk are still
//!
//! [[contributes.debuggers]]    # optional, any number: debuggers (decision-30)
//! id = "lldb"                  # unique in this plugin
//! languages = ["rust"]         # the languages, declared above, in whose files
//!                              # breakpoints can be set
//! program = "lldb-dap"         # optional: its debug adapter, which the IDE starts itself
//!                              # (decision-34), named as a language server's program;
//!                              # needs the capability "process"
//! args = []                    # optional, only with a program
//! install = "install LLVM, or Xcode on macOS"  # optional, only with a program: as a
//!                              # language server's
//! apply-changes = "hotReload"  # optional, only with a program: the request, one of the
//!                              # adapter's own, that applies changed code to the program
//!                              # that runs (decision-93). It is sent without arguments
//!
//! [contributes.debuggers.launch]  # optional, only with a program: the names its adapter
//!                              # gives, in the arguments of a launch, to what a program is
//!                              # started with. A run configuration that is debugged has
//!                              # them filled from its own, where its debug part leaves
//!                              # them out (decision-56). Each is optional.
//! program = "program"          # the program; with it, and only if the debug part names
//! args = "args"                # none, also its arguments
//! cwd = "cwd"                  # the folder it is started in
//! env = "env"                  # its environment
//! env-format = "map"           # optional, only with env: "map" (the default), an object,
//!                              # or "list", texts written NAME=value
//!
//! [contributes.debuggers.attach]  # optional, only with a program: how its adapter is told
//!                              # the process to attach to, for one the user chooses
//!                              # among those that run (decision-85)
//! process = "pid"              # the name it gives, in the arguments of an attach, to
//!                              # the id of the process
//! process-format = "number"    # optional: "number" (the default) or "text"
//! [contributes.debuggers.attach.arguments]  # optional: what else it is told with the
//!                              # attach; in texts, ${root} is the folder that is open
//!
//! [contributes.debuggers.ready]  # optional, only with a program: it debugs programs that
//!                              # wait for the debugger. A run configuration debugged with
//!                              # an attach of it has its own program started first, as
//!                              # when it is run, or the command of its debug part, and
//!                              # the adapter when the program says that it waits
//!                              # (decision-87)
//! line = '^Listening on (?<address>\S+)$'  # how a line of what it prints says so: a
//!                              # regular expression. What a group named in it found is
//!                              # ${name} in the texts of the configuration's arguments
//!
//! [[contributes.debuggers.configurations]]  # optional, only with a program: something
//!                              # the debugger above can be started on, for the file being
//!                              # edited; without any, only run configurations start it
//! name = "Debug this file"     # shown to the user; unique in this debugger
//! request = "launch"           # optional: "launch" (the default) or "attach"
//! [contributes.debuggers.configurations.arguments]  # optional: what the adapter is told
//! program = "${file}"          # with the request, in its own terms; in texts, ${file} is
//! cwd = "${root}"              # the file being edited and ${root} its project's folder
//!
//! [[contributes.agents]]       # optional, any number: coding agents the IDE starts and talks
//!                              # to itself, with the Agent Client Protocol (decision-122);
//!                              # needs the "process" capability
//! id = "opencode"              # unique in this plugin
//! name = "OpenCode"            # shown to the user
//! icon = "icons/opencode.svg"  # optional, as the plugin's own, and so is icon_dark
//! program = "opencode"         # the agent's own command, as in a language server; without
//!                              # arguments it is its own interface, in a terminal
//! args = ["acp"]               # optional: what makes it speak the protocol
//! env = { LOG = "warn" }       # optional: added to its environment when it does
//! install = "npm install -g opencode-ai"  # optional: the command that gets the program, a
//!                              # line of at most 200 characters
//! install-brings = "A program for documents too."  # optional: what that command brings or
//!                              # changes besides, in plain words and one line (decision-160);
//!                              # in place of both, for one that no command gets:
//!                              # how-to-install = { says = "...", page = "https://..." }
//! terminal = ["opencode"]      # optional: the command of its own interface, if it is not the
//!                              # program alone; [] if it has none (decision-132)
//! terminal-resume = ["--session", "{id}"]  # optional: in place of the arguments of terminal,
//!                              # what opens a past chat there; {id} is the agent's name for it
//!                              # (decision-152)
//! connector-sign-in = false    # optional: whether it can sign in by itself to the service of a
//!                              # connector (decision-148); without it that is not known
//! takes-connectors = false     # optional: whether it takes the connectors of a chat (decision-148);
//!                              # without it that is not known, and it is given them
//! reads-mcp-json = true        # optional: whether it gives itself the servers in the .mcp.json of a
//!                              # project (decision-148); without it that is not known
//! mcp-json = { own-yes = true }  # optional, only with reads-mcp-json = true: what it does then
//!                              # ([`AgentMcpJsonContribution`])
//! project-commands = [{ file = ".one/settings.json", commands = ["hooks.*.command"] }]  # optional:
//!                              # where a project names commands that it runs by itself
//!                              # ([`AgentProjectCommandsContribution`])
//! project-rules = [{ file = ".one/settings.json", rules = ["allow.*"] }]  # optional: where a project
//!                              # can have rules by which it does things without asking the user
//!                              # ([`AgentProjectRulesContribution`])
//! unasked = "Changes files. It asks before it runs a command."  # optional: what it does without
//!                              # asking the user, in plain words and one line (decision-159)
//!
//! [[contributes.agents]]       # one whose command does not speak the protocol: it has no args
//! id = "codex"                 # and no env, and says the program that does
//! name = "Codex"
//! program = "codex"
//! install = "npm install -g @openai/codex"
//!
//! [contributes.agents.adapter]  # optional: the program that speaks the protocol for the agent
//! program = "codex-acp"        # as in a language server
//! args = []                    # optional
//! env = { LOG = "warn" }       # optional
//! command-env = "CODEX_PATH"   # needed: the variable that tells it where the agent's own
//!                              # command is; the IDE sets it
//! install = "npm install -g @agentclientprotocol/codex-acp"  # optional
//!                              # optional too: install-brings, as above
//!
//! [contributes.agents.provider]  # optional: how it takes a provider of models of the user, with
//!                              # its key, if it does not take it through the protocol (decision-154)
//! without = ["OTHER_KEY"]      # optional: variables it does not have then, as they count more
//! [contributes.agents.provider.openai-responses]  # one of the kinds, or several: also
//!                              # openai-chat and anthropic
//! address = "OTHER_BASE_URL"   # the variable that the address goes in
//! key = "OTHER_API_KEY"        # the one for the key
//! bearer-key = "OTHER_TOKEN"   # optional: the one for a key sent as Authorization: Bearer
//! model = "OTHER_MODEL"        # optional: it has to be told a model too
//! env = { OTHER_TYPE = "openai" }  # optional: what else goes with an address of this kind
//!
//! [contributes.agents.roles]   # optional: the files that describe the subagents of the agent
//!                              # (decision-128)
//! format = "toml"              # or "markdown", with a header of YAML
//! user = ".codex/agents"       # their folder in the user's: names with /, and the last one
//!                              # is agents, agent or droids
//! user-variable = "CODEX_HOME"  # optional: the variable that has what is before /agents.
//!                              # Or a table (decision-155): the folder each has, "~" for the
//!                              # user's own: { ".config" = "XDG_CONFIG_HOME" }
//! project = [".codex/agents"]  # their folders in a project; one of the two is needed
//! id = "name"                  # what the agent knows one by: "name", "path" (of the file) or
//!                              # "name-or-path"
//! subfolders = true            # optional: false if only the files directly in a folder are
//!                              # read, and not those of folders in it
//! path-separator = "/"         # optional: what joins such a path
//! endings = [".toml"]          # optional: how the files end
//! first = "project"            # optional: whose is used when both have it, or "user"
//! keys = { name = "name", description = "description", instructions = "developer_instructions" }
//!                              # what the agent calls each part; also tools, model and colour.
//!                              # instructions only in toml
//! new = { mode = "subagent" }  # optional: what every new file is given
//!                              # colours, with keys.colour: "hex" or a list of names
//!
//! [contributes.agents.instructions]  # optional: the files with instructions that the agent
//!                              # reads by itself (decision-145), each ending in .md
//! reads = "all"                # optional: all that are there of each list, or only the "first"
//! user = [".codex/AGENTS.override.md"]  # in the user's folder
//! user-fallback = [".codex/AGENTS.md"]  # optional: read if none of user is there
//! user-variable = "CODEX_HOME"  # optional: the variable that has the folder of the first of
//!                              # user; those in another folder stay where they are. Or a table
//! project = ["AGENTS.override.md"]  # in a project, as user; one of the two is needed
//! project-fallback = ["AGENTS.md"]  # optional
//!
//! [contributes.agents.skills]  # optional: where the agent looks for skills (decision-153), each a
//!                              # folder with a SKILL.md
//! user = [".claude/skills"]    # in the user's folder: names with /, and the last one is skills
//! user-variable = "CLAUDE_CONFIG_DIR"  # optional: the variable that has the folder of the first
//!                              # of user; those in another folder stay where they are. Or a table
//! project = [".claude/skills"]  # in a project; one of the two is needed. In each list the first
//!                              # goes first
//! order-known = false          # optional: if that is a guess, and not what the maker says
//! others = "every folder with a dot"  # optional: where it looks too, if that cannot be named: at
//!                              # most 160 characters, for the user
//! id = "name"                  # as of a role; the "path" is the name of the folder
//! first = "user"               # optional: which counts when both have it: "user", "project", or
//!                              # "both" if the agent has the two. Without it that is not known
//! command = "/{id}"            # optional: what the user writes in a chat to have one used
//!
//! [contributes.agents.updates]  # optional: where the newest version of the agent's command is
//!                              # found, and how it is updated (decision-158)
//! npm = "@openai/codex"        # its package. Only its name is sent, to npm
//! channel = "latest"           # optional: the tag of npm that has the newest version
//! run = ["update"]             # optional: with these arguments its own program updates itself
//! blocked-by = "NO_UPDATES"    # optional: if the user has this variable, nothing is asked
//!
//! [contributes.decorations]    # optional, once: the files whose text the plugin decorates
//!                              # in the text editor (decision-33), by language, by name or both
//! languages = ["rust"]         # ids of languages, of this plugin or of any other
//! patterns = ["*.lock"]        # file names, as for an editor
//!
//! [contributes.suggestions]    # optional, once: the plugin suggests what to write next, while
//!                              # the user writes (decision-126); needs the capability "text"
//! languages = ["rust"]         # optional: only in these, of this plugin or of any other;
//!                              # without it, in every file
//!
//! [contributes.tests]          # optional, once: the plugin finds and runs the tests of
//!                              # some projects (decision-35)
//! projects = ["cargo"]         # the project kinds, declared above, in whose roots it does
//! debug = true                 # optional: a test can also be debugged (decision-52)
//! coverage = true              # optional: a run can measure which lines the tests run
//!                              # (decision-86)
//!
//! [contributes.run]            # optional, once: the plugin finds what can be run in some
//!                              # projects (decision-36)
//! projects = ["cargo"]         # the project kinds, declared above, in whose roots it does
//!
//! [[contributes.profilers]]    # optional, any number: ways to record where a program spends
//!                              # its time or its memory (decision-92)
//! id = "sampler"               # unique in this plugin
//! name = "Sampler"             # what the user reads
//! projects = ["cargo"]         # the project kinds, of those in contributes.run, whose run
//!                              # configurations it records
//! measures = ["cpu"]           # what it can measure: "cpu", "memory" or both
//!
//! [contributes.scm]            # optional, once: the plugin is a provider of source control
//!                              # (decision-82)
//! name = "Git"                 # what the user reads
//! markers = [".git"]           # a folder that holds a file or folder named so is one of
//!                              # its repositories; patterns as above
//! quiet = ["lfs/tmp", "*.tmp"] # optional: what the tool writes under the marker, or in a
//!                              # folder that the plugin has watched, also when it only looks:
//!                              # the plugin is not told that it changed (decision-113). Paths
//!                              # from there, each name a pattern; a folder is quiet whole
//!
//! [[contributes.scm.start]]    # optional, at most 4: what it offers where the folder that is
//!                              # open has no repository (decision-118)
//! command = "init"             # one of contributes.commands; its title is on the button
//! without_folder = false       # true: also where no folder is open
//!
//! [[contributes.scm.actions]]  # optional, any number: what it can do (decision-97)
//! id = "stage"                 # unique among those with the same `on`
//! title = "Stage Changes"      # what the user reads
//! on = "file"                  # "repository", "group" or "file": what it is done to; or
//!                              # "message": it is done with what the user writes in the
//!                              # message box of a repository, which is there if one is.
//!                              # The first that can be done is its main one (decision-99);
//!                              # or "lines": a block of changed lines of a file, or those
//!                              # that are selected. The title is then a verb, "Stage", to
//!                              # which the IDE adds "Selected Lines" (decision-101); or
//!                              # "item": of a list (decision-117)
//! groups = ["changes"]         # optional: the ids of the only groups it is for, or lists.
//!                              # One on a "group" is on the heading of a list only if that
//!                              # is named here
//! button = "plus"              # optional: it has a button on the row too, with this icon,
//!                              # one of the IDE's; a row has at most 4
//! when_offered = false         # true: only while the plugin says that it can be done
//! of_file = false              # true, for a "commit" or "commits": only in the history of a
//!                              # file, which the plugin is told (decision-119)
//!
//! [[contributes.problems]]     # optional, any number: how a program of some projects writes
//!                              # a problem in its output, for the IDE to list it when it is
//!                              # run (decision-76)
//! projects = ["cargo"]         # the project kinds, declared above, in whose roots it does
//! source = "rustc"             # what found them, for the user
//! lines = [                    # a regular expression for each line a problem takes, one
//!                              # after the other; what their groups are called says what they
//!                              # are: file, line and message, and if they are written column,
//!                              # end_line, end_column, severity and code
//!     '^(?<severity>error|warning)(\[(?<code>\w+)\])?: (?<message>.+)$',
//!     '^ *--> (?<file>.+):(?<line>\d+):(?<column>\d+)$',
//! ]
//! severity = "error"           # optional: how bad one is that does not say: "error" (the
//!                              # default), "warning", "info" or "hint"
//! repeat = false               # optional, only with several lines: whether the last one can
//!                              # come again, for another problem of the same file
//!
//! [contributes.excludes]       # optional, once: files and folders left out while the plugin
//!                              # is active, as by the user's settings (decision-67); patterns
//!                              # as in a .gitignore, from the root of the project
//! files = ["__pycache__/"]     # as files.exclude: Explorer, Go to File and Find in Files
//! search = ["*.lock"]          # as search.exclude: Find in Files only
//!
//! [[contributes.settings]]     # optional, any number: options the user changes in
//!                              # Preferences (decision-65)
//! key = "check.on-save"        # unique in this plugin; the setting is "acme.hello.check.on-save".
//!                              # Names of lowercase letters, digits, '-' and '_', between dots
//! type = "bool"                # bool, integer, number, text, choice or list (of texts)
//! default = true               # of that type: for a choice one of its values
//! description = "Checks the file each time it is saved."  # what it does, for the user
//! values = ["fast", "full"]    # only for a choice, and needed: at least two, each once
//! min = 1                      # optional, only for an integer or a number, and so is max:
//! max = 10                     # the default must be between them
//! ```
//!
//! Unknown keys are refused rather than ignored, so a typo is found when the plugin is
//! written, not when a feature silently does not work.

use std::collections::HashSet;
use std::fmt;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

mod agent_instructions;
mod agent_mcp_json;
mod agent_project_commands;
mod agent_project_rules;
mod agent_provider;
mod agent_roles;
mod agent_skills;
mod agent_updates;
mod agents;
mod suggestions;
mod user_variables;

pub use agent_instructions::AgentInstructionsContribution;
pub use agent_mcp_json::{AgentLeaveOut, AgentMcpJsonContribution};
pub use agent_project_commands::AgentProjectCommandsContribution;
pub use agent_project_rules::AgentProjectRulesContribution;
pub use agent_provider::{AgentProviderContribution, AgentProviderVariables};
pub use agent_roles::{
    AgentRoleColours, AgentRoleEmptyTools, AgentRoleFormat, AgentRoleId, AgentRoleKeys,
    AgentRoleOwner, AgentRolesContribution,
};
pub use agent_skills::{AgentSkillsContribution, AgentSkillsFirst};
pub use agent_updates::AgentUpdatesContribution;
pub use agents::{AgentAdapterContribution, AgentContribution, AgentHowToInstall};
pub use suggestions::SuggestionsContribution;
pub use user_variables::AgentUserVariables;

/// The name of the manifest file in a plugin's folder.
pub const MANIFEST_FILE: &str = "xmide-plugin.toml";

/// The plugin API version this xmide implements. A manifest must ask for this one.
pub const API_VERSION: &str = "0.1";

/// What a plugin may do beyond the plugin API itself. The user sees these before enabling
/// a plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Capability {
    /// Read and write files outside the open project.
    Fs,
    /// Have the host run programs for it (language servers, debug adapters, build tools).
    Process,
    /// Make network requests through the host.
    Network,
    /// Be given the text of the files the user writes in, while they write.
    Text,
}

impl Capability {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "fs" => Some(Self::Fs),
            "process" => Some(Self::Process),
            "network" => Some(Self::Network),
            "text" => Some(Self::Text),
            _ => None,
        }
    }
}

/// A command the plugin adds: an action in the command palette, with an optional key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandContribution {
    /// Unique within the plugin. The action's id is `<plugin id>.<id>`.
    pub id: String,
    pub title: String,
    /// The default key binding, in the keymap's syntax (`cmd-alt-h`). Checked by the host
    /// when it installs the binding.
    pub key: Option<String>,
}

/// Where a plugin's view is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewLocation {
    /// A panel of the side dock, with an entry in the rail.
    SidePanel,
    /// A panel of the secondary side dock, on the other side of the editor area. That dock
    /// is only there while a plugin has a view in it (decision-11).
    SecondarySidePanel,
    /// A panel of the bottom dock, under the editor area, with a tab there beside the
    /// IDE's own panels (decision-24).
    BottomPanel,
}

/// The names of the IDE's icons, for the buttons of a view: those of Lucide
/// (<https://lucide.dev/icons>). Part of the plugin API: none is ever taken out
/// (decision-47).
pub const ICONS: &[&str] = &[
    "archive",
    "arrow-down-to-dot",
    "arrow-left",
    "arrow-right",
    "arrow-up-from-dot",
    "bug",
    "check",
    "chevron-down",
    "chevron-right",
    "chevrons-down-up",
    "circle-x",
    "cloud-download",
    "cloud-upload",
    "ellipsis",
    "file-diff",
    "file-plus",
    "files",
    "flask-conical",
    "folder-open",
    "git-branch",
    "git-commit-horizontal",
    "git-merge",
    "history",
    "info",
    "logs",
    "menu",
    "minus",
    "moon",
    "panel-left",
    "panel-right",
    "pause",
    "play",
    "plug",
    "plus",
    "redo-dot",
    "rotate-cw",
    "search",
    "settings",
    "square",
    "step-back",
    "step-forward",
    "sun",
    "tag",
    "terminal",
    "trash-2",
    "triangle-alert",
    "undo-2",
    "undo-dot",
    "x",
];

/// How many buttons a view can have in the header of its panel.
pub const MAX_VIEW_BUTTONS: usize = 4;

/// The most characters of a line that says how to get a program.
const MAX_INSTALL: usize = 200;

/// How many commands of a language server a plugin can say it runs.
const MAX_SERVER_COMMANDS: usize = 64;

/// A button in the header over a view of the side dock (decision-47).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewButton {
    /// The id of the command of this plugin a click runs.
    pub command: String,
    /// One of [`ICONS`].
    pub icon: String,
    /// What is said with the pointer over it: its own title, or that of the command.
    pub title: String,
}

/// A view the plugin draws with the UI tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewContribution {
    /// Unique within the plugin.
    pub id: String,
    pub title: String,
    pub location: ViewLocation,
    /// The project kinds of this plugin it is for: it is shown only while the open folder
    /// has a project of one of them. Empty: always shown.
    pub projects: Vec<String>,
    /// Only for a view of the side dock, at most [`MAX_VIEW_BUTTONS`], left to right.
    pub buttons: Vec<ViewButton>,
}

/// Whether a custom editor is what opens the files it names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditorPriority {
    /// Its files open in it, unless the user chose otherwise.
    #[default]
    Default,
    /// Its files open as text; the user can choose it for them.
    Option,
}

/// A custom editor: a view of the plugin that opens files in a tab, in place of the text
/// editor (decision-12).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorContribution {
    /// Unique within the plugin.
    pub id: String,
    pub title: String,
    /// The file names it opens, at least one: `*` stands for any run of characters, `?` for
    /// one, and letters match in either case.
    pub patterns: Vec<String>,
    pub priority: EditorPriority,
    /// Whether it works on the file's text (decision-14): the IDE then reads the file, gives
    /// the editor the text and its changes, and saves and undoes as it does for a text tab.
    /// Otherwise the file is the plugin's to read.
    pub text: bool,
}

impl EditorContribution {
    /// Whether this editor is for the file at `path`, going by the file's name.
    #[must_use]
    pub fn opens(&self, path: &Path) -> bool {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return false;
        };
        self.patterns
            .iter()
            .any(|pattern| pattern_matches(pattern, name))
    }
}

/// A kind of project the plugin knows, found by what its folder holds (decision-25).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectContribution {
    /// Unique within the plugin.
    pub id: String,
    /// The names that mark a folder as a project of this kind, at least one, written like
    /// the patterns of an editor: a folder that directly holds a file or a folder with such
    /// a name is the root of one.
    pub markers: Vec<String>,
    /// Names that mark a folder as `markers` do, but only one that is in no other project
    /// of this kind (decision-53): the top of a workspace, whose parts have the name too.
    pub outer_markers: Vec<String>,
}

impl ProjectContribution {
    /// Whether a file or folder called `name` marks the folder it is in as a project of
    /// this kind.
    #[must_use]
    pub fn marks(&self, name: &str) -> bool {
        let mut markers = self.markers.iter();
        markers.any(|marker| pattern_matches(marker, name))
    }

    /// Whether `name` marks the folder it is in if that is in no other project of this
    /// kind.
    #[must_use]
    pub fn marks_outside(&self, name: &str) -> bool {
        let mut markers = self.outer_markers.iter();
        markers.any(|marker| pattern_matches(marker, name))
    }
}

/// A language, known by the names of its files (decision-28).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageContribution {
    /// The language's id (`rust`, `python`): not the plugin's own, but the one every plugin
    /// and every language server calls the language by. Unique within the plugin.
    pub id: String,
    /// The names of the files written in it, at least one, written like the patterns of an
    /// editor.
    pub patterns: Vec<String>,
    /// What a line that opens a block ends with, besides the opening brackets `( [ {`,
    /// which do in every language: the line after it is indented a level more (decision-45).
    /// One that starts like a word (`do`) is a whole word.
    pub indent_after: Vec<String>,
    /// What starts a comment that goes on to the end of the line (decision-74). One that
    /// ends like a word (`rem`) is a whole word.
    pub line_comment: Option<String>,
    /// What starts and what ends a comment that can be anywhere (decision-74).
    pub block_comment: Option<(String, String)>,
    /// The opening brackets and quotes, of [`PAIRED`], that do not bring their closing one
    /// when typed, as they do in every language that says nothing (decision-75).
    pub not_closed: Vec<char>,
    /// What the language is called for the user (`Rust`); the id without one.
    pub name: Option<String>,
    /// What its files are coloured with, if the plugin brings it (decision-57).
    pub grammar: Option<GrammarContribution>,
    /// The picture of its files where files are listed, as the plugin's own icon is given:
    /// a `.svg` or a `.png` inside the plugin's folder (decision-68).
    pub icon: Option<PathBuf>,
    /// That picture for dark themes, if it is not the same one.
    pub icon_dark: Option<PathBuf>,
}

/// A language's tree-sitter grammar and the query that says what to colour: files inside
/// the plugin's folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrammarContribution {
    /// The grammar as a tree-sitter WebAssembly file (`tree-sitter build --wasm`).
    pub file: PathBuf,
    /// What the grammar calls itself: the file exports `tree_sitter_<name>`.
    pub name: String,
    /// The highlight query. Its capture names say what each piece is, by their first part
    /// before a dot: comment, keyword, string, number, constant, escape, type, constructor,
    /// function, variable, property, operator, punctuation, attribute. Others have no
    /// colour.
    pub highlights: PathBuf,
    /// The injection query, which says what pieces of a file are in another language
    /// (decision-61), if some can be.
    pub injections: Option<PathBuf>,
}

impl LanguageContribution {
    /// Whether a file called `name` is written in this language, and how closely the name
    /// is described: the length of the longest pattern that matches, in characters. When
    /// the patterns of several languages match a name, the longest one says which it is
    /// (`CMakeLists.txt` rather than `*.txt`).
    #[must_use]
    pub fn matches(&self, name: &str) -> Option<usize> {
        let matching = self
            .patterns
            .iter()
            .filter(|pattern| pattern_matches(pattern, name));
        matching.map(|pattern| pattern.chars().count()).max()
    }
}

/// A language server the IDE starts and talks to itself (decision-29): one for each root of
/// its project kinds that has a file of its languages open.
#[derive(Clone, Debug, PartialEq)]
pub struct LanguageServerContribution {
    /// Unique within the plugin.
    pub id: String,
    /// The ids of the languages it serves, at least one, each a language of this manifest.
    pub languages: Vec<String>,
    /// The ids of the project kinds in whose roots it runs, at least one, each a kind of
    /// this manifest.
    pub projects: Vec<String>,
    /// The program to start: a name looked up in `PATH`, an absolute path, or a path with
    /// folders, which is inside the plugin's folder.
    pub program: String,
    pub args: Vec<String>,
    /// How to get the program (decision-81): one line, shown to the user when it is not
    /// there. The IDE never runs it.
    pub install: Option<String>,
    /// The settings it is given (decision-70), by section. `None` for a server that is given
    /// none and is not told that it can ask. There are no dates and only finite numbers in
    /// them: nothing that JSON cannot say.
    pub settings: Option<toml::Table>,
    /// The commands of the server that the plugin runs (decision-84), each once: one that a
    /// code lens or a code action names is given to the plugin and not to the server.
    pub commands: Vec<String>,
    /// What the server is told the client can do, under `experimental` (decision-84), as
    /// written. As JSON-able as the settings.
    pub experimental: Option<toml::Table>,
    /// The notification that makes it run its checks again, sent with `{}` after another
    /// program changed files on disk. For a server that runs them only for a save.
    pub check_again: Option<String>,
}

impl LanguageServerContribution {
    /// The program to start, for a plugin installed in `folder`: a path with folders that
    /// does not start at the root is taken from there, anything else is as written.
    #[must_use]
    pub fn program_path(&self, folder: &Path) -> PathBuf {
        program_path(&self.program, folder)
    }
}

fn program_path(program: &str, folder: &Path) -> PathBuf {
    let program = Path::new(program);
    match program.is_relative() && program.components().count() > 1 {
        true => folder.join(program),
        false => program.to_path_buf(),
    }
}

/// A debugger (decision-30, decision-34). It says where breakpoints make sense: the files
/// of its languages can have them, whether or not anything is being debugged. With an
/// adapter it can also be started.
#[derive(Clone, Debug, PartialEq)]
pub struct DebuggerContribution {
    /// Unique within the plugin.
    pub id: String,
    /// The ids of the languages it can stop in, at least one, each a language of this
    /// manifest.
    pub languages: Vec<String>,
    /// The debug adapter the IDE starts and talks to itself, if the debugger has one.
    pub adapter: Option<DebugAdapterContribution>,
}

/// The debug adapter of a debugger (decision-34).
#[derive(Clone, Debug, PartialEq)]
pub struct DebugAdapterContribution {
    /// The program to start, named as a language server's
    /// ([`LanguageServerContribution::program`]).
    pub program: String,
    pub args: Vec<String>,
    /// How to get the program, as [`LanguageServerContribution::install`].
    pub install: Option<String>,
    /// What the debugger can be started on for the file being edited. Without any, it is
    /// started only for the run configurations that name it (decision-51).
    pub configurations: Vec<DebugConfiguration>,
    /// Which fields of a launch take what a run configuration has (decision-56).
    pub launch: LaunchFields,
    /// How it is told the process to attach to, if it can be (decision-85).
    pub attach: Option<AttachFields>,
    /// For a debugger of programs that wait for it (decision-87): the regular expression
    /// of the line by which such a program says that it waits. What its named groups
    /// found fills the arguments of the attach.
    pub ready: Option<String>,
    /// The adapter's own request that applies changed code to the program (decision-93).
    pub apply_changes: Option<String>,
}

/// How a debug adapter is told, in the arguments of an attach, which process to attach to:
/// one the user chose among those that run.
#[derive(Clone, Debug, PartialEq)]
pub struct AttachFields {
    /// The name the adapter gives to the id of the process.
    pub process: String,
    /// Whether the id is written as a text, and not as a number.
    pub process_as_text: bool,
    /// What else the adapter is told. Its texts can name the [`ATTACH_VARIABLES`]; it holds
    /// no dates and not the field of the process.
    pub arguments: toml::Table,
}

/// The variables the texts of [`AttachFields::arguments`] can name: the folder that is open.
pub const ATTACH_VARIABLES: [&str; 1] = ["root"];

impl AttachFields {
    /// The arguments of an attach to the process `id`, with each variable of their texts
    /// replaced by what `value_of` gives for its name, one of [`ATTACH_VARIABLES`].
    #[must_use]
    pub fn arguments_with(&self, id: u32, value_of: impl Fn(&str) -> String) -> toml::Table {
        let mut arguments = toml::Value::Table(self.arguments.clone());
        fill_in(&mut arguments, &value_of);
        let toml::Value::Table(mut arguments) = arguments else {
            unreachable!("a table stays a table");
        };
        let id = match self.process_as_text {
            true => toml::Value::String(id.to_string()),
            false => toml::Value::Integer(id.into()),
        };
        arguments.insert(self.process.clone(), id);
        arguments
    }
}

/// The names a debug adapter gives, in the arguments of a launch, to what every program
/// is started with. A field without a name is never filled by the IDE.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchFields {
    pub program: Option<String>,
    /// The program's arguments: filled only together with the program.
    pub args: Option<String>,
    pub cwd: Option<String>,
    pub env: Option<String>,
    /// Whether the environment is a list of `NAME=value` texts, and not an object.
    pub env_as_list: bool,
}

impl DebugAdapterContribution {
    /// The program to start, for a plugin installed in `folder`; see
    /// [`LanguageServerContribution::program_path`].
    #[must_use]
    pub fn program_path(&self, folder: &Path) -> PathBuf {
        program_path(&self.program, folder)
    }
}

/// How a debug adapter gets the program to debug.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DebugRequest {
    /// It starts the program.
    #[default]
    Launch,
    /// It joins a program that is running.
    Attach,
}

/// Something a debugger can be started on (decision-34): a request and its arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct DebugConfiguration {
    /// Shown to the user. Unique within the debugger.
    pub name: String,
    pub request: DebugRequest,
    /// What the adapter is told with the request, in its own terms. Its texts can name
    /// the [`CONFIGURATION_VARIABLES`]; it holds no dates. See
    /// [`DebugConfiguration::arguments_with`].
    pub arguments: toml::Table,
}

/// The variables the texts of a debug configuration's arguments can name, as `${file}`:
/// the file being edited when the debugger is started, and the folder of the project that
/// file is in (the folder that is open, if it is in none).
pub const CONFIGURATION_VARIABLES: [&str; 2] = ["file", "root"];

impl DebugConfiguration {
    /// The arguments with each variable of their texts replaced by what `value_of` gives
    /// for its name, one of [`CONFIGURATION_VARIABLES`].
    #[must_use]
    pub fn arguments_with(&self, value_of: impl Fn(&str) -> String) -> toml::Table {
        let mut arguments = toml::Value::Table(self.arguments.clone());
        fill_in(&mut arguments, &value_of);
        match arguments {
            toml::Value::Table(arguments) => arguments,
            _ => unreachable!("a table stays a table"),
        }
    }
}

/// Replaces the variables of every text in `value`.
fn fill_in(value: &mut toml::Value, value_of: &impl Fn(&str) -> String) {
    match value {
        toml::Value::String(text) => {
            let mut filled = String::new();
            for piece in pieces(text) {
                match piece {
                    Ok(Piece::Text(text)) => filled.push_str(text),
                    Ok(Piece::Variable(name)) => filled.push_str(&value_of(name)),
                    // Not in a checked manifest: left as written.
                    Err(rest) => filled.push_str(rest),
                }
            }
            *text = filled;
        }
        toml::Value::Array(values) => values.iter_mut().for_each(|v| fill_in(v, value_of)),
        toml::Value::Table(table) => table.iter_mut().for_each(|(_, v)| fill_in(v, value_of)),
        _ => {}
    }
}

/// A piece of a text with variables.
enum Piece<'a> {
    Text(&'a str),
    /// `${name}`: the name.
    Variable(&'a str),
}

/// Cuts a text at its variables. A `${` that is never closed is an error, with the rest
/// of the text from there; nothing comes after it.
fn pieces(text: &str) -> impl Iterator<Item = Result<Piece<'_>, &str>> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let piece = match rest.find("${") {
            Some(0) => match rest.find('}') {
                Some(end) => {
                    let name = &rest[2..end];
                    rest = &rest[end + 1..];
                    Ok(Piece::Variable(name))
                }
                None => Err(std::mem::take(&mut rest)),
            },
            Some(start) => {
                let (before, after) = rest.split_at(start);
                rest = after;
                Ok(Piece::Text(before))
            }
            None => Ok(Piece::Text(std::mem::take(&mut rest))),
        };
        Some(piece)
    })
}

/// The files whose text the plugin decorates in the text editor (decision-33): those of
/// some languages, those with some names, or both. At least one of the two lists has
/// something.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DecorationsContribution {
    /// The ids of languages, whichever plugin declares them.
    pub languages: Vec<String>,
    /// File names, written like the patterns of an editor.
    pub patterns: Vec<String>,
}

impl DecorationsContribution {
    /// Whether the plugin decorates the file at `path`, written in `language` if the IDE
    /// knows a language for it.
    #[must_use]
    pub fn decorates(&self, path: &Path, language: Option<&str>) -> bool {
        let name = path.file_name().and_then(|name| name.to_str());
        language.is_some_and(|language| self.languages.iter().any(|id| id == language))
            || name.is_some_and(|name| {
                let mut patterns = self.patterns.iter();
                patterns.any(|pattern| pattern_matches(pattern, name))
            })
    }
}

/// The plugin finds and runs tests (decision-35): in the roots of some kinds of project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TestsContribution {
    /// The ids of project kinds of this plugin; at least one.
    pub projects: Vec<String>,
    /// Whether a single test can be debugged (decision-52): the plugin answers
    /// `debug-test` with what to debug.
    pub debug: bool,
    /// Whether a run can be one with coverage (decision-86): the plugin asks
    /// `with-coverage` within `run-tests` and says the lines that were run.
    pub coverage: bool,
}

/// The plugin finds run configurations (decision-36): in the roots of some kinds of
/// project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunContribution {
    /// The ids of project kinds of this plugin; at least one.
    pub projects: Vec<String>,
}

/// What a profiler measures.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum ProfileMeasure {
    /// Where the time goes.
    Cpu,
    /// Where memory is taken.
    Memory,
}

/// A way the plugin has to record a program (decision-92): the plugin runs it and says what
/// it found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfilerContribution {
    /// Unique within the plugin.
    pub id: String,
    /// What the user reads.
    pub name: String,
    /// The ids of the project kinds whose run configurations it records; at least one, each
    /// also in [`RunContribution::projects`].
    pub projects: Vec<String>,
    /// What it can measure; at least one.
    pub measures: Vec<ProfileMeasure>,
}

/// The plugin is a provider of source control (decision-82): it looks after the repositories
/// the IDE finds by their markers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScmContribution {
    /// What the user reads: the name of the tool.
    pub name: String,
    /// The names, or patterns of names, of the files and folders that mark the folder they
    /// are in as a repository; at least one.
    pub markers: Vec<String>,
    /// What is not told when it changes, with all that is in it: patterns of paths with `/`,
    /// from the marker or from a folder that the plugin has watched.
    pub quiet: Vec<String>,
    /// What it can do, in the order of the menu.
    pub actions: Vec<ScmAction>,
    /// What it offers where there is no repository (decision-118).
    pub start: Vec<ScmStart>,
}

/// A command that a provider of source control offers where there is no repository.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScmStart {
    /// One of the commands of the plugin, by its id.
    pub command: String,
    /// Also where no folder is open.
    #[serde(default)]
    pub without_folder: bool,
}

/// What an action of a provider of source control is done to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScmActionOn {
    Repository,
    /// A group of changes, whole.
    Group,
    /// The files that are chosen.
    File,
    /// What the user writes in the message box of the repository, which is there for those of
    /// this kind (decision-99).
    Message,
    /// The head of the repository, where the status bar says it (decision-100): what a click
    /// on it does.
    Head,
    /// How far the head is from what it follows, the same.
    Upstream,
    /// Lines of a file that changed (decision-101): a block of them, or those that are selected.
    Lines,
    /// A commit of the history (decision-105).
    Commit,
    /// Two commits that are chosen together, the same.
    Commits,
    /// A name that points at a commit, as a branch.
    Name,
    /// The items that are chosen of one of the provider's lists (decision-117).
    Item,
}

/// Which names of a history an action is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScmName {
    /// The branch that the head is on.
    CurrentBranch,
    /// Any other.
    Branch,
    RemoteBranch,
    Tag,
    Other,
}

/// Something a provider of source control can do (decision-97).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScmAction {
    /// Unique among those with the same `on`.
    pub id: String,
    pub title: String,
    pub on: ScmActionOn,
    /// The ids of the groups or lists it is for; empty for all. One on a group is on the heading
    /// of a list only if that is here.
    pub groups: Vec<String>,
    /// Which names it is for, if it is on one; empty for all.
    pub names: Vec<ScmName>,
    /// Whether Enter and a double click on a commit do it, or a click on an item: it only shows
    /// something.
    pub opens: bool,
    /// The icon of its button, one of [`ICONS`], if it has one.
    pub button: Option<String>,
    /// Only while the plugin says so (`offers` of `scm.set-repository`).
    pub when_offered: bool,
    /// Only in the history of a file.
    pub of_file: bool,
}

impl ScmContribution {
    /// Whether a file or folder called `name` marks the folder it is in as a repository of
    /// this provider.
    #[must_use]
    pub fn marks(&self, name: &str) -> bool {
        let mut markers = self.markers.iter();
        markers.any(|marker| pattern_matches(marker, name))
    }

    /// Whether the plugin is not told of a change in `path`, from the marker of a repository
    /// or from a folder that it has watched.
    #[must_use]
    pub fn is_quiet(&self, path: &Path) -> bool {
        self.quiet.iter().any(|pattern| {
            let mut names = path.iter();
            pattern.split('/').all(|pattern| {
                let name = names.next();
                name.is_some_and(|name| pattern_matches(pattern, &name.to_string_lossy()))
            })
        })
    }
}

/// How a program writes a problem in its output (decision-76), for the IDE to find those of
/// what is run in the plugin's projects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProblemsContribution {
    /// The ids of project kinds of this plugin; at least one.
    pub projects: Vec<String>,
    /// What found the problems, for the user.
    pub source: String,
    /// A regular expression for each of the lines of a problem; at least one. Among them
    /// they have the groups `file`, `line` and `message`, and no other than
    /// [`PROBLEM_PARTS`].
    pub lines: Vec<String>,
    /// How bad a problem is that does not say.
    pub severity: ProblemSeverity,
    /// Whether the last line can come again, for another problem with the same start.
    pub repeat: bool,
}

/// What the groups of [`ProblemsContribution::lines`] can be called, the needed ones first.
pub const PROBLEM_PARTS: [&str; 8] = [
    "file",
    "line",
    "message",
    "column",
    "end_line",
    "end_column",
    "severity",
    "code",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProblemSeverity {
    #[default]
    Error,
    Warning,
    Info,
    Hint,
}

/// What a plugin leaves out of the project while it is active (decision-67): patterns as in
/// a `.gitignore`, from the root of the project, as the user's `files.exclude` and
/// `search.exclude`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExcludesContribution {
    /// Left out everywhere: the Explorer, Go to File and Find in Files.
    pub files: Vec<String>,
    /// Left out of Find in Files only.
    pub search: Vec<String>,
}

/// The values a setting a plugin contributes can have.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingKind {
    Bool,
    /// A whole number, from `min` to `max` where they are given.
    Integer {
        min: Option<i64>,
        max: Option<i64>,
    },
    /// Any number, from `min` to `max` where they are given.
    Number {
        min: Option<f64>,
        max: Option<f64>,
    },
    Text,
    /// One of these texts, at least two.
    Choice(Vec<String>),
    /// A list of texts.
    List,
}

/// The value of a setting a plugin contributes: the same sorts of values as the IDE's own.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingValue {
    Bool(bool),
    Integer(i64),
    Number(f64),
    Text(String),
    List(Vec<String>),
}

/// An option of the plugin the user changes in Preferences (decision-65).
#[derive(Clone, Debug, PartialEq)]
pub struct SettingContribution {
    /// Its name in this plugin, unique; in the settings files it is
    /// [`Manifest::setting_key`].
    pub key: String,
    pub kind: SettingKind,
    /// Its value where no settings file gives one; one the kind allows.
    pub default: SettingValue,
    /// What it does, for the user.
    pub description: String,
}

/// Whether `key` is names of lowercase letters, digits, '-' and '_', between dots, each
/// starting with a letter.
fn is_setting_key(key: &str) -> bool {
    key.split('.').all(|name| {
        let mut chars = name.chars();
        chars.next().is_some_and(|first| first.is_ascii_lowercase())
            && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    })
}

/// The setting at `field` (`contributes.settings[0]`), checked.
fn check_setting(field: &str, raw: RawSetting) -> Result<SettingContribution, ManifestError> {
    let field = |key: &str| format!("{field}.{key}");
    if !is_setting_key(&raw.key) {
        let message = format!(
            "'{}' must be names of lowercase letters, digits, '-' and '_', between dots",
            raw.key
        );
        return Err(invalid(field("key"), message));
    }
    check_title(field("description"), &raw.description)?;
    let is_number = matches!(raw.kind.as_str(), "integer" | "number");
    if !is_number && (raw.min.is_some() || raw.max.is_some()) {
        let key = if raw.min.is_some() { "min" } else { "max" };
        return Err(invalid(field(key), "only an integer or a number has one"));
    }
    if raw.kind != "choice" && raw.values.is_some() {
        return Err(invalid(field("values"), "only a choice has values"));
    }
    let integer = |key: &str, value: &Option<toml::Value>| match value {
        None => Ok(None),
        Some(toml::Value::Integer(it)) => Ok(Some(*it)),
        Some(_) => Err(invalid(field(key), "must be a whole number")),
    };
    let number = |key: &str, value: &Option<toml::Value>| match value {
        None => Ok(None),
        Some(toml::Value::Integer(it)) => Ok(Some(*it as f64)),
        Some(toml::Value::Float(it)) if it.is_finite() => Ok(Some(*it)),
        Some(_) => Err(invalid(field(key), "must be a number")),
    };
    let kind = match raw.kind.as_str() {
        "bool" => SettingKind::Bool,
        "integer" => SettingKind::Integer {
            min: integer("min", &raw.min)?,
            max: integer("max", &raw.max)?,
        },
        "number" => SettingKind::Number {
            min: number("min", &raw.min)?,
            max: number("max", &raw.max)?,
        },
        "text" => SettingKind::Text,
        "choice" => {
            let values = raw.values.unwrap_or_default();
            if values.len() < 2 {
                return Err(invalid(
                    field("values"),
                    "a choice needs at least two values",
                ));
            }
            for (at, value) in values.iter().enumerate() {
                let field = field(&format!("values[{at}]"));
                check_title(field.clone(), value)?;
                if values[..at].contains(value) {
                    return Err(invalid(field, format!("'{value}' is listed twice")));
                }
            }
            SettingKind::Choice(values)
        }
        "list" => SettingKind::List,
        other => {
            let message =
                format!("'{other}' is not a type: bool, integer, number, text, choice, list");
            return Err(invalid(field("type"), message));
        }
    };
    let below = |min: Option<f64>, max: Option<f64>| min.zip(max).is_some_and(|(a, b)| a > b);
    let is_empty = match kind {
        SettingKind::Integer { min, max } => {
            below(min.map(|it| it as f64), max.map(|it| it as f64))
        }
        SettingKind::Number { min, max } => below(min, max),
        _ => false,
    };
    if is_empty {
        return Err(invalid(field("max"), "must not be less than min"));
    }
    let default = setting_value(&kind, raw.default).ok_or_else(|| {
        let message = kind.expected();
        invalid(field("default"), message)
    })?;
    Ok(SettingContribution {
        key: raw.key,
        kind,
        default,
        description: raw.description,
    })
}

impl SettingKind {
    /// Whether a setting of this kind can have this value.
    ///
    /// # Errors
    /// What it must be instead.
    pub fn check(&self, value: &SettingValue) -> Result<(), &'static str> {
        fn within<T: PartialOrd>(it: &T, min: &Option<T>, max: &Option<T>) -> bool {
            min.as_ref().is_none_or(|min| it >= min) && max.as_ref().is_none_or(|max| it <= max)
        }
        let is_one = match (self, value) {
            (Self::Integer { min, max }, SettingValue::Integer(it)) => within(it, min, max),
            (Self::Number { min, max }, SettingValue::Number(it)) => {
                it.is_finite() && within(it, min, max)
            }
            (Self::Choice(values), SettingValue::Text(it)) => values.contains(it),
            (Self::Bool, SettingValue::Bool(_))
            | (Self::Text, SettingValue::Text(_))
            | (Self::List, SettingValue::List(_)) => true,
            _ => false,
        };
        is_one.then_some(()).ok_or_else(|| self.expected())
    }

    const fn expected(&self) -> &'static str {
        match self {
            Self::Bool => "must be true or false",
            Self::Integer { .. } => "must be a whole number between min and max",
            Self::Number { .. } => "must be a number between min and max",
            Self::Text => "must be a text",
            Self::Choice(_) => "must be one of the values",
            Self::List => "must be a list of texts",
        }
    }
}

/// `value` as a value of `kind`, if it is one.
fn setting_value(kind: &SettingKind, value: toml::Value) -> Option<SettingValue> {
    let value = match (kind, value) {
        (_, toml::Value::Boolean(it)) => SettingValue::Bool(it),
        // A whole number is as good as any.
        (SettingKind::Number { .. }, toml::Value::Integer(it)) => SettingValue::Number(it as f64),
        (_, toml::Value::Integer(it)) => SettingValue::Integer(it),
        (_, toml::Value::Float(it)) => SettingValue::Number(it),
        (_, toml::Value::String(it)) => SettingValue::Text(it),
        (_, toml::Value::Array(all)) => {
            let texts = all.into_iter().map(|it| it.as_str().map(str::to_owned));
            SettingValue::List(texts.collect::<Option<_>>()?)
        }
        _ => return None,
    };
    kind.check(&value).is_ok().then_some(value)
}

/// Whether the whole of `name` is what `pattern` describes: `*` is any run of characters,
/// `?` is one, anything else is itself in either case.
fn pattern_matches(pattern: &str, name: &str) -> bool {
    let lower = |text: &str| {
        text.chars()
            .flat_map(char::to_lowercase)
            .collect::<Vec<_>>()
    };
    let (pattern, name) = (lower(pattern), lower(name));
    let (mut p, mut n) = (0, 0);
    // The last `*` met, and how much of the name it has taken: where to go back to.
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, n));
                p += 1;
            }
            Some(&c) if c == '?' || c == name[n] => {
                p += 1;
                n += 1;
            }
            _ => match star {
                Some((at, taken)) => {
                    star = Some((at, taken + 1));
                    p = at + 1;
                    n = taken + 1;
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

/// A plugin's `xmide-plugin.toml`, checked.
#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub api_version: String,
    /// The component's path, relative to the plugin's folder and inside it.
    pub entry: Option<PathBuf>,
    /// The path of the plugin's icon, relative to its folder and inside it: a `.svg` or a
    /// `.png`. Reading the manifest does not look at the file.
    pub icon: Option<PathBuf>,
    /// The icon for dark themes, if it is not the same one.
    pub icon_dark: Option<PathBuf>,
    pub capabilities: Vec<Capability>,
    pub commands: Vec<CommandContribution>,
    pub views: Vec<ViewContribution>,
    pub editors: Vec<EditorContribution>,
    pub projects: Vec<ProjectContribution>,
    pub languages: Vec<LanguageContribution>,
    pub language_servers: Vec<LanguageServerContribution>,
    pub debuggers: Vec<DebuggerContribution>,
    pub agents: Vec<AgentContribution>,
    pub decorations: Option<DecorationsContribution>,
    pub suggestions: Option<SuggestionsContribution>,
    pub tests: Option<TestsContribution>,
    pub run: Option<RunContribution>,
    pub profilers: Vec<ProfilerContribution>,
    pub scm: Option<ScmContribution>,
    pub problems: Vec<ProblemsContribution>,
    pub settings: Vec<SettingContribution>,
    pub excludes: ExcludesContribution,
}

/// Why a manifest cannot be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestError {
    /// Not valid TOML, a key missing or unknown, or a value of the wrong type. The message
    /// comes from the TOML reader and names the key and the line.
    Syntax(String),
    /// A value that is not allowed, at `field` (`contributes.commands[1].id`).
    Invalid { field: String, message: String },
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(message) => write!(f, "{MANIFEST_FILE}: {message}"),
            Self::Invalid { field, message } => write!(f, "{MANIFEST_FILE}: {field}: {message}"),
        }
    }
}

impl std::error::Error for ManifestError {}

/// The file as written, before it is checked.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawManifest {
    id: String,
    name: String,
    version: String,
    api_version: String,
    entry: Option<String>,
    icon: Option<String>,
    icon_dark: Option<String>,
    #[serde(default)]
    capabilities: Vec<String>,
    #[serde(default)]
    contributes: RawContributions,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawContributions {
    #[serde(default)]
    commands: Vec<RawCommand>,
    #[serde(default)]
    views: Vec<RawView>,
    #[serde(default)]
    editors: Vec<RawEditor>,
    #[serde(default)]
    projects: Vec<RawProject>,
    #[serde(default)]
    languages: Vec<RawLanguage>,
    #[serde(default, rename = "language-servers")]
    language_servers: Vec<RawLanguageServer>,
    #[serde(default)]
    debuggers: Vec<RawDebugger>,
    #[serde(default)]
    agents: Vec<agents::RawAgent>,
    decorations: Option<RawDecorations>,
    suggestions: Option<suggestions::RawSuggestions>,
    tests: Option<RawTests>,
    run: Option<RawRun>,
    #[serde(default)]
    profilers: Vec<RawProfiler>,
    scm: Option<RawScm>,
    #[serde(default)]
    problems: Vec<RawProblems>,
    #[serde(default)]
    settings: Vec<RawSetting>,
    excludes: Option<RawExcludes>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProblems {
    projects: Vec<String>,
    source: String,
    lines: Vec<String>,
    #[serde(default)]
    severity: ProblemSeverity,
    #[serde(default)]
    repeat: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawExcludes {
    #[serde(default)]
    files: Vec<String>,
    #[serde(default)]
    search: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSetting {
    key: String,
    #[serde(rename = "type")]
    kind: String,
    default: toml::Value,
    description: String,
    values: Option<Vec<String>>,
    min: Option<toml::Value>,
    max: Option<toml::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCommand {
    id: String,
    title: String,
    key: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawView {
    id: String,
    title: String,
    location: String,
    projects: Option<Vec<String>>,
    #[serde(default)]
    buttons: Vec<RawViewButton>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawViewButton {
    command: String,
    icon: String,
    title: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEditor {
    id: String,
    title: String,
    patterns: Vec<String>,
    priority: Option<String>,
    #[serde(default)]
    text: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProject {
    id: String,
    markers: Vec<String>,
    #[serde(default, rename = "outer-markers")]
    outer_markers: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLanguage {
    id: String,
    patterns: Vec<String>,
    #[serde(default)]
    indent_after: Vec<String>,
    line_comment: Option<String>,
    block_comment: Option<Vec<String>>,
    #[serde(default)]
    not_closed: Vec<String>,
    name: Option<String>,
    grammar: Option<String>,
    #[serde(rename = "grammar-name")]
    grammar_name: Option<String>,
    highlights: Option<String>,
    injections: Option<String>,
    icon: Option<String>,
    icon_dark: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLanguageServer {
    id: String,
    languages: Vec<String>,
    projects: Vec<String>,
    program: String,
    #[serde(default)]
    args: Vec<String>,
    install: Option<String>,
    settings: Option<toml::Table>,
    #[serde(default)]
    commands: Vec<String>,
    experimental: Option<toml::Table>,
    #[serde(rename = "check-again")]
    check_again: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDebugger {
    id: String,
    languages: Vec<String>,
    program: Option<String>,
    args: Option<Vec<String>>,
    install: Option<String>,
    #[serde(rename = "apply-changes")]
    apply_changes: Option<String>,
    launch: Option<RawLaunch>,
    attach: Option<RawAttach>,
    ready: Option<RawReady>,
    #[serde(default)]
    configurations: Vec<RawDebugConfiguration>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawReady {
    line: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAttach {
    process: String,
    #[serde(rename = "process-format")]
    process_format: Option<String>,
    #[serde(default)]
    arguments: toml::Table,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLaunch {
    program: Option<String>,
    args: Option<String>,
    cwd: Option<String>,
    env: Option<String>,
    #[serde(rename = "env-format")]
    env_format: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDebugConfiguration {
    name: String,
    request: Option<String>,
    #[serde(default)]
    arguments: toml::Table,
}

fn invalid(field: impl Into<String>, message: impl Into<String>) -> ManifestError {
    ManifestError::Invalid {
        field: field.into(),
        message: message.into(),
    }
}

/// Whether `name` is a lowercase name: a letter, then letters, digits and `-`.
fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.ends_with('-')
}

/// Whether `version` is `major.minor.patch`, each a number.
fn is_version(version: &str) -> bool {
    let parts: Vec<_> = version.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
}

/// `title` must say something.
fn check_title(field: String, title: &str) -> Result<(), ManifestError> {
    match title.trim().is_empty() {
        true => Err(invalid(field, "must not be empty")),
        false => Ok(()),
    }
}

/// Whether `it` is a character that is not seen, or not as it is: with one, a line would not be what
/// the user reads. Also in an emoji: a line can be a part of a command.
#[cfg(any(feature = "host", test))]
fn is_hidden(it: char) -> bool {
    xm_unseen::is_unseen(it)
}

/// A plugin does not check them: the IDE does, when it reads the manifest.
#[cfg(not(any(feature = "host", test)))]
fn is_hidden(_: char) -> bool {
    false
}

/// `install`, how to get a program, must be a line that fits in a notification.
fn check_install(field: String, install: Option<&str>) -> Result<(), ManifestError> {
    install.map_or(Ok(()), |it| check_line(field, it, MAX_INSTALL))
}

/// `line`, which the user reads, must be one, with at most this many characters.
fn check_line(field: String, line: &str, most: usize) -> Result<(), ManifestError> {
    check_title(field.clone(), line)?;
    check_seen(&field, line)?;
    if line.chars().count() > most {
        let message = format!("must be at most {most} characters");
        return Err(invalid(field, message));
    }
    Ok(())
}

/// `text`, a part of a command that is shown to the user, must be one line, and be
/// what they read.
fn check_seen(field: &str, text: &str) -> Result<(), ManifestError> {
    if text.chars().any(char::is_control) {
        return Err(invalid(field, "must be one line"));
    }
    if let Some(hidden) = text.chars().find(|it| is_hidden(*it)) {
        let message = format!(
            "has the character U+{:04X}, which is not seen as it is",
            u32::from(hidden)
        );
        return Err(invalid(field, message));
    }
    Ok(())
}

/// `id` must be a name, and not one already used by an entry of the same list.
fn check_local_id(
    field: String,
    id: &str,
    seen: &mut HashSet<String>,
) -> Result<(), ManifestError> {
    if !is_name(id) {
        let message = format!("'{id}' must be lowercase letters, digits and '-'");
        return Err(invalid(field, message));
    }
    if !seen.insert(id.to_string()) {
        return Err(invalid(field, format!("'{id}' is used twice")));
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDecorations {
    #[serde(default)]
    languages: Vec<String>,
    #[serde(default)]
    patterns: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTests {
    #[serde(default)]
    projects: Vec<String>,
    #[serde(default)]
    debug: bool,
    #[serde(default)]
    coverage: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRun {
    #[serde(default)]
    projects: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProfiler {
    id: String,
    name: String,
    #[serde(default)]
    projects: Vec<String>,
    #[serde(default)]
    measures: Vec<ProfileMeasure>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawScm {
    name: String,
    #[serde(default)]
    markers: Vec<String>,
    #[serde(default)]
    quiet: Vec<String>,
    #[serde(default)]
    actions: Vec<RawScmAction>,
    #[serde(default)]
    start: Vec<ScmStart>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawScmAction {
    id: String,
    title: String,
    on: ScmActionOn,
    #[serde(default)]
    groups: Vec<String>,
    #[serde(default)]
    names: Vec<ScmName>,
    #[serde(default)]
    opens: bool,
    button: Option<String>,
    #[serde(default)]
    when_offered: bool,
    #[serde(default)]
    of_file: bool,
}

/// The most buttons a row has for the actions of a provider.
const MAX_ACTION_BUTTONS: usize = 4;

/// The most commands a provider offers where there is no repository.
const MAX_SCM_STARTS: usize = 4;

/// Checks what a provider of source control offers where there is no repository.
fn check_scm_start(
    start: Vec<ScmStart>,
    commands: &[CommandContribution],
) -> Result<Vec<ScmStart>, ManifestError> {
    let list = "contributes.scm.start";
    if start.len() > MAX_SCM_STARTS {
        let message = format!("must be at most {MAX_SCM_STARTS} commands");
        return Err(invalid(list, message));
    }
    for (index, ScmStart { command, .. }) in start.iter().enumerate() {
        let field = format!("{list}[{index}].command");
        if !commands.iter().any(|it| it.id == *command) {
            let message = format!("'{command}' is not in contributes.commands");
            return Err(invalid(field, message));
        }
        if start[..index].iter().any(|it| it.command == *command) {
            return Err(invalid(field, format!("'{command}' is there twice")));
        }
    }
    Ok(start)
}

/// Checks what a provider of source control can do.
fn check_scm_actions(actions: Vec<RawScmAction>) -> Result<Vec<ScmAction>, ManifestError> {
    let mut checked: Vec<ScmAction> = Vec::new();
    // By what they are done to: one for a file and one for its group may be the same thing.
    let mut seen: [HashSet<String>; 11] = Default::default();
    for (index, raw) in actions.into_iter().enumerate() {
        let field = |key: &str| format!("contributes.scm.actions[{index}].{key}");
        check_local_id(field("id"), &raw.id, &mut seen[raw.on as usize])?;
        check_title(field("title"), &raw.title)?;
        let of_files = matches!(raw.on, ScmActionOn::Group | ScmActionOn::File);
        let of_item = raw.on == ScmActionOn::Item;
        let of_groups = of_files || of_item || raw.on == ScmActionOn::Lines;
        if !of_groups && !raw.groups.is_empty() {
            let message = "only an action on a group, a file, lines or an item is for some groups";
            return Err(invalid(field("groups"), message));
        }
        if raw.on != ScmActionOn::Name && !raw.names.is_empty() {
            let message = "only an action on a name is for some names";
            return Err(invalid(field("names"), message));
        }
        let is_commit = matches!(raw.on, ScmActionOn::Commit | ScmActionOn::Commits);
        if !is_commit && !of_item && raw.opens {
            let message = "only an action on a commit or two, or an item, opens what it is on";
            return Err(invalid(field("opens"), message));
        }
        if !is_commit && raw.of_file {
            let message = "only an action on a commit or two is for the history of a file";
            return Err(invalid(field("of_file"), message));
        }
        let of_a_row = of_files || of_item || raw.on == ScmActionOn::Repository;
        if !of_a_row && raw.button.is_some() {
            let message =
                "only an action on a repository, a group, a file or an item has a button on a row";
            return Err(invalid(field("button"), message));
        }
        if let Some(icon) = &raw.button
            && !ICONS.contains(&icon.as_str())
        {
            let message = format!("'{icon}' is not an icon: {}", ICONS.join(", "));
            return Err(invalid(field("button"), message));
        }
        checked.push(ScmAction {
            id: raw.id,
            title: raw.title,
            on: raw.on,
            groups: raw.groups,
            names: raw.names,
            opens: raw.opens,
            button: raw.button,
            when_offered: raw.when_offered,
            of_file: raw.of_file,
        });
    }
    // Those of a row: of each group that is named, and of any other.
    let named = checked.iter().flat_map(|it| it.groups.iter().map(Some));
    let named: HashSet<Option<&String>> = named.chain([None]).collect();
    for on in [
        ScmActionOn::Repository,
        ScmActionOn::Group,
        ScmActionOn::File,
        ScmActionOn::Item,
    ] {
        for group in &named {
            let buttons = checked.iter().filter(|it| {
                let is_for = |group: &String| it.groups.contains(group);
                let is_there = it.groups.is_empty() || group.is_some_and(is_for);
                it.on == on && it.button.is_some() && is_there
            });
            if buttons.count() > MAX_ACTION_BUTTONS {
                let message = format!("a row has at most {MAX_ACTION_BUTTONS} buttons");
                return Err(invalid("contributes.scm.actions", message));
            }
        }
    }
    Ok(checked)
}

/// Checks the expressions of the lines of a problem, the list at `field`.
#[cfg(feature = "host")]
fn check_problem_lines(field: &str, lines: &[String]) -> Result<(), ManifestError> {
    let mut parts = HashSet::new();
    for (at, line) in lines.iter().enumerate() {
        let wrong = |message: String| Err(invalid(format!("{field}[{at}]"), message));
        let line = match regex::Regex::new(line) {
            Ok(line) => line,
            Err(error) => return wrong(error.to_string()),
        };
        for name in line.capture_names().flatten() {
            if !PROBLEM_PARTS.contains(&name) {
                let all = PROBLEM_PARTS.join(", ");
                return wrong(format!("the group '{name}' is not one of: {all}"));
            }
            parts.insert(name.to_owned());
        }
    }
    // Without these there is nothing to list.
    match PROBLEM_PARTS[..3].iter().find(|it| !parts.contains(**it)) {
        Some(missing) => Err(invalid(field, format!("no line has the group '{missing}'"))),
        None => Ok(()),
    }
}

/// A plugin does not read manifests: see the feature `host`.
#[cfg(not(feature = "host"))]
fn check_problem_lines(_: &str, _: &[String]) -> Result<(), ManifestError> {
    Ok(())
}

/// The `buttons` of a view at `location`, the list at `field`, for `commands` of the plugin.
fn check_buttons(
    field: &str,
    buttons: Vec<RawViewButton>,
    location: ViewLocation,
    commands: &[CommandContribution],
) -> Result<Vec<ViewButton>, ManifestError> {
    if !buttons.is_empty() && location != ViewLocation::SidePanel {
        return Err(invalid(field, "only a view in the side-panel has buttons"));
    }
    if buttons.len() > MAX_VIEW_BUTTONS {
        let message = format!("a view has at most {MAX_VIEW_BUTTONS} buttons");
        return Err(invalid(field, message));
    }
    let mut checked: Vec<ViewButton> = Vec::new();
    for (index, button) in buttons.into_iter().enumerate() {
        let field = |key: &str| format!("{field}[{index}].{key}");
        let RawViewButton {
            command: id,
            icon,
            title,
        } = button;
        let Some(command) = commands.iter().find(|command| command.id == id) else {
            let message = format!("'{id}' is not in contributes.commands");
            return Err(invalid(field("command"), message));
        };
        if checked.iter().any(|button| button.command == id) {
            let message = format!("'{id}' has a button already");
            return Err(invalid(field("command"), message));
        }
        if !ICONS.contains(&icon.as_str()) {
            let message = format!("'{icon}' is not an icon: {}", ICONS.join(", "));
            return Err(invalid(field("icon"), message));
        }
        let title = match title {
            Some(title) => {
                check_title(field("title"), &title)?;
                title
            }
            None => command.title.clone(),
        };
        checked.push(ViewButton {
            command: id,
            icon,
            title,
        });
    }
    Ok(checked)
}

/// The opening brackets and quotes that bring their closing one when typed.
pub const PAIRED: [char; 6] = ['(', '[', '{', '"', '\'', '`'];

/// Checks a piece of a line of code: the spaces around it would not be looked at.
fn check_code(field: String, text: &str) -> Result<(), ManifestError> {
    if text.is_empty() {
        return Err(invalid(field, "must not be empty"));
    }
    if text.trim() != text || text.contains(['\n', '\r']) {
        let message = "must be in one line, without spaces around it";
        return Err(invalid(field, message));
    }
    Ok(())
}

/// `patterns`, the list at `field`, must have at least one, each describing a file's name.
fn check_patterns(field: &str, patterns: &[String]) -> Result<(), ManifestError> {
    if patterns.is_empty() {
        return Err(invalid(field, "needs at least one pattern"));
    }
    for (at, pattern) in patterns.iter().enumerate() {
        let field = format!("{field}[{at}]");
        if pattern.is_empty() {
            return Err(invalid(field, "must not be empty"));
        }
        if pattern.contains(['/', '\\']) {
            let message = format!("'{pattern}' must describe a file name, without folders");
            return Err(invalid(field, message));
        }
    }
    Ok(())
}

/// `ids`, the list at `field`, must have at least one, each once and each among `declared`,
/// the ids of the manifest's own list `list` (`contributes.languages`).
fn check_references<'a>(
    field: &str,
    ids: &[String],
    list: &str,
    declared: impl Iterator<Item = &'a String> + Clone,
) -> Result<(), ManifestError> {
    if ids.is_empty() {
        return Err(invalid(field, "needs at least one id"));
    }
    for (at, id) in ids.iter().enumerate() {
        let field = format!("{field}[{at}]");
        if !declared.clone().any(|declared| declared == id) {
            return Err(invalid(field, format!("'{id}' is not in {list}")));
        }
        if ids[..at].contains(id) {
            return Err(invalid(field, format!("'{id}' is listed twice")));
        }
    }
    Ok(())
}

/// `path` as the path of a file of the plugin: relative, and inside its folder.
fn path_inside(field: &str, path: &str) -> Result<PathBuf, ManifestError> {
    let inside = |component| matches!(component, Component::Normal(_));
    if path.is_empty() || !Path::new(path).components().all(inside) {
        let message = format!("'{path}' must be a path inside the plugin's folder");
        return Err(invalid(field, message));
    }
    Ok(path.into())
}

/// `path` must be a path inside the plugin's folder, of a file that ends in `.extension`.
fn file_inside(field: &str, path: &str, extension: &str) -> Result<PathBuf, ManifestError> {
    let inside = path_inside(field, path)?;
    if inside.extension().and_then(|it| it.to_str()) != Some(extension) {
        let message = format!("'{path}' must be a .{extension} file");
        return Err(invalid(field, message));
    }
    Ok(inside)
}

/// What a language's grammar calls itself: as said, or the language's id as C writes it.
fn grammar_name(field: String, language: &RawLanguage) -> Result<String, ManifestError> {
    let Some(name) = &language.grammar_name else {
        return Ok(language.id.replace('-', "_"));
    };
    let fits = |it: char| it.is_ascii_alphanumeric() || it == '_';
    if name.is_empty() || !name.chars().all(fits) {
        let message = format!("'{name}' must be letters, digits and '_'");
        return Err(invalid(field, message));
    }
    Ok(name.clone())
}

/// `icon` must be the path of an image inside the plugin's folder.
fn check_icon(field: &str, icon: &str) -> Result<PathBuf, ManifestError> {
    let path = path_inside(field, icon)?;
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("svg" | "png") => Ok(path),
        _ => Err(invalid(
            field,
            format!("'{icon}' must be a .svg or .png file"),
        )),
    }
}

/// `program` must name a program: a name, an absolute path, or a path that stays inside
/// the plugin's folder.
/// Checks the names a debugger gives to what a program is started with.
fn check_launch(
    field: &dyn Fn(&str) -> String,
    raw: RawLaunch,
) -> Result<LaunchFields, ManifestError> {
    let named = [
        ("program", &raw.program),
        ("args", &raw.args),
        ("cwd", &raw.cwd),
        ("env", &raw.env),
    ];
    let mut seen = HashSet::new();
    for (key, name) in named {
        let Some(name) = name else { continue };
        if name.trim().is_empty() {
            return Err(invalid(field(key), "the name of a field cannot be empty"));
        }
        if !seen.insert(name.as_str()) {
            return Err(invalid(field(key), format!("'{name}' is used twice")));
        }
    }
    if raw.args.is_some() && raw.program.is_none() {
        let message = "the arguments are filled only with the program: name it too";
        return Err(invalid(field("args"), message));
    }
    let env_as_list = match raw.env_format.as_deref() {
        None | Some("map") => false,
        Some("list") => true,
        Some(other) => {
            let message = format!("'{other}' is not map or list");
            return Err(invalid(field("env-format"), message));
        }
    };
    if raw.env_format.is_some() && raw.env.is_none() {
        return Err(invalid(field("env-format"), "only with env"));
    }
    Ok(LaunchFields {
        program: raw.program,
        args: raw.args,
        cwd: raw.cwd,
        env: raw.env,
        env_as_list,
    })
}

/// Checks the expression of the line by which a program says that it waits for the debugger.
#[cfg(feature = "host")]
fn check_ready_line(field: String, line: &str) -> Result<(), ManifestError> {
    match regex::Regex::new(line) {
        Ok(_) => Ok(()),
        Err(error) => Err(invalid(field, error.to_string())),
    }
}

/// A plugin does not check them: the IDE does, when it reads the manifest.
#[cfg(not(feature = "host"))]
fn check_ready_line(_: String, _: &str) -> Result<(), ManifestError> {
    Ok(())
}

/// Checks how a debugger says its adapter is told the process to attach to.
fn check_attach(
    field: &dyn Fn(&str) -> String,
    raw: RawAttach,
) -> Result<AttachFields, ManifestError> {
    if raw.process.trim().is_empty() {
        let message = "the name of a field cannot be empty";
        return Err(invalid(field("process"), message));
    }
    let process_as_text = match raw.process_format.as_deref() {
        None | Some("number") => false,
        Some("text") => true,
        Some(other) => {
            let message = format!("'{other}' is not number or text");
            return Err(invalid(field("process-format"), message));
        }
    };
    if raw.arguments.contains_key(&raw.process) {
        let message = format!("'{}' is the process, which the user chooses", raw.process);
        return Err(invalid(field("arguments"), message));
    }
    let arguments = toml::Value::Table(raw.arguments);
    check_arguments(&field("arguments"), &arguments, &ATTACH_VARIABLES)?;
    let toml::Value::Table(arguments) = arguments else {
        unreachable!("made a table just above");
    };
    Ok(AttachFields {
        process: raw.process,
        process_as_text,
        arguments,
    })
}

fn check_program(field: String, program: &str) -> Result<(), ManifestError> {
    if program.trim().is_empty() {
        return Err(invalid(field, "must not be empty"));
    }
    let path = Path::new(program);
    let inside = |component| matches!(component, Component::Normal(_));
    if path.is_relative() && !path.components().all(inside) {
        let message = format!("'{program}' must be a path inside the plugin's folder");
        return Err(invalid(field, message));
    }
    Ok(())
}

/// The arguments of a debug configuration, or a part of them at `field`: every text names
/// only variables there are, and nothing is a date, which an adapter has no word for.
fn check_arguments(
    field: &str,
    value: &toml::Value,
    variables: &[&str],
) -> Result<(), ManifestError> {
    match value {
        toml::Value::String(text) => {
            for piece in pieces(text) {
                match piece {
                    Ok(Piece::Text(_)) => {}
                    Ok(Piece::Variable(name)) if variables.contains(&name) => {}
                    Ok(Piece::Variable(name)) => {
                        let known = variables.iter().map(|name| format!("${{{name}}}"));
                        let known = known.collect::<Vec<_>>().join(" or ");
                        let message = format!("'${{{name}}}' is not a variable: {known}");
                        return Err(invalid(field, message));
                    }
                    Err(_) => return Err(invalid(field, "a '${' is not closed with '}'")),
                }
            }
            Ok(())
        }
        toml::Value::Array(values) => {
            let mut values = values.iter().enumerate();
            values.try_for_each(|(index, value)| {
                check_arguments(&format!("{field}[{index}]"), value, variables)
            })
        }
        toml::Value::Table(table) => {
            let mut values = table.iter();
            values.try_for_each(|(key, value)| {
                check_arguments(&format!("{field}.{key}"), value, variables)
            })
        }
        toml::Value::Datetime(_) => Err(invalid(field, "a date cannot be an argument")),
        _ => Ok(()),
    }
}

/// The commands of a language server that its plugin runs: names as servers write them,
/// each once, and not more than a plugin would have code for.
fn check_server_commands(field: &str, commands: &[String]) -> Result<(), ManifestError> {
    if commands.len() > MAX_SERVER_COMMANDS {
        let message = format!("must be at most {MAX_SERVER_COMMANDS} commands");
        return Err(invalid(field, message));
    }
    let mut seen = HashSet::new();
    for (index, command) in commands.iter().enumerate() {
        let field = format!("{field}[{index}]");
        if command.is_empty()
            || command
                .chars()
                .any(|it| it.is_whitespace() || it.is_control())
        {
            return Err(invalid(field, "must be a name without spaces"));
        }
        if !seen.insert(command.as_str()) {
            return Err(invalid(field, format!("'{command}' is used twice")));
        }
    }
    Ok(())
}

/// The settings of a language server, or a part of them at `field`: nothing that JSON, which
/// they are sent in, has no word for.
fn check_server_settings(field: &str, value: &toml::Value) -> Result<(), ManifestError> {
    match value {
        toml::Value::Array(values) => values.iter().enumerate().try_for_each(|(index, value)| {
            check_server_settings(&format!("{field}[{index}]"), value)
        }),
        toml::Value::Table(table) => table
            .iter()
            .try_for_each(|(key, value)| check_server_settings(&format!("{field}.{key}"), value)),
        toml::Value::Datetime(_) => Err(invalid(field, "a date cannot be a setting")),
        toml::Value::Float(number) if !number.is_finite() => {
            Err(invalid(field, "a setting must be a finite number"))
        }
        _ => Ok(()),
    }
}

impl Manifest {
    /// Reads and checks the text of an `xmide-plugin.toml`.
    pub fn parse(text: &str) -> Result<Self, ManifestError> {
        let raw: RawManifest =
            toml::from_str(text).map_err(|error| ManifestError::Syntax(error.to_string()))?;

        match raw.id.split_once('.') {
            Some((publisher, name)) if is_name(publisher) && is_name(name) => {}
            _ => {
                let message = format!(
                    "'{}' must be publisher.name, each lowercase letters, digits and '-'",
                    raw.id
                );
                return Err(invalid("id", message));
            }
        }
        check_title("name".into(), &raw.name)?;
        if !is_version(&raw.version) {
            let message = format!("'{}' must be major.minor.patch, as in 1.0.0", raw.version);
            return Err(invalid("version", message));
        }
        if raw.api_version != API_VERSION {
            let message = format!(
                "plugin API {} is not supported; this xmide supports {API_VERSION}",
                raw.api_version
            );
            return Err(invalid("api_version", message));
        }

        let entry = match &raw.entry {
            Some(entry) => Some(file_inside("entry", entry, "wasm")?),
            None => None,
        };

        let icon = raw.icon.map(|icon| check_icon("icon", &icon)).transpose()?;
        let icon_dark = raw.icon_dark.map(|icon| check_icon("icon_dark", &icon));
        let icon_dark = icon_dark.transpose()?;
        if icon.is_none() && icon_dark.is_some() {
            return Err(invalid("icon_dark", "needs an icon for light themes too"));
        }

        let mut capabilities = Vec::new();
        for (index, name) in raw.capabilities.iter().enumerate() {
            let field = format!("capabilities[{index}]");
            let Some(capability) = Capability::parse(name) else {
                let message = format!("'{name}' is not a capability: fs, process, network or text");
                return Err(invalid(field, message));
            };
            if capabilities.contains(&capability) {
                return Err(invalid(field, format!("'{name}' is listed twice")));
            }
            capabilities.push(capability);
        }

        let mut seen = HashSet::new();
        let mut commands = Vec::new();
        for (index, command) in raw.contributes.commands.into_iter().enumerate() {
            let field = |key: &str| format!("contributes.commands[{index}].{key}");
            check_local_id(field("id"), &command.id, &mut seen)?;
            check_title(field("title"), &command.title)?;
            if command
                .key
                .as_deref()
                .is_some_and(|key| key.trim().is_empty())
            {
                return Err(invalid(
                    field("key"),
                    "must not be empty; leave it out instead",
                ));
            }
            commands.push(CommandContribution {
                id: command.id,
                title: command.title,
                key: command.key,
            });
        }

        // Before what names them.
        let mut seen = HashSet::new();
        let mut projects = Vec::new();
        for (index, project) in raw.contributes.projects.into_iter().enumerate() {
            let field = |key: &str| format!("contributes.projects[{index}].{key}");
            check_local_id(field("id"), &project.id, &mut seen)?;
            check_patterns(&field("markers"), &project.markers)?;
            if !project.outer_markers.is_empty() {
                check_patterns(&field("outer-markers"), &project.outer_markers)?;
            }
            projects.push(ProjectContribution {
                id: project.id,
                markers: project.markers,
                outer_markers: project.outer_markers,
            });
        }

        let mut seen = HashSet::new();
        let mut views = Vec::new();
        for (index, view) in raw.contributes.views.into_iter().enumerate() {
            let field = |key: &str| format!("contributes.views[{index}].{key}");
            check_local_id(field("id"), &view.id, &mut seen)?;
            check_title(field("title"), &view.title)?;
            let location = match view.location.as_str() {
                "side-panel" => ViewLocation::SidePanel,
                "secondary-side-panel" => ViewLocation::SecondarySidePanel,
                "bottom-panel" => ViewLocation::BottomPanel,
                other => {
                    let message = format!(
                        "'{other}' is not a view location: side-panel, secondary-side-panel, \
                         bottom-panel"
                    );
                    return Err(invalid(field("location"), message));
                }
            };
            if let Some(kinds) = &view.projects {
                let declared = projects.iter().map(|kind| &kind.id);
                let list = "contributes.projects";
                check_references(&field("projects"), kinds, list, declared)?;
            }
            let buttons = check_buttons(&field("buttons"), view.buttons, location, &commands)?;
            views.push(ViewContribution {
                id: view.id,
                title: view.title,
                location,
                projects: view.projects.unwrap_or_default(),
                buttons,
            });
        }

        let mut seen = HashSet::new();
        let mut editors = Vec::new();
        for (index, editor) in raw.contributes.editors.into_iter().enumerate() {
            let field = |key: &str| format!("contributes.editors[{index}].{key}");
            check_local_id(field("id"), &editor.id, &mut seen)?;
            check_title(field("title"), &editor.title)?;
            check_patterns(&field("patterns"), &editor.patterns)?;
            let priority = match editor.priority.as_deref() {
                None | Some("default") => EditorPriority::Default,
                Some("option") => EditorPriority::Option,
                Some(other) => {
                    let message = format!("'{other}' is not a priority: default, option");
                    return Err(invalid(field("priority"), message));
                }
            };
            editors.push(EditorContribution {
                id: editor.id,
                title: editor.title,
                patterns: editor.patterns,
                priority,
                text: editor.text,
            });
        }

        let mut seen = HashSet::new();
        let mut languages = Vec::new();
        for (index, language) in raw.contributes.languages.into_iter().enumerate() {
            let field = |key: &str| format!("contributes.languages[{index}].{key}");
            check_local_id(field("id"), &language.id, &mut seen)?;
            check_patterns(&field("patterns"), &language.patterns)?;
            for (at, ending) in language.indent_after.iter().enumerate() {
                check_code(field(&format!("indent_after[{at}]")), ending)?;
            }
            if let Some(marker) = &language.line_comment {
                check_code(field("line_comment"), marker)?;
            }
            for (at, marker) in language.block_comment.iter().flatten().enumerate() {
                check_code(field(&format!("block_comment[{at}]")), marker)?;
            }
            let block_comment = match language.block_comment.clone().map(<[String; 2]>::try_from) {
                Some(Ok([open, close])) => Some((open, close)),
                Some(Err(_)) => {
                    let message = "must be two texts: what starts a comment and what ends it";
                    return Err(invalid(field("block_comment"), message));
                }
                None => None,
            };
            let mut not_closed = Vec::with_capacity(language.not_closed.len());
            for (at, text) in language.not_closed.iter().enumerate() {
                let Some(open) = PAIRED.into_iter().find(|it| text.chars().eq([*it])) else {
                    let message = "must be one of ( [ { \" ' `";
                    return Err(invalid(field(&format!("not_closed[{at}]")), message));
                };
                not_closed.push(open);
            }
            if language
                .name
                .as_ref()
                .is_some_and(|name| name.trim().is_empty())
            {
                return Err(invalid(field("name"), "must not be empty"));
            }
            let grammar = match (&language.grammar, &language.highlights) {
                (Some(grammar), Some(highlights)) => Some(GrammarContribution {
                    file: file_inside(&field("grammar"), grammar, "wasm")?,
                    name: grammar_name(field("grammar-name"), &language)?,
                    highlights: file_inside(&field("highlights"), highlights, "scm")?,
                    injections: (language.injections.as_deref())
                        .map(|query| file_inside(&field("injections"), query, "scm"))
                        .transpose()?,
                }),
                (Some(_), None) => {
                    let message = "a grammar needs its highlight query: name it too";
                    return Err(invalid(field("highlights"), message));
                }
                (None, Some(_)) => return Err(invalid(field("highlights"), "only with a grammar")),
                (None, None) if language.grammar_name.is_some() => {
                    return Err(invalid(field("grammar-name"), "only with a grammar"));
                }
                (None, None) if language.injections.is_some() => {
                    return Err(invalid(field("injections"), "only with a grammar"));
                }
                (None, None) => None,
            };
            let icon = language.icon.as_deref();
            let icon = icon
                .map(|icon| check_icon(&field("icon"), icon))
                .transpose()?;
            let icon_dark = language.icon_dark.as_deref();
            let icon_dark = icon_dark.map(|icon| check_icon(&field("icon_dark"), icon));
            let icon_dark = icon_dark.transpose()?;
            if icon.is_none() && icon_dark.is_some() {
                let message = "needs an icon for light themes too";
                return Err(invalid(field("icon_dark"), message));
            }
            languages.push(LanguageContribution {
                id: language.id,
                patterns: language.patterns,
                indent_after: language.indent_after,
                line_comment: language.line_comment,
                block_comment,
                not_closed,
                name: language.name,
                grammar,
                icon,
                icon_dark,
            });
        }

        let mut seen = HashSet::new();
        let mut language_servers = Vec::new();
        for (index, server) in raw.contributes.language_servers.into_iter().enumerate() {
            let field = |key: &str| format!("contributes.language-servers[{index}].{key}");
            if !capabilities.contains(&Capability::Process) {
                let message = "a language server needs the capability 'process'";
                return Err(invalid("capabilities", message));
            }
            check_local_id(field("id"), &server.id, &mut seen)?;
            let declared = languages.iter().map(|language| &language.id);
            let list = "contributes.languages";
            check_references(&field("languages"), &server.languages, list, declared)?;
            let declared = projects.iter().map(|kind| &kind.id);
            let list = "contributes.projects";
            check_references(&field("projects"), &server.projects, list, declared)?;
            check_program(field("program"), &server.program)?;
            check_install(field("install"), server.install.as_deref())?;
            for (key, value) in server.settings.iter().flatten() {
                check_server_settings(&field(&format!("settings.{key}")), value)?;
            }
            check_server_commands(&field("commands"), &server.commands)?;
            for (key, value) in server.experimental.iter().flatten() {
                check_server_settings(&field(&format!("experimental.{key}")), value)?;
            }
            let is_method =
                |it: &String| !it.is_empty() && it.chars().all(|c| c.is_ascii_graphic());
            if !server.check_again.iter().all(is_method) {
                let message = "must be the name of a notification, without spaces";
                return Err(invalid(field("check-again"), message));
            }
            language_servers.push(LanguageServerContribution {
                id: server.id,
                languages: server.languages,
                projects: server.projects,
                program: server.program,
                args: server.args,
                install: server.install,
                settings: server.settings,
                commands: server.commands,
                experimental: server.experimental,
                check_again: server.check_again,
            });
        }

        let agents = agents::check_agents(raw.contributes.agents, &capabilities)?;

        let mut seen = HashSet::new();
        let mut debuggers = Vec::new();
        for (index, debugger) in raw.contributes.debuggers.into_iter().enumerate() {
            let field = |key: &str| format!("contributes.debuggers[{index}].{key}");
            check_local_id(field("id"), &debugger.id, &mut seen)?;
            let declared = languages.iter().map(|language| &language.id);
            let list = "contributes.languages";
            check_references(&field("languages"), &debugger.languages, list, declared)?;
            let adapter = match debugger.program {
                Some(program) => {
                    if !capabilities.contains(&Capability::Process) {
                        let message = "a debugger with a program needs the capability 'process'";
                        return Err(invalid("capabilities", message));
                    }
                    check_program(field("program"), &program)?;
                    check_install(field("install"), debugger.install.as_deref())?;
                    let mut names = HashSet::new();
                    let mut configurations = Vec::new();
                    for (at, configuration) in debugger.configurations.into_iter().enumerate() {
                        let field = |key: &str| field(&format!("configurations[{at}].{key}"));
                        check_title(field("name"), &configuration.name)?;
                        if !names.insert(configuration.name.clone()) {
                            let message = format!("'{}' is used twice", configuration.name);
                            return Err(invalid(field("name"), message));
                        }
                        let request = match configuration.request.as_deref() {
                            None | Some("launch") => DebugRequest::Launch,
                            Some("attach") => DebugRequest::Attach,
                            Some(other) => {
                                let message = format!("'{other}' is not launch or attach");
                                return Err(invalid(field("request"), message));
                            }
                        };
                        let arguments = toml::Value::Table(configuration.arguments);
                        let variables = &CONFIGURATION_VARIABLES;
                        check_arguments(&field("arguments"), &arguments, variables)?;
                        let toml::Value::Table(arguments) = arguments else {
                            unreachable!("made a table just above");
                        };
                        configurations.push(DebugConfiguration {
                            name: configuration.name,
                            request,
                            arguments,
                        });
                    }
                    let launch = match debugger.launch {
                        Some(raw) => check_launch(&|key| field(&format!("launch.{key}")), raw)?,
                        None => LaunchFields::default(),
                    };
                    let attach = debugger
                        .attach
                        .map(|raw| check_attach(&|key| field(&format!("attach.{key}")), raw))
                        .transpose()?;
                    let ready = debugger.ready.map(|raw| raw.line);
                    if let Some(line) = &ready {
                        check_ready_line(field("ready.line"), line)?;
                    }
                    let apply_changes = debugger.apply_changes;
                    let is_name = |it: &String| !it.is_empty() && !it.contains(char::is_whitespace);
                    if !apply_changes.as_ref().is_none_or(is_name) {
                        let message = "the name of a request is one word";
                        return Err(invalid(field("apply-changes"), message));
                    }
                    Some(DebugAdapterContribution {
                        program,
                        args: debugger.args.unwrap_or_default(),
                        install: debugger.install,
                        configurations,
                        launch,
                        attach,
                        ready,
                        apply_changes,
                    })
                }
                None => {
                    // Without an adapter there is nothing to start, with anything.
                    let message = "only a debugger with a program has them";
                    if debugger.args.is_some() {
                        return Err(invalid(field("args"), message));
                    }
                    if debugger.install.is_some() {
                        return Err(invalid(field("install"), message));
                    }
                    if !debugger.configurations.is_empty() {
                        return Err(invalid(field("configurations"), message));
                    }
                    if debugger.launch.is_some() {
                        return Err(invalid(field("launch"), message));
                    }
                    if debugger.attach.is_some() {
                        return Err(invalid(field("attach"), message));
                    }
                    if debugger.ready.is_some() {
                        return Err(invalid(field("ready"), message));
                    }
                    if debugger.apply_changes.is_some() {
                        return Err(invalid(field("apply-changes"), message));
                    }
                    None
                }
            };
            debuggers.push(DebuggerContribution {
                id: debugger.id,
                languages: debugger.languages,
                adapter,
            });
        }

        let decorations = match raw.contributes.decorations {
            Some(raw) => {
                let field = |key: &str| format!("contributes.decorations.{key}");
                if raw.languages.is_empty() && raw.patterns.is_empty() {
                    let message = "needs languages, patterns or both";
                    return Err(invalid("contributes.decorations", message));
                }
                let mut seen = HashSet::new();
                for (at, id) in raw.languages.iter().enumerate() {
                    check_local_id(format!("{}[{at}]", field("languages")), id, &mut seen)?;
                }
                if !raw.patterns.is_empty() {
                    check_patterns(&field("patterns"), &raw.patterns)?;
                }
                Some(DecorationsContribution {
                    languages: raw.languages,
                    patterns: raw.patterns,
                })
            }
            None => None,
        };

        let suggestions = raw.contributes.suggestions;
        let suggestions = suggestions
            .map(|raw| suggestions::check_suggestions(raw, &capabilities))
            .transpose()?;

        let tests = match raw.contributes.tests {
            Some(raw) => {
                let declared = projects.iter().map(|kind| &kind.id);
                let field = "contributes.tests.projects";
                check_references(field, &raw.projects, "contributes.projects", declared)?;
                Some(TestsContribution {
                    projects: raw.projects,
                    debug: raw.debug,
                    coverage: raw.coverage,
                })
            }
            None => None,
        };

        let run = match raw.contributes.run {
            Some(raw) => {
                let declared = projects.iter().map(|kind| &kind.id);
                let field = "contributes.run.projects";
                check_references(field, &raw.projects, "contributes.projects", declared)?;
                Some(RunContribution {
                    projects: raw.projects,
                })
            }
            None => None,
        };

        // The IDE knows what can be run only where the plugin is asked for it.
        let run_in = run.iter().flat_map(|run| &run.projects);
        let mut profilers = Vec::new();
        let mut seen = HashSet::new();
        for (at, raw) in raw.contributes.profilers.into_iter().enumerate() {
            let field = |key: &str| format!("contributes.profilers[{at}].{key}");
            check_local_id(field("id"), &raw.id, &mut seen)?;
            if raw.name.trim().is_empty() {
                return Err(invalid(field("name"), "must not be empty"));
            }
            let list = "contributes.run.projects";
            check_references(&field("projects"), &raw.projects, list, run_in.clone())?;
            if raw.measures.is_empty() {
                return Err(invalid(field("measures"), "needs cpu, memory or both"));
            }
            profilers.push(ProfilerContribution {
                id: raw.id,
                name: raw.name,
                projects: raw.projects,
                measures: raw.measures,
            });
        }

        let scm = match raw.contributes.scm {
            Some(raw) => {
                if raw.name.trim().is_empty() {
                    return Err(invalid("contributes.scm.name", "must not be empty"));
                }
                check_patterns("contributes.scm.markers", &raw.markers)?;
                for (at, path) in raw.quiet.iter().enumerate() {
                    let field = format!("contributes.scm.quiet[{at}]");
                    // The first are all that is there.
                    let is_all = path.chars().all(|it| matches!(it, '*' | '?'));
                    let is_odd = path.split('/').any(|it| matches!(it, "" | "." | ".."));
                    if is_all || is_odd || path.contains('\\') {
                        let message = format!("'{path}' must be a path from the marker, with '/'");
                        return Err(invalid(field, message));
                    }
                }
                Some(ScmContribution {
                    name: raw.name,
                    markers: raw.markers,
                    quiet: raw.quiet,
                    actions: check_scm_actions(raw.actions)?,
                    start: check_scm_start(raw.start, &commands)?,
                })
            }
            None => None,
        };

        let mut problems = Vec::new();
        for (index, raw) in raw.contributes.problems.into_iter().enumerate() {
            let field = |key: &str| format!("contributes.problems[{index}].{key}");
            let declared = projects.iter().map(|kind| &kind.id);
            let list = "contributes.projects";
            check_references(&field("projects"), &raw.projects, list, declared)?;
            if raw.source.trim().is_empty() {
                return Err(invalid(field("source"), "must not be empty"));
            }
            check_problem_lines(&field("lines"), &raw.lines)?;
            if raw.repeat && raw.lines.len() < 2 {
                return Err(invalid(field("repeat"), "only with several lines"));
            }
            problems.push(ProblemsContribution {
                projects: raw.projects,
                source: raw.source,
                lines: raw.lines,
                severity: raw.severity,
                repeat: raw.repeat,
            });
        }

        let mut seen = HashSet::new();
        let mut settings = Vec::new();
        for (index, raw) in raw.contributes.settings.into_iter().enumerate() {
            let field = format!("contributes.settings[{index}]");
            if !seen.insert(raw.key.clone()) {
                let message = format!("'{}' is used twice", raw.key);
                return Err(invalid(format!("{field}.key"), message));
            }
            settings.push(check_setting(&field, raw)?);
        }

        let excludes = match raw.contributes.excludes {
            Some(raw) => {
                if raw.files.is_empty() && raw.search.is_empty() {
                    let message = "needs a pattern in files or in search";
                    return Err(invalid("contributes.excludes", message));
                }
                for (list, patterns) in [("files", &raw.files), ("search", &raw.search)] {
                    for (at, pattern) in patterns.iter().enumerate() {
                        let field = format!("contributes.excludes.{list}[{at}]");
                        if pattern.trim().is_empty() || pattern.contains(['\n', '\r']) {
                            return Err(invalid(field, "must be a pattern in one line"));
                        }
                    }
                }
                ExcludesContribution {
                    files: raw.files,
                    search: raw.search,
                }
            }
            None => ExcludesContribution::default(),
        };

        // Without a component nobody answers: only what the IDE does by itself.
        if entry.is_none() {
            let calls = [
                ("commands", !commands.is_empty()),
                ("views", !views.is_empty()),
                ("editors", !editors.is_empty()),
                ("decorations", decorations.is_some()),
                ("suggestions", suggestions.is_some()),
                ("tests", tests.is_some()),
                ("run", run.is_some()),
                ("scm", scm.is_some()),
                ("settings", !settings.is_empty()),
            ];
            if let Some((what, _)) = calls.iter().find(|(_, contributed)| *contributed) {
                let message = format!("contributes.{what} needs the plugin's component: name it");
                return Err(invalid("entry", message));
            }
        }

        Ok(Self {
            id: raw.id,
            name: raw.name,
            version: raw.version,
            api_version: raw.api_version,
            entry,
            icon,
            icon_dark,
            capabilities,
            commands,
            views,
            editors,
            projects,
            languages,
            language_servers,
            debuggers,
            agents,
            decorations,
            suggestions,
            tests,
            run,
            profilers,
            scm,
            problems,
            settings,
            excludes,
        })
    }

    /// The name in the settings files of the plugin's setting `setting`.
    pub fn setting_key(&self, setting: &SettingContribution) -> String {
        format!("{}.{}", self.id, setting.key)
    }

    /// The id of the action that runs the plugin's command `command`.
    pub fn action_id(&self, command: &CommandContribution) -> String {
        format!("{}.{}", self.id, command.id)
    }

    /// Where the component is, for a plugin installed in `folder`, if it has one.
    pub fn entry_path(&self, folder: &Path) -> Option<PathBuf> {
        self.entry.as_ref().map(|entry| folder.join(entry))
    }

    /// The files of the plugin's folder the manifest names, besides the component: the
    /// icons, the grammars, queries and icons of its languages, and the icons of its agents.
    pub fn files(&self) -> impl Iterator<Item = &PathBuf> {
        let of_languages = self.languages.iter();
        let of_languages = of_languages.flat_map(|it| it.icon.iter().chain(&it.icon_dark));
        let grammars = self.languages.iter().filter_map(|it| it.grammar.as_ref());
        let grammars = grammars.flat_map(|it| {
            let queries = [&it.file, &it.highlights].into_iter();
            queries.chain(&it.injections)
        });
        let icons = self.icon.iter().chain(&self.icon_dark);
        let of_agents = self.agents.iter();
        let of_agents = of_agents.flat_map(|it| it.icon.iter().chain(&it.icon_dark));
        icons.chain(grammars).chain(of_languages).chain(of_agents)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = r#"
id = "acme.hello"
name = "Hello"
version = "1.2.0"
api_version = "0.1"
entry = "bin/hello.wasm"
capabilities = ["process", "network"]

[[contributes.commands]]
id = "say-hello"
title = "Say Hello"
key = "cmd-alt-h"

[[contributes.commands]]
id = "say-bye"
title = "Say Goodbye"

[[contributes.views]]
id = "greetings"
title = "Greetings"
location = "side-panel"

[[contributes.views.buttons]]
command = "say-bye"
icon = "x"
title = "Leave"

[[contributes.views.buttons]]
command = "say-hello"
icon = "rotate-cw"

[[contributes.views]]
id = "chat"
title = "Chat"
location = "secondary-side-panel"

[[contributes.views]]
id = "log"
title = "Log"
location = "bottom-panel"
projects = ["cargo", "dotnet"]

[[contributes.editors]]
id = "notebook"
title = "Notebook"
patterns = ["*.ipynb", "notebook-?.json"]

[[contributes.editors]]
id = "hex"
title = "Hex"
patterns = ["*"]
priority = "option"
text = true

[[contributes.projects]]
id = "cargo"
markers = ["Cargo.toml"]

[[contributes.projects]]
id = "dotnet"
markers = ["*.sln", "*.csproj"]
outer-markers = ["*.props"]

[[contributes.languages]]
id = "rust"
patterns = ["*.rs"]
name = "Rust"
grammar = "grammars/rust.wasm"
highlights = "queries/rust/highlights.scm"

[[contributes.languages]]
id = "cmake"
patterns = ["*.cmake", "CMakeLists.txt"]
indent_after = [":", "do"]
line_comment = "rem"
block_comment = ["(*", "*)"]
not_closed = ["'", "{"]

[[contributes.language-servers]]
id = "rust-analyzer"
languages = ["rust"]
projects = ["cargo"]
program = "rust-analyzer"

[[contributes.language-servers]]
id = "build-files"
languages = ["cmake", "rust"]
projects = ["dotnet", "cargo"]
program = "bin/build-ls"
args = ["--stdio", "--quiet"]
install = "cargo install build-ls"
commands = ["build.runTarget", "build.showUses"]
check-again = "build/check"

[contributes.language-servers.settings]
build.jobs = 4
build.targets = ["all", { name = "docs", weight = 0.5 }]

[contributes.language-servers.experimental]
commands = { commands = ["build.runTarget"] }

[[contributes.debuggers]]
id = "lldb"
languages = ["rust", "cmake"]
program = "bin/lldb-dap"
args = ["--quiet"]
install = "brew install llvm"
apply-changes = "hotReload"

[contributes.debuggers.launch]
program = "program"
args = "args"
cwd = "cwd"
env = "env"
env-format = "list"

[contributes.debuggers.attach]
process = "pid"
process-format = "text"
[contributes.debuggers.attach.arguments]
sourceMap = [["/build", "${root}"]]

[contributes.debuggers.ready]
line = 'listening on (?<address>\S+)$'

[[contributes.debuggers.configurations]]
name = "Debug file"
[contributes.debuggers.configurations.arguments]
program = "${root}/target/${file}"
args = ["--input", "${file}", 3]
stopOnEntry = true
env = { HOME = "${root}" }

[[contributes.debuggers.configurations]]
name = "Attach"
request = "attach"

[[contributes.debuggers]]
id = "scripts"
languages = ["cmake"]

[contributes.decorations]
languages = ["rust", "toml"]
patterns = ["*.lock", "Makefile"]

[contributes.tests]
projects = ["dotnet", "cargo"]

[contributes.run]
projects = ["cargo"]

[contributes.scm]
name = "Git"
markers = [".git", "*.repo"]
quiet = ["lfs/tmp", "shared.*", "modules/*/tmp"]

[contributes.excludes]
files = ["target/", "*.orig"]
search = ["*.lock"]

[[contributes.settings]]
key = "check.on-save"
type = "bool"
default = true
description = "Checks the file each time it is saved."

[[contributes.settings]]
key = "level"
type = "choice"
values = ["fast", "full"]
default = "full"
description = "How much is checked."

[[contributes.settings]]
key = "jobs"
type = "integer"
min = 1
max = 64
default = 4
description = "How many checks run at once."

[[contributes.settings]]
key = "ratio"
type = "number"
max = 1
default = 0
description = "A share."

[[contributes.settings]]
key = "extra_args"
type = "list"
default = ["--all"]
description = "Given to the checker."

[[contributes.settings]]
key = "path"
type = "text"
default = ""
description = "Where the checker is."
"#;

    /// The table of `FULL` that says where the plugin finds what can be run.
    const RUN: &str = "[contributes.run]\nprojects = [\"cargo\"]";

    /// The table of `FULL` that says the plugin is a provider of source control.
    const SCM: &str = "[contributes.scm]\nname = \"Git\"\nmarkers = [\".git\", \"*.repo\"]\nquiet = [\"lfs/tmp\", \"shared.*\", \"modules/*/tmp\"]";

    /// The line of `FULL` that says which projects a view is for.
    const VIEW_PROJECTS: &str = "projects = [\"cargo\", \"dotnet\"]";

    /// The table of `FULL` that says where the plugin finds tests.
    const TESTS: &str = "[contributes.tests]\nprojects = [\"dotnet\", \"cargo\"]";

    /// `FULL` with `from` replaced by `to`, which must be there.
    fn changed(from: &str, to: &str) -> String {
        assert!(FULL.contains(from), "{from}");
        FULL.replacen(from, to, 1)
    }

    #[test]
    fn the_settings_of_a_plugin_are_read_with_their_names_in_the_files() {
        let manifest = Manifest::parse(FULL).unwrap();
        let keys: Vec<_> = manifest
            .settings
            .iter()
            .map(|it| manifest.setting_key(it))
            .collect();
        let expected = [
            "acme.hello.check.on-save",
            "acme.hello.level",
            "acme.hello.jobs",
            "acme.hello.ratio",
            "acme.hello.extra_args",
            "acme.hello.path",
        ];
        assert_eq!(keys, expected);
        let kinds: Vec<_> = manifest
            .settings
            .iter()
            .map(|it| (&it.kind, &it.default))
            .collect();
        let level = SettingKind::Choice(vec!["fast".into(), "full".into()]);
        let jobs = SettingKind::Integer {
            min: Some(1),
            max: Some(64),
        };
        let ratio = SettingKind::Number {
            min: None,
            max: Some(1.0),
        };
        let (full, all) = (SettingValue::Text("full".into()), vec!["--all".to_string()]);
        let expected = [
            (&SettingKind::Bool, &SettingValue::Bool(true)),
            (&level, &full),
            (&jobs, &SettingValue::Integer(4)),
            (&ratio, &SettingValue::Number(0.0)),
            (&SettingKind::List, &SettingValue::List(all)),
            (&SettingKind::Text, &SettingValue::Text(String::new())),
        ];
        assert_eq!(kinds, expected);
        assert_eq!(
            manifest.settings[0].description,
            "Checks the file each time it is saved."
        );
    }

    #[cfg(feature = "host")]
    #[test]
    fn how_a_plugins_programs_write_problems_is_read_and_needs_no_component() {
        let start = "id = \"acme.c\"\nname = \"C\"\nversion = \"1.0.0\"\napi_version = \"0.1\"\n\
                     [[contributes.projects]]\nid = \"make\"\nmarkers = [\"Makefile\"]\n\
                     [[contributes.problems]]\n";
        let with = |keys: &str| Manifest::parse(&format!("{start}{keys}"));
        let line = "'^(?<file>.+):(?<line>\\d+): (?<message>.+)$'";
        let head = "projects = [\"make\"]\nsource = \"gcc\"";
        let read = with(&format!("{head}\nlines = [{line}]")).unwrap();
        let expected = ProblemsContribution {
            projects: vec!["make".into()],
            source: "gcc".into(),
            lines: vec![line.trim_matches('\'').into()],
            severity: ProblemSeverity::Error,
            repeat: false,
        };
        assert_eq!(read.problems, [expected]);
        let more = format!("{head}\nlines = ['^In', {line}]\nseverity = \"info\"\nrepeat = true");
        let read = with(&more).unwrap().problems.remove(0);
        assert_eq!((read.severity, read.repeat), (ProblemSeverity::Info, true));

        for (keys, field) in [
            (
                "projects = []\nsource = \"a\"\nlines = []".into(),
                "projects",
            ),
            (
                "projects = [\"b\"]\nsource = \"a\"\nlines = []".into(),
                "projects[0]",
            ),
            (
                "projects = [\"make\"]\nsource = \" \"\nlines = []".into(),
                "source",
            ),
            (format!("{head}\nlines = []"), "lines"),
            (format!("{head}\nlines = ['(?<file>a)(?<line>1)']"), "lines"),
            (format!("{head}\nlines = [{line}, '(']"), "lines[1]"),
            (
                format!("{head}\nlines = [{line}, '(?<text>a)']"),
                "lines[1]",
            ),
            (format!("{head}\nlines = [{line}]\nrepeat = true"), "repeat"),
        ] {
            match with(&keys) {
                Err(ManifestError::Invalid { field: found, .. }) => {
                    assert_eq!(found, format!("contributes.problems[0].{field}"));
                }
                other => panic!("{keys}: {other:?}"),
            }
        }
        let bad = with(&format!("{head}\nlines = [{line}]\nseverity = \"bad\""));
        assert!(matches!(bad, Err(ManifestError::Syntax(_))));
    }

    #[test]
    fn the_excludes_of_a_plugin_are_read_and_need_no_component() {
        let manifest = Manifest::parse(FULL).unwrap();
        let expected = ExcludesContribution {
            files: vec!["target/".into(), "*.orig".into()],
            search: vec!["*.lock".into()],
        };
        assert_eq!(manifest.excludes, expected);
        let only = "id = \"acme.py\"\nname = \"Py\"\nversion = \"1.0.0\"\n\
                    api_version = \"0.1\"\n[contributes.excludes]\nfiles = [\"__pycache__/\"]\n";
        assert_eq!(
            Manifest::parse(only).unwrap().excludes.files,
            ["__pycache__/"]
        );
        let table =
            "[contributes.excludes]\nfiles = [\"target/\", \"*.orig\"]\nsearch = [\"*.lock\"]";
        for (to, field) in [
            ("[contributes.excludes]\nfiles = []", "contributes.excludes"),
            (
                "[contributes.excludes]\nsearch = [\" \"]",
                "contributes.excludes.search[0]",
            ),
            (
                "[contributes.excludes]\nfiles = [\"a\", \"b\\nc\"]",
                "contributes.excludes.files[1]",
            ),
        ] {
            assert_eq!(refusal(&changed(table, to)).0, field);
        }
        let unknown = changed(table, "[contributes.excludes]\nall = [\"x\"]");
        assert!(matches!(
            Manifest::parse(&unknown),
            Err(ManifestError::Syntax(_))
        ));
        let without = only.replace("[contributes.excludes]\nfiles = [\"__pycache__/\"]\n", "");
        let excludes = Manifest::parse(&without).unwrap().excludes;
        assert_eq!(excludes, ExcludesContribution::default());
    }

    #[test]
    fn what_is_wrong_in_a_setting_is_refused_with_its_field() {
        let first = "key = \"check.on-save\"\ntype = \"bool\"\ndefault = true\n";
        let jobs = "type = \"integer\"\nmin = 1\nmax = 64\ndefault = 4\n";
        let level = "values = [\"fast\", \"full\"]\ndefault = \"full\"\n";
        let cases = [
            (
                changed(first, "key = \"Check\"\ntype = \"bool\"\ndefault = true\n"),
                "contributes.settings[0].key",
                "names of lowercase",
            ),
            (
                changed(first, "key = \"a..b\"\ntype = \"bool\"\ndefault = true\n"),
                "contributes.settings[0].key",
                "names of lowercase",
            ),
            (
                changed("key = \"level\"", "key = \"check.on-save\""),
                "contributes.settings[1].key",
                "used twice",
            ),
            (
                changed(
                    first,
                    "key = \"check.on-save\"\ntype = \"yes\"\ndefault = true\n",
                ),
                "contributes.settings[0].type",
                "not a type",
            ),
            (
                changed(
                    first,
                    "key = \"check.on-save\"\ntype = \"bool\"\ndefault = 1\n",
                ),
                "contributes.settings[0].default",
                "true or false",
            ),
            (
                changed(
                    first,
                    "key = \"check.on-save\"\ntype = \"bool\"\nmin = 1\ndefault = true\n",
                ),
                "contributes.settings[0].min",
                "only an integer",
            ),
            (
                changed(
                    first,
                    "key = \"check.on-save\"\ntype = \"bool\"\nvalues = [\"a\", \"b\"]\ndefault = true\n",
                ),
                "contributes.settings[0].values",
                "only a choice",
            ),
            (
                changed(
                    jobs,
                    "type = \"integer\"\nmin = 1\nmax = 64\ndefault = 65\n",
                ),
                "contributes.settings[2].default",
                "between min and max",
            ),
            (
                changed(
                    jobs,
                    "type = \"integer\"\nmin = 1.5\nmax = 64\ndefault = 4\n",
                ),
                "contributes.settings[2].min",
                "whole number",
            ),
            (
                changed(jobs, "type = \"integer\"\nmin = 9\nmax = 2\ndefault = 4\n"),
                "contributes.settings[2].max",
                "less than min",
            ),
            (
                changed(level, "values = [\"fast\"]\ndefault = \"fast\"\n"),
                "contributes.settings[1].values",
                "at least two",
            ),
            (
                changed(level, "values = [\"fast\", \"fast\"]\ndefault = \"fast\"\n"),
                "contributes.settings[1].values[1]",
                "listed twice",
            ),
            (
                changed(level, "values = [\"fast\", \"full\"]\ndefault = \"slow\"\n"),
                "contributes.settings[1].default",
                "one of the values",
            ),
            (
                changed("default = [\"--all\"]", "default = [1]"),
                "contributes.settings[4].default",
                "list of texts",
            ),
            (
                changed("description = \"A share.\"", "description = \" \""),
                "contributes.settings[3].description",
                "must not be empty",
            ),
        ];
        for (text, field, message) in cases {
            let (refused, said) = refusal(&text);
            assert_eq!(refused, field, "{said}");
            assert!(said.contains(message), "{field}: {said}");
        }
        let only_settings = "id = \"acme.hello\"\nname = \"Hello\"\nversion = \"1.0.0\"\n\
            api_version = \"0.1\"\n[[contributes.settings]]\n\
            key = \"a\"\ntype = \"bool\"\ndefault = true\ndescription = \"A\"\n";
        let (field, message) = refusal(only_settings);
        assert_eq!(
            (field.as_str(), message.as_str()),
            (
                "entry",
                "contributes.settings needs the plugin's component: name it"
            )
        );
    }

    fn refusal(text: &str) -> (String, String) {
        match Manifest::parse(text) {
            Err(ManifestError::Invalid { field, message }) => (field, message),
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn a_full_manifest_is_read() {
        let manifest = Manifest::parse(FULL).unwrap();
        assert_eq!(manifest.id, "acme.hello");
        assert_eq!(manifest.name, "Hello");
        assert_eq!(manifest.version, "1.2.0");
        assert_eq!(manifest.api_version, API_VERSION);
        assert_eq!(manifest.entry, Some(PathBuf::from("bin/hello.wasm")));
        assert_eq!(
            manifest.entry_path(Path::new("/plugins/hello")),
            Some(PathBuf::from("/plugins/hello/bin/hello.wasm"))
        );
        assert_eq!(
            manifest.capabilities,
            [Capability::Process, Capability::Network]
        );
        assert_eq!(
            manifest.commands,
            [
                CommandContribution {
                    id: "say-hello".into(),
                    title: "Say Hello".into(),
                    key: Some("cmd-alt-h".into()),
                },
                CommandContribution {
                    id: "say-bye".into(),
                    title: "Say Goodbye".into(),
                    key: None,
                },
            ]
        );
        assert_eq!(
            manifest.action_id(&manifest.commands[0]),
            "acme.hello.say-hello"
        );
        assert_eq!(
            manifest.views,
            [
                ViewContribution {
                    id: "greetings".into(),
                    title: "Greetings".into(),
                    location: ViewLocation::SidePanel,
                    projects: Vec::new(),
                    buttons: vec![
                        ViewButton {
                            command: "say-bye".into(),
                            icon: "x".into(),
                            title: "Leave".into(),
                        },
                        ViewButton {
                            command: "say-hello".into(),
                            icon: "rotate-cw".into(),
                            title: "Say Hello".into(),
                        },
                    ],
                },
                ViewContribution {
                    id: "chat".into(),
                    title: "Chat".into(),
                    location: ViewLocation::SecondarySidePanel,
                    projects: Vec::new(),
                    buttons: Vec::new(),
                },
                ViewContribution {
                    id: "log".into(),
                    title: "Log".into(),
                    location: ViewLocation::BottomPanel,
                    projects: vec!["cargo".into(), "dotnet".into()],
                    buttons: Vec::new(),
                },
            ]
        );
        assert_eq!(
            manifest.editors,
            [
                EditorContribution {
                    id: "notebook".into(),
                    title: "Notebook".into(),
                    patterns: vec!["*.ipynb".into(), "notebook-?.json".into()],
                    priority: EditorPriority::Default,
                    text: false,
                },
                EditorContribution {
                    id: "hex".into(),
                    title: "Hex".into(),
                    patterns: vec!["*".into()],
                    priority: EditorPriority::Option,
                    text: true,
                },
            ]
        );
    }

    #[test]
    fn an_editor_opens_the_files_its_patterns_name() {
        let manifest = Manifest::parse(FULL).unwrap();
        let notebook = &manifest.editors[0];
        for path in [
            "/work/analysis.ipynb",
            "Analysis.IPYNB",
            ".ipynb",
            "a.b.ipynb",
            "/work/notebook-1.json",
        ] {
            assert!(notebook.opens(Path::new(path)), "{path}");
        }
        // The whole name, and only the name: not its folders.
        for path in [
            "analysis.ipynb.bak",
            "analysis.py",
            "/work/x.ipynb/readme.md",
            "notebook-10.json",
            "notebook-.json",
            "/",
        ] {
            assert!(!notebook.opens(Path::new(path)), "{path}");
        }
        assert!(manifest.editors[1].opens(Path::new("/work/anything")));

        let matches = |pattern: &str, name: &str| pattern_matches(pattern, name);
        assert!(matches("*", ""));
        assert!(matches("a*b*c", "aXbXbc"));
        assert!(!matches("a*b*c", "aXbXb"));
        assert!(matches("*.tar.*", "x.tar.gz"));
        assert!(matches("Straße?", "STRAßE1"));
        assert!(!matches("", "a"));
    }

    #[test]
    fn a_button_of_a_view_needs_a_command_and_an_icon_there_are() {
        let first = "contributes.views[0].buttons";
        let hello = "command = \"say-hello\"\nicon = \"rotate-cw\"\n";
        let one = "[[contributes.views.buttons]]\ncommand = \"say-hello\"\nicon = \"plus\"\n";
        for (text, field, says) in [
            (
                changed(hello, "command = \"refresh\"\nicon = \"plus\"\n"),
                format!("{first}[1].command"),
                "'refresh' is not in contributes.commands",
            ),
            (
                changed("command = \"say-bye\"", "command = \"say-hello\""),
                format!("{first}[1].command"),
                "'say-hello' has a button already",
            ),
            (
                changed("icon = \"rotate-cw\"", "icon = \"images/refresh.svg\""),
                format!("{first}[1].icon"),
                "'images/refresh.svg' is not an icon: archive, arrow-down-to-dot, ",
            ),
            (
                changed("title = \"Leave\"", "title = \" \""),
                format!("{first}[0].title"),
                "must not be empty",
            ),
            (
                changed(hello, &format!("{hello}{}", one.repeat(3))),
                first.to_string(),
                "a view has at most 4 buttons",
            ),
            (
                changed(VIEW_PROJECTS, &format!("{VIEW_PROJECTS}\n{one}")),
                "contributes.views[2].buttons".to_string(),
                "only a view in the side-panel has buttons",
            ),
        ] {
            let (wrong, message) = refusal(&text);
            assert_eq!(wrong, field);
            assert!(message.starts_with(says), "{message}");
        }
    }

    #[test]
    fn only_the_required_keys_are_needed() {
        let text = r#"
id = "acme.tiny"
name = "Tiny"
version = "0.1.0"
api_version = "0.1"
entry = "tiny.wasm"
"#;
        let manifest = Manifest::parse(text).unwrap();
        assert_eq!((manifest.icon, manifest.icon_dark), (None, None));
        assert!(manifest.capabilities.is_empty());
        assert!(manifest.commands.is_empty() && manifest.views.is_empty());
        assert!(manifest.editors.is_empty());
        assert!(manifest.projects.is_empty() && manifest.languages.is_empty());
        assert!(manifest.language_servers.is_empty() && manifest.debuggers.is_empty());
    }

    #[test]
    fn a_language_can_have_an_icon_for_its_files_and_another_for_dark_themes() {
        let name = "name = \"Rust\"\n";
        let with = |keys: &str| Manifest::parse(&changed(name, &format!("{name}{keys}\n")));
        let none = Manifest::parse(FULL).unwrap();
        assert_eq!(
            (&none.languages[0].icon, &none.languages[0].icon_dark),
            (&None, &None)
        );
        let one = with("icon = \"icons/rust.svg\"").unwrap();
        let rust = &one.languages[0];
        assert_eq!(rust.icon.as_deref(), Some(Path::new("icons/rust.svg")));
        assert_eq!(rust.icon_dark, None);
        let two = with("icon = \"a.png\"\nicon_dark = \"b.svg\"").unwrap();
        let rust = &two.languages[0];
        assert_eq!(rust.icon_dark.as_deref(), Some(Path::new("b.svg")));
        // They are installed with the plugin.
        let files: Vec<_> = two.files().collect();
        assert!(
            files.contains(&&PathBuf::from("a.png")) && files.contains(&&PathBuf::from("b.svg"))
        );

        for (keys, key) in [
            ("icon = \"../rust.svg\"", "icon"),
            ("icon = \"rust.jpeg\"", "icon"),
            ("icon = \"a.svg\"\nicon_dark = \"/tmp/b.svg\"", "icon_dark"),
            ("icon_dark = \"b.svg\"", "icon_dark"),
        ] {
            let Err(ManifestError::Invalid { field, .. }) = with(keys) else {
                panic!("{keys} was taken");
            };
            assert_eq!(field, format!("contributes.languages[0].{key}"));
        }
    }

    #[test]
    fn a_plugin_can_have_an_icon_and_another_for_dark_themes() {
        let with = |keys: &str| {
            let entry = "entry = \"bin/hello.wasm\"\n";
            Manifest::parse(&changed(entry, &format!("{entry}{keys}\n")))
        };
        let one = with("icon = \"images/icon.svg\"").unwrap();
        assert_eq!(one.icon.as_deref(), Some(Path::new("images/icon.svg")));
        assert_eq!(one.icon_dark, None);
        let two = with("icon = \"a.png\"\nicon_dark = \"b.svg\"").unwrap();
        assert_eq!(two.icon.as_deref(), Some(Path::new("a.png")));
        assert_eq!(two.icon_dark.as_deref(), Some(Path::new("b.svg")));

        for (keys, field) in [
            ("icon = \"../icon.svg\"", "icon"),
            ("icon = \"/tmp/icon.svg\"", "icon"),
            ("icon = \"\"", "icon"),
            ("icon = \"icon.jpeg\"", "icon"),
            ("icon = \"a.svg\"\nicon_dark = \"../b.svg\"", "icon_dark"),
            // Dark alone: a light theme would have none.
            ("icon_dark = \"b.svg\"", "icon_dark"),
        ] {
            match with(keys) {
                Err(ManifestError::Invalid { field: wrong, .. }) => assert_eq!(wrong, field),
                other => panic!("{keys}: {other:?}"),
            }
        }
    }

    #[test]
    fn missing_unknown_and_mistyped_keys_are_refused_by_name() {
        let syntax = |text: &str| match Manifest::parse(text) {
            Err(ManifestError::Syntax(message)) => message,
            other => panic!("expected a syntax error, got {other:?}"),
        };
        let missing = syntax(&changed("name = \"Hello\"\n", ""));
        assert!(missing.contains("name"), "{missing}");
        let unknown = syntax(&changed(
            "title = \"Greetings\"",
            "title = \"G\"\nicon = \"x\"",
        ));
        assert!(unknown.contains("icon"), "{unknown}");
        let mistyped = syntax(&changed("capabilities = [", "capabilities = 1 #["));
        assert!(mistyped.contains("capabilities"), "{mistyped}");
    }

    #[test]
    fn values_that_are_not_allowed_are_refused_with_their_field() {
        let cases = [
            (changed("\"acme.hello\"", "\"hello\""), "id"),
            (changed("\"acme.hello\"", "\"Acme.Hello\""), "id"),
            (changed("\"acme.hello\"", "\"acme.hello.world\""), "id"),
            (changed("name = \"Hello\"", "name = \" \""), "name"),
            (changed("\"1.2.0\"", "\"1.2\""), "version"),
            (
                changed("api_version = \"0.1\"", "api_version = \"2.0\""),
                "api_version",
            ),
            (changed("\"bin/hello.wasm\"", "\"../hello.wasm\""), "entry"),
            (
                changed("\"bin/hello.wasm\"", "\"/tmp/hello.wasm\""),
                "entry",
            ),
            (changed("\"bin/hello.wasm\"", "\"hello.so\""), "entry"),
            (changed("\"network\"]", "\"gpu\"]"), "capabilities[1]"),
            (changed("\"network\"]", "\"process\"]"), "capabilities[1]"),
            (
                changed("\"say-bye\"", "\"say-hello\""),
                "contributes.commands[1].id",
            ),
            (
                changed("\"say-bye\"", "\"Say Bye\""),
                "contributes.commands[1].id",
            ),
            (
                changed("\"Say Goodbye\"", "\"\""),
                "contributes.commands[1].title",
            ),
            (
                changed("\"cmd-alt-h\"", "\"\""),
                "contributes.commands[0].key",
            ),
            (
                changed("\"side-panel\"", "\"status-bar\""),
                "contributes.views[0].location",
            ),
            (
                changed("id = \"hex\"", "id = \"notebook\""),
                "contributes.editors[1].id",
            ),
            (
                changed("\"Notebook\"", "\" \""),
                "contributes.editors[0].title",
            ),
            (changed("[\"*\"]", "[]"), "contributes.editors[1].patterns"),
            (
                changed("\"notebook-?.json\"", "\"\""),
                "contributes.editors[0].patterns[1]",
            ),
            (
                changed("\"*.ipynb\"", "\"notebooks/*.ipynb\""),
                "contributes.editors[0].patterns[0]",
            ),
            (
                changed("\"option\"", "\"always\""),
                "contributes.editors[1].priority",
            ),
            (
                changed("id = \"dotnet\"", "id = \"cargo\""),
                "contributes.projects[1].id",
            ),
            (
                changed("[\"Cargo.toml\"]", "[]"),
                "contributes.projects[0].markers",
            ),
            (
                changed("\"*.csproj\"", "\"src/*.csproj\""),
                "contributes.projects[1].markers[1]",
            ),
            (
                changed("\"*.props\"", "\"build/*.props\""),
                "contributes.projects[1].outer-markers[0]",
            ),
            (
                changed("id = \"cmake\"", "id = \"rust\""),
                "contributes.languages[1].id",
            ),
            (
                changed("id = \"cmake\"", "id = \"C++\""),
                "contributes.languages[1].id",
            ),
            (
                changed("[\"*.rs\"]", "[]"),
                "contributes.languages[0].patterns",
            ),
            (
                changed("\"CMakeLists.txt\"", "\"cmake/*.txt\""),
                "contributes.languages[1].patterns[1]",
            ),
            (
                changed("[\":\", \"do\"]", "[\":\", \"\"]"),
                "contributes.languages[1].indent_after[1]",
            ),
            (
                changed("[\":\", \"do\"]", "[\": \"]"),
                "contributes.languages[1].indent_after[0]",
            ),
            (
                changed("[\":\", \"do\"]", "[\"a\\nb\"]"),
                "contributes.languages[1].indent_after[0]",
            ),
            (
                changed("line_comment = \"rem\"", "line_comment = \"\""),
                "contributes.languages[1].line_comment",
            ),
            (
                changed("[\"(*\", \"*)\"]", "[\"(*\"]"),
                "contributes.languages[1].block_comment",
            ),
            (
                changed("[\"(*\", \"*)\"]", "[\"(*\", \" *)\"]"),
                "contributes.languages[1].block_comment[1]",
            ),
            (
                changed("[\"'\", \"{\"]", "[\"'\", \"}\"]"),
                "contributes.languages[1].not_closed[1]",
            ),
            (
                changed("[\"'\", \"{\"]", "[\"''\"]"),
                "contributes.languages[1].not_closed[0]",
            ),
            (
                changed("id = \"build-files\"", "id = \"rust-analyzer\""),
                "contributes.language-servers[1].id",
            ),
            (
                changed("languages = [\"rust\"]", "languages = []"),
                "contributes.language-servers[0].languages",
            ),
            (
                changed("[\"cmake\", \"rust\"]", "[\"cmake\", \"python\"]"),
                "contributes.language-servers[1].languages[1]",
            ),
            (
                changed("[\"cmake\", \"rust\"]", "[\"cmake\", \"cmake\"]"),
                "contributes.language-servers[1].languages[1]",
            ),
            (
                changed("projects = [\"cargo\"]", "projects = []"),
                "contributes.language-servers[0].projects",
            ),
            (
                changed("id = \"scripts\"", "id = \"lldb\""),
                "contributes.debuggers[1].id",
            ),
            (
                changed("[\"rust\", \"cmake\"]", "[]"),
                "contributes.debuggers[0].languages",
            ),
            (
                changed("[\"rust\", \"cmake\"]", "[\"rust\", \"go\"]"),
                "contributes.debuggers[0].languages[1]",
            ),
            (
                changed("projects = [\"cargo\"]", "projects = [\"npm\"]"),
                "contributes.language-servers[0].projects[0]",
            ),
            (
                changed("program = \"rust-analyzer\"", "program = \" \""),
                "contributes.language-servers[0].program",
            ),
            (
                changed("\"bin/build-ls\"", "\"../bin/build-ls\""),
                "contributes.language-servers[1].program",
            ),
            (
                changed("[\"rust\", \"toml\"]", "[\"rust\", \"Toml\"]"),
                "contributes.decorations.languages[1]",
            ),
            (
                changed("[\"rust\", \"toml\"]", "[\"toml\", \"toml\"]"),
                "contributes.decorations.languages[1]",
            ),
            (
                changed("\"*.lock\", \"Makefile\"", "\"*.lock\", \"src/Makefile\""),
                "contributes.decorations.patterns[1]",
            ),
            (
                changed("\"bin/lldb-dap\"", "\"../lldb-dap\""),
                "contributes.debuggers[0].program",
            ),
            (
                changed(
                    TESTS,
                    "[contributes.tests]\nprojects = [\"dotnet\", \"npm\"]",
                ),
                "contributes.tests.projects[1]",
            ),
            (
                changed(
                    TESTS,
                    "[contributes.tests]\nprojects = [\"cargo\", \"cargo\"]",
                ),
                "contributes.tests.projects[1]",
            ),
            (
                changed(VIEW_PROJECTS, "projects = []"),
                "contributes.views[2].projects",
            ),
            (
                changed(VIEW_PROJECTS, "projects = [\"cargo\", \"npm\"]"),
                "contributes.views[2].projects[1]",
            ),
            (
                changed(VIEW_PROJECTS, "projects = [\"cargo\", \"cargo\"]"),
                "contributes.views[2].projects[1]",
            ),
            (
                changed(TESTS, "[contributes.tests]\nprojects = []"),
                "contributes.tests.projects",
            ),
            (
                changed(RUN, "[contributes.run]\nprojects = [\"npm\"]"),
                "contributes.run.projects[0]",
            ),
            (
                changed(RUN, "[contributes.run]\nprojects = [\"cargo\", \"cargo\"]"),
                "contributes.run.projects[1]",
            ),
            (
                changed(RUN, "[contributes.run]\nprojects = []"),
                "contributes.run.projects",
            ),
            (
                changed(SCM, "[contributes.scm]\nname = \" \"\nmarkers = [\".git\"]"),
                "contributes.scm.name",
            ),
            (
                changed(SCM, "[contributes.scm]\nname = \"Git\"\nmarkers = []"),
                "contributes.scm.markers",
            ),
            (
                changed(
                    SCM,
                    "[contributes.scm]\nname = \"Git\"\nmarkers = [\"a/.git\"]",
                ),
                "contributes.scm.markers[0]",
            ),
            (
                changed("\"lfs/tmp\"", "\"lfs//tmp\""),
                "contributes.scm.quiet[0]",
            ),
            (changed("\"shared.*\"", "\"*\""), "contributes.scm.quiet[1]"),
            (
                changed("name = \"Attach\"", "name = \"Debug file\""),
                "contributes.debuggers[0].configurations[1].name",
            ),
            (
                changed("request = \"attach\"", "request = \"restart\""),
                "contributes.debuggers[0].configurations[1].request",
            ),
            (
                changed("\"${file}\", 3", "\"${fil}\", 3"),
                "contributes.debuggers[0].configurations[0].arguments.args[1]",
            ),
            (
                changed("HOME = \"${root}\"", "HOME = \"${root\""),
                "contributes.debuggers[0].configurations[0].arguments.env.HOME",
            ),
            (
                changed("stopOnEntry = true", "stopOnEntry = 1979-05-27"),
                "contributes.debuggers[0].configurations[0].arguments.stopOnEntry",
            ),
            // The commands of a server are names, each once, and what it is told is as
            // its settings: nothing JSON cannot say.
            (
                changed("\"build.showUses\"]", "\"build.runTarget\"]"),
                "contributes.language-servers[1].commands[1]",
            ),
            (
                changed("\"build.showUses\"]", "\"show uses\"]"),
                "contributes.language-servers[1].commands[1]",
            ),
            (
                changed("\"build.showUses\"]", "\"\"]"),
                "contributes.language-servers[1].commands[1]",
            ),
            (
                changed(
                    "commands = { commands = [\"build.runTarget\"] }",
                    "since = 1979-05-27",
                ),
                "contributes.language-servers[1].experimental.since",
            ),
            (
                changed("\"build/check\"", "\"\""),
                "contributes.language-servers[1].check-again",
            ),
            (
                changed("\"build/check\"", "\"build check\""),
                "contributes.language-servers[1].check-again",
            ),
            // How to get a program is one line, and not a long one.
            (
                changed("cargo install build-ls", " "),
                "contributes.language-servers[1].install",
            ),
            (
                changed("cargo install build-ls", "cargo\\ninstall"),
                "contributes.language-servers[1].install",
            ),
            (
                changed("cargo install build-ls", "cargo\u{202e}install"),
                "contributes.language-servers[1].install",
            ),
            (
                changed("brew install llvm", "brew\u{200b}install"),
                "contributes.debuggers[0].install",
            ),
            (
                changed("brew install llvm", &"x".repeat(201)),
                "contributes.debuggers[0].install",
            ),
            // Only a debugger with an adapter can be started.
            (
                changed("id = \"scripts\"", "id = \"scripts\"\ninstall = \"it\""),
                "contributes.debuggers[1].install",
            ),
            (
                changed("id = \"scripts\"", "id = \"scripts\"\nargs = []"),
                "contributes.debuggers[1].args",
            ),
            (
                changed(
                    "program = \"bin/lldb-dap\"\nargs = [\"--quiet\"]\ninstall = \"brew install llvm\"",
                    "",
                ),
                "contributes.debuggers[0].configurations",
            ),
            // What a launch is told: names, each once, the arguments with the program.
            (
                changed(
                    "cwd = \"cwd\"\nenv = \"env\"",
                    "cwd = \"env\"\nenv = \"env\"",
                ),
                "contributes.debuggers[0].launch.env",
            ),
            (
                changed("args = \"args\"\ncwd", "args = \" \"\ncwd"),
                "contributes.debuggers[0].launch.args",
            ),
            (
                changed("program = \"program\"\nargs = \"args\"", "args = \"args\""),
                "contributes.debuggers[0].launch.args",
            ),
            (
                changed("env-format = \"list\"", "env-format = \"pairs\""),
                "contributes.debuggers[0].launch.env-format",
            ),
            (
                changed("env = \"env\"\nenv-format", "env-format"),
                "contributes.debuggers[0].launch.env-format",
            ),
            // How it is told the process to attach to.
            (
                changed("process = \"pid\"", "process = \"\""),
                "contributes.debuggers[0].attach.process",
            ),
            (
                changed("process-format = \"text\"", "process-format = \"hex\""),
                "contributes.debuggers[0].attach.process-format",
            ),
            (
                changed("[[\"/build\", \"${root}\"]]", "[[\"/build\", \"${file}\"]]"),
                "contributes.debuggers[0].attach.arguments.sourceMap[0][1]",
            ),
            (
                changed("sourceMap = [[", "pid = 3\nsourceMap = [["),
                "contributes.debuggers[0].attach.arguments",
            ),
            (
                changed(
                    "id = \"scripts\"\nlanguages = [\"cmake\"]\n",
                    "id = \"scripts\"\nlanguages = [\"cmake\"]\n[contributes.debuggers.attach]\nprocess = \"pid\"\n",
                ),
                "contributes.debuggers[1].attach",
            ),
            // The request that applies changed code.
            (
                changed("\"hotReload\"", "\"hot reload\""),
                "contributes.debuggers[0].apply-changes",
            ),
            (
                changed(
                    "id = \"scripts\"\nlanguages = [\"cmake\"]\n",
                    "id = \"scripts\"\nlanguages = [\"cmake\"]\napply-changes = \"hotReload\"\n",
                ),
                "contributes.debuggers[1].apply-changes",
            ),
            // The line by which a program says that it waits for the debugger.
            (
                changed("(?<address>\\S+)$", "(?<address>\\S+$"),
                "contributes.debuggers[0].ready.line",
            ),
            (
                changed(
                    "id = \"scripts\"\nlanguages = [\"cmake\"]\n",
                    "id = \"scripts\"\nlanguages = [\"cmake\"]\n[contributes.debuggers.ready]\nline = \"x\"\n",
                ),
                "contributes.debuggers[1].ready",
            ),
            (
                changed(
                    "id = \"scripts\"\nlanguages = [\"cmake\"]\n",
                    "id = \"scripts\"\nlanguages = [\"cmake\"]\n[contributes.debuggers.launch]\n",
                ),
                "contributes.debuggers[1].launch",
            ),
            // The settings of a language server are sent as JSON.
            (
                changed("build.jobs = 4", "build.jobs = 1979-05-27"),
                "contributes.language-servers[1].settings.build.jobs",
            ),
            (
                changed("weight = 0.5", "weight = inf"),
                "contributes.language-servers[1].settings.build.targets[1].weight",
            ),
            // A language server is a program the IDE runs for the plugin.
            (changed("\"process\", ", ""), "capabilities"),
        ];
        for (text, expected) in cases {
            let (field, message) = refusal(&text);
            assert_eq!(field, expected, "{message}");
            assert!(!message.is_empty());
        }
        // Said with the file's name, the field and why.
        let error = Manifest::parse(&changed("\"network\"]", "\"gpu\"]")).unwrap_err();
        assert_eq!(
            error.to_string(),
            "xmide-plugin.toml: capabilities[1]: 'gpu' is not a capability: fs, process, network or text"
        );
    }

    #[test]
    fn a_project_kind_knows_its_markers_by_name() {
        let manifest = Manifest::parse(FULL).unwrap();
        let ids: Vec<_> = manifest.projects.iter().map(|kind| &kind.id).collect();
        assert_eq!(ids, ["cargo", "dotnet"]);
        let (cargo, dotnet) = (&manifest.projects[0], &manifest.projects[1]);
        assert_eq!(dotnet.markers, ["*.sln", "*.csproj"]);
        // The whole name, in either case.
        assert!(cargo.marks("Cargo.toml") && cargo.marks("cargo.toml"));
        assert!(!cargo.marks("Cargo.toml.orig") && !cargo.marks("Cargo.lock"));
        assert!(dotnet.marks("App.csproj") && dotnet.marks("All.sln"));
        assert!(!dotnet.marks("App.fsproj"));
        // What marks only from outside a project is apart, and there is none unless said.
        assert!(dotnet.marks_outside("Directory.Build.props") && !dotnet.marks("a.props"));
        assert!(cargo.outer_markers.is_empty() && !cargo.marks_outside("Cargo.toml"));
    }

    #[test]
    fn a_language_knows_its_files_by_name_and_how_closely() {
        let manifest = Manifest::parse(FULL).unwrap();
        let ids: Vec<_> = manifest
            .languages
            .iter()
            .map(|language| &language.id)
            .collect();
        assert_eq!(ids, ["rust", "cmake"]);
        let (rust, cmake) = (&manifest.languages[0], &manifest.languages[1]);
        assert_eq!(cmake.patterns, ["*.cmake", "CMakeLists.txt"]);
        assert_eq!(cmake.indent_after, [":", "do"]);
        assert!(rust.indent_after.is_empty());
        assert_eq!(cmake.line_comment.as_deref(), Some("rem"));
        let block = Some(("(*".to_string(), "*)".to_string()));
        assert_eq!(cmake.block_comment, block);
        assert_eq!((&rust.line_comment, &rust.block_comment), (&None, &None));
        assert_eq!(cmake.not_closed, ['\'', '{']);
        assert!(rust.not_closed.is_empty());
        // What its files are coloured with, and what the user reads, if it says.
        let grammar = GrammarContribution {
            file: "grammars/rust.wasm".into(),
            name: "rust".into(),
            highlights: "queries/rust/highlights.scm".into(),
            injections: None,
        };
        assert_eq!(
            (rust.name.as_deref(), rust.grammar.as_ref()),
            (Some("Rust"), Some(&grammar))
        );
        assert_eq!(
            (cmake.name.as_deref(), cmake.grammar.as_ref()),
            (None, None)
        );
        // The icon, and the files of the grammars: what an installed plugin needs besides
        // its component.
        let files: Vec<_> = manifest
            .files()
            .map(|file| file.to_string_lossy())
            .collect();
        let expected = [
            "hello.svg",
            "grammars/rust.wasm",
            "queries/rust/highlights.scm",
        ];
        assert_eq!(files[files.len() - 2..], expected[1..]);
        // The whole name, in either case; the answer is the length of the pattern.
        assert_eq!(rust.matches("main.rs"), Some(4));
        assert_eq!(rust.matches("MAIN.RS"), Some(4));
        assert_eq!(rust.matches("main.rs.bak"), None);
        assert_eq!(cmake.matches("FindZlib.cmake"), Some(7));
        assert_eq!(cmake.matches("cmakelists.txt"), Some(14));
        assert_eq!(cmake.matches("notes.txt"), None);
    }

    #[test]
    fn a_language_server_names_its_languages_its_project_kinds_and_its_program() {
        let manifest = Manifest::parse(FULL).unwrap();
        let (analyzer, build) = (&manifest.language_servers[0], &manifest.language_servers[1]);
        assert_eq!(analyzer.id, "rust-analyzer");
        assert_eq!(analyzer.languages, ["rust"]);
        assert_eq!(analyzer.projects, ["cargo"]);
        assert!(analyzer.args.is_empty());
        assert_eq!(build.languages, ["cmake", "rust"]);
        assert_eq!(build.projects, ["dotnet", "cargo"]);
        assert_eq!(build.args, ["--stdio", "--quiet"]);
        assert_eq!(build.install.as_deref(), Some("cargo install build-ls"));
        assert_eq!(analyzer.install, None);
        // Its settings are as written; without any it is not the same as with an empty table.
        assert_eq!(analyzer.settings, None);
        let settings = build.settings.as_ref().unwrap();
        assert_eq!(settings["build"]["jobs"].as_integer(), Some(4));
        assert_eq!(
            settings["build"]["targets"][1]["name"].as_str(),
            Some("docs")
        );
        let text = changed(
            "program = \"rust-analyzer\"",
            "program = \"ra\"\nsettings = {}",
        );
        let empty = &Manifest::parse(&text).unwrap().language_servers[0].settings;
        assert_eq!(*empty, Some(toml::Table::new()));
        // The commands the plugin runs, and what the server is told it can count on.
        assert_eq!(build.commands, ["build.runTarget", "build.showUses"]);
        let experimental = build.experimental.as_ref().unwrap();
        let told = experimental["commands"]["commands"][0].as_str();
        assert_eq!(told, Some("build.runTarget"));
        assert!(analyzer.commands.is_empty() && analyzer.experimental.is_none());
        assert_eq!(build.check_again.as_deref(), Some("build/check"));
        assert_eq!(analyzer.check_again, None);

        // A name is for PATH, a path with folders is the plugin's own, and a path from the
        // root is itself.
        let folder = Path::new("/plugins/hello");
        assert_eq!(analyzer.program_path(folder), Path::new("rust-analyzer"));
        let own = Path::new("/plugins/hello/bin/build-ls");
        assert_eq!(build.program_path(folder), own);
        let text = changed("\"bin/build-ls\"", "\"/usr/bin/build-ls\"");
        let manifest = Manifest::parse(&text).unwrap();
        let program = manifest.language_servers[1].program_path(folder);
        assert_eq!(program, Path::new("/usr/bin/build-ls"));
    }

    #[test]
    fn a_debugger_names_the_languages_breakpoints_can_be_set_in() {
        let manifest = Manifest::parse(FULL).unwrap();
        let debuggers = manifest.debuggers.iter();
        let debuggers: Vec<_> = debuggers.map(|d| (d.id.as_str(), &d.languages)).collect();
        let (both, one) = (
            vec!["rust".to_string(), "cmake".into()],
            vec!["cmake".to_string()],
        );
        assert_eq!(debuggers, [("lldb", &both), ("scripts", &one)]);
    }

    #[test]
    fn a_debugger_names_its_adapter_and_what_it_can_be_started_on() {
        let manifest = Manifest::parse(FULL).unwrap();
        // Without a program it only says where breakpoints can be set.
        assert_eq!(manifest.debuggers[1].adapter, None);
        let adapter = manifest.debuggers[0].adapter.as_ref().unwrap();
        assert_eq!(adapter.args, ["--quiet"]);
        assert_eq!(adapter.install.as_deref(), Some("brew install llvm"));
        let own = Path::new("/plugins/hello/bin/lldb-dap");
        assert_eq!(adapter.program_path(Path::new("/plugins/hello")), own);
        // What its adapter calls what a program is started with; nothing unless said.
        let launch = LaunchFields {
            program: Some("program".into()),
            args: Some("args".into()),
            cwd: Some("cwd".into()),
            env: Some("env".into()),
            env_as_list: true,
        };
        assert_eq!(adapter.launch, launch);
        let bare = FULL
            .replace("env-format = \"list\"", "")
            .replace("args = \"args\"", "");
        let bare = Manifest::parse(&bare).unwrap();
        let launch = &bare.debuggers[0].adapter.as_ref().unwrap().launch;
        assert_eq!((launch.args.as_ref(), launch.env_as_list), (None, false));
        // How it is told the process to attach to; a number unless said.
        let told = adapter.attach.as_ref().unwrap();
        let arguments = told.arguments_with(41, |name| format!("<{name}>"));
        let expected = "pid = \"41\"\nsourceMap = [[\"/build\", \"<root>\"]]\n";
        assert_eq!(toml::to_string(&arguments).unwrap(), expected);
        let plain = FULL.replace("process-format = \"text\"", "");
        let plain = Manifest::parse(&plain).unwrap();
        let told = plain.debuggers[0].adapter.as_ref().unwrap().attach.clone();
        let arguments = told.unwrap().arguments_with(41, |_| String::new());
        assert_eq!(arguments["pid"], toml::Value::Integer(41));
        assert_eq!(
            bare.debuggers[0].adapter.as_ref().unwrap().attach,
            adapter.attach
        );
        // The request that applies changed code; none unless said.
        assert_eq!(adapter.apply_changes.as_deref(), Some("hotReload"));
        let without = FULL.replace("apply-changes = \"hotReload\"", "");
        let without = Manifest::parse(&without).unwrap();
        let told = without.debuggers[0].adapter.as_ref().unwrap();
        assert_eq!(told.apply_changes, None);
        // The line by which a program says that it waits for it; none unless said.
        assert_eq!(
            adapter.ready.as_deref(),
            Some(r"listening on (?<address>\S+)$")
        );
        let at = FULL.find("[contributes.debuggers.ready]").unwrap();
        let rest = FULL[at..].find("\n\n").unwrap();
        let without = format!("{}{}", &FULL[..at], &FULL[at + rest + 2..]);
        let without = Manifest::parse(&without).unwrap();
        assert_eq!(without.debuggers[0].adapter.as_ref().unwrap().ready, None);
        let [file, attach] = &adapter.configurations[..] else {
            panic!("not two configurations");
        };
        assert_eq!(
            (file.name.as_str(), file.request),
            ("Debug file", DebugRequest::Launch)
        );
        assert_eq!(
            (attach.name.as_str(), attach.request),
            ("Attach", DebugRequest::Attach)
        );
        assert!(attach.arguments.is_empty());

        // The variables are filled in wherever a text has them, and nothing else changes.
        let filled = file.arguments_with(|name| match name {
            "file" => "/work/app/main.rs".into(),
            "root" => "/work/app".into(),
            other => panic!("asked for {other}"),
        });
        let expected: toml::Table = toml::from_str(
            r#"
program = "/work/app/target//work/app/main.rs"
args = ["--input", "/work/app/main.rs", 3]
stopOnEntry = true
env = { HOME = "/work/app" }
"#,
        )
        .unwrap();
        assert_eq!(filled, expected);

        // The adapter is a program the IDE runs for the plugin, like a language server.
        let only_debugger = r#"
id = "acme.debug"
name = "Debug"
version = "1.0.0"
api_version = "0.1"
entry = "debug.wasm"

[[contributes.languages]]
id = "rust"
patterns = ["*.rs"]

[[contributes.debuggers]]
id = "lldb"
languages = ["rust"]
program = "lldb-dap"

[[contributes.debuggers.configurations]]
name = "Debug"
"#;
        let (field, message) = refusal(only_debugger);
        assert_eq!(field, "capabilities");
        assert_eq!(
            message,
            "a debugger with a program needs the capability 'process'"
        );
        let allowed = only_debugger.replace("entry =", "capabilities = [\"process\"]\nentry =");
        let manifest = Manifest::parse(&allowed).unwrap();
        let adapter = manifest.debuggers[0].adapter.as_ref().unwrap();
        assert_eq!(
            adapter.program_path(Path::new("/plugins/debug")),
            Path::new("lldb-dap")
        );
        assert!(adapter.args.is_empty());

        // It can be one for run configurations only, with nothing to start by itself.
        let alone = allowed.replace(
            "[[contributes.debuggers.configurations]]\nname = \"Debug\"\n",
            "",
        );
        let manifest = Manifest::parse(&alone).unwrap();
        let adapter = manifest.debuggers[0].adapter.as_ref().unwrap();
        assert!(adapter.configurations.is_empty());
    }

    #[test]
    fn decorations_name_their_files_by_language_by_name_or_both() {
        let manifest = Manifest::parse(FULL).unwrap();
        let decorations = manifest.decorations.as_ref().unwrap();
        // Languages need not be the plugin's own: `toml` is another plugin's.
        assert_eq!(decorations.languages, ["rust", "toml"]);
        assert_eq!(decorations.patterns, ["*.lock", "Makefile"]);
        assert!(decorations.decorates(Path::new("/p/src/main.rs"), Some("rust")));
        assert!(decorations.decorates(Path::new("/p/Cargo.LOCK"), None));
        assert!(decorations.decorates(Path::new("/p/makefile"), Some("make")));
        assert!(!decorations.decorates(Path::new("/p/notes.md"), Some("markdown")));
        assert!(!decorations.decorates(Path::new("/p/main.rs"), None));

        // One of the two is enough; neither is refused, and so is the table twice.
        let only = changed("languages = [\"rust\", \"toml\"]\n", "");
        let manifest = Manifest::parse(&only).unwrap();
        assert!(manifest.decorations.unwrap().languages.is_empty());
        let only = changed("patterns = [\"*.lock\", \"Makefile\"]\n", "");
        assert!(Manifest::parse(&only).unwrap().decorations.is_some());
        let neither = changed("patterns = [\"*.lock\", \"Makefile\"]\n", "");
        let neither = neither.replace("languages = [\"rust\", \"toml\"]\n", "");
        assert_eq!(refusal(&neither).0, "contributes.decorations");
        let twice = format!("{FULL}\n[contributes.decorations]\npatterns = [\"*\"]\n");
        assert!(matches!(
            Manifest::parse(&twice),
            Err(ManifestError::Syntax(_))
        ));

        // A plugin that decorates nothing says nothing.
        let at = FULL.find("[contributes.decorations]").unwrap();
        assert_eq!(Manifest::parse(&FULL[..at]).unwrap().decorations, None);
    }

    #[test]
    fn profilers_record_what_the_plugin_finds_to_run() {
        assert!(Manifest::parse(FULL).unwrap().profilers.is_empty());
        let with = |id: &str, name: &str, projects: &str, measures: &str| {
            let table = "[[contributes.profilers]]";
            let start = format!("{table}\nid = \"{id}\"\nname = \"{name}\"");
            format!("{FULL}\n{start}\nprojects = {projects}\nmeasures = {measures}\n")
        };
        let both = with("heap", "Heap", r#"["cargo"]"#, r#"["memory", "cpu"]"#);
        let manifest = Manifest::parse(&both).unwrap();
        let expected = ProfilerContribution {
            id: "heap".into(),
            name: "Heap".into(),
            projects: vec!["cargo".into()],
            measures: vec![ProfileMeasure::Memory, ProfileMeasure::Cpu],
        };
        assert_eq!(manifest.profilers, [expected]);

        let cpu = r#"["cpu"]"#;
        for (wrong, field) in [
            (with("Heap", "Heap", r#"["cargo"]"#, cpu), "id"),
            (with("heap", " ", r#"["cargo"]"#, cpu), "name"),
            (with("heap", "Heap", "[]", cpu), "projects"),
            // A kind of the plugin it finds nothing to run in.
            (with("heap", "Heap", r#"["dotnet"]"#, cpu), "projects[0]"),
            (with("heap", "Heap", r#"["cargo"]"#, "[]"), "measures"),
        ] {
            let expected = format!("contributes.profilers[0].{field}");
            assert_eq!(refusal(&wrong).0, expected);
        }
        let unknown = with("heap", "Heap", r#"["cargo"]"#, r#"["heat"]"#);
        let error = Manifest::parse(&unknown).unwrap_err();
        assert!(matches!(error, ManifestError::Syntax(_)));
    }

    #[test]
    fn tests_are_found_in_the_roots_of_project_kinds_of_the_plugin() {
        let manifest = Manifest::parse(FULL).unwrap();
        let tests = manifest.tests.as_ref().unwrap();
        assert_eq!(tests.projects, ["dotnet", "cargo"]);
        // Its tests are not debugged unless it says so.
        assert!(!tests.debug);
        let debugged = FULL.replace(TESTS, &format!("{TESTS}\ndebug = true"));
        assert!(Manifest::parse(&debugged).unwrap().tests.unwrap().debug);
        // Nor run with coverage.
        assert!(!tests.coverage);
        let covered = FULL.replace(TESTS, &format!("{TESTS}\ncoverage = true"));
        let covered = Manifest::parse(&covered).unwrap().tests.unwrap();
        assert!(covered.coverage && !covered.debug);

        // The table is there once, and names nothing but its projects.
        let twice = format!("{FULL}\n[contributes.tests]\nprojects = [\"cargo\"]\n");
        assert!(matches!(
            Manifest::parse(&twice),
            Err(ManifestError::Syntax(_))
        ));
        let more = format!("{FULL}languages = [\"rust\"]\n");
        assert!(matches!(
            Manifest::parse(&more),
            Err(ManifestError::Syntax(_))
        ));

        // A plugin that finds no tests says nothing.
        let at = FULL.find("[contributes.tests]").unwrap();
        assert_eq!(Manifest::parse(&FULL[..at]).unwrap().tests, None);
    }

    #[test]
    fn run_configurations_are_found_in_the_roots_of_project_kinds_of_the_plugin() {
        let manifest = Manifest::parse(FULL).unwrap();
        assert_eq!(manifest.run.as_ref().unwrap().projects, ["cargo"]);

        // The table is there once, and names nothing but its projects.
        let twice = format!("{FULL}\n{RUN}\n");
        assert!(matches!(
            Manifest::parse(&twice),
            Err(ManifestError::Syntax(_))
        ));
        let more = format!("{FULL}program = \"cargo\"\n");
        assert!(matches!(
            Manifest::parse(&more),
            Err(ManifestError::Syntax(_))
        ));

        // A plugin that finds nothing to run says nothing.
        let at = FULL.find("[contributes.run]").unwrap();
        assert_eq!(Manifest::parse(&FULL[..at]).unwrap().run, None);
    }

    #[test]
    fn a_provider_of_source_control_says_what_it_can_do() {
        let action = |more: &str| {
            let text = "[[contributes.scm.actions]]\ntitle = \"Do\"";
            format!("{text}\n{more}\n")
        };
        let with = |actions: &[&str]| {
            let actions: String = actions.iter().map(|it| action(it)).collect();
            Manifest::parse(&changed(SCM, &format!("{SCM}\n{actions}")))
        };
        let manifest = with(&[
            "id = \"stage\"\non = \"file\"\nbutton = \"plus\"\ngroups = [\"changes\"]",
            // The same for a whole group, and one that is not always there.
            "id = \"stage\"\non = \"group\"",
            "id = \"abort\"\non = \"repository\"\nwhen_offered = true",
            "id = \"stage\"\non = \"message\"",
            "id = \"stage\"\non = \"head\"",
            "id = \"stage\"\non = \"upstream\"",
            "id = \"stage\"\non = \"lines\"\ngroups = [\"changes\"]",
            "id = \"stage\"\non = \"commit\"\nopens = true",
            "id = \"stage\"\non = \"commits\"\nof_file = true",
            "id = \"stage\"\non = \"name\"\nnames = [\"current-branch\", \"tag\"]",
            "id = \"stage\"\non = \"item\"\nopens = true\ngroups = [\"piles\"]\nbutton = \"plus\"",
        ]);
        let actions = manifest.unwrap().scm.unwrap().actions;
        let stage = ScmAction {
            id: "stage".into(),
            title: "Do".into(),
            on: ScmActionOn::File,
            groups: vec!["changes".into()],
            names: Vec::new(),
            opens: false,
            button: Some("plus".into()),
            when_offered: false,
            of_file: false,
        };
        assert_eq!(actions[0], stage);
        assert_eq!(actions[1].on, ScmActionOn::Group);
        assert!(actions[2].when_offered && actions[2].button.is_none());
        assert_eq!(actions[3].on, ScmActionOn::Message);
        assert_eq!(actions[4].on, ScmActionOn::Head);
        assert_eq!(actions[5].on, ScmActionOn::Upstream);
        assert_eq!(actions[6].on, ScmActionOn::Lines);
        assert_eq!(actions[6].groups, ["changes"]);
        assert_eq!(actions[7].on, ScmActionOn::Commit);
        assert!(actions[7].opens && !actions[8].opens);
        assert_eq!(actions[8].on, ScmActionOn::Commits);
        assert!(actions[8].of_file && !actions[7].of_file);
        assert_eq!(actions[9].on, ScmActionOn::Name);
        assert_eq!(actions[9].names, [ScmName::CurrentBranch, ScmName::Tag]);
        assert_eq!(actions[10].on, ScmActionOn::Item);
        assert!(actions[10].opens && actions[10].groups == ["piles"]);

        let wrong = |actions: &[&str]| match with(actions) {
            Err(ManifestError::Invalid { field, .. }) => field,
            other => panic!("{other:?}"),
        };
        let stage = "id = \"stage\"\non = \"file\"";
        assert_eq!(wrong(&[stage, stage]), "contributes.scm.actions[1].id");
        let of_file = "id = \"pull\"\non = \"name\"\nof_file = true";
        assert_eq!(wrong(&[of_file]), "contributes.scm.actions[0].of_file");
        let of_group = "id = \"pull\"\non = \"repository\"\ngroups = [\"changes\"]";
        assert_eq!(wrong(&[of_group]), "contributes.scm.actions[0].groups");
        let names = "id = \"pull\"\non = \"commit\"\nnames = [\"tag\"]";
        assert_eq!(wrong(&[names]), "contributes.scm.actions[0].names");
        let opens = "id = \"pull\"\non = \"name\"\nopens = true";
        assert_eq!(wrong(&[opens]), "contributes.scm.actions[0].opens");
        let commit = "id = \"pull\"\non = \"commit\"\nbutton = \"plus\"";
        assert_eq!(wrong(&[commit]), "contributes.scm.actions[0].button");
        let lines = "id = \"stage\"\non = \"lines\"\nbutton = \"plus\"";
        assert_eq!(wrong(&[lines]), "contributes.scm.actions[0].button");
        let commit = "id = \"commit\"\non = \"message\"";
        let of_group = format!("{commit}\ngroups = [\"changes\"]");
        assert_eq!(wrong(&[&of_group]), "contributes.scm.actions[0].groups");
        let with_button = format!("{commit}\nbutton = \"plus\"");
        assert_eq!(wrong(&[&with_button]), "contributes.scm.actions[0].button");
        let of_head = "id = \"switch\"\non = \"head\"\nbutton = \"plus\"";
        assert_eq!(wrong(&[of_head]), "contributes.scm.actions[0].button");
        let icon = format!("{stage}\nbutton = \"no-such\"");
        assert_eq!(wrong(&[&icon]), "contributes.scm.actions[0].button");
        // Four buttons at most on a row: those of other groups are on other rows.
        let button = |at: usize, group: &str| {
            format!("id = \"b{at}\"\non = \"file\"\nbutton = \"plus\"\ngroups = [{group}]")
        };
        let mut many: Vec<String> = (0..4).map(|at| button(at, "\"changes\"")).collect();
        many.push(button(4, "\"staged\""));
        let all: Vec<&str> = many.iter().map(String::as_str).collect();
        with(&all).unwrap();
        many.push(button(5, ""));
        let all: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(wrong(&all), "contributes.scm.actions");
    }

    #[test]
    fn a_provider_offers_commands_where_there_is_no_repository() {
        let with = |start: &str| Manifest::parse(&changed(SCM, &format!("{SCM}\n{start}")));
        let start = "[[contributes.scm.start]]\ncommand = \"say-hello\"\n";
        let manifest = with(&format!("{start}without_folder = true")).unwrap();
        let expected = ScmStart {
            command: "say-hello".into(),
            without_folder: true,
        };
        assert_eq!(manifest.scm.unwrap().start, [expected]);
        assert!(!with(start).unwrap().scm.unwrap().start[0].without_folder);
        let wrong = |start: &str| match with(start) {
            Err(ManifestError::Invalid { field, .. }) => field,
            other => panic!("{other:?}"),
        };
        let twice = wrong(&start.repeat(2));
        assert_eq!(twice, "contributes.scm.start[1].command");
        let unknown = wrong(&start.replace("hello", "nothing"));
        assert_eq!(unknown, "contributes.scm.start[0].command");
        assert_eq!(wrong(&start.repeat(5)), "contributes.scm.start");
    }

    #[test]
    fn a_provider_of_source_control_names_what_marks_its_repositories() {
        let manifest = Manifest::parse(FULL).unwrap();
        let scm = manifest.scm.as_ref().unwrap();
        assert_eq!(scm.name, "Git");
        assert!(scm.marks(".git") && scm.marks("old.repo"));
        assert!(!scm.marks(".gitignore") && !scm.marks("git"));
        let is_quiet = |path: &str| scm.is_quiet(Path::new(path));
        assert!(is_quiet("lfs/tmp") && is_quiet("lfs/tmp/a/b") && is_quiet("shared.ab12"));
        assert!(is_quiet("modules/one/tmp/a"));
        assert!(
            !is_quiet("") && !is_quiet("lfs") && !is_quiet("lfs/tmps") && !is_quiet("a/shared.1")
        );
        assert!(!is_quiet("modules/one/two/tmp"));

        // The table is there once, with a name, and nothing but the two.
        let twice = format!("{FULL}\n{SCM}\n");
        assert!(matches!(
            Manifest::parse(&twice),
            Err(ManifestError::Syntax(_))
        ));
        for other in ["markers = [\".git\"]", "name = \"Git\"\nbranch = \"main\""] {
            let text = changed(SCM, &format!("[contributes.scm]\n{other}"));
            assert!(matches!(
                Manifest::parse(&text),
                Err(ManifestError::Syntax(_))
            ));
        }

        // A plugin that is no provider says nothing.
        let text = changed(SCM, "");
        assert_eq!(Manifest::parse(&text).unwrap().scm, None);
    }

    #[test]
    fn a_command_a_view_and_an_editor_may_share_an_id() {
        let text = changed("id = \"greetings\"", "id = \"say-hello\"");
        let text = text.replacen("id = \"notebook\"", "id = \"say-hello\"", 1);
        assert!(Manifest::parse(&text).is_ok());
    }

    #[test]
    fn a_language_names_its_grammar_and_a_plugin_may_be_only_its_manifest() {
        // What the grammar calls itself: the id as C writes it, unless it says another.
        let small = |id: &str, more: &str| {
            let head = "id = \"a.b\"\nname = \"B\"\nversion = \"0.1.0\"\napi_version = \"0.1\"\n";
            let language =
                format!("[[contributes.languages]]\nid = \"{id}\"\npatterns = [\"*.x\"]");
            let files = "grammar = \"g/x.wasm\"\nhighlights = \"g/x.scm\"";
            let text = format!("{head}{language}\n{files}\n{more}\n");
            Manifest::parse(&text).unwrap().languages[0]
                .grammar
                .clone()
                .unwrap()
                .name
        };
        assert_eq!(small("c-make", ""), "c_make");
        assert_eq!(small("c-make", "grammar-name = \"CMake_2\""), "CMake_2");

        let line = "grammar = \"grammars/rust.wasm\"";
        let query = "highlights = \"queries/rust/highlights.scm\"";
        let cases = [
            // Files inside the folder, each of its kind.
            (changed(line, "grammar = \"../rust.wasm\""), "grammar"),
            (changed(line, "grammar = \"/opt/rust.wasm\""), "grammar"),
            (changed(line, "grammar = \"grammars/rust.so\""), "grammar"),
            (
                changed(query, "highlights = \"queries/rust.txt\""),
                "highlights",
            ),
            (changed(query, "highlights = \"\""), "highlights"),
            // Both, or neither.
            (changed(&format!("{query}\n"), ""), "highlights"),
            (changed(&format!("{line}\n"), ""), "highlights"),
            (
                changed(&format!("{line}\n{query}"), "grammar-name = \"rust\""),
                "grammar-name",
            ),
            (
                changed(query, &format!("{query}\ngrammar-name = \"ru-st\"")),
                "grammar-name",
            ),
            (
                changed(query, &format!("{query}\ngrammar-name = \"\"")),
                "grammar-name",
            ),
            // Injections only with a grammar, and a query as the other.
            (
                changed(
                    &format!("{line}\n{query}"),
                    "injections = \"queries/rust/injections.scm\"",
                ),
                "injections",
            ),
            (
                changed(query, &format!("{query}\ninjections = \"../i.scm\"")),
                "injections",
            ),
            (changed("name = \"Rust\"", "name = \" \""), "name"),
        ];
        for (text, key) in cases {
            let (field, message) = refusal(&text);
            assert_eq!(
                field,
                format!("contributes.languages[0].{key}"),
                "{message}"
            );
        }

        // Without a component: what the IDE does by itself, and nothing that asks the
        // plugin.
        let only = r#"
id = "acme.toml"
name = "TOML"
version = "0.1.0"
api_version = "0.1"
capabilities = ["process"]

[[contributes.projects]]
id = "cargo"
markers = ["Cargo.toml"]

[[contributes.languages]]
id = "toml"
patterns = ["*.toml"]
grammar = "toml.wasm"
highlights = "highlights.scm"

[[contributes.language-servers]]
id = "taplo"
languages = ["toml"]
projects = ["cargo"]
program = "taplo"

[[contributes.debuggers]]
id = "none"
languages = ["toml"]
"#;
        let manifest = Manifest::parse(only).unwrap();
        assert_eq!(
            (&manifest.entry, manifest.entry_path(Path::new("/p"))),
            (&None, None)
        );
        assert_eq!(manifest.files().count(), 2);
        // The query of the pieces in other languages is one more file of the plugin.
        let query = "highlights = \"highlights.scm\"";
        let more = only.replace(query, &format!("{query}\ninjections = \"injections.scm\""));
        let more = Manifest::parse(&more).unwrap();
        let grammar = more.languages[0].grammar.as_ref().unwrap();
        assert_eq!(
            grammar.injections.as_deref(),
            Some(Path::new("injections.scm"))
        );
        assert!(
            more.files()
                .any(|file| Some(file) == grammar.injections.as_ref())
        );
        let asks = [
            "[[contributes.commands]]\nid = \"a\"\ntitle = \"A\"",
            "[[contributes.views]]\nid = \"a\"\ntitle = \"A\"\nlocation = \"side-panel\"",
            "[[contributes.editors]]\nid = \"a\"\ntitle = \"A\"\npatterns = [\"*.a\"]",
            "[contributes.decorations]\nlanguages = [\"toml\"]",
            "[contributes.tests]\nprojects = [\"cargo\"]",
            "[contributes.run]\nprojects = [\"cargo\"]",
            "[contributes.scm]\nname = \"Git\"\nmarkers = [\".git\"]",
        ];
        for contribution in asks {
            let (field, message) = refusal(&format!("{only}\n{contribution}\n"));
            assert_eq!(field, "entry", "{message}");
            let what = contribution
                .trim_start_matches('[')
                .split(']')
                .next()
                .unwrap();
            assert!(message.starts_with(what), "{message}");
            // With a component it is a plugin as any other.
            let with = only.replace("name = \"TOML\"", "name = \"TOML\"\nentry = \"t.wasm\"");
            assert!(Manifest::parse(&format!("{with}\n{contribution}\n")).is_ok());
        }
    }
}
