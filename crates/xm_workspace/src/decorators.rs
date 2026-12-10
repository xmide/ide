//! Decorators: features outside the workspace that decorate the text of open files.
//!
//! The editor draws decorations and does not know what they mean (`xm_editor`'s
//! `decorations`); the workspace knows which files are open. A decorator, such as a plugin,
//! says which files it decorates and is kept told of them through the
//! [`DecoratorRegistry`]: each such file open as text is a *document* with an id, and the
//! decorator hears that it was opened, its text and version each time it changes, the
//! action of a text of its own that was clicked, and that it was closed
//! ([`DocumentNews`]). A file that is renamed is closed and opened again.
//!
//! A decorator answers when it likes, with [`set_decorations`]: a named set of its own on
//! one document, for the version of the text it worked on. A set for another version than
//! the document has now is dropped: the decorator has been told of the newer text, or is
//! about to be. Until it answers again the document moves the decorations with the edits.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Context, Entity, Global, SharedString, WeakEntity};
use xm_editor::{
    DecorationClicked, DecorationOwner, Document, Editor, InlineText, LineText, RangeDecoration,
};

use crate::{Workspace, language_id};

/// Where the decorations of decorators are laid among those of the IDE's own features:
/// over them.
const DECORATOR_ORDER: u8 = 100;

/// What a decorator is told about one of its documents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DocumentNews {
    /// The file at `path` is open as text. `language` is the id of its language, if known.
    Opened {
        path: PathBuf,
        language: Option<Arc<str>>,
    },
    /// The document's text, after it was opened and each time it changes: `version` is
    /// what [`set_decorations`] is given back, and only grows.
    Text { version: u64, text: String },
    /// The user clicked a text of the decorator's that has this action.
    Action(SharedString),
    /// The last news of a document: its decorations are gone.
    Closed,
}

type Decorates = Rc<dyn Fn(&Path, Option<&str>) -> bool>;
type Tell = Rc<dyn Fn(u64, DocumentNews, &mut App)>;

struct Decorator {
    owner: Arc<str>,
    decorates: Decorates,
    tell: Tell,
}

/// What one named set of a decorator draws on a document.
#[derive(Default)]
pub struct DocumentDecorations {
    pub ranges: Vec<RangeDecoration>,
    pub line_texts: Vec<LineText>,
    pub inline_texts: Vec<InlineText>,
}

/// A document some decorator was told is open, and the sets it has on it.
struct Decorated {
    owner: Arc<str>,
    id: u64,
    document: WeakEntity<Document>,
    sets: Vec<SharedString>,
}

/// The decorators and the documents they were told are open, in every window.
#[derive(Default)]
pub struct DecoratorRegistry {
    decorators: Vec<Decorator>,
    /// How many documents were opened so far: the next one's id.
    opened: u64,
    open: Vec<Decorated>,
}

impl Global for DecoratorRegistry {}

impl DecoratorRegistry {
    /// Adds a decorator called `owner` (a plugin's id): `decorates` says whether a file is
    /// its own, given its path and the id of its language, and `tell` is called with the
    /// id of a document and what there is to say about it.
    pub fn register(
        &mut self,
        owner: &str,
        decorates: impl Fn(&Path, Option<&str>) -> bool + 'static,
        tell: impl Fn(u64, DocumentNews, &mut App) + 'static,
    ) {
        self.decorators.push(Decorator {
            owner: owner.into(),
            decorates: Rc::new(decorates),
            tell: Rc::new(tell),
        });
    }

    /// The owners of the decorators, in registration order.
    pub fn owners(&self) -> impl Iterator<Item = &str> {
        self.decorators.iter().map(|decorator| &*decorator.owner)
    }

    fn open_document(&mut self, owner: &Arc<str>, document: &Entity<Document>) -> u64 {
        self.opened += 1;
        self.open.push(Decorated {
            owner: owner.clone(),
            id: self.opened,
            document: document.downgrade(),
            sets: Vec::new(),
        });
        self.opened
    }
}

fn set_owner(owner: &str, name: &str) -> DecorationOwner {
    DecorationOwner {
        order: DECORATOR_ORDER,
        name: format!("{owner}:{name}").into(),
    }
}

/// Takes what `owner` drew as the sets `names` away from a document, if it is still there.
fn remove_sets(document: &WeakEntity<Document>, owner: &str, names: &[SharedString], cx: &mut App) {
    let Some(document) = document.upgrade() else {
        return;
    };
    document.update(cx, |document, cx| {
        for name in names {
            let set = set_owner(owner, name);
            document.set_range_decorations(set.clone(), Vec::new(), cx);
            document.set_line_texts(set.clone(), Vec::new(), cx);
            document.set_inline_texts(set, Vec::new(), cx);
        }
    });
}

/// Forgets the decorators called `owner`, as when a plugin is unloaded, with everything
/// they drew. They are told nothing.
pub fn unregister_decorator(owner: &str, cx: &mut App) {
    let registry = cx.default_global::<DecoratorRegistry>();
    registry
        .decorators
        .retain(|decorator| &*decorator.owner != owner);
    let (gone, open) = std::mem::take(&mut registry.open)
        .into_iter()
        .partition(|open| &*open.owner == owner);
    registry.open = open;
    let gone: Vec<Decorated> = gone;
    for open in gone {
        remove_sets(&open.document, owner, &open.sets, cx);
    }
}

/// Forgets one document of `owner`, with what was drawn on it.
fn close_document(owner: &str, id: u64, cx: &mut App) {
    let registry = cx.default_global::<DecoratorRegistry>();
    let of = |open: &Decorated| &*open.owner == owner && open.id == id;
    if let Some(at) = registry.open.iter().position(of) {
        let open = registry.open.remove(at);
        remove_sets(&open.document, owner, &open.sets, cx);
    }
}

/// Replaces the set called `name` that `owner` has on the document `id`: `decorations` are
/// for the text it was told of as `version`. Dropped if the document has another version
/// by now or is not open for that decorator. A decoration that does not fit the text (past
/// its end, inside a character, a range that is empty or backwards) is left out.
pub fn set_decorations(
    owner: &str,
    id: u64,
    version: u64,
    name: &str,
    mut decorations: DocumentDecorations,
    cx: &mut App,
) {
    let registry = cx.default_global::<DecoratorRegistry>();
    let of = |open: &&mut Decorated| &*open.owner == owner && open.id == id;
    let Some(open) = registry.open.iter_mut().find(of) else {
        return;
    };
    let Some(document) = open.document.upgrade() else {
        return;
    };
    if document.read(cx).version() != version {
        return;
    }
    let buffer = document.read(cx).buffer().clone();
    let fits = |offset: usize| offset <= buffer.len() && buffer.clip_offset(offset) == offset;
    let lines = buffer.line_count();
    decorations
        .ranges
        .retain(|d| d.range.start < d.range.end && fits(d.range.start) && fits(d.range.end));
    decorations.line_texts.retain(|text| text.line < lines);
    decorations.inline_texts.retain(|text| fits(text.offset));
    let set = set_owner(owner, name);
    document.update(cx, |document, cx| {
        document.set_range_decorations(set.clone(), decorations.ranges, cx);
        document.set_line_texts(set.clone(), decorations.line_texts, cx);
        document.set_inline_texts(set, decorations.inline_texts, cx);
    });
    let registry = cx.default_global::<DecoratorRegistry>();
    let of = |open: &&mut Decorated| &*open.owner == owner && open.id == id;
    if let Some(open) = registry.open.iter_mut().find(of)
        && !open.sets.iter().any(|set| set.as_ref() == name)
    {
        open.sets.push(name.to_owned().into());
    }
}

/// Takes the set called `name` that `owner` has on the document `id` away, whatever the
/// text's version.
pub fn clear_decorations(owner: &str, id: u64, name: &str, cx: &mut App) {
    let registry = cx.default_global::<DecoratorRegistry>();
    let of = |open: &&Decorated| &*open.owner == owner && open.id == id;
    let Some(open) = registry.open.iter().find(of) else {
        return;
    };
    let document = open.document.clone();
    remove_sets(&document, owner, &[name.to_owned().into()], cx);
}

/// A document a decorator was told is open, as this workspace has it.
pub(crate) struct DecoratedFile {
    owner: Arc<str>,
    id: u64,
    path: PathBuf,
    document: Entity<Document>,
    /// The version of the text the decorator was last told of.
    seen: u64,
}

impl Workspace {
    /// Tells each decorator what changed among the open text files that are its own since
    /// it was last told: those that are closed, renamed or no longer its own are closed,
    /// the new ones opened, and the text of those that changed is sent. Called after every
    /// edit, when a file is opened, and every moment with the project's upkeep.
    pub(crate) fn sync_decorators(&mut self, cx: &mut Context<Self>) {
        let registry = cx.default_global::<DecoratorRegistry>();
        let decorators = registry.decorators.iter();
        let decorators: Vec<(Arc<str>, Decorates, Tell)> = decorators
            .map(|d| (d.owner.clone(), d.decorates.clone(), d.tell.clone()))
            .collect();
        if decorators.is_empty() && self.decorated.is_empty() {
            return;
        }
        let text_file = |file: &crate::file_tab::OpenFile| {
            let editor = self.editor_of(*file.views.first()?, cx)?;
            let document = editor.read(cx).document().clone();
            Some((file.path.clone(), language_id(&file.path, cx), document))
        };
        let files: Vec<_> = self.open_files.iter().filter_map(text_file).collect();

        let mut news: Vec<(Tell, u64, DocumentNews)> = Vec::new();
        let mut kept = Vec::new();
        for open in std::mem::take(&mut self.decorated) {
            let decorator = decorators.iter().find(|(owner, ..)| *owner == open.owner);
            let still = files.iter().any(|(path, language, document)| {
                let its =
                    |(_, decorates, _): &(_, Decorates, _)| decorates(path, language.as_deref());
                *path == open.path && *document == open.document && decorator.is_some_and(its)
            });
            if still {
                kept.push(open);
                continue;
            }
            close_document(&open.owner, open.id, cx);
            // A decorator that is gone is told nothing.
            news.extend(decorator.map(|(.., tell)| (tell.clone(), open.id, DocumentNews::Closed)));
        }
        for (owner, decorates, tell) in &decorators {
            for (path, language, document) in &files {
                if !decorates(path, language.as_deref()) {
                    continue;
                }
                let version = document.read(cx).version();
                let text = DocumentNews::Text {
                    version,
                    text: document.read(cx).buffer().text(),
                };
                let of = |open: &&mut DecoratedFile| open.owner == *owner && open.path == *path;
                match kept.iter_mut().find(of) {
                    Some(open) if open.seen == version => {}
                    Some(open) => {
                        open.seen = version;
                        news.push((tell.clone(), open.id, text));
                    }
                    None => {
                        let registry = cx.default_global::<DecoratorRegistry>();
                        let id = registry.open_document(owner, document);
                        kept.push(DecoratedFile {
                            owner: owner.clone(),
                            id,
                            path: path.clone(),
                            document: document.clone(),
                            seen: version,
                        });
                        let (path, language) = (path.clone(), language.clone());
                        let opened = DocumentNews::Opened { path, language };
                        news.push((tell.clone(), id, opened));
                        news.push((tell.clone(), id, text));
                    }
                }
            }
        }
        self.decorated = kept;
        for (tell, id, news) in news {
            tell(id, news, cx);
        }
    }

    /// A text with an action was clicked in `editor`: its decorator is told.
    pub(crate) fn decoration_clicked(
        &mut self,
        editor: &Entity<Editor>,
        clicked: &DecorationClicked,
        cx: &mut Context<Self>,
    ) {
        let document = editor.read(cx).document();
        // A decorator's sets are named `<owner>:<set>`.
        let of = |open: &&DecoratedFile| {
            let set = clicked.owner.name.strip_prefix(&*open.owner);
            open.document == *document && set.is_some_and(|set| set.starts_with(':'))
        };
        let Some(open) = self.decorated.iter().find(of) else {
            return;
        };
        let (owner, id) = (open.owner.clone(), open.id);
        let registry = cx.default_global::<DecoratorRegistry>();
        let decorator = registry.decorators.iter().find(|d| d.owner == owner);
        if let Some(tell) = decorator.map(|decorator| decorator.tell.clone()) {
            tell(id, DocumentNews::Action(clicked.action.clone()), cx);
        }
    }
}
