//! Breadcrumbs: a line between the tabs of a pane and its editor that says where the
//! text is, in parts: the folders from that of the project to the file, the file, and in
//! the pane the user is in the symbols around the cursor, the outermost first
//! ([`Workspace::outline`]).
//!
//! A click on a part lists what is beside it to choose from: on a folder or the file, the
//! files and folders of the folder it is in, where choosing a folder lists what is in that
//! one; on a symbol, the symbols of the one it is in. The setting `breadcrumbs.enabled`
//! takes the line away.
//!
//! The folders are listed from the index of the files of the project, which a project of
//! another machine does not have: there a click on a folder or the file does nothing.

use std::path::{Path, PathBuf};

use gpui::{
    App, ClickEvent, Context, Entity, EntityId, SharedString, Subscription, WeakEntity, Window,
    div, prelude::*, px,
};
use xm_editor::Editor;
use xm_icons::{Icon, icon};
use xm_settings::{Kind, RegisterError, Setting, Settings, SettingsRegistry, Value};

use crate::pane::Pane;
use crate::{CommandPalette, PaletteEvent, Workspace};

const ENABLED_KEY: &str = "breadcrumbs.enabled";

/// Registers the setting of the breadcrumbs.
///
/// # Errors
/// If its key is taken.
pub fn register_breadcrumb_settings(registry: &mut SettingsRegistry) -> Result<(), RegisterError> {
    registry.register(Setting {
        key: ENABLED_KEY.into(),
        kind: Kind::Bool,
        default: Value::Bool(true),
        description: "Whether a line above each editor says where its text is: the folders, \
                      the file and the symbols around the cursor. A click on a part lists \
                      what is beside it."
            .into(),
        per_language: false,
    })
}

/// A part of the line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Crumb {
    /// A folder or the file, by its name: `path` is the whole of it.
    File { name: String, path: PathBuf },
    /// A symbol the cursor is in, by its index in [`Workspace::outline`].
    Symbol { name: String, index: usize },
}

impl Crumb {
    pub(crate) fn name(&self) -> &str {
        match self {
            Crumb::File { name, .. } | Crumb::Symbol { name, .. } => name,
        }
    }
}

impl Workspace {
    fn breadcrumbs_enabled(&self, cx: &App) -> bool {
        let settings = Settings::global(cx);
        let settings = settings.as_ref().map(|settings| settings.read(cx));
        let project = self.settings_project.as_deref();
        let enabled = settings.and_then(|all| all.get::<bool>(ENABLED_KEY, project));
        enabled.unwrap_or(true)
    }

    /// The parts of the line of the tab that shows `view`: none if it is not the text of
    /// a file, or the setting says so.
    pub(crate) fn breadcrumbs(&self, view: EntityId, cx: &App) -> Vec<Crumb> {
        let of_view = |file: &&crate::file_tab::OpenFile| file.views.contains(&view);
        let Some(file) = self.open_files.iter().find(of_view) else {
            return Vec::new();
        };
        if !self.breadcrumbs_enabled(cx) {
            return Vec::new();
        }
        // From its folder of the project, which is named if there are several, by the path
        // it was opened with or by where the files say it really is; a file that is not in
        // the project is only itself.
        let inside = self.project.as_ref().and_then(|project| {
            let path = self.path_in_project(&file.path)?;
            let root = project.entry(project.folder_of(path)?).path();
            let above = root.parent().filter(|_| project.folders().len() > 1);
            let from = above.unwrap_or(root);
            Some((from, path.strip_prefix(from).ok()?))
        });
        let mut crumbs = Vec::new();
        match inside {
            Some((root, inside)) => {
                let mut path = root.to_path_buf();
                for part in inside.components() {
                    path.push(part);
                    let name = part.as_os_str().to_string_lossy().into_owned();
                    let path = path.clone();
                    crumbs.push(Crumb::File { name, path });
                }
            }
            None => {
                let name = file.path.file_name().unwrap_or_default();
                let (name, path) = (name.to_string_lossy().into_owned(), file.path.clone());
                crumbs.push(Crumb::File { name, path });
            }
        }
        // The symbols are those of the active editor.
        let active = self.active_editor(cx).map(|editor| editor.entity_id());
        let at = self.outline_at_cursor(cx).filter(|_| active == Some(view));
        if let Some(at) = at {
            let symbols = self.outline();
            let mut around = vec![at];
            let mut depth = symbols[at].depth;
            for above in (0..at).rev() {
                if symbols[above].depth < depth {
                    around.push(above);
                    depth = symbols[above].depth;
                }
            }
            crumbs.extend(around.into_iter().rev().map(|index| Crumb::Symbol {
                name: symbols[index].name.clone(),
                index,
            }));
        }
        crumbs
    }

    /// Whether `path` is one of the folders of the project.
    fn is_folder_of_project(&self, path: &Path) -> bool {
        self.project.as_ref().is_some_and(|project| {
            let mut folders = project.folders().iter();
            folders.any(|id| project.entry(*id).path() == path)
        })
    }

    /// What is beside a part, each with what the list shows for it: the files and folders
    /// of the folder a file or folder is in, the folders first and with a `/` after their
    /// name; the symbols of the symbol a symbol is in.
    pub(crate) fn beside_crumb(&self, crumb: &Crumb) -> Vec<(Crumb, String)> {
        match crumb {
            Crumb::File { path, .. } if self.is_folder_of_project(path) => {
                let project = self.project.iter();
                let folder = |entry: &xm_project::Entry| {
                    let (name, path) = (entry.name().to_owned(), entry.path().to_path_buf());
                    (Crumb::File { name, path }, format!("{}/", entry.name()))
                };
                let folders = project.flat_map(|project| {
                    let folders = project.folders().iter();
                    folders.map(|id| folder(project.entry(*id)))
                });
                folders.collect()
            }
            Crumb::File { path, .. } => {
                path.parent().map_or_else(Vec::new, |it| self.in_folder(it))
            }
            Crumb::Symbol { index, .. } => {
                let symbols = self.outline();
                let Some(depth) = symbols.get(*index).map(|symbol| symbol.depth) else {
                    return Vec::new();
                };
                // From the symbol they are all in, to the end of it.
                let first = symbols[..*index].iter().rposition(|it| it.depth < depth);
                let first = first.map_or(0, |above| above + 1);
                let rest = symbols[first..].iter().take_while(|it| it.depth >= depth);
                let beside = rest.enumerate().filter(|(_, it)| it.depth == depth);
                let crumb = |(at, symbol): (usize, &crate::OutlineSymbol)| {
                    let name = symbol.name.clone();
                    let index = first + at;
                    (
                        Crumb::Symbol {
                            name: name.clone(),
                            index,
                        },
                        name,
                    )
                };
                beside.map(crumb).collect()
            }
        }
    }

    /// The files and folders right in `folder`, a folder of the project, as the index of
    /// its files has them.
    fn in_folder(&self, folder: &Path) -> Vec<(Crumb, String)> {
        let names = self.file_names();
        let (Some(inside), Some(index)) = (names.name_of(folder), &self.file_index) else {
            return Vec::new();
        };
        let prefix = match inside.is_empty() {
            true => String::new(),
            false => format!("{inside}/"),
        };
        // The index has the files, and the files with the folders: what is only among
        // the second is a folder.
        let (entries, files_known) = (index.entries(), index.files());
        let files_known: std::collections::HashSet<&str> =
            files_known.iter().map(String::as_str).collect();
        let (mut folders, mut files) = (Vec::new(), Vec::new());
        for entry in entries.iter() {
            let Some(name) = entry
                .strip_prefix(&prefix)
                .filter(|name| !name.contains('/'))
            else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            let crumb = Crumb::File {
                name: name.to_owned(),
                path: names.path_of(entry),
            };
            match files_known.contains(entry.as_str()) {
                false => folders.push((crumb, format!("{name}/"))),
                true => files.push((crumb, name.to_owned())),
            }
        }
        folders.extend(files);
        folders
    }

    /// A part was clicked: what is beside it is listed, for the user to choose from. A
    /// file is opened, a symbol is gone to, and a folder lists what is in it in turn.
    pub(crate) fn pick_beside_crumb(
        &mut self,
        crumb: &Crumb,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Of another machine nothing is known here of what a folder has: it is asked.
        if let (Crumb::File { path, .. }, true) = (crumb, self.machine().is_some()) {
            if let Some(folder) = path.parent() {
                self.pick_in_folder(folder, window, cx);
            }
            return;
        }
        let beside = self.beside_crumb(crumb);
        let symbols = matches!(crumb, Crumb::Symbol { .. });
        self.pick_crumb(beside, symbols, window, cx);
    }

    /// Lists what is right in `folder` for the user to choose from. On this machine the
    /// index of the project's files tells it at once. A folder of another machine is
    /// asked of its files, and listed when they answer: all it has, the folders first,
    /// as nothing there says what is left out of the project.
    fn pick_in_folder(&mut self, folder: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.machine().is_none() {
            let inside = self.in_folder(folder);
            return self.pick_crumb(inside, false, window, cx);
        }
        let (list, folder) = (self.files().list(folder), folder.to_path_buf());
        let its = window.window_handle();
        let listed = move |this: &mut Self,
                           listed: std::io::Result<Vec<xm_project::Listed>>,
                           window: &mut Window,
                           cx: &mut Context<Self>| {
            // A folder that does not answer lists nothing, as one that has nothing.
            let mut listed = listed.unwrap_or_default();
            listed.sort_by_key(|it| (!it.is_directory, it.name.to_lowercase()));
            let crumb = |it: xm_project::Listed| {
                let title = match it.is_directory {
                    true => format!("{}/", it.name),
                    false => it.name.clone(),
                };
                let path = folder.join(&it.name);
                (
                    Crumb::File {
                        name: it.name,
                        path,
                    },
                    title,
                )
            };
            let inside = listed.into_iter().map(crumb).collect();
            // Not in another window, if this one was closed meanwhile.
            if window.window_handle() == its {
                this.pick_crumb(inside, false, window, cx);
            }
        };
        self.after_files(list, window, cx, listed).detach();
    }

    /// Lists `beside`, files and folders or `symbols`, for the user to choose one.
    fn pick_crumb(
        &mut self,
        beside: Vec<(Crumb, String)>,
        symbols: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if beside.is_empty() {
            return;
        }
        let item = |(index, (_, title)): (usize, &(Crumb, String))| {
            (index.to_string().into(), SharedString::from(title.clone()))
        };
        let items: Vec<(SharedString, SharedString)> =
            beside.iter().enumerate().map(item).collect();
        let placeholder = match symbols {
            false => "Go to which file",
            true => "Go to which symbol",
        };
        self.file_finder = None;
        let picker = cx.new(|cx| CommandPalette::pick(items, placeholder, window, cx));
        let subscription = cx.subscribe_in(
            &picker,
            window,
            move |this, _, event: &PaletteEvent, window, cx| {
                this.close_command_palette(window, cx);
                let chosen = match event {
                    PaletteEvent::Confirmed(id) => {
                        id.parse().ok().and_then(|it: usize| beside.get(it))
                    }
                    PaletteEvent::Dismissed => None,
                };
                match chosen {
                    Some((Crumb::Symbol { index, .. }, _)) => {
                        this.go_to_outline_symbol(*index, true, window, cx)
                    }
                    Some((Crumb::File { path, .. }, title)) if title.ends_with('/') => {
                        this.pick_in_folder(&path.clone(), window, cx);
                    }
                    Some((Crumb::File { path, .. }, _)) => {
                        // By the path it is open with, if that is another spelling of it.
                        let same = |file: &&crate::file_tab::OpenFile| {
                            file.path == *path || this.real_path(&file.path) == Some(path)
                        };
                        let open = this.open_files.iter().find(same);
                        let path = open.map_or_else(|| path.clone(), |file| file.path.clone());
                        this.open_file(path, window, cx);
                    }
                    None => {}
                }
            },
        );
        self.command_palette = Some((picker, subscription));
        cx.notify();
    }
}

/// The line of one pane: a view of its own, drawn by the pane under its tabs.
pub(crate) struct Breadcrumbs {
    workspace: WeakEntity<Workspace>,
    pane: WeakEntity<Pane>,
    _changed: Subscription,
}

impl Breadcrumbs {
    pub(crate) fn new(
        workspace: &Entity<Workspace>,
        pane: &Entity<Pane>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            workspace: workspace.downgrade(),
            pane: pane.downgrade(),
            // The cursor, the symbols and the tabs: the workspace says when any changed.
            _changed: cx.observe(workspace, |_, _, cx| cx.notify()),
        }
    }

    /// The parts of the line now.
    pub(crate) fn crumbs(&self, cx: &App) -> Vec<Crumb> {
        let view = self.pane.upgrade().and_then(|pane| {
            let view = pane.read(cx).active_view()?.clone();
            Some(view.downcast::<Editor>().ok()?.entity_id())
        });
        let workspace = self.workspace.upgrade();
        let crumbs = view
            .zip(workspace)
            .map(|(view, it)| it.read(cx).breadcrumbs(view, cx));
        crumbs.unwrap_or_default()
    }
}

impl Render for Breadcrumbs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let crumbs = self.crumbs(cx);
        if crumbs.is_empty() {
            return div();
        }
        let part = |(at, crumb): (usize, Crumb)| {
            let name = SharedString::from(crumb.name().to_owned());
            let workspace = self.workspace.clone();
            let part = div()
                .id(("crumb", at))
                .debug_selector(|| format!("crumb-{at}"))
                .flex_none()
                .px_1()
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(|part| {
                    part.bg(colors.list_selection_background)
                        .text_color(colors.text)
                })
                .on_click(move |_: &ClickEvent, window, cx| {
                    let _ = workspace.update(cx, |workspace, cx| {
                        workspace.pick_beside_crumb(&crumb, window, cx);
                    });
                })
                .child(name);
            let between = (at > 0).then(|| icon(Icon::ChevronRight, px(12.0), colors.text_muted));
            div()
                .flex_none()
                .flex()
                .items_center()
                .children(between)
                .child(part)
        };
        div()
            .debug_selector(|| "breadcrumbs".into())
            .flex_none()
            .h(px(22.0))
            .px_2()
            .flex()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_xs()
            .text_color(colors.text_muted)
            .bg(colors.editor_background)
            .children(crumbs.into_iter().enumerate().map(part))
    }
}
