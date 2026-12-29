//! The user's own snippets: a file for each language, offered in the completion list with
//! what the language servers answer, also in a file no server has.
//!
//! A file is named by the id of its language (`rust.toml`) and is a list of `[[snippet]]`
//! tables:
//!
//! ```toml
//! [[snippet]]
//! prefix = "tfn"                 # what is typed to find it
//! description = "A test"         # optional, shown beside it in the list
//! body = "#[test]\nfn ${1:name}() {\n\t$0\n}"
//! ```
//!
//! The body is a snippet as language servers write them (see `xm_editor`'s `snippet.rs`).
//! There are two folders of such files: `snippets/` beside the user's settings file, and
//! `.xmide/snippets/` in the open folder, whose snippets go before the user's with the
//! same prefix, as a project's settings do.
//!
//! The files of a language are read when a file of it first asks for completions, and
//! again after one of them is saved in a window, or if the machine of the project did not
//! answer. What is wrong in one is told then, with the file and the entry; the entries that
//! are right still work.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, Context, Entity, Window};
use xm_editor::{Completion, Editor};
use xm_project::OpenError;
use xm_settings::Settings;

use crate::user_run_configurations::ensure_file;
use crate::{Notification, NotificationLevel, Workspace, language_id, notify};

/// The folder of a project's snippets, from the open folder.
pub const PROJECT_SNIPPETS: &str = ".xmide/snippets";

/// What a new file of the user's snippets has.
pub const SNIPPETS_EXAMPLE: &str = r#"# Your own snippets for this language, offered while you type their prefix.
# In the body, $1 and ${2:text} are the places Tab goes through, and $0 where it ends.
# Those of a project, in .xmide/snippets of its folder, go before these.
#
# [[snippet]]
# prefix = "todo"
# description = "A note of something to do"
# body = "TODO(${1:who}): $0"
"#;

/// One snippet of the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserSnippet {
    pub prefix: String,
    pub description: Option<String>,
    pub body: String,
}

/// The snippets `text`, a file of them, has, and what is wrong in it: each entry that
/// cannot be used, counted from 1, or the whole file if it is not TOML.
pub fn parse_snippets(text: &str) -> (Vec<UserSnippet>, Vec<String>) {
    let file: toml::Table = match text.parse() {
        Ok(file) => file,
        Err(error) => return (Vec::new(), vec![error.message().to_owned()]),
    };
    let (mut snippets, mut problems) = (Vec::new(), Vec::new());
    for key in file.keys().filter(|key| *key != "snippet") {
        problems.push(format!(
            "\"{key}\" is not known: snippets are [[snippet]] tables"
        ));
    }
    let entries = match file.get("snippet") {
        Some(toml::Value::Array(entries)) => entries.as_slice(),
        Some(_) => {
            problems.push("\"snippet\" is not a table: write [[snippet]]".to_owned());
            &[]
        }
        None => &[],
    };
    for (index, entry) in entries.iter().enumerate() {
        let text = |key: &str| match entry.get(key) {
            Some(toml::Value::String(text)) if !text.is_empty() => Ok(Some(text.clone())),
            Some(toml::Value::String(_)) | None => Ok(None),
            Some(_) => Err(format!("snippet {}: \"{key}\" is not a text", index + 1)),
        };
        let read = || {
            let missing = |key: &str| format!("snippet {}: it has no \"{key}\"", index + 1);
            Ok::<_, String>(UserSnippet {
                prefix: text("prefix")?.ok_or_else(|| missing("prefix"))?,
                body: text("body")?.ok_or_else(|| missing("body"))?,
                description: text("description")?,
            })
        };
        match read() {
            Ok(snippet) => snippets.push(snippet),
            Err(problem) => problems.push(problem),
        }
    }
    (snippets, problems)
}

/// Those of a project first, then the user's that have another prefix.
fn together(project: Vec<UserSnippet>, user: Vec<UserSnippet>) -> Vec<UserSnippet> {
    let mut all = project;
    for snippet in user {
        if !all.iter().any(|it| it.prefix == snippet.prefix) {
            all.push(snippet);
        }
    }
    all
}

/// The folder of the user's snippets: `snippets` beside the user's settings file.
pub fn user_snippets_folder(cx: &App) -> Option<PathBuf> {
    let settings = Settings::global(cx)?.read(cx).file(None)?;
    Some(settings.parent()?.join("snippets"))
}

/// The snippets of the languages that were asked for, as last read.
#[derive(Default)]
pub(crate) struct UserSnippets {
    by_language: HashMap<Arc<str>, Arc<[UserSnippet]>>,
    /// How often they were forgotten: what was asked for before the last time is not kept.
    forgotten: u64,
}

impl Workspace {
    /// Gives `editor` the user's snippets of its language for the completions it asked
    /// for at `place`, read first if they were not yet.
    pub(crate) fn request_snippets(
        &mut self,
        editor: &Entity<Editor>,
        place: usize,
        cx: &mut Context<Self>,
    ) {
        let view = editor.entity_id();
        let file = self
            .open_files
            .iter()
            .find(|file| file.views.contains(&view));
        let Some(language) = file.and_then(|file| language_id(&file.path, cx)) else {
            return;
        };
        if let Some(snippets) = self.user_snippets.by_language.get(&language) {
            return give(editor, place, snippets, cx);
        }
        let name = format!("{language}.toml");
        let user = user_snippets_folder(cx).map(|folder| folder.join(&name));
        let user = user.and_then(|file| Some((read_here(&file)?, file)));
        // The project's, on the machine it is on.
        let project = self.project.as_ref();
        let folder = project.map(|it| it.entry(it.root()).path().to_path_buf());
        let project = folder.map(|folder| folder.join(PROJECT_SNIPPETS).join(&name));
        let files = self.files();
        let there = project.clone();
        let read: xm_project::FileTask<Result<Option<String>, OpenError>> = Box::pin(async move {
            match there {
                Some(there) => files.read_small(&there).await,
                None => Ok(None),
            }
        });
        let (editor, forgotten) = (editor.downgrade(), self.user_snippets.forgotten);
        self.when_files(read, cx, move |this, text, cx| {
            // One was saved meanwhile, or another folder opened: these may be of before.
            if this.user_snippets.forgotten != forgotten {
                if let Some(editor) = editor.upgrade() {
                    this.request_snippets(&editor, place, cx);
                }
                return;
            }
            // As when the connection went: the user's do for now, and all is read, and told, again.
            let did_not_come = matches!(&text, Err(why) if why.did_not_come());
            let mut read = |text: Result<Option<String>, OpenError>, file: Option<PathBuf>| {
                let (snippets, problems) = match text {
                    Ok(text) => parse_snippets(&text.unwrap_or_default()),
                    Err(why) if why.did_not_come() => Default::default(),
                    Err(why) => (Vec::new(), vec![why.to_string()]),
                };
                if let Some(file) = file.filter(|_| !problems.is_empty() && !did_not_come) {
                    let text = format!("{}: {}", file.display(), problems.join("; "));
                    notify(
                        Notification::new(NotificationLevel::Error, "Snippets", text),
                        cx,
                    );
                }
                snippets
            };
            let of_project = read(text, project);
            let (text, file) = user.unzip();
            let snippets: Arc<[UserSnippet]> = together(of_project, read(Ok(text), file)).into();
            if !did_not_come {
                let known = &mut this.user_snippets.by_language;
                known.insert(language, snippets.clone());
            }
            if let Some(editor) = editor.upgrade() {
                give(&editor, place, &snippets, cx);
            }
        });
    }

    /// The snippets are read again when next they are needed.
    pub(crate) fn forget_snippets(&mut self) {
        self.user_snippets.by_language.clear();
        self.user_snippets.forgotten += 1;
    }

    /// The file at `path` was written: if it is one of snippets, they are read again
    /// when next they are needed.
    pub(crate) fn snippets_may_have_changed(&mut self, path: &Path) {
        let folder = path.parent().and_then(Path::file_name);
        if folder.is_some_and(|name| name == "snippets") {
            self.forget_snippets();
        }
    }

    /// Snippets: Open User Snippets. Shows the user's file of snippets for the language
    /// of the file in front, made first, with an example, if there is none.
    pub fn open_user_snippets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tell = |text: String, cx: &mut Context<Self>| {
            notify(
                Notification::new(NotificationLevel::Info, "Snippets", text),
                cx,
            );
        };
        let view = self.active_editor(cx).map(|editor| editor.entity_id());
        let file = self
            .open_files
            .iter()
            .find(|file| view.is_some_and(|it| file.views.contains(&it)));
        let Some(language) = file.and_then(|file| language_id(&file.path, cx)) else {
            let text = "Open a file of the language first: snippets are kept for each language.";
            return tell(text.to_owned(), cx);
        };
        let Some(folder) = user_snippets_folder(cx) else {
            return;
        };
        let file = folder.join(format!("{language}.toml"));
        match ensure_file(&file, SNIPPETS_EXAMPLE) {
            Ok(()) => self.open_local_file(&file, window, cx),
            Err(error) => tell(
                format!("{} could not be written: {error}", file.display()),
                cx,
            ),
        }
    }
}

/// A file of the user, of this machine. `None` if it is not there.
#[allow(
    clippy::disallowed_methods,
    reason = "a file of the user beside their settings, on this machine whatever the window works on"
)]
fn read_here(file: &Path) -> Option<String> {
    std::fs::read_to_string(file).ok()
}

/// Gives `editor` the snippets as items for the completions it asked for at `place`:
/// each in place of the word that ends there.
fn give(
    editor: &Entity<Editor>,
    place: usize,
    snippets: &[UserSnippet],
    cx: &mut Context<Workspace>,
) {
    if snippets.is_empty() {
        return;
    }
    editor.update(cx, |editor, cx| {
        let text = editor
            .buffer()
            .text_in_range(0..place.min(editor.buffer().len()));
        let line = text.rsplit('\n').next().unwrap_or_default();
        let in_word = |c: &char| c.is_alphanumeric() || *c == '_';
        let word: usize = line
            .chars()
            .rev()
            .take_while(in_word)
            .map(char::len_utf8)
            .sum();
        let item = |snippet: &UserSnippet| Completion {
            label: snippet.prefix.clone(),
            detail: Some(match &snippet.description {
                Some(description) => format!("Snippet: {description}"),
                None => "Snippet".to_owned(),
            }),
            filter: snippet.prefix.clone(),
            edit: (place - word..place, snippet.body.clone()),
            additional: Vec::new(),
            is_snippet: true,
        };
        editor.show_completions(place, snippets.iter().map(item).collect(), cx);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_gives_its_snippets_and_says_what_is_wrong_in_it() {
        let text = r#"
            [[snippet]]
            prefix = "todo"
            description = "A note"
            body = "TODO($1): $0"

            [[snippet]]
            prefix = "x"

            [[snippet]]
            body = "y"
            prefix = 3

            [[snippet]]
            prefix = "fn"
            body = """
fn ${1:name}() {
	$0
}"""
            [other]
        "#;
        let snippet = |prefix: &str, description: Option<&str>, body: &str| UserSnippet {
            prefix: prefix.into(),
            description: description.map(str::to_owned),
            body: body.into(),
        };
        let (snippets, problems) = parse_snippets(text);
        let todo = snippet("todo", Some("A note"), "TODO($1): $0");
        let function = snippet("fn", None, "fn ${1:name}() {\n\t$0\n}");
        assert_eq!(snippets, [todo.clone(), function.clone()]);
        let expected = [
            "\"other\" is not known: snippets are [[snippet]] tables",
            "snippet 2: it has no \"body\"",
            "snippet 3: \"prefix\" is not a text",
        ];
        assert_eq!(problems, expected);

        // Nothing, with why, from what is not TOML; nothing wrong in an empty file.
        let (snippets, problems) = parse_snippets("[[snippet");
        assert_eq!((snippets.len(), problems.len()), (0, 1));
        assert_eq!(parse_snippets(SNIPPETS_EXAMPLE), (Vec::new(), Vec::new()));
        assert_eq!(parse_snippets("snippet = 3").1.len(), 1);

        // A project's go first, and hide the user's with the same prefix.
        let users = vec![snippet("todo", None, "mine"), snippet("u", None, "u")];
        let all = together(vec![todo.clone()], users);
        assert_eq!(all, [todo, snippet("u", None, "u")]);
    }
}
