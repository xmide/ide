//! A folder that something other than the user opens in a window, as a plugin does for the
//! worktree that it just made.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{AnyWindowHandle, App, Entity, PathPromptOptions, SharedString};
use xm_project::FolderElsewhere;

use crate::remote_open::NewWindows;
use crate::{Notification, NotificationLevel, RecentFolder, Workspace, notify};

/// Where [`open_folder_in`] opens a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderWindow {
    /// In place of the folder of the window that it is asked for in.
    This,
    /// In a window of its own, or in this one if it has nothing open.
    New,
}

/// A folder to be opened for a plugin, or whoever else.
#[derive(Debug, Clone)]
pub struct FolderToOpen {
    pub folder: PathBuf,
    /// The folder of a project or of a repository of `owner` in a window: `folder` is on the
    /// machine of that window, and that is the one it is asked for in. Without, `folder` is on
    /// this machine, and that is the window in use.
    pub root: Option<PathBuf>,
    pub window: FolderWindow,
    /// Who asks for it: its id, and its name, which the user reads.
    pub owner: String,
    pub source: SharedString,
}

/// The windows of the application with the one of the editors in use in each, the one that is
/// in use first, also when that is a window detached from it, or that of a dock. The others
/// are in the order they are on the screen.
pub(crate) fn workspaces(cx: &App) -> Vec<(Entity<Workspace>, AnyWindowHandle)> {
    let active = cx.active_window();
    let stack = cx.window_stack().unwrap_or_default();
    let found = cx.windows().into_iter().filter_map(|window| {
        let workspace = window.downcast::<Workspace>()?.entity(cx).ok()?;
        let it = workspace.read(cx);
        let own = it.area.window;
        let is_it = |window| own == window || it.dock_windows.iter().any(|(_, its)| *its == window);
        let is_in_use = active.is_some_and(is_it);
        let on_screen = it.areas().filter_map(|area| {
            let mut stack = stack.iter();
            stack.position(|window| *window == area.window)
        });
        let place = on_screen.min().unwrap_or(usize::MAX);
        Some((workspace, own, (!is_in_use, place)))
    });
    let mut found: Vec<_> = found.collect();
    found.sort_by_key(|(.., place)| *place);
    let found = found.into_iter().map(|(it, window, _)| (it, window));
    found.collect()
}

/// The folders of the window in use, and how each is reached if it is on another machine. None
/// if it works on one that is not connected.
pub fn folders_in_use(cx: &App) -> Vec<(PathBuf, Option<Arc<dyn FolderElsewhere>>)> {
    let Some((workspace, _)) = workspaces(cx).into_iter().next() else {
        return Vec::new();
    };
    let workspace = workspace.read(cx);
    let Some(project) = workspace.project() else {
        return Vec::new();
    };
    let folders = project.folders().iter().filter_map(|folder| {
        let path = project.entry(*folder).path().to_path_buf();
        let there = workspace.reach_of(&path);
        let is_known = there.is_some() || workspace.machine.is_none();
        is_known.then_some((path, there))
    });
    folders.collect()
}

/// Asks for a folder of this machine with the dialog of the system, whose button says
/// `action`: `None` is answered if the user cancels.
pub fn ask_for_folder(
    action: SharedString,
    answered: impl FnOnce(Option<PathBuf>, &mut App) + 'static,
    cx: &mut App,
) {
    let answer = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some(action),
    });
    cx.spawn(async move |cx| {
        let chosen = answer.await.ok().and_then(Result::ok).flatten();
        let chosen = chosen.and_then(|paths| paths.into_iter().next());
        cx.update(|cx| answered(chosen, cx)).ok();
    })
    .detach();
}

/// Opens a folder, or brings the window that has it to the front. The user is told if it cannot
/// be opened.
pub fn open_folder_in(what: FolderToOpen, cx: &mut App) {
    // Later: whoever asks may be in the middle of something in a window.
    cx.defer(move |cx| {
        if let Err(why) = open_now(&what, cx) {
            tell_not_opened(&what, &why, cx);
        }
    });
}

fn tell_not_opened(what: &FolderToOpen, why: &str, cx: &mut App) {
    let text = format!("{} cannot be opened: {why}", what.folder.display());
    let told = Notification::new(NotificationLevel::Error, what.source.clone(), text);
    notify(told, cx);
}

fn open_now(what: &FolderToOpen, cx: &mut App) -> Result<(), String> {
    let root = what.root.as_deref();
    // A folder is of the main window, whichever of its windows is in use.
    let main = |(it, _): (Entity<Workspace>, _)| {
        let window = it.read(cx).main_area().window;
        (it, window)
    };
    let windows: Vec<_> = workspaces(cx).into_iter().map(main).collect();
    let asked_in = match root {
        None => windows.first(),
        Some(root) => {
            let has_it =
                |(it, _): &&(Entity<Workspace>, _)| it.read(cx).has_root(&what.owner, root, cx);
            let its = windows.iter().find(has_it);
            Some(its.ok_or("the folder it was asked for in is not open any more")?)
        }
    };
    let on_machine = asked_in.filter(|(it, _)| root.is_some() && it.read(cx).machine().is_some());
    let folder = match on_machine {
        Some((it, _)) => {
            let there = it.read(cx).as_recent(&what.folder);
            there.ok_or("there is no connection to its machine")?
        }
        None => local_folder(&what.folder)?.into(),
    };

    let has_it = |(it, _): &&(Entity<Workspace>, _)| it.read(cx).has_folder(&folder);
    if let Some((_, window)) = windows.iter().find(has_it) {
        let _ = window.update(cx, |_, window, _| window.activate_window());
        cx.activate(true);
        return Ok(());
    }
    // In one that is asking something, or being connected, a folder may be on its way.
    let is_free = |it: &Workspace| {
        it.project().is_none() && it.open_files.is_empty() && it.command_palette.is_none()
    };
    let here = asked_in.filter(|(it, _)| {
        // One of another machine makes a new window by itself where it needs it.
        what.window == FolderWindow::This || !folder.is_local() || is_free(it.read(cx))
    });
    let (workspace, window) = match here {
        Some(here) => here.clone(),
        None => {
            let make = cx.try_global::<NewWindows>().map(|it| it.0.clone());
            let new = make.and_then(|make| make(cx));
            let new = new.ok_or("no window can be made for it")?;
            let workspace = new.entity(cx).map_err(|error| error.to_string())?;
            (workspace, new.into())
        }
    };
    let opened = window.update(cx, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            if !folder.is_local() {
                workspace.open_recent(&folder, window, cx);
                return;
            }
            // From a window that works on another machine it opens in a new one.
            if workspace.opens_elsewhere(std::slice::from_ref(&folder.folder), cx) {
                return;
            }
            window.activate_window();
            let (what, folder) = (what.clone(), folder.folder.clone());
            workspace.open_in_place(&folder.clone(), window, cx, move |it, window, cx| {
                if let Err(why) = it.open_folder(&folder, window, cx) {
                    tell_not_opened(&what, &why.to_string(), cx);
                }
            });
        })
    });
    opened.map_err(|error| error.to_string())
}

/// The folder at `path` of this machine as the system spells it.
#[allow(
    clippy::disallowed_methods,
    reason = "only for a folder of this machine; one of another is connected to first"
)]
fn local_folder(path: &Path) -> Result<PathBuf, String> {
    let folder = path
        .canonicalize()
        .map_err(|error| match path.try_exists() {
            Ok(false) => "it does not exist".to_owned(),
            _ => error.to_string(),
        })?;
    match folder.is_dir() {
        true => Ok(folder),
        false => Err("it is not a folder".into()),
    }
}

impl Workspace {
    /// Whether the folder at `root` is that of a project or of a repository of `owner` in this
    /// window.
    fn has_root(&self, owner: &str, root: &Path, cx: &App) -> bool {
        let mut repositories = self.repositories(cx);
        self.has_project_at(owner, root)
            || repositories.any(|it| *it.owner == *owner && it.root == root)
    }

    /// Whether it is the folder of this window, or one that was added.
    fn has_folder(&self, folder: &RecentFolder) -> bool {
        let project = self.project();
        project.is_some_and(|project| {
            let mut folders = project.folders().iter();
            folders.any(|it| {
                let path = project.entry(*it).path();
                path == folder.folder && self.as_recent(path).as_ref() == Some(folder)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext, TestAppContext, WindowOptions};

    use super::*;
    use crate::tests::{TestFolder, deck_provider, open_new_window, told, wait_until};

    /// New windows are as those of the application.
    fn make_windows(cx: &mut App) {
        let make = |cx: &mut App| {
            let new =
                |window: &mut gpui::Window, cx: &mut App| cx.new(|cx| Workspace::new(window, cx));
            cx.open_window(WindowOptions::default(), new).ok()
        };
        NewWindows::set(make, cx);
    }

    /// As the provider `dealer` asks for it.
    fn asked(folder: PathBuf, root: Option<PathBuf>, window: FolderWindow) -> FolderToOpen {
        FolderToOpen {
            folder,
            root,
            window,
            owner: "dealer".into(),
            source: "Cards".into(),
        }
    }

    /// The folder of each window, that in use first.
    fn folders(cx: &mut TestAppContext) -> Vec<Option<String>> {
        cx.run_until_parked();
        cx.read(|cx| {
            let windows = workspaces(cx).into_iter();
            let names = windows.map(|(it, _)| it.read(cx).project_name().map(str::to_owned));
            names.collect()
        })
    }

    #[gpui::test]
    fn a_folder_opens_in_this_window_or_a_new_one_unless_a_window_has_it(cx: &mut TestAppContext) {
        let base = TestFolder::new("folder-window", &["one/a", "two/.deck", "three/a", "file"]);
        let base = base.0.canonicalize().unwrap();
        let (_, cx) = open_new_window(cx);
        cx.update(|_, cx| {
            make_windows(cx);
            deck_provider("dealer", &base, cx);
        });
        let open = |name: &str, root: Option<&str>, window, cx: &mut TestAppContext| {
            let root = root.map(|it| base.join(it));
            cx.update(|cx| open_folder_in(asked(base.join(name), root, window), cx));
            folders(cx)
        };
        let some = |names: &[&str]| -> Vec<Option<String>> {
            names.iter().map(|it| Some((*it).to_owned())).collect()
        };
        use FolderWindow::{New, This};
        // A window with nothing in it is as good as a new one.
        assert_eq!(open("one", None, New, cx), some(&["one"]));
        assert_eq!(open("two", None, New, cx), some(&["two", "one"]));
        // One that is open comes to the front, however it is spelled and asked for.
        assert_eq!(open("two/../one", None, This, cx), some(&["one", "two"]));
        assert_eq!(open("one", None, New, cx), some(&["one", "two"]));
        // In the window with the repository, which is not the one in use.
        wait_until_found(cx);
        assert_eq!(
            open("three", Some("two"), This, cx),
            some(&["three", "one"])
        );
        assert_eq!(told_there(cx), [""; 0]);

        // What cannot be opened is said, and nothing changes.
        for (name, root) in [("four", None), ("file", None), ("two", Some("two"))] {
            assert_eq!(open(name, root, New, cx), some(&["three", "one"]));
        }
        let said = |name: &str, why: &str| {
            let path = base.join(name);
            format!("{} cannot be opened: {why}", path.display())
        };
        let gone = "the folder it was asked for in is not open any more";
        let mut told = told_there(cx);
        told.sort();
        assert_eq!(
            told,
            [
                said("file", "it is not a folder"),
                said("four", "it does not exist"),
                said("two", gone),
            ]
        );
    }

    fn told_there(cx: &mut TestAppContext) -> Vec<String> {
        let window = cx.windows()[0];
        told(&mut gpui::VisualTestContext::from_window(window, cx))
    }

    /// Until the window that is not in use has a repository.
    fn wait_until_found(cx: &mut TestAppContext) {
        let (it, window) = cx.read(|cx| workspaces(cx)[1].clone());
        let cx = &mut gpui::VisualTestContext::from_window(window, cx);
        wait_until(&it, "the repository", cx, &|cx| {
            it.read_with(cx, |it, cx| it.repositories(cx).count() > 0)
        });
    }

    #[gpui::test]
    fn a_folder_opens_in_the_main_window_while_one_detached_from_it_is_in_use(
        cx: &mut TestAppContext,
    ) {
        let base = TestFolder::new("folder-window-detached", &["one/a", "two/b"]);
        let base = base.0.canonicalize().unwrap();
        let (workspace, cx) = open_new_window(cx);
        workspace.update_in(cx, |it, window, cx| {
            it.open_folder(base.join("one"), window, cx).unwrap();
            it.open_file(base.join("one/a"), window, cx);
        });
        cx.dispatch_action(crate::MoveTabToNewWindow);
        cx.run_until_parked();
        let windows = |cx: &mut gpui::VisualTestContext| {
            let active = cx.update(|_, cx| cx.active_window()).unwrap();
            workspace.read_with(cx, |it, _| {
                let main = it.main_area().window;
                (it.area.window == main, active == main)
            })
        };
        assert_eq!(windows(cx), (false, false));
        cx.update(|_, cx| {
            open_folder_in(asked(base.join("two"), None, FolderWindow::This), cx);
        });
        assert_eq!(folders(cx), [Some("two".to_owned())]);
        assert!(windows(cx).1);
        assert_eq!(told(cx), [""; 0]);
    }

    #[gpui::test]
    fn a_folder_of_another_machine_opens_in_a_new_window_there(cx: &mut TestAppContext) {
        let Some(server) = xm_ssh::test_server::Server::start("folder-window") else {
            return;
        };
        let base = server.folder.canonicalize().unwrap();
        for name in ["work", "copy"] {
            std::fs::create_dir_all(base.join(name)).unwrap();
        }
        std::fs::write(base.join("work/.deck"), "").unwrap();
        let (first, cx) = open_new_window(cx);
        cx.update(|_, cx| {
            cx.set_global(crate::RemoteSsh(server.ssh()));
            make_windows(cx);
            deck_provider("dealer", &base, cx);
        });
        let work = format!("ssh://test{}", base.join("work").display());
        let work = crate::remote_folder_argument(&work).unwrap();
        first.update_in(cx, |it, window, cx| it.open_recent(&work, window, cx));
        wait_until(&first, "the repository there", cx, &|cx| {
            first.read_with(cx, |it, cx| it.repositories(cx).count() > 0)
        });

        // It is on that machine too: this window stays as it is, and there is one more. That
        // comes to the front the second time.
        let mut open_copy = |shown: [&str; 2]| {
            cx.update(|_, cx| {
                let (copy, root) = (base.join("copy"), base.join("work"));
                open_folder_in(asked(copy, Some(root), FolderWindow::This), cx);
            });
            let shown = shown.map(|it| Some(it.to_owned()));
            wait_until(&first, "the other folder", cx, &|cx| folders(cx) == shown);
        };
        open_copy(["work", "copy"]);
        open_copy(["copy", "work"]);
        let machines = cx.read(|cx| {
            let all = workspaces(cx).into_iter();
            let machines = all.map(|(it, _)| it.read(cx).machine().map(str::to_owned));
            machines.collect::<Vec<_>>()
        });
        assert_eq!(machines, vec![Some("test".to_owned()); 2]);
        // Without a root it is a folder of this machine, which has a window of its own.
        cx.update(|_, cx| {
            let folder = base.join("copy");
            open_folder_in(asked(folder, None, FolderWindow::New), cx);
        });
        assert_eq!(folders(cx).len(), 3);
        assert_eq!(told(cx), [""; 0]);
    }
}
