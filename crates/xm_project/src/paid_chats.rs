//! Which chats with coding agents were paid by a key of the user (`providers.rs`), so that one is not
//! opened again with another account before the user is asked: the agent then sends all that was said
//! in it there. A file for each, in the folder of the sessions:
//!
//! ```toml
//! chat = "0c1b..."
//! provider = "019b3f0c5a10-1f2e-0000"
//! address = "https://api.anthropic.com"
//! ```
//!
//! One that has no file was paid by the account that its agent has itself, as far as is known. They
//! are found by the agent's name for the chat, and not by the agent as well: two that the user has of
//! the same program list the same chats.

use std::path::Path;
use std::{fs, io};

use serde::{Deserialize, Serialize};

use crate::kept_files::{KeptFiles, text_of, writing};
use crate::session::path_hash;

/// Where what is said in a chat goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payer {
    /// The id of the provider.
    pub provider: String,
    /// The one that it had then: with another it is another service.
    pub address: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    chat: String,
    provider: String,
    address: String,
}

/// Where they are written.
#[derive(Debug, Clone)]
pub struct PaidChats(KeptFiles);

impl PaidChats {
    /// Those written in the folder `sessions`.
    pub fn new(sessions: &Path) -> Self {
        Self(KeptFiles::new(sessions, "paid-chats"))
    }

    fn id(chat: &str) -> String {
        format!("{:016x}", path_hash(None, Path::new(chat)))
    }

    /// By what `chat` was paid last. `None` if it was not by a key.
    ///
    /// # Errors
    /// Why that is not known, for the user.
    pub fn read(&self, chat: &str) -> Result<Option<Payer>, String> {
        let id = Self::id(chat);
        let file = self.0.file(&id);
        let is_missing = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
        if fs::symlink_metadata(&file).is_err_and(|error| is_missing(&error)) {
            return Ok(None);
        }
        let wrong = |why: String| format!("{} cannot be used: {why}", file.display());
        let its: Written = self.0.read(&id).map_err(wrong)?;
        if its.chat != chat {
            return Err(wrong("it is of another chat".into()));
        }
        Ok(Some(Payer {
            provider: its.provider,
            address: its.address,
        }))
    }

    /// Keeps that `chat` is paid by this from now on, or by the account of its agent.
    ///
    /// # Errors
    /// If that cannot be written. What is there is as it was then.
    pub fn write(&self, chat: &str, payer: Option<&Payer>) -> io::Result<()> {
        let _alone = writing();
        let id = Self::id(chat);
        let Some(payer) = payer else {
            return self.0.remove(&id);
        };
        let text = text_of(&Written {
            chat: chat.into(),
            provider: payer.provider.clone(),
            address: payer.address.clone(),
        });
        self.0.write(&id, &text.map_err(io::Error::other)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_is_paid_by_what_was_written_last_or_by_its_agent() {
        let folder = std::env::temp_dir().join(format!("xm-paid-chats-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir(&folder).unwrap();
        let chats = PaidChats::new(&folder);
        let payer = |provider: &str| Payer {
            provider: provider.into(),
            address: "https://a.example".into(),
        };
        assert_eq!(chats.read("a/b \" 1"), Ok(None));
        chats.write("a/b \" 1", None).unwrap();
        chats.write("a/b \" 1", Some(&payer("one"))).unwrap();
        chats.write("other", Some(&payer("two"))).unwrap();
        assert_eq!(chats.read("a/b \" 1"), Ok(Some(payer("one"))));
        chats.write("a/b \" 1", Some(&payer("three"))).unwrap();
        assert_eq!(chats.read("a/b \" 1"), Ok(Some(payer("three"))));
        chats.write("a/b \" 1", None).unwrap();
        assert_eq!(chats.read("a/b \" 1"), Ok(None));

        // One that cannot be read is not one that was not paid.
        let file = chats.0.file(&PaidChats::id("other"));
        let of_another = fs::read_to_string(&file).unwrap().replace("other", "next");
        for text in ["", "chat = 1", &of_another] {
            fs::write(&file, text).unwrap();
            let why = chats.read("other").unwrap_err();
            assert!(why.contains("cannot be used"), "{why}");
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}
