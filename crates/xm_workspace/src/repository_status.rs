//! What the status bar says of the repository of the file of the active tab, or of that of the
//! folder if the tab is of no file: its head, with what was begun there and not finished, and
//! how many versions it is ahead of what it follows, and behind. A click on each does what the
//! provider says (decision-100).

use std::path::PathBuf;

use gpui::{AnyElement, App, Context, SharedString, Stateful, div, prelude::*, px};
use xm_icons::{Icon, icon};
use xm_scm::{Repository, RepositoryId};
use xm_theme::OneLine;

use crate::commits_tab::CommitsTab;
use crate::history_tab::HistoryTab;
use crate::icon_button::Tooltip;
use crate::source_control_actions::run_status_action;
use crate::source_control_panel::counts_words;
use crate::{ActionOn, SourceControl, Workspace};

impl Workspace {
    /// The file that the active tab is about: open, compared, or with its history.
    pub(crate) fn file_at_hand(&self, cx: &App) -> Option<PathBuf> {
        let pane = self.area.pane.read(cx);
        let active = pane.active_id()?;
        let mut files = self.open_files.iter();
        if let Some(file) = files.find(|it| it.views.contains(&active)) {
            return Some(file.path.clone());
        }
        if let Some(diff) = self.diff_of(active, cx) {
            return Some(diff.read(cx).path().to_path_buf());
        }
        let view = pane.view(pane.index_of(active)?)?.clone();
        if let Ok(commits) = view.clone().downcast::<CommitsTab>() {
            // Not one that another folder of the window had.
            let root = commits.read(cx).root();
            let mut all = self.repositories(cx);
            return all.find(|it| it.root == root).map(|it| it.root.clone());
        }
        let history = view.downcast::<HistoryTab>().ok()?;
        Some(history.read(cx).path().to_path_buf())
    }

    /// The repository that is said something of.
    pub(crate) fn repository_at_hand<'a>(&'a self, cx: &'a App) -> Option<&'a Repository> {
        if let Some(file) = self.file_at_hand(cx) {
            return self.repository_of(&file, cx);
        }
        let project = self.project.as_ref()?;
        let folder = project.entry(project.root()).path();
        // A folder that is in none may have some in it: the one, if there is only one.
        let mut all = self.repositories(cx);
        let only = all.next().filter(|_| all.next().is_none());
        self.repository_of(folder, cx).or(only)
    }

    pub(crate) fn render_repository_status(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let repository = self.repository_at_hand(cx)?;
        let head = repository.info.as_ref()?.head.as_ref()?;
        let model = cx.try_global::<SourceControl>();
        let running = model.and_then(|it| it.running_in(repository.id));
        let colors = xm_theme::colors(cx);
        let drawing = icon(Icon::GitBranch, px(13.0), colors.frame_text);
        let text = div().max_w(px(220.0)).one_line(head.name.clone());
        let name = part(repository.id, "head", ActionOn::Head, Some(&head.name), cx);
        let name = name.min_w_0().child(drawing).child(text);
        let operation = head.operation.as_ref().map(|operation| {
            let operation = div().max_w(px(160.0)).min_w_0().one_line(operation.clone());
            operation.debug_selector(|| "repository-operation".into())
        });
        let counts = counts_words(head).map(|counts| {
            let part = part(repository.id, "upstream", ActionOn::Upstream, None, cx);
            part.flex_none().child(counts)
        });
        let running = running.map(|it| div().max_w(px(160.0)).min_w_0().one_line(it));
        let all = div().min_w_0().flex().items_center().gap_2();
        let all = all.child(name).children(operation).children(counts);
        Some(all.children(running).into_any_element())
    }
}

/// A part of the item, and what a click on it does if that can be done.
fn part(
    repository: RepositoryId,
    id: &'static str,
    on: ActionOn,
    name: Option<&str>,
    cx: &App,
) -> Stateful<gpui::Div> {
    let id = format!("repository-{id}");
    let part = div().id(SharedString::from(id.clone()));
    let part = part.debug_selector(|| id).flex().items_center().gap_1();
    let model = cx.try_global::<SourceControl>();
    let action = model.and_then(|it| it.status_action(repository, on));
    let title = action.map(|it| it.title.to_string());
    // The name may be too long for the bar.
    let says = title.iter().map(String::as_str).chain(name);
    let says = SharedString::from(says.collect::<Vec<_>>().join(" · "));
    let part = part.when(!says.is_empty(), |it| {
        it.tooltip(move |_, cx| cx.new(|_| Tooltip(says.clone())).into())
    });
    part.when(action.is_some(), |it| {
        let it = it.cursor_pointer();
        it.on_click(move |_, _, cx| run_status_action(repository, on, cx))
    })
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use xm_scm::{Head, RepositoryInfo, RepositoryKind};

    use super::*;
    use crate::ProviderAction;
    use crate::tests::{TestFolder, deck_provider, open_workspace, wait_until};

    #[gpui::test]
    fn the_status_bar_says_the_head_of_the_repository_of_the_active_file(cx: &mut TestAppContext) {
        let folder = TestFolder::new(
            "repository-status",
            &[
                "w/one/.deck",
                "w/one/a",
                "w/two/.deck",
                "w/two/b",
                "w/c",
                "alone/d",
                "over/only/.deck",
            ],
        );
        let home = folder.0.canonicalize().unwrap();
        let (workspace, cx) = open_workspace(cx);
        cx.simulate_resize(gpui::size(px(1200.0), px(800.0)));
        let asked = cx.update(|_, cx| deck_provider("acme", &home, cx));
        let action = |id: &str, on| ProviderAction {
            id: id.to_owned().into(),
            title: id.to_owned().into(),
            on,
            groups: Vec::new(),
            button: None,
            names: Vec::new(),
            opens: false,
            when_offered: false,
            of_file: false,
        };
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(home.join("w"), window, cx).unwrap();
        });
        wait_until(&workspace, "both", cx, &|_| asked.borrow().len() == 2);
        asked.take();
        let say = |id: u64, head: Option<Head>, cx: &mut VisualTestContext| {
            let info = RepositoryInfo {
                name: "r".into(),
                kind: RepositoryKind::Main,
                parent: None,
                head,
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
        };
        let head = |name: &str, ahead, behind| Head {
            name: name.into(),
            is_detached: false,
            upstream: None,
            ahead,
            behind,
            operation: None,
        };
        // The head and the counts.
        let said = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            workspace.read_with(cx, |it, cx| {
                let head = it.repository_at_hand(cx)?.info.as_ref()?.head.as_ref()?;
                Some((head.name.clone(), counts_words(head).unwrap_or_default()))
            })
        };
        let some = |head: &str, counts: &str| Some((head.to_owned(), counts.to_owned()));
        let open = |name: &str, cx: &mut VisualTestContext| {
            workspace.update_in(cx, |workspace, window, cx| {
                workspace.open_file(home.join(name), window, cx);
            });
        };
        // The provider has said nothing yet.
        open("w/one/a", cx);
        assert_eq!(said(cx), None);
        say(1, Some(head("main", 2, 1)), cx);
        say(2, Some(head("fix", 0, 0)), cx);
        assert_eq!(said(cx), some("main", "2↑ 1↓"));
        open("w/two/b", cx);
        assert_eq!(said(cx), some("fix", ""));
        // It follows the repository.
        let merging = Head {
            operation: Some("Merging".into()),
            ..head("fix", 0, 3)
        };
        say(2, Some(merging), cx);
        assert_eq!(said(cx), some("fix", "3↓"));
        // A file in none.
        open("w/c", cx);
        assert_eq!(said(cx), None);

        // A click does what the provider says, once until it ends; without that, nothing.
        open("w/one/a", cx);
        let click = |name: &'static str, cx: &mut VisualTestContext| {
            cx.run_until_parked();
            let at = cx.debug_bounds(name).unwrap_or_else(|| panic!("no {name}"));
            cx.simulate_click(at.center(), Modifiers::default());
        };
        click("repository-head", cx);
        assert!(asked.take().is_empty());
        cx.update(|window, cx| {
            let actions = vec![
                action("pull", ActionOn::Repository),
                action("switch", ActionOn::Head),
                action("sync", ActionOn::Upstream),
                action("fetch", ActionOn::Upstream),
            ];
            cx.global_mut::<SourceControl>()
                .set_actions("acme", actions);
            window.refresh();
        });
        click("repository-head", cx);
        click("repository-head", cx);
        click("repository-upstream", cx);
        assert_eq!(asked.take(), ["run 1 switch in 1", "run 2 sync in 1"]);

        // A version that is not on disk is of the same repository, and so is the history.
        workspace.update_in(cx, |workspace, window, cx| {
            let side = |title: &'static str, text: &str| crate::DiffSide {
                title: title.into(),
                path: home.join("w/two/b"),
                content: crate::DiffContent::Text(text.into()),
            };
            workspace.open_diff([side("Old", "a"), side("New", "b")], window, cx);
        });
        assert_eq!(said(cx), some("fix", "3↓"));

        // With no tab, that of the folder: not when it has several and is in none.
        let close_all = |cx: &mut VisualTestContext| {
            workspace.update_in(cx, |workspace, _, cx| {
                workspace.area.pane.update(cx, |pane, cx| {
                    while pane.active_id().is_some() {
                        pane.close_active_tab();
                    }
                    cx.notify();
                });
            });
        };
        close_all(cx);
        assert_eq!(said(cx), None);
        let go_to = |name: &str, cx: &mut VisualTestContext| {
            workspace.update_in(cx, |workspace, window, cx| {
                workspace.open_folder(home.join(name), window, cx).unwrap();
            });
            cx.run_until_parked();
            close_all(cx);
        };
        go_to("w/one", cx);
        let count = |it: &Workspace, cx: &App| it.repositories(cx).count();
        wait_until(&workspace, "its own", cx, &|cx| {
            workspace.read_with(cx, |it, cx| count(it, cx) == 1)
        });
        let id = workspace.read_with(cx, |it, cx| it.repositories(cx).next().unwrap().id.0);
        say(id, Some(head("main", 0, 0)), cx);
        assert_eq!(said(cx), some("main", ""));
        // A folder that has only one in it, and one that has none.
        go_to("over", cx);
        wait_until(&workspace, "the only one", cx, &|cx| {
            workspace.read_with(cx, |it, cx| {
                let mut all = it.repositories(cx);
                all.any(|it| it.root.ends_with("only"))
            })
        });
        let id = workspace.read_with(cx, |it, cx| it.repositories(cx).next().unwrap().id.0);
        say(id, Some(head("lone", 0, 0)), cx);
        assert_eq!(said(cx), some("lone", ""));
        go_to("alone", cx);
        assert_eq!(said(cx), None);
    }
}
