//! What happened to a file in its repository, shown where its name is: in the Explorer and on its
//! tabs the name has the colour of it, and the letter that the Source Control view gives it
//! comes after. A folder has the colour of the files in it that changed, so that a closed one
//! says there is something in it.
//!
//! What the provider says that is ignored is dimmed, also what comes to a folder that the Explorer
//! shows: the provider is told of that, as the file index does not know it.
//!
//! It is what the providers say of the repositories (`xm_scm`), put by path: worked out again
//! only when they say something else, as there may be thousands, and the names are drawn at
//! each step of the wheel. The setting `scm.mark_files` turns it off.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{App, Context};
use xm_scm::{FileState, RepositoryId};
use xm_settings::{Kind, RegisterError, Setting, Settings, SettingsRegistry, Value};

use crate::Workspace;
use crate::changed_lines::path_inside;

const MARK_FILES_KEY: &str = "scm.mark_files";

/// Registers the setting that turns the colours and the letters off.
///
/// # Errors
/// If its key is taken.
pub(crate) fn register_setting(registry: &mut SettingsRegistry) -> Result<(), RegisterError> {
    registry.register(Setting {
        key: MARK_FILES_KEY.into(),
        kind: Kind::Bool,
        default: Value::Bool(true),
        description: "Whether the names of files that changed in their repository have a colour \
                      and a letter for that, in the Explorer and on their tabs, and \
                      those that it ignores are dimmed in the Explorer."
            .into(),
        per_language: false,
    })
}

/// The states of the files of a window, and of the folders they are in.
#[derive(Default)]
pub(crate) struct FileStates {
    files: HashMap<PathBuf, FileState>,
    folders: HashMap<PathBuf, FileState>,
}

/// What they were worked out from: the repositories of the window, each with its revision.
#[derive(Default)]
pub(crate) struct KnownStates {
    of: Option<Vec<(RepositoryId, u64)>>,
    states: Rc<FileStates>,
}

/// Which of two states is shown, for a file that is in several groups or a folder that holds
/// both: the first here.
const FIRST: [FileState; 8] = [
    FileState::Conflict,
    FileState::Modified,
    FileState::TypeChanged,
    FileState::Untracked,
    FileState::Added,
    FileState::Renamed,
    FileState::Copied,
    FileState::Deleted,
];

fn order(state: FileState) -> Reverse<usize> {
    Reverse(
        FIRST
            .iter()
            .position(|it| *it == state)
            .unwrap_or(FIRST.len()),
    )
}

impl FileStates {
    /// `state` is what happened to the file at `path` in the repository of the folder `root`. The
    /// folders above that one have it too.
    fn add(&mut self, root: &Path, path: &Path, state: FileState) {
        let path = root.join(path);
        // One that is not there any more is nothing to find in a folder.
        if state != FileState::Deleted {
            for folder in path.ancestors().skip(1) {
                match self.folders.get_mut(folder) {
                    // Those above it have it too.
                    Some(known) if order(*known) >= order(state) => break,
                    Some(known) => *known = state,
                    None => drop(self.folders.insert(folder.to_owned(), state)),
                }
            }
        }
        let known = self.files.entry(path).or_insert(state);
        if order(state) > order(*known) {
            *known = state;
        }
    }

    pub(crate) fn file(&self, path: &Path) -> Option<FileState> {
        let its = self.files.get(path).copied();
        // A provider may name only a folder that the repository does not know.
        its.or_else(|| {
            let mut above = path.ancestors().skip(1);
            let is_unknown = |it: &Path| self.files.get(it) == Some(&FileState::Untracked);
            above.any(is_unknown).then_some(FileState::Untracked)
        })
    }

    /// That of what is in the folder at `path`; or its own, as of a submodule.
    pub(crate) fn folder(&self, path: &Path) -> Option<FileState> {
        self.folders.get(path).copied().or_else(|| self.file(path))
    }
}

impl Workspace {
    /// The colours and the letters follow their setting from now on.
    pub(crate) fn keep_file_states(cx: &mut Context<Self>) {
        if let Some(settings) = Settings::global(cx) {
            cx.subscribe(&settings, |_, _, event, cx| {
                if crate::excludes::changes(event, &[MARK_FILES_KEY]) {
                    cx.notify();
                }
            })
            .detach();
        }
    }

    fn marks_files(&self, cx: &App) -> bool {
        let project = self.settings_project.as_deref();
        let wanted = Settings::global(cx)
            .and_then(|settings| settings.read(cx).get::<bool>(MARK_FILES_KEY, project));
        wanted != Some(false)
    }

    /// Which of the files and folders at `paths` their repositories ignore, and nothing
    /// happened to: a file that was added in spite of that is as any other. None if the setting
    /// says so. The folder of a repository inside another is of the outer one.
    pub(crate) fn ignored<'a>(
        &self,
        paths: impl Iterator<Item = Option<&'a Path>>,
        cx: &App,
    ) -> Vec<bool> {
        let mine: Vec<_> = match self.marks_files(cx) {
            true => self.repositories(cx).collect(),
            false => Vec::new(),
        };
        let states = self.file_states(cx);
        let is_ignored = |path: &Path| {
            if states.folder(path).is_some() {
                return None;
            }
            let its = xm_scm::repository_of(mine.iter().copied(), path.parent()?)?;
            Some(its.ignores(&path_inside(its, path)?))
        };
        paths
            .map(|path| path.and_then(is_ignored).unwrap_or_default())
            .collect()
    }

    /// Something came to these folders of the tree, or left them: their repositories are to be
    /// told, for what is ignored is not in the file index. Not of what a build does in a folder
    /// that is ignored itself.
    pub(crate) fn note_shown_folders(&self, folders: &[PathBuf], cx: &App) {
        // Of what is in the folder, so also where the setting says that nothing is dimmed, and
        // where the folder is a repository that an outer one ignores.
        let is_of_one = |folder: &&PathBuf| {
            let its = self.repository_of(folder, cx);
            its.is_some_and(|it| path_inside(it, folder).is_some_and(|path| !it.ignores(&path)))
        };
        // As if a file in each had changed: which one does not count.
        let files = folders.iter().filter(is_of_one);
        let files: Vec<_> = files.map(|folder| folder.join("a")).collect();
        self.note_changed_files(files.iter().map(|it| &**it), cx);
    }

    /// What happened to the files of the window's repositories. Nothing if the setting says so.
    pub(crate) fn file_states(&self, cx: &App) -> Rc<FileStates> {
        if !self.marks_files(cx) {
            return Rc::default();
        }
        let mut known = self.known_states.borrow_mut();
        let of = self.repositories(cx).map(|it| (it.id, it.revision));
        let of: Vec<_> = of.collect();
        if known.of.as_ref() != Some(&of) {
            let mut states = FileStates::default();
            for repository in self.repositories(cx) {
                let files = repository.groups.iter().flat_map(|it| &it.files);
                for file in files {
                    states.add(&repository.root, Path::new(&file.path), file.state);
                }
            }
            *known = KnownStates {
                of: Some(of),
                states: Rc::new(states),
            };
        }
        known.states.clone()
    }

    /// Tells the panes of every window which of their tabs show a file that changed. Called
    /// before they are drawn.
    pub(crate) fn mark_changed_tabs(&self, cx: &mut Context<Self>) {
        let states = self.file_states(cx);
        let mut tabs = Vec::new();
        for file in &self.open_files {
            let state = states.file(&file.path);
            // The repositories are named as the folder is, which may be another way.
            let state = state.or_else(|| states.file(self.server_path(&file.path)));
            tabs.extend(file.views.iter().map(|view| (*view, state)));
        }
        for pane in self.all_panes() {
            pane.update(cx, |pane, _| {
                for (view, state) in &tabs {
                    pane.set_state(*view, *state);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext};

    use super::*;
    use crate::change_tabs::tests::{open, say};
    use crate::tests::{explorer_of, explorer_rows};

    #[test]
    fn a_folder_has_the_first_state_of_what_is_in_it() {
        use FileState::{Added, Conflict, Deleted, Modified, Renamed};
        let root = Path::new("/w");
        let mut states = FileStates::default();
        for (path, state) in [
            ("a/b/added", Added),
            ("a/b/gone", Deleted),
            ("a/both", Renamed),
            ("a/both", Modified),
            ("a/both", Added),
            ("only/gone", Deleted),
            ("lib", Modified),
        ] {
            states.add(root, Path::new(path), state);
        }
        let file = |path: &str| states.file(&root.join(path));
        let folder = |path: &str| states.folder(&root.join(path));
        assert_eq!(file("a/b/added"), Some(Added));
        assert_eq!(file("a/both"), Some(Modified));
        assert_eq!(file("a/b/gone"), Some(Deleted));
        assert_eq!(file("a"), None);
        assert_eq!((folder("a/b"), folder("a")), (Some(Added), Some(Modified)));
        assert_eq!(folder("only"), None);
        // A folder that is itself what changed, as a submodule.
        assert_eq!(folder("lib"), Some(Modified));
        assert_eq!(folder(""), Some(Modified));
        // One above the repository says it too.
        assert_eq!(states.folder(Path::new("/")), Some(Modified));
        // All that is in a folder that is not known is as that.
        states.add(root, Path::new("fresh"), FileState::Untracked);
        assert_eq!(
            states.file(&root.join("fresh/x/y")),
            Some(FileState::Untracked)
        );
        assert_eq!(states.file(&root.join("a/b/other")), None);
        states.add(root, Path::new("a/b/c/d"), Conflict);
        let folder = |path: &str| states.folder(&root.join(path));
        assert!(["", "a", "a/b", "a/b/c"].map(folder) == [Some(Conflict); 4]);
    }

    #[gpui::test]
    fn a_file_that_changed_has_its_letter_in_the_explorer_and_on_its_tab(cx: &mut TestAppContext) {
        let (folder, workspace, _, cx) = open("file-states", cx);
        workspace.update(cx, |it, cx| it.select_panel(&"explorer".into(), cx));
        let explorer = explorer_of(&workspace, cx);
        let a = folder.0.join("w/a");
        workspace.update_in(cx, |it, window, cx| it.open_file(&a, window, cx));
        cx.run_until_parked();
        let rows = explorer_rows(&explorer, cx);
        let at = |name: &str| rows.iter().position(|it| it == name).unwrap();
        let (a, new) = (at("a"), at("new"));
        // The letter of a row of the Explorer, and of the last tab.
        let letters = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            workspace.read_with(cx, |it, cx| {
                let states = it.file_states(cx);
                let project = it.project().unwrap();
                let root = project.entry(project.root()).path();
                let pane = it.area.pane.read(cx);
                let of = |name: &str| states.file(&root.join(name));
                (of("a"), of("new"), pane.tab_state(pane.tab_count() - 1))
            })
        };
        assert_eq!(letters(cx), (None, None, None));
        let (changed, untracked) = (FileState::Modified, FileState::Untracked);
        say(&[], &[("a", changed), ("new", untracked)], cx);
        let both = (Some(changed), Some(untracked), Some(changed));
        assert_eq!(letters(cx), both);
        let row = |at: usize, letter: &str| format!("explorer-state-{at}-{letter}").leak();
        assert!(cx.debug_bounds(row(a, "M")).is_some());
        assert!(cx.debug_bounds(row(new, "U")).is_some());
        assert!(cx.debug_bounds("tab-state-1-M").is_some());

        // Another is said, and it goes.
        say(&[("a", FileState::Added)], &[], cx);
        let added = Some(FileState::Added);
        assert_eq!(letters(cx), (added, None, added));
        say(&[], &[], cx);
        assert_eq!(letters(cx), (None, None, None));
    }

    #[gpui::test]
    fn what_a_repository_ignores_is_dimmed_in_the_explorer(cx: &mut TestAppContext) {
        let (folder, workspace, _, cx) = open("file-states-ignored", cx);
        workspace.update(cx, |it, cx| it.select_panel(&"explorer".into(), cx));
        let explorer = explorer_of(&workspace, cx);
        let names = |cx: &mut VisualTestContext| explorer_rows(&explorer, cx);
        let row = |name: &str, cx: &mut VisualTestContext| {
            let at = names(cx).iter().position(|it| it == name).unwrap();
            format!("explorer-ignored-{at}").leak() as &str
        };
        let ignore = |paths: &[&str], cx: &mut VisualTestContext| {
            let paths: Vec<_> = paths.iter().map(|it| (*it).to_owned()).collect();
            cx.update(|_, cx| {
                let all = cx
                    .default_global::<crate::SourceControl>()
                    .repositories_mut();
                assert!(all.set_ignored("acme", RepositoryId(1), &paths));
            });
            cx.run_until_parked();
        };
        let (a, new) = (row("a", cx), row("new", cx));
        ignore(&["a", "new"], cx);
        assert!(cx.debug_bounds(a).is_some() && cx.debug_bounds(new).is_some());
        // One that changed is in the repository in spite of that.
        say(&[("a", FileState::Added)], &[], cx);
        cx.run_until_parked();
        let letter = format!("{}-A", a.replace("ignored", "state")).leak();
        assert!(cx.debug_bounds(letter).is_some());

        // Of one that comes to a folder that is shown the provider is told, and no more of what
        // is in one that is ignored.
        let root = folder.0.canonicalize().unwrap().join("w");
        let told = |folder: &Path, cx: &mut VisualTestContext| {
            let later = std::time::Instant::now() + std::time::Duration::from_secs(9);
            workspace.read_with(cx, |it, cx| {
                let watching = cx.global::<crate::SourceControl>().watching();
                watching.due(later);
                it.note_shown_folders(&[folder.to_owned()], cx);
                watching.due(later)
            })
        };
        assert_eq!(told(&root, cx), [(RepositoryId(1), true, false)]);
        assert_eq!(told(&root.join("new"), cx), []);
        // What the tests of GPUI drew before is not told from what is drawn now.
        let ignored = |cx: &mut VisualTestContext| {
            let paths = [Some(root.join("new")), None, Some(root.join("a"))];
            workspace.read_with(cx, |it, cx| {
                it.ignored(paths.iter().map(|it| it.as_deref()), cx)
            })
        };
        assert_eq!(ignored(cx), [true, false, false]);
        say(&[], &[], cx);
        assert_eq!(ignored(cx), [true, false, true]);
        ignore(&[], cx);
        assert_eq!(ignored(cx), [false; 3]);
    }

    #[gpui::test]
    fn a_provider_is_told_of_what_comes_to_a_folder_that_is_shown(cx: &mut TestAppContext) {
        let (folder, workspace, _, cx) = open("file-states-come", cx);
        // As where the file index lists nothing of it, for it is ignored.
        workspace.update(cx, |it, _| it.file_index = None);
        let later = || std::time::Instant::now() + std::time::Duration::from_secs(9);
        let due = |cx: &mut VisualTestContext| {
            workspace.read_with(cx, |_, cx| {
                cx.global::<crate::SourceControl>().watching().due(later())
            })
        };
        let refresh = |cx: &mut VisualTestContext| {
            workspace.update(cx, |it, cx| it.refresh_project(cx));
            cx.run_until_parked();
        };
        refresh(cx);
        due(cx);
        refresh(cx);
        assert_eq!(due(cx), []);
        std::fs::create_dir(folder.0.join("w/target")).unwrap();
        refresh(cx);
        assert_eq!(due(cx), [(RepositoryId(1), true, false)]);
    }

    #[gpui::test]
    fn a_setting_turns_the_states_of_files_off(cx: &mut TestAppContext) {
        let home = crate::tests::TestFolder::new("file-states-off", &["settings.toml"]);
        let settings = home.0.join("settings.toml");
        std::fs::write(&settings, "scm.mark_files = false\n").unwrap();
        cx.update(|cx| {
            let mut registry = SettingsRegistry::default();
            register_setting(&mut registry).unwrap();
            crate::init_settings(registry, Some(settings.clone()), cx);
        });
        let (folder, workspace, _, cx) = open("file-states-setting", cx);
        say(&[], &[("a", FileState::Modified)], cx);
        let a = folder.0.canonicalize().unwrap().join("w/a");
        let state = |cx: &mut VisualTestContext| {
            workspace.read_with(cx, |it, cx| it.file_states(cx).file(&a))
        };
        assert_eq!(state(cx), None);
        std::fs::write(&settings, "").unwrap();
        cx.executor().advance_clock(xm_settings::READ_INTERVAL);
        cx.run_until_parked();
        assert_eq!(state(cx), Some(FileState::Modified));
    }

    /// Not a test of what is right: how long it takes. `cargo test --release -p xm_workspace
    /// how_long_the_states -- --ignored --nocapture`.
    #[test]
    #[ignore = "measures"]
    fn how_long_the_states_of_many_files_take() {
        let files: Vec<_> = (0..100_000)
            .map(|at| format!("some/folder/{}/of/{}/file_{at}.rs", at % 100, at % 1000))
            .collect();
        let start = std::time::Instant::now();
        let mut states = FileStates::default();
        for file in &files {
            states.add(Path::new("/w"), Path::new(file), FileState::Modified);
        }
        println!("{} files changed: {:?}", files.len(), start.elapsed());
        let paths: Vec<_> = files.iter().map(|it| Path::new("/w").join(it)).collect();
        let start = std::time::Instant::now();
        let found = paths.iter().filter(|it| {
            states.file(it).is_some() && states.folder(it.parent().unwrap()).is_some()
        });
        println!("{} looked for: {:?}", found.count(), start.elapsed());
    }
}
