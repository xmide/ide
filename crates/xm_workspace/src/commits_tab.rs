//! The History tab of a repository: a row for each commit, the last first, with the lines
//! between them, and under them all that is known of the chosen one. Only the rows in view are
//! drawn, and more commits are read as they are scrolled to (decision-102).

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext, ClickEvent, ClipboardItem, Context, DismissEvent, Div, Entity,
    FocusHandle, Focusable, FontWeight, Hsla, KeyDownEvent, Modifiers, MouseButton, MouseDownEvent,
    PathBuilder, Pixels, Point, ScrollStrategy, SharedString, Stateful, Subscription,
    UniformListScrollHandle, WeakEntity, Window, canvas, div, point, prelude::*, px, relative,
    uniform_list,
};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use xm_icons::{Icon, icon};
use xm_scm::{Commit, CommitName, Graph, GraphRow, NameKind, Repository};
use xm_theme::{OneLine, ThemeColors};

use crate::changed_lines::path_inside;
use crate::custom_editors::CustomEditorView;
use crate::files::in_open_window;
use crate::history_limits::Limits;
use crate::icon_button::row_button;
use crate::line_actions::selected_lines;
use crate::source_control_actions::{HistoryTarget, RunHistoryAction, run_history_action};
use crate::{
    ContextMenu, ContextMenuItem, History, HistoryEvent, Notification, NotificationLevel,
    SourceControl, Workspace, notify,
};

const ROW_HEIGHT: Pixels = px(26.0);
/// How high the part is that says all of a commit.
const ABOUT_HEIGHT: Pixels = px(190.0);
/// How wide a lane of the graph is, and how many are drawn: what is in others is cut off.
const LANE: f32 = 14.0;
const MOST_LANES: usize = 24;
/// More commits are read when so many or fewer are under those in view.
const AHEAD: usize = 250;

/// Shows the history of another repository of the window in the tab.
#[derive(Clone, Debug, PartialEq, Eq, gpui::Action)]
#[action(namespace = history, no_json)]
struct ShowRepository(Arc<str>, PathBuf);

#[derive(Clone, Debug, PartialEq, Eq, gpui::Action)]
#[action(namespace = history, no_json)]
struct CopyWords(String);

pub(crate) struct CommitsTab {
    workspace: WeakEntity<Workspace>,
    /// Whose history it is: the provider and the folder.
    owner: Arc<str>,
    root: PathBuf,
    /// What it was called last.
    name: String,
    history: Option<Shown>,
    /// The commit that is chosen, by its id, and where it is if it was read.
    chosen: Option<(String, Option<usize>)>,
    /// Another that is chosen with it, to compare the two.
    second: Option<(String, usize)>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    menu: Option<(Entity<ContextMenu>, Subscription)>,
    pub(crate) limits: Limits,
    /// The first commit in view when it was last drawn, and where it was.
    top: Option<(String, usize)>,
    _changes: Subscription,
}

/// The history and what is drawn beside each of its commits.
struct Shown {
    history: Entity<History>,
    graph: Graph,
    /// `None` for those between which others are left out.
    rows: Vec<Option<GraphRow>>,
    _events: Subscription,
}

impl Focusable for CommitsTab {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub(crate) fn has_history(repository: &Repository) -> bool {
    let info = repository.info.as_ref();
    info.is_some_and(|it| it.history.is_some())
}

/// The repositories of a window that have a history.
fn with_history<'a>(workspace: &'a Workspace, cx: &'a App) -> Vec<&'a Repository> {
    let all = workspace.repositories(cx);
    all.filter(|it| has_history(it)).collect()
}

fn name_of(repository: &Repository) -> String {
    let info = repository.info.as_ref();
    info.map(|it| it.name.clone()).unwrap_or_default()
}

impl CommitsTab {
    fn new(
        workspace: WeakEntity<Workspace>,
        (owner, root): (Arc<str>, PathBuf),
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            workspace,
            owner,
            root,
            name: String::new(),
            history: None,
            chosen: None,
            second: None,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            menu: None,
            limits: Limits::default(),
            top: None,
            _changes: cx.observe_global::<SourceControl>(|_, cx| cx.notify()),
        }
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The repository, if it is open in the window.
    fn repository<'a>(&self, cx: &'a App) -> Option<&'a Repository> {
        let workspace = self.workspace.upgrade()?;
        let mut all = workspace.read(cx).repositories(cx);
        // What the entity holds does not outlive it, what the model holds does.
        let id = all
            .find(|it| it.root == self.root && it.owner == self.owner)?
            .id;
        cx.global::<SourceControl>().repositories().get(id)
    }

    /// Reads the history of the repository that is there now: it is another when it was
    /// closed and opened again, as when its plugin is.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let repository = self.repository(cx).filter(|it| has_history(it));
        let Some((id, name)) = repository.map(|it| (it.id, name_of(it))) else {
            return;
        };
        self.name = name;
        if let Some(shown) = &self.history {
            if shown.history.read(cx).repository() != id {
                let history = shown.history.clone();
                history.update(cx, |history, cx| history.set_repository(id, cx));
            }
            return;
        }
        let query = self.limits.query(cx);
        let history = cx.new(|cx| History::new(id, query, cx));
        let events = cx.subscribe(&history, |this, history, event, cx| {
            this.take(&history, *event, cx);
        });
        self.history = Some(Shown {
            history,
            graph: Graph::default(),
            rows: Vec::new(),
            _events: events,
        });
    }

    fn take(&mut self, history: &Entity<History>, event: HistoryEvent, cx: &mut Context<Self>) {
        cx.notify();
        let Some(shown) = self.history.as_mut().filter(|it| it.history == *history) else {
            return;
        };
        let read = history.read(cx).commits();
        let has_gaps = history.read(cx).query().leaves_gaps();
        if event == HistoryEvent::Replaced {
            (shown.graph, shown.rows) = (Graph::default(), Vec::new());
            let find = |id: &String| read.iter().position(|it| it.id == *id);
            // One that was changed is gone, and is not to be looked for in all the others.
            if let Some((id, Some(_))) = &self.chosen {
                self.chosen = find(id).map(|at| (id.clone(), Some(at)));
            }
            let second = self.second.take().filter(|_| self.chosen.is_some());
            self.second = second.and_then(|(id, _)| find(&id).map(|at| (id, at)));
            // What was looked at stays where it is, unless it was the last one.
            if let Some((id, before)) = self.top.take().filter(|it| it.1 > 0)
                && let Some(now) = find(&id)
            {
                let list = self.scroll.0.borrow().base_handle.clone();
                let down = ROW_HEIGHT * (now as f32 - before as f32);
                list.set_offset(list.offset() - point(px(0.0), down));
            }
        }
        let from = shown.rows.len();
        for (index, commit) in read.iter().enumerate().skip(from) {
            let row = (!has_gaps).then(|| shown.graph.add(commit));
            shown.rows.push(row);
            if let Some((id, at @ None)) = &mut self.chosen
                && *id == commit.id
            {
                *at = Some(index);
                self.scroll.scroll_to_item(index, ScrollStrategy::Center);
            }
        }
        // One that was gone to and is not there yet.
        if self.is_sought(cx) && history.read(cx).error().is_none() {
            history.update(cx, |history, cx| history.read_more(cx));
        }
    }

    pub(crate) fn shown_history(&self) -> Option<Entity<History>> {
        self.history.as_ref().map(|it| it.history.clone())
    }

    pub(crate) fn workspace(&self) -> &WeakEntity<Workspace> {
        &self.workspace
    }

    /// The commit that is chosen is to be looked for in what is read next.
    pub(crate) fn seek_chosen(&mut self) {
        if let Some((_, at)) = &mut self.chosen {
            *at = None;
        }
    }

    pub(crate) fn stop_seeking(&mut self) {
        self.chosen.take_if(|(_, at)| at.is_none());
    }

    /// Whether the repository is open and has a history now.
    pub(crate) fn is_there(&self, cx: &App) -> bool {
        self.repository(cx).is_some_and(has_history)
    }

    /// Others come: they are looked at from the first.
    pub(crate) fn forget_place(&mut self) {
        (self.second, self.top) = (None, None);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    /// Whether the chosen commit is still to be read.
    fn is_sought(&self, cx: &App) -> bool {
        let is_whole = |it: &Shown| it.history.read(cx).is_whole();
        matches!(self.chosen, Some((_, None))) && !self.history.as_ref().is_none_or(is_whole)
    }

    fn count(&self) -> usize {
        self.history.as_ref().map_or(0, |it| it.rows.len())
    }

    fn commit<'a>(&self, index: usize, cx: &'a App) -> Option<&'a Commit> {
        let history = &self.history.as_ref()?.history;
        history.read(cx).commits().get(index)
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(id) = self.commit(index, cx).map(|it| it.id.clone()) {
            self.chosen = Some((id, Some(index)));
            self.second = None;
            self.show_row(index);
            cx.notify();
        }
    }

    /// A click with the key held that adds to what is chosen, or takes one of two from it.
    fn choose_too(&mut self, index: usize, cx: &mut Context<Self>) {
        let first = self.chosen.as_ref().and_then(|it| it.1);
        let second = self.second.as_ref().map(|it| it.1);
        match (first, second) {
            (Some(first), Some(second)) if index == second => self.choose(first, cx),
            (Some(first), Some(second)) if index == first => self.choose(second, cx),
            _ => self.choose_second(index, cx),
        }
    }

    /// Chooses another commit beside the one that is chosen. Only if the provider can do
    /// something to two.
    fn choose_second(&mut self, index: usize, cx: &mut Context<Self>) {
        let id = self.commit(index, cx).map(|it| it.id.clone());
        let first = self.chosen.as_ref().and_then(|it| it.1);
        if first.is_none_or(|it| it == index) || self.actions_on_commits(true, cx).is_empty() {
            return self.choose(index, cx);
        }
        self.second = id.map(|id| (id, index));
        self.show_row(index);
        cx.notify();
    }

    /// The commits that are chosen, the one further down first.
    fn chosen_commits(&self) -> Vec<String> {
        let first = self.chosen.as_ref();
        let first = first.and_then(|(id, at)| Some((at.as_ref()?, id)));
        let second = self.second.as_ref().map(|(id, at)| (at, id));
        let mut both: Vec<_> = first.into_iter().chain(second).collect();
        both.sort_by(|a, b| b.0.cmp(a.0));
        both.into_iter().map(|(_, id)| id.clone()).collect()
    }

    /// The file whose history is shown, if it is that of one.
    fn file(&self, cx: &App) -> Option<String> {
        let history = self.shown_history()?.read(cx);
        history.file().map(str::to_owned)
    }

    /// The first thing that can be done to what is chosen that shows what that changed.
    fn opening(&self, cx: &App) -> Option<(SharedString, SharedString)> {
        let count = self.chosen_commits().len();
        let id = self.repository(cx).filter(|_| count > 0)?.id;
        let mut actions =
            cx.global::<SourceControl>()
                .commit_actions(id, count > 1, self.file(cx).is_some());
        let action = actions.find(|it| it.opens)?;
        Some((action.id.clone(), action.title.clone()))
    }

    /// What the provider can do now to a commit, or to two: the id and the title of each.
    fn actions_on_commits(&self, two: bool, cx: &App) -> Vec<(SharedString, SharedString)> {
        let Some(id) = self.repository(cx).map(|it| it.id) else {
            return Vec::new();
        };
        let in_file = self.file(cx).is_some();
        let all = cx.global::<SourceControl>();
        let actions = all.commit_actions(id, two, in_file);
        actions
            .map(|it| (it.id.clone(), it.title.clone()))
            .collect()
    }

    fn run(&mut self, asked: &RunHistoryAction, cx: &mut Context<Self>) {
        if let Some(id) = self.repository(cx).map(|it| it.id) {
            run_history_action(id, asked, cx);
        }
    }

    /// Shows what the chosen commit changed, or what is not the same in the two.
    fn open(&mut self, cx: &mut Context<Self>) {
        if let Some((id, _)) = self.opening(cx) {
            let target = HistoryTarget::Commits(self.chosen_commits());
            let file = self.file(cx);
            self.run(&RunHistoryAction { id, target, file }, cx);
        }
    }

    /// The menu of what is chosen, or that of the names of a commit.
    fn open_commit_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.chosen_commits();
        let actions = self.actions_on_commits(ids.len() > 1, cx).into_iter();
        let items = actions.map(|(id, title)| {
            let target = HistoryTarget::Commits(ids.clone());
            let file = self.file(cx);
            ContextMenuItem::new(title, RunHistoryAction { id, target, file })
        });
        let mut items: Vec<_> = items.collect();
        let commit = self.chosen.as_ref().and_then(|it| self.commit(it.1?, cx));
        if let Some(commit) = commit.filter(|_| ids.len() == 1) {
            let message = [&*commit.summary, &*commit.body].join("\n\n");
            let message = message.trim_end().to_owned();
            items.push(ContextMenuItem::new(
                "Copy Id",
                CopyWords(commit.id.clone()),
            ));
            items.push(ContextMenuItem::new("Copy Message", CopyWords(message)));
        }
        self.open_menu(items, at, window, cx);
    }

    fn open_name_menu(
        &mut self,
        name: &CommitName,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut items = Vec::new();
        if let Some(repository) = self.repository(cx).map(|it| it.id) {
            let all = cx.global::<SourceControl>();
            items.extend(all.name_actions(repository, name).map(|it| {
                let (id, target) = (it.id.clone(), HistoryTarget::Name(name.id.clone()));
                let file = None;
                ContextMenuItem::new(it.title.clone(), RunHistoryAction { id, target, file })
            }));
        }
        items.push(ContextMenuItem::new(
            "Copy Name",
            CopyWords(name.title.clone()),
        ));
        self.open_menu(items, at, window, cx);
    }

    /// A name with its menu: the one at `at` of those of a commit, in the part `place`.
    fn render_name_of(
        &self,
        name: &CommitName,
        (place, row, at): (&'static str, usize, usize),
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = xm_theme::colors(cx);
        let its = name.clone();
        let menu = cx.listener(move |this, event: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            this.open_name_menu(&its, event.position, window, cx);
        });
        let selector = format!("{place}-{row}-{at}");
        render_name(name, &colors)
            .debug_selector(|| selector)
            .hover(|it| it.bg(colors.border))
            .on_mouse_down(MouseButton::Right, menu)
            .into_any_element()
    }

    /// Brings a row into view at the end it comes from: what is said of it may cover the last ones.
    fn show_row(&self, index: usize) {
        let is_above = self.top.as_ref().is_some_and(|it| index <= it.1);
        let end = match is_above {
            true => ScrollStrategy::Top,
            false => ScrollStrategy::Bottom,
        };
        self.scroll.scroll_to_item(index, end);
    }

    /// Goes to a commit, reading on until it is there.
    fn go_to(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(history) = self.history.as_ref().map(|it| it.history.clone()) else {
            return;
        };
        let read = history.read(cx).commits();
        // It is a parent: after the one that is chosen.
        let from = self.chosen.as_ref().and_then(|it| it.1).unwrap_or(0);
        let found = read[from.min(read.len())..]
            .iter()
            .position(|it| it.id == id);
        match found {
            Some(at) => self.choose(from + at, cx),
            // It may be one of those that are left out.
            None if history.read(cx).query().leaves_gaps() => {
                self.chosen = Some((id, None));
                self.limits.clear_gaps(cx);
                self.limit(cx);
            }
            None => {
                self.chosen = Some((id, None));
                history.update(cx, |history, cx| history.read_more(cx));
                cx.notify();
            }
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.on_key_in_limits(event, window, cx) {
            return;
        }
        let Some(last) = self.count().checked_sub(1) else {
            return;
        };
        let extends = event.keystroke.modifiers == Modifiers::shift();
        if event.keystroke.modifiers.modified() && !extends {
            return;
        }
        if event.keystroke.key == "enter" {
            cx.stop_propagation();
            return self.open(cx);
        }
        let first = self.chosen.as_ref().and_then(|it| it.1);
        let second = self.second.as_ref().map(|it| it.1);
        let at = second.filter(|_| extends).or(first);
        let list = self.scroll.0.borrow().base_handle.bounds().size.height;
        let page = ((list / ROW_HEIGHT) as usize).saturating_sub(1).max(1);
        let next = match (event.keystroke.key.as_str(), at) {
            ("home", _) | ("up" | "down" | "pageup" | "pagedown", None) => 0,
            ("end", _) => last,
            ("up", Some(at)) => at.saturating_sub(1),
            ("down", Some(at)) => at + 1,
            ("pageup", Some(at)) => at.saturating_sub(page),
            ("pagedown", Some(at)) => at + page,
            _ => return,
        };
        cx.stop_propagation();
        match extends {
            true => self.choose_second(next.min(last), cx),
            false => self.choose(next.min(last), cx),
        }
    }

    /// Shows the history of another repository of the window.
    pub(crate) fn show(&mut self, owner: Arc<str>, root: PathBuf, cx: &mut Context<Self>) {
        if (&owner, &root) != (&self.owner, &self.root) {
            (self.owner, self.root) = (owner, root);
            (self.history, self.chosen, self.top) = (None, None, None);
            self.second = None;
            self.menu = None;
            self.limits.forget_repository();
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
        }
    }

    fn open_repositories(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let all = with_history(workspace.read(cx), cx).into_iter();
        let items = all.map(|it| {
            let show = ShowRepository(it.owner.clone(), it.root.clone());
            ContextMenuItem::new(name_of(it), show)
        });
        self.open_menu(items.collect(), at, window, cx);
    }

    fn open_menu(
        &mut self,
        items: Vec<ContextMenuItem>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() {
            return;
        }
        let menu = cx.new(|cx| ContextMenu::new(items, at, window, cx));
        let closed = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, window, cx| {
            this.menu = None;
            this.focus.focus(window);
            cx.notify();
        });
        // The press that opened it gives the keyboard to the tab after this.
        let focus = menu.focus_handle(cx);
        cx.defer_in(window, move |_, window, _| focus.focus(window));
        self.menu = Some((menu, closed));
        cx.notify();
    }

    fn render_header(&self, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let workspace = self.workspace.upgrade();
        let has_others = workspace.is_some_and(|it| {
            let all = with_history(it.read(cx), cx);
            all.iter()
                .any(|it| it.root != self.root || it.owner != self.owner)
        });
        let repository = self.repository(cx);
        let head = match repository {
            Some(it) => it.info.as_ref().and_then(|it| it.head.as_ref()),
            None => None,
        };
        let head = head.map(|head| head.name.clone());
        let head = match repository {
            Some(_) => head,
            None => Some("not open in this window any more".into()),
        };
        let name = self.name.clone();
        let name = div()
            .id("commits-repository")
            .debug_selector(|| "commits-repository".into())
            .min_w_0()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py(px(3.0))
            .rounded(px(5.0))
            .child(
                div()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .one_line(name),
            )
            .when(has_others, |it| {
                it.cursor_pointer()
                    .hover(|it| it.bg(colors.list_selection_background))
                    .child(icon(Icon::ChevronDown, px(12.0), colors.text_muted))
                    .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                        this.open_repositories(event.position(), window, cx);
                    }))
            });
        let shown = self.history.as_ref().map(|it| it.history.read(cx));
        let is_searching = shown.is_some_and(|it| it.is_reading() && it.query().leaves_gaps());
        let searching = is_searching.then(|| "Searching…".to_owned());
        let count = shown.filter(|it| it.is_whole()).map(|it| {
            let count = it.commits().len();
            let words = if count == 1 {
                "1 commit"
            } else {
                &format!("{count} commits")
            };
            words.to_owned()
        });
        div()
            .flex_none()
            .h(px(36.0))
            .px_1()
            .flex()
            .items_center()
            .gap_2()
            .border_b_1()
            .border_color(colors.surface_border)
            .child(name)
            .children(head.map(|head| {
                let head = div().min_w_0().one_line(head);
                head.text_color(colors.text_muted)
            }))
            .child(div().flex_1())
            .children(
                searching
                    .or(count)
                    .map(|count| div().px_2().text_color(colors.text_muted).child(count)),
            )
    }

    fn render_commit(
        &self,
        index: usize,
        zone: &TimeZone,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let colors = xm_theme::colors(cx);
        let row = self.history.as_ref()?.rows.get(index)?;
        let commit = self.commit(index, cx)?;
        let is_first = self.chosen.as_ref().is_some_and(|it| it.1 == Some(index));
        let is_chosen = is_first || self.second.as_ref().is_some_and(|it| it.1 == index);
        let names = commit.names.iter().take(4).enumerate();
        let names =
            names.map(|(at, name)| self.render_name_of(name, ("commit-name", index, at), cx));
        let names: Vec<_> = names.collect();
        let more = commit.names.len().saturating_sub(4);
        let more = (more > 0).then(|| muted(format!("+{more}"), &colors).flex_none());
        // They give way to the rest.
        let names = (!names.is_empty()).then(|| {
            let line = div().min_w_0().max_w(relative(0.4)).overflow_hidden();
            line.flex().gap_1().children(names).children(more)
        });
        let unsent = commit.is_unsent.then(|| {
            let unsent = div().flex_none().text_color(colors.accent);
            unsent.child("↑")
        });
        let muted_part = |width: f32, words: String| {
            let words = div().w_full().one_line(words);
            let part = div().flex_none().w(px(width)).text_color(colors.text_muted);
            part.child(words)
        };
        let line = div()
            .id(("commit", index))
            .debug_selector(move || format!("commit-{index}"))
            .w_full()
            .h(ROW_HEIGHT)
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .when(is_chosen, |it| it.bg(colors.list_selection_background))
            .hover(|it| it.bg(colors.list_selection_background))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.focus.focus(window);
                match (event.modifiers().secondary(), event.click_count()) {
                    (true, _) => this.choose_too(index, cx),
                    (false, 2) => this.open(cx),
                    _ => this.choose(index, cx),
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    // Of the two that are chosen it is the menu of both.
                    let is_of_two = is_chosen && this.second.is_some();
                    if !is_chosen || is_of_two && this.actions_on_commits(true, cx).is_empty() {
                        this.choose(index, cx);
                    }
                    this.open_commit_menu(event.position, window, cx);
                }),
            )
            .children(
                row.clone()
                    .map(|row| render_graph(row, commit.is_head, &colors)),
            )
            .children(unsent)
            .children(names)
            .child(
                div()
                    .flex_1()
                    .min_w(px(80.0))
                    .when(commit.is_head, |it| it.font_weight(FontWeight::SEMIBOLD))
                    .child(div().w_full().one_line(commit.summary.clone())),
            )
            .child(muted_part(130.0, commit.author.clone()))
            .child(muted_part(
                125.0,
                date(commit.time, zone, "%-d %b %Y %H:%M"),
            ))
            .child(muted_part(70.0, commit.short_id.clone()));
        Some(line)
    }

    /// All that is known of the chosen commit.
    fn render_chosen(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let colors = xm_theme::colors(cx);
        let Some((id, at)) = self.chosen.as_ref() else {
            // It has its place from the start: the rows do not move under a second click.
            let about = div().flex_none().h(ABOUT_HEIGHT).p_3();
            let about = about.border_t_1().border_color(colors.surface_border);
            let words = muted("Choose a commit to read all of it.".into(), &colors);
            return (self.count() > 0).then(|| about.child(words).into_any_element());
        };
        let ids = self.chosen_commits();
        // What Enter does, for who does not know.
        let open = self.opening(cx).map(|(_, title)| {
            let open = xm_theme::button(false, cx).id("commit-open");
            let open = open.debug_selector(|| "commit-open".into()).flex_none();
            let open = open.on_click(cx.listener(|this, _, window, cx| {
                this.focus.focus(window);
                this.open(cx);
            }));
            open.child(div().max_w(px(220.0)).one_line(title))
        });
        let commit = at.and_then(|at| self.commit(at, cx));
        let about = div()
            .id(SharedString::from(format!("commit-about-{id}")))
            .debug_selector(|| "commit-about".into())
            .flex_none()
            .h(ABOUT_HEIGHT)
            .border_t_1()
            .border_color(colors.surface_border)
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .overflow_y_scroll();
        if let [old, new] = &ids[..] {
            let of = |id: &String| {
                let at = [*at, self.second.as_ref().map(|it| it.1)]
                    .into_iter()
                    .flatten();
                let mut both = at.filter_map(|at| self.commit(at, cx));
                let commit = both.find(|it| it.id == *id);
                commit.map(|it| format!("{} {}", it.short_id, it.summary))
            };
            let lines = [old, new].map(|id| div().one_line(of(id).unwrap_or_default()));
            let open = div().flex().children(open);
            return Some(about.children(lines).child(open).into_any_element());
        }
        let Some(commit) = commit else {
            let words = match self.is_sought(cx) {
                true => format!("Looking for {id}…"),
                false => format!("{id} is not in this history."),
            };
            return Some(about.child(muted(words, &colors)).into_any_element());
        };
        let who = match commit.email.is_empty() {
            true => commit.author.clone(),
            false => format!("{} <{}>", commit.author, commit.email),
        };
        let when = date(commit.time, &TimeZone::system(), "%A, %-d %B %Y %H:%M:%S");
        let copied = commit.id.clone();
        let copy = row_button("commit-copy".into(), "Copy the Id".into(), Icon::Files, cx);
        let copy = copy.on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
        });
        let parents = commit.parents.iter().enumerate().map(|(index, parent)| {
            let to = parent.clone();
            div()
                .id(("commit-parent", index))
                .debug_selector(move || format!("commit-parent-{index}"))
                .text_color(colors.accent)
                .cursor_pointer()
                .hover(|it| it.underline())
                .on_click(cx.listener(move |this, _, _, cx| this.go_to(to.clone(), cx)))
                .child(short(parent, commit))
        });
        let parents: Vec<_> = parents.collect();
        let parents = (!parents.is_empty()).then(|| {
            let title = if parents.len() == 1 {
                "Parent"
            } else {
                "Parents"
            };
            let line = div().flex().flex_wrap().gap_2();
            line.child(muted(title.into(), &colors)).children(parents)
        });
        let names = commit.names.iter().enumerate();
        let names =
            names.map(|(at, name)| self.render_name_of(name, ("commit-about-name", 0, at), cx));
        let names: Vec<_> = names.collect();
        let names = (!names.is_empty()).then(|| div().flex().flex_wrap().gap_1().children(names));
        let id = div().flex().items_center().gap_1();
        let id = id.child(muted(commit.id.clone(), &colors)).child(copy);
        let about = about
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(commit.summary.clone()),
                    )
                    .children(open),
            )
            .children(names)
            .child(muted(format!("{who}, {when}"), &colors))
            .child(id)
            .children(parents)
            .children((!commit.body.is_empty()).then(|| div().child(commit.body.clone())));
        Some(about.into_any_element())
    }
}

/// The id of a parent as long as the short one of its commit is.
fn short(id: &str, of: &Commit) -> String {
    match of.id.starts_with(&of.short_id) {
        true => id.chars().take(of.short_id.chars().count()).collect(),
        false => id.to_owned(),
    }
}

fn muted(words: String, colors: &ThemeColors) -> Div {
    div().text_color(colors.text_muted).child(words)
}

/// When a commit was written, as a clock in `zone` said it.
fn date(time: i64, zone: &TimeZone, how: &str) -> String {
    let at = Timestamp::from_second(time).ok();
    let at = at.map(|at| at.to_zoned_datetime(zone.clone()));
    at.map(|at| at.strftime(how).to_string())
        .unwrap_or_default()
}

fn render_name(name: &CommitName, colors: &ThemeColors) -> Div {
    let color = match name.kind {
        NameKind::Branch => colors.accent,
        NameKind::RemoteBranch => colors.terminal_ansi[4],
        NameKind::Tag => colors.terminal_ansi[3],
        NameKind::Other => colors.text_muted,
    };
    let text = div().max_w(px(160.0)).one_line(name.title.clone());
    div()
        .flex_none()
        .px(px(5.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(color.opacity(0.6))
        .text_size(px(11.0))
        .when(name.is_current, |it| {
            it.bg(color.opacity(0.2)).font_weight(FontWeight::SEMIBOLD)
        })
        .child(text)
}

/// The colour of a line of the graph.
fn line_color(color: u16, colors: &ThemeColors) -> Hsla {
    // Those of a terminal that are not black, white or red, which are for other things, and
    // that no theme of ours has twice.
    const FROM: [usize; 6] = [4, 2, 3, 5, 6, 10];
    colors.terminal_ansi[FROM[usize::from(color) % FROM.len()]]
}

/// The lines beside a commit and its dot: a ring for the one that the head is.
fn render_graph(row: GraphRow, is_head: bool, colors: &ThemeColors) -> impl IntoElement {
    let width = row.width().min(MOST_LANES) as f32 * LANE;
    let colors = *colors;
    let paint = move |bounds: gpui::Bounds<Pixels>, _, window: &mut Window, _: &mut App| {
        let (top, middle, bottom) = (bounds.top(), bounds.center().y, bounds.bottom());
        let x = |lane: u16| bounds.left() + px(LANE * (f32::from(lane) + 0.5));
        let mut draw = |from: Point<Pixels>, to: Point<Pixels>, color| {
            let mut path = PathBuilder::stroke(px(1.5));
            path.move_to(from);
            if from.x == to.x {
                path.line_to(to);
            } else {
                // It leaves one lane and comes to the other going down.
                let half = (from.y + to.y) / 2.0;
                path.cubic_bezier_to(to, point(from.x, half), point(to.x, half));
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, line_color(color, &colors));
            }
        };
        for line in &row.beside {
            draw(
                point(x(line.lane), top),
                point(x(line.lane), bottom),
                line.color,
            );
        }
        let commit = point(x(row.commit.lane), middle);
        for line in &row.from_above {
            draw(point(x(line.lane), top), commit, line.color);
        }
        for line in &row.to_below {
            draw(commit, point(x(line.lane), bottom), line.color);
        }
        let mut dot = |size: f32, color| {
            let size = px(size);
            let corner = commit - point(size / 2.0, size / 2.0);
            let bounds = gpui::Bounds::new(corner, gpui::size(size, size));
            window.paint_quad(gpui::fill(bounds, color).corner_radii(size / 2.0));
        };
        let color = line_color(row.commit.color, &colors);
        if is_head {
            dot(12.0, color);
            dot(8.0, colors.editor_background);
            dot(4.0, color);
        } else {
            dot(8.0, color);
        }
    };
    div()
        .flex_none()
        .w(px(width))
        .h_full()
        .overflow_hidden()
        .child(canvas(|_, _, _| (), paint).size_full())
}

impl Render for CommitsTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow(cx);
        let limits = self
            .history
            .is_some()
            .then(|| self.render_limits(window, cx));
        let colors = xm_theme::colors(cx);
        let count = self.count();
        let shown = self.history.as_ref().map(|it| it.history.read(cx));
        let error = shown.and_then(|it| it.error()).map(str::to_owned);
        let note = match (&error, count) {
            (Some(error), _) => Some(error.clone()),
            (None, 0) => Some(match shown {
                None => "The repository is not open, or its plugin gives no history.".into(),
                Some(it) if it.is_whole() && it.query().leaves_gaps() => {
                    "No commit is like that.".into()
                }
                Some(it) if it.is_whole() => "There are no commits.".into(),
                Some(_) => "Reading…".into(),
            }),
            _ => None,
        };
        let again = error.is_some().then(|| {
            let again = xm_theme::button(false, cx).id("commits-again");
            let again = again.on_click(cx.listener(|this, _, _, cx| {
                if let Some(shown) = &this.history {
                    let history = shown.history.clone();
                    history.update(cx, |history, cx| history.read_more(cx));
                }
            }));
            again.child("Try Again")
        });
        let note = note.map(|note| {
            let line = div().flex_none().p_3().flex().items_center().gap_3();
            line.child(muted(note, &colors)).children(again)
        });
        let rows = cx.processor(|this: &mut Self, range: Range<usize>, _, cx| {
            let top = this.commit(range.start, cx).map(|it| it.id.clone());
            this.top = top.map(|id| (id, range.start));
            if let Some(shown) = &this.history {
                let (history, end) = (shown.history.clone(), range.end);
                let chosen = this.chosen.as_ref().and_then(|it| it.1);
                let second = this.second.as_ref().map(|it| it.1);
                let used = chosen.max(second).map_or(0, |at| at + 1);
                // Not while it is being drawn.
                cx.defer(move |cx| {
                    history.update(cx, |history, cx| history.look_at(end, AHEAD, used, cx));
                });
            }
            let zone = TimeZone::system();
            let rows = range.filter_map(|index| this.render_commit(index, &zone, cx));
            rows.collect::<Vec<_>>()
        });
        let list = uniform_list("commits", count, rows).track_scroll(self.scroll.clone());
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_action(cx.listener(|this, action: &ShowRepository, window, cx| {
                this.show(action.0.clone(), action.1.clone(), cx);
                this.focus.focus(window);
            }))
            .on_action(cx.listener(|this, asked: &RunHistoryAction, _, cx| this.run(asked, cx)))
            .on_action(cx.listener(|_, CopyWords(words): &CopyWords, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(words.clone()));
            }))
            .bg(colors.editor_background)
            .text_color(colors.text)
            .text_size(px(13.0))
            .child(self.render_header(cx))
            .children(limits)
            .children(note)
            .child(
                div()
                    .debug_selector(|| "commits-list".into())
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(list.size_full()),
            )
            .children(self.render_chosen(cx))
            .children(
                self.menu
                    .as_ref()
                    .map(|(menu, _)| ContextMenu::overlay(menu, cx)),
            )
    }
}

impl Workspace {
    /// The repository whose history is shown when none is said: that of what is at hand, or
    /// the first that has one.
    pub(crate) fn repository_with_history<'a>(&'a self, cx: &'a App) -> Option<&'a Repository> {
        let at_hand = self.repository_at_hand(cx).filter(|it| has_history(it));
        at_hand.or_else(|| with_history(self, cx).first().copied())
    }

    /// Show History of Repository.
    pub(crate) fn show_history_at_hand(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let of = self.repository_with_history(cx);
        if let Some(of) = of.map(|it| (it.owner.clone(), it.root.clone())) {
            self.show_commits(of, None, window, cx);
        }
    }

    /// The repository that has the history of the file at `path`, and what it is called there.
    pub(crate) fn file_with_history(
        &self,
        path: &Path,
        cx: &App,
    ) -> Option<((Arc<str>, PathBuf), String)> {
        let repository = self.repository_of(path, cx).filter(|it| has_history(it))?;
        let inside = path_inside(repository, path).filter(|it| !it.is_empty())?;
        // One that was renamed since the last commit has its history under the name it had.
        let base = repository.info.as_ref()?.base.as_ref();
        let inside = match base {
            Some(base) => repository.path_in(&base.id, &inside).to_owned(),
            None => inside,
        };
        Some(((repository.owner.clone(), repository.root.clone()), inside))
    }

    /// The file the active tab is about, if its history can be shown.
    pub(crate) fn file_at_hand_with_history(
        &self,
        cx: &App,
    ) -> Option<((Arc<str>, PathBuf), String)> {
        self.file_with_history(&self.file_at_hand(cx)?, cx)
    }

    /// Show History of File.
    pub(crate) fn show_history_of_file_at_hand(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((of, file)) = self.file_at_hand_with_history(cx) {
            self.show_commits(of, Some((file, None)), window, cx);
        }
    }

    /// Show History of Selected Lines, or of that of the cursor. Of several selections it is that
    /// of the first.
    pub(crate) fn show_history_of_lines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, document)) = self.active_text_file(cx) else {
            return;
        };
        let Some((of, file)) = self.file_with_history(&path, cx) else {
            return;
        };
        let Some(editor) = self.active_editor(cx) else {
            return;
        };
        let editor = editor.read(cx);
        let selected = selected_lines(editor).into_iter().next();
        let lines = selected.unwrap_or_else(|| {
            let at = editor.buffer().clip_offset(editor.selection().head());
            let line = editor.buffer().offset_to_point(at).unwrap_or_default().line;
            line..line + 1
        });
        let found = self.lines_in_base(&path, &document, lines, cx);
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            in_open_window(&this, cx, |this, window, cx| {
                let (level, text) = match found {
                    Ok(Some(lines)) => {
                        return this.show_commits(of, Some((file, Some(lines))), window, cx);
                    }
                    Ok(None) => {
                        let text = "These lines are not in a version yet: they have no history.";
                        (NotificationLevel::Info, text.to_owned())
                    }
                    Err(error) => {
                        let text = format!("The last version of the file cannot be read: {error}");
                        (NotificationLevel::Error, text)
                    }
                };
                notify(Notification::new(level, "History", text), cx);
            });
        })
        .detach();
    }

    /// Goes to the tab with the history of a repository, which is one for all of them; with
    /// `file`, only what changed it, or these lines of it.
    pub(crate) fn show_commits(
        &mut self,
        of: (Arc<str>, PathBuf),
        file: Option<(String, Option<Range<u32>>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.commits_tab.as_ref().and_then(WeakEntity::upgrade);
        if let Some(tab) = open.filter(|it| self.pane_of(it.entity_id(), cx).is_some()) {
            tab.update(cx, |tab, cx| {
                tab.show(of.0, of.1, cx);
                match file {
                    Some((file, lines)) => tab.limit_to_file(file, lines, cx),
                    None => tab.limit_to_no_file(cx),
                }
            });
            return self.show_tab(tab.entity_id(), window, cx);
        }
        let this = cx.weak_entity();
        let tab = cx.new(|cx| CommitsTab::new(this, of, cx));
        if let Some((file, lines)) = file {
            tab.update(cx, |tab, cx| tab.limit_to_file(file, lines, cx));
        }
        self.commits_tab = Some(tab.downgrade());
        self.open_view_tab("History", CustomEditorView::new(tab, cx), window, cx);
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, TestAppContext, VisualTestContext, size};
    use xm_scm::{HistoryPage, RepositoryId, RepositoryInfo, RepositoryKind};

    use super::*;
    use crate::change_tabs::tests::{Asked, press};
    use crate::tests::{TestFolder, deck_provider, open_workspace, wait_until};
    use crate::{
        ActionOn, ActionRun, HistoryRequest, ProviderAction, SourceControlPanel, give_history,
    };

    /// The provider says that a repository has this history.
    fn holds(id: u64, history: Option<&str>, cx: &mut VisualTestContext) {
        let info = RepositoryInfo {
            name: format!("repository {id}"),
            kind: RepositoryKind::Main,
            parent: None,
            head: None,
            watched: Vec::new(),
            offers: Vec::new(),
            base: None,
            versions: Vec::new(),
            history: history.map(Into::into),
        };
        cx.update(|_, cx| {
            let all = cx.global_mut::<SourceControl>().repositories_mut();
            assert!(all.set_info("acme", RepositoryId(id), info));
        });
        cx.run_until_parked();
    }

    fn commit(id: String, parents: Vec<String>) -> Commit {
        Commit {
            short_id: id.clone(),
            summary: format!("Do {id}"),
            id,
            parents,
            author: "Alice".into(),
            email: "alice@example.com".into(),
            time: 1_700_000_000,
            body: String::new(),
            names: Vec::new(),
            is_head: false,
            is_unsent: false,
        }
    }

    /// Commits one after the other, from the one with the number `last`.
    fn line(last: usize, count: usize) -> Vec<Commit> {
        let commit = |at: usize| commit(format!("c{at}"), vec![format!("c{}", at - 1)]);
        (0..count).map(|at| commit(last - at)).collect()
    }

    /// Answers the only thing that was asked, which is `what`.
    #[track_caller]
    fn give(
        what: &str,
        commits: Vec<Commit>,
        next: Option<&str>,
        asked: &Asked,
        cx: &mut VisualTestContext,
    ) {
        cx.run_until_parked();
        let all = asked.take();
        let [line] = &all[..] else {
            panic!("{all:?}");
        };
        let (request, rest) = line
            .strip_prefix("history ")
            .unwrap()
            .split_once(' ')
            .unwrap();
        assert_eq!(rest, what);
        let request = HistoryRequest(request.parse().unwrap());
        let next = next.map(Into::into);
        let page = Ok(HistoryPage { commits, next });
        cx.update(|_, cx| give_history("acme", request, page, cx));
        cx.run_until_parked();
    }

    /// A window with a repository in its folder and another inside.
    fn open<'a>(
        name: &str,
        cx: &'a mut TestAppContext,
    ) -> (
        TestFolder,
        Entity<Workspace>,
        Asked,
        &'a mut VisualTestContext,
    ) {
        let folder = TestFolder::new(name, &["w/.deck", "w/in/.deck"]);
        let home = folder.0.canonicalize().unwrap();
        let (workspace, cx) = open_workspace(cx);
        let asked = cx.update(|_, cx| {
            let panels = cx.global_mut::<crate::SidePanelRegistry>();
            let (id, build) = (SourceControlPanel::ID, SourceControlPanel::build());
            panels
                .register(id, "Changes", Icon::GitBranch, build)
                .unwrap();
            deck_provider("acme", &home, cx)
        });
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.select_panel(&SourceControlPanel::ID.into(), cx);
            workspace.open_folder(home.join("w"), window, cx).unwrap();
        });
        cx.simulate_resize(size(px(1200.0), px(700.0)));
        wait_until(&workspace, "the repositories", cx, &|_| {
            asked.borrow().len() == 2
        });
        asked.borrow_mut().clear();
        (folder, workspace, asked, cx)
    }

    fn tab(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<CommitsTab> {
        cx.run_until_parked();
        let tab = workspace.read_with(cx, |it, _| it.commits_tab.as_ref()?.upgrade());
        tab.expect("a history is open")
    }

    /// The chosen commit and where it is.
    fn chosen(tab: &Entity<CommitsTab>, cx: &mut VisualTestContext) -> Option<(String, bool)> {
        cx.run_until_parked();
        tab.read_with(cx, |tab, _| {
            let (id, at) = tab.chosen.clone()?;
            Some((id, at.is_some()))
        })
    }

    #[gpui::test]
    fn a_history_is_read_as_it_is_looked_at(cx: &mut TestAppContext) {
        let (_folder, workspace, asked, cx) = open("commits-history", cx);
        holds(1, Some("one"), cx);
        let at = |id: &str| Some((id.to_owned(), true));

        // From the row of the repository in the Source Control view.
        let row = cx.debug_bounds("source-control-row-0").unwrap().center();
        cx.simulate_mouse_move(row, None, Modifiers::default());
        press("source-control-history-0", 1, cx);
        let tab = tab(&workspace, cx);
        let mut first = line(1000, 500);
        // One that was merged: it is in another lane.
        first[0].parents.push("side".into());
        first[1] = commit("side".into(), vec!["c900".into()]);
        first[2].id = "c999".into();
        first[2].parents = vec!["c997".into()];
        give("in 1: 500", first, Some("501"), &asked, cx);
        let lanes = tab.read_with(cx, |tab, _| {
            let rows = &tab.history.as_ref().unwrap().rows;
            [0, 1, 2, 99, 100, 101].map(|at| {
                let row = rows[at].as_ref().unwrap();
                (row.commit.lane, row.width())
            })
        });
        assert_eq!(lanes, [(0, 2), (1, 2), (0, 2), (0, 2), (0, 2), (0, 1)]);

        // There is enough under those in view. A commit that is gone to is in view then, and
        // the next ones are read.
        assert!(asked.borrow().is_empty());
        press("commit-1", 1, cx);
        assert_eq!(chosen(&tab, cx), at("side"));
        cx.simulate_keystrokes("down");
        assert_eq!(chosen(&tab, cx), at("c999"));
        cx.simulate_keystrokes("up up");
        // Its second parent, and the one of that.
        press("commit-parent-1", 1, cx);
        assert_eq!(chosen(&tab, cx), at("side"));
        press("commit-parent-0", 1, cx);
        assert_eq!(chosen(&tab, cx), at("c900"));
        assert!(asked.borrow().is_empty());
        cx.simulate_keystrokes("end");
        assert_eq!(chosen(&tab, cx), at("c501"));

        // The parent of the last one is in the page that is being read, after an empty one.
        press("commit-parent-0", 1, cx);
        assert_eq!(chosen(&tab, cx), Some(("c500".into(), false)));
        give("in 1: 500 after 501", Vec::new(), Some("x"), &asked, cx);
        give("in 1: 500 after x", line(500, 400), Some("101"), &asked, cx);
        assert_eq!(chosen(&tab, cx), at("c500"));
        assert!(cx.debug_bounds("commit-500").is_some());

        // Another commit on top: what was looked at stays where it is, and so does the chosen.
        let before = cx.debug_bounds("commit-500").unwrap();
        holds(1, Some("two"), cx);
        let in_view = tab.read_with(cx, |tab, cx| {
            let history = tab.history.as_ref().unwrap().history.read(cx);
            (history.commits().len(), history.is_reading())
        });
        assert_eq!(in_view, (900, true));
        // As many as it takes for those to be there.
        let count = asked.borrow()[0].rsplit(' ').next().unwrap().to_owned();
        assert!(("751".."790").contains(&count.as_str()), "{count}");
        let commits = line(1001, count.parse().unwrap());
        give(&format!("in 1: {count}"), commits, Some("x"), &asked, cx);
        assert_eq!(chosen(&tab, cx), at("c500"));
        let now = cx.debug_bounds("commit-501").unwrap();
        assert!(
            (now.origin.y - before.origin.y).abs() < px(1.0),
            "{now:?} {before:?}"
        );

        // One that is not there any more is not looked for.
        asked.take();
        tab.update(cx, |tab, cx| {
            tab.go_to("c1001".into(), cx);
            tab.choose(0, cx);
        });
        assert_eq!(chosen(&tab, cx), at("c1001"));
        holds(1, Some("three"), cx);
        give("in 1: 500", line(1000, 3), None, &asked, cx);
        assert_eq!(chosen(&tab, cx), None);
        assert!(asked.borrow().is_empty());
    }

    #[gpui::test]
    fn what_is_done_to_commits_and_names_is_what_the_provider_says(cx: &mut TestAppContext) {
        let (_folder, workspace, asked, cx) = open("history-actions", cx);
        let can = |actions: &[(&str, ActionOn)], cx: &mut VisualTestContext| {
            let action = |(id, on): &(&str, ActionOn)| ProviderAction {
                id: (*id).to_owned().into(),
                title: format!("Do {id}").into(),
                on: *on,
                groups: Vec::new(),
                names: match *id {
                    "switch" => vec![(NameKind::Branch, false)],
                    _ => Vec::new(),
                },
                opens: matches!(*id, "abort" | "show" | "compare"),
                button: None,
                when_offered: *id == "abort",
                of_file: false,
            };
            let actions = actions.iter().map(action).collect();
            cx.update(|_, cx| {
                cx.global_mut::<SourceControl>()
                    .set_actions("acme", actions);
            });
        };
        let (commit, commits, name) = (ActionOn::Commit, ActionOn::Commits, ActionOn::Name);
        let all = [
            ("abort", commit),
            ("show", commit),
            ("revert", commit),
            ("switch", name),
            ("delete", name),
            ("pull", ActionOn::Repository),
        ];
        can(&all, cx);
        holds(1, Some("one"), cx);
        cx.dispatch_action(crate::ShowRepositoryHistory);
        let tab = tab(&workspace, cx);
        let mut read = line(5, 4);
        let name = |title: &str, is_current| CommitName {
            id: format!("heads/{title}"),
            title: title.into(),
            kind: NameKind::Branch,
            is_current,
        };
        read[0].names = vec![name("main", true)];
        read[1].names = vec![name("side", false)];
        give("in 1: 500", read, None, &asked, cx);
        let right = |on: &'static str, cx: &mut VisualTestContext| {
            cx.run_until_parked();
            let at = cx.debug_bounds(on).unwrap_or_else(|| panic!("no {on}"));
            cx.simulate_mouse_down(at.center(), MouseButton::Right, Modifiers::default());
            cx.run_until_parked();
            tab.read_with(cx, |tab, cx| tab.menu.as_ref().unwrap().0.read(cx).labels())
        };
        let copies = ["Copy Id", "Copy Message"].map(String::from);
        let of_commit = [&["Do show".into(), "Do revert".into()][..], &copies].concat();

        // The menu is that of the commit it is opened on, which is chosen.
        assert_eq!(right("commit-2", cx), of_commit);
        cx.simulate_keystrokes("down down enter");
        cx.run_until_parked();
        assert_eq!(chosen(&tab, cx), Some(("c3".into(), true)));
        assert_eq!(asked.take(), [r#"run 1 revert in 1 on Commits(["c3"])"#]);
        // The first there is now is what opens one. The same is not begun twice.
        press("commit-1", 2, cx);
        cx.simulate_keystrokes("enter");
        assert_eq!(asked.take(), [r#"run 2 show in 1 on Commits(["c4"])"#]);
        cx.update(|_, cx| crate::finish_repository_action("acme", ActionRun(2), None, cx));
        press("commit-open", 1, cx);
        assert_eq!(asked.take(), [r#"run 3 show in 1 on Commits(["c4"])"#]);
        cx.update(|_, cx| crate::finish_repository_action("acme", ActionRun(3), None, cx));
        // Of a name, those for its kind; what is under it is not chosen.
        assert_eq!(right("commit-name-0-0", cx), ["Do delete", "Copy Name"]);
        cx.simulate_keystrokes("escape");
        assert_eq!(chosen(&tab, cx), Some(("c4".into(), true)));
        let of_side = ["Do switch", "Do delete", "Copy Name"];
        assert_eq!(right("commit-about-name-0-0", cx), of_side);
        cx.simulate_keystrokes("down enter");
        cx.run_until_parked();
        assert_eq!(asked.take(), [r#"run 4 switch in 1 on Name("heads/side")"#]);
        right("commit-name-1-0", cx);
        cx.simulate_keystrokes("up enter");
        cx.run_until_parked();
        let copied = cx.update(|_, cx| cx.read_from_clipboard()?.text());
        assert_eq!(copied.as_deref(), Some("side"));

        // Two are chosen only if something can be done to them.
        let both = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            tab.read_with(cx, |tab, _| tab.chosen_commits())
        };
        cx.simulate_keystrokes("shift-down");
        assert_eq!(both(cx), ["c3"]);
        can(&[&all[..], &[("compare", commits)]].concat(), cx);
        cx.simulate_keystrokes("up up shift-down shift-down");
        assert_eq!(both(cx), ["c3", "c5"]);
        cx.simulate_keystrokes("shift-end shift-down");
        assert_eq!(both(cx), ["c2", "c5"]);
        cx.simulate_keystrokes("shift-up");
        assert_eq!(both(cx), ["c3", "c5"]);
        assert_eq!(right("commit-0", cx), ["Do compare"]);
        cx.simulate_keystrokes("escape enter");
        assert_eq!(
            asked.take(),
            [r#"run 5 compare in 1 on Commits(["c3", "c5"])"#]
        );
        let at = cx.debug_bounds("commit-3").unwrap().center();
        cx.simulate_click(at, Modifiers::secondary_key());
        assert_eq!(both(cx), ["c2", "c5"]);
        cx.simulate_click(at, Modifiers::secondary_key());
        assert_eq!(both(cx), ["c5"]);
        // The first of two is taken from them as well.
        cx.simulate_click(at, Modifiers::secondary_key());
        let first = cx.debug_bounds("commit-0").unwrap().center();
        cx.simulate_click(first, Modifiers::secondary_key());
        assert_eq!(both(cx), ["c2"]);
        cx.simulate_keystrokes("home");
        // One that is gone when the history is read again is not chosen any more.
        cx.simulate_keystrokes("shift-down");
        assert_eq!(both(cx), ["c4", "c5"]);
        holds(1, Some("two"), cx);
        give("in 1: 500", vec![line(5, 1).remove(0)], None, &asked, cx);
        assert_eq!(both(cx), ["c5"]);
        // One that changes something is never what opens a commit.
        can(&all[2..], cx);
        cx.simulate_keystrokes("enter");
        assert_eq!(asked.take(), [""; 0]);
        can(&all, cx);
        // The menu of another is only for that one.
        assert_eq!(right("commit-0", cx), of_commit);
    }

    #[gpui::test]
    fn a_history_is_limited_to_what_the_user_says(cx: &mut TestAppContext) {
        let (folder, workspace, asked, cx) = open("history-limits", cx);
        holds(1, Some("one"), cx);
        cx.dispatch_action(crate::ShowRepositoryHistory);
        let tab = tab(&workspace, cx);
        give("in 1: 500", line(1000, 500), Some("x"), &asked, cx);
        let drawn = |cx: &mut VisualTestContext| {
            tab.read_with(cx, |tab, _| {
                let rows = &tab.history.as_ref().unwrap().rows;
                (rows.len(), rows.iter().flatten().count())
            })
        };
        assert_eq!(drawn(cx), (500, 500));
        cx.simulate_keystrokes("end");
        cx.run_until_parked();
        // The next page: it is not waited for.
        assert_eq!(asked.take().len(), 1);

        // What is typed is looked for after a pause, once, and at once with Enter.
        press("history-words", 1, cx);
        let long = std::time::Duration::from_secs(1);
        for word in [" so", "rt "] {
            cx.simulate_input(word);
            assert!(asked.borrow().is_empty());
        }
        cx.executor().advance_clock(long);
        let found = || vec![line(700, 1).remove(0), line(3, 1).remove(0)];
        give(r#"in 1: 500 with "sort""#, found(), None, &asked, cx);
        // No lines between commits that do not follow one another.
        assert_eq!(drawn(cx), (2, 0));
        press("history-author", 1, cx);
        cx.simulate_input("bob");
        cx.simulate_keystrokes("enter");
        let both = r#"in 1: 500 by "bob" with "sort""#;
        give(both, found(), None, &asked, cx);
        cx.executor().advance_clock(long);
        assert!(asked.borrow().is_empty());
        // Escape empties the box, and then leaves it; the keys of the list are not for a box.
        cx.simulate_keystrokes("escape");
        give(r#"in 1: 500 with "sort""#, found(), None, &asked, cx);
        cx.simulate_keystrokes("escape down down");
        assert_eq!(chosen(&tab, cx), Some(("c3".into(), true)));

        // The parent of one is not among them: all are shown, to find it.
        press("commit-parent-0", 1, cx);
        assert_eq!(chosen(&tab, cx), Some(("c2".into(), false)));
        give("in 1: 500", line(4, 2), Some("y"), &asked, cx);
        give("in 1: 500 after y", line(2, 1), None, &asked, cx);
        assert_eq!(chosen(&tab, cx), Some(("c2".into(), true)));
        assert_eq!(drawn(cx), (3, 3));

        // A commit that was found stays chosen when all are shown again.
        press("history-words", 1, cx);
        cx.simulate_input("c4");
        cx.simulate_keystrokes("enter");
        give(r#"in 1: 500 with "c4""#, line(4, 1), None, &asked, cx);
        press("commit-0", 1, cx);
        press("history-words", 1, cx);
        cx.simulate_keystrokes("escape");
        give("in 1: 500", line(5, 4), None, &asked, cx);
        assert_eq!(chosen(&tab, cx), Some(("c4".into(), true)));

        // The names are the provider's, those that are chosen are not offered again, and what
        // is reached from them has its lines.
        let name = |title: &str, kind| CommitName {
            id: format!("heads/{title}"),
            title: title.into(),
            kind,
            is_current: false,
        };
        let pick = |rows: &[&str], cx: &mut VisualTestContext| {
            press("history-branch", 1, cx);
            let all = asked.take();
            let number = all[0].strip_prefix("names ").unwrap();
            let number = number.strip_suffix(" in 1").unwrap().parse().unwrap();
            let names = vec![name("main", NameKind::Branch), name("v1", NameKind::Tag)];
            let request = crate::NamesRequest(number);
            cx.update(|_, cx| crate::give_names("acme", request, Ok(names), cx));
            cx.run_until_parked();
            let offered = workspace.read_with(cx, |it, cx| {
                let (picker, _) = it.command_palette.as_ref().unwrap();
                picker.read(cx).rows().cloned().collect::<Vec<_>>()
            });
            assert_eq!(offered, rows);
            cx.simulate_keystrokes("enter");
        };
        pick(&["main", "v1"], cx);
        let main = r#"in 1: 500 from ["heads/main"]"#;
        give(main, line(5, 3), None, &asked, cx);
        assert_eq!(drawn(cx), (3, 3));
        pick(&["v1"], cx);
        let two = r#"in 1: 500 from ["heads/main", "heads/v1"]"#;
        give(two, line(5, 3), None, &asked, cx);
        press("history-name-1", 1, cx);
        give(main, line(5, 3), None, &asked, cx);

        // The history of a file is of it alone, whatever it was limited to; that of its
        // repository after it is of all.
        let file = folder.0.canonicalize().unwrap().join("w/in/a.card");
        workspace.update_in(cx, |it, window, cx| {
            assert!(it.file_with_history(&file, cx).is_none());
            let file = file.parent().unwrap().with_file_name("b.card");
            let (of, file) = it.file_with_history(&file, cx).unwrap();
            it.show_commits(of, Some((file, None)), window, cx);
        });
        give(r#"in 1: 500 file "b.card""#, line(5, 1), None, &asked, cx);
        cx.dispatch_action(crate::ShowRepositoryHistory);
        give("in 1: 500", line(5, 3), Some("z"), &asked, cx);
        asked.take();

        // One that is still looked for is not looked for in what is found.
        press("commit-2", 1, cx);
        press("commit-parent-0", 1, cx);
        assert_eq!(chosen(&tab, cx), Some(("c2".into(), false)));
        asked.take();
        press("history-words", 1, cx);
        cx.simulate_input("c");
        cx.simulate_keystrokes("enter");
        assert_eq!(chosen(&tab, cx), None);
        give(r#"in 1: 500 with "c""#, line(9, 1), Some("w"), &asked, cx);
        asked.take();
        cx.simulate_keystrokes("escape");
        give("in 1: 500", line(5, 3), None, &asked, cx);

        // Names that come when the user is somewhere else are not offered.
        press("history-branch", 1, cx);
        let number = asked.take()[0].split(' ').nth(1).unwrap().parse().unwrap();
        cx.simulate_keystrokes("cmd-shift-p");
        let names = Ok(vec![name("main", NameKind::Branch)]);
        cx.update(|_, cx| crate::give_names("acme", crate::NamesRequest(number), names, cx));
        cx.run_until_parked();
        workspace.read_with(cx, |it, cx| {
            let (palette, _) = it.command_palette.as_ref().unwrap();
            assert!(palette.read(cx).rows().count() > 1);
        });
        cx.simulate_keystrokes("escape");

        // The command does it for the file of the active tab.
        let file = folder.0.canonicalize().unwrap().join("w/ñ.card");
        std::fs::write(&file, "").unwrap();
        workspace.update_in(cx, |it, window, cx| it.open_file(&file, window, cx));
        cx.run_until_parked();
        asked.take();
        cx.dispatch_action(crate::ShowFileHistory);
        give(r#"in 1: 500 file "ñ.card""#, line(5, 1), None, &asked, cx);
        // What is done to a commit there is told the file, and there is more to do.
        let action = |id: &str, of_file| ProviderAction {
            id: id.to_owned().into(),
            title: id.to_owned().into(),
            on: ActionOn::Commit,
            groups: Vec::new(),
            names: Vec::new(),
            opens: true,
            button: None,
            when_offered: false,
            of_file,
        };
        cx.update(|_, cx| {
            let actions = vec![action("show-file", true), action("show", false)];
            cx.global_mut::<SourceControl>()
                .set_actions("acme", actions);
        });
        press("commit-0", 2, cx);
        let of = r#"run 1 show-file in 1 on Commits(["c5"]) for ñ.card"#;
        assert_eq!(asked.take(), [of]);

        // Of the lines that are selected, or that of the cursor.
        let file = file.with_file_name("lines.card");
        std::fs::write(&file, "a\nb\nc\nd\n").unwrap();
        workspace.update_in(cx, |it, window, cx| it.open_file(&file, window, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("down shift-down shift-down");
        cx.dispatch_action(crate::ShowLineHistory);
        let of = r#"in 1: 500 file "lines.card" lines 1..3"#;
        give(of, line(5, 1), None, &asked, cx);
        // Until others take their place, those that are there are of the file.
        press("history-file", 1, cx);
        let of_all = asked.take();
        press("commit-0", 2, cx);
        let of = r#"run 2 show-file in 1 on Commits(["c5"]) for lines.card"#;
        assert_eq!(asked.take(), [of]);
        asked.borrow_mut().extend(of_all);
        give("in 1: 500", line(5, 3), None, &asked, cx);
        press("commit-0", 2, cx);
        assert_eq!(asked.take(), [r#"run 3 show in 1 on Commits(["c5"])"#]);
    }

    #[gpui::test]
    fn a_tab_shows_the_history_of_any_repository_of_the_window(cx: &mut TestAppContext) {
        let (folder, workspace, asked, cx) = open("history-repositories", cx);
        let is_offered = |cx: &mut VisualTestContext| {
            workspace.read_with(cx, |it, cx| it.repository_with_history(cx).is_some())
        };
        holds(1, None, cx);
        assert!(!is_offered(cx));
        holds(2, Some("one"), cx);
        assert!(is_offered(cx));
        cx.dispatch_action(crate::ShowRepositoryHistory);
        let tab = tab(&workspace, cx);
        give("in 2: 500", line(5, 2), None, &asked, cx);
        assert_eq!(tab.read_with(cx, |tab, _| tab.count()), 2);

        // Another has one too, and is chosen from the menu of the name.
        holds(1, Some("one"), cx);
        press("commits-repository", 1, cx);
        let labels = tab.read_with(cx, |tab, cx| {
            let menu = &tab.menu.as_ref().unwrap().0;
            menu.read(cx).labels()
        });
        assert_eq!(labels, ["repository 1", "repository 2"]);
        cx.simulate_keystrokes("down enter");
        give("in 1: 500", line(9, 3), None, &asked, cx);
        assert_eq!(tab.read_with(cx, |tab, _| tab.count()), 3);
        assert!(tab.read_with(cx, |tab, _| tab.menu.is_none()));

        // The command goes to the same tab, and to the repository at hand: that one.
        cx.dispatch_action(crate::ShowRepositoryHistory);
        cx.run_until_parked();
        assert!(asked.borrow().is_empty());
        // Its plugin is started again: it has another number, and its history is read.
        let base = folder.0.canonicalize().unwrap();
        cx.update(|_, cx| cx.global_mut::<SourceControl>().unregister_owner("acme"));
        cx.run_until_parked();
        assert_eq!(tab.read_with(cx, |tab, _| tab.count()), 3);
        let asked = cx.update(|_, cx| deck_provider("acme", &base, cx));
        wait_until(&workspace, "the repositories", cx, &|_| {
            asked.borrow().len() == 2
        });
        let opened = asked.take();
        let root = opened.iter().find(|it| it.contains(" [w] ")).unwrap();
        let id: u64 = root.split(' ').nth(1).unwrap().parse().unwrap();
        assert!(id > 2);
        holds(id, Some("one"), cx);
        // What was read stays until then.
        assert_eq!(tab.read_with(cx, |tab, _| tab.count()), 3);
        give(&format!("in {id}: 500"), line(9, 4), None, &asked, cx);
        assert_eq!(tab.read_with(cx, |tab, _| tab.count()), 4);
    }

    #[test]
    fn a_date_is_said_as_the_clock_of_the_user_does() {
        let zone = TimeZone::fixed(jiff::tz::offset(2));
        let said = |time| date(time, &zone, "%-d %b %Y %H:%M");
        assert_eq!(said(1_700_000_000), "15 Nov 2023 00:13");
        assert_eq!(said(-3600), "1 Jan 1970 01:00");
        assert_eq!(said(i64::MAX), "");
    }

    /// Not a test of what is right: how long it takes. `cargo test --release -p xm_workspace
    /// how_long_a_history_takes -- --ignored --nocapture`.
    #[gpui::test]
    #[ignore = "it only measures"]
    fn how_long_a_history_takes(cx: &mut TestAppContext) {
        let (_folder, workspace, asked, cx) = open("history-time", cx);
        // Ten lines of work at a time, each merged and begun again.
        let id = |at: usize| format!("{at:040}");
        let all: Vec<_> = (0..100_000)
            .map(|at| match at % 10 {
                0 => commit(id(at), vec![id(at + 10), id(at + 11)]),
                _ => commit(id(at), vec![id(at + 10)]),
            })
            .collect();
        let start = std::time::Instant::now();
        holds(1, Some("one"), cx);
        cx.dispatch_action(crate::ShowRepositoryHistory);
        let tab = tab(&workspace, cx);
        let mut opened = None;
        let mut times = Vec::new();
        let mut read = 0;
        while read < all.len() || times.len() < 5000 {
            for line in asked.take() {
                let request = line.split(' ').nth(1).unwrap().parse().unwrap();
                let commits = all[read..(read + 500).min(all.len())].to_vec();
                read += commits.len();
                let next = (read < all.len()).then(|| read.to_string());
                let page = Ok(HistoryPage { commits, next });
                let start = std::time::Instant::now();
                cx.update(|_, cx| give_history("acme", HistoryRequest(request), page, cx));
                cx.run_until_parked();
                times.push(start.elapsed());
            }
            opened.get_or_insert(start.elapsed());
            let position = cx.debug_bounds("commits-list").unwrap().center();
            let start = std::time::Instant::now();
            cx.simulate_event(gpui::ScrollWheelEvent {
                position,
                delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-1300.0))),
                ..Default::default()
            });
            cx.run_until_parked();
            times.push(start.elapsed());
        }
        assert_eq!(tab.read_with(cx, |tab, _| tab.count()), 100_000);
        times.sort();
        let at = |part: f64| times[(times.len() as f64 * part) as usize];
        let (half, most, worst) = (at(0.5), at(0.99), times[times.len() - 1]);
        println!(
            "opened in {opened:?}; {} steps and pages: half in {half:?}, 99 % in {most:?}, \
             all in {worst:?}",
            times.len()
        );
    }
}
