//! The files with instructions that an agent reads by itself, as `CLAUDE.md` or `AGENTS.md`: those
//! of the user and those in each root of the project (decision-145).
//!
//! It is looked at whether each is there and how long it is. Nothing is opened, so nothing in them
//! is known here, and it can be done in a folder that is not trusted. Only the names that the
//! plugin says are looked for: no folder is listed, however much is in it.
//!
//! An agent may read more: in the folders above the project and below it, what a file includes, and
//! what its own settings name. So of a file it can be said that it counts by the rule of the agent
//! ([`InstructionRule`]), and never that it was used.
//!
//! Nothing in the application looks for them yet: the page of the agent will (TASK-183.2).

use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::role::place_of_user;

/// Where the instructions of an agent are, as its plugin says: paths with `/`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstructionRules {
    /// Those in the user's folder: the agent reads all that are there.
    pub user: Vec<String>,
    /// Those it reads if none of `user` is there.
    pub user_fallback: Vec<String>,
    /// The variable that has the folder of the files of `user`, if it is set.
    pub user_variable: Option<String>,
    /// Those in a project, read as `user`.
    pub project: Vec<String>,
    pub project_fallback: Vec<String>,
}

/// What was found in a look.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstructionList {
    /// The user's first, if the agent has any there.
    pub places: Vec<InstructionPlace>,
}

/// The files of the user, or those of a root of the project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstructionPlace {
    /// `None` for those of the user.
    pub root: Option<PathBuf>,
    /// All that the plugin names, also those that are not there. Another agent may read the same
    /// one.
    pub files: Vec<InstructionFile>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstructionFile {
    /// As it is named, before links are followed.
    pub path: PathBuf,
    pub state: InstructionState,
    /// `None` if there is no file.
    pub rule: Option<InstructionRule>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstructionState {
    NotThere,
    /// There is a link of that name, and nothing where it leads.
    BrokenLink,
    File {
        /// In bytes.
        size: u64,
        /// Where it is without links. Two with the same one are one file.
        real: PathBuf,
    },
    /// Why it is not known, or is no file of that place, for the user.
    Wrong(String),
}

/// Whether the agent takes a file, by the rule its plugin says and what is in the same place. What
/// is above the project is not looked at and can change it: with Claude a `CLAUDE.md` there keeps the
/// agent from an `AGENTS.md` that counts here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstructionRule {
    /// Also for one of the fallback that is the same file as one that goes before it, as where one is
    /// a link to the other: the agent reads it by that name.
    Counts,
    /// Not while this one is there.
    NotBeside(PathBuf),
    /// This one goes before it, and is wrong or has nothing in it: agents differ in what they
    /// make of that. One with only spaces passes for one with text, as it is not read.
    NotKnown(PathBuf),
}

impl InstructionList {
    /// Looks for the files of the user, in `home` or where `variable` moves them, and for those in
    /// the `roots` of the project. `variable` is the value of [`InstructionRules::user_variable`] in
    /// the environment of the agent, or why that is not known. It waits for the disk: never on the
    /// UI thread.
    pub fn look(
        rules: &InstructionRules,
        home: Option<&Path>,
        variable: Result<Option<OsString>, String>,
        roots: &[PathBuf],
    ) -> Self {
        let folder = |file: &str| Path::new(file).parent().map(Path::to_path_buf);
        let moved = rules.user.first().and_then(|it| folder(it));
        let of_user = |file: &str| {
            let name = rules.user_variable.as_deref();
            // One in another folder, as that of another agent, stays where it is.
            let name = name.filter(|_| folder(file) == moved);
            let variable = name.map_or(Ok(None), |_| variable.clone());
            let path = variable
                .map_err(|why| (file.into(), why))
                .and_then(|its| place_of_user(file, home, name.zip(its)));
            match path {
                Ok(path) => (look_at(&path, None), path),
                Err((path, why)) => (InstructionState::Wrong(why), path),
            }
        };
        let user = (!rules.user.is_empty())
            .then(|| InstructionPlace::new(None, &rules.user, &rules.user_fallback, of_user));
        let of_root = |root: &PathBuf| {
            let real = root.canonicalize();
            let its = |file: &str| {
                let path = root.join(file);
                let state = match &real {
                    Ok(real) => look_at(&path, Some(real)),
                    Err(error) => without(error),
                };
                (state, path)
            };
            InstructionPlace::new(Some(root), &rules.project, &rules.project_fallback, its)
        };
        let roots = roots.iter().filter(|_| !rules.project.is_empty());
        Self {
            places: user.into_iter().chain(roots.map(of_root)).collect(),
        }
    }
}

impl InstructionPlace {
    fn new(
        root: Option<&PathBuf>,
        first: &[String],
        fallback: &[String],
        look: impl Fn(&str) -> (InstructionState, PathBuf),
    ) -> Self {
        let file = |name: &String, rule: &InstructionRule| {
            let (state, path) = look(name);
            let is_file = matches!(state, InstructionState::File { .. });
            let rule = is_file.then(|| rule.clone());
            InstructionFile { path, state, rule }
        };
        let first = first.iter().map(|it| file(it, &InstructionRule::Counts));
        let mut files: Vec<_> = first.collect();
        let find = |is_it: fn(&InstructionState) -> bool| {
            let its = files.iter().find(|it| is_it(&it.state));
            its.map(|it| it.path.clone())
        };
        let with_text = find(|it| matches!(it, InstructionState::File { size: 1.., .. }));
        let any = || {
            find(|it| {
                !matches!(
                    it,
                    InstructionState::NotThere | InstructionState::BrokenLink
                )
            })
        };
        let rule = with_text
            .map(InstructionRule::NotBeside)
            .or_else(|| any().map(InstructionRule::NotKnown))
            .unwrap_or(InstructionRule::Counts);
        let others = fallback.iter().map(|it| {
            let mut other = file(it, &rule);
            let is_same = |it: &InstructionFile| it.real().is_some() && it.real() == other.real();
            if files.iter().any(is_same) {
                other.rule = Some(InstructionRule::Counts);
            }
            other
        });
        let others: Vec<_> = others.collect();
        files.extend(others);
        Self {
            root: root.cloned(),
            files,
        }
    }
}

impl InstructionFile {
    fn real(&self) -> Option<&Path> {
        match &self.state {
            InstructionState::File { real, .. } => Some(real),
            _ => None,
        }
    }
}

/// What is at `path`, which has to be in the real folder `within`, if there is one.
fn look_at(path: &Path, within: Option<&Path>) -> InstructionState {
    if let Err(error) = path.symlink_metadata() {
        return without(&error);
    }
    let real = match path.canonicalize() {
        Ok(real) => real,
        Err(error) if error.kind() == ErrorKind::NotFound => return InstructionState::BrokenLink,
        Err(error) => return InstructionState::Wrong(cannot(&error)),
    };
    if within.is_some_and(|it| !real.starts_with(it)) {
        return InstructionState::Wrong("is a link that leads out of the project".into());
    }
    match real.symlink_metadata() {
        Ok(about) if about.is_file() => InstructionState::File {
            size: about.len(),
            real,
        },
        Ok(_) => InstructionState::Wrong("is not a file".into()),
        Err(error) => without(&error),
    }
}

/// What is said where nothing was found.
fn without(error: &std::io::Error) -> InstructionState {
    match error.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => InstructionState::NotThere,
        _ => InstructionState::Wrong(cannot(error)),
    }
}

fn cannot(error: &std::io::Error) -> String {
    format!("cannot be looked at: {error}")
}
