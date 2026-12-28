//! What making a workspace edit does to the files of the window, as one request that runs
//! in the background: all of it, or none (`workspace_edit.rs`).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use xm_project::{Delete, FileFormat, FileTask, Files};

use crate::kept::{folder_of, is_kept, look_at, where_held};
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
/// them cannot be done, those done are taken back, and with why it is said what is held.
pub(crate) fn carry(
    files: Arc<dyn Files>,
    keeper: Option<Keeper>,
    steps: Vec<OwnedStep>,
    writes: Vec<Write>,
    writes_first: bool,
) -> FileTask<Result<(), String>> {
    Box::pin(async move {
        let request = do_all(files.clone(), keeper, steps.clone(), writes, writes_first);
        match request.await {
            Ok(()) => Ok(()),
            Err(why) => Err(why + &still_held(&files, &steps).await),
        }
    })
}

/// Which of the files that the `steps` hold, or put back, are held now that they failed, and
/// which are back all the same.
async fn still_held(files: &Arc<dyn Files>, steps: &[OwnedStep]) -> String {
    let mut held: Vec<(&Path, &Path, Option<bool>)> = Vec::new();
    let mut back = String::new();
    for (from, to) in steps {
        let (Some(from), Some(to)) = (from, to) else {
            continue;
        };
        let (its, place) = match is_kept(to) {
            true => (from, to),
            false => (to, from),
        };
        let Some(folder) = folder_of(place) else {
            continue;
        };
        // Asked no more once there is no answer: that takes long.
        let mut there = match held.last() {
            Some((.., None)) => None,
            _ => look_at(&**files, folder, place).await,
        };
        if there == Some(place == to) && files.real_path(its).await.is_ok() {
            back += &match place == to {
                false => format!(". But {} is back", its.display()),
                // Something else has its name by now; or it did not go, or not all of it, on
                // the way to another disk.
                true => {
                    let (its, place) = (its.display(), place.display());
                    format!(". What was {its}, or a part of it, is held at {place}")
                }
            };
            there = Some(false);
        }
        held.push((its, place, there));
    }
    back + &where_held(&held)
}

fn do_all(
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
            // Where it would be held says nothing to the user.
            let name = to.as_ref().filter(|to| !is_kept(to)).or(from.as_ref());
            let name = name.map(|path| path.display().to_string());
            return Err(format!("{}: {error}", name.unwrap_or_default()));
        }
    }
    Ok(())
}

async fn take(files: &Arc<dyn Files>, (from, to): &OwnedStep) -> io::Result<()> {
    match (from, to) {
        (from, Some(to)) => {
            if let Some(folder) = folder_of(to) {
                make_folder(files, folder.parent().unwrap_or(folder), true).await?;
                // Never one that is there: it would be somebody else's.
                files.create_private(folder).await?;
            } else if let Some(folder) = to.parent() {
                make_folder(files, folder, false).await?;
            }
            // Neither is ever over what is there.
            let Some(from) = from else {
                return files.create(to, false).await;
            };
            let moved = files.rename(from, to).await;
            // Nothing is held any more in the folder it left, or, if it did not get there, in
            // the one made for it. An error does not say that for sure: a move that got no
            // answer, or whose connection was lost, may have been done or still be. So the
            // folder goes only if it is empty. One that is gone stops a move that comes late.
            if let Some(folder) = folder_of(from) {
                let is_empty = files.delete_empty(folder).await.is_ok();
                // It was there, and left: it was done.
                return if is_empty { Ok(()) } else { moved };
            }
            if let (Err(_), Some(folder)) = (&moved, folder_of(to))
                && files.delete_empty(folder).await.is_err()
            {
                // It got there. Never over what is where it was.
                let _ = files.rename(to, from).await;
                let _ = files.delete_empty(folder).await;
            }
            moved
        }
        (Some(from), None) => files.delete(from, Delete::ForGood).await,
        (None, None) => Ok(()),
    }
}

/// Whether nobody said anything of what was asked for: each more that is asked takes as long.
fn is_no_answer(error: &io::Error) -> bool {
    use io::ErrorKind::{ConnectionAborted, TimedOut, WouldBlock};
    matches!(error.kind(), ConnectionAborted | TimedOut | WouldBlock)
}

/// Makes the directory at `folder` if it is not there, and those it is in: only for the user
/// if they are `private`.
async fn make_folder(files: &Arc<dyn Files>, folder: &Path, private: bool) -> io::Result<()> {
    let mut missing = Vec::new();
    for folder in folder.ancestors() {
        match files.real_path(folder).await {
            Ok(_) => break,
            // Nor would there be an answer for those it is in.
            Err(error) if is_no_answer(&error) => return Err(error),
            Err(_) => missing.push(folder),
        }
    }
    for folder in missing.into_iter().rev() {
        match private {
            true => files.create_private(folder).await?,
            false => files.create(folder, true).await?,
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(
    clippy::disallowed_methods,
    reason = "the files of a test are of this disk"
)]
mod tests {
    use std::fs;

    use futures::executor::block_on;
    use xm_project::{FileStamp, Listed, LocalFiles, OpenError};

    use super::*;
    use crate::kept::place_for;

    /// When a move is done that is said to have failed.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Done {
        AtOnce,
        /// Just before the folder made for it is deleted.
        Late,
        /// Just after.
        TooLate,
        /// Never, and nothing else is answered.
        Silent,
    }

    /// Files whose moves are done, and said not to be.
    struct Failing(Done, std::sync::Mutex<Vec<(PathBuf, PathBuf)>>);

    impl Files for Failing {
        fn rename(&self, from: &Path, to: &Path) -> FileTask<io::Result<()>> {
            match self.0 {
                Done::AtOnce => fs::rename(from, to).unwrap(),
                _ => self.1.lock().unwrap().push((from.into(), to.into())),
            }
            Box::pin(async { Err(io::Error::other("the connection was lost")) })
        }
        fn delete_empty(&self, path: &Path) -> FileTask<io::Result<()>> {
            let (when, late) = (self.0, std::mem::take(&mut *self.1.lock().unwrap()));
            let deleted = LocalFiles.delete_empty(path);
            Box::pin(async move {
                let move_now = || late.iter().map(|(from, to)| fs::rename(from, to).is_ok());
                if when == Done::Late {
                    assert!(move_now().all(|it| it));
                }
                let deleted = deleted.await;
                if when == Done::TooLate {
                    assert!(!move_now().any(|it| it));
                }
                deleted
            })
        }
        fn list(&self, path: &Path) -> FileTask<io::Result<Vec<Listed>>> {
            // As some servers do it.
            let listed = LocalFiles.list(path);
            Box::pin(async move {
                let mut listed = listed.await?;
                listed.retain(|it| !it.name.starts_with('.'));
                Ok(listed)
            })
        }
        fn real_path(&self, path: &Path) -> FileTask<io::Result<PathBuf>> {
            if self.0 == Done::Silent {
                self.1.lock().unwrap().push((path.into(), path.into()));
                return Box::pin(async { Err(io::ErrorKind::TimedOut.into()) });
            }
            LocalFiles.real_path(path)
        }
        fn read(&self, path: &Path, limit: u64) -> FileTask<Result<Vec<u8>, OpenError>> {
            LocalFiles.read(path, limit)
        }
        fn write(&self, path: &Path, bytes: Vec<u8>) -> FileTask<io::Result<()>> {
            LocalFiles.write(path, bytes)
        }
        fn stamp(&self, path: &Path) -> FileTask<Option<FileStamp>> {
            LocalFiles.stamp(path)
        }
        fn create(&self, path: &Path, directory: bool) -> FileTask<io::Result<()>> {
            LocalFiles.create(path, directory)
        }
        fn create_private(&self, path: &Path) -> FileTask<io::Result<()>> {
            LocalFiles.create_private(path)
        }
        fn delete(&self, path: &Path, how: Delete) -> FileTask<io::Result<()>> {
            LocalFiles.delete(path, how)
        }
        fn holding_folder(&self) -> PathBuf {
            LocalFiles.holding_folder()
        }
    }

    #[test]
    fn what_was_or_may_still_be_moved_is_not_deleted_with_its_folder() {
        let root = std::env::temp_dir().join(format!("xm-edit-late-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let file = root.join("a.txt");
        for done in [Done::AtOnce, Done::Late, Done::TooLate] {
            fs::write(&file, "text").unwrap();
            let place = root.join(xm_project::holding_name()).join("a.txt");
            let files: Arc<dyn Files> = Arc::new(Failing(done, Default::default()));
            let steps = vec![(Some(file.clone()), Some(place.clone()))];
            block_on(carry(files, None, steps, Vec::new(), false)).unwrap_err();
            // Where it was, whether it went and came back or never went.
            assert_eq!(fs::read_to_string(&file).unwrap(), "text", "{done:?}");
            assert!(!folder_of(&place).unwrap().exists(), "{done:?}");
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn what_is_held_is_found_though_it_is_not_listed() {
        let root = std::env::temp_dir().join(format!("xm-edit-dot-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let place = root.join(xm_project::holding_name()).join(".env");
        let folder = folder_of(&place).unwrap();
        fs::create_dir_all(folder).unwrap();
        fs::write(&place, "text").unwrap();
        let files: Arc<dyn Files> = Arc::new(Failing(Done::AtOnce, Default::default()));
        let said = block_on(still_held(
            &files,
            &[(Some(place.clone()), Some(root.join(".env")))],
        ));
        let expected = format!(" is held at {}", place.display());
        assert!(said.ends_with(&expected), "{said}");
        let to_see = crate::seen::ToSee {
            paths: vec![place.clone(), root.clone()],
            folders: vec![folder.to_path_buf()],
            texts: Vec::new(),
        };
        let seen = block_on(crate::seen::Seen::ask(&files, to_see));
        assert_eq!(seen.is_held(&place), Some(true));
        // What is not in such a folder is not held, though it is there.
        assert_eq!(seen.is_held(&root), None);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_machine_that_does_not_answer_is_not_asked_for_each_folder_above() {
        let files = Arc::new(Failing(Done::Silent, Default::default()));
        let asked: Arc<dyn Files> = files.clone();
        block_on(make_folder(&asked, Path::new("/a/b/c/d"), true)).unwrap_err();
        assert_eq!(files.1.lock().unwrap().len(), 1);
    }

    #[test]
    fn what_is_held_is_in_a_folder_made_for_it_which_goes_when_it_is_put_back() {
        let root = std::env::temp_dir().join(format!("xm-edit-work-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let file = root.join("a.txt");
        fs::write(&file, "text").unwrap();
        let files: Arc<dyn Files> = Arc::new(LocalFiles);
        let name = place_for(&LocalFiles, &file);
        // Under a folder that is not there yet either.
        let place = root
            .join("cache")
            .join(name.strip_prefix(std::env::temp_dir()).unwrap());
        let folder = folder_of(&place).unwrap();
        let step = |from: &Path, to: &Path| {
            let steps = vec![(Some(from.to_path_buf()), Some(to.to_path_buf()))];
            block_on(carry(files.clone(), None, steps, Vec::new(), false))
        };

        step(&file, &place).unwrap();
        assert!(place.is_file() && !file.exists());
        #[cfg(unix)]
        for folder in [folder, &root.join("cache")] {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(folder).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700, "{}", folder.display());
        }
        step(&place, &file).unwrap();
        assert!(file.is_file() && !folder.exists());
        // Nor is one left if there is nothing to hold.
        step(&root.join("nothing"), &place).unwrap_err();
        assert!(!folder.exists());

        // Somebody is there first: nothing is put in it, and what is said names the file.
        fs::create_dir(folder).unwrap();
        let said = step(&file, &place).unwrap_err();
        assert!(said.starts_with(&file.display().to_string()), "{said}");
        assert!(file.is_file() && !place.exists() && folder.exists());

        // A folder of the user with nearly such a name is not one of these.
        let own = root.join("xmide-kept-notes");
        fs::create_dir(&own).unwrap();
        fs::write(own.join("b.txt"), "").unwrap();
        fs::write(own.join("c.txt"), "").unwrap();
        step(&own.join("b.txt"), &root.join("b.txt")).unwrap();
        assert!(own.join("c.txt").is_file());
        fs::remove_dir_all(&root).unwrap();
    }
}
