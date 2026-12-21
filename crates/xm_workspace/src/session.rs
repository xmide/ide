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

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::Entity;
use gpui::{App, Context, EntityId, Global, Window};
use xm_project::{Breakpoints, Session, SessionPanes, SessionTab};

use crate::{Axis, Direction, Pane, Workspace};

/// The folder the sessions are kept in. While this global is not set, nothing is
/// remembered.
pub struct SessionStore(pub PathBuf);

impl SessionStore {
    /// The user's own sessions folder: see [`xm_project::sessions_dir`].
    pub fn of_user() -> Option<Self> {
        xm_project::sessions_dir().map(Self)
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
    /// The project's folder, if one is open and sessions are kept.
    fn session_place(&self, cx: &App) -> Option<(PathBuf, PathBuf)> {
        let project = self.project.as_ref()?;
        let folder = project.entry(project.root()).path().to_path_buf();
        Some((cx.try_global::<SessionStore>()?.0.clone(), folder))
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

    /// What is open now: every file that has a tab, once, and every view tab that has a
    /// state, pane after pane. The view tabs still waiting for their owner come last: an
    /// owner that is late, or missing this once, does not lose them.
    fn session_now(&self, cx: &App) -> Session {
        let mut session = Session::default();
        session.breakpoints = self.breakpoints.saved();
        session.debug_choices = self.debug_choices.clone();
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
                let Some(view) = pane.view(index).map(|view| view.entity_id()) else {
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
        session.panes = self.session_panes(&places, cx);
        session
            .tabs
            .extend(self.saved_views.iter().map(|saved| SessionTab::View {
                owner: saved.owner.clone(),
                title: saved.title.clone(),
                state: saved.state.clone(),
            }));
        session
    }

    /// How the editor area of the main window is split, if it is, with the tabs of each
    /// pane as `places` has them in the session.
    fn session_panes(&self, places: &HashMap<EntityId, usize>, cx: &App) -> Option<SessionPanes> {
        let area = self.main_area();
        if area.panes.len() < 2 {
            return None;
        }
        let mut pane = |id: EntityId| {
            let (mut tabs, mut active) = (Vec::new(), None);
            let entity = area.panes.iter().find(|pane| pane.entity_id() == id);
            if let Some(pane) = entity.map(|pane| pane.read(cx)) {
                for index in 0..pane.tab_count() {
                    let view = pane.view(index).map(|view| view.entity_id());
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
        Some(area.group.fold(&mut pane, &mut split))
    }

    /// Splits the editor area as `panes` says, from its one pane, and opens in each pane
    /// the files it had: a file of several panes is one document. A pane left with nothing,
    /// its files being gone, goes. Returns the tabs of `tabs` it opened, and the pane the
    /// user was in.
    fn restore_panes(
        &mut self,
        panes: &SessionPanes,
        tabs: &[SessionTab],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (HashMap<usize, EntityId>, Option<Entity<Pane>>) {
        let mut built = BuiltPanes::default();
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
                    let Some(file) = file.filter(|file| file.is_file()) else {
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
        let Some((sessions, folder)) = self.session_place(cx) else {
            return;
        };
        let session = self.session_now(cx);
        if self.restoring_session || self.session == session {
            return;
        }
        if let Err(error) = session.save(&sessions, &folder) {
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
        let saved = place.and_then(|(sessions, folder)| Session::load(&sessions, &folder));
        // With nothing saved, what is open now is this folder's session from the next
        // change on.
        self.session = Session::default();
        self.saved_views.clear();
        // Before its files open: they show their breakpoints as they do.
        let breakpoints = saved.as_ref().map(|saved| saved.breakpoints.as_slice());
        self.breakpoints = Breakpoints::from_saved(breakpoints.unwrap_or_default());
        let choices = saved.as_ref().map(|saved| saved.debug_choices.clone());
        self.debug_choices = choices.unwrap_or_default();
        let Some(saved) = saved else {
            return;
        };
        self.restoring_session = true;
        let hidden = saved.hidden_bottom_panels.iter();
        self.hidden_bottom_panels = hidden.map(|id| id.clone().into()).collect();
        // Shown before drawing if it is registered, or when it is: `forget_removed_panels`.
        self.wanted_bottom_panel = saved.bottom_panel.clone().map(Into::into);
        let shown = self.active_bottom_panel.as_ref();
        if shown.is_some_and(|id| self.hidden_bottom_panels.contains(id)) {
            self.active_bottom_panel = None;
        }
        let active = saved.active.and_then(|active| saved.tabs.get(active));
        // The panes first, with their tabs: what is in none of them opens after, in the
        // pane the user was in.
        let panes = saved.panes.as_ref();
        let panes = panes.map(|panes| self.restore_panes(panes, &saved.tabs, window, cx));
        let (placed, used) = panes.unwrap_or_default();
        if let Some(used) = &used {
            self.activate_pane(used, cx);
        }
        let shown = used.as_ref().and_then(|used| used.read(cx).active_index());
        for (index, tab) in saved.tabs.iter().enumerate() {
            match tab {
                SessionTab::File { .. } if placed.contains_key(&index) => {}
                SessionTab::File { file } if file.is_file() => self.open_file(file, window, cx),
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
            (Some(used), Some(shown)) => {
                used.update(cx, |pane, cx| {
                    pane.activate_tab(shown);
                    cx.notify();
                });
                self.activate_pane(&used, cx);
                self.focus_active_tab(window, cx);
            }
            _ => {
                // Opening a file that has a tab goes to that tab.
                let file = active.and_then(SessionTab::file);
                if let Some(file) = file.filter(|file| file.is_file()) {
                    self.open_file(file, window, cx);
                }
            }
        }
        self.restoring_session = false;
        self.session = saved;
        self.restore_saved_views(window, cx);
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
