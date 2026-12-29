//! What others say of the files that an agent edited: source control, that one is changed, by whoever
//! did it, and the other chats of the window, that they edited it too.
//!
//! It is looked for when the list opens and, while that is open, when the files, source control or
//! another chat say something else. Nobody is asked and nothing is waited for: a provider that has
//! not said yet what changed says it then. What is drawn reads only what was found.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::{Context, EntityId, Window};
use xm_scm::{FileState, RepositoryId};

use super::{AgentsPanel, Chosen, List, take_out};
use crate::Workspace;
use crate::agent_chat::{EditedFile, Name};
use crate::agent_chats::NAME_LENGTH;
use crate::change_tabs::{ChangeOfFile, ShowChange};
use crate::changed_lines::path_inside;

#[derive(Default, PartialEq)]
pub(super) struct Beside {
    /// What Source Control shows of it.
    pub change: Option<ChangeOfFile>,
    /// The other chats that edited it, in their order.
    pub chats: Vec<(EntityId, Name)>,
}

impl List {
    pub(super) fn beside(&self, path: &Path) -> Option<&Beside> {
        self.beside.get(path)
    }

    /// Whether a file has the button, and the other chats that edited it.
    #[cfg(test)]
    pub(in crate::agents_panel) fn said_beside(&self, path: &Path) -> (bool, Vec<String>) {
        let beside = self.beside(path);
        let chats = beside.into_iter().flat_map(|it| &it.chats);
        let chats = chats.map(|it| it.1.text.to_string()).collect();
        (beside.is_some_and(|it| it.change.is_some()), chats)
    }
}

impl AgentsPanel {
    /// Looks again what others say of the files, if the list is open.
    pub(crate) fn look_beside(&mut self, cx: &mut Context<Self>) {
        let (Some(_), Some(workspace)) = (&self.edited, self.workspace.upgrade()) else {
            return;
        };
        let (own, workspace) = (self.chat.entity_id(), workspace.read(cx));
        let Some(chat) = self.chat.read(cx).chat() else {
            return;
        };
        let files = chat.edited();
        let mut found = HashMap::<PathBuf, Beside>::new();
        for (path, change) in workspace.changes_of_edited(files, cx) {
            found.entry(path.to_owned()).or_default().change = Some(change);
        }
        let chats = workspace.agent_chats.as_ref().map(|it| it.read(cx));
        let chats = chats.iter().flat_map(|it| it.in_order());
        for other in chats.filter(|it| it.entity_id() != own) {
            let Some(chat) = other.read(cx).chat() else {
                continue;
            };
            let (its, name) = (chat.all_edited(), chat.own_name(NAME_LENGTH));
            for file in files.iter().filter(|it| its.contains(&*it.path)) {
                let beside = found.entry(file.path.clone()).or_default();
                beside.chats.push((other.entity_id(), name.clone()));
            }
        }
        if let Some(list) = &mut self.edited
            && list.beside != found
        {
            list.beside = found;
            cx.notify();
        }
    }

    /// Shows what changed in a file as Source Control does. The keyboard stays in the list, for the
    /// next one, unless that is in a window of its own.
    pub(super) fn show_changes(&mut self, path: &Path, keep: bool, cx: &mut Context<Self>) {
        let Some(list) = &mut self.edited else {
            return;
        };
        let Some(change) = list.beside(path).and_then(|it| it.change.clone()) else {
            return;
        };
        // The keys go on from the one whose button was pressed.
        list.chosen = Chosen::Edited(path.to_owned());
        cx.notify();
        self.in_main_window(cx, move |it, window, cx| {
            // It is not opened over one that the user writes in.
            let mut panes = it.area.panes.iter();
            let focus = panes.any(|it| it.read(cx).has_focus_in_view(window, cx));
            if focus {
                window.focus(&it.focus_handle);
            }
            it.show_change(change, ShowChange { focus, keep }, window, cx);
        });
    }

    pub(in crate::agents_panel) fn go_to_other_chat(
        &mut self,
        chat: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // It can be gone by now, and then the keyboard is where it was.
        self.close_list(take_out, window, cx);
        let workspace = self.workspace.clone();
        // It looks at this panel, which is being updated.
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |it, cx| it.go_to_agent_chat(chat, window, cx));
        });
    }
}

impl Workspace {
    /// What Source Control shows of those of `files` that it lists, whatever became of them. Of one
    /// that it has twice, as with a part of it staged, that of the file on disk. One that was moved
    /// is found by both names, but by the old one only if nothing else is there now. A new folder can
    /// be listed as one, and then its files are not.
    fn changes_of_edited<'a>(
        &self,
        files: &'a [EditedFile],
        cx: &gpui::App,
    ) -> HashMap<&'a Path, ChangeOfFile> {
        let mut wanted = HashMap::<RepositoryId, HashMap<String, &Path>>::new();
        for file in files {
            if let Some(repository) = self.repository_of(&file.path, cx)
                && let Some(inside) = path_inside(repository, &file.path)
            {
                let its = wanted.entry(repository.id).or_default();
                its.insert(inside, &file.path);
            }
        }
        let mut found = HashMap::<&Path, (_, ChangeOfFile)>::new();
        for repository in self.repositories(cx) {
            let Some(wanted) = wanted.get(&repository.id) else {
                continue;
            };
            for group in &repository.groups {
                let Some(compare) = &group.compare else {
                    continue;
                };
                for file in &group.files {
                    let is_moved = file.state == FileState::Renamed;
                    let before = file.original_path.as_ref().filter(|_| is_moved);
                    for (path, is_old) in [(Some(&file.path), false), (before, true)] {
                        let Some(path) = path.and_then(|it| wanted.get(it)) else {
                            continue;
                        };
                        // The lower the better.
                        let rank = (is_old, compare.new.is_some());
                        if found.get(path).is_none_or(|(other, _)| rank < *other) {
                            let change = ChangeOfFile::new(repository, group, file);
                            found.insert(*path, (rank, change));
                        }
                    }
                }
            }
        }
        found.into_iter().map(|(path, it)| (path, it.1)).collect()
    }
}
