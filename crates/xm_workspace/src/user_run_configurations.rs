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
//! build = { program = "cargo", args = ["build"] }   # run first; also with cwd and env
//! ```
//!
//! In the texts of the arguments, at any depth, `${root}` is the open folder.
//!
//! A `[[run]]` can also say what runs before it (see `run_before.rs`): other `[[run]]` of
//! the file, by their names, one after another, each when the one before ended well.
//!
//! ```toml
//! before = ["Build", "Migrate"]
//! ```
//!
//! What the configuration is run with need not be said again for the adapter, if its
//! debugger says how its adapter calls it (decision-56): the folder and the environment are
//! filled in where `arguments` leaves them out, and so are the program and its arguments
//! if `arguments` names no program. With `program = "cargo"` and the like, what is debugged
//! is another program than the one run: `arguments` names it, with its own arguments.
//!
//! After them, `[[compound]]` tables: what is started and stopped together (see
//! `run_compounds.rs`), each run by the name the panel shows.
//!
//! ```toml
//! [[compound]]
//! name = "Everything"       # unique among the compounds
//! runs = [
//!     "Serve",                           # of the open folder: the user's, or a plugin's
//!     { name = "Deal", root = "app" },   # of a project root, from the open folder
//! ]
//! ```
//!
//! The workspace reads it with its run roots (see `run_configurations.rs`) and keeps what
//! it says as a root of the open folder, under an owner no plugin can have.

use std::collections::BTreeMap;
use std::io;
use std::io::Write;
use std::ops::Range;
use std::path::Path;

use serde::Deserialize;

use crate::run_before::{RunBefore, circle_before};
use crate::run_compounds::member_root;
use crate::{BuildStep, CompoundMember, DebugStart, RunCompound, RunConfiguration, RunDebug};

/// Where the user's run configurations are, from the open folder.
pub const USER_RUN_FILE: &str = ".xmide/run.toml";

/// What a new file is written with: an example, all of it in comments, so that it adds
/// nothing until the user takes the marks away and makes it their own.
pub const USER_RUN_EXAMPLE: &str = r##"# Your own run configurations for this folder, listed in the Run and Debug panel
# with those the plugins find. Take the "# " away from the lines below and change them.

# [[run]]
# name = "Serve"                 # what the panel shows; unique in this file
# program = "cargo"              # a name in the PATH, or a path, from cwd if not absolute
# args = ["run", "--", "--port", "8080"]
# cwd = "server"                 # from this folder; this folder without it
# env = { LOG = "debug" }
#
# [run.debug]                    # with it, the configuration can also be debugged
# debugger = "lldb"              # the id of an installed debugger
# request = "launch"             # or "attach"
# arguments = { program = "${root}/server/target/debug/server", args = ["--port", "8080"] }
# build = { program = "cargo", args = ["build"], cwd = "server" }   # run first
"##;

/// Writes the file at `path` with `text`, and the folders it is in, if there is none.
#[allow(
    clippy::disallowed_methods,
    reason = "a settings file of the user, or the run file of a folder of this machine; the run file of another machine is written through its files"
)]
pub(crate) fn ensure_file(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let new = std::fs::File::options()
        .write(true)
        .create_new(true)
        .open(path);
    match new {
        Ok(mut file) => file.write_all(text.as_bytes()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

/// Who the user's run configurations are of, among the providers. Not a plugin's id: those
/// have no capital letter.
pub const USER_RUN_OWNER: &str = "User";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    run: Vec<Entry>,
    #[serde(default)]
    compound: Vec<CompoundEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompoundEntry {
    name: String,
    runs: Vec<MemberEntry>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum MemberEntry {
    Name(String),
    In { name: String, root: String },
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
    #[serde(default)]
    before: Vec<String>,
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
    build: Option<BuildEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BuildEntry {
    program: String,
    #[serde(default)]
    args: Vec<String>,
    cwd: Option<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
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

/// What a [`USER_RUN_FILE`] says: the configurations, the compounds, and what runs before
/// each configuration that names something.
pub type UserRuns = (Vec<RunConfiguration>, Vec<RunCompound>, Vec<RunBefore>);

/// The configurations the text of a [`USER_RUN_FILE`] of `folder` describes, in its order.
///
/// # Errors
/// What is wrong with it, for the user: it is not TOML, has something unknown, or a
/// configuration without a name or a program, or debugged with something that cannot be.
pub fn parse_user_runs(text: &str, folder: &Path) -> Result<Vec<RunConfiguration>, String> {
    parse_user_file(text, folder).map(|(runs, ..)| runs)
}

/// What the text of a [`USER_RUN_FILE`] of `folder` describes: the configurations and
/// the compounds, each in its order.
///
/// # Errors
/// As [`parse_user_runs`], or a compound without a name or with nothing to start.
pub fn parse_user_file(text: &str, folder: &Path) -> Result<UserRuns, String> {
    let file: File = toml::from_str(text).map_err(|error| error.message().to_string())?;
    let mut all = Vec::new();
    // What each names to run before it, with which entry it is.
    let mut before: Vec<(usize, RunBefore)> = Vec::new();
    for (index, mut entry) in file.run.into_iter().enumerate() {
        let names = std::mem::take(&mut entry.before);
        if !names.is_empty() {
            before.push((index, (entry.name.clone(), names)));
        }
        let empty = [("name", &entry.name), ("program", &entry.program)];
        if let Some((field, _)) = empty.iter().find(|(_, value)| value.trim().is_empty()) {
            return Err(format!("run {}: '{field}' must not be empty", index + 1));
        }
        let debug = match entry.debug {
            None => None,
            Some(debug) if debug.debugger.trim().is_empty() => {
                return Err(format!("run {}: 'debugger' must not be empty", index + 1));
            }
            Some(DebugEntry {
                build: Some(build), ..
            }) if build.program.trim().is_empty() => {
                return Err(format!(
                    "run {}: the 'program' of 'build' must not be empty",
                    index + 1
                ));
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
                    build: debug.build.map(|build| BuildStep {
                        program: build.program,
                        args: build.args,
                        cwd: build.cwd.map(|cwd| folder.join(cwd)),
                        env: build.env.into_iter().collect(),
                    }),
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
    // What runs before is of the file, and comes to an end.
    for (index, (_, names)) in &before {
        let is_one = |name: &&String| all.iter().any(|it: &RunConfiguration| it.label == **name);
        if let Some(name) = names.iter().find(|name| !is_one(name)) {
            let text = "which is not a [[run]] of this file";
            return Err(format!(
                "run {}: 'before' names \"{name}\", {text}",
                index + 1
            ));
        }
    }
    let before: Vec<RunBefore> = before.into_iter().map(|(_, it)| it).collect();
    if let Some(circle) = circle_before(&before) {
        let index = all.iter().position(|it| it.label == circle[0]);
        let (index, circle) = (index.map_or(1, |index| index + 1), circle.join(", "));
        return Err(format!(
            "run {index}: 'before' goes round in a circle: {circle}"
        ));
    }
    let mut compounds: Vec<RunCompound> = Vec::new();
    for (index, entry) in file.compound.into_iter().enumerate() {
        let wrong = match () {
            () if entry.name.trim().is_empty() => Some("'name' must not be empty"),
            () if entry.runs.is_empty() => Some("'runs' must not be empty"),
            () if compounds.iter().any(|it| it.name == entry.name) => Some("its name is taken"),
            () => None,
        };
        if let Some(wrong) = wrong {
            return Err(format!("compound {}: {wrong}", index + 1));
        }
        let member = |it: MemberEntry| match it {
            MemberEntry::Name(name) => (name, member_root(folder, None)),
            MemberEntry::In { name, root } => (name, member_root(folder, Some(&root))),
        };
        let members = entry.runs.into_iter().map(member);
        compounds.push(RunCompound {
            name: entry.name,
            members: members
                .map(|(name, root)| CompoundMember { root, name })
                .collect(),
        });
    }
    Ok((all, compounds, before))
}

/// What is wrong in `text`, the text of a [`USER_RUN_FILE`] of `folder`, and where: the
/// place the parser says, or the header of the entry that is refused. Nothing if it is
/// right.
pub(crate) fn user_file_problem(text: &str, folder: &Path) -> Option<(Range<usize>, String)> {
    if let Err(error) = toml::from_str::<File>(text) {
        let span = error.span().filter(|span| span.end <= text.len());
        return Some((span.unwrap_or(0..0), error.message().to_string()));
    }
    let message = parse_user_file(text, folder).err()?;
    // "run 2: ..." is about the second [[run]] of the file.
    let entry = message.split_once(':').and_then(|(entry, _)| {
        let (kind, number) = entry.split_once(' ')?;
        Some((format!("[[{kind}]]"), number.parse::<usize>().ok()?))
    });
    let mut at = 0;
    let lines = text.split_inclusive('\n').map(|line| {
        let start = at;
        at += line.len();
        (start, line)
    });
    let header = entry.and_then(|(header, number)| {
        let is_one = |(_, line): &(usize, &str)| line.trim_start().starts_with(&header);
        lines.filter(is_one).nth(number.checked_sub(1)?)
    });
    let range = header.map_or(0..0, |(start, line)| {
        let before = line.len() - line.trim_start().len();
        start + before..start + line.trim_end().len()
    });
    Some((range, message))
}

/// What the file of `folder` says, if there is one, or why it is not read: the folder may be of
/// somebody else, who can have put anything there.
#[allow(
    clippy::disallowed_methods,
    reason = "only for a folder of this machine; the run file of another is read through its files"
)]
pub(crate) fn read_user_runs(folder: &Path) -> Option<Result<UserRuns, String>> {
    match xm_project::read_whole(&folder.join(USER_RUN_FILE)) {
        Ok(text) => Some(parse_user_file(&text, folder)),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            None
        }
        Err(error) => Some(Err(error.to_string())),
    }
}
