//! Commands that the files of a project name and an agent runs by itself, as the hooks in the settings
//! of Claude Code (decision-161). Where they are is said by the plugin of the agent (`project-commands` in
//! its manifest).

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
