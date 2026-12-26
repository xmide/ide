//! What was open in a folder, kept between runs of the IDE.
//!
//! Each folder has a file of its own in the sessions folder, named after a hash of the
//! folder's path. It is TOML, written whenever what is open changes:
//!
//! ```toml
//! folder = "/work/site"
//! active = 1
//! bottom_panel = "terminal"
//! hidden_bottom_panels = ["output"]
//!
//! [[tabs]]
//! file = "/work/site/index.html"
//!
//! [[tabs]]
//! file = "/work/site/style.css"
//!
//! [[tabs]]
//! owner = "xmide.sql"
//! title = "Results (42)"
//! state = '{"query":"select 1"}'
//!
//! [[breakpoints]]
//! file = "/work/site/build.rs"
//! line = 11
//! condition = "pages > 3"
//! ```

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

use serde::{Deserialize, Serialize};

use crate::{SavedBreakpoint, WindowPlace, platform};

/// Environment variable that names the sessions folder, in place of the user's own.
pub const SESSIONS_DIR_VARIABLE: &str = "XMIDE_SESSIONS_DIR";

/// The folder the sessions are kept in: the one [`SESSIONS_DIR_VARIABLE`] names, or
/// `xmide/sessions` in the user's data folder. `None` if the system has no such folder.
pub fn sessions_dir() -> Option<PathBuf> {
    match env::var_os(SESSIONS_DIR_VARIABLE) {
        Some(folder) if !folder.is_empty() => Some(PathBuf::from(folder)),
        _ => Some(platform::user_data_dir()?.join("xmide").join("sessions")),
    }
}

/// A tab that is opened again with its folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SessionTab {
    /// A tab that shows a file.
    File { file: PathBuf },
    /// A tab that is not for a file, which only its owner (a plugin, by its id) can make
    /// again, from the state it gave the tab.
    View {
        owner: String,
        title: String,
        state: String,
    },
}

impl SessionTab {
    /// The file the tab shows, if it is one for a file.
    pub fn file(&self) -> Option<&Path> {
        match self {
            Self::File { file } => Some(file),
            Self::View { .. } => None,
        }
    }
}

/// How the editor area was split: a pane, or two parts side by side or one over the other,
/// each a pane or split again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SessionPanes {
    Split {
        /// One part over the other, and not side by side.
        vertical: bool,
        /// The share of the first part, in thousandths.
        ratio: u16,
        /// The left or top part.
        first: Box<SessionPanes>,
        second: Box<SessionPanes>,
    },
    Pane {
        /// Its tabs: each a place in [`Session::tabs`]. A file can be in several panes.
        tabs: Vec<usize>,
        /// Which of `tabs` it showed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active: Option<usize>,
        /// The user was in this pane.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        used: bool,
    },
}

/// A window of the folder other than the main one: one detached from it with tabs, or the
/// one a dock was in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionWindow {
    /// Where it was.
    pub place: WindowPlace,
    /// The dock it held: `side`, `secondary` or `bottom`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dock: Option<String>,
    /// Its panes with their tabs, if it is not for a dock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panes: Option<SessionPanes>,
}

/// The tabs that were open in a folder, in order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// The folder they were open in. Two folders can have the same hash: a session is only
    /// given back to its own.
    #[serde(default)]
    folder: PathBuf,
    /// The machine the folder is on, if it is not this one, as the window knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    machine: Option<String>,
    /// The folders that were added next to it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added_folders: Vec<PathBuf>,
    /// Which of `tabs` the user was in.
    #[serde(default)]
    pub active: Option<usize>,
    /// The panel the bottom dock showed, by its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom_panel: Option<String>,
    /// The panels the user took out of the bottom dock's tab strip, by id, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_bottom_panels: Vec<String>,
    #[serde(default)]
    pub tabs: Vec<SessionTab>,
    /// How the editor area was split, if it was. A session without it opens in one pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panes: Option<SessionPanes>,
    /// The other windows of the folder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<SessionWindow>,
    /// The folder's breakpoints; `line` is counted from 0. See `breakpoints.rs`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub breakpoints: Vec<SavedBreakpoint>,
    /// What Start Debugging was last chosen to start, project by project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub debug_choices: Vec<DebugChoice>,
    /// What the run and debug buttons beside the tabs were chosen to be for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen_run: Option<ChosenRun>,
    /// How its Source Control view was left.
    #[serde(default, skip_serializing_if = "SourceControlLayout::is_default")]
    pub source_control: SourceControlLayout,
}

/// How the changes of the repositories of a folder are shown.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SourceControlLayout {
    /// The files are under their folders.
    pub is_tree: bool,
    /// The repositories that are left out.
    pub hidden: BTreeSet<ChangesPlace>,
    /// What does not show what it has.
    pub closed: BTreeSet<ChangesPlace>,
    /// What does, of what is closed at first: the lists of a repository.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub opened: BTreeSet<ChangesPlace>,
}

impl SourceControlLayout {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// A repository, a group of its changes, or a file or a folder in one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ChangesPlace {
    /// The provider: two may have a repository in one folder.
    pub owner: String,
    /// The folder of the repository.
    pub repository: PathBuf,
    /// The provider's name for the group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// From the folder of the repository, with `/`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

impl ChangesPlace {
    pub fn of_repository(owner: &str, root: &Path) -> Self {
        Self {
            owner: owner.to_owned(),
            repository: root.to_path_buf(),
            group: None,
            path: None,
        }
    }
}

/// What the user chose the run and debug buttons to be for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChosenRun {
    /// The configuration `id` that `owner`, a plugin or the user's own file, has for the
    /// project in the folder `root`.
    Configuration {
        owner: String,
        root: PathBuf,
        id: String,
    },
    /// The compound with this name.
    Compound { name: String },
}

/// What the user chose to debug a project with, among several debuggers or
/// configurations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DebugChoice {
    /// The folder of the project.
    pub root: PathBuf,
    /// Who declared the debugger: a plugin's id.
    pub owner: String,
    pub debugger: String,
    /// The configuration's name.
    pub configuration: String,
}

impl Session {
    /// The session last saved for `folder` in the sessions folder. `None` if there is none,
    /// or it cannot be read: the folder then opens with nothing restored.
    pub fn load(sessions: &Path, folder: &Path) -> Option<Self> {
        Self::read(sessions, None, &spelled_once(folder))
    }

    /// Writes this as the session of `folder`, in place of the one that was there.
    pub fn save(&self, sessions: &Path, folder: &Path) -> io::Result<()> {
        self.write(sessions, None, &spelled_once(folder))
    }

    /// [`Self::load`] for a folder of another machine, which `machine` names: the same
    /// path on this machine, or on a third, has a session of its own (decision-54).
    /// `folder` is taken as it is spelled: how that machine spells it is not asked here.
    pub fn load_there(sessions: &Path, machine: &str, folder: &Path) -> Option<Self> {
        Self::read(sessions, Some(machine), folder)
    }

    /// [`Self::save`] for a folder of another machine.
    pub fn save_there(&self, sessions: &Path, machine: &str, folder: &Path) -> io::Result<()> {
        self.write(sessions, Some(machine), folder)
    }

    fn read(sessions: &Path, machine: Option<&str>, folder: &Path) -> Option<Self> {
        let text = fs::read_to_string(file_of(sessions, machine, folder)).ok()?;
        let session: Self = toml::from_str(&text).ok()?;
        let same = session.folder == folder && session.machine.as_deref() == machine;
        same.then_some(session)
    }

    fn write(&self, sessions: &Path, machine: Option<&str>, folder: &Path) -> io::Result<()> {
        let session = Self {
            folder: folder.to_path_buf(),
            machine: machine.map(str::to_owned),
            ..self.clone()
        };
        // A path that is not Unicode cannot be written as TOML.
        let text = toml::to_string(&session).map_err(io::Error::other)?;
        fs::create_dir_all(sessions)?;
        fs::write(file_of(sessions, machine, folder), text)
    }
}

/// `folder` as the system spells it, so that it has one session however it was reached.
fn spelled_once(folder: &Path) -> PathBuf {
    fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf())
}

/// The file that holds the session of `folder`.
fn file_of(sessions: &Path, machine: Option<&str>, folder: &Path) -> PathBuf {
    let hash = path_hash(machine, folder);
    sessions.join(format!("{hash:016x}.toml"))
}

/// The FNV-1a hash of a path, which is the same in every run and every version of the IDE.
/// For one of another machine the name of the machine goes before the path, with a byte no
/// name has between them; without one the hash is the one sessions always had.
pub(crate) fn path_hash(machine: Option<&str>, path: &Path) -> u64 {
    let machine = machine.map(|machine| machine.bytes().chain([0]));
    let path = path.as_os_str().as_encoded_bytes().iter().copied();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in machine.into_iter().flatten().chain(path) {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(tabs: &[usize], active: Option<usize>, used: bool) -> SessionPanes {
        let tabs = tabs.to_vec();
        SessionPanes::Pane { tabs, active, used }
    }

    fn tab(file: &str) -> SessionTab {
        SessionTab::File { file: file.into() }
    }

    #[test]
    fn a_session_is_given_back_to_the_folder_it_was_saved_for() {
        let root = env::temp_dir().join(format!("xmide-session-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (sessions, site, blog) = (root.join("sessions"), root.join("site"), root.join("blog"));
        fs::create_dir_all(&site).unwrap();
        fs::create_dir_all(&blog).unwrap();
        // Nothing was saved yet, and the sessions folder does not exist.
        assert_eq!(Session::load(&sessions, &site), None);

        let session = Session {
            active: Some(1),
            bottom_panel: Some("terminal".into()),
            hidden_bottom_panels: vec!["output".into()],
            tabs: vec![
                tab("/work/site/index.html"),
                SessionTab::View {
                    owner: "xmide.sql".into(),
                    title: "Results (42)".into(),
                    state: r#"{"query":"select 1"}"#.into(),
                },
                tab("/work/site/style.css"),
            ],
            breakpoints: vec![SavedBreakpoint {
                file: "/work/site/build.rs".into(),
                breakpoint: crate::Breakpoint {
                    condition: Some("pages > 3".into()),
                    ..crate::Breakpoint::at(11)
                },
            }],
            debug_choices: vec![DebugChoice {
                root: "/work/site".into(),
                owner: "xmide.rust".into(),
                debugger: "lldb".into(),
                configuration: "Debug tests".into(),
            }],
            chosen_run: Some(ChosenRun::Configuration {
                owner: "xmide.rust".into(),
                root: "/work/site".into(),
                id: "run site".into(),
            }),
            // Side by side, the part at the right split again in two.
            panes: Some(SessionPanes::Split {
                vertical: false,
                ratio: 300,
                first: Box::new(pane(&[0, 2], Some(1), false)),
                second: Box::new(SessionPanes::Split {
                    vertical: true,
                    ratio: 500,
                    first: Box::new(pane(&[2], Some(0), true)),
                    second: Box::new(pane(&[], None, false)),
                }),
            }),
            ..Session::default()
        };
        session.save(&sessions, &site).unwrap();
        // However the folder is spelled, it is the same folder.
        let loaded = Session::load(&sessions, &site.join("../site")).unwrap();
        assert_eq!((loaded.active, &loaded.tabs), (Some(1), &session.tabs));
        assert_eq!(loaded.panes, session.panes);
        assert_eq!(loaded.bottom_panel.as_deref(), Some("terminal"));
        assert_eq!(loaded.hidden_bottom_panels, ["output"]);
        assert_eq!(loaded.breakpoints, session.breakpoints);
        assert_eq!(loaded.chosen_run, session.chosen_run);
        // A compound is kept by its name.
        let all = ChosenRun::Compound { name: "All".into() };
        let with_compound = Session {
            chosen_run: Some(all.clone()),
            ..session.clone()
        };
        with_compound.save(&sessions, &site).unwrap();
        let loaded = Session::load(&sessions, &site).unwrap();
        assert_eq!(loaded.chosen_run, Some(all));
        session.save(&sessions, &site).unwrap();
        assert_eq!(Session::load(&sessions, &blog), None);

        // A later save replaces it; a file that is not a session restores nothing.
        Session::default().save(&sessions, &site).unwrap();
        assert_eq!(Session::load(&sessions, &site).unwrap().tabs, []);
        fs::write(file_of(&sessions, None, &spelled_once(&site)), "tabs = 3").unwrap();
        assert_eq!(Session::load(&sessions, &site), None);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_same_path_on_another_machine_has_a_session_of_its_own() {
        let sessions = env::temp_dir().join(format!("xmide-there-{}", std::process::id()));
        let _ = fs::remove_dir_all(&sessions);
        // Not a folder of this machine: it is not looked for here.
        let folder = Path::new("/work/site");
        let with = |file: &str| Session {
            tabs: vec![tab(file)],
            ..Session::default()
        };
        with("/work/site/here").save(&sessions, folder).unwrap();
        with("/work/site/box")
            .save_there(&sessions, "ssh:box", folder)
            .unwrap();
        with("/work/site/other")
            .save_there(&sessions, "ssh:other", folder)
            .unwrap();
        let tabs = |session: Option<Session>| session.map(|it| it.tabs);
        let there = |machine| tabs(Session::load_there(&sessions, machine, folder));
        assert_eq!(
            tabs(Session::load(&sessions, folder)),
            Some(vec![tab("/work/site/here")])
        );
        assert_eq!(there("ssh:box"), Some(vec![tab("/work/site/box")]));
        assert_eq!(there("ssh:other"), Some(vec![tab("/work/site/other")]));
        assert_eq!(there("container:box"), None);
        // A session of this machine is in the file it always was.
        assert!(sessions.join("4e775a8dd782365f.toml").is_file());
        assert_eq!(fs::read_dir(&sessions).unwrap().count(), 3);
        fs::remove_dir_all(sessions).unwrap();
    }
}
