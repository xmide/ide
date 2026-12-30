//! Secrets of the user, as the token of a connector: kept only in the keychain of the system,
//! each as an entry of its own. A file of xmide has the name of a secret, never its value.
//!
//! Any program of the user can write that file, and so change where a secret goes. So what it was
//! saved for is kept with it in its entry, and it is given for nothing else: see [`SavedFor`].

use std::ffi::OsString;
use std::fmt;

use gpui::{App, AppContext as _, Global, Task};
use serde_json::Value;
use url::form_urlencoded::byte_serialize;

/// The account of every entry. One name for all: Linux makes a second entry of the same secret
/// for another account.
const ACCOUNT: &str = "xmide";

/// The value of a secret. It has no `Debug`, `Display`, `Serialize` or `Clone`, for it not to
/// come to a log, a file or an error by mistake.
///
/// Its memory is overwritten when it goes, as well as it can be done without `unsafe`. That does
/// not cover the copies that GPUI and the system make on the way to the keychain and back, nor
/// what [`Self::expose`] gives.
pub struct Secret(String);

impl Secret {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    /// The value itself, only for the place that sends it. Never for the screen, a log or a file.
    pub fn expose(&self) -> &str {
        &self.0
    }

    fn from_keychain(value: Vec<u8>) -> Result<Self, SecretError> {
        String::from_utf8(value).map(Self).map_err(|error| {
            wipe(error.into_bytes());
            SecretError::NotText
        })
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(std::mem::take(&mut self.0).into_bytes());
    }
}

/// Overwrites `value`, with what is left in its memory of a longer one.
fn wipe(mut value: Vec<u8>) -> Vec<u8> {
    value.fill(0);
    value.resize(value.capacity(), 0);
    #[cfg(test)]
    tests::WIPED.with(|it| it.set(it.get() + 1));
    // Looked at, or the compiler may leave out what nobody reads.
    std::hint::black_box(value)
}

/// Whose a secret is: the kind of thing, as `connector`, and which one. The id has to stay the
/// same when the user gives the thing another name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretOwner {
    pub kind: &'static str,
    pub id: String,
}

impl SecretOwner {
    /// What the entry of the secret `name` is found by. The parts are encoded, so that no two
    /// secrets have the same.
    fn entry(&self, name: &str) -> String {
        let [kind, id, name] = [self.kind, &self.id, name]
            .map(|part| byte_serialize(part.as_bytes()).collect::<String>());
        format!("xmide://{kind}/{id}/{name}")
    }
}

/// The first line of an entry, before what it was saved for. The secret is all that comes after that
/// line. The number is another once this is written in another way.
const VERSION: &str = "xmide 1 ";

/// What a secret was saved for, as the address that it goes to. It is no secret, and is in no error
/// either.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedFor(Value);

impl SavedFor {
    /// Two are the same if all that is in `what` is. To be made in the same way for ever, or the
    /// secrets there are have to be typed again.
    pub fn new(what: Value) -> Self {
        Self(what)
    }

    /// What the keychain is given.
    fn with(&self, secret: &Secret) -> Secret {
        // In one line: a line break in a text is written as two letters.
        let what = self.0.to_string();
        let parts = [VERSION, &what, "\n", secret.expose()];
        // Nothing of it stays in memory of before it grew.
        let mut whole = String::with_capacity(parts.iter().map(|it| it.len()).sum());
        whole.extend(parts);
        Secret(whole)
    }

    /// The secret in what the keychain gave, if it is for this.
    fn open(&self, whole: &Secret) -> Result<Secret, SecretError> {
        let its = whole.expose().strip_prefix(VERSION);
        let (what, secret) = its
            .and_then(|it| it.split_once('\n'))
            .ok_or(SecretError::ForNothing)?;
        // Not as text, in which the same can be in another order.
        match serde_json::from_str::<Value>(what) {
            Ok(what) if what == self.0 => Ok(Secret(secret.to_owned())),
            _ => Err(SecretError::ForAnother),
        }
    }
}

/// Why the keychain did not do what it was asked. Nothing of the value is in it, nor any text of
/// the system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecretError {
    /// There is none, for certain.
    NotThere,
    /// There is none, or the user did not allow it to be read: GPUI says the same for both. No reason
    /// to forget its name, or the secret stays in the keychain and nothing knows of it.
    NotGiven,
    Refused,
    Locked,
    NotText,
    /// It is there, but was not saved for what it is asked for now.
    ForAnother,
    /// Nothing says what it was saved for, as of an xmide from before or a later one.
    ForNothing,
    TooLarge,
    /// Something else, with the number that the system gives it, if any.
    Other(Option<String>),
}

impl SecretError {
    /// What the text of an error of GPUI means: it has the number of macOS or of Windows at its
    /// end, or the words of the keyring of Linux.
    fn of_system(error: impl fmt::Display) -> Self {
        let text = error.to_string();
        let end = text.rsplit(' ').next().unwrap_or_default();
        let code = end.trim_matches(['(', ')']);
        match code {
            "-25300" | "0x80070490" => Self::NotThere,
            "-128" | "-25293" | "0x800704C7" => Self::Refused,
            "-25308" | "-25315" | "-25320" => Self::Locked,
            "-25302" => Self::TooLarge,
            _ if text.contains("Prompt was dismissed") => Self::Refused,
            _ if text.contains("Secret.Error.IsLocked") => Self::Locked,
            _ => {
                let of_windows = code.strip_prefix("0x");
                let is_number = code.parse::<i32>().is_ok()
                    || of_windows.is_some_and(|it| u32::from_str_radix(it, 16).is_ok());
                Self::Other(is_number.then(|| code.to_owned()))
            }
        }
    }
}

impl fmt::Display for SecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotThere => "The secret is not in the system's keychain.",
            Self::NotGiven => {
                "The secret is not in the system's keychain, or xmide was not allowed to read it."
            }
            Self::Refused => "The system's keychain did not allow it.",
            Self::Locked => "The system's keychain is locked. Unlock it and try again.",
            Self::NotText => "What the system's keychain has for this secret is not text.",
            Self::ForAnother => {
                "The secret was saved for something else than what its file says now, as another \
                 address. If you did not change that, another program did. Look at where it goes in \
                 its form, and type it again there only if that is right."
            }
            Self::ForNothing => {
                "The secret was saved by another version of xmide, so it is not known where it may \
                 go. Type it again in its form to use it."
            }
            Self::TooLarge => "The secret is too large for the system's keychain.",
            Self::Other(None) => "The system's keychain could not be used.",
            Self::Other(Some(code)) => {
                return write!(f, "The system's keychain could not be used (error {code}).");
            }
        })
    }
}

impl std::error::Error for SecretError {}

/// Where secrets are kept. Only the application sets it, to the keychain of the system. Without
/// it every use panics, so no test of any crate comes to the keychain of a developer.
///
/// Nothing here waits: what is asked is done in the background. If its task is dropped it may be done
/// or not. Wait for one before asking the next for the same secret.
pub struct Secrets(Keychain);

enum Keychain {
    System,
    /// None: whatever is asked fails.
    Off,
    #[cfg(test)]
    Memory(tests::Memory),
}

impl Global for Secrets {}

/// Set to anything but nothing, xmide uses no keychain. For who tries xmide out: another home does not
/// keep it from the keychain of the user.
const OFF_VARIABLE: &str = "XMIDE_NO_KEYCHAIN";

impl Keychain {
    fn unless_off(variable: Option<OsString>) -> Self {
        match variable {
            Some(it) if !it.is_empty() => Self::Off,
            _ => Self::System,
        }
    }
}

fn is_off<T>() -> Task<gpui::Result<T>> {
    Task::ready(Err(std::io::Error::other("off").into()))
}

impl Secrets {
    /// Keeps secrets in the keychain of the system from now on. Nothing is asked of it yet.
    pub fn use_system(cx: &mut App) {
        if cfg!(test) {
            panic!("a test never uses the keychain of the system");
        }
        cx.set_global(Self(Keychain::unless_off(std::env::var_os(OFF_VARIABLE))));
    }

    fn keychain(cx: &App) -> &Keychain {
        let secrets = cx.try_global::<Self>();
        &secrets.expect("only the application sets the keychain").0
    }

    /// Keeps `secret` for this and nothing else, in the place of the one that `owner` had with this
    /// name.
    pub fn write(
        owner: &SecretOwner,
        name: &str,
        saved_for: &SavedFor,
        secret: Secret,
        cx: &App,
    ) -> Task<Result<(), SecretError>> {
        let (entry, whole) = (owner.entry(name), saved_for.with(&secret));
        let value = whole.expose().as_bytes();
        if value.len() > crate::platform::LARGEST_SECRET {
            return Task::ready(Err(SecretError::TooLarge));
        }
        let written = match Self::keychain(cx) {
            Keychain::System => cx.write_credentials(&entry, ACCOUNT, value),
            Keychain::Off => is_off(),
            #[cfg(test)]
            Keychain::Memory(memory) => memory.write(entry, value, cx),
        };
        cx.background_spawn(async move { written.await.map_err(SecretError::of_system) })
    }

    /// The secret `name` of `owner`, if it was saved for this. The system may ask the user first, so
    /// it can take long.
    pub fn read(
        owner: &SecretOwner,
        name: &str,
        saved_for: &SavedFor,
        cx: &App,
    ) -> Task<Result<Secret, SecretError>> {
        let (entry, saved_for) = (owner.entry(name), saved_for.clone());
        let read = match Self::keychain(cx) {
            Keychain::System => cx.read_credentials(&entry),
            Keychain::Off => is_off(),
            #[cfg(test)]
            Keychain::Memory(memory) => memory.read(entry, cx),
        };
        cx.background_spawn(async move {
            let read = read.await.map_err(SecretError::of_system)?;
            let (_, value) = read.ok_or(SecretError::NotGiven)?;
            saved_for.open(&Secret::from_keychain(value)?)
        })
    }

    /// Deletes the secrets `names` of `owner`, as when the owner is removed. One that is not there
    /// is deleted already. An error has those that stay, with why: the owner forgets the names only
    /// once this went well, as nothing else knows of them.
    pub fn delete(
        owner: &SecretOwner,
        names: Vec<String>,
        cx: &App,
    ) -> Task<Result<(), Vec<(String, SecretError)>>> {
        let deleted = names.into_iter().map(|name| {
            let entry = owner.entry(&name);
            let deleted = match Self::keychain(cx) {
                Keychain::System => cx.delete_credentials(&entry),
                Keychain::Off => is_off(),
                #[cfg(test)]
                Keychain::Memory(memory) => memory.delete(entry, cx),
            };
            (name, deleted)
        });
        let deleted: Vec<_> = deleted.collect();
        cx.background_spawn(async move {
            let mut left = Vec::new();
            for (name, deleted) in deleted {
                match deleted.await.map_err(SecretError::of_system) {
                    Ok(()) | Err(SecretError::NotThere) => {}
                    Err(error) => left.push((name, error)),
                }
            }
            if left.is_empty() { Ok(()) } else { Err(left) }
        })
    }
}

#[cfg(test)]
pub(crate) mod tests;
