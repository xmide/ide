//! The user's own run configurations: a file of the project, listed and run with what the
//! plugins find.
//!
//! The file is [`USER_RUN_FILE`] in the open folder, a list of `[[run]]` tables:
//!
//! ```toml
//! [[run]]
//! name = "Serve"            # what the panel shows; unique in the file
//! program = "cargo"         # a name in the PATH, or a path, from `cwd` if not absolute
//! args = ["run", "--release"]
//! cwd = "server"            # from the open folder; the open folder without it
//! env = { PORT = "8080" }
//! ```
//!
//! The workspace reads it with its run roots (see `run_configurations.rs`) and keeps what
//! it says as a root of the open folder, under an owner no plugin can have.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

use crate::RunConfiguration;

/// Where the user's run configurations are, from the open folder.
pub const USER_RUN_FILE: &str = ".xmide/run.toml";

/// Who the user's run configurations are of, among the providers. Not a plugin's id: those
/// have no capital letter.
pub const USER_RUN_OWNER: &str = "User";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    run: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    program: String,
    #[serde(default)]
    args: Vec<String>,
    cwd: Option<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
}

/// The configurations the text of a [`USER_RUN_FILE`] of `folder` describes, in its order.
///
/// # Errors
/// What is wrong with it, for the user: it is not TOML, has something unknown, or a
/// configuration without a name or a program.
pub fn parse_user_runs(text: &str, folder: &Path) -> Result<Vec<RunConfiguration>, String> {
    let file: File = toml::from_str(text).map_err(|error| error.message().to_string())?;
    let mut all = Vec::new();
    for (index, entry) in file.run.into_iter().enumerate() {
        let empty = [("name", &entry.name), ("program", &entry.program)];
        if let Some((field, _)) = empty.iter().find(|(_, value)| value.trim().is_empty()) {
            return Err(format!("run {}: '{field}' must not be empty", index + 1));
        }
        all.push(RunConfiguration {
            id: entry.name.clone(),
            label: entry.name,
            program: entry.program,
            args: entry.args,
            cwd: entry.cwd.map(|cwd| folder.join(cwd)),
            env: entry.env.into_iter().collect(),
        });
    }
    Ok(all)
}

/// What the file of `folder` says, if there is one.
pub(crate) fn read_user_runs(folder: &Path) -> Option<Result<Vec<RunConfiguration>, String>> {
    let text = std::fs::read_to_string(folder.join(USER_RUN_FILE)).ok()?;
    Some(parse_user_runs(&text, folder))
}
