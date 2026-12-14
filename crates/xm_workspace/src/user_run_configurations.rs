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
//!
//! [run.debug]               # with it, the configuration can also be debugged
//! debugger = "lldb"         # the id of an installed debugger
//! request = "launch"        # or "attach"; launch without it
//! arguments = { program = "${root}/target/debug/server" }   # for the debug adapter
//! ```
//!
//! In the texts of the arguments, at any depth, `${root}` is the open folder.
//!
//! The workspace reads it with its run roots (see `run_configurations.rs`) and keeps what
//! it says as a root of the open folder, under an owner no plugin can have.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

use crate::{DebugStart, RunConfiguration, RunDebug};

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
    debug: Option<DebugEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DebugEntry {
    debugger: String,
    #[serde(default)]
    request: Request,
    #[serde(default)]
    arguments: toml::Table,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "lowercase")]
enum Request {
    #[default]
    Launch,
    Attach,
}

/// An argument for a debug adapter, as JSON, with `${root}` in its texts replaced.
fn argument(value: toml::Value, root: &str) -> Result<serde_json::Value, String> {
    use serde_json::Value;
    Ok(match value {
        toml::Value::String(text) => Value::String(text.replace("${root}", root)),
        toml::Value::Integer(number) => number.into(),
        toml::Value::Float(number) => number.into(),
        toml::Value::Boolean(it) => it.into(),
        toml::Value::Datetime(_) => return Err("a date cannot be an argument".to_string()),
        toml::Value::Array(all) => {
            let all = all.into_iter().map(|it| argument(it, root));
            Value::Array(all.collect::<Result<_, _>>()?)
        }
        toml::Value::Table(all) => {
            let all = all.into_iter();
            let all = all.map(|(name, it)| Ok((name, argument(it, root)?)));
            Value::Object(all.collect::<Result<_, String>>()?)
        }
    })
}

/// The configurations the text of a [`USER_RUN_FILE`] of `folder` describes, in its order.
///
/// # Errors
/// What is wrong with it, for the user: it is not TOML, has something unknown, or a
/// configuration without a name or a program, or debugged with something that cannot be.
pub fn parse_user_runs(text: &str, folder: &Path) -> Result<Vec<RunConfiguration>, String> {
    let file: File = toml::from_str(text).map_err(|error| error.message().to_string())?;
    let mut all = Vec::new();
    for (index, entry) in file.run.into_iter().enumerate() {
        let empty = [("name", &entry.name), ("program", &entry.program)];
        if let Some((field, _)) = empty.iter().find(|(_, value)| value.trim().is_empty()) {
            return Err(format!("run {}: '{field}' must not be empty", index + 1));
        }
        let debug = match entry.debug {
            None => None,
            Some(debug) if debug.debugger.trim().is_empty() => {
                return Err(format!("run {}: 'debugger' must not be empty", index + 1));
            }
            Some(debug) => {
                let arguments = toml::Value::Table(debug.arguments);
                let arguments = argument(arguments, &folder.to_string_lossy());
                Some(RunDebug {
                    debugger: debug.debugger,
                    start: match debug.request {
                        Request::Launch => DebugStart::Launch,
                        Request::Attach => DebugStart::Attach,
                    },
                    arguments: arguments.map_err(|error| format!("run {}: {error}", index + 1))?,
                })
            }
        };
        all.push(RunConfiguration {
            id: entry.name.clone(),
            label: entry.name,
            program: entry.program,
            args: entry.args,
            cwd: entry.cwd.map(|cwd| folder.join(cwd)),
            env: entry.env.into_iter().collect(),
            debug,
        });
    }
    Ok(all)
}

/// What the file of `folder` says, if there is one.
pub(crate) fn read_user_runs(folder: &Path) -> Option<Result<Vec<RunConfiguration>, String>> {
    let text = std::fs::read_to_string(folder.join(USER_RUN_FILE)).ok()?;
    Some(parse_user_runs(&text, folder))
}
