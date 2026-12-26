//! What can be done to a repository, a group of its changes and a file (decision-97): the
//! provider says what in its manifest, and is told what the user chose and to what. Here are
//! the actions of the rows of the Source Control view, the running of one, and how it ends.

use std::collections::BTreeMap;
use std::ops::Range;
use std::time::Duration;

use gpui::{Action, AnyElement, App, Context, MouseButton, SharedString, Window, prelude::*};
use xm_icons::Icon;
use xm_scm::{ChangeGroup, CommitName, Comparison, FileState, NameKind, Repository, RepositoryId};

use crate::change_tabs::ShowChange;
use crate::icon_button::row_button;
use crate::line_actions::LineAction;
use crate::source_control_chosen::{RowKey, row_key};
use crate::source_control_panel::SourceControlPanel;
use crate::source_control_rows::{Row, RowKind};
use crate::version_tab::VersionOfFile;
use crate::{
    ContextMenuItem, Notification, NotificationLevel, SourceControl, SourceControlRequest, notify,
};

/// An action that takes less than this is not said to be running: it would only blink.
const SHOWN_AFTER: Duration = Duration::from_millis(300);

/// What an action is done to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionOn {
    Repository,
    /// A whole group of changes.
    Group,
    /// The files that are chosen, or all those of a folder.
    Files,
    /// What is written in the message box of the repository.
    Message,
    /// The head of the repository, in the status bar.
    Head,
    /// How far that is from what it follows, there too.
    Upstream,
    /// Lines of a file that changed, a block or those that are selected.
    Lines,
    /// A commit of the history.
    Commit,
    /// Two of them, the same.
    Commits,
    /// A name that points at a commit.
    Name,
    /// The items that are chosen of a list of the repository.
    Items,
}

/// Something a provider can do.
#[derive(Clone, Debug)]
pub struct ProviderAction {
    /// The provider's name for it: one for each `on`.
    pub id: SharedString,
    pub title: SharedString,
    pub on: ActionOn,
    /// The ids of the groups it is for, or of the lists; none, for all. One on a group is for the
    /// heading of a list only if that is here.
    pub groups: Vec<String>,
    /// Which names it is for, each kind with whether it is the branch the head is on; none, for
    /// all.
    pub names: Vec<(NameKind, bool)>,
    /// Whether it is what opening a commit does, or two, or an item: it shows something.
    pub opens: bool,
    /// That of its button on the row, if it has one. It is in the menu either way.
    pub button: Option<Icon>,
    /// Only while the provider says so, in what it says of the repository
    /// (`RepositoryInfo::offers`).
    pub when_offered: bool,
    /// For one on commits: only in the history of a file, which the provider is told.
    pub of_file: bool,
}

/// Names an action that is running: one time it was chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionRun(pub u64);

/// Files of a group, or items of a list, or the whole of it if there are none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionTarget {
    pub group: String,
    /// From the folder of the repository, with `/`.
    pub files: Vec<String>,
    /// For an action on lines: which, of its one file.
    pub lines: Option<ChosenLines>,
    /// For an action on items: their ids.
    pub items: Vec<String>,
}

/// Lines of a file that changed, for an action on them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChosenLines {
    /// The two versions they are of.
    pub compare: Comparison,
    /// Those of the old version and those in their place in the new one, in order.
    pub blocks: Vec<[Range<usize>; 2]>,
}

/// What an action on the history is done to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryTarget {
    /// One, or two with the one that is further down in the history first, by their ids.
    Commits(Vec<String>),
    /// By its id.
    Name(String),
}

/// Runs an action on something of the history: what an item of a menu there does.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = history, no_json)]
pub(crate) struct RunHistoryAction {
    pub(crate) id: SharedString,
    pub(crate) target: HistoryTarget,
    /// The file whose history it was chosen in, if it is that of one.
    pub(crate) file: Option<String>,
}

pub(crate) struct Running {
    run: ActionRun,
    owner: String,
    repository: RepositoryId,
    id: SharedString,
    title: SharedString,
    /// It is done with the message of the repository.
    with_message: bool,
    /// It is done to lines of a file.
    to_lines: bool,
    /// It is done to whole groups.
    to_groups: bool,
    /// What of the history it is done to, if it is, and in that of which file.
    on_history: Option<(HistoryTarget, Option<String>)>,
    /// The list and the items that it is done to, if it is.
    on_items: Option<(String, Vec<String>)>,
    /// It has run for long enough to be said.
    is_shown: bool,
}

/// The actions of the providers that are running.
#[derive(Default)]
pub(crate) struct RunningActions {
    all: Vec<Running>,
    last: u64,
}

impl RunningActions {
    pub(crate) fn forget_owner(&mut self, owner: &str) {
        self.all.retain(|it| it.owner != owner);
    }
}

impl SourceControl {
    /// What the provider `owner` can do, in the order of the menu.
    pub fn set_actions(&mut self, owner: &str, actions: Vec<ProviderAction>) {
        if let Some(provider) = self.provider_mut(owner) {
            provider.actions = actions;
        }
    }

    /// What can be done now with what is written in the message box of a repository, the main
    /// one first. If its provider has none of these there is no box.
    pub fn message_actions(
        &self,
        repository: RepositoryId,
    ) -> impl Iterator<Item = &ProviderAction> {
        self.actions_now(repository, ActionOn::Message)
    }

    /// What a click on a part of the status bar that says something of a repository does: the
    /// first that can be done now.
    pub(crate) fn status_action(
        &self,
        repository: RepositoryId,
        on: ActionOn,
    ) -> Option<&ProviderAction> {
        self.actions_now(repository, on).next()
    }

    /// What can be done now to lines of the files of `group`.
    pub(crate) fn line_actions(
        &self,
        repository: &Repository,
        group: &ChangeGroup,
    ) -> Vec<LineAction> {
        let actions = self.actions_now(repository.id, ActionOn::Lines);
        let actions = actions.filter(|it| is_for(it, group)).map(|it| LineAction {
            id: it.id.clone(),
            title: it.title.clone(),
        });
        actions.collect()
    }

    /// What can be done now to one commit of a history, or to two.
    pub(crate) fn commit_actions(
        &self,
        repository: RepositoryId,
        two: bool,
        in_file: bool,
    ) -> impl Iterator<Item = &ProviderAction> {
        let on = if two {
            ActionOn::Commits
        } else {
            ActionOn::Commit
        };
        let actions = self.actions_now(repository, on);
        actions.filter(move |it| in_file || !it.of_file)
    }

    /// What can be done now to a name that points at a commit.
    pub(crate) fn name_actions(
        &self,
        repository: RepositoryId,
        name: &CommitName,
    ) -> impl Iterator<Item = &ProviderAction> {
        let kind = (name.kind, name.is_current);
        let actions = self.actions_now(repository, ActionOn::Name);
        actions.filter(move |it| it.names.is_empty() || it.names.contains(&kind))
    }

    fn actions_now(
        &self,
        repository: RepositoryId,
        on: ActionOn,
    ) -> impl Iterator<Item = &ProviderAction> {
        let repository = self.repositories().get(repository);
        let actions = repository.map_or(&[][..], |it| self.actions_of(&it.owner));
        let of_it = actions.iter().filter(move |it| it.on == on);
        of_it.filter(move |it| repository.is_some_and(|its| is_offered(it, its)))
    }

    /// Whether something is being done with the message of a repository: what else could be
    /// waits for it.
    pub(crate) fn is_message_used(&self, repository: RepositoryId) -> bool {
        let mut running = self.running.all.iter();
        running.any(|it| it.repository == repository && it.with_message)
    }

    /// Whether something is being done to lines of a file of a repository.
    pub(crate) fn is_done_to_lines(&self, repository: RepositoryId) -> bool {
        let mut running = self.running.all.iter();
        running.any(|it| it.repository == repository && it.to_lines)
    }

    /// Whether the action `id` runs in a repository.
    pub(crate) fn is_running(&self, repository: RepositoryId, id: &str) -> bool {
        let mut running = self.running.all.iter();
        running.any(|it| it.repository == repository && it.id.as_ref() == id)
    }

    /// The same of one on groups: another on files may be called so.
    pub(crate) fn is_running_on_groups(&self, repository: RepositoryId, id: &str) -> bool {
        let mut running = self.running.all.iter();
        running.any(|it| it.repository == repository && it.id.as_ref() == id && it.to_groups)
    }

    /// What is said of what runs in a repository, for long enough to be: of several, of what
    /// was begun last.
    pub(crate) fn running_in(&self, repository: RepositoryId) -> Option<String> {
        let mut latest = self.running.all.iter().rev();
        let running = latest.find(|it| it.repository == repository && it.is_shown);
        // The title of one that asks for more ends in dots already.
        running.map(|it| format!("{}…", it.title.trim_end_matches(['.', '…'])))
    }
}

/// `owner` says that what it was told to do is done, or why it is not: the user is told that.
/// Nothing happens for one that is not its own or has ended.
pub fn finish_repository_action(owner: &str, run: ActionRun, error: Option<String>, cx: &mut App) {
    let all = cx.default_global::<SourceControl>();
    let running = &mut all.running.all;
    let Some(at) = running
        .iter()
        .position(|it| it.run == run && it.owner == owner)
    else {
        return;
    };
    let ended = running.remove(at);
    if let Some(error) = error {
        let source = all.provider_name(owner).unwrap_or(owner).to_owned();
        let text = format!("{}: {error}", ended.title);
        notify(
            Notification::new(NotificationLevel::Error, source, text),
            cx,
        );
    }
}

/// Runs an action on a row, and on those chosen with it: what an item of its menu does.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = source_control, no_json)]
pub(crate) struct RunRepositoryAction {
    pub(crate) id: SharedString,
    pub(crate) row: RowKey,
}

/// Opens the file of a row, or something of it: what the IDE has in its menu for any provider.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = source_control, no_json)]
pub(crate) struct OpenOfRow {
    pub(crate) what: OpenWhat,
    pub(crate) row: RowKey,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OpenWhat {
    File,
    Changes,
    /// As it was in the version that the provider calls so.
    Version(String),
}

/// Whether an action is there now: always, or while the provider says so of the repository.
pub(crate) fn is_offered(action: &ProviderAction, repository: &Repository) -> bool {
    let info = repository.info.as_ref();
    let offers = info.map_or(&[][..], |it| &it.offers);
    !action.when_offered || offers.iter().any(|it| it == action.id.as_ref())
}

pub(crate) fn is_for(action: &ProviderAction, group: &ChangeGroup) -> bool {
    action.groups.is_empty() || action.groups.contains(&group.id)
}

/// Whether an action can be done now to the rows at `chosen`: they are of `repository`, and
/// each is something it is for.
fn can_be_done(
    action: &ProviderAction,
    repository: &Repository,
    rows: &[Row],
    chosen: &[usize],
) -> bool {
    if !is_offered(action, repository) {
        return false;
    }
    let of = chosen.first().map(|at| rows[*at].repository);
    let is_for = |group: usize| {
        let group = repository.groups.get(group);
        group.is_some_and(|it| is_for(action, it))
    };
    chosen.iter().all(|at| {
        let row = &rows[*at];
        let is_it = match (&row.kind, action.on) {
            (RowKind::Repository, ActionOn::Repository) => true,
            (RowKind::Group(group), ActionOn::Group)
            | (RowKind::File(group, _) | RowKind::Folder(group, _), ActionOn::Files) => {
                is_for(*group)
            }
            (RowKind::List(list), ActionOn::Group) => {
                let list = repository.lists.get(*list);
                list.is_some_and(|it| action.groups.contains(&it.id))
            }
            (RowKind::Item(list, _), ActionOn::Items) => {
                let list = repository.lists.get(*list);
                list.is_some_and(|it| action.groups.is_empty() || action.groups.contains(&it.id))
            }
            _ => false,
        };
        is_it && Some(row.repository) == of
    })
}

/// What an action that can be done to the rows at `chosen` is told of them: each file once,
/// also one whose folder is chosen too, in the order of the groups.
fn targets(repository: &Repository, rows: &[Row], chosen: &[usize]) -> Vec<ActionTarget> {
    let mut marked: BTreeMap<usize, Vec<bool>> = BTreeMap::new();
    for row in chosen.iter().map(|at| &rows[*at]) {
        let (RowKind::Group(group) | RowKind::Folder(group, _) | RowKind::File(group, _)) =
            row.kind
        else {
            continue;
        };
        let files = &repository.groups[group].files;
        let marked = marked
            .entry(group)
            .or_insert_with(|| vec![false; files.len()]);
        match row.kind {
            RowKind::File(_, file) => marked[file] = true,
            RowKind::Folder(..) => {
                let folder = row.place.path.as_deref().unwrap_or_default();
                for (file, is_marked) in files.iter().zip(marked) {
                    let inside = file.path.strip_prefix(folder);
                    *is_marked |= inside.is_some_and(|rest| rest.starts_with('/'));
                }
            }
            _ => {}
        }
    }
    let of_group = |(group, marked): (usize, Vec<bool>)| {
        let group = &repository.groups[group];
        let files = group.files.iter().zip(marked);
        let files = files.filter(|(_, is_marked)| *is_marked);
        ActionTarget {
            group: group.id.clone(),
            files: files.map(|(file, _)| file.path.clone()).collect(),
            lines: None,
            items: Vec::new(),
        }
    };
    let mut targets: Vec<ActionTarget> = marked.into_iter().map(of_group).collect();
    // Those of one list are together: the rows are in order.
    for row in chosen.iter().map(|at| &rows[*at]) {
        let (list, item) = match row.kind {
            RowKind::List(list) => (list, None),
            RowKind::Item(list, item) => (list, Some(item)),
            _ => continue,
        };
        let list = &repository.lists[list];
        if targets.last().is_none_or(|it| it.group != list.id) {
            targets.push(ActionTarget {
                group: list.id.clone(),
                files: Vec::new(),
                lines: None,
                items: Vec::new(),
            });
        }
        let its = targets.last_mut().map(|it| &mut it.items);
        let id = item.map(|it| list.items[it].id.clone());
        its.into_iter().for_each(|its| its.extend(id.clone()));
    }
    targets
}

impl SourceControlPanel {
    /// What can be done to the row at `index`, and to those chosen with it.
    fn actions_on<'a>(
        &self,
        index: usize,
        rows: &[Row],
        all: &[&Repository],
        cx: &'a App,
    ) -> Vec<&'a ProviderAction> {
        let Some(repository) = rows.get(index).and_then(|row| all.get(row.repository)) else {
            return Vec::new();
        };
        let chosen = self.chosen.with(index);
        let providers = cx.try_global::<SourceControl>();
        let actions = providers.map_or(&[][..], |it| it.actions_of(&repository.owner));
        let actions = actions.iter();
        actions
            .filter(|action| can_be_done(action, repository, rows, &chosen))
            .collect()
    }

    /// What a click and Enter do to the item at `index`: the first that opens it and can be done
    /// now. Not while that is being done to it.
    pub(crate) fn open_item(&mut self, index: usize, rows: &[Row], cx: &mut Context<Self>) {
        let id = self.with_repositories(cx, |all, _| {
            let repository = all.get(rows[index].repository)?;
            let mut actions = self.actions_on(index, rows, all, cx).into_iter();
            let action = actions.find(|it| it.opens)?;
            let mut running = cx.try_global::<SourceControl>()?.running.all.iter();
            let target = targets(repository, rows, &[index]).pop()?;
            let of = Some((target.group, target.items));
            let is_done = running.any(|it| {
                it.repository == repository.id && it.id == action.id && it.on_items == of
            });
            (!is_done).then(|| action.id.clone())
        });
        if let Some(id) = id.flatten() {
            let row = row_key(&rows[index]);
            self.run_action(&RunRepositoryAction { id, row }, cx);
        }
    }

    /// The items for them in the menu of the row at `index`.
    pub(crate) fn action_items(
        &self,
        index: usize,
        rows: &[Row],
        cx: &App,
    ) -> Vec<ContextMenuItem> {
        let actions = self.with_repositories(cx, |all, _| self.actions_on(index, rows, all, cx));
        let items = actions.unwrap_or_default().into_iter().map(|action| {
            let (id, row) = (action.id.clone(), row_key(&rows[index]));
            ContextMenuItem::new(action.title.clone(), RunRepositoryAction { id, row })
        });
        items.collect()
    }

    /// Those that open the file of a row, or what changed in it, or a version of it. None if
    /// several are chosen. Of a repository inside another only what it is for that, if it is said.
    pub(crate) fn open_items(&self, index: usize, rows: &[Row], cx: &App) -> Vec<ContextMenuItem> {
        let RowKind::File(group, file) = rows[index].kind else {
            return Vec::new();
        };
        if self.chosen.with(index).len() > 1 {
            return Vec::new();
        }
        let item = |title: String, what| {
            let row = row_key(&rows[index]);
            ContextMenuItem::new(title, OpenOfRow { what, row })
        };
        let items = self.with_repositories(cx, |all, _| {
            let repository = all.get(rows[index].repository)?;
            let group = repository.groups.get(group)?;
            let file = group.files.get(file)?;
            let path = repository.root.join(&file.path);
            if all.iter().any(|it| it.root == path) {
                let changes = item("Open Changes".into(), OpenWhat::Changes);
                return group.compares_versions().then(|| vec![changes]);
            }
            let is_there = file.state != FileState::Deleted;
            let open = is_there.then(|| item("Open File".into(), OpenWhat::File));
            let compares = group.compare.is_some();
            let changes = compares.then(|| item("Open Changes".into(), OpenWhat::Changes));
            let versions = repository.info.iter().flat_map(|it| &it.versions);
            let versions = versions.map(|it| {
                let title = format!("Open File in {}", it.title);
                item(title, OpenWhat::Version(it.id.clone()))
            });
            Some(open.into_iter().chain(changes).chain(versions).collect())
        });
        items.flatten().unwrap_or_default()
    }

    /// Does what one of those says, if its row is still there.
    pub(crate) fn open_of_row(
        &mut self,
        asked: &OpenOfRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.rows(cx);
        let Some(index) = rows.iter().position(|row| row_key(row) == asked.row) else {
            return;
        };
        let OpenWhat::Version(version) = &asked.what else {
            let how = ShowChange {
                focus: true,
                keep: true,
            };
            return self.activate(index, how, asked.what == OpenWhat::File, window, cx);
        };
        let RowKind::File(group, file) = rows[index].kind else {
            return;
        };
        let of = self.with_repositories(cx, |all, _| {
            let repository = *all.get(rows[index].repository)?;
            let group = repository.groups.get(group)?;
            let file = group.files.get(file)?;
            let machine = cx.try_global::<SourceControl>();
            let machine = machine.and_then(|it| it.machine_of(repository.id));
            let of = (repository, machine);
            Some(VersionOfFile::new(of, group, file, version))
        });
        if let Some(of) = of.flatten() {
            let workspace = self.workspace.clone();
            let _ = workspace.update(cx, |it, cx| it.show_version(of, window, cx));
        }
    }

    /// The buttons of the row under the pointer.
    pub(crate) fn action_buttons(
        &self,
        index: usize,
        rows: &[Row],
        all: &[&Repository],
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let actions = self.actions_on(index, rows, all, cx).into_iter();
        let buttons = actions.filter_map(|action| {
            let selector = format!("source-control-{}-{index}", action.id);
            let button = row_button(selector, action.title.to_string(), action.button?, cx);
            let (id, row) = (action.id.clone(), row_key(&rows[index]));
            let run = RunRepositoryAction { id, row };
            // The press is not the row's either: a move of the pointer would end it there.
            let button = button.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            let button = button.on_click(cx.listener(move |this, _, _, cx| {
                this.run_action(&run, cx);
                cx.stop_propagation();
            }));
            Some(button.into_any_element())
        });
        buttons.collect()
    }

    /// Tells the provider to do its action to the row it was chosen for, and to those chosen
    /// with it. Nothing happens if that row is gone, or it cannot be done any more.
    pub(crate) fn run_action(&mut self, asked: &RunRepositoryAction, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        self.chosen.follow(&rows);
        let is_it = |row: &Row| row.place == asked.row.0 && row_key(row) == asked.row;
        let Some(index) = rows.iter().position(is_it) else {
            return;
        };
        let found = self.with_repositories(cx, |all, _| {
            let repository = *all.get(rows[index].repository)?;
            let mut actions = self.actions_on(index, &rows, all, cx).into_iter();
            let action = actions.find(|action| action.id == asked.id)?;
            let targets = targets(repository, &rows, &self.chosen.with(index));
            let owner = repository.owner.to_string();
            Some((repository.id, owner, action.title.clone(), targets))
        });
        let Some((repository, owner, title, targets)) = found.flatten() else {
            return;
        };
        let what = (asked.id.clone(), title);
        begin(repository, owner, what, targets, None, cx);
    }
}

/// Tells the provider to do its action `id` with what is written in the message box of a
/// repository. Nothing happens if that cannot be done now, as while another is.
pub fn run_message_action(repository: RepositoryId, id: &str, cx: &mut App) {
    let all = cx.default_global::<SourceControl>();
    if all.is_message_used(repository) {
        return;
    }
    let mut actions = all.message_actions(repository);
    let found = actions.find(|it| it.id.as_ref() == id);
    let what = found.map(|it| (it.id.clone(), it.title.clone()));
    drop(actions);
    let owner = all
        .repositories()
        .get(repository)
        .map(|it| it.owner.to_string());
    let message = all.message(repository).to_owned();
    if let Some((what, owner)) = what.zip(owner) {
        begin(repository, owner, what, Vec::new(), Some(message), cx);
    }
}

/// Tells the provider to do its action on what the status bar says of a repository. Nothing
/// happens if there is none now, or the same is running there: it was clicked twice.
pub(crate) fn run_status_action(repository: RepositoryId, on: ActionOn, cx: &mut App) {
    let all = cx.default_global::<SourceControl>();
    let action = all.status_action(repository, on);
    let what = action.map(|it| (it.id.clone(), it.title.clone()));
    let its = all.repositories().get(repository);
    let Some((what, owner)) = what.zip(its.map(|it| it.owner.to_string())) else {
        return;
    };
    if !all.is_running(repository, &what.0) {
        begin(repository, owner, what, Vec::new(), None, cx);
    }
}

/// Tells the provider to do its action `asked` to something of the history of a repository.
/// Nothing happens if it cannot be done any more, or the same is being done to anything there:
/// it was asked for twice.
pub(crate) fn run_history_action(repository: RepositoryId, asked: &RunHistoryAction, cx: &mut App) {
    let all = cx.default_global::<SourceControl>();
    let on = match &asked.target {
        HistoryTarget::Commits(ids) if ids.len() > 1 => ActionOn::Commits,
        HistoryTarget::Commits(_) => ActionOn::Commit,
        HistoryTarget::Name(_) => ActionOn::Name,
    };
    let action = all
        .actions_now(repository, on)
        .find(|it| it.id == asked.id && (asked.file.is_some() || !it.of_file))
        .map(|it| (it.id.clone(), it.title.clone()));
    let its = all.repositories().get(repository);
    let Some((what, owner)) = action.zip(its.map(|it| it.owner.to_string())) else {
        return;
    };
    let on = (asked.target.clone(), asked.file.clone());
    let is_it = |it: &Running| {
        it.repository == repository && it.id == asked.id && it.on_history.as_ref() == Some(&on)
    };
    if !all.running.all.iter().any(is_it) {
        start(repository, owner, what, Of::History(on.0, on.1), cx);
    }
}

/// Tells the provider `owner` to do one of its actions, called this and with this title.
pub(crate) fn begin(
    repository: RepositoryId,
    owner: String,
    (id, title): (SharedString, SharedString),
    targets: Vec<ActionTarget>,
    message: Option<String>,
    cx: &mut App,
) {
    start(
        repository,
        owner,
        (id, title),
        Of::Changes(targets, message),
        cx,
    );
}

/// What an action that begins is told.
enum Of {
    /// What of the changes it is done to, and what the user wrote for it.
    Changes(Vec<ActionTarget>, Option<String>),
    /// What of the history, and in that of which file.
    History(HistoryTarget, Option<String>),
}

fn start(
    repository: RepositoryId,
    owner: String,
    (id, title): (SharedString, SharedString),
    of: Of,
    cx: &mut App,
) {
    let all = cx.default_global::<SourceControl>();
    let Some(ask) = all.asker_of(repository) else {
        return;
    };
    let running = &mut all.running;
    running.last += 1;
    let run = ActionRun(running.last);
    running.all.push(Running {
        run,
        owner,
        repository,
        id: id.clone(),
        title,
        with_message: matches!(&of, Of::Changes(_, Some(_))),
        to_lines: matches!(&of, Of::Changes(targets, _)
            if targets.iter().any(|it| it.lines.is_some())),
        to_groups: matches!(&of, Of::Changes(targets, _)
            if targets.iter().any(|it| it.files.is_empty() && it.items.is_empty())),
        on_history: match &of {
            Of::History(target, file) => Some((target.clone(), file.clone())),
            Of::Changes(..) => None,
        },
        on_items: match &of {
            Of::Changes(targets, _) => targets
                .first()
                .filter(|it| !it.items.is_empty())
                .map(|it| (it.group.clone(), it.items.clone())),
            Of::History(..) => None,
        },
        is_shown: false,
    });
    let action = id.to_string();
    let request = match of {
        Of::Changes(targets, message) => SourceControlRequest::Act {
            run,
            repository,
            action,
            targets,
            message,
        },
        Of::History(target, file) => SourceControlRequest::ActOnHistory {
            run,
            repository,
            action,
            target,
            file,
        },
    };
    ask(request, cx);
    // No panel's to say: more than one window may show the repository.
    cx.spawn(async move |cx| {
        cx.background_executor().timer(SHOWN_AFTER).await;
        let _ = cx.update(|cx| {
            let mut all = cx.default_global::<SourceControl>().running.all.iter_mut();
            if let Some(its) = all.find(|it| it.run == run) {
                its.is_shown = true;
            }
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::TestAppContext;
    use xm_scm::{RepositoryInfo, RepositoryKind};

    use super::*;
    use crate::tests::{TestFolder, deck_provider, open_workspace, wait_until};

    #[gpui::test]
    fn an_action_is_done_with_the_message_that_is_kept_of_each_repository(cx: &mut TestAppContext) {
        let folder = TestFolder::new("scm-message", &["w/.deck", "w/b/.deck"]);
        let home = folder.0.canonicalize().unwrap();
        let (workspace, cx) = open_workspace(cx);
        let asked: Rc<RefCell<Vec<String>>> = cx.update(|_, cx| deck_provider("acme", &home, cx));
        let action = |id: &str, on, when_offered| ProviderAction {
            id: id.to_owned().into(),
            title: id.to_owned().into(),
            on,
            groups: Vec::new(),
            button: None,
            names: Vec::new(),
            opens: false,
            when_offered,
            of_file: false,
        };
        cx.update(|_, cx| {
            let actions = vec![
                action("pull", ActionOn::Repository, false),
                action("go-on", ActionOn::Message, true),
                action("commit", ActionOn::Message, false),
            ];
            cx.global_mut::<SourceControl>()
                .set_actions("acme", actions);
        });
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(home.join("w"), window, cx).unwrap();
        });
        wait_until(&workspace, "both", cx, &|_| asked.borrow().len() == 2);
        asked.take();
        let (one, two) = (RepositoryId(1), RepositoryId(2));
        cx.update(|_, cx| {
            let all = cx.global_mut::<SourceControl>();
            let actions = |all: &SourceControl| -> Vec<String> {
                let its = all.message_actions(one);
                its.map(|it| it.id.to_string()).collect()
            };
            assert_eq!(actions(all), ["commit"]);
            let info = RepositoryInfo {
                name: "w".into(),
                kind: RepositoryKind::Main,
                parent: None,
                head: None,
                watched: Vec::new(),
                offers: vec!["go-on".into()],
                base: None,
                versions: Vec::new(),
                history: None,
            };
            assert!(all.repositories_mut().set_info("acme", one, info));
            assert_eq!(actions(all), ["go-on", "commit"]);
            // Each has its own, and another provider has none to say here.
            all.write_message(one, "First\n\nMore");
            all.set_message("other", two, "no", None);
            assert_eq!((all.message(one), all.message(two)), ("First\n\nMore", ""));
            run_message_action(one, "commit", cx);
            run_message_action(two, "commit", cx);
            // Not one that is not done with a message, nor one that is not offered.
            run_message_action(one, "pull", cx);
            run_message_action(two, "go-on", cx);
        });
        assert_eq!(
            asked.take(),
            [
                r#"run 1 commit in 1 with "First\n\nMore""#,
                r#"run 2 commit in 2 with """#
            ]
        );
        cx.update(|_, cx| {
            let all = cx.global_mut::<SourceControl>();
            // What was written meanwhile stays.
            all.set_message("acme", one, "", Some("First"));
            assert_eq!(all.message(one), "First\n\nMore");
            all.set_message("acme", one, "Merge\r\nit", Some("First\n\nMore"));
            assert_eq!(all.message(one), "Merge\nit");
            all.set_message("acme", one, "Merge it", Some("Merge\r\nit"));
            assert_eq!(all.message(one), "Merge it");
        });
        // It is there again with the repository, which has another id then.
        let open = |folder: &str, asked: &Rc<RefCell<Vec<String>>>, cx: &mut _| {
            asked.take();
            workspace.update_in(cx, |workspace, window, cx| {
                workspace
                    .open_folder(home.join(folder), window, cx)
                    .unwrap();
            });
            let is_open = |line: &String| line.starts_with("open");
            wait_until(&workspace, "it", cx, &|_| {
                asked.borrow().iter().any(is_open)
            });
        };
        std::fs::create_dir_all(home.join("other")).unwrap();
        std::fs::write(home.join("other/.deck"), "").unwrap();
        open("other", &asked, cx);
        open("w", &asked, cx);
        // And with its provider.
        open("other", &asked, cx);
        let asked = cx.update(|_, cx| {
            assert!(cx.global_mut::<SourceControl>().unregister_owner("acme"));
            deck_provider("acme", &home, cx)
        });
        open("w", &asked, cx);
        let messages = cx.update(|_, cx| {
            let all = cx.global::<SourceControl>();
            let mut messages: Vec<_> = all
                .repositories()
                .iter()
                .map(|it| all.message(it.id))
                .collect();
            messages.sort_unstable();
            messages.join("|")
        });
        assert_eq!(messages, "|Merge it");
    }

    #[gpui::test]
    fn the_lists_of_a_repository_are_under_its_changes(cx: &mut TestAppContext) {
        let folder = TestFolder::new("scm-lists", &["w/.deck"]);
        let home = folder.0.canonicalize().unwrap();
        let (workspace, cx) = open_workspace(cx);
        let action = |id: &str, on, opens| ProviderAction {
            id: id.to_owned().into(),
            title: id.to_owned().into(),
            on,
            groups: vec!["stashes".into()],
            button: None,
            names: Vec::new(),
            opens,
            when_offered: false,
            of_file: false,
        };
        let asked = cx.update(|_, cx| {
            let panels = cx.global_mut::<crate::SidePanelRegistry>();
            let (id, build) = (SourceControlPanel::ID, SourceControlPanel::build());
            panels
                .register(id, "Changes", Icon::GitBranch, build)
                .unwrap();
            let asked = deck_provider("acme", &home, cx);
            let of_all = ProviderAction {
                groups: Vec::new(),
                ..action("stage-all", ActionOn::Group, false)
            };
            let actions = vec![
                action("drop", ActionOn::Items, false),
                action("show", ActionOn::Items, true),
                action("drop-all", ActionOn::Group, false),
                of_all,
            ];
            cx.global_mut::<SourceControl>()
                .set_actions("acme", actions);
            asked
        });
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.select_panel(&SourceControlPanel::ID.into(), cx);
            workspace.open_folder(home.join("w"), window, cx).unwrap();
        });
        wait_until(&workspace, "it", cx, &|_| asked.borrow().len() == 1);
        asked.take();
        let one = RepositoryId(1);
        let say = |stashes: &[&str], cx: &mut gpui::VisualTestContext| {
            let list = |id: &str, items: &[&str]| xm_scm::ItemList {
                id: id.into(),
                label: id.into(),
                items: items
                    .iter()
                    .map(|it| xm_scm::ListItem {
                        id: format!("{it}/1"),
                        title: (*it).into(),
                        note: Some("old".into()),
                        icon: Some("archive".into()),
                    })
                    .collect(),
            };
            let lists = vec![list("stashes", stashes), list("remotes", &[])];
            cx.update(|_, cx| {
                let all = cx.global_mut::<SourceControl>().repositories_mut();
                assert!(all.set_lists("acme", one, lists));
            });
            workspace.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
        };
        cx.update(|_, cx| {
            let all = cx.global_mut::<SourceControl>().repositories_mut();
            let info = RepositoryInfo {
                name: "w".into(),
                kind: RepositoryKind::Main,
                parent: None,
                head: None,
                watched: Vec::new(),
                offers: Vec::new(),
                base: None,
                versions: Vec::new(),
                history: None,
            };
            all.set_info("acme", one, info);
            let group = ChangeGroup {
                id: "changes".into(),
                label: "changes".into(),
                files: Vec::new(),
                compare: None,
            };
            all.set_changes("acme", one, vec![group]);
        });
        say(&["one", "two", "three"], cx);
        let view = workspace.update_in(cx, |workspace, window, cx| {
            workspace.active_panel_view(window, cx).unwrap()
        });
        let panel = view.downcast::<SourceControlPanel>().unwrap();
        let rows =
            |cx: &mut gpui::VisualTestContext| panel.read_with(cx, |it, cx| it.row_texts(cx));
        let click = |index: usize, keys, cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            let name = format!("source-control-row-{index}").leak();
            let at = cx.debug_bounds(name).unwrap().center();
            cx.simulate_click(at, keys);
            cx.run_until_parked();
        };
        let menu = |index: usize, cx: &mut gpui::VisualTestContext| {
            panel.update_in(cx, |panel, window, cx| {
                let rows = panel.rows(cx);
                panel.chosen.follow(&rows);
                let items = panel.action_items(index, &rows, cx);
                panel.show_menu(items, gpui::point(gpui::px(9.0), gpui::px(9.0)), window, cx);
                panel.menu_labels(cx)
            })
        };
        // Closed at first, and one without items is not there.
        assert_eq!(rows(cx), ["w", "changes 0", "stashes 3"]);
        // One for any group is for those of changes.
        assert_eq!(menu(1, cx), Some(vec!["stage-all".into()]));
        assert_eq!(menu(2, cx), Some(vec!["drop-all".into()]));
        cx.simulate_keystrokes("escape");
        let none = gpui::Modifiers::default();
        click(2, none, cx);
        let shown = [
            "w",
            "changes 0",
            "> stashes 3",
            "  one old",
            "  two old",
            "  three old",
        ];
        assert_eq!(rows(cx), shown);
        assert!(asked.take().is_empty());

        // A click opens one, once while that is done.
        click(3, none, cx);
        click(3, none, cx);
        assert_eq!(asked.take(), ["run 1 show in 1 stashes[] and one/1"]);
        cx.simulate_keystrokes("down enter");
        assert_eq!(asked.take(), ["run 2 show in 1 stashes[] and two/1"]);
        // Several together.
        click(5, gpui::Modifiers::secondary_key(), cx);
        assert_eq!(menu(5, cx), Some(vec!["drop".into(), "show".into()]));
        cx.simulate_keystrokes("down enter");
        assert_eq!(
            asked.take(),
            ["run 3 drop in 1 stashes[] and two/1 and three/1"]
        );

        // It stays open while it is not there, and so it does in the session.
        say(&[], cx);
        assert_eq!(rows(cx).len(), 2);
        say(&["four"], cx);
        assert_eq!(rows(cx)[2..], ["stashes 1", "  > four old"]);
        let layout = workspace.read_with(cx, |it, _| it.source_control_layout.clone());
        assert_eq!((layout.opened.len(), layout.closed.len()), (1, 0));
        click(2, none, cx);
        assert_eq!(rows(cx)[2..], ["> stashes 1"]);
    }
}
