//! Suggestions while typing: the features outside the workspace that give them, such as a
//! plugin, when they are asked, and what becomes of what they answer (decision-126).
//!
//! The editor shows a suggestion and does not know whose it is. A source registers with
//! [`register_suggestions`] and is told everything as [`SuggestionNews`]. When the user stops
//! typing for a moment, every source for the language of the file is asked with the whole text,
//! and answers when it likes with [`give_suggestion`]. The first that has something to show is
//! shown, and the others are told that they are no longer wanted. There is one request at a
//! time in the application, as there is one keyboard.
//!
//! The user writes on meanwhile. An answer that comes late is fitted to the text there is
//! (`suggestion_fit.rs`), and is dropped if it cannot be. The next request takes the place of
//! the one before, and moving the cursor or leaving the editor takes it back.
//!
//! A source is given text only here. It is never asked in a file of the IDE itself that can have
//! a secret, as that of a connector ([`OwnFiles`]). Nor is it asked where the editor shows no
//! suggestion (a text that is only read or compared), in a text without a file, one longer than
//! [`MAX_TEXT`], one that usually holds secrets or is left out with `suggestions.exclude`, by any
//! of its names, or while the suggestions are off. The first request about a file is the first
//! the source hears of it, and it is told when it can forget it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, AppContext, AsyncApp, Context, Entity, EntityId, Global, SharedString, Task, WeakEntity,
};
use xm_editor::{Editor, Suggestion, SuggestionFate};
use xm_project::{Excludes, OwnFiles};
use xm_settings::{
    FromValue, Kind, RegisterError, Setting, Settings, SettingsEvent, SettingsRegistry, Value,
    language_key,
};
use xm_text::Indentation;

use crate::asked_diagnostics::TYPING_PAUSE;
use crate::suggestion_fit::{GivenSuggestion, left_to_write};
use crate::{Notification, NotificationLevel, SessionStore, Workspace, language_id, notify};

const ENABLED_KEY: &str = "suggestions.enabled";
const PAUSED_KEY: &str = "suggestions.paused";
const EXCLUDE_KEY: &str = "suggestions.exclude";

/// The longest text that is given to a source, in bytes: it is copied whole for each request.
const MAX_TEXT: usize = 1024 * 1024;

/// The longest suggestion that is shown.
const MAX_SUGGESTION: usize = 64 * 1024;

/// Files that usually hold passwords or keys: what is typed there is given to nobody, unless
/// a pattern of the user's brings them back.
const SECRET_FILES: [&str; 27] = [
    ".env",
    ".env.*",
    "*.env",
    ".envrc",
    "*.pem",
    "*.key",
    "*.p8",
    "*.ppk",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    "id_dsa",
    ".netrc",
    ".pgpass",
    ".git-credentials",
    ".npmrc",
    ".pypirc",
    "*.tfvars",
    "credentials",
    "credentials.json",
    "secrets.json",
    "secrets.toml",
    "secrets.yaml",
    "secrets.yml",
    ".aws/",
    ".kube/",
    ".ssh/",
];

/// Registers the settings of the suggestions.
///
/// # Errors
/// If one of their keys is taken.
pub fn register_suggestion_settings(registry: &mut SettingsRegistry) -> Result<(), RegisterError> {
    registry.register(Setting {
        key: ENABLED_KEY.into(),
        kind: Kind::Bool,
        default: Value::Bool(true),
        description: "Whether plugins that suggest what to write next are asked while you type, \
                      and given the text of the file. A project can turn this off, but not on."
            .into(),
        per_language: true,
    })?;
    registry.register(Setting {
        key: PAUSED_KEY.into(),
        kind: Kind::Bool,
        default: Value::Bool(false),
        description: "Whether nothing is suggested while you type, whatever suggestions.enabled \
                      says, for any language. The command Toggle Suggestions While Typing \
                      changes this. A project can turn it on, but not off."
            .into(),
        per_language: false,
    })?;
    registry.register(Setting {
        key: EXCLUDE_KEY.into(),
        kind: Kind::List,
        default: Value::List(Vec::new()),
        description: "Files whose text is not given to plugins that suggest what to write: \
                      patterns as in a .gitignore, from each folder of the project. They are \
                      added to those that usually hold secrets, such as .env, private keys and \
                      .npmrc: a pattern starting with ! brings one back. Those of a project are \
                      added to yours, and bring nothing back."
            .into(),
        per_language: false,
    })
}

/// A question to the sources of suggestions: what to write at a place of a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuggestionAsk {
    /// What [`give_suggestion`] is given back. A later one is greater.
    pub request: u64,
    /// The file, until [`SuggestionNews::FileClosed`]: the same in every window that has it.
    pub file: u64,
    /// On the machine that the window works on, as `root` is.
    pub path: PathBuf,
    /// The id of its language, if known.
    pub language: Option<Arc<str>>,
    /// The folder of the project it is in.
    pub root: Option<PathBuf>,
    /// Greater for each text of the file.
    pub version: u64,
    pub text: Arc<str>,
    /// The offset in it where the cursor is.
    pub cursor: usize,
    pub tab_size: usize,
    /// The indentation of the text, one level of which is `tab_size` spaces if it is of them.
    pub insert_spaces: bool,
}

/// What a source of suggestions is told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SuggestionNews {
    Asked(SuggestionAsk),
    /// The answer to this request is no longer wanted.
    Unwanted(u64),
    /// What became of the suggestion given for this request. The bytes of an accepted part are
    /// those of the text that was given.
    Became(u64, SuggestionFate),
    /// The source is asked no more about this file.
    FileClosed(u64),
}

type Suggests = Rc<dyn Fn(Option<&str>) -> bool>;
type Tell = Rc<dyn Fn(SuggestionNews, &mut App)>;

struct Source {
    owner: Arc<str>,
    suggests: Suggests,
    tell: Tell,
}

/// One of the names of a file, which links give it several of, and the folder of the project
/// that this one is in.
struct Name {
    path: PathBuf,
    folder: Option<PathBuf>,
}

/// A file some source was asked about.
struct AskedFile {
    id: u64,
    /// As its tabs have it.
    path: PathBuf,
    /// Every name it is known by.
    names: Vec<Name>,
    /// Whether it is on this machine: a path of another one is another file.
    is_here: bool,
    language: Option<Arc<str>>,
    project: Option<Arc<Path>>,
    /// The workspaces it was asked in, which still have it open.
    workspaces: HashSet<EntityId>,
    /// The sources that were asked.
    sources: HashSet<Arc<str>>,
    /// The text that was given last: the document, its version there, and the one it was
    /// given with. Two windows can have the file with other texts.
    text: Option<(EntityId, u64)>,
    version: u64,
}

/// The request that waits for an answer.
struct Asked {
    request: u64,
    file: u64,
    editor: WeakEntity<Editor>,
    /// The version of the editor's document, its text and the place of the cursor.
    version: u64,
    text: Arc<str>,
    cursor: usize,
    /// The sources that have not answered.
    waiting: Vec<Arc<str>>,
}

/// A suggestion that an editor took and whose end was not told yet.
struct Given {
    request: u64,
    file: u64,
    owner: Arc<str>,
    editor: WeakEntity<Editor>,
    /// How many bytes of it were in the text already.
    written: usize,
}

/// The sources of suggestions, what they were asked and what they gave.
#[derive(Default)]
struct Suggestions {
    sources: Vec<Source>,
    /// The last id given to a request, a file or a version.
    last: u64,
    files: Vec<AskedFile>,
    asked: Option<Asked>,
    given: Vec<Given>,
    follows_settings: bool,
}

impl Global for Suggestions {}

impl Suggestions {
    fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }
}

/// Adds a source of suggestions called `owner` (a plugin's id), asked in the files written in a
/// language, given by its id if it is known, that `suggests` says. `tell` is called with all
/// there is to say to it.
pub fn register_suggestions(
    owner: &str,
    suggests: impl Fn(Option<&str>) -> bool + 'static,
    tell: impl Fn(SuggestionNews, &mut App) + 'static,
    cx: &mut App,
) {
    let all = cx.default_global::<Suggestions>();
    all.sources.push(Source {
        owner: owner.into(),
        suggests: Rc::new(suggests),
        tell: Rc::new(tell),
    });
    if std::mem::replace(&mut all.follows_settings, true) {
        return;
    }
    if let Some(settings) = Settings::global(cx) {
        cx.subscribe(&settings, |_, event, cx| {
            if let SettingsEvent::Changed { keys, .. } = event
                && keys.iter().any(|key| key.contains("suggestions."))
            {
                close_unwanted_files(cx);
            }
        })
        .detach();
    }
}

/// Forgets the source called `owner`, as when a plugin is unloaded, with what it suggested. It
/// is told nothing.
pub fn unregister_suggestions(owner: &str, cx: &mut App) {
    let all = cx.default_global::<Suggestions>();
    all.sources.retain(|source| &*source.owner != owner);
    if let Some(asked) = &mut all.asked {
        asked.waiting.retain(|it| &**it != owner);
    }
    for file in &mut all.files {
        file.sources.remove(owner);
    }
    end_given(|given| &*given.owner == owner, cx);
}

fn tell(owner: &str, news: SuggestionNews, cx: &mut App) {
    let all = cx.default_global::<Suggestions>();
    let source = all.sources.iter().find(|it| &*it.owner == owner);
    if let Some(tell) = source.map(|it| it.tell.clone()) {
        tell(news, cx);
    }
}

/// Takes the request that waits back.
fn take_back(cx: &mut App) {
    if let Some(asked) = cx.default_global::<Suggestions>().asked.take() {
        for owner in asked.waiting {
            tell(&owner, SuggestionNews::Unwanted(asked.request), cx);
        }
    }
}

/// Ends the suggestions `which`, and takes away those that are shown. Told here and not when
/// their editors say it: one may be gone, and what is told next is to come after.
fn end_given(which: impl Fn(&Given) -> bool, cx: &mut App) {
    let given = std::mem::take(&mut cx.default_global::<Suggestions>().given);
    let (ended, kept) = given.into_iter().partition(which);
    cx.default_global::<Suggestions>().given = kept;
    let ended: Vec<Given> = ended;
    for Given {
        request,
        owner,
        editor,
        ..
    } in ended
    {
        let gone = SuggestionNews::Became(request, SuggestionFate::Gone);
        tell(&owner, gone, cx);
        let _ = editor.update(cx, |editor, cx| editor.clear_suggestion(cx));
    }
}

/// Ends the suggestions whose editor is gone, as when its tab was closed: it says nothing.
fn end_lost(cx: &mut App) {
    end_given(|given| given.editor.upgrade().is_none(), cx);
}

/// Answers the request `request` for the source `owner`, with a suggestion or with none.
/// Dropped if it is no longer wanted. One that does not fit the text any more is gone.
pub fn give_suggestion(
    owner: &str,
    request: u64,
    suggestion: Option<GivenSuggestion>,
    cx: &mut App,
) {
    let all = cx.default_global::<Suggestions>();
    let Some(asked) = all.asked.as_mut().filter(|it| it.request == request) else {
        return;
    };
    let Some(at) = asked.waiting.iter().position(|it| &**it == owner) else {
        return;
    };
    let owner = asked.waiting.remove(at);
    let (file, editor, text) = (asked.file, asked.editor.clone(), asked.text.clone());
    if asked.waiting.is_empty() {
        all.asked = None;
    }
    let Some(suggestion) = suggestion else {
        return;
    };
    let Some(written) = show(&editor, request, suggestion, &text, cx) else {
        return tell(
            &owner,
            SuggestionNews::Became(request, SuggestionFate::Gone),
            cx,
        );
    };
    cx.default_global::<Suggestions>().given.push(Given {
        request,
        file,
        owner,
        editor,
        written,
    });
    take_back(cx);
}

/// Shows what is left to write of `given`, for the text `asked`, in the editor as it is now.
/// Returns how much of it is written already, if it is taken.
fn show(
    editor: &WeakEntity<Editor>,
    request: u64,
    given: GivenSuggestion,
    asked: &str,
    cx: &mut App,
) -> Option<usize> {
    if given.text.len() > MAX_SUGGESTION {
        return None;
    }
    editor.upgrade()?.update(cx, |editor, cx| {
        let place = editor.suggestion_place()?;
        let document = editor.document().read(cx);
        let version = document.version();
        let now = document.buffer().text();
        let (left, over) = left_to_write(&given, asked, &now, place)?;
        let suggestion = Suggestion {
            id: request,
            version,
            place,
            text: given.text[left.clone()].to_owned(),
            over,
        };
        editor.show_suggestion(suggestion, cx).then_some(left.start)
    })
}

/// Whether the file in the editor `view` is one of the IDE itself that can have a secret.
async fn is_own(workspace: &WeakEntity<Workspace>, view: EntityId, cx: &mut AsyncApp) -> bool {
    let looked = workspace.update(cx, |workspace, cx| {
        let mut files = workspace.open_files.iter();
        let file = files.find(|it| workspace.files.is_local() && it.views.contains(&view))?;
        let (path, sessions) = (file.path.clone(), SessionStore::folder(cx));
        Some(cx.background_spawn(async move { OwnFiles::new(sessions.as_deref()).has(&path) }))
    });
    match looked {
        Ok(Some(looked)) => looked.await,
        _ => false,
    }
}

/// Whether text of the file called `names` may be given to a source. The project has a say, but
/// only to refuse: a folder that was just opened must not have more given than the user lets.
fn may_be_given(names: &[Name], language: Option<&str>, project: Option<&Path>, cx: &App) -> bool {
    let Some(settings) = Settings::global(cx) else {
        return true;
    };
    let settings = settings.read(cx);
    // It may refuse: its file is on a disk that did not answer yet.
    if project.is_some_and(|it| !settings.is_known(it)) {
        return false;
    }
    // What one file says for the language or, without that, for all.
    let says = |place: Option<&Path>| {
        let own = language.and_then(|it| settings.set_in(&language_key(it, ENABLED_KEY), place));
        let value = own.or_else(|| settings.set_in(ENABLED_KEY, place));
        value.and_then(bool::from_value)
    };
    let refuses = |place: Option<&Path>| {
        let paused = settings.set_in(PAUSED_KEY, place);
        paused.and_then(bool::from_value) == Some(true) || says(place) == Some(false)
    };
    let is_off = refuses(None) || project.is_some_and(|it| refuses(Some(it)));

    let patterns = |place: Option<&Path>| {
        let patterns = settings.set_in(EXCLUDE_KEY, place);
        let patterns = patterns.and_then(Vec::<String>::from_value);
        patterns.unwrap_or_default()
    };
    let secrets = SECRET_FILES.map(str::to_owned);
    let (users, projects) = (patterns(None), project.map(|it| patterns(Some(it))));
    let all = [&secrets[..], &users].concat();
    // A folder of secrets can be opened itself, or one inside it.
    let folders = secrets.iter().filter(|it| it.ends_with('/'));
    let brought_back = users.iter().filter(|it| it.starts_with('!'));
    let above: Vec<_> = folders.chain(brought_back).cloned().collect();
    let is_left_out = |Name { path, folder }: &Name| {
        // Outside the project, from the top of the disk.
        let top = path.ancestors().last().unwrap_or(path);
        let root = folder.as_deref().unwrap_or(top);
        let leaves_out = |patterns: &[String]| Excludes::new(root, patterns).excludes(path, false);
        Excludes::new(top, &above).excludes(root, true)
            || leaves_out(&all)
            || projects.as_deref().is_some_and(leaves_out)
    };
    !is_off && !names.iter().any(is_left_out)
}

/// Closes the files that no window has any more, or whose text the settings no longer let be
/// given, with what was asked and suggested in them.
fn close_unwanted_files(cx: &mut App) {
    let files = std::mem::take(&mut cx.default_global::<Suggestions>().files);
    let (kept, closed): (Vec<_>, Vec<_>) = files.into_iter().partition(|file| {
        let (language, project) = (file.language.as_deref(), file.project.as_deref());
        !file.workspaces.is_empty() && may_be_given(&file.names, language, project, cx)
    });
    cx.default_global::<Suggestions>().files = kept;
    for file in closed {
        let all = cx.default_global::<Suggestions>();
        if all.asked.as_ref().is_some_and(|it| it.file == file.id) {
            take_back(cx);
        }
        end_given(|given| given.file == file.id, cx);
        for owner in &file.sources {
            tell(owner, SuggestionNews::FileClosed(file.id), cx);
        }
    }
}

impl Workspace {
    /// The text of `editor` changed: if the user wrote there, the sources are asked when they
    /// stop for a moment.
    pub(crate) fn suggest_after_pause(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        if cx.default_global::<Suggestions>().sources.is_empty() {
            return;
        }
        let at = |editor: &Editor, cx: &App| {
            let place = editor.suggestion_place()?;
            Some((place, editor.document().read(cx).version()))
        };
        let Some(typed) = at(editor.read(cx), cx) else {
            return self.stop_suggesting(editor, cx);
        };
        let (view, editor) = (editor.entity_id(), editor.downgrade());
        let asking = cx.spawn(async move |workspace, cx| {
            cx.background_executor().timer(TYPING_PAUSE).await;
            // Whatever the settings say: these are no files of a project.
            if is_own(&workspace, view, cx).await {
                return;
            }
            let _ = workspace.update(cx, |workspace, cx| {
                let Some(editor) = editor.upgrade() else {
                    return;
                };
                match at(editor.read(cx), cx) == Some(typed) {
                    true => workspace.ask_for_suggestion(&editor, typed, cx),
                    // The cursor went elsewhere.
                    false => workspace.stop_suggesting(&editor, cx),
                }
            });
        });
        self.suggesting = Some((view, asking));
    }

    /// Nothing is to be suggested in `editor`: what was asked for it is taken back.
    pub(crate) fn stop_suggesting(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        // Another editor may show the text that the user writes in.
        let waits = self.suggesting.as_ref();
        if waits.is_some_and(|(view, _)| *view == editor.entity_id()) {
            self.suggesting = None;
        }
        let asked = cx.default_global::<Suggestions>().asked.as_ref();
        if asked.is_some_and(|it| it.editor == *editor) {
            take_back(cx);
        }
    }

    /// The cursor of `editor` may have moved: without typing, what was asked is for another
    /// place.
    pub(crate) fn check_asked_suggestion(
        &mut self,
        editor: &Entity<Editor>,
        cx: &mut Context<Self>,
    ) {
        let asked = cx.default_global::<Suggestions>().asked.as_ref();
        let Some(asked) = asked.filter(|it| it.editor == *editor) else {
            return;
        };
        let (version, cursor) = (asked.version, asked.cursor);
        let editor_now = editor.read(cx);
        let is_same_text = editor_now.document().read(cx).version() == version;
        if is_same_text && editor_now.suggestion_place() != Some(cursor) {
            self.stop_suggesting(editor, cx);
        }
    }

    /// Asks every source for the language of the file in `editor` what to write at `cursor`,
    /// in the version of its text that has it there.
    fn ask_for_suggestion(
        &mut self,
        editor: &Entity<Editor>,
        (cursor, version): (usize, u64),
        cx: &mut Context<Self>,
    ) {
        take_back(cx);
        let view = editor.entity_id();
        let mut files = self.open_files.iter();
        let Some(file) = files.find(|file| file.views.contains(&view)) else {
            return;
        };
        let (path, project) = (file.path.clone(), self.settings_project.clone());
        // Until it is known where it leads, it may be a link to a secret. On another machine
        // that nothing is there may also be a connection that failed: it is asked again.
        let is_here = self.files.is_local();
        let known = |it: &Self| {
            let real = it.real_paths.get(&path).cloned();
            real.filter(|real| is_here || real.is_some())
        };
        if known(self).is_none() {
            self.learn_real_path(&path, cx);
        }
        let Some(real) = known(self) else {
            return;
        };
        let spelled = self.path_in_project(&path).unwrap_or(&path).to_path_buf();
        let folder_of = |path: &Path| {
            let project = self.project.as_ref()?;
            let folder = project.folder_of(path)?;
            Some(project.entry(folder).path().to_path_buf())
        };
        let names = [Some(path.clone()), Some(spelled.clone()), real].into_iter();
        let name = |path: PathBuf| Name {
            folder: folder_of(&path),
            path,
        };
        let names: Vec<_> = names.flatten().map(name).collect();
        let root = folder_of(&spelled);
        let language = language_id(&path, cx);
        let document = editor.read(cx).document().clone();
        if document.read(cx).buffer().len() > MAX_TEXT
            || !may_be_given(&names, language.as_deref(), project.as_deref(), cx)
        {
            return;
        }
        let sources = cx.default_global::<Suggestions>().sources.iter();
        let sources: Vec<(Arc<str>, Suggests)> = sources
            .map(|it| (it.owner.clone(), it.suggests.clone()))
            .collect();
        let sources = sources.into_iter();
        let owners: Vec<_> = sources
            .filter(|(_, suggests)| suggests(language.as_deref()))
            .map(|(owner, _)| owner)
            .collect();
        if owners.is_empty() {
            return;
        }
        let text: Arc<str> = document.read(cx).buffer().text().into();
        let (tab_size, insert_spaces) = match document.read(cx).indentation() {
            Indentation::Spaces(spaces) => (spaces, true),
            Indentation::Tab => (editor.read(cx).options().tab_size, false),
        };
        let workspace = cx.entity_id();

        let all = cx.default_global::<Suggestions>();
        let is_it = |it: &AskedFile| {
            it.path == path && (it.is_here && is_here || it.workspaces.contains(&workspace))
        };
        let at = all.files.iter().position(is_it).unwrap_or_else(|| {
            let id = all.next();
            all.files.push(AskedFile {
                id,
                path,
                names: Vec::new(),
                is_here,
                language: None,
                project: None,
                workspaces: HashSet::new(),
                sources: HashSet::new(),
                text: None,
                version: 0,
            });
            all.files.len() - 1
        });
        let (request, next) = (all.next(), all.next());
        let file = &mut all.files[at];
        file.names = names;
        file.language = language.clone();
        file.project = project;
        file.workspaces.insert(workspace);
        file.sources.extend(owners.iter().cloned());
        let its_text = Some((document.entity_id(), version));
        if file.text != its_text {
            (file.text, file.version) = (its_text, next);
        }
        let ask = SuggestionAsk {
            request,
            file: file.id,
            path: spelled,
            language,
            root,
            version: file.version,
            text: text.clone(),
            cursor,
            tab_size,
            insert_spaces,
        };
        all.asked = Some(Asked {
            request,
            file: ask.file,
            editor: editor.downgrade(),
            version,
            text,
            cursor,
            waiting: owners.clone(),
        });
        for owner in owners {
            tell(&owner, SuggestionNews::Asked(ask.clone()), cx);
        }
    }

    /// What became of the suggestion that an editor was given as `request`, for its source.
    pub(crate) fn suggestion_became(
        &mut self,
        request: u64,
        fate: SuggestionFate,
        cx: &mut Context<Self>,
    ) {
        use SuggestionFate::{Accepted, AcceptedPart, Gone, Rejected};
        // Sent away with Escape, it is not to come back at the end of the pause. If the user
        // wrote something else, the edit that comes after this starts another.
        if fate == Rejected {
            self.suggesting = None;
        }
        let all = cx.default_global::<Suggestions>();
        let Some(at) = all.given.iter().position(|it| it.request == request) else {
            return;
        };
        let (owner, written) = (all.given[at].owner.clone(), all.given[at].written);
        let fate = match fate {
            AcceptedPart(more) => AcceptedPart(written + more),
            fate => fate,
        };
        if matches!(fate, Accepted | Rejected | Gone) {
            all.given.remove(at);
        }
        tell(&owner, SuggestionNews::Became(request, fate), cx);
    }

    /// The files of this window may be others now: the sources are told of those that are
    /// closed.
    pub(crate) fn sync_suggestion_files(&mut self, cx: &mut Context<Self>) {
        end_lost(cx);
        let workspace = cx.entity_id();
        let files = cx.default_global::<Suggestions>().files.iter();
        let its = files.filter(|it| it.workspaces.contains(&workspace));
        let its: Vec<_> = its.map(|it| (it.id, it.path.clone())).collect();
        let is_open = |path: &Path| {
            let mut open = self.open_files.iter().filter(|it| it.path == path);
            open.any(|it| self.text_view(it, cx).is_some())
        };
        let closed: Vec<_> = its.into_iter().filter(|(_, path)| !is_open(path)).collect();
        if closed.is_empty() {
            return;
        }
        for file in &mut cx.default_global::<Suggestions>().files {
            if closed.iter().any(|(id, _)| *id == file.id) {
                file.workspaces.remove(&workspace);
            }
        }
        close_unwanted_files(cx);
    }

    /// The window is closing: its files are closed for the sources.
    pub(crate) fn close_suggestion_files(&mut self, cx: &mut Context<Self>) {
        end_lost(cx);
        let workspace = cx.entity_id();
        for file in &mut cx.default_global::<Suggestions>().files {
            file.workspaces.remove(&workspace);
        }
        close_unwanted_files(cx);
    }

    /// Whether anything gives suggestions, for the command that turns them off to be there.
    pub(crate) fn has_suggestion_sources(&self, cx: &App) -> bool {
        let all = cx.try_global::<Suggestions>();
        all.is_some_and(|it| !it.sources.is_empty())
    }

    /// Toggle Suggestions While Typing: a switch above the other settings, which stay as the
    /// user wrote them. So off is off everywhere, and on is what there was.
    pub(crate) fn toggle_suggestions(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = Settings::global(cx) else {
            return;
        };
        let was_paused = settings.read(cx).get(PAUSED_KEY, None) == Some(true);
        let written = settings.update(cx, |settings, cx| {
            let paused = (!was_paused).then_some(Value::Bool(true));
            settings.set(PAUSED_KEY, paused.as_ref(), None, cx)?;
            // After the write, which reads the file: as it is now.
            let is_on = are_on_somewhere(settings);
            if !is_on && !was_paused {
                settings.set(PAUSED_KEY, None, None, cx)?;
            }
            Ok::<_, String>(is_on)
        });
        let (level, text) = match written {
            Ok(false) => (
                NotificationLevel::Info,
                format!("Suggestions are off in your settings: {ENABLED_KEY} turns them on."),
            ),
            Ok(true) if was_paused => (
                NotificationLevel::Info,
                "Plugins suggest what to write again, where the settings let them.".to_owned(),
            ),
            Ok(true) => (
                NotificationLevel::Info,
                "Nothing is suggested while you type now.".to_owned(),
            ),
            Err(error) => {
                let text = format!("The setting could not be written: {error}.");
                (NotificationLevel::Error, text)
            }
        };
        notify(Notification::new(level, "Suggestions", text), cx);
    }
}

/// Whether the user's settings have the suggestions on, for all or for some language.
fn are_on_somewhere(settings: &Settings) -> bool {
    let is_on = |(key, value): (&SharedString, &Value)| {
        let is_it = key.starts_with("languages.") && key.ends_with(&format!(".{ENABLED_KEY}"));
        is_it && bool::from_value(value) == Some(true)
    };
    let said = settings.said_by_user().unwrap_or_default();
    settings.get(ENABLED_KEY, None) != Some(false) || said.iter().any(is_on)
}

/// The wait for a pause in typing, of a [`Workspace`], and the editor it is in.
pub(crate) type Suggesting = Option<(EntityId, Task<()>)>;

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::ops::Range;

    use gpui::{TestAppContext, VisualTestContext};
    use xm_editor::{AcceptSuggestion, AcceptSuggestionWord};
    use xm_settings::PROJECT_FILE;

    use super::SuggestionFate::{Accepted, AcceptedPart, Gone, Rejected, Shown};
    use super::*;
    use crate::tests::{
        TestFolder, open_workspace, pass_time, told, use_files_elsewhere, use_slow_files,
    };
    use crate::{LanguageIdRegistry, ToggleSuggestions, init_settings};

    type Heard = Rc<RefCell<Vec<(&'static str, SuggestionNews)>>>;

    /// A source for files in `languages`, or for all, and what it hears.
    fn source(
        name: &'static str,
        languages: &'static [&str],
        heard: &Heard,
        cx: &mut VisualTestContext,
    ) {
        let heard = heard.clone();
        let suggests = |language: Option<&str>| {
            languages.is_empty() || language.is_some_and(|it| languages.contains(&it))
        };
        let tell = move |news, _: &mut App| heard.borrow_mut().push((name, news));
        cx.update(|_, cx| register_suggestions(name, suggests, tell, cx));
    }

    /// A folder with `files`, each `one`, open in a window with the settings `settings`.
    fn open<'a>(
        name: &str,
        files: &[&str],
        settings: &str,
        cx: &'a mut TestAppContext,
    ) -> (TestFolder, Entity<Workspace>, &'a mut VisualTestContext) {
        let folder = TestFolder::new(name, files);
        for file in files {
            std::fs::write(folder.0.join(file), "one\n").unwrap();
        }
        let user = folder.0.join("user.toml");
        std::fs::write(&user, settings).unwrap();
        cx.update(|cx| {
            let mut registry = SettingsRegistry::default();
            register_suggestion_settings(&mut registry).unwrap();
            init_settings(registry, Some(user), cx);
            let languages = cx.default_global::<LanguageIdRegistry>();
            languages.register("acme", "rust", |name| name.ends_with(".rs").then_some(1));
        });
        let (workspace, cx) = open_workspace(cx);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(&folder.0, window, cx).unwrap();
        });
        (folder, workspace, cx)
    }

    /// Opens a file with the keyboard in it and types `text` at its start.
    fn type_in(
        path: &Path,
        text: &str,
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Entity<Editor> {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(path, window, cx);
        });
        cx.run_until_parked();
        cx.simulate_input(text);
        cx.run_until_parked();
        workspace.read_with(cx, |it, cx| it.active_editor(cx).unwrap())
    }

    fn pause(cx: &mut VisualTestContext) {
        cx.executor().advance_clock(TYPING_PAUSE);
        cx.run_until_parked();
    }

    /// The only thing that was heard, a request.
    fn asked(heard: &Heard) -> SuggestionAsk {
        match heard.take().as_slice() {
            [(_, SuggestionNews::Asked(ask))] => ask.clone(),
            other => panic!("{other:?}"),
        }
    }

    fn give(
        owner: &str,
        request: u64,
        range: Range<usize>,
        text: &str,
        cx: &mut VisualTestContext,
    ) {
        let text = text.to_owned();
        let given = GivenSuggestion { range, text };
        cx.update(|_, cx| give_suggestion(owner, request, Some(given), cx));
        cx.run_until_parked();
    }

    fn suggested(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Option<String> {
        editor.read_with(cx, |it, _| it.suggested_text().map(str::to_owned))
    }

    #[gpui::test]
    fn a_source_is_asked_after_a_pause_and_told_what_became_of_its_suggestion(
        cx: &mut TestAppContext,
    ) {
        let (folder, workspace, cx) = open("suggestions-asked", &["a.rs"], "", cx);
        let heard = Heard::default();
        source("acme.guess", &["rust"], &heard, cx);
        let path = folder.0.join("a.rs");
        let editor = type_in(&path, "l", &workspace, cx);
        // Each key starts the wait again.
        cx.executor().advance_clock(TYPING_PAUSE / 2);
        cx.simulate_input("et");
        cx.executor().advance_clock(TYPING_PAUSE / 2);
        cx.run_until_parked();
        assert_eq!(heard.take(), []);
        pause(cx);
        let ask = asked(&heard);
        assert_eq!((&*ask.text, ask.cursor), ("letone\n", 3));
        // As the project spells it, which is where it really is.
        let real = folder.0.canonicalize().unwrap();
        assert_eq!(
            (&ask.root, ask.path),
            (&Some(real.clone()), real.join("a.rs"))
        );
        assert_eq!(ask.language.as_deref(), Some("rust"));

        // The user writes on, and the answer is for what there was: what is left is shown.
        let (request, file) = (ask.request, ask.file);
        cx.simulate_input(" a");
        give("acme.guess", request, 0..3, "let a = 1;\nlet b", cx);
        assert_eq!(suggested(&editor, cx).as_deref(), Some(" = 1;\nlet b"));
        let became = |request, fate| ("acme.guess", SuggestionNews::Became(request, fate));
        assert_eq!(heard.take(), [became(request, Shown)]);
        // It is not asked again while there is one, and a part is counted from its start.
        cx.dispatch_action(AcceptSuggestionWord);
        pause(cx);
        assert_eq!(heard.take(), [became(request, AcceptedPart(7))]);
        cx.dispatch_action(AcceptSuggestion);
        cx.run_until_parked();
        assert_eq!(heard.take(), [became(request, Accepted)]);
        pause(cx);
        let next = asked(&heard);
        assert_eq!(&*next.text, "let a = 1;\nlet bone\n");
        assert!(next.file == file && next.version > ask.version && next.request > request);

        // One that does not fit what was written since is not shown. Nor is a second answer.
        cx.simulate_input("y");
        give("acme.guess", next.request, 16..16, "z", cx);
        assert_eq!(heard.take(), [became(next.request, Gone)]);
        give("acme.guess", next.request, 16..16, "yz", cx);
        assert_eq!((suggested(&editor, cx), heard.take()), (None, vec![]));

        // Sent away it does not come back at the end of the pause that was going.
        pause(cx);
        let ask = asked(&heard);
        cx.simulate_input("x");
        give("acme.guess", ask.request, 17..17, "xz", cx);
        assert_eq!(suggested(&editor, cx).as_deref(), Some("z"));
        cx.dispatch_action(xm_editor::ClosePopup);
        pause(cx);
        let ends = [became(ask.request, Shown), became(ask.request, Rejected)];
        assert_eq!(heard.take(), ends);
        cx.simulate_input("v");
        // And something else written is a no.
        pause(cx);
        let ask = asked(&heard);
        give("acme.guess", ask.request, 19..19, "z", cx);
        cx.simulate_input("w");
        cx.run_until_parked();
        let ends = [became(ask.request, Shown), became(ask.request, Rejected)];
        assert_eq!(heard.take(), ends);
    }

    #[gpui::test]
    fn an_answer_goes_around_the_bracket_that_came_by_itself(cx: &mut TestAppContext) {
        let (folder, workspace, cx) = open("suggestions-around", &["a.rs"], "", cx);
        let heard = Heard::default();
        source("acme.guess", &[], &heard, cx);
        let editor = type_in(&folder.0.join("a.rs"), "", &workspace, cx);
        editor.update(cx, |editor, cx| {
            editor.jump_to(xm_text::Selection::cursor(4), cx)
        });
        let became = |request, fate| ("acme.guess", SuggestionNews::Became(request, fate));
        let text = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |it, cx| it.document().read(cx).buffer().text())
        };
        cx.simulate_input("f");
        pause(cx);
        // Asked before the bracket, and answered after it: the half that came is said too.
        let ask = asked(&heard);
        cx.simulate_input("(");
        assert_eq!(text(cx), "one\nf()");
        give("acme.guess", ask.request, 5..5, "(a, b);", cx);
        assert_eq!(suggested(&editor, cx).as_deref(), Some("a, b);"));
        cx.simulate_input("a");
        cx.dispatch_action(AcceptSuggestionWord);
        assert_eq!(text(cx), "one\nf(a,)");
        cx.dispatch_action(AcceptSuggestion);
        cx.run_until_parked();
        assert_eq!(text(cx), "one\nf(a, b);");
        let fates = [Shown, AcceptedPart(3), Accepted];
        assert_eq!(heard.take(), fates.map(|fate| became(ask.request, fate)));

        // In place of the whole line. One that would take the bracket away is not shown.
        for (given, shown) in [("g(x) {\n}", Some("x) {\n}")), ("g(x", None)] {
            cx.simulate_keystrokes("enter");
            cx.simulate_input("g(");
            pause(cx);
            let ask = asked(&heard);
            let line = ask.cursor - 2..ask.cursor + 1;
            assert_eq!(&ask.text[line.clone()], "g()");
            give("acme.guess", ask.request, line, given, cx);
            assert_eq!(suggested(&editor, cx).as_deref(), shown);
            let fate = if shown.is_some() { Shown } else { Gone };
            assert_eq!(heard.take(), [became(ask.request, fate)]);
            cx.dispatch_action(xm_editor::ClosePopup);
            heard.take();
        }
    }

    #[gpui::test]
    fn an_answer_is_taken_back_when_the_cursor_goes_away_or_another_source_had_one(
        cx: &mut TestAppContext,
    ) {
        let (folder, workspace, cx) = open("suggestions-back", &["a.rs", "b.txt"], "", cx);
        let heard = Heard::default();
        source("acme.one", &[], &heard, cx);
        source("acme.two", &["rust"], &heard, cx);
        let owners = |heard: &Heard| {
            let heard = heard.take().into_iter();
            let asked = heard.map(|(owner, news)| match news {
                SuggestionNews::Asked(ask) => (owner, ask.request),
                other => panic!("{other:?}"),
            });
            asked.collect::<Vec<_>>()
        };
        let editor = type_in(&folder.0.join("a.rs"), "l", &workspace, cx);
        pause(cx);
        let asks = owners(&heard);
        let request = asks[0].1;
        assert_eq!(asks, [("acme.one", request), ("acme.two", request)]);

        // One has nothing: the other is still waited for. Then the cursor goes away.
        cx.update(|_, cx| give_suggestion("acme.one", request, None, cx));
        assert_eq!(heard.take(), []);
        editor.update(cx, |editor, cx| {
            editor.jump_to(xm_text::Selection::cursor(0), cx)
        });
        cx.run_until_parked();
        let unwanted = |owner, request| (owner, SuggestionNews::Unwanted(request));
        assert_eq!(heard.take(), [unwanted("acme.two", request)]);
        give("acme.two", request, 1..1, "et", cx);
        assert_eq!((suggested(&editor, cx), heard.take()), (None, vec![]));

        // The first that has something is shown, and the other is told.
        cx.simulate_input("m");
        pause(cx);
        let request = owners(&heard)[1].1;
        give("acme.two", request, 1..1, "ut", cx);
        assert_eq!(suggested(&editor, cx).as_deref(), Some("ut"));
        let shown = ("acme.two", SuggestionNews::Became(request, Shown));
        assert_eq!(heard.take(), [unwanted("acme.one", request), shown]);

        // Its plugin goes: so does what it suggested. The next request is only for the other.
        cx.update(|_, cx| unregister_suggestions("acme.two", cx));
        cx.run_until_parked();
        assert_eq!((suggested(&editor, cx), heard.take()), (None, vec![]));
        cx.simulate_input("u");
        pause(cx);
        let first = asked(&heard);
        // A new request takes the place of the one before.
        cx.simulate_input("t");
        pause(cx);
        let news = heard.take();
        assert_eq!(news[0], unwanted("acme.one", first.request));
        assert!(matches!(&news[1], (_, SuggestionNews::Asked(ask)) if ask.file == first.file));

        // What another program or window writes is not typing.
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        document.update(cx, |document, cx| document.replace(&[(0..0, "x")], cx));
        cx.run_until_parked();
        assert!(matches!(
            &heard.take()[..],
            [(_, SuggestionNews::Unwanted(_))]
        ));
        pause(cx);
        assert_eq!(heard.take(), []);

        // Closed, the file is forgotten; the other never had one.
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.close_view(editor.entity_id(), window, cx);
            workspace.sync_decorators(cx);
        });
        let closed = ("acme.one", SuggestionNews::FileClosed(first.file));
        assert_eq!(heard.take(), [closed]);
    }

    /// Not even if the user brings all files back.
    #[gpui::test]
    fn no_text_of_the_files_of_xmide_itself_is_given(cx: &mut TestAppContext) {
        let files = ["a.toml", "sessions/connectors/one.toml"];
        let settings = "suggestions.exclude = [\"!*\"]\n";
        let (folder, workspace, cx) = open("suggestions-own", &files, settings, cx);
        let sessions = SessionStore(folder.0.join("sessions"));
        cx.update(|_, cx| cx.set_global(sessions));
        let link = folder.0.join("link.toml");
        std::os::unix::fs::symlink(folder.0.join(files[1]), &link).unwrap();
        let heard = Heard::default();
        source("acme.guess", &[], &heard, cx);
        for path in [&link, &folder.0.join(files[1])] {
            type_in(path, "x", &workspace, cx);
            pause(cx);
            assert_eq!(heard.take(), [], "{path:?}");
        }
        type_in(&folder.0.join("a.toml"), "x", &workspace, cx);
        pause(cx);
        assert_eq!(&*asked(&heard).text, "xone\n");
    }

    #[gpui::test]
    fn no_text_is_given_when_they_are_off_nor_of_files_with_secrets(cx: &mut TestAppContext) {
        let files = [
            "a.rs",
            "b.txt",
            ".env",
            "keys/id.pem",
            "own.txt",
            "long.txt",
        ];
        let settings = "[languages.rust]\nsuggestions.enabled = false\n";
        let (folder, workspace, cx) = open("suggestions-off", &files, settings, cx);
        let heard = Heard::default();
        source("acme.guess", &[], &heard, cx);
        // Not for a language, in a file that usually has secrets, in one too long, or in one
        // without a file.
        let long = folder.0.join("long.txt");
        std::fs::write(&long, "a".repeat(MAX_TEXT)).unwrap();
        for file in ["a.rs", ".env", "keys/id.pem", "long.txt"] {
            type_in(&folder.0.join(file), "x", &workspace, cx);
            pause(cx);
            assert_eq!(heard.take(), [], "{file}");
        }
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_untitled_tab(window, cx);
        });
        cx.simulate_input("x");
        pause(cx);
        assert_eq!(heard.take(), []);

        // Turned off with the command: what is shown goes, and the file is closed.
        let file = folder.0.join("b.txt");
        let editor = type_in(&file, "x", &workspace, cx);
        pause(cx);
        let ask = asked(&heard);
        give("acme.guess", ask.request, 1..1, "yz", cx);
        assert_eq!(suggested(&editor, cx).as_deref(), Some("yz"));
        heard.take();
        cx.dispatch_action(ToggleSuggestions);
        cx.run_until_parked();
        assert_eq!(suggested(&editor, cx), None);
        let gone = SuggestionNews::Became(ask.request, Gone);
        let ends = [gone, SuggestionNews::FileClosed(ask.file)];
        assert_eq!(heard.take(), ends.map(|news| ("acme.guess", news)));
        cx.simulate_input("y");
        pause(cx);
        assert_eq!(heard.take(), []);
        // On again, it is another file.
        cx.dispatch_action(ToggleSuggestions);
        cx.simulate_input("z");
        pause(cx);
        let again = asked(&heard);
        assert!(again.file > ask.file);
        cx.update(|_, cx| give_suggestion("acme.guess", again.request, None, cx));

        // A project adds to what is left out and can turn them off; it cannot turn them on.
        let project = folder.0.join(".xmide/settings.toml");
        std::fs::create_dir_all(project.parent().unwrap()).unwrap();
        let text = "suggestions.exclude = ['own.txt', '!.env']\n\
                    [languages.rust]\nsuggestions.enabled = true\n";
        let read = |text: &str, cx: &mut VisualTestContext| {
            std::fs::write(&project, text).unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_secs(5));
            cx.run_until_parked();
            heard.take();
        };
        read(text, cx);
        for file in ["a.rs", ".env", "own.txt"] {
            type_in(&folder.0.join(file), "x", &workspace, cx);
            pause(cx);
            assert_eq!(heard.take(), [], "{file}");
        }
        type_in(&file, "x", &workspace, cx);
        pause(cx);
        asked(&heard);
        // Read by itself: the file is closed.
        let user = folder.0.join("user.toml");
        std::fs::write(&user, "[languages.rust]\nsuggestions.enabled = true\n").unwrap();
        read("suggestions.enabled = false\n", cx);
        for file in ["a.rs", "b.txt"] {
            type_in(&folder.0.join(file), "x", &workspace, cx);
            pause(cx);
            assert_eq!(heard.take(), [], "{file}");
        }
    }

    #[gpui::test]
    fn nothing_is_given_until_it_is_known_what_the_project_refuses(cx: &mut TestAppContext) {
        let files = ["a.txt", "next/b.txt"];
        let folder = TestFolder::new("suggestions-unknown-files", &files);
        let (_first, workspace, cx) = open("suggestions-unknown", &["b.txt"], "", cx);
        let heard = Heard::default();
        source("acme.guess", &[], &heard, cx);
        // The file of the next project is on a disk that does not answer yet.
        let (answer, answered) = async_channel::unbounded();
        let settings = cx.update(|_, cx| Settings::global(cx)).unwrap();
        settings.update(cx, |it, _| {
            it.read_with(std::time::Duration::ZERO, move |file| {
                let (answered, is_late) = (answered.clone(), file.ends_with(PROJECT_FILE));
                Box::pin(async move {
                    match is_late {
                        true => answered.recv().await.unwrap_or(Ok(None)),
                        false => Ok(None),
                    }
                })
            });
        });
        let next = folder.0.join("next");
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(&next, window, cx).unwrap();
        });
        for _ in 0..20 {
            type_in(&next.join("b.txt"), "x", &workspace, cx);
            pause(cx);
        }
        assert_eq!(heard.take(), []);
        let says = |text: &str| Ok(Some(text.to_owned()));
        answer
            .try_send(says("suggestions.enabled = false\n"))
            .unwrap();
        cx.run_until_parked();
        cx.simulate_input("x");
        pause(cx);
        assert_eq!(heard.take(), []);
        // It does not refuse any more.
        cx.executor().advance_clock(xm_settings::READ_INTERVAL);
        answer.try_send(says("")).unwrap();
        cx.run_until_parked();
        cx.simulate_input("x");
        pause(cx);
        asked(&heard);
    }

    #[gpui::test]
    fn a_file_shown_twice_is_asked_about_once(cx: &mut TestAppContext) {
        let (folder, workspace, cx) = open("suggestions-twice", &["b.txt"], "", cx);
        let heard = Heard::default();
        source("acme.guess", &[], &heard, cx);
        let path = folder.0.join("b.txt");
        type_in(&path, "", &workspace, cx);
        cx.dispatch_action(crate::SplitRight);
        cx.run_until_parked();
        cx.simulate_input("x");
        pause(cx);
        let first = asked(&heard);
        assert_eq!(&*first.text, "xone\n");

        // The same file in another window, with a text of its own: a version of it too, and it
        // is closed when no window has it.
        let other = {
            let (other, cx) = cx.add_window_view(Workspace::new);
            type_in(&path, "yy", &other, cx);
            pause(cx);
            let second = heard.take();
            let [_, (_, SuggestionNews::Asked(second))] = &second[..] else {
                panic!("{second:?}");
            };
            assert_eq!((second.file, &*second.text), (first.file, "yyone\n"));
            assert!(second.version > first.version);
            other
        };
        workspace.update(cx, |it, cx| it.close_suggestion_files(cx));
        assert_eq!(heard.take(), []);
        other.update(cx, |it, cx| it.close_suggestion_files(cx));
        let news = heard.take();
        assert_eq!(
            news.last().unwrap().1,
            SuggestionNews::FileClosed(first.file)
        );
    }

    /// Types in a file and lets the pause go by: whether its text was given.
    fn is_given(
        path: &Path,
        heard: &Heard,
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> bool {
        heard.take();
        type_in(path, "x", workspace, cx);
        pause(cx);
        let news = heard.take();
        let is_ask = |(_, news): &(_, SuggestionNews)| matches!(news, SuggestionNews::Asked(_));
        news.iter().any(is_ask)
    }

    #[gpui::test]
    fn the_command_turns_them_off_everywhere_and_back_to_what_there_was(cx: &mut TestAppContext) {
        // On for one language alone.
        let settings = "# Mine\nsuggestions.enabled = false # for all\n\n\
                        [languages.rust]\nsuggestions.enabled = true\n";
        let (folder, workspace, cx) = open("suggestions-toggle", &["a.rs", "b.txt"], settings, cx);
        let heard = Heard::default();
        source("acme.guess", &[], &heard, cx);
        let user = folder.0.join("user.toml");
        let given = |cx: &mut VisualTestContext| {
            let mut given = |name| is_given(&folder.0.join(name), &heard, &workspace, cx);
            (given("a.rs"), given("b.txt"))
        };
        let toggle = |cx: &mut VisualTestContext| {
            cx.dispatch_action(ToggleSuggestions);
            cx.run_until_parked();
            told(cx).pop().unwrap()
        };
        let write = |file: &Path, text: &str, cx: &mut VisualTestContext| {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_secs(5));
            cx.run_until_parked();
        };
        let off = "Nothing is suggested while you type now.";
        let on = "Plugins suggest what to write again, where the settings let them.";
        assert_eq!(given(cx), (true, false));
        assert_eq!(toggle(cx), off);
        assert_eq!(given(cx), (false, false));
        let text = std::fs::read_to_string(&user).unwrap();
        assert!(settings.lines().all(|it| text.contains(it)), "{text}");
        assert_eq!(toggle(cx), on);
        assert_eq!(given(cx), (true, false));
        assert_eq!(std::fs::read_to_string(&user).unwrap(), settings);

        // On nowhere, there is nothing to turn off, and it is not what turns them on.
        let nowhere = "suggestions.enabled = false\n";
        write(&user, nowhere, cx);
        assert!(toggle(cx).contains("suggestions.enabled turns them on"));
        assert_eq!(given(cx), (false, false));
        assert_eq!(std::fs::read_to_string(&user).unwrap(), nowhere);
        // What the file says counts, also if it was not read yet.
        std::fs::write(&user, settings).unwrap();
        assert_eq!(toggle(cx), off);
        assert_eq!(given(cx), (false, false));

        // A project can pause them, and not end the user's pause.
        let project = folder.0.join(".xmide/settings.toml");
        write(&project, "suggestions.paused = false\n", cx);
        assert_eq!(given(cx), (false, false));
        write(&project, "suggestions.paused = true\n", cx);
        assert_eq!(toggle(cx), on);
        assert_eq!(given(cx), (false, false));
        write(&project, "", cx);
        assert_eq!(given(cx), (true, false));
    }

    #[cfg(unix)]
    #[gpui::test]
    fn a_link_is_a_secret_if_it_or_where_it_leads_is(cx: &mut TestAppContext) {
        use std::os::unix::fs::symlink;
        let files = [".env", "shared.txt", "shared2.txt", "own.txt"];
        let (folder, workspace, cx) = open("suggestions-links", &files, "", cx);
        let heard = Heard::default();
        source("acme.guess", &[], &heard, cx);
        let real = folder.0.canonicalize().unwrap();
        // The folder as the project does not spell it.
        let outside = folder.0.with_extension("link");
        let _ = std::fs::remove_file(&outside);
        symlink(&real, &outside).unwrap();
        symlink(".env", real.join("notes.txt")).unwrap();
        symlink("shared.txt", real.join("plain.txt")).unwrap();
        std::fs::create_dir(real.join("conf")).unwrap();
        symlink("../shared2.txt", real.join("conf/.env")).unwrap();
        for path in [real.join("notes.txt"), outside.join("conf/.env")] {
            assert!(!is_given(&path, &heard, &workspace, cx), "{path:?}");
        }
        assert!(is_given(&real.join("plain.txt"), &heard, &workspace, cx));

        // The same when the settings change: it is closed by where it leads.
        std::fs::write(
            folder.0.join("user.toml"),
            "suggestions.exclude = ['shared.txt']\n",
        )
        .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(5));
        cx.run_until_parked();
        let news = heard.take().pop();
        assert!(
            matches!(news, Some((_, SuggestionNews::FileClosed(_)))),
            "{news:?}"
        );
        std::fs::remove_file(&outside).unwrap();
    }

    #[gpui::test]
    fn the_users_patterns_add_to_the_secret_files_in_every_folder(cx: &mut TestAppContext) {
        let first = [
            ".env",
            ".pgpass",
            ".git-credentials",
            "id_dsa",
            ".kube/config",
            "own.txt",
            "gen/a.txt",
            "b.txt",
            ".kube/other",
        ];
        let settings = "suggestions.exclude = ['own.txt', 'gen/*.txt']\n";
        let (folder, workspace, cx) = open("suggestions-exclude", &first, settings, cx);
        let second = TestFolder::new("suggestions-exclude-2", &["gen/a.txt", "b.txt"]);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.add_folder(second.0.clone(), window, cx).unwrap();
        });
        let heard = Heard::default();
        source("acme.guess", &[], &heard, cx);
        for name in &first[..7] {
            let path = folder.0.join(name);
            assert!(!is_given(&path, &heard, &workspace, cx), "{name}");
        }
        assert!(is_given(&folder.0.join("b.txt"), &heard, &workspace, cx));
        assert!(!is_given(
            &second.0.join("gen/a.txt"),
            &heard,
            &workspace,
            cx
        ));
        assert!(is_given(&second.0.join("b.txt"), &heard, &workspace, cx));

        // One of them is brought back by the user, and by nobody else.
        let read = |file: &Path, text: &str, cx: &mut VisualTestContext| {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_secs(5));
            cx.run_until_parked();
        };
        let project = folder.0.join(".xmide/settings.toml");
        read(&project, "suggestions.exclude = ['!id_dsa']\n", cx);
        let user = folder.0.join("user.toml");
        read(&user, "suggestions.exclude = ['!.env']\n", cx);
        assert!(is_given(&folder.0.join(".env"), &heard, &workspace, cx));
        assert!(!is_given(&folder.0.join("id_dsa"), &heard, &workspace, cx));

        // A folder of secrets that is opened itself is still one, until the user says no.
        workspace.update_in(cx, |workspace, window, cx| {
            let folder = folder.0.join(".kube");
            workspace.open_folder(folder, window, cx).unwrap();
        });
        // As the project spells it: no other name says what is above it.
        let other = folder.0.canonicalize().unwrap().join(".kube/other");
        assert!(!is_given(&other, &heard, &workspace, cx));
        read(&user, "suggestions.exclude = ['!.kube/']\n", cx);
        assert!(is_given(&other, &heard, &workspace, cx));
    }

    #[gpui::test]
    fn a_suggestion_ends_when_its_tab_is_closed(cx: &mut TestAppContext) {
        let (folder, workspace, cx) = open("suggestions-closed", &["b.txt"], "", cx);
        let heard = Heard::default();
        source("acme.guess", &[], &heard, cx);
        let path = folder.0.join("b.txt");
        let suggest = |cx: &mut VisualTestContext| {
            pause(cx);
            let ask = asked(&heard);
            give("acme.guess", ask.request, ask.cursor..ask.cursor, "yz", cx);
            let shown = SuggestionNews::Became(ask.request, Shown);
            assert_eq!(heard.take(), [("acme.guess", shown)]);
            (
                ("acme.guess", SuggestionNews::Became(ask.request, Gone)),
                ("acme.guess", SuggestionNews::FileClosed(ask.file)),
            )
        };
        // The upkeep of the project tells it, after the editor is gone.
        let close = |editor: Entity<Editor>, cx: &mut VisualTestContext| {
            let view = editor.entity_id();
            drop(editor);
            workspace.update_in(cx, |workspace, window, cx| {
                workspace.close_view(view, window, cx);
            });
            cx.run_until_parked();
            workspace.update(cx, |workspace, cx| workspace.sync_decorators(cx));
        };
        let editor = type_in(&path, "x", &workspace, cx);
        let (gone, closed) = suggest(cx);
        close(editor, cx);
        assert_eq!(heard.take(), [gone, closed]);

        // With the file in another tab, only the suggestion ends.
        let first = type_in(&path, "x", &workspace, cx);
        cx.dispatch_action(crate::SplitRight);
        cx.run_until_parked();
        let second = workspace.read_with(cx, |it, cx| it.active_editor(cx).unwrap());
        assert!(first != second);
        drop(first);
        cx.simulate_input("x");
        let (gone, _) = suggest(cx);
        close(second, cx);
        assert_eq!(heard.take(), [gone]);
        cx.update(|_, cx| assert!(cx.global::<Suggestions>().given.is_empty()));

        // The window goes with one shown: it ends before the file does.
        let editor = type_in(&path, "x", &workspace, cx);
        let (gone, closed) = suggest(cx);
        workspace.update(cx, |it, cx| it.close_suggestion_files(cx));
        cx.run_until_parked();
        assert_eq!(heard.take(), [gone, closed]);
        assert_eq!(suggested(&editor, cx), None);
    }

    #[gpui::test]
    fn a_file_of_slow_files_waits_for_where_it_leads_and_is_one_in_two_windows(
        cx: &mut TestAppContext,
    ) {
        let (folder, workspace, cx) = open("suggestions-slow", &["b.txt"], "", cx);
        let heard = Heard::default();
        source("acme.guess", &[], &heard, cx);
        let path = folder.0.join("b.txt");
        let open_slowly = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| {
            use_slow_files(workspace, &[], cx);
            workspace.update_in(cx, |workspace, window, cx| {
                workspace.open_file(&path, window, cx);
            });
            pass_time(500, cx);
        };
        open_slowly(&workspace, cx);
        workspace.update(cx, |it, _| it.forget_real_paths());
        cx.simulate_input("x");
        pause(cx);
        assert_eq!(heard.take(), []);
        pass_time(500, cx);
        cx.simulate_input("x");
        pause(cx);
        let first = asked(&heard);

        // They are of this machine, however slow: the path is the same file.
        let (other, cx) = cx.add_window_view(Workspace::new);
        open_slowly(&other, cx);
        cx.simulate_input("y");
        pause(cx);
        let second = heard.take().pop();
        assert!(
            matches!(&second, Some((_, SuggestionNews::Asked(it))) if it.file == first.file),
            "{second:?}"
        );
    }

    #[gpui::test]
    fn a_file_elsewhere_is_given_once_the_machine_said_where_it_leads(cx: &mut TestAppContext) {
        use std::sync::atomic::Ordering::Relaxed;
        let (folder, workspace, cx) = open("suggestions-elsewhere", &["b.txt"], "", cx);
        let heard = Heard::default();
        source("acme.guess", &[], &heard, cx);
        let lost = use_files_elsewhere(&workspace, cx);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(folder.0.join("b.txt"), window, cx);
        });
        pass_time(500, cx);
        lost.store(true, Relaxed);
        workspace.update(cx, |it, _| it.forget_real_paths());
        let was_asked = |cx: &mut VisualTestContext| {
            cx.simulate_input("x");
            pause(cx);
            pass_time(500, cx);
            !heard.take().is_empty()
        };
        // The first time it is not known, then the answer is that the connection is lost.
        assert!(!was_asked(cx) && !was_asked(cx));
        lost.store(false, Relaxed);
        assert!(!was_asked(cx) && was_asked(cx));
    }
}
