//! Decorators: features outside the workspace that decorate the text of open files.
//!
//! The editor draws decorations and does not know what they mean (`xm_editor`'s
//! `decorations`); the workspace knows which files are open. A decorator, such as a plugin,
//! says which files it decorates and is kept told of them through the
//! [`DecoratorRegistry`]: each such file open as text is a *document* with an id, and the
//! decorator hears that it was opened, its text and version each time it changes, which
//! of its lines are on screen, the action of a text or gutter marker of its own that was
//! clicked, and that it was closed
//! ([`DocumentNews`]). A file that is renamed is closed and opened again, and the documents
//! of a window are closed with it.
//!
//! A decorator answers when it likes, with [`set_decorations`]: a named set of its own on
//! one document, for the version of the text it worked on. A set for another version than
//! the document has now is dropped: the decorator has been told of the newer text, or is
//! about to be. Until it answers again the document moves the decorations with the edits.
//!
//! The gutter markers of all the sets of a decorator share one lane. The lane holds them
//! one set after another, and what each set put there is read back from the document, which
//! has moved it, when another set changes.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Context, Entity, Global, SharedString, WeakEntity};
use xm_editor::{
    DecorationClicked, DecorationOwner, Document, Editor, GutterMarker, GutterPlace, InlineText,
    LineText, MarkerLane, MarkerOwner, RangeDecoration,
};

use crate::pane::Pane;
use crate::{Workspace, language_id};

/// Where the decorations of decorators are laid among those of the IDE's own features:
/// over them, and their gutter lanes to the right.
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
    /// The lines of the document that are on screen, from `first` to `last`, the first
    /// line being 0: told once they are known and each time they change. With several tabs
    /// in front showing the document, from the first line of any to the last of any.
    Visible { first: usize, last: usize },
    /// The user clicked a text or marker of the decorator's that has this action.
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
    /// Each with the action a click on it has, if any.
    pub markers: Vec<(GutterMarker, Option<SharedString>)>,
}

/// A document some decorator was told is open, and the sets it has on it.
struct Decorated {
    owner: Arc<str>,
    id: u64,
    document: WeakEntity<Document>,
    /// In the order their markers are in the lane.
    sets: Vec<DrawnSet>,
}

/// A set that is drawn on a document.
struct DrawnSet {
    name: SharedString,
    /// The actions of its markers, one for each marker it has in the lane.
    actions: Vec<Option<SharedString>>,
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

    /// The sets `owner` has on the document `id`, if it is open.
    fn sets_of(&mut self, owner: &str, id: u64) -> Option<&mut Vec<DrawnSet>> {
        let mut open = self.open.iter_mut();
        let open = open.find(|open| &*open.owner == owner && open.id == id)?;
        Some(&mut open.sets)
    }
}

fn set_owner(owner: &str, name: &str) -> DecorationOwner {
    DecorationOwner {
        order: DECORATOR_ORDER,
        name: format!("{owner}:{name}").into(),
    }
}

fn lane(owner: &str) -> MarkerOwner {
    MarkerOwner {
        order: DECORATOR_ORDER,
        lane: MarkerLane::Own,
        name: owner.to_owned().into(),
    }
}

/// Takes the ranges and texts of the set `name` of `owner` away.
fn remove_texts(document: &mut Document, owner: &str, name: &str, cx: &mut Context<Document>) {
    let set = set_owner(owner, name);
    document.set_range_decorations(set.clone(), Vec::new(), cx);
    document.set_line_texts(set.clone(), Vec::new(), cx);
    document.set_inline_texts(set, Vec::new(), cx);
}

/// Puts `markers` in the lane of `owner` in place of those of the set `name`, which is added
/// to `sets` if it is new.
fn replace_markers(
    document: &mut Document,
    owner: &str,
    sets: &mut Vec<DrawnSet>,
    name: &str,
    markers: Vec<(GutterMarker, Option<SharedString>)>,
    cx: &mut Context<Document>,
) {
    let at = sets.iter().position(|set| set.name.as_ref() == name);
    let at = at.unwrap_or_else(|| {
        sets.push(DrawnSet {
            name: name.to_owned().into(),
            actions: Vec::new(),
        });
        sets.len() - 1
    });
    let start = sets[..at]
        .iter()
        .map(|set| set.actions.len())
        .sum::<usize>();
    let end = start + sets[at].actions.len();
    if start == end && markers.is_empty() {
        return;
    }
    let (markers, actions): (Vec<_>, Vec<_>) = markers.into_iter().unzip();
    let mut all = document.gutter_markers(lane(owner)).to_vec();
    all.splice(start..end, markers);
    sets[at].actions = actions;
    document.set_gutter_markers(lane(owner), all, cx);
}

/// Takes everything drawn on a document that is being forgotten, if it is still there.
fn erase(open: &Decorated, cx: &mut App) {
    let Some(document) = open.document.upgrade() else {
        return;
    };
    document.update(cx, |document, cx| {
        for set in &open.sets {
            remove_texts(document, &open.owner, &set.name, cx);
        }
        if open.sets.iter().any(|set| !set.actions.is_empty()) {
            document.set_gutter_markers(lane(&open.owner), Vec::new(), cx);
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
        erase(&open, cx);
    }
}

/// Forgets one document of `owner`, with what was drawn on it.
fn close_document(owner: &str, id: u64, cx: &mut App) {
    let registry = cx.default_global::<DecoratorRegistry>();
    let of = |open: &Decorated| &*open.owner == owner && open.id == id;
    if let Some(at) = registry.open.iter().position(of) {
        let open = registry.open.remove(at);
        erase(&open, cx);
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
    decorations
        .markers
        .retain(|(marker, _)| marker.line < lines);
    let set = set_owner(owner, name);
    let registry = cx.default_global::<DecoratorRegistry>();
    let mut sets = registry
        .sets_of(owner, id)
        .map(std::mem::take)
        .unwrap_or_default();
    document.update(cx, |document, cx| {
        document.set_range_decorations(set.clone(), decorations.ranges, cx);
        document.set_line_texts(set.clone(), decorations.line_texts, cx);
        document.set_inline_texts(set, decorations.inline_texts, cx);
        replace_markers(document, owner, &mut sets, name, decorations.markers, cx);
    });
    let registry = cx.default_global::<DecoratorRegistry>();
    if let Some(drawn) = registry.sets_of(owner, id) {
        *drawn = sets;
    }
}

/// Takes the set called `name` that `owner` has on the document `id` away, whatever the
/// text's version.
pub fn clear_decorations(owner: &str, id: u64, name: &str, cx: &mut App) {
    let registry = cx.default_global::<DecoratorRegistry>();
    let of = |open: &&mut Decorated| &*open.owner == owner && open.id == id;
    let Some(open) = registry.open.iter_mut().find(of) else {
        return;
    };
    let Some(document) = open.document.upgrade() else {
        return;
    };
    let mut sets = std::mem::take(&mut open.sets);
    document.update(cx, |document, cx| {
        remove_texts(document, owner, name, cx);
        replace_markers(document, owner, &mut sets, name, Vec::new(), cx);
    });
    let registry = cx.default_global::<DecoratorRegistry>();
    if let Some(drawn) = registry.sets_of(owner, id) {
        *drawn = sets;
    }
}

/// A document a decorator was told is open, as this workspace has it.
pub(crate) struct DecoratedFile {
    owner: Arc<str>,
    id: u64,
    path: PathBuf,
    document: Entity<Document>,
    /// The version of the text the decorator was last told of.
    seen: u64,
    /// The first and last line on screen the decorator was last told of.
    visible: Option<(usize, usize)>,
}

/// The first and last line of `document` on screen in the tabs in front of `panes`. `None`
/// if none shows it, or none was drawn yet.
fn lines_on_screen(
    panes: &[Entity<Pane>],
    document: &Entity<Document>,
    cx: &App,
) -> Option<(usize, usize)> {
    let editors = panes
        .iter()
        .filter_map(|pane| pane.read(cx).active_editor());
    let lines = editors.filter_map(|editor| {
        let editor = editor.read(cx);
        let lines = editor.visible_lines();
        (editor.document() == document && !lines.is_empty()).then(|| (lines.start, lines.end - 1))
    });
    lines.reduce(|all, lines| (all.0.min(lines.0), all.1.max(lines.1)))
}

impl Workspace {
    /// Tells each decorator what changed among the open text files that are its own since
    /// it was last told: those that are closed, renamed or no longer its own are closed,
    /// the new ones opened, the text of those that changed is sent, and so are the lines on
    /// screen of those where they changed. Called after every edit, when a file is opened,
    /// and every moment with the project's upkeep, which is what notices scrolling.
    pub(crate) fn sync_decorators(&mut self, cx: &mut Context<Self>) {
        // The files of the sources of suggestions are closed at the same moments.
        self.sync_suggestion_files(cx);
        let registry = cx.default_global::<DecoratorRegistry>();
        let decorators = registry.decorators.iter();
        let decorators: Vec<(Arc<str>, Decorates, Tell)> = decorators
            .map(|d| (d.owner.clone(), d.decorates.clone(), d.tell.clone()))
            .collect();
        if decorators.is_empty() && self.decorated.is_empty() {
            return;
        }
        let text_file = |file: &crate::file_tab::OpenFile| {
            let editor = self.editor_of(self.text_view(file, cx)?, cx)?;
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
                            visible: None,
                        });
                        let (path, language) = (path.clone(), language.clone());
                        let opened = DocumentNews::Opened { path, language };
                        news.push((tell.clone(), id, opened));
                        news.push((tell.clone(), id, text));
                    }
                }
            }
        }
        for open in &mut kept {
            let visible = lines_on_screen(&self.all_panes(), &open.document, cx);
            let decorator = decorators.iter().find(|(owner, ..)| *owner == open.owner);
            if let (Some((first, last)), Some((.., tell))) = (visible, decorator)
                && visible != open.visible
            {
                open.visible = visible;
                news.push((tell.clone(), open.id, DocumentNews::Visible { first, last }));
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
        // A lens of a language server, which is no decorator's.
        if clicked.owner == crate::lsp_code_lenses::owner() {
            return self.code_lens_clicked(&clicked.action, cx);
        }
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
        tell_action(&owner, id, clicked.action.clone(), cx);
    }

    /// The gutter was clicked in `editor`: if it was on a decorator's marker with an
    /// action, the decorator is told.
    pub(crate) fn marker_clicked(
        &mut self,
        editor: &Entity<Editor>,
        place: &GutterPlace,
        cx: &mut Context<Self>,
    ) {
        if place.owner.order != DECORATOR_ORDER {
            return;
        }
        let document = editor.read(cx).document().clone();
        let of = |open: &&DecoratedFile| {
            open.document == document && &*open.owner == place.owner.name.as_ref()
        };
        let Some(open) = self.decorated.iter().find(of) else {
            return;
        };
        let (owner, id) = (open.owner.clone(), open.id);
        // Of several markers on a line the first is the one drawn.
        let mut markers = document.read(cx).gutter_markers(place.owner.clone()).iter();
        let Some(at) = markers.position(|marker| marker.line == place.line) else {
            return;
        };
        let registry = cx.default_global::<DecoratorRegistry>();
        let of = |open: &&Decorated| open.owner == owner && open.id == id;
        let sets = registry.open.iter().find(of).map(|open| &open.sets);
        let mut actions = sets.into_iter().flatten().flat_map(|set| &set.actions);
        if let Some(action) = actions.nth(at).cloned().flatten() {
            tell_action(&owner, id, action, cx);
        }
    }

    /// The window is closing: its documents are closed for their decorators.
    pub(crate) fn close_decorated(&mut self, cx: &mut Context<Self>) {
        self.close_suggestion_files(cx);
        for open in std::mem::take(&mut self.decorated) {
            close_document(&open.owner, open.id, cx);
            let registry = cx.default_global::<DecoratorRegistry>();
            let decorator = registry.decorators.iter().find(|d| d.owner == open.owner);
            if let Some(tell) = decorator.map(|decorator| decorator.tell.clone()) {
                tell(open.id, DocumentNews::Closed, cx);
            }
        }
    }
}

fn tell_action(owner: &str, id: u64, action: SharedString, cx: &mut App) {
    let registry = cx.default_global::<DecoratorRegistry>();
    let decorator = registry.decorators.iter().find(|d| &*d.owner == owner);
    if let Some(tell) = decorator.map(|decorator| decorator.tell.clone()) {
        tell(id, DocumentNews::Action(action), cx);
    }
}
