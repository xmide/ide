//! The files that go with a prompt: those that are named in it with an `@`, as `@src/main.rs`.
//!
//! - The text says it all. A file goes with the prompt while its name is there, from the folder
//!   the agent works in, and whichever way it came to be written: nothing is kept beside the text
//!   that could be of another one. An `@` that is not before the name of a file, as in an address
//!   or `@types/node`, is text as any other. A name with spaces is in quotes: `@"my notes.md"`.
//! - Which go is seen under the box before it is sent. One is taken out as it came: without its `@`
//!   it is a word.
//! - The agent is told where the file is (a link, which every agent takes) and not what is in it.
//!   It reads what is on disk, as it could without: files with unsaved changes are asked about
//!   before (`agent_unsaved.rs`).
//! - While a name is written, the files that have it are in the list of `agent_commands.rs`: those
//!   of Go to File, found as there, without the ignored ones, whatever is ticked there, and without
//!   those of the other folders of the project, where the agent was not let work.
//! - One that is not there any more when the prompt is sent, or is a link that leads out of the
//!   folder, is not sent, and nor is the prompt: the user is told.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, Context, Div, Pixels, SharedString, Window, div, prelude::*, px};
use xm_agents::Content;
use xm_project::{Files, HiddenBy, is_of_added};
use xm_theme::ThemeColors;

use crate::agent_commands::{Kind, MOST_ROWS, Row};
use crate::agents_panel::AgentsPanel;
use crate::go_to_file::best_files;
use crate::shown_folder::seen;

/// Whether it can be of a name, or of an address, and so does not end one.
fn is_of_name(it: char) -> bool {
    it.is_alphanumeric() || "_-./~+%$@".contains(it)
}

/// What `written` can name, the longest first: all of it, or what is before a sign that is not of
/// a name, as the end of a sentence, a quote, or the line in `main.rs:12`.
fn readings(written: &str) -> impl Iterator<Item = &str> {
    let mut after = None;
    let ends = written.char_indices().rev().filter(move |&(_, it)| {
        if it != '.' {
            after = Some(it);
        }
        !after.is_some_and(is_of_name)
    });
    std::iter::once(written).chain(ends.map(|(at, _)| &written[..at]))
}

/// A name after an `@` in a text.
pub(crate) struct Named<'a> {
    /// Where it is, with the `@` and the quotes.
    pub range: Range<usize>,
    pub name: &'a str,
    /// Whether it is in quotes, and the last is not written: it goes to the end of the line.
    pub is_open: bool,
}

/// What is named in `text`, whether there are such files or not.
pub(crate) fn named(text: &str) -> impl Iterator<Item = Named<'_>> {
    let mut from = 0;
    std::iter::from_fn(move || {
        loop {
            let at = from + text[from..].find('@')?;
            from = at + 1;
            let before = text[..at].chars().next_back();
            if before.is_some_and(|it| is_of_name(it) || it == ':') {
                continue;
            }
            let rest = &text[from..];
            let Some(quoted) = rest.strip_prefix('"') else {
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                from += end;
                return Some(Named {
                    range: at..from,
                    name: &rest[..end],
                    is_open: false,
                });
            };
            let end = quoted.find(['"', '\n']).unwrap_or(quoted.len());
            let is_open = !quoted[end..].starts_with('"');
            let range = at..at + 2 + end + usize::from(!is_open);
            // Without the other quote it may be no name at all, and have others after it.
            from = if is_open { at + 2 } else { range.end };
            return Some(Named {
                range,
                name: &quoted[..end],
                is_open,
            });
        }
    })
}

/// How a file is written in a prompt.
pub(crate) fn written(name: &str) -> String {
    match name.contains(char::is_whitespace) {
        true => format!("@\"{name}\""),
        false => format!("@{name}"),
    }
}

/// Whether it can be: what is written is what is seen, and is read as that name again.
fn can_be_written(name: &str) -> bool {
    seen(name) == name && !name.contains('"')
}

/// The files that can go with a prompt, as the index of the project has them.
#[derive(Clone, Default)]
pub(crate) struct Offered {
    files: Arc<Vec<String>>,
    /// Those that are listed only while Go to File is to have the ignored ones too.
    hidden: Arc<HashMap<String, HiddenBy>>,
    /// Zero while the index lists them for the first time.
    version: u64,
}

impl Offered {
    fn is_offered(&self, name: &str) -> bool {
        !is_of_added(name) && !self.hidden.contains_key(name)
    }

    fn has(&self, name: &str) -> bool {
        let is_there = |it: &String| it.as_str().cmp(name);
        self.files.binary_search_by(is_there).is_ok()
            && self.is_offered(name)
            && can_be_written(name)
    }
}

/// The files that go with the prompt as it is written.
#[derive(Default)]
pub(crate) struct PromptFiles {
    offered: Offered,
    text: String,
    pub(crate) names: Vec<SharedString>,
}

impl PromptFiles {
    pub(crate) fn follow(&mut self, text: String, offered: Offered) {
        let is_same = text == self.text;
        if is_same && offered.version == self.offered.version {
            return;
        }
        let before = std::mem::take(&mut self.names);
        for it in named(&text).filter(|it| !it.is_open) {
            // One that is gone since the user saw it goes only when they write on: they are told
            // when it is sent, and it is not left out behind their back.
            let is_file = |name: &str| {
                let was = is_same && before.iter().any(|it| *it == name);
                was || offered.has(name)
            };
            let name = readings(it.name).find(|it| is_file(it));
            if let Some(name) = name.filter(|name| !self.names.iter().any(|it| it == name)) {
                self.names.push(name.to_owned().into());
            }
        }
        (self.text, self.offered) = (text, offered);
    }
}

/// The link to a file of `folder`, which is where that really is. Fails with what is wrong with it.
async fn link_to(files: &dyn Files, folder: &Path, name: &str) -> Result<Content, &'static str> {
    let path = folder.join(name);
    let Ok(real) = files.real_path(&path).await else {
        return Err("is not there any more");
    };
    if !real.starts_with(folder) {
        return Err("leads out of the folder the agent works in");
    }
    let uri = xm_lsp::file_uri(&path).ok_or("has a path that cannot be sent")?;
    Ok(Content::Link {
        name: name.into(),
        uri: uri.to_string(),
    })
}

/// The links to all of them, or why the prompt is not sent.
pub(crate) async fn links_to(
    files: Arc<dyn Files>,
    folder: PathBuf,
    names: Vec<SharedString>,
) -> Result<Vec<Content>, String> {
    let mut links = Vec::new();
    for name in names {
        let link = link_to(&*files, &folder, &name).await;
        links.push(link.map_err(|why| format!("Not sent: {name} {why}."))?);
    }
    Ok(links)
}

impl AgentsPanel {
    pub(crate) fn offered_files(&self, cx: &App) -> Offered {
        let workspace = self.workspace.upgrade();
        let index = workspace.and_then(|it| {
            let index = it.read(cx).file_index.as_ref()?;
            Some(Offered {
                version: index.version(),
                files: index.files(),
                hidden: index.hidden(),
            })
        });
        index.unwrap_or_default()
    }

    /// Has the files that go with what is written now.
    pub(crate) fn follow_files(&mut self, cx: &App) {
        let text = self.prompt.read(cx).buffer().text();
        self.files.follow(text, self.offered_files(cx));
    }

    /// Whether what is written after the `@` at the cursor is a file, with a point after it or not.
    pub(crate) fn is_file_named(&self, name: &str) -> bool {
        readings(name).any(|name| self.files.names.iter().any(|it| it == name))
    }

    /// Looks for the files that have what is written, in the background: there can be a great many.
    /// A list that is there stays as it is while the index changes, so that Enter is for what the
    /// user sees; they are looked for again with the next letter.
    pub(crate) fn find_files(&mut self, cx: &mut Context<Self>) {
        let word = self.commands.word.as_ref();
        let Some(word) = word.filter(|it| it.kind == Kind::File) else {
            self.commands.forget_files();
            return;
        };
        let offered = self.offered_files(cx);
        let wanted = (word.text.clone(), offered.version > 0);
        if self.commands.wanted.as_ref() == Some(&wanted) {
            return;
        }
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        // Not for a letter of the user's: the list comes by itself then.
        let is_typed = self.commands.wanted.as_ref().map(|it| &it.0) != Some(&wanted.0);
        self.commands.wanted = Some(wanted.clone());
        self.commands.is_looking = true;
        let its = workspace.read(cx);
        let (recent, names) = (its.recent_project_files(), its.file_names());
        let found = cx.background_spawn(async move {
            let all = &offered.files;
            let own: Cow<[String]> = match all.iter().all(|it| offered.is_offered(it)) {
                true => Cow::Borrowed(all),
                false => {
                    let own = all.iter().filter(|it| offered.is_offered(it));
                    Cow::Owned(own.cloned().collect())
                }
            };
            let word = wanted.0;
            let found = best_files(&word, &own, &recent, &names, MOST_ROWS + 1);
            let mut found: Vec<_> = found.into_iter().map(|it| it.path).collect();
            // That very one is what is meant, also beside one opened before.
            if offered.has(&word) {
                found.retain(|it| *it != word);
                found.insert(0, word.into());
            }
            // The disk is not asked, which can be slow: each is looked for before it is sent.
            let count = found.len();
            found.retain(|it| can_be_written(it));
            let left_out = count - found.len();
            let rows = found.into_iter().map(Row::of_file).collect();
            (rows, left_out)
        });
        self.commands.looking = Some(cx.spawn(async move |this, cx| {
            let (rows, left_out) = found.await;
            let _ = this.update(cx, |this, cx| {
                let now = cx.background_executor().now();
                let changed = (!is_typed).then_some(now);
                this.commands.set_files(rows, left_out, changed);
                cx.notify();
            });
        }));
    }

    /// The files that go with the prompt, under the box, or that one that was sent waits for them.
    /// The box over it is as high as `above`.
    pub(crate) fn render_files(
        &self,
        above: Pixels,
        colors: &ThemeColors,
        window: &Window,
        cx: &App,
    ) -> Option<Div> {
        let root = div().text_xs().text_color(colors.text_muted);
        if self.is_looking_long(cx) {
            // Not those of the text: it may be another by now, and what was sent goes as it was.
            let says = "Looking at the files of what you sent\u{2026}";
            return Some(root.debug_selector(|| "agent-looking".into()).child(says));
        }
        let names = &self.files.names;
        let says = match names.len() {
            0 => return None,
            1 => "This file goes with it:".into(),
            count => format!("These {count} files go with it:"),
        };
        // Whole: two can differ only in the middle.
        let files = names.iter().map(|name| {
            div()
                .max_w_full()
                .px_2()
                .rounded(xm_theme::CONTROL_RADIUS)
                .bg(colors.input_background)
                .font_family(self.code_font.clone())
                .child(name.clone())
        });
        // In a low window the box and Send need the room: what the box leaves of its part of it.
        let view = window.viewport_size().height;
        let least = px(18.0).max(view * 0.05);
        let height = px(72.0).min(least.max(view * 0.3 - above));
        let files = div()
            .id("agent-files-names")
            .max_h(height)
            .overflow_y_scroll()
            .flex()
            .flex_wrap()
            .gap_1()
            .children(files);
        let root = root.debug_selector(|| "agent-files".into());
        let root = root.flex().flex_col().gap_1();
        Some(root.child(says).child(files))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Vec<(&str, bool)> {
        let all = named(text).inspect(|it| assert!(text[it.range.clone()].starts_with('@')));
        all.map(|it| (it.name, it.is_open)).collect()
    }

    #[test]
    fn what_is_named_starts_with_a_sign_that_is_not_in_a_word() {
        assert_eq!(read("me@host.com a@b"), []);
        let some = "@a.rs see (@b/c.rs) and\n@types/node, @";
        let names = ["a.rs", "b/c.rs)", "types/node,", ""];
        assert_eq!(read(some), names.map(|it| (it, false)));
        let quoted = "@\"my notes.md\", @\"not closed @b.rs\n@c";
        let all = [
            ("my notes.md", false),
            ("not closed @b.rs", true),
            ("b.rs", false),
            ("c", false),
        ];
        assert_eq!(read(quoted), all);
        // As it is written, it is read.
        for name in ["a.rs", "my notes.md", "\u{f1}/\u{5d0}.rs"] {
            assert!(can_be_written(name));
            assert_eq!(read(&written(name)), [(name, false)]);
        }
        for name in ["a\u{202e}b", "a\nb", "a  b", "a\"b", "a\u{a0}b"] {
            assert!(!can_be_written(name), "{name:?}");
        }
    }

    #[test]
    fn the_files_of_a_prompt_are_those_that_it_names() {
        let files = |names: &[&str], version| Offered {
            files: Arc::new(names.iter().map(ToString::to_string).collect()),
            hidden: Arc::new([(".env".into(), HiddenBy::IgnoreFile)].into()),
            version,
        };
        let some = files(&["../out/x", "/added/y", "a b.rs", "a.rs", "b.rs"], 1);
        let mut its = PromptFiles::default();
        let mut names = |text: &str, offered: &Offered| {
            its.follow(text.into(), offered.clone());
            its.names.join("|")
        };
        // The same twice is one, with a point after it or without.
        assert_eq!(
            names("See @b.rs, @\"a b.rs\" and @b.rs.", &some),
            "b.rs|a b.rs"
        );
        assert_eq!(names("@/added/y @a.r @.env @types/node b.rs", &some), "");
        assert_eq!(names("@a.rs @\"b.rs", &some), "a.rs");
        // One that comes to be there goes too, and one that is gone stays until the user writes.
        assert_eq!(names("@a.rs @c.rs", &some), "a.rs");
        assert_eq!(names("@a.rs @c.rs", &files(&["c.rs"], 2)), "a.rs|c.rs");
        assert_eq!(names("@a.rs @c.rs ", &files(&["c.rs"], 2)), "c.rs");
    }
}
