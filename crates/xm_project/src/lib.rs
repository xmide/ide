//! The project: the folder the user is working in.
//!
//! This crate is a pure model. It reads the file system and knows nothing about windows.
//!
//! - `file`: reading a file as text, with its size and encoding checked, and writing it.
//! - `files`: the files of a machine, behind an interface: this machine's, or another's.
//! - `worktree`: the folder as a tree of files and directories, read one directory at a time.
//! - `watch`: hearing from the system that directories changed.
//! - `index`: every file of the folder, listed in the background, to find one by name.
//! - `roots`: which folders of the folder are the root of a project.
//! - `search`: the files of the folder that contain some text, found in the background.
//! - `session`: what was open in the folder, kept between runs of the IDE.
//! - `trust`: which folders agents may work in.
//! - `accepted_servers`: the servers of tools of a project that the user said yes to.
//! - `agent_options`: what the user changed of how an agent is started.
//! - `agent_updates`: which newer versions of the agents there are, and are not to be said.
//! - `own_agents`: the agents that are the user's own.
//! - `connectors`: the servers of tools that the user gives to agents.
//! - `providers`: the providers of models that the user has, for agents too.
//! - `paid_chats`: which chats were paid by a key of one of them.
//! - `own_files`: which files are of these, and can have a secret.

mod accepted_servers;
mod agent_options;
mod agent_updates;
mod breakpoints;
mod connectors;
mod excludes;
mod file;
mod files;
mod history;
mod ignore_files;
mod index;
mod kept_files;
mod names;
mod own_agents;
mod own_files;
mod paid_chats;
mod place_watch;
mod platform;
mod providers;
mod rail_order;
mod recent;
mod roots;
mod search;
mod secret_names;
mod session;
mod trust;
mod unasked;
mod watch;
mod window_place;
mod worktree;

pub use accepted_servers::AcceptedServers;
pub use agent_options::{AcceptedProvider, AgentOptions, KeptAgentOptions};
pub use agent_updates::{AgentUpdate, KeptAgentUpdates};
pub use breakpoints::{
    Breakpoint, BreakpointId, BreakpointShown, BreakpointState, Breakpoints, DebugSessionId,
    SavedBreakpoint,
};
pub use connectors::{
    Address, Connector, KEY_IN_ARGUMENT, KeptConnectors, Server, TakenForSecret, agent_in_file,
    check_secret_address, is_same_name, may_be_secret_variable,
};
pub use excludes::Excludes;
pub use file::{
    FileFormat, FileStamp, LineEnding, MAX_FILE_SIZE, OpenError, TextFile, check_is_file,
    open_file, read_whole,
};
pub use files::{
    Delete, FileTask, Files, Folder, FolderElsewhere, Listed, LocalFiles, holding_name,
    is_holding_name, not_private, relocate,
};
pub use history::{
    HISTORY_DIR_VARIABLE, History, HistoryFile, HistoryLimits, MAX_VERSION_SIZE, Version,
    VersionKind, history_dir,
};
pub use ignore_files::{repository_roots, walk_folder};
pub use index::{FileChange, FileIndex, HiddenBy};
pub use names::{FileNames, is_in_folder, is_of_added};
pub use own_agents::{KeptOwnAgents, MadeFrom, OwnAgent, is_program_name};
pub use own_files::OwnFiles;
pub use paid_chats::{PaidChats, Payer};
pub use place_watch::{PlaceWatcher, Quiet};
pub use platform::{has_trash, move_to_trash, user_data_dir};
pub use providers::{ApiKind, KeptProviders, KeySent, ModelProvider};
pub use rail_order::RailOrder;
pub use recent::{RecentFolder, RecentFolders};
pub use roots::{Marks, ProjectKind, ProjectRoot, find_roots};
pub use search::{
    Candidates, FileMatches, LineMatch, Replacer, SearchError, SearchQuery, SearchScope,
    StopsSearch, TextSearch, line_starts, walk_order,
};
pub use secret_names::{looks_like_secret, secret_in_argument};
pub use session::{
    ChangesPlace, ChosenRun, DebugChoice, SESSIONS_DIR_VARIABLE, Session, SessionPanes, SessionTab,
    SessionWindow, SourceControlLayout, sessions_dir,
};
pub use trust::{RealFolder, TrustOfRun, TrustedFolders};
pub use unasked::KnownUnasked;
pub use watch::{FolderWatcher, take_watch_limit};
pub use window_place::WindowPlace;
pub use worktree::{Entry, EntryId, EntryKind, Listing, Worktree};

/// How long the tests wait for the system to say what changed on disk. It does within a second,
/// but took over half a minute on macOS while builds wrote their files (TASK-667). Only a test
/// that fails waits so long.
#[cfg(test)]
pub(crate) const PATIENCE: std::time::Duration = std::time::Duration::from_secs(180);
