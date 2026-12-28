//! Files changed on disk that a server wants to hear of (`workspace/didChangeWatchedFiles`).
//!
//! A server says which while it runs, with `client/registerCapability`, and takes it back
//! with `client/unregisterCapability`. [`FileWatchers`] is what one server asked for.

use std::path::{Path, PathBuf};

use globset::{GlobBuilder, GlobMatcher};
use lsp_types::{
    DidChangeWatchedFilesParams, DidChangeWatchedFilesRegistrationOptions, FileChangeType,
    FileEvent, GlobPattern, OneOf, RegistrationParams, UnregistrationParams, WatchKind,
};
use serde_json::Value;

use crate::{ResponseError, file_path, file_uri};

const METHOD: &str = "workspace/didChangeWatchedFiles";

/// The files a server asked to be told of.
#[derive(Debug)]
pub struct FileWatchers {
    /// The server's project root: where a pattern is for, unless it says another place.
    root: PathBuf,
    /// Each with the id of the registration it came in.
    watchers: Vec<(String, Watcher)>,
}

#[derive(Debug)]
struct Watcher {
    base: PathBuf,
    pattern: GlobMatcher,
    kinds: WatchKind,
}

impl FileWatchers {
    pub fn new(root: PathBuf) -> Self {
        let watchers = Vec::new();
        Self { root, watchers }
    }

    /// Whether it asked for none.
    pub fn is_empty(&self) -> bool {
        self.watchers.is_empty()
    }

    /// Does what a request of the server's asks, if it is one about registrations, and says
    /// what to answer; `None` if it is another. Only files can be registered for: asked for
    /// anything else too, the answer is an error.
    pub fn answer(&mut self, method: &str, params: &Value) -> Option<Result<Value, ResponseError>> {
        let params = params.clone();
        let done = match method {
            "client/registerCapability" => self.register(params),
            "client/unregisterCapability" => self.unregister(params),
            _ => return None,
        };
        let refused = |message| ResponseError {
            // Invalid params.
            code: -32602,
            message,
            data: None,
        };
        Some(done.map(|()| Value::Null).map_err(refused))
    }

    fn register(&mut self, params: Value) -> Result<(), String> {
        let params: RegistrationParams =
            serde_json::from_value(params).map_err(|error| error.to_string())?;
        let mut refused = Ok(());
        for registration in params.registrations {
            if registration.method != METHOD {
                refused = Err(format!("cannot register for {}", registration.method));
                continue;
            }
            let options = registration.register_options.unwrap_or_default();
            let options: DidChangeWatchedFilesRegistrationOptions =
                serde_json::from_value(options).map_err(|error| error.to_string())?;
            for watcher in options.watchers {
                let (base, pattern) = match watcher.glob_pattern {
                    GlobPattern::String(pattern) => (Some(self.root.clone()), pattern),
                    GlobPattern::Relative(relative) => {
                        let base = match &relative.base_uri {
                            OneOf::Left(folder) => file_path(&folder.uri),
                            OneOf::Right(uri) => file_path(uri),
                        };
                        (base, relative.pattern)
                    }
                };
                // As the protocol has it, `*` stays within one name of the path.
                let glob = GlobBuilder::new(&pattern).literal_separator(true).build();
                let glob = glob.map_err(|error| error.to_string())?;
                let watcher = Watcher {
                    base: base.ok_or("the base of a pattern is not a file")?,
                    pattern: glob.compile_matcher(),
                    kinds: watcher.kind.unwrap_or(WatchKind::all()),
                };
                self.watchers.push((registration.id.clone(), watcher));
            }
        }
        refused
    }

    fn unregister(&mut self, params: Value) -> Result<(), String> {
        let params: UnregistrationParams =
            serde_json::from_value(params).map_err(|error| error.to_string())?;
        for gone in params.unregisterations {
            self.watchers.retain(|(id, _)| *id != gone.id);
        }
        Ok(())
    }

    pub fn wants(&self, path: &Path, change: FileChangeType) -> bool {
        let kind = match change {
            FileChangeType::CREATED => WatchKind::Create,
            FileChangeType::DELETED => WatchKind::Delete,
            _ => WatchKind::Change,
        };
        self.watchers.iter().any(|(_, watcher)| {
            let inside = path.strip_prefix(&watcher.base);
            // A pattern may be of the whole path, or of what is inside the base.
            let is_match =
                |inside: &Path| watcher.pattern.is_match(inside) || watcher.pattern.is_match(path);
            watcher.kinds.contains(kind) && inside.is_ok_and(is_match)
        })
    }

    /// The parameters to tell the server of `changes` with: those it wants to hear of.
    /// `None` if it wants none.
    pub fn params<'a>(
        &self,
        changes: impl IntoIterator<Item = (&'a Path, FileChangeType)>,
    ) -> Option<Value> {
        let wanted = changes
            .into_iter()
            .filter(|(path, change)| self.wants(path, *change));
        let events =
            wanted.filter_map(|(path, change)| Some(FileEvent::new(file_uri(path)?, change)));
        let changes: Vec<FileEvent> = events.collect();
        if changes.is_empty() {
            return None;
        }
        serde_json::to_value(DidChangeWatchedFilesParams { changes }).ok()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_server_hears_of_the_files_it_registered_for_until_it_takes_it_back() {
        let mut watchers = FileWatchers::new("/work/app".into());
        let register = |id: &str, method: &str, options: Value| {
            let registration = json!({"id": id, "method": method, "registerOptions": options});
            json!({"registrations": [registration]})
        };
        let watch = |id: &str, pattern: Value, kind: Value| {
            let options = json!({"watchers": [{"globPattern": pattern, "kind": kind}]});
            register(id, METHOD, options)
        };
        let wants = |watchers: &FileWatchers, path: &str| {
            let of = |change| watchers.wants(Path::new(path), change);
            let kinds = [FileChangeType::CREATED, FileChangeType::CHANGED];
            (of(kinds[0]), of(kinds[1]), of(FileChangeType::DELETED))
        };
        let ask = |watchers: &mut FileWatchers, what: &str, params: Value| {
            let answer = watchers.answer(&format!("client/{what}Capability"), &params);
            answer.unwrap().map_err(|error| error.message)
        };
        let (all, none) = ((true, true, true), (false, false, false));

        // Any change of what is in the root; or only some kinds.
        let rust = watch("1", json!("**/*.rs"), Value::Null);
        assert_eq!(ask(&mut watchers, "register", rust), Ok(Value::Null));
        assert_eq!(wants(&watchers, "/work/app/src/a.rs"), all);
        assert_eq!(wants(&watchers, "/work/other/a.rs"), none);
        assert_eq!(wants(&watchers, "/work/app/a.txt"), none);
        let lock = watch("2", json!("Cargo.lock"), json!(5));
        ask(&mut watchers, "register", lock).unwrap();
        assert_eq!(
            wants(&watchers, "/work/app/Cargo.lock"),
            (true, false, true)
        );
        assert_eq!(wants(&watchers, "/work/app/sub/Cargo.lock"), none);
        // With a base, what is inside it, wherever it is.
        let base = json!({"baseUri": "file:///work/other", "pattern": "*.rs"});
        ask(&mut watchers, "register", watch("3", base, Value::Null)).unwrap();
        assert_eq!(wants(&watchers, "/work/other/a.rs"), all);
        assert_eq!(wants(&watchers, "/work/other/sub/a.rs"), none);

        // It is sent what it wants, or nothing.
        let (ours, theirs) = (Path::new("/work/app/a.rs"), Path::new("/work/app/a.txt"));
        let changes = [
            (theirs, FileChangeType::CREATED),
            (ours, FileChangeType::DELETED),
        ];
        let expected = json!({"changes": [{"uri": "file:///work/app/a.rs", "type": 3}]});
        assert_eq!(watchers.params(changes), Some(expected));
        assert_eq!(watchers.params([changes[0]]), None);

        // What else is registered for is refused; other requests are not for it to answer.
        let other = register("4", "textDocument/hover", json!({}));
        let refused = ask(&mut watchers, "register", other).unwrap_err();
        assert!(refused.contains("textDocument/hover"), "{refused}");
        assert!(
            watchers
                .answer("workspace/configuration", &json!({}))
                .is_none()
        );

        let gone = json!({"unregisterations": [{"id": "1", "method": METHOD}]});
        assert_eq!(ask(&mut watchers, "unregister", gone), Ok(Value::Null));
        assert_eq!(wants(&watchers, "/work/app/src/a.rs"), none);
        assert_eq!(wants(&watchers, "/work/other/a.rs"), all);
    }
}
