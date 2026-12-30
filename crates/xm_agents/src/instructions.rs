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

use std::collections::HashSet;
use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::role::place_of_user;

/// Where the instructions of an agent are, as its plugin says: paths with `/`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstructionRules {
    /// Whether of `user`, and of `project`, the agent reads only the first that is there. There is no
    /// fallback then.
    pub reads_first: bool,
    /// Those in the user's folder: the agent reads all that are there.
    pub user: Vec<String>,
    /// Those it reads if none of `user` is there.
    pub user_fallback: Vec<String>,
    /// The variable that has the folder of the first of `user`, if it is set. It moves those in that
    /// folder and no other.
    pub user_variable: Option<String>,
    /// Those in a project, read as `user`.
    pub project: Vec<String>,
    pub project_fallback: Vec<String>,
}

/// What was found in a look.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstructionList {
    /// The user's first. Also where the plugin names no files, as the agent may read some there all
    /// the same.
    pub places: Vec<InstructionPlace>,
}

/// The files of the user, or those of a root of the project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstructionPlace {
    /// `None` for those of the user.
    pub root: Option<PathBuf>,
    /// All that the plugin names, each once and also those that are not there; so with none it names
    /// none. Another agent may read the same one.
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
    /// A file of the project by its name, and by a link this one, that is not in it.
    Outside(PathBuf),
    /// Why it is not known, or is no file, for the user.
    Wrong(String),
}

/// Whether the agent takes a file, by the rule its plugin says and what is in the same place. What
/// is above the project is not looked at and can change it: with Claude a `CLAUDE.md` there keeps the
/// agent from an `AGENTS.md` that counts here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstructionRule {
    /// Also for one that is the same file as one before it that does, as where one is a link to the
    /// other: the agent reads it by that name.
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
        let user = InstructionPlace::new(None, rules, &rules.user, &rules.user_fallback, of_user);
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
            let (first, fallback) = (&rules.project, &rules.project_fallback);
            InstructionPlace::new(Some(root), rules, first, fallback, its)
        };
        Self {
            places: [user]
                .into_iter()
                .chain(roots.iter().map(of_root))
                .collect(),
        }
    }
}

impl InstructionPlace {
    fn new(
        root: Option<&PathBuf>,
        rules: &InstructionRules,
        first: &[String],
        fallback: &[String],
        look: impl Fn(&str) -> (InstructionState, PathBuf),
    ) -> Self {
        // Of each group all are read, if there is none of those before it.
        let groups: Vec<_> = match rules.reads_first {
            true => first.chunks(1).collect(),
            false => vec![first, fallback],
        };
        let mut files = Vec::new();
        for group in groups {
            let rule = rule_after(&files);
            let its = group.iter().map(|name| {
                let (state, path) = look(name);
                let is_file = matches!(state, InstructionState::File { .. });
                let rule = is_file.then(|| rule.clone());
                let mut file = InstructionFile { path, state, rule };
                let is_same =
                    |it: &&InstructionFile| it.real().is_some() && it.real() == file.real();
                if let Some(same) = files.iter().find(is_same) {
                    file.rule.clone_from(&same.rule);
                }
                file
            });
            let its: Vec<_> = its.collect();
            files.extend(its);
        }
        // A variable can have the folder where another of them stays: that is one file.
        let mut seen = HashSet::new();
        files.retain(|it: &InstructionFile| seen.insert(it.path.clone()));
        Self {
            root: root.cloned(),
            files,
        }
    }
}

/// The rule of a file that is read only if there is none of `files`.
fn rule_after(files: &[InstructionFile]) -> InstructionRule {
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
    with_text
        .map(InstructionRule::NotBeside)
        .or_else(|| any().map(InstructionRule::NotKnown))
        .unwrap_or(InstructionRule::Counts)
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
    match real.symlink_metadata() {
        Ok(about) if !about.is_file() => InstructionState::Wrong("is not a file".into()),
        Ok(_) if within.is_some_and(|it| !real.starts_with(it)) => InstructionState::Outside(real),
        Ok(about) => InstructionState::File {
            size: about.len(),
            real,
        },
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
