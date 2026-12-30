//! What the user has several of on this machine, each with a file of its own and its secrets in the
//! system's keychain: connectors (`agents_tab/connectors.rs`), for one. Here is what they have in
//! common, so that a secret goes the same way whatever it is of.
//!
//! Its file is all that knows the names of its secrets, so it has each before the keychain has it, and
//! until it is gone from there. One is removed with its secrets, and those go first. If the system does
//! not take one away the file stays, to try again.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use gpui::{App, AppContext as _, AsyncApp};

use crate::secrets::{SavedFor, Secret, SecretError, SecretOwner, Secrets};
use crate::shown_folder::{seen, shortened};

/// How wide the reason is at most why one cannot be used, and the names of its secrets: they are as
/// the file has them.
pub(crate) const LONGEST_REASON: usize = 600;

/// How long the system may take before it is said that it can be asking the user something.
pub(crate) const MOMENT: Duration = Duration::from_secs(1);

pub(crate) const ASKING: &str = "Waiting for the system's keychain. It may be asking you, in a window of its \
                      own.";

/// One as it is kept, by its id.
pub(crate) type Kept<S> = (String, <S as Store>::One);

/// Why one is not kept, and what is in its file now if that is another.
pub(crate) type NotKept<S> = (String, Option<Box<Kept<S>>>);

/// What is to be kept, with those of its secrets that were typed, each with its name.
pub(crate) type Made<S> = (<S as Store>::One, Vec<(String, Secret)>);

/// Where all of a kind are kept.
pub(crate) trait Store: Clone + Send + 'static {
    type One: Clone + PartialEq + Send + Sync + 'static;
    /// What the user reads for one.
    const CALLED: &'static str;

    /// Those in the folder `sessions`.
    fn of(sessions: &Path) -> Self;

    fn file(&self, id: &str) -> PathBuf;

    /// Each with its id, and what it is or why its file cannot be used.
    fn all(&self) -> Vec<(String, Result<Self::One, String>)>;

    /// Keeps one more, and gives its id.
    fn add(&self, one: &Self::One) -> Result<String, String>;

    /// Writes what the user made of one, unless it is not what it `was` any more.
    fn write(&self, id: &str, was: &Self::One, one: &Self::One) -> Result<(), String>;

    /// Takes the file of one away, unless it is not what it `was`.
    fn remove(&self, id: &str, was: &Result<Self::One, String>) -> Result<(), String>;

    /// Whose the secrets of the one with this id are.
    fn owner(id: &str) -> SecretOwner;

    /// The names of all that it can have in the keychain, as far as they are known.
    fn secrets(one: &Result<Self::One, String>) -> Vec<String>;

    /// What the secrets of `one` are given for, and for nothing else.
    fn saved_for(one: &Self::One) -> SavedFor;

    /// What the user reads for the secret with this name.
    fn call(name: &str) -> String {
        name.to_owned()
    }

    /// What `one` is while these secrets are `changed`: no agent is given it, or one that starts then
    /// would send a secret of now where the one of before went. It has the names of all that can be
    /// in the keychain, also of those that it `was` to have, so that it can be saved again or removed
    /// whatever happens.
    fn held(one: Self::One, was: Option<&Self::One>, changed: Vec<String>) -> Self::One;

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

async fn write<S: Store>(
    files: &S,
    was: Option<Kept<S>>,
    now: S::One,
    cx: &AsyncApp,
) -> Result<Kept<S>, String> {
    let files = files.clone();
    let written = cx.background_spawn(async move {
        let id = match was {
            None => files.add(&now)?,
            Some((id, was)) => files.write(&id, &was, &now).map(|()| id)?,
        };
        Ok((id, now))
    });
    written.await
}

/// The secrets of what `was` that stay in `one` and were not typed, though they were saved for
/// something else, as an address that the user changed: they go along, as the form says.
///
/// # Errors
/// Why one cannot, as when it was not saved for what the file had.
async fn going_along<S: Store>(
    (id, was): &Kept<S>,
    one: &S::One,
    typed: &[(String, Secret)],
    cx: &AsyncApp,
) -> Result<Vec<(String, Secret)>, String> {
    let (its, mut all) = (S::saved_for(was), Vec::new());
    if its == S::saved_for(one) {
        return Ok(all);
    }
    let mut names = S::secrets(&Ok(was.clone()));
    let now = S::secrets(&Ok(one.clone()));
    names.retain(|name| now.contains(name) && typed.iter().all(|it| it.0 != *name));
    for name in names {
        let read = cx.update(|cx| Secrets::read(&S::owner(id), &name, &its, cx));
        let read = read.map_err(|_| "xmide is quitting".to_owned())?.await;
        let secret = read.map_err(|why| {
            format!(
                "{} cannot be kept for the new address. {why}",
                S::call(&name)
            )
        })?;
        all.push((name, secret));
    }
    Ok(all)
}

/// Keeps `one` with the secrets that were `typed`, and takes those out of the keychain that it
/// had and has not now.
///
/// # Errors
/// Why it is not done, and what is in the file now if that is not what `was`.
pub(crate) async fn keep<S: Store>(
    files: S,
    was: Option<Kept<S>>,
    one: S::One,
    mut typed: Vec<(String, Secret)>,
    cx: &AsyncApp,
) -> Result<Kept<S>, NotKept<S>> {
    let names = S::secrets(&Ok(one.clone()));
    let before = was.as_ref().map(|it| S::secrets(&Ok(it.1.clone())));
    let mut gone = before.unwrap_or_default();
    gone.retain(|it| !names.contains(it));
    let not_written = |why| (why, None);
    let alone = was.as_ref().map(|it| Changing::of(&it.0)).transpose();
    let alone = alone.map_err(not_written)?;
    if let Some(was) = &was {
        let along = going_along::<S>(was, &one, &typed, cx).await;
        typed.extend(along.map_err(not_written)?);
    }
    if typed.is_empty() && gone.is_empty() {
        return write(&files, was, one, cx).await.map_err(not_written);
    }
    let changed = typed.iter().map(|it| &it.0).chain(&gone).cloned().collect();
    let between = S::held(one.clone(), was.as_ref().map(|it| &it.1), changed);
    let between = write(&files, was.clone(), between, cx)
        .await
        .map_err(not_written)?;
    // A new one has its id only now.
    let _alone = alone.or_else(|| Changing::of(&between.0).ok());
    let owner = S::owner(&between.0);
    let is_quitting = |_| {
        (
            "xmide is quitting".to_owned(),
            Some(Box::new(between.clone())),
        )
    };
    let saved_for = S::saved_for(&one);
    let (mut is_changed, mut not_done) = (false, None);
    for (name, secret) in typed {
        let written = cx.update(|cx| Secrets::write(&owner, &name, &saved_for, secret, cx));
        if let Err(why) = written.map_err(is_quitting)?.await {
            not_done = Some(format!("{} was not kept. {why}", S::call(&name)));
            break;
        }
        is_changed = true;
    }
    if not_done.is_none() && !gone.is_empty() {
        let count = gone.len();
        let deleted = cx.update(|cx| Secrets::delete(&owner, gone, cx));
        let deleted = deleted.map_err(is_quitting)?.await;
        is_changed |= deleted.as_ref().err().is_none_or(|left| left.len() < count);
        if let Err(left) = deleted {
            let left = left
                .iter()
                .map(|(name, why)| format!("{} was not taken away. {why}", S::call(name)));
            not_done = Some(left.collect::<Vec<_>>().join(" "));
        }
    }
    let why = match not_done {
        Some(why) => why,
        None => match write(&files, Some(between.clone()), one, cx).await {
            Ok(kept) => return Ok(kept),
            Err(why) => format!("{why}."),
        },
    };
    // Nothing is another in the keychain, so the file can be what it was.
    if !is_changed {
        let (between, files) = (between.clone(), files.clone());
        let back = match was {
            Some((_, was)) => write(&files, Some(between), was, cx).await.map(|_| ()),
            None => {
                let remove = async move { files.remove(&between.0, &Ok(between.1)) };
                cx.background_spawn(remove).await
            }
        };
        if back.is_ok() {
            return Err((why, None));
        }
    }
    let why = format!(
        "{why} No agent is given this {} until you save it again",
        S::CALLED
    );
    Err((why, Some(Box::new(between))))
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
