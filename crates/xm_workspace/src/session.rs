//! What is open in the project's folder is remembered, and opened again with it.
//!
//! What is remembered is the file tabs, in order, and the one the user was in: see
//! [`xm_project::Session`], and how the editor area of the main window was split, with the
//! tabs of each pane: see [`SessionPanes`]. Untitled tabs are not. So are the
//! panel the bottom dock showed and the ones hidden from its tab strip; a panel that is
//! registered after the folder opens (a plugin's) is still hidden, or shown, when it comes.
//!
//! A tab that is not for a file (a view tab of a plugin) is remembered if whoever made it
//! gave it a state, with [`Workspace::set_view_tab_state`]. The workspace cannot make such
//! a tab again itself: its owner registers how in [`ViewTabRestorers`], and is handed the
//! saved tabs of the folder, at once or when it registers later.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::Entity;
use gpui::{App, AppContext, Context, EntityId, Global, Window, WindowOptions, px, size};
use xm_project::{Breakpoints, Files, Session, SessionPanes, SessionTab, SessionWindow};

use crate::activity_bar::PanelDock;
use crate::detached_window::DetachedWindow;
use crate::editor_area::EditorArea;
use crate::remote::Remote;
use crate::{Axis, Direction, Pane, RunChoice, Workspace};

/// The folder the sessions are kept in. While this global is not set, nothing is
/// remembered.
pub struct SessionStore(pub PathBuf);

impl SessionStore {
    /// The user's own sessions folder: see [`xm_project::sessions_dir`].
    pub fn of_user() -> Option<Self> {
        xm_project::sessions_dir().map(Self)
    }

    /// The folder, for who asks which files are of the IDE itself ([`xm_project::OwnFiles`]).
    pub(crate) fn folder(cx: &App) -> Option<PathBuf> {
        cx.try_global::<Self>().map(|it| it.0.clone())
    }
}

impl Global for SessionStore {}

/// A view tab that was open in the folder the last time, for its owner to open again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedView {
    pub owner: String,
    pub title: String,
    pub state: String,
    /// Whether the user was in this tab.
    pub active: bool,
}

/// Opens a saved view tab again in the workspace, or drops it.
pub type RestoreView = Rc<dyn Fn(SavedView, &mut Workspace, &mut Window, &mut Context<Workspace>)>;

/// How the view tabs of each owner are opened again. A global, read by every workspace.
#[derive(Default)]
pub struct ViewTabRestorers(HashMap<String, RestoreView>);

impl Global for ViewTabRestorers {}

impl ViewTabRestorers {
    /// From now on the saved view tabs of `owner` are handed to `restore`, those already
    /// waiting in an open folder included.
    pub fn register(
        &mut self,
        owner: impl Into<String>,
        restore: impl Fn(SavedView, &mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
    ) {
        self.0.insert(owner.into(), Rc::new(restore));
    }

    /// The saved view tabs of `owner` wait again, for as long as their window is open.
    pub fn unregister(&mut self, owner: &str) {
        self.0.remove(owner);
    }
}

/// What a dock is called in a session.
fn dock_name(dock: PanelDock) -> &'static str {
    match dock {
        PanelDock::Side => "side",
        PanelDock::Secondary => "secondary",
        PanelDock::Bottom => "bottom",
    }
}

fn dock_named(name: &str) -> Option<PanelDock> {
    let docks = [PanelDock::Side, PanelDock::Secondary, PanelDock::Bottom];
    docks.into_iter().find(|dock| dock_name(*dock) == name)
}

/// The tabs of every pane of `panes`, as places in the session's tabs.
fn tabs_of(panes: &SessionPanes) -> Vec<usize> {
    match panes {
        SessionPanes::Pane { tabs, .. } => tabs.clone(),
        SessionPanes::Split { first, second, .. } => [tabs_of(first), tabs_of(second)].concat(),
    }
}

/// Takes the tabs `gone`, by their places in the session, out of the panes. One that was shown
/// leaves the pane to show any other.
fn take_out(panes: &mut SessionPanes, gone: &HashSet<usize>) {
    match panes {
        SessionPanes::Pane { tabs, active, .. } => {
            let stays = |tab: &&usize| !gone.contains(tab);
            *active = active.and_then(|active| {
                tabs.get(active).filter(stays)?;
                Some(tabs[..active].iter().filter(stays).count())
            });
            tabs.retain(|tab| !gone.contains(tab));
        }
        SessionPanes::Split { first, second, .. } => {
            take_out(first, gone);
            take_out(second, gone);
        }
    }
}

/// Those of `asked` that are in `files`, the ones of another machine, or may be. One that is
/// not there and one that could not be asked about look the same, and a connection may be
/// away for a while and be back: so a file is gone only if `folder`, which it was looked
/// for with, answers before and after.
async fn files_there(
    files: Arc<dyn Files>,
    folder: PathBuf,
    asked: Vec<PathBuf>,
) -> HashSet<PathBuf> {
    let missing = async |asked: Vec<PathBuf>| -> Vec<PathBuf> {
        let stamps = futures::future::join_all(asked.iter().map(|file| files.stamp(file)));
        let stamps = stamps.await;
        let asked = asked.into_iter().zip(stamps);
        let missing = asked.filter(|(_, stamp)| stamp.is_none());
        missing.map(|(file, _)| file).collect()
    };
    let mut there: HashSet<_> = asked.iter().cloned().collect();
    let gone = missing(asked).await;
    if gone.is_empty() || files.real_path(&folder).await.is_err() {
        return there;
    }
    let gone = missing(gone).await;
    if files.real_path(&folder).await.is_ok() {
        there.retain(|file| !gone.contains(file));
    }
    there
}

/// What building the saved panes again has done so far.
#[derive(Default)]
struct BuiltPanes {
    /// The share of the first part of each split, in thousandths, as they were met.
    ratios: Vec<u16>,
    /// The tabs of the session that have been opened, each with a view that shows it.
    opened: HashMap<usize, EntityId>,
    /// The pane the user was in.
    used: Option<Entity<Pane>>,
}

impl Workspace {
    /// Where sessions are kept, and whose this one is: the machine of the project's
    /// folder, if it is another, and the folder. `None` with no folder, or where sessions
    /// are not kept.
    fn session_place(&self, cx: &App) -> Option<(PathBuf, Option<String>, PathBuf)> {
        let project = self.project.as_ref()?;
        let folder = project.entry(project.root()).path().to_path_buf();
        let sessions = cx.try_global::<SessionStore>()?.0.clone();
        Some((sessions, self.machine_name(), folder))
    }

    /// The machine of the window's files, if it is another, as what is kept of them is
    /// told apart: a path there is another here, and so is the same name for a container
    /// and for a machine.
    pub(crate) fn machine_name(&self) -> Option<String> {
        let machine = self.machine.as_ref()?;
        let kind = match self.remote_connection {
            Some(Remote::Container { .. }) => "container",
            Some(Remote::Ftp(_)) => "ftp",
            _ => "ssh",
        };
        Some(format!("{kind}:{machine}"))
    }

    /// Whether a file of a session is there to be opened again. On another machine,
    /// those that were asked about before restoring: see [`Self::restore_remote_session`].
    #[allow(
        clippy::disallowed_methods,
        reason = "only for a folder of this machine; the files of another are asked before its session is restored"
    )]
    fn is_file_there(&self, file: &Path) -> bool {
        match &self.session_files {
            Some(there) => there.contains(file),
            None => file.is_file(),
        }
    }

    /// [`Self::restore_session`] for a folder of another machine, which is asked first
    /// which files of the session are still there. If the connection is lost meanwhile
    /// they all have their tabs, which say why they are not shown until it is back.
    /// Nothing is written down as the folder's session until then.
    pub(crate) fn restore_remote_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((sessions, Some(machine), folder)) = self.session_place(cx) else {
            return;
        };
        let Some(saved) = Session::load_there(&sessions, &machine, &folder) else {
            return;
        };
        let files: Vec<_> = saved.tabs.iter().filter_map(SessionTab::file).collect();
        let files: Vec<PathBuf> = files.into_iter().map(Path::to_path_buf).collect();
        let there = files_there(self.files.clone(), folder.clone(), files);
        let there = cx.background_spawn(there);
        self.restoring_session = true;
        self.remote_session = Some(cx.spawn_in(window, async move |this, cx| {
            let there = there.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.restoring_session = false;
                let place = this.session_place(cx);
                if place != Some((sessions, Some(machine), folder)) {
                    return;
                }
                this.session_files = Some(there);
                this.restore_session(window, cx);
                this.session_files = None;
            });
        }));
    }

    /// Gives the tab showing `view`, one that is not for a file, what it is opened again
    /// from: its owner, as registered in [`ViewTabRestorers`], and a state that is the
    /// owner's to read. `None` takes it away: the tab is then not remembered.
    pub fn set_view_tab_state(
        &mut self,
        view: EntityId,
        state: Option<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        match state {
            Some(state) => self.view_states.insert(view, state),
            None => self.view_states.remove(&view),
        };
        self.save_session(cx);
    }

    /// What is open now: every file that has a tab of its own, once, and every view tab that has a
    /// state, pane after pane. The view tabs still waiting for their owner come last: an
    /// owner that is late, or missing this once, does not lose them.
    pub(crate) fn session_now(&self, cx: &App) -> Session {
        let mut session = Session::default();
        session.added_folders = self.added_folders();
        session.breakpoints = self.breakpoints.saved();
        session.debug_choices = self.debug_choices.clone();
        session.chosen_run = self.chosen_run.as_ref().map(RunChoice::to_saved);
        session.source_control = self.source_control_layout.clone();
        // The panel still waited for, before the one shown in its place meanwhile.
        let panel = self.wanted_bottom_panel.as_ref();
        let panel = panel.or(self.active_bottom_panel.as_ref());
        session.bottom_panel = panel.map(ToString::to_string);
        let hidden = self.hidden_bottom_panels.iter();
        session.hidden_bottom_panels = hidden.map(ToString::to_string).collect();
        session.hidden_bottom_panels.sort();
        // Where each tab is in the session, by its view.
        let mut places = HashMap::new();
        for pane in &self.all_panes() {
            let pane = pane.read(cx);
            for index in 0..pane.tab_count() {
                // A comparison is not shown again: it is of what was known of the versions.
                let view = pane.id(index).filter(|view| !self.is_diff(*view, cx));
                let Some(view) = view else {
                    continue;
                };
                let file = self
                    .open_files
                    .iter()
                    .find(|file| file.views.contains(&view));
                let tab = match (file, self.view_states.get(&view)) {
                    (Some(file), _) => SessionTab::File {
                        file: file.path.clone(),
                    },
                    (None, Some((owner, state))) => SessionTab::View {
                        owner: owner.clone(),
                        title: pane
                            .title(index)
                            .map(ToString::to_string)
                            .unwrap_or_default(),
                        state: state.clone(),
                    },
                    (None, None) => continue,
                };
                let listed = |listed: &SessionTab| tab.file().is_some() && *listed == tab;
                let place = session.tabs.iter().position(listed).unwrap_or_else(|| {
                    session.tabs.push(tab.clone());
                    session.tabs.len() - 1
                });
                places.insert(view, place);
                if pane.is_active() && pane.active_index() == Some(index) {
                    session.active = Some(place);
                }
            }
        }
        let main = self.main_area();
        session.panes = (main.panes.len() > 1).then(|| self.session_panes(main, &places, cx));
        // The windows detached from this one, and those of the docks, where they are.
        let place = |its: gpui::AnyWindowHandle| self.window_places.get(&its.window_id());
        for area in self.areas().filter(|area| area.detached) {
            if let Some(place) = place(area.window).cloned() {
                let panes = Some(self.session_panes(area, &places, cx));
                let dock = None;
                session.windows.push(SessionWindow { place, dock, panes });
            }
        }
        for (dock, its) in &self.dock_windows {
            if let Some(place) = place(*its).cloned() {
                let dock = Some(dock_name(*dock).to_owned());
                let panes = None;
                session.windows.push(SessionWindow { place, dock, panes });
            }
        }
        session
            .tabs
            .extend(self.saved_views.iter().map(|saved| SessionTab::View {
                owner: saved.owner.clone(),
                title: saved.title.clone(),
                state: saved.state.clone(),
            }));
        session
    }

    /// How the editor area `area` is split, with the tabs of each pane as `places` has them
    /// in the session.
    fn session_panes(
        &self,
        area: &EditorArea,
        places: &HashMap<EntityId, usize>,
        cx: &App,
    ) -> SessionPanes {
        let mut pane = |id: EntityId| {
            let (mut tabs, mut active) = (Vec::new(), None);
            let entity = area.panes.iter().find(|pane| pane.entity_id() == id);
            if let Some(pane) = entity.map(|pane| pane.read(cx)) {
                for index in 0..pane.tab_count() {
                    let view = pane.id(index);
                    let Some(place) = view.and_then(|view| places.get(&view)) else {
                        continue;
                    };
                    if pane.active_index() == Some(index) {
                        active = Some(tabs.len());
                    }
                    tabs.push(*place);
                }
            }
            let used = entity == Some(&area.pane);
            SessionPanes::Pane { tabs, active, used }
        };
        let mut split = |axis, ratio: f32, first, second| SessionPanes::Split {
            vertical: axis == Axis::Vertical,
            ratio: (ratio * 1000.0).round() as u16,
            first: Box::new(first),
            second: Box::new(second),
        };
        area.group.fold(&mut pane, &mut split)
    }

    /// Splits the editor area in use as `panes` says, from its one pane, and opens in each
    /// pane the files it had: a file of several panes is one document, also one of those
    /// `opened` in another window before. A pane left with nothing, its files being gone,
    /// goes. Returns the tabs of `tabs` that are open, and the pane the user was in.
    fn restore_panes(
        &mut self,
        panes: &SessionPanes,
        tabs: &[SessionTab],
        opened: HashMap<usize, EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (HashMap<usize, EntityId>, Option<Entity<Pane>>) {
        let mut built = BuiltPanes {
            opened,
            ..BuiltPanes::default()
        };
        let first = self.area.pane.clone();
        self.build_panes(panes, first, tabs, &mut built, window, cx);
        // The dividers are numbered as the splits were met.
        for (index, ratio) in built.ratios.iter().enumerate() {
            let ratio = f32::from(*ratio) / 1000.0;
            self.area.group.set_ratio(index, ratio.clamp(0.05, 0.95));
        }
        for pane in self.area.panes.clone() {
            self.remove_empty_pane(&pane, window, cx);
        }
        let used = built.used.filter(|pane| self.area.panes.contains(pane));
        (built.opened, used)
    }

    /// The part `panes` of the saved arrangement, made in `pane`, which is empty.
    fn build_panes(
        &mut self,
        panes: &SessionPanes,
        pane: Entity<Pane>,
        tabs: &[SessionTab],
        built: &mut BuiltPanes,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match panes {
            SessionPanes::Split {
                vertical,
                ratio,
                first,
                second,
            } => {
                built.ratios.push(*ratio);
                self.activate_pane(&pane, cx);
                let side = match vertical {
                    true => Direction::Down,
                    false => Direction::Right,
                };
                let other = self.split_pane(side, window, cx);
                self.build_panes(first, pane, tabs, built, window, cx);
                self.build_panes(second, other, tabs, built, window, cx);
            }
            SessionPanes::Pane {
                tabs: its,
                active,
                used,
            } => {
                let mut shown = None;
                for (place, index) in its.iter().enumerate() {
                    let file = tabs.get(*index).and_then(SessionTab::file);
                    let Some(file) = file.filter(|file| self.is_file_there(file)) else {
                        continue;
                    };
                    self.activate_pane(&pane, cx);
                    match built.opened.get(index) {
                        // It has a tab in a pane made before: one more of it here.
                        Some(view) => self.copy_tab_here(*view, window, cx),
                        None => {
                            self.open_file(file, window, cx);
                            let opened = self.open_files.iter().find(|open| open.path == file);
                            if let Some(view) = opened.and_then(|open| open.views.first()) {
                                built.opened.insert(*index, *view);
                            }
                        }
                    }
                    if *active == Some(place) {
                        shown = pane.read(cx).active_index();
                    }
                }
                if let Some(shown) = shown {
                    pane.update(cx, |pane, cx| {
                        pane.activate_tab(shown);
                        cx.notify();
                    });
                }
                if *used {
                    built.used = Some(pane);
                }
            }
        }
    }

    /// Writes down what is open, if it is not what was written last. Called whenever a
    /// pane changes.
    pub(crate) fn save_session(&mut self, cx: &App) {
        let Some((sessions, machine, folder)) = self.session_place(cx) else {
            return;
        };
        let session = self.session_now(cx);
        if self.restoring_session || self.closing || self.session == session {
            return;
        }
        let saved = match &machine {
            Some(machine) => session.save_there(&sessions, machine, &folder),
            None => session.save(&sessions, &folder),
        };
        if let Err(error) = saved {
            eprintln!(
                "xmide: cannot remember what is open in {}: {error}",
                folder.display()
            );
        }
        self.session = session;
    }

    /// Opens again the files that were open in the project's folder the last time, those
    /// that are still there, and hands its view tabs to their owners. Called when the
    /// folder becomes the project.
    pub(crate) fn restore_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.session_place(cx);
        let saved = place.and_then(|(sessions, machine, folder)| match machine {
            Some(machine) => Session::load_there(&sessions, &machine, &folder),
            None => Session::load(&sessions, &folder),
        });
        // With nothing saved, what is open now is this folder's session from the next
        // change on.
        self.session = Session::default();
        self.saved_views.clear();
        // Before its files open: they show their breakpoints as they do.
        let breakpoints = saved.as_ref().map(|saved| saved.breakpoints.as_slice());
        self.breakpoints = Breakpoints::from_saved(breakpoints.unwrap_or_default());
        let choices = saved.as_ref().map(|saved| saved.debug_choices.clone());
        self.debug_choices = choices.unwrap_or_default();
        let chosen = saved.as_ref().and_then(|saved| saved.chosen_run.as_ref());
        self.chosen_run = chosen.map(RunChoice::from_saved);
        let layout = saved.as_ref().map(|saved| saved.source_control.clone());
        self.source_control_layout = layout.unwrap_or_default();
        let Some(saved) = saved else {
            return;
        };
        self.restoring_session = true;
        // One that is not there now, as on a disk that is not connected, says so in the tree.
        for folder in &saved.added_folders {
            let _ = self.add_real_folder(folder.clone(), cx);
        }
        let hidden = saved.hidden_bottom_panels.iter();
        self.hidden_bottom_panels = hidden.map(|id| id.clone().into()).collect();
        // Shown before drawing if it is registered, or when it is: `forget_removed_panels`.
        self.wanted_bottom_panel = saved.bottom_panel.clone().map(Into::into);
        let shown = self.active_bottom_panel.as_ref();
        if shown.is_some_and(|id| self.hidden_bottom_panels.contains(id)) {
            self.active_bottom_panel = None;
        }
        let active = saved.active.and_then(|active| saved.tabs.get(active));
        // What is said of the main window is for it, wherever the user is.
        let main = self.main_area().pane.clone();
        let was_in = self.area.window;
        self.activate_pane(&main, cx);
        // A folder can be opened over the tabs of another: a file that has a tab already
        // stays where it is, and only the rest is arranged as it was.
        let stay = self.with_tabs(&saved.tabs, cx);
        let mut arranged = saved.panes.clone();
        // Nor is an arrangement laid over the one there is.
        if self.area.panes.len() > 1 {
            arranged = None;
        }
        let mut windows = saved.windows.clone();
        let others = windows.iter_mut().filter_map(|it| it.panes.as_mut());
        for panes in arranged.iter_mut().chain(others) {
            take_out(panes, &stay);
        }
        // The panes first, with their tabs: what is in none of them opens after, in the
        // pane the user was in.
        let panes = arranged.as_ref();
        let none = HashMap::new();
        let panes = panes.map(|panes| self.restore_panes(panes, &saved.tabs, none, window, cx));
        let (mut placed, used) = panes.unwrap_or_default();
        // The other windows that can be opened again: a dock's, or one with a file that is
        // still there. Their tabs wait for them: see `restore_windows`.
        let is_file = |index: &usize| {
            let file = saved.tabs.get(*index).and_then(SessionTab::file);
            file.is_some_and(|file| self.is_file_there(file))
        };
        windows.retain(|it| match &it.panes {
            Some(panes) => tabs_of(panes).iter().any(is_file),
            None => it.dock.as_deref().and_then(dock_named).is_some(),
        });
        let panes = windows.iter().filter_map(|it| it.panes.as_ref());
        let waiting: HashSet<usize> = panes.flat_map(tabs_of).collect();
        if let Some(used) = &used {
            self.activate_pane(used, cx);
        }
        let shown = used.as_ref().and_then(|used| used.read(cx).active_index());
        for (index, tab) in saved.tabs.iter().enumerate() {
            match tab {
                SessionTab::File { .. } if placed.contains_key(&index) => {}
                SessionTab::File { .. } if waiting.contains(&index) => {}
                SessionTab::File { .. } if stay.contains(&index) => {}
                SessionTab::File { file } if self.is_file_there(file) => {
                    self.open_file(file, window, cx);
                    let opened = self.open_files.iter().find(|open| open.path == *file);
                    if let Some(view) = opened.and_then(|open| open.views.first()) {
                        placed.insert(index, *view);
                    }
                }
                SessionTab::File { .. } => {}
                SessionTab::View {
                    owner,
                    title,
                    state,
                } => self.saved_views.push(SavedView {
                    owner: owner.clone(),
                    title: title.clone(),
                    state: state.clone(),
                    active: active == Some(tab),
                }),
            }
        }
        match (used, shown) {
            // The user is in the pane they were in, on the tab it showed.
            (Some(used), Some(shown)) if !saved.active.is_some_and(|it| stay.contains(&it)) => {
                used.update(cx, |pane, cx| {
                    pane.activate_tab(shown);
                    cx.notify();
                });
                self.activate_pane(&used, cx);
                self.focus_active_tab(window, cx);
            }
            _ => {
                // Opening a file that has a tab goes to that tab.
                let here = saved
                    .active
                    .is_some_and(|active| !waiting.contains(&active));
                let file = active.and_then(SessionTab::file).filter(|_| here);
                if let Some(file) = file.filter(|file| self.is_file_there(file)) {
                    self.open_file(file, window, cx);
                }
            }
        }
        self.restoring_session = false;
        let tabs = saved.tabs.clone();
        self.session = saved;
        self.restore_saved_views(window, cx);
        self.restore_windows(windows, tabs, placed, window, cx);
        // From another window of this one the user is taken to where the folder is.
        let is_in = self.area.window;
        if is_in != was_in {
            cx.defer(move |cx| {
                let _ = is_in.update(cx, |_, window, _| window.activate_window());
            });
        }
    }

    /// Those of `tabs`, by their places, whose file has a tab now, however its path is spelled.
    fn with_tabs(&mut self, tabs: &[SessionTab], cx: &mut Context<Self>) -> HashSet<usize> {
        self.forget_closed_tabs(cx);
        if self.open_files.is_empty() {
            return HashSet::new();
        }
        for file in tabs.iter().filter_map(SessionTab::file) {
            self.learn_real_path(file, cx);
        }
        let has_tab = |tab: &SessionTab| {
            let mut open = self.open_files.iter();
            tab.file()
                .is_some_and(|its| open.any(|open| self.same_file(&open.path, its)))
        };
        let tabs = tabs.iter().enumerate();
        let tabs = tabs.filter(|(_, tab)| has_tab(tab));
        tabs.map(|(index, _)| index).collect()
    }

    /// Opens again the other windows the folder had, each where it was: the docks that
    /// were in a window of their own, and the windows detached from this one, with their
    /// panes and tabs. `opened` is what the main window has open already, for a file of
    /// two windows to be one document. The user stays in `window`, the main one.
    fn restore_windows(
        &mut self,
        windows: Vec<SessionWindow>,
        tabs: Vec<SessionTab>,
        opened: HashMap<usize, EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if windows.is_empty() {
            return;
        }
        // Nothing is written down until they are all there.
        self.restoring_session = true;
        for saved in &windows {
            let dock = saved.dock.as_deref().and_then(dock_named);
            // The secondary side dock has nothing to show until a plugin fills it.
            let empty = dock == Some(PanelDock::Secondary) && self.active_secondary_panel.is_none();
            if let Some(dock) = dock.filter(|_| !empty) {
                self.pop_out_dock_at(dock, Some(&saved.place), window, cx);
            }
        }
        // Once this window is done: each window's root and panes are made by this Workspace.
        let (workspace, main) = (cx.entity(), window.window_handle());
        // Which files are there is not asked again then. On another machine it could not be;
        // and a window left without tabs, its files being gone meanwhile, would close inside
        // `open_window`, where GPUI 0.2.2 waits for itself for ever.
        let session_files = self.session_files.clone().unwrap_or_else(|| {
            let files = tabs.iter().filter_map(SessionTab::file);
            let there = files.filter(|file| self.is_file_there(file));
            there.map(Path::to_path_buf).collect()
        });
        cx.defer(move |cx| {
            workspace.update(cx, |workspace, _| {
                workspace.session_files = Some(session_files)
            });
            let mut opened = opened;
            for saved in &windows {
                let Some(mut panes) = saved.panes.clone() else {
                    continue;
                };
                // A file may have been opened since, right after the folder.
                let has_some = workspace.update(cx, |workspace, cx| {
                    let mut stay = workspace.with_tabs(&tabs, cx);
                    stay.retain(|index| !opened.contains_key(index));
                    take_out(&mut panes, &stay);
                    tabs_of(&panes).iter().any(|index| {
                        let file = tabs.get(*index).and_then(SessionTab::file);
                        file.is_some_and(|file| workspace.is_file_there(file))
                    })
                });
                if !has_some {
                    continue;
                }
                let Some((bounds, display_id)) = crate::window_place::opening_at(&saved.place, cx)
                else {
                    continue;
                };
                let options = WindowOptions {
                    window_bounds: Some(bounds),
                    display_id,
                    titlebar: Some(crate::title_bar_options("xmide")),
                    window_min_size: Some(size(px(320.0), px(200.0))),
                    ..Default::default()
                };
                let result = cx.open_window(options, |window, cx| {
                    let root = cx.new(|cx| DetachedWindow::new(workspace.clone(), window, cx));
                    workspace.update(cx, |workspace, cx| {
                        let before = std::mem::take(&mut opened);
                        opened = workspace.restore_window(&panes, &tabs, before, window, cx);
                    });
                    root
                });
                if let Err(error) = result {
                    eprintln!("xmide: cannot open a window of the folder again: {error}");
                }
            }
            workspace.update(cx, |workspace, _| {
                workspace.session_files = None;
                workspace.restoring_session = false;
            });
            // The user is in the main window, as when the folder opens with none other.
            let _ = main.update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    let pane = workspace.main_area().pane.clone();
                    workspace.activate_pane(&pane, cx);
                    workspace.focus_active_tab(window, cx);
                });
                window.activate_window();
            });
        });
    }

    /// Gives `window`, just opened for it, an editor area split as `panes` says with the
    /// tabs it had. Returns what is open, as [`Self::restore_panes`] does.
    fn restore_window(
        &mut self,
        panes: &SessionPanes,
        tabs: &[SessionTab],
        opened: HashMap<usize, EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> HashMap<usize, EntityId> {
        let mut area = EditorArea::new(window, cx);
        area.detached = true;
        let pane = area.pane.clone();
        self.other_areas.push(area);
        let its = window.window_handle().window_id();
        let place = crate::window_place::place_of(window, cx);
        self.window_places.insert(its, place);
        // Its area is the one in use while it is filled.
        self.activate_pane(&pane, cx);
        let (opened, used) = self.restore_panes(panes, tabs, opened, window, cx);
        if let Some(used) = used {
            self.activate_pane(&used, cx);
        }
        opened
    }

    /// Hands the view tabs that were open the last time to their owners, those that have
    /// registered. The others wait: called again when [`ViewTabRestorers`] changes.
    pub(crate) fn restore_saved_views(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(restorers) = cx.try_global::<ViewTabRestorers>() else {
            return;
        };
        let restorers = restorers.0.clone();
        let saved = std::mem::take(&mut self.saved_views);
        for saved in saved {
            match restorers.get(&saved.owner) {
                Some(restore) => restore(saved, self, window, cx),
                None => self.saved_views.push(saved),
            }
        }
    }
}
