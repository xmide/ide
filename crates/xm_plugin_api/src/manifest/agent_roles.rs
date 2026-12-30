//! `contributes.agents.roles`: where an agent keeps the files of its subagents, and how they
//! are written (decision-128).
//!
//! It makes xmide read files outside the plugin and the project, and write them later. So a
//! folder cannot be any: it is in the user's or in the project's, and ends in `agents`.

use std::collections::{BTreeMap, HashSet};

use serde::Deserialize;

use super::user_variables::check_user_variables;
use super::{AgentUserVariables, ManifestError, invalid, is_hidden};

/// How long the path of a folder or a file may be, in characters.
const LONGEST_PATH: usize = 200;
/// How many keys a new file may be given, and how long the text of each may be.
const MOST_NEW: usize = 20;
const LONGEST_NEW: usize = 200;
/// How long a key, an ending or a colour may be.
const LONGEST_WORD: usize = 60;
/// How many folders of a project may be named: each is looked at in every one the user has.
pub(super) const MOST_FOLDERS: usize = 8;

/// How an agent has its roles, each a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentRolesContribution {
    pub format: AgentRoleFormat,
    /// Their folder in the user's: names with `/` between them, the last one `agents`,
    /// `agent` or `droids`.
    pub user: Option<String>,
    /// The variables of the environment of the agent that move it, if they are set.
    pub user_variables: Option<AgentUserVariables>,
    /// Their folders in a project, written as `user`. New ones go to the first, and of two
    /// roles with the same id in two of them that of the one named before is taken for the one the
    /// agent uses.
    pub project: Vec<String>,
    /// Whether the agent looks in the folders in those too, and not only at the files in them.
    pub subfolders: bool,
    pub id: AgentRoleId,
    /// What joins the folders and the name of a file when they are its id.
    pub path_separator: String,
    /// How the names of the files end; new ones as the first.
    pub endings: Vec<String>,
    /// Whose role the agent uses, when the user and the project have one with the same id.
    pub first: AgentRoleOwner,
    /// The id of the option of a session, as the agent gives it, whose values are roles: the one by
    /// which a chat takes a role (decision-142). `None` if there is none, or it is not said.
    pub session_option: Option<String>,
    pub keys: AgentRoleKeys,
    /// What the agent makes of a list of tools with nothing in it. `None` if that is not known.
    pub empty_tools: Option<AgentRoleEmptyTools>,
    pub colours: Option<AgentRoleColours>,
    /// What every new file is given, beside what the user writes.
    pub new: BTreeMap<String, String>,
}

/// How the file of a role is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentRoleFormat {
    /// With a header of YAML, and the instructions after it.
    Markdown,
    Toml,
}

/// What an agent knows a role by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AgentRoleId {
    /// Its key for the name.
    Name,
    /// Where its file is in the folder, without its ending.
    Path,
    /// The name if it has one, or else the path.
    NameOrPath,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentRoleOwner {
    #[default]
    Project,
    User,
}

/// What the agent calls each part of a role. `None` if it has no such part.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentRoleKeys {
    pub name: Option<String>,
    pub description: Option<String>,
    /// Only in TOML: in Markdown they are what is after the header.
    pub instructions: Option<String>,
    /// Only if it is a list of names.
    pub tools: Option<String>,
    pub model: Option<String>,
    pub colour: Option<String>,
}

/// What a role may use whose list of tools is there and has nothing in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentRoleEmptyTools {
    /// All, as without a list.
    All,
    /// None of the agent's own by the list. The role can still get some, as from other keys that it
    /// has, MCP servers or extensions.
    None,
}

/// The colours a role can have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentRoleColours {
    Names(Vec<String>),
    /// Any, as `#rrggbb`.
    Hex,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub(super) struct RawRoles {
    format: AgentRoleFormat,
    user: Option<String>,
    user_variable: Option<AgentUserVariables>,
    #[serde(default)]
    project: Vec<String>,
    subfolders: Option<bool>,
    id: AgentRoleId,
    path_separator: Option<String>,
    endings: Option<Vec<String>>,
    #[serde(default)]
    first: AgentRoleOwner,
    session_option: Option<String>,
    #[serde(default)]
    keys: AgentRoleKeys,
    empty_tools: Option<AgentRoleEmptyTools>,
    colours: Option<RawColours>,
    #[serde(default)]
    new: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(untagged, expecting = "expected \"hex\" or a list of names")]
enum RawColours {
    Word(String),
    Names(Vec<String>),
}

pub(super) fn check_roles(
    field: &dyn Fn(&str) -> String,
    raw: RawRoles,
) -> Result<AgentRolesContribution, ManifestError> {
    if raw.user.is_none() && raw.project.is_empty() {
        let message = "needs the folder of the user, those of a project, or both";
        return Err(invalid(field("user"), message));
    }
    if let Some(folder) = &raw.user {
        check_role_folder(field("user"), folder)?;
    }
    if let Some(its) = &raw.user_variable {
        check_user_variables(field("user-variable"), its, &Vec::from_iter(&raw.user))?;
    }
    if raw.project.len() > MOST_FOLDERS {
        let message = format!("must be at most {MOST_FOLDERS} folders");
        return Err(invalid(field("project"), message));
    }
    check_list(&field("project"), &raw.project, check_role_folder)?;

    let path_separator = raw.path_separator.unwrap_or_else(|| "/".into());
    let is_mark = |it: char| it.is_ascii_punctuation();
    if path_separator.is_empty() || path_separator.len() > 4 || !path_separator.chars().all(is_mark)
    {
        let message = "must be one to four marks, as / or --";
        return Err(invalid(field("path-separator"), message));
    }

    let ending = match raw.format {
        AgentRoleFormat::Markdown => ".md",
        AgentRoleFormat::Toml => ".toml",
    };
    let endings = raw.endings.unwrap_or_else(|| vec![ending.into()]);
    if endings.is_empty() {
        return Err(invalid(field("endings"), "must have one"));
    }
    check_list(&field("endings"), &endings, |field, it| {
        check_word(field.clone(), it)?;
        match it.starts_with('.') && it.ends_with(ending) {
            true => Ok(()),
            false => Err(invalid(
                field,
                format!("must start with . and end in {ending}"),
            )),
        }
    })?;

    if let Some(id) = &raw.session_option {
        check_word(field("session-option"), id)?;
    }
    check_keys(field, &raw.keys, raw.format, raw.id)?;
    if raw.empty_tools.is_some() && raw.keys.tools.is_none() {
        let message = "needs keys.tools, which has the list";
        return Err(invalid(field("empty-tools"), message));
    }
    let colours = match raw.colours {
        None => None,
        Some(_) if raw.keys.colour.is_none() => {
            let message = "needs keys.colour, which has them";
            return Err(invalid(field("colours"), message));
        }
        Some(RawColours::Word(word)) if word == "hex" => Some(AgentRoleColours::Hex),
        Some(RawColours::Names(names)) if !names.is_empty() => {
            check_list(&field("colours"), &names, check_word)?;
            Some(AgentRoleColours::Names(names))
        }
        Some(_) => {
            let message = "must be \"hex\" or a list of names";
            return Err(invalid(field("colours"), message));
        }
    };
    if raw.new.len() > MOST_NEW {
        let message = format!("must be at most {MOST_NEW} keys");
        return Err(invalid(field("new"), message));
    }
    for (key, value) in &raw.new {
        check_word(field("new"), key)?;
        let field = field(&format!("new.{key}"));
        if raw.keys.all().any(|(_, its)| its == key) {
            let message = "is one of keys, which the user gives";
            return Err(invalid(field, message));
        }
        if value.chars().any(|it| it.is_control() || is_hidden(it)) {
            let message = "must be one line, without characters that are not seen";
            return Err(invalid(field, message));
        }
        if value.chars().count() > LONGEST_NEW {
            let message = format!("must be at most {LONGEST_NEW} characters");
            return Err(invalid(field, message));
        }
    }
    Ok(AgentRolesContribution {
        format: raw.format,
        user: raw.user,
        user_variables: raw.user_variable,
        project: raw.project,
        subfolders: raw.subfolders.unwrap_or(true),
        id: raw.id,
        path_separator,
        endings,
        first: raw.first,
        session_option: raw.session_option,
        keys: raw.keys,
        empty_tools: raw.empty_tools,
        colours,
        new: raw.new,
    })
}

impl AgentRoleKeys {
    /// Those there are: what the manifest calls each, and what the agent does.
    fn all(&self) -> impl Iterator<Item = (&'static str, &str)> {
        let all = [
            ("name", &self.name),
            ("description", &self.description),
            ("instructions", &self.instructions),
            ("tools", &self.tools),
            ("model", &self.model),
            ("colour", &self.colour),
        ];
        all.into_iter()
            .filter_map(|(part, key)| Some((part, key.as_deref()?)))
    }
}

fn check_keys(
    field: &dyn Fn(&str) -> String,
    keys: &AgentRoleKeys,
    format: AgentRoleFormat,
    id: AgentRoleId,
) -> Result<(), ManifestError> {
    let mut seen = HashSet::new();
    for (part, key) in keys.all() {
        let field = field(&format!("keys.{part}"));
        check_word(field.clone(), key)?;
        if !seen.insert(key) {
            return Err(invalid(field, format!("'{key}' is another part already")));
        }
    }
    if keys.name.is_none() && id != AgentRoleId::Path {
        let message = "is needed: the id of a role is its name";
        return Err(invalid(field("keys.name"), message));
    }
    let message = match (format, &keys.instructions) {
        (AgentRoleFormat::Markdown, Some(_)) => "is only for toml: here they are after the header",
        (AgentRoleFormat::Toml, None) => "is needed in toml",
        _ => return Ok(()),
    };
    Err(invalid(field("keys.instructions"), message))
}

/// Each of `items`, the list at `field`, must be one that `check` takes, and there once.
pub(super) fn check_list(
    field: &str,
    items: &[String],
    check: impl Fn(String, &str) -> Result<(), ManifestError>,
) -> Result<(), ManifestError> {
    for (at, item) in items.iter().enumerate() {
        let field = format!("{field}[{at}]");
        check(field.clone(), item)?;
        if items[..at].contains(item) {
            return Err(invalid(field, format!("'{item}' is in the list already")));
        }
    }
    Ok(())
}

fn check_role_folder(field: String, folder: &str) -> Result<(), ManifestError> {
    check_folder(field, folder, &["agents", "agent", "droids"])
}

/// `folder` must be a path of plain names that ends in one of `called`, which agents have for this,
/// so that no manifest can name another: neither `../.ssh` nor `.ssh` alone.
pub(super) fn check_folder(
    field: String,
    folder: &str,
    called: &[&str],
) -> Result<(), ManifestError> {
    check_plain_path(&field, folder)?;
    let last = folder.rsplit_once('/').map(|it| it.1);
    if !last.is_some_and(|it| called.contains(&it)) {
        let called = called.join(" or ");
        let message = format!("{folder:?} must be a folder called {called}, in another one");
        return Err(invalid(field, message));
    }
    Ok(())
}

/// `path` must be names with `/` between them that mean the same everywhere and lead nowhere else.
pub(super) fn check_plain_path(field: &str, path: &str) -> Result<(), ManifestError> {
    if path.len() > LONGEST_PATH {
        let message = format!("must be at most {LONGEST_PATH} characters");
        return Err(invalid(field, message));
    }
    let wrong = |why: String| Err(invalid(field, format!("{path:?} {why}")));
    // What is not here means something to a shell or a system (~, $, \, :), or is not seen.
    let is_plain = |it: char| it.is_ascii_alphanumeric() || "._-+@ ".contains(it);
    if let Some(odd) = path.chars().find(|it| *it != '/' && !is_plain(*it)) {
        let code = u32::from(odd);
        return wrong(format!("cannot have {odd:?} (U+{code:04X}) in a name"));
    }
    let names: Vec<&str> = path.split('/').collect();
    if names.contains(&"") {
        return wrong("must be names with one / between them, and none before or after".into());
    }
    // Windows leaves out the dots and spaces at the end of a name: `.. ` would be `..`.
    if names
        .iter()
        .any(|it| it.ends_with(['.', ' ']) || it.starts_with(' '))
    {
        return wrong(
            "cannot have . or .. for a name, nor one that ends in a dot or a space".into(),
        );
    }
    Ok(())
}

/// `word` must be one that is seen as it is.
fn check_word(field: String, word: &str) -> Result<(), ManifestError> {
    let is_plain = |it: char| it.is_ascii_alphanumeric() || "._-".contains(it);
    if word.is_empty() || word.len() > LONGEST_WORD || !word.chars().all(is_plain) {
        let message = format!("must be 1 to {LONGEST_WORD} letters, digits, '.', '_' or '-'");
        return Err(invalid(field, message));
    }
    Ok(())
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

    const CLAUDE: &str = r#"
format = "markdown"
user = ".claude/agents"
user-variable = "CLAUDE_CONFIG_DIR"
project = [".claude/agents"]
id = "name"
first = "project"
keys = { name = "name", description = "description", tools = "tools", model = "model", colour = "color" }
colours = ["red", "blue"]
"#;

    fn parse(roles: &str) -> Result<AgentRolesContribution, ManifestError> {
        let text = format!("{HEAD}[contributes.agents.roles]\n{roles}");
        Manifest::parse(&text).map(|it| it.agents[0].roles.clone().unwrap())
    }

    /// The key that is wrong in `roles`, and why.
    fn refused(roles: &str) -> (String, String) {
        match parse(roles) {
            Err(ManifestError::Invalid { field, message }) => {
                let key = field.strip_prefix("contributes.agents[0].roles.");
                (key.unwrap_or(&field).to_owned(), message)
            }
            other => panic!("{roles}: {other:?}"),
        }
    }

    fn changed(from: &str, to: &str) -> String {
        assert!(CLAUDE.contains(from), "{from}");
        CLAUDE.replacen(from, to, 1)
    }

    #[test]
    fn the_roles_of_each_tool_can_be_said() {
        let claude = parse(CLAUDE).unwrap();
        assert_eq!(claude.format, AgentRoleFormat::Markdown);
        assert_eq!(claude.user.as_deref(), Some(".claude/agents"));
        let moved = AgentUserVariables::First("CLAUDE_CONFIG_DIR".into());
        assert_eq!(claude.user_variables, Some(moved));
        assert_eq!(claude.project, [".claude/agents"]);
        assert_eq!(claude.id, AgentRoleId::Name);
        assert_eq!(claude.first, AgentRoleOwner::Project);
        assert_eq!(claude.keys.colour.as_deref(), Some("color"));
        assert_eq!(claude.keys.instructions, None);
        let colours = AgentRoleColours::Names(vec!["red".into(), "blue".into()]);
        assert_eq!(claude.colours, Some(colours));
        // What is not said.
        assert!(claude.subfolders);
        let flat = format!("{CLAUDE}subfolders = false");
        assert!(!parse(&flat).unwrap().subfolders);
        assert_eq!((claude.endings, claude.new.len()), (vec![".md".into()], 0));

        let codex = parse(
            "format = 'toml'\nuser = '.codex/agents'\nid = 'name'\n\
             keys = { name = 'name', instructions = 'developer_instructions' }",
        )
        .unwrap();
        assert_eq!(
            (codex.endings, codex.project.len()),
            (vec![".toml".into()], 0)
        );
        assert_eq!(codex.first, AgentRoleOwner::Project);

        let opencode = parse(
            "format = 'markdown'\nuser = '.config/opencode/agents'\n\
             project = ['.opencode/agents', '.opencode/agent']\nid = 'name-or-path'\n\
             keys = { name = 'name', colour = 'color' }\ncolours = 'hex'\n\
             new = { mode = 'subagent' }",
        )
        .unwrap();
        assert_eq!(opencode.path_separator, "/");
        assert_eq!(opencode.colours, Some(AgentRoleColours::Hex));
        assert_eq!(opencode.new["mode"], "subagent");

        let copilot = parse(
            "format = 'markdown'\nproject = ['.github/agents']\nid = 'path'\n\
             path-separator = '--'\nendings = ['.agent.md', '.md']\nfirst = 'user'",
        )
        .unwrap();
        assert_eq!(copilot.endings, [".agent.md", ".md"]);
        assert_eq!((&*copilot.path_separator, copilot.user), ("--", None));
        assert_eq!(copilot.first, AgentRoleOwner::User);

        for (word, is) in [
            ("", None),
            ("empty-tools = 'all'", Some(AgentRoleEmptyTools::All)),
            ("empty-tools = 'none'", Some(AgentRoleEmptyTools::None)),
        ] {
            assert_eq!(parse(&format!("{CLAUDE}{word}")).unwrap().empty_tools, is);
        }

        // Not said, as before there was such a key.
        assert_eq!(claude.session_option, None);
        let longest = "x".repeat(60);
        for id in ["agent", "mode", "_acme.role-1", &longest] {
            let its = parse(&format!("{CLAUDE}session-option = '{id}'")).unwrap();
            assert_eq!(its.session_option.as_deref(), Some(id));
        }

        // Most have none.
        assert_eq!(Manifest::parse(HEAD).unwrap().agents[0].roles, None);
    }

    #[test]
    fn a_folder_is_a_path_of_plain_names_that_ends_in_agents() {
        for folder in [
            "x/agent",
            ".factory/droids",
            "Library/Application Support/x-1/agents",
            // It has nothing of ssh.
            ".ssh/agents",
        ] {
            assert!(
                parse(&changed(".claude/agents", folder)).is_ok(),
                "{folder}"
            );
        }
        let long = format!("{}/agents", "x".repeat(200));
        let cases = [
            ("", "one /"),
            ("agents", "in another one"),
            (".ssh", "in another one"),
            (".claude/Agents", "in another one"),
            ("droids", "in another one"),
            (".factory/notes", "agents or agent or droids, in another"),
            (".claude/agents/x", "in another one"),
            ("../../.ssh/agents", ".. for a name"),
            (".claude/../agents", ".. for a name"),
            ("./agents", ".. for a name"),
            (".claude/agents/..", ".. for a name"),
            // What Windows takes for the same.
            (".. /agents", ".. for a name"),
            ("x./agents", ".. for a name"),
            (" x/agents", ".. for a name"),
            ("/agents", "one /"),
            ("/etc/agents", "one /"),
            (".claude//agents", "one /"),
            (".claude/agents/", "one /"),
            ("~/.claude/agents", "U+007E"),
            ("~root/agents", "U+007E"),
            ("$HOME/agents", "U+0024"),
            ("C:/agents", "U+003A"),
            ("C:\\\\x\\\\agents", "U+003A"),
            (".claude\\\\agents", "U+005C"),
            (".claude/\\u0000/agents", "U+0000"),
            (".claude/a\\nb/agents", "U+000A"),
            (".claude/a\\u200Bb/agents", "U+200B"),
            (".claude/a\\u202Eb/agents", "U+202E"),
            // A letter of another alphabet that looks like an a.
            (".cl\\u0430ude/agents", "U+0430"),
            (&*long, "at most 200"),
        ];
        for (folder, why) in cases {
            let (key, message) = refused(&changed(
                "user = \".claude/agents\"",
                &format!("user = \"{folder}\""),
            ));
            assert_eq!(key, "user", "{folder}");
            assert!(message.contains(why), "{folder}: {message}");
            // It can be printed.
            assert!(message.chars().all(|it| !it.is_control() && !is_hidden(it)));
            let second = format!("project = [\"x/agents\", \"{folder}\"]");
            let (key, message) = refused(&changed("project = [\".claude/agents\"]", &second));
            assert_eq!(key, "project[1]", "{folder}");
            assert!(message.contains(why), "{folder}: {message}");
        }
    }

    #[test]
    fn what_is_wrong_in_the_roles_is_refused_with_its_key() {
        let project = "project = [\".claude/agents\"]";
        let user = "user = \".claude/agents\"\n";
        let variable = "user-variable = \"CLAUDE_CONFIG_DIR\"\n";
        let many: Vec<String> = (0..9).map(|it| format!("'x{it}/agents'")).collect();
        let many = format!("project = [{}]", many.join(", "));
        let id = "id = \"name\"\n";
        let with = |line: &str| changed(id, &format!("{id}{line}\n"));
        let colours = "colours = [\"red\", \"blue\"]";
        let long = "ñ".repeat(200);
        assert!(parse(&with(&format!("new = {{ mode = '{long}' }}"))).is_ok());
        let long = format!("new = {{ mode = '{long}x' }}");
        let new = |count: usize| {
            let keys: Vec<String> = (0..count).map(|it| format!("k{it} = 'x'")).collect();
            format!("new = {{ {} }}", keys.join(", "))
        };
        assert!(parse(&with(&new(20))).is_ok());
        let cases = [
            (with(&long), "new.mode"),
            (with(&new(21)), "new"),
            (changed(user, ""), "user-variable"),
            (
                changed(variable, "user-variable = 'A=B'\n"),
                "user-variable",
            ),
            (changed(variable, "user-variable = ''\n"), "user-variable"),
            (
                changed(project, "project = ['x/agents', 'x/agents']"),
                "project[1]",
            ),
            (changed(project, &many), "project"),
            (with("path-separator = ''"), "path-separator"),
            (with("path-separator = 'a'"), "path-separator"),
            (with("path-separator = \"\\u200B\""), "path-separator"),
            (with("endings = []"), "endings"),
            (with("endings = ['.md', '.md']"), "endings[1]"),
            (with("endings = ['.toml']"), "endings[0]"),
            (with("endings = ['.md', '']"), "endings[1]"),
            (with("endings = ['x.md']"), "endings[0]"),
            (with("endings = ['./../x.md']"), "endings[0]"),
            (changed("name = \"name\"", "name = \"\""), "keys.name"),
            (changed("name = \"name\", ", ""), "keys.name"),
            (changed("\"tools\"", "\"to\\u200Bols\""), "keys.tools"),
            (changed("\"tools\"", "\"model\""), "keys.model"),
            (
                changed("tools = \"tools\"", "instructions = \"prompt\""),
                "keys.instructions",
            ),
            (changed("\"markdown\"", "\"toml\""), "keys.instructions"),
            (changed(", colour = \"color\"", ""), "colours"),
            (
                changed("tools = \"tools\", ", "") + "empty-tools = 'all'",
                "empty-tools",
            ),
            (with("session-option = ''"), "session-option"),
            (with("session-option = ' '"), "session-option"),
            (with("session-option = 'my agent'"), "session-option"),
            (
                with(&format!("session-option = '{}'", "x".repeat(61))),
                "session-option",
            ),
            (with("session-option = \"agent\\u200B\""), "session-option"),
            (with("session-option = \"\\u202Eagent\""), "session-option"),
            (with("session-option = \"a\\ngent\""), "session-option"),
            // A letter of another alphabet that looks like an a.
            (with("session-option = \"\\u0430gent\""), "session-option"),
            (changed(colours, "colours = 'any'"), "colours"),
            (changed(colours, "colours = []"), "colours"),
            (changed(colours, "colours = ['red', ' ']"), "colours[1]"),
            (with("new = { model = 'x' }"), "new.model"),
            (with("new = { mode = \"a\\nb\" }"), "new.mode"),
            (with("new = { mode = \"a\\u202E\" }"), "new.mode"),
            (with("new = { 'a b' = 'x' }"), "new"),
        ];
        for (text, key) in cases {
            let (its, message) = refused(&text);
            assert_eq!(its, key, "{message}\n{text}");
        }
        let neither = "format = 'markdown'\nid = 'path'";
        assert_eq!(refused(neither).0, "user");
    }

    #[test]
    fn keys_and_words_the_table_does_not_have_are_refused_by_name() {
        for (text, word) in [
            (changed("user =", "home ="), "home"),
            (changed("user-variable", "user_variable"), "user_variable"),
            (changed("model = \"model\"", "icon = \"icon\""), "icon"),
            (changed("\"markdown\"", "\"yaml\""), "yaml"),
            (changed("id = \"name\"", "id = \"file\""), "file"),
            (changed("id = \"name\"\n", ""), "id"),
            (changed("format = \"markdown\"\n", ""), "format"),
            (changed("first = \"project\"", "first = \"both\""), "both"),
            (changed("[\"red\", \"blue\"]", "3"), "\"hex\""),
            (format!("{CLAUDE}empty-tools = 'some'"), "some"),
            (format!("{CLAUDE}session-option = ['agent']"), "a string"),
            // What an xmide does with a key that came after it.
            (format!("{CLAUDE}later = 'agent'"), "unknown field `later`"),
        ] {
            match parse(&text) {
                Err(ManifestError::Syntax(message)) => assert!(message.contains(word), "{message}"),
                other => panic!("{word}: {other:?}"),
            }
        }
    }
}
