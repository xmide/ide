//! What the user has several of on this machine, each with a file of its own and its secrets in the
//! system's keychain: connectors (`agents_tab/connectors.rs`), for one. Here is what they have in
//! common, so that a secret goes the same way whatever it is of.
//!
//! One is removed with its secrets, and those go first. If the system does not take one away the file
//! stays, to try again.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use gpui::{App, AppContext as _, AsyncApp};

use crate::secrets::{SecretError, SecretOwner, Secrets};
use crate::shown_folder::{seen, shortened};

/// How wide the reason is at most why one cannot be used, and the names of its secrets: they are as
/// the file has them.
pub(crate) const LONGEST_REASON: usize = 600;

/// How long the system may take before it is said that it can be asking the user something.
pub(crate) const MOMENT: Duration = Duration::from_secs(1);

pub(crate) const ASKING: &str = "Waiting for the system's keychain. It may be asking you, in a window of its \
                      own.";

/// Where all of a kind are kept.
pub(crate) trait Store: Clone + Send + 'static {
    type One: Clone + PartialEq + Send + Sync + 'static;

    /// Those in the folder `sessions`.
    fn of(sessions: &Path) -> Self;

    fn file(&self, id: &str) -> PathBuf;

    /// Each with its id, and what it is or why its file cannot be used.
    fn all(&self) -> Vec<(String, Result<Self::One, String>)>;

    /// Takes the file of one away, unless it is not what it `was`.
    fn remove(&self, id: &str, was: &Result<Self::One, String>) -> Result<(), String>;

    /// Whose the secrets of the one with this id are.
    fn owner(id: &str) -> SecretOwner;

    /// The names of all that it can have in the keychain, as far as they are known.
    fn secrets(one: &Result<Self::One, String>) -> Vec<String>;

    /// Which secrets are still there, and why, for the user.
    fn not_deleted(left: Vec<(String, SecretError)>) -> String;

    /// That these are gone, though the file is there.
    fn are_gone(names: &[String]) -> String;

    /// Tells the pages that the files were changed from here.
    fn tell_changed(cx: &mut App);
}

static CHANGING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Had while one is saved or removed, by one window at a time: the keychain can take minutes, and
/// another save in between would say that its secrets are right when some are not yet.
pub(crate) struct Changing(String);

impl Changing {
    /// # Errors
    /// That another has it, for the user.
    pub fn of(id: &str) -> Result<Self, String> {
        let mut all = CHANGING.lock().unwrap_or_else(PoisonError::into_inner);
        match all.insert(id.to_owned()) {
            true => Ok(Self(id.to_owned())),
            false => Err("it is being saved or removed in another window".into()),
        }
    }
}

impl Drop for Changing {
    fn drop(&mut self) {
        let mut all = CHANGING.lock().unwrap_or_else(PoisonError::into_inner);
        all.remove(&self.0);
    }
}

pub(crate) fn in_words(names: &[String]) -> String {
    shortened(&seen(&names.join(", ")), LONGEST_REASON)
}

/// Takes away the secrets of one, and then its file. Neither if it is not what it `was`: there
/// could be a secret in it that nobody would know of any more. As the system can take long, that is
/// looked at again before the file goes.
pub(crate) async fn remove<S: Store>(
    kept: S,
    id: String,
    was: Result<S::One, String>,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    let _alone = Changing::of(&id).map_err(|why| format!("Not removed: {why}."))?;
    let (files, its, before) = (kept.clone(), id.clone(), was.clone());
    let is_another = cx.background_spawn(async move {
        let mut all = files.all().into_iter();
        all.any(|(id, now)| id == its && now != before)
    });
    if is_another.await {
        return Err("Not removed: it was changed meanwhile. Look at it again.".into());
    }
    let names = S::secrets(&was);
    if !names.is_empty() {
        let deleted = cx.update(|cx| Secrets::delete(&S::owner(&id), names.clone(), cx));
        let deleted = deleted.map_err(|_| String::new())?;
        deleted.await.map_err(S::not_deleted)?;
    }
    let removed = cx.background_spawn(async move { kept.remove(&id, &was) });
    let removed = removed.await;
    removed.map_err(|why| match names.is_empty() {
        true => format!("Not removed: {why}."),
        false => format!("Not removed: {why}. {}", S::are_gone(&names)),
    })
}
