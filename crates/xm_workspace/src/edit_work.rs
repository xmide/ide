//! What making a workspace edit does to the files of the window, as one request that runs
//! in the background: all of it, or none (`workspace_edit.rs`).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use xm_project::{Delete, FileFormat, FileTask, Files};

use crate::kept::is_kept;
use crate::local_history::Keeper;

/// Taking something from a place, if it is anywhere, to a place, if it is to be anywhere:
/// creating a file, renaming, or removing a file that was created.
pub(crate) type OwnedStep = (Option<PathBuf>, Option<PathBuf>);

/// A file to write.
pub(crate) struct Write {
    pub(crate) path: PathBuf,
    pub(crate) text: String,
    /// What it has now, to write back if the rest cannot be done.
    pub(crate) back: String,
    pub(crate) format: FileFormat,
}

/// The steps and the writes: the steps first, or with `writes_first` the writes. If one of
/// them cannot be done, those done are taken back.
pub(crate) fn carry(
    files: Arc<dyn Files>,
    keeper: Option<Keeper>,
    steps: Vec<OwnedStep>,
    writes: Vec<Write>,
    writes_first: bool,
) -> FileTask<Result<(), String>> {
    // The history of the files goes with them, before what is written where they are now is
    // kept. What is only held, to be put back, keeps the name it had.
    let renamed = move |keeper: Option<&Keeper>, steps: &[OwnedStep]| {
        let renames = steps.iter().filter_map(|(from, to)| {
            let renamed = from.as_deref().zip(to.as_deref());
            renamed.filter(|(from, to)| !is_kept(from) && !is_kept(to))
        });
        if let Some(keeper) = keeper {
            keeper.renamed(renames);
        }
    };
    Box::pin(async move {
        if writes_first {
            write_all(&files, keeper.as_ref(), &writes).await?;
            let taken = take_steps(&files, &steps).await;
            match &taken {
                Ok(()) => renamed(keeper.as_ref(), &steps),
                Err(_) => write_back(&files, &writes).await,
            }
            return taken;
        }
        take_steps(&files, &steps).await?;
        renamed(keeper.as_ref(), &steps);
        let written = write_all(&files, keeper.as_ref(), &writes).await;
        if written.is_err() {
            let back = steps
                .iter()
                .rev()
                .map(|(from, to)| (to.clone(), from.clone()));
            let back = back.collect::<Vec<_>>();
            if take_steps(&files, &back).await.is_ok() {
                renamed(keeper.as_ref(), &back);
            }
        }
        written
    })
}

/// Writes the files. If one cannot be written, those written are put back as they were.
async fn write_all(
    files: &Arc<dyn Files>,
    keeper: Option<&Keeper>,
    writes: &[Write],
) -> Result<(), String> {
    for (index, write) in writes.iter().enumerate() {
        let written = files.write_text(&write.path, &write.text, write.format);
        if let Err(error) = written.await {
            write_back(files, &writes[..index]).await;
            return Err(format!("{}: {error}", write.path.display()));
        }
        // Now, and not when all are written: the index tells of each as it changes.
        if let Some(keeper) = keeper {
            keeper.wrote(&write.path, &write.back, &write.text);
        }
    }
    Ok(())
}

async fn write_back(files: &Arc<dyn Files>, writes: &[Write]) {
    for write in writes {
        let back = files.write_text(&write.path, &write.back, write.format);
        let _ = back.await;
    }
}

/// Takes the steps, in order. If one cannot be taken, those taken are taken back.
async fn take_steps(files: &Arc<dyn Files>, steps: &[OwnedStep]) -> Result<(), String> {
    for (index, step) in steps.iter().enumerate() {
        if let Err(error) = take(files, step).await {
            for (from, to) in steps[..index].iter().rev() {
                let _ = take(files, &(to.clone(), from.clone())).await;
            }
            let (from, to) = step;
            let name = to.as_ref().or(from.as_ref());
            let name = name.map(|path| path.display().to_string());
            return Err(format!("{}: {error}", name.unwrap_or_default()));
        }
    }
    Ok(())
}

async fn take(files: &Arc<dyn Files>, (from, to): &OwnedStep) -> io::Result<()> {
    match (from, to) {
        (from, Some(to)) => {
            if let Some(folder) = to.parent() {
                make_folder(files, folder).await?;
            }
            match from {
                // Neither is ever over what is there.
                Some(from) => files.rename(from, to).await,
                None => files.create(to, false).await,
            }
        }
        (Some(from), None) => files.delete(from, Delete::ForGood).await,
        (None, None) => Ok(()),
    }
}

/// Makes the directory at `folder` if it is not there, and those it is in.
async fn make_folder(files: &Arc<dyn Files>, folder: &Path) -> io::Result<()> {
    let mut missing = Vec::new();
    for folder in folder.ancestors() {
        if files.real_path(folder).await.is_ok() {
            break;
        }
        missing.push(folder);
    }
    for folder in missing.into_iter().rev() {
        files.create(folder, true).await?;
    }
    Ok(())
}
