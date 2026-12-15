//! Files renamed or moved by the client: which of them a server wants to hear of, before
//! (`workspace/willRenameFiles`, which it answers with the edits that keep what refers to
//! them right) and after (`workspace/didRenameFiles`).

use std::path::{Path, PathBuf};

use globset::GlobBuilder;
use lsp_types::{
    FileOperationFilter, FileOperationPatternKind, FileRename, RenameFilesParams,
    ServerCapabilities,
};
use serde_json::Value;

use crate::file_uri;

/// Whether a server asked to be asked before the file at `path` is renamed. `directory` says
/// what it is.
pub fn asks_before_rename(caps: &ServerCapabilities, path: &Path, directory: bool) -> bool {
    let operations = caps.workspace.as_ref();
    let operations = operations.and_then(|workspace| workspace.file_operations.as_ref());
    let wanted = operations.and_then(|operations| operations.will_rename.as_ref());
    wanted.is_some_and(|wanted| matches(&wanted.filters, path, directory))
}

/// Whether a server asked to be told once the file that was at `path` is renamed.
pub fn hears_of_rename(caps: &ServerCapabilities, path: &Path, directory: bool) -> bool {
    let operations = caps.workspace.as_ref();
    let operations = operations.and_then(|workspace| workspace.file_operations.as_ref());
    let wanted = operations.and_then(|operations| operations.did_rename.as_ref());
    wanted.is_some_and(|wanted| matches(&wanted.filters, path, directory))
}

/// The parameters of both messages, for files that go from one path to another. `None` if
/// the protocol cannot name one of them.
pub fn rename_files_params(renames: &[(PathBuf, PathBuf)]) -> Option<Value> {
    let files = renames.iter().map(|(from, to)| {
        Some(FileRename {
            old_uri: file_uri(from)?.to_string(),
            new_uri: file_uri(to)?.to_string(),
        })
    });
    let files = files.collect::<Option<Vec<_>>>()?;
    serde_json::to_value(RenameFilesParams { files }).ok()
}

/// Whether one of the filters is for the file. One with a pattern that cannot be read is for
/// none.
fn matches(filters: &[FileOperationFilter], path: &Path, directory: bool) -> bool {
    filters.iter().any(|filter| {
        let pattern = &filter.pattern;
        let of_kind = match pattern.matches {
            Some(FileOperationPatternKind::File) => !directory,
            Some(FileOperationPatternKind::Folder) => directory,
            None => true,
        };
        let options = pattern.options.as_ref();
        let ignore_case = options.and_then(|options| options.ignore_case);
        // As the protocol has it, `*` stays within one name of the path.
        let glob = GlobBuilder::new(&pattern.glob)
            .literal_separator(true)
            .case_insensitive(ignore_case == Some(true))
            .build();
        let on_disk = filter
            .scheme
            .as_deref()
            .is_none_or(|scheme| scheme == "file");
        on_disk && of_kind && glob.is_ok_and(|glob| glob.compile_matcher().is_match(path))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_server_hears_of_the_files_its_filters_are_for() {
        let caps = |filters: Value| -> ServerCapabilities {
            let operations = json!({"willRename": {"filters": filters}});
            let workspace = json!({"fileOperations": operations});
            serde_json::from_value(json!({"workspace": workspace})).unwrap()
        };
        let asks = |filters: Value, path: &str, directory: bool| {
            asks_before_rename(&caps(filters), Path::new(path), directory)
        };
        // As rust-analyzer has them.
        let rust = json!([
            {"scheme": "file", "pattern": {"glob": "**/*.{rs,ron}", "matches": "file"}},
            {"scheme": "file", "pattern": {"glob": "**", "matches": "folder"}},
        ]);
        assert!(asks(rust.clone(), "/work/app/main.rs", false));
        assert!(asks(rust.clone(), "/work/app", true));
        assert!(!asks(rust.clone(), "/work/app/main.js", false));
        // `*` is within a name; the case counts unless it is said not to.
        let top = json!([{"pattern": {"glob": "/work/*.rs"}}]);
        assert!(asks(top.clone(), "/work/a.rs", false));
        assert!(!asks(top.clone(), "/work/app/a.rs", false));
        assert!(!asks(top, "/work/a.RS", false));
        let any_case = json!([{"pattern": {"glob": "**/*.rs", "options": {"ignoreCase": true}}}]);
        assert!(asks(any_case, "/work/a.RS", false));
        // Not files on disk, and not a pattern.
        assert!(!asks(
            json!([{"scheme": "untitled", "pattern": {"glob": "**"}}]),
            "/a",
            false
        ));
        assert!(!asks(json!([{"pattern": {"glob": "{a"}}]), "/a", false));
        // Before is not after, and nothing is said by default.
        assert!(!hears_of_rename(
            &caps(rust),
            Path::new("/work/a.rs"),
            false
        ));
        let silent = ServerCapabilities::default();
        assert!(!asks_before_rename(&silent, Path::new("/work/a.rs"), false));
    }

    #[test]
    fn renamed_files_are_named_by_their_uris() {
        let renames = [(PathBuf::from("/w/a b.rs"), PathBuf::from("/w/c.rs"))];
        assert_eq!(
            rename_files_params(&renames),
            Some(json!({"files": [{"oldUri": "file:///w/a%20b.rs", "newUri": "file:///w/c.rs"}]}))
        );
    }
}
