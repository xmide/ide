//! What the files of the window said about the paths a workspace edit names: asked all at
//! once, in the background, so that the edit is then planned without asking again
//! (`workspace_edit.rs`).

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::future::join_all;
use xm_project::{FileTask, Files, Listed, TextFile};

use crate::kept::{folder_of, is_at};

/// What to ask about.
#[derive(Default)]
pub(crate) struct ToSee {
    /// Where each of these really is, if anything is there.
    pub(crate) paths: Vec<PathBuf>,
    /// What is in each of these, if it is a directory.
    pub(crate) folders: Vec<PathBuf>,
    /// The text of each of these.
    pub(crate) texts: Vec<PathBuf>,
}

/// The answers. A path that was not asked about is as one with nothing there.
#[derive(Default)]
pub(crate) struct Seen {
    real: HashMap<PathBuf, PathBuf>,
    inside: HashMap<PathBuf, io::Result<Vec<Listed>>>,
    texts: HashMap<PathBuf, Result<TextFile, String>>,
}

impl Seen {
    /// Asks the `files`, everything at once: on another machine each answer is a trip
    /// there and back.
    pub(crate) fn ask(files: &Arc<dyn Files>, mut to_see: ToSee) -> FileTask<Self> {
        for paths in [&mut to_see.paths, &mut to_see.folders, &mut to_see.texts] {
            paths.sort();
            paths.dedup();
        }
        let real = join_all(to_see.paths.iter().map(|path| files.real_path(path)));
        let inside = join_all(to_see.folders.iter().map(|path| files.list(path)));
        let texts = join_all(to_see.texts.iter().map(|path| files.read_text(path)));
        Box::pin(async move {
            let (real, inside, texts) = futures::join!(real, inside, texts);
            let real = to_see.paths.into_iter().zip(real);
            let inside = to_see.folders.into_iter().zip(inside);
            let texts = to_see.texts.into_iter().zip(texts);
            Self {
                real: real
                    .filter_map(|(path, real)| Some((path, real.ok()?)))
                    .collect(),
                inside: inside.collect(),
                texts: texts
                    .map(|(path, text)| (path, text.map_err(|error| error.to_string())))
                    .collect(),
            }
        })
    }

    /// Whether something is at `path`.
    pub(crate) fn is_there(&self, path: &Path) -> bool {
        self.real.contains_key(path) || self.is_held(path) == Some(true)
    }

    /// Why nobody could say what is held, if so: then nothing else is known either.
    pub(crate) fn silence(&self) -> Option<String> {
        let held = self.inside.iter().filter(|(path, _)| {
            let name = path.file_name().and_then(|name| name.to_str());
            name.is_some_and(xm_project::is_holding_name)
        });
        let mut failed = held.filter_map(|(_, listed)| listed.as_ref().err());
        let silent = failed.find(|error| error.kind() != io::ErrorKind::NotFound);
        silent.map(ToString::to_string)
    }

    /// Whether something is held at `place`: see [`is_at`]. Not every server lists all.
    pub(crate) fn is_held(&self, place: &Path) -> Option<bool> {
        let folder = folder_of(place)?;
        match self.real.contains_key(place) {
            true => Some(true),
            false => is_at(place, self.inside.get(folder)?),
        }
    }

    /// Where what is at `path` really is: links followed.
    pub(crate) fn real(&self, path: &Path) -> Option<PathBuf> {
        self.real.get(path).cloned()
    }

    /// Whether two paths are of the same file.
    pub(crate) fn same_file(&self, a: &Path, b: &Path) -> bool {
        a == b
            || self
                .real
                .get(a)
                .zip(self.real.get(b))
                .is_some_and(|(a, b)| a == b)
    }

    /// What is in the directory at `path`. `None` if it is not one.
    pub(crate) fn inside(&self, path: &Path) -> Option<&[Listed]> {
        self.inside.get(path)?.as_deref().ok()
    }

    /// The text of the file at `path`, or why it could not be read.
    pub(crate) fn text(&self, path: &Path) -> Result<&TextFile, String> {
        match self.texts.get(path) {
            Some(text) => text.as_ref().map_err(Clone::clone),
            None => Err("it was not read".into()),
        }
    }
}
