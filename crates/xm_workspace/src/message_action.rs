//! Before something is done with the message of a repository, as a commit, the user is asked
//! about its files with edits that are not saved: a tool that reads the disk leaves them out.

use gpui::{App, AsyncWindowContext, Context, EntityId, PromptLevel, WeakEntity, Window};
use xm_scm::RepositoryId;

use crate::file_tab::tab_title;
use crate::files::in_open_window;
use crate::{SourceControl, Workspace, run_message_action};

/// How many files are named in the question.
const NAMED: usize = 8;

impl Workspace {
    /// [`run_message_action`], once what is not saved in the repository is, or the user goes
    /// on without it. Not if they cancel, or something could not be saved.
    pub(crate) fn run_message_action(
        &mut self,
        repository: RepositoryId,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (unsaved, names) = self.unsaved_of(repository, cx);
        let all = cx.try_global::<SourceControl>();
        let is_asking = all.is_some_and(|it| it.asked_to_save.contains(&repository));
        if unsaved.is_empty() && !is_asking {
            return run_message_action(repository, id, cx);
        }
        let all = cx.default_global::<SourceControl>();
        if is_asking || all.is_message_used(repository) {
            return;
        }
        let mut actions = all.message_actions(repository);
        let title = actions.find(|it| it.id.as_ref() == id);
        let Some(title) = title.map(|it| it.title.clone()) else {
            return;
        };
        drop(actions);
        all.asked_to_save.insert(repository);
        let mut names = names;
        let message = match &names[..] {
            [name] => format!("{name} has changes that are not saved. Save it first?"),
            _ => format!(
                "{} files have changes that are not saved. Save them first?",
                names.len()
            ),
        };
        if names.len() > NAMED {
            let more = names.len() - NAMED;
            names.truncate(NAMED);
            names.push(format!("and {more} more"));
        }
        let buttons = [
            format!("Save and {title}"),
            format!("{title} Anyway"),
            "Cancel".to_owned(),
        ];
        let buttons: Vec<&str> = buttons.iter().map(String::as_str).collect();
        // One alone is in the question.
        let detail = (names.len() > 1).then(|| names.join("\n"));
        let answer = window.prompt(PromptLevel::Info, &message, detail.as_deref(), &buttons, cx);
        let id = id.to_owned();
        cx.spawn_in(window, async move |workspace, cx| {
            // The index of the button, in the order given above.
            let goes_on = match answer.await {
                Ok(0) => save(&workspace, unsaved, cx).await,
                Ok(1) => true,
                _ => false,
            };
            let _ = cx.update(|_, cx| {
                let all = cx.default_global::<SourceControl>();
                all.asked_to_save.remove(&repository);
                if goes_on {
                    run_message_action(repository, &id, cx);
                }
            });
        })
        .detach();
    }

    /// The tabs with edits that are not saved of files of a repository, and the names of the
    /// files. More than one tab of a file may keep edits of its own. Not those whose file was
    /// deleted: to save one puts it back, which nobody asked for.
    fn unsaved_of(&self, repository: RepositoryId, cx: &App) -> (Vec<EntityId>, Vec<String>) {
        let mut modified = self.modified_views(cx);
        modified.retain(|it| {
            let pane = self.pane_of(*it, cx);
            let is_deleted = pane.is_some_and(|pane| {
                let pane = pane.read(cx);
                pane.index_of(*it).is_some_and(|at| pane.is_tab_deleted(at))
            });
            !is_deleted
        });
        let root = self.repositories(cx).find(|it| it.id == repository);
        let Some(root) = root.map(|it| &it.root) else {
            return Default::default();
        };
        let (mut views, mut names) = (Vec::new(), Vec::new());
        for file in &self.open_files {
            let its = self.repository_of(&file.path, cx);
            if its.is_some_and(|it| it.root == *root) {
                let count = views.len();
                views.extend(file.views.iter().filter(|it| modified.contains(it)));
                if views.len() > count {
                    names.push(tab_title(&file.path));
                }
            }
        }
        (views, names)
    }
}

/// Saves what those tabs show, one after another. Whether nothing is left: not if the user
/// cancelled a question, or a file could not be written.
pub(crate) async fn save(
    workspace: &WeakEntity<Workspace>,
    views: Vec<EntityId>,
    cx: &mut AsyncWindowContext,
) -> bool {
    for view in views {
        let saving = in_open_window(workspace, cx, |workspace, window, cx| {
            // Another tab with the same text may have been saved by now.
            let is_left = workspace.modified_views(cx).contains(&view);
            is_left.then(|| workspace.save_view(view, window, cx))
        });
        let is_saved = match saving {
            Some(Some(saving)) => saving.await,
            Some(None) => true,
            None => false,
        };
        if !is_saved {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, TestAppContext, VisualTestContext, px};
    use xm_icons::Icon;
    use xm_scm::{RepositoryInfo, RepositoryKind};

    use super::*;
    use crate::tests::{TestFolder, deck_provider, open_workspace, wait_until};
    use crate::{ActionOn, ProviderAction, SidePanelRegistry, SourceControlPanel};

    #[gpui::test]
    fn unsaved_files_are_asked_about_before_a_commit(cx: &mut TestAppContext) {
        let files = [
            "w/one/.deck",
            "w/one/a",
            "w/one/b",
            "w/two/.deck",
            "w/two/c",
        ];
        let folder = TestFolder::new("message-unsaved", &files);
        let home = folder.0.canonicalize().unwrap();
        let (workspace, cx) = open_workspace(cx);
        let asked = cx.update(|_, cx| {
            let panels = cx.global_mut::<SidePanelRegistry>();
            let (id, build) = (SourceControlPanel::ID, SourceControlPanel::build());
            panels
                .register(id, "Changes", Icon::GitBranch, build)
                .unwrap();
            let asked = deck_provider("acme", &home, cx);
            let commit = ProviderAction {
                id: "commit".into(),
                title: "Commit".into(),
                on: ActionOn::Message,
                groups: Vec::new(),
                button: None,
                names: Vec::new(),
                opens: false,
                when_offered: false,
                of_file: false,
            };
            cx.global_mut::<SourceControl>()
                .set_actions("acme", vec![commit]);
            asked
        });
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.select_panel(&SourceControlPanel::ID.into(), cx);
            workspace.open_folder(home.join("w"), window, cx).unwrap();
        });
        cx.simulate_resize(gpui::size(px(1200.0), px(800.0)));
        wait_until(&workspace, "both", cx, &|_| asked.borrow().len() == 2);
        for id in [1, 2] {
            let info = RepositoryInfo {
                name: format!("r{id}"),
                kind: RepositoryKind::Main,
                parent: None,
                head: None,
                watched: Vec::new(),
                offers: Vec::new(),
                base: None,
                versions: Vec::new(),
                history: None,
            };
            cx.update(|_, cx| {
                let all = cx.global_mut::<SourceControl>().repositories_mut();
                assert!(all.set_info("acme", RepositoryId(id), info));
            });
        }
        let edit = |file: &str, cx: &mut VisualTestContext| {
            workspace.update_in(cx, |workspace, window, cx| {
                workspace.open_file(home.join("w").join(file), window, cx);
            });
            cx.run_until_parked();
            cx.simulate_input("x");
            cx.run_until_parked();
        };
        let commit = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            let at = cx.debug_bounds("source-control-message-run-1").unwrap();
            cx.simulate_click(at.center(), Modifiers::default());
            cx.run_until_parked();
        };
        let finish = |run: u64, cx: &mut VisualTestContext| {
            let run = crate::ActionRun(run);
            cx.update(|_, cx| crate::finish_repository_action("acme", run, None, cx));
        };
        asked.take();

        // That of another repository has nothing to do with it.
        edit("two/c", cx);
        commit(cx);
        assert!(!cx.has_pending_prompt());
        assert_eq!(asked.take(), [r#"run 1 commit in 1 with """#]);
        finish(1, cx);

        edit("one/a", cx);
        commit(cx);
        let (message, detail) = cx.pending_prompt().unwrap();
        assert_eq!(message, "a has changes that are not saved. Save it first?");
        assert_eq!(detail, "");
        // Asked for again meanwhile, it is one question.
        commit(cx);
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        assert!(asked.take().is_empty());

        edit("one/b", cx);
        commit(cx);
        let (message, detail) = cx.pending_prompt().unwrap();
        assert!(message.starts_with("2 files have"), "{message}");
        assert_eq!(detail, "a\nb");
        cx.simulate_prompt_answer("Commit Anyway");
        cx.run_until_parked();
        assert_eq!(asked.take(), [r#"run 2 commit in 1 with """#]);
        let on_disk = |file: &str| std::fs::read_to_string(home.join("w").join(file)).unwrap();
        assert_eq!(on_disk("one/a"), "");
        finish(2, cx);

        commit(cx);
        cx.simulate_prompt_answer("Save and Commit");
        wait_until(&workspace, "the commit", cx, &|_| {
            !asked.borrow().is_empty()
        });
        assert_eq!(asked.take(), [r#"run 3 commit in 1 with """#]);
        assert_eq!(
            (on_disk("one/a"), on_disk("one/b")),
            ("x".into(), "x".into())
        );
        assert_eq!(on_disk("two/c"), "");
    }
}
