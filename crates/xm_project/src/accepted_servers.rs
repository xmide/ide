//! The servers of tools that a file of a project names, as its `.mcp.json`, and that the user said yes
//! to: whoever wrote the file could have any program started. A file for each server of a folder, on
//! this machine, beside the folders that agents may work in (`trust.rs`). What else they said yes to
//! there, or were told of once, is kept so too, by a name of its own:
//!
//! ```toml
//! folder = "/work/site"
//! server = "github"
//! salt = "5d3c..."
//! accepted = "91ab..."
//! ```
//!
//! A yes is for exactly what the user saw, so `accepted` is a digest of all of it, and of when the
//! folder was created, as in `trust.rs`. What is in the file of the project is not written, as it can
//! have a token in it: the salt is so that nobody can look the digest up. One that somebody could make
//! again for another server would have that started, so it is not the hash that names the files.

use std::io;
use std::path::{Path, PathBuf};

use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

use crate::kept_files::{KeptFiles, text_of, writing};
use crate::session::path_hash;
use crate::trust::RealFolder;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    folder: PathBuf,
    server: String,
    salt: String,
    accepted: String,
}

/// Where they are written.
#[derive(Debug, Clone)]
pub struct AcceptedServers(KeptFiles);

impl AcceptedServers {
    /// Those written in the folder `sessions`.
    pub fn new(sessions: &Path) -> Self {
        Self(KeptFiles::new(sessions, "accepted-servers"))
    }

    /// Whether the user said yes to `server` in `folder` as it is now, which is all of `whole`. Not if
    /// that cannot be read.
    pub fn accepts(&self, folder: &RealFolder, server: &str, whole: &[&str]) -> bool {
        let Ok(its) = self.0.read::<Written>(&id(folder.path(), server)) else {
            return false;
        };
        let is_it = its.folder == folder.path() && its.server == server;
        let now = digest(&its.salt, folder, server, whole);
        is_it && now.is_some_and(|now| now == its.accepted)
    }

    /// Writes that the user said yes to it, in place of what they said yes to before. Whether it did:
    /// not for a folder that could not be told from another in its place.
    ///
    /// # Errors
    /// If it cannot be written.
    pub fn accept(&self, folder: &RealFolder, server: &str, whole: &[&str]) -> io::Result<bool> {
        let mut salt = [0; 16];
        let filled = SystemRandom::new().fill(&mut salt);
        filled.map_err(|_| io::Error::other("the system gives no random number"))?;
        let salt = in_letters(&salt);
        let Some(accepted) = digest(&salt, folder, server, whole) else {
            return Ok(false);
        };
        let text = text_of(&Written {
            folder: folder.path().into(),
            server: server.into(),
            salt,
            accepted,
        });
        let _alone = writing();
        let id = id(folder.path(), server);
        self.0.write(&id, &text.map_err(io::Error::other)?)?;
        Ok(true)
    }

    /// Nothing is accepted any more in the folder at `path`, nor in those inside it if they are to go
    /// too.
    ///
    /// # Errors
    /// Of the first that cannot be taken away. The others are.
    pub fn forget(&self, path: &Path, with_inside: bool) -> io::Result<()> {
        let _alone = writing();
        let all = self.0.all(|id| self.0.read::<Written>(id));
        let is_there = |it: &Path| it == path || with_inside && it.starts_with(path);
        // Of one that cannot be read nobody knows where it is of, and it accepts nothing.
        let gone = all
            .into_iter()
            .filter(|(_, its)| its.as_ref().is_ok_and(|its| is_there(&its.folder)));
        let gone: Vec<_> = gone.map(|(id, _)| self.0.remove(&id)).collect();
        gone.into_iter().collect()
    }
}

fn id(folder: &Path, server: &str) -> String {
    format!("{:016x}", path_hash(Some(server), folder))
}

/// `None` if it is not known when the folder was created.
fn digest(salt: &str, folder: &RealFolder, server: &str, whole: &[&str]) -> Option<String> {
    let created = folder.created()?.to_string();
    let key = hmac::Key::new(hmac::HMAC_SHA256, salt.as_bytes());
    let mut all = hmac::Context::with_key(&key);
    let path = folder.path().as_os_str().as_encoded_bytes();
    let whole = whole.iter().map(|it| it.as_bytes());
    for part in [created.as_bytes(), path, server.as_bytes()]
        .into_iter()
        .chain(whole)
    {
        // With how long it is, or the end of one could be the start of the next.
        all.update(&(part.len() as u64).to_le_bytes());
        all.update(part);
    }
    Some(in_letters(all.sign().as_ref()))
}

fn in_letters(bytes: &[u8]) -> String {
    bytes.iter().map(|it| format!("{it:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn a_yes_is_for_exactly_that_server_in_that_folder() {
        let all = std::env::temp_dir().join(format!("xm-accepted-{}", std::process::id()));
        let _ = fs::remove_dir_all(&all);
        fs::create_dir_all(all.join("work/in")).unwrap();
        let of = |path: &str| RealFolder::of(&all.join(path)).unwrap();
        let (work, inside) = (of("work"), of("work/in"));
        let kept = AcceptedServers::new(&all);
        let its = [
            "{\"command\": \"npx\", \"env\": {\"TOKEN\": \"hush\"}}",
            "/bin/npx",
        ];
        assert!(!kept.accepts(&work, "one", &its));
        assert_eq!(kept.accept(&work, "one", &its).ok(), Some(true));
        assert!(kept.accepts(&work, "one", &its));
        assert!(!kept.accepts(&work, "two", &its) && !kept.accepts(&inside, "one", &its));
        for other in [
            &["{\"command\": \"npx\"}", "/bin/npx"][..],
            &[its[0], "/other/npx"],
            &[its[0]],
            &[its[0], "/bin", "/npx"],
        ] {
            assert!(!kept.accepts(&work, "one", other), "{other:?}");
        }
        // Nothing of the server is in the file, and only the user can read it.
        let file = kept.0.file(&id(work.path(), "one"));
        let text = fs::read_to_string(&file).unwrap();
        assert!(!text.contains("hush") && !text.contains("npx"), "{text}");
        // A yes to another takes the place of the first.
        kept.accept(&work, "one", &["other"]).unwrap();
        assert!(kept.accepts(&work, "one", &["other"]) && !kept.accepts(&work, "one", &its));

        // One that is broken, or put where another is looked for, is no yes.
        kept.accept(&work, "one", &its).unwrap();
        let good = fs::read_to_string(&file).unwrap();
        for text in [
            "",
            &good.replace("one", "two"),
            &good.replace("salt", "sand"),
        ] {
            fs::write(&file, text).unwrap();
            assert!(!kept.accepts(&work, "one", &its), "{text}");
        }
        fs::write(&file, &good).unwrap();
        // Another folder in its place is not that one.
        fs::rename(all.join("work"), all.join("was")).unwrap();
        fs::create_dir_all(all.join("work/in")).unwrap();
        assert!(!kept.accepts(&of("work"), "one", &its));

        let (work, inside) = (of("work"), of("work/in"));
        let accept = || {
            for folder in [&work, &inside] {
                kept.accept(folder, "one", &its).unwrap();
            }
        };
        let accepted = || [&work, &inside].map(|it| kept.accepts(it, "one", &its));
        accept();
        kept.forget(work.path(), false).unwrap();
        assert_eq!(accepted(), [false, true]);
        accept();
        kept.forget(work.path(), true).unwrap();
        assert_eq!(accepted(), [false, false]);
        fs::remove_dir_all(&all).unwrap();
    }
}
