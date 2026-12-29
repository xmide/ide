//! No test here or elsewhere uses the keychain of the system: [`Memory`] stands for it. So what
//! the real one does is not tried by any of them.

use std::cell::Cell;
use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::{Arc, Mutex};

use gpui::TestAppContext;

use super::*;

/// A keychain in memory that answers as GPUI does on macOS, with its texts.
#[derive(Clone, Default)]
pub(crate) struct Memory(Arc<Mutex<Kept>>);

#[derive(Default)]
struct Kept {
    entries: HashMap<String, Vec<u8>>,
    /// What the keychain says instead of doing anything with an entry that ends so.
    refuses: Option<(&'static str, &'static str)>,
    /// It does not answer about an entry that ends so, until the sender of this goes.
    ignores: Option<(&'static str, async_channel::Receiver<()>)>,
    /// What it was asked about, in order.
    asked: Vec<String>,
}

impl Memory {
    /// Sets one for the application of a test.
    pub(crate) fn set(cx: &mut TestAppContext) -> Self {
        let memory = Self::default();
        cx.update(|cx| cx.set_global(Secrets(Keychain::Memory(memory.clone()))));
        memory
    }

    fn act<T: Send + 'static>(
        &self,
        entry: String,
        cx: &App,
        act: impl FnOnce(&mut HashMap<String, Vec<u8>>, String) -> gpui::Result<T> + Send + 'static,
    ) -> Task<gpui::Result<T>> {
        let kept = self.0.clone();
        cx.background_spawn(async move {
            let ignored = {
                let mut kept = kept.lock().unwrap();
                kept.asked.push(entry.clone());
                kept.ignores.clone().filter(|it| entry.ends_with(it.0))
            };
            if let Some((_, until)) = ignored {
                let _ = until.recv().await;
            }
            let mut kept = kept.lock().unwrap();
            match kept.refuses {
                Some((end, text)) if entry.ends_with(end) => {
                    Err(std::io::Error::other(text).into())
                }
                _ => act(&mut kept.entries, entry),
            }
        })
    }

    pub(super) fn write(&self, entry: String, value: &[u8], cx: &App) -> Task<gpui::Result<()>> {
        let value = value.to_vec();
        self.act(entry, cx, |entries, entry| {
            entries.insert(entry, value);
            Ok(())
        })
    }

    pub(super) fn read(&self, entry: String, cx: &App) -> Task<gpui::Result<Option<Entry>>> {
        self.act(entry, cx, |entries, entry| {
            let value = entries.get(&entry).cloned();
            Ok(value.map(|value| (ACCOUNT.to_owned(), value)))
        })
    }

    pub(super) fn delete(&self, entry: String, cx: &App) -> Task<gpui::Result<()>> {
        self.act(entry, cx, |entries, entry| match entries.remove(&entry) {
            Some(_) => Ok(()),
            None => Err(std::io::Error::other("delete password failed: -25300").into()),
        })
    }

    pub(crate) fn entries(&self) -> Vec<String> {
        let mut entries: Vec<_> = self.0.lock().unwrap().entries.keys().cloned().collect();
        entries.sort();
        entries
    }

    pub(crate) fn refuse(&self, end: &'static str, text: &'static str) {
        self.0.lock().unwrap().refuses = Some((end, text));
    }

    /// Has it not answer about an entry that ends so, until what this gives is dropped.
    pub(crate) fn ignore(&self, end: &'static str) -> async_channel::Sender<()> {
        let (sender, until) = async_channel::bounded(1);
        self.0.lock().unwrap().ignores = Some((end, until));
        sender
    }

    pub(crate) fn asked(&self) -> Vec<String> {
        self.0.lock().unwrap().asked.clone()
    }

    /// What it was asked about since this was last called.
    pub(crate) fn take_asked(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap().asked)
    }
}

/// The account and the value.
type Entry = (String, Vec<u8>);

const VALUE: &str = "an-invented-token";

thread_local! {
    /// How many times [`wipe`] was called.
    pub(super) static WIPED: Cell<usize> = const { Cell::new(0) };
}

fn owner(id: &str) -> SecretOwner {
    let id = id.to_owned();
    let kind = "connector";
    SecretOwner { kind, id }
}

fn write(cx: &mut TestAppContext, id: &str, name: &str, value: &str) -> Result<(), SecretError> {
    let secret = Secret::new(value.to_owned());
    let written = cx.update(|cx| Secrets::write(&owner(id), name, secret, cx));
    cx.executor().block_test(written)
}

fn read(cx: &mut TestAppContext, id: &str, name: &str) -> Result<String, SecretError> {
    let read = cx.update(|cx| Secrets::read(&owner(id), name, cx));
    let read = cx.executor().block_test(read);
    read.map(|secret| secret.expose().to_owned())
}

fn delete(
    cx: &mut TestAppContext,
    id: &str,
    names: &[&str],
) -> Result<(), Vec<(String, SecretError)>> {
    let names = names.iter().map(|&it| it.to_owned()).collect();
    let deleted = cx.update(|cx| Secrets::delete(&owner(id), names, cx));
    cx.executor().block_test(deleted)
}

#[gpui::test]
fn a_secret_is_written_read_replaced_and_deleted(cx: &mut TestAppContext) {
    let memory = Memory::set(cx);
    assert_eq!(write(cx, "7f", "TOKEN", "old"), Ok(()));
    assert_eq!(write(cx, "7f", "TOKEN", VALUE), Ok(()));
    assert_eq!(read(cx, "7f", "TOKEN").as_deref(), Ok(VALUE));
    assert_eq!(memory.entries(), ["xmide://connector/7f/TOKEN"]);

    assert_eq!(delete(cx, "7f", &["TOKEN"]), Ok(()));
    assert_eq!(memory.entries(), [""; 0]);
    assert_eq!(read(cx, "7f", "TOKEN"), Err(SecretError::NotGiven));
}

#[gpui::test]
fn secrets_that_look_alike_are_not_mixed_up(cx: &mut TestAppContext) {
    let memory = Memory::set(cx);
    let all = [
        ("a/b", "c"),
        ("a", "b/c"),
        ("a%2Fb", "c"),
        ("a", "b c"),
        ("a", "b+c"),
        ("..", "c"),
    ];
    for (index, (id, name)) in all.into_iter().enumerate() {
        assert_eq!(write(cx, id, name, &index.to_string()), Ok(()));
    }
    assert_eq!(memory.entries().len(), all.len());
    for (index, (id, name)) in all.into_iter().enumerate() {
        assert_eq!(read(cx, id, name), Ok(index.to_string()));
    }
}

#[gpui::test]
fn nothing_is_done_while_the_window_waits(cx: &mut TestAppContext) {
    let memory = Memory::set(cx);
    let secret = Secret::new(VALUE.to_owned());
    let written = cx.update(|cx| Secrets::write(&owner("7f"), "TOKEN", secret, cx));
    assert_eq!(memory.entries(), [""; 0]);
    cx.run_until_parked();
    assert_eq!(memory.entries().len(), 1);
    drop(written);
}

#[gpui::test]
fn what_cannot_be_deleted_is_told_and_the_rest_goes(cx: &mut TestAppContext) {
    let memory = Memory::set(cx);
    for name in ["ONE", "TWO", "THREE"] {
        assert_eq!(write(cx, "7f", name, VALUE), Ok(()));
    }
    memory.refuse("/TWO", "delete password failed: -25308");
    let left = delete(cx, "7f", &["ONE", "TWO", "NEVER WRITTEN", "THREE"]);
    let two = ("TWO".to_owned(), SecretError::Locked);
    assert_eq!(left, Err(vec![two]));
    assert_eq!(memory.entries(), ["xmide://connector/7f/TWO"]);
}

#[gpui::test]
fn a_keychain_that_says_no_is_an_error_of_writing_and_reading(cx: &mut TestAppContext) {
    let memory = Memory::set(cx);
    memory.refuse("/TOKEN", "creating password failed: -25293");
    assert_eq!(write(cx, "7f", "TOKEN", VALUE), Err(SecretError::Refused));
    assert_eq!(read(cx, "7f", "TOKEN"), Err(SecretError::Refused));
}

#[gpui::test]
fn a_value_that_is_too_large_or_not_text_is_refused(cx: &mut TestAppContext) {
    let memory = Memory::set(cx);
    let largest = crate::platform::LARGEST_SECRET;
    let large = "x".repeat(largest + 1);
    assert_eq!(write(cx, "7f", "TOKEN", &large), Err(SecretError::TooLarge));
    assert_eq!(memory.entries(), [""; 0]);
    assert_eq!(write(cx, "7f", "TOKEN", &large[1..]), Ok(()));

    let entry = owner("7f").entry("TOKEN");
    memory
        .0
        .lock()
        .unwrap()
        .entries
        .insert(entry, vec![b'a', 0xff]);
    assert_eq!(read(cx, "7f", "TOKEN"), Err(SecretError::NotText));
}

#[test]
fn errors_of_every_system_are_understood_and_none_of_their_text_is_passed_on() {
    let other = |code: &str| SecretError::Other(Some(code.to_owned()));
    for (text, error) in [
        ("reading password failed: -128", SecretError::Refused),
        ("updating password failed: -25293", SecretError::Refused),
        ("creating password failed: -25308", SecretError::Locked),
        ("creating password failed: -25302", SecretError::TooLarge),
        ("creating password failed: -25307", other("-25307")),
        ("Element not found. (0x80070490)", SecretError::NotThere),
        ("Access is denied. (0x80070005)", other("0x80070005")),
        ("DBus error Prompt was dismissed", SecretError::Refused),
        (
            "DBus error service error org.freedesktop.Secret.Error.IsLocked: x",
            SecretError::Locked,
        ),
        (
            "DBus error zbus error unlocked an-invented-token",
            SecretError::Other(None),
        ),
        ("zbus error 0xan-invented-token", SecretError::Other(None)),
        ("", SecretError::Other(None)),
    ] {
        assert_eq!(SecretError::of_system(text), error, "{text}");
        assert!(!format!("{error} {error:?}").contains(VALUE));
    }
    let said = other("-25307").to_string();
    assert_eq!(
        said,
        "The system's keychain could not be used (error -25307)."
    );
}

/// What [`has`] says of a type without the trait.
trait Without {
    const HAS: bool = false;
}

impl<T> Without for T {}

/// Whether a type has a trait, asked without needing it to.
macro_rules! has {
    ($type:ty: $($bound:tt)+) => {{
        struct Asked<T>(PhantomData<T>);
        #[allow(dead_code)] // Not used by a type without the trait, which is the point.
        impl<T: $($bound)+> Asked<T> {
            const HAS: bool = true;
        }
        Asked::<$type>::HAS
    }};
}

#[test]
fn a_secret_cannot_be_shown_copied_or_saved() {
    assert!(has!(String: fmt::Debug) && has!(String: serde::Serialize));
    assert!(!has!(Secret: fmt::Debug));
    assert!(!has!(Secret: fmt::Display));
    assert!(!has!(Secret: serde::Serialize));
    assert!(!has!(Secret: Clone));
}

#[test]
fn the_memory_of_a_secret_is_overwritten() {
    let mut value = VALUE.to_owned();
    value.truncate(3);
    let wiped = wipe(value.into_bytes());
    assert!(wiped.len() >= VALUE.len() && wiped.iter().all(|&byte| byte == 0));
    let before = WIPED.get();
    drop(Secret::new(VALUE.to_owned()));
    assert_eq!(WIPED.get(), before + 1);
}

#[gpui::test]
fn without_a_keychain_all_that_is_asked_fails(cx: &mut TestAppContext) {
    let set = |it: &str| Keychain::unless_off(Some(it.into()));
    assert!(matches!(set("1"), Keychain::Off));
    assert!(matches!(set(""), Keychain::System));
    assert!(matches!(Keychain::unless_off(None), Keychain::System));
    cx.update(|cx| cx.set_global(Secrets(Keychain::Off)));
    let off = SecretError::Other(None);
    assert_eq!(write(cx, "7f", "TOKEN", VALUE), Err(off.clone()));
    assert_eq!(read(cx, "7f", "TOKEN"), Err(off.clone()));
    let left = vec![("TOKEN".to_owned(), off)];
    assert_eq!(delete(cx, "7f", &["TOKEN"]), Err(left));
}

#[gpui::test]
#[should_panic(expected = "a test never uses the keychain of the system")]
fn a_test_that_sets_the_keychain_of_the_system_fails(cx: &mut TestAppContext) {
    cx.update(Secrets::use_system);
}

#[gpui::test]
#[should_panic(expected = "only the application sets the keychain")]
fn a_test_that_sets_no_keychain_fails(cx: &mut TestAppContext) {
    let _ = read(cx, "7f", "TOKEN");
}
