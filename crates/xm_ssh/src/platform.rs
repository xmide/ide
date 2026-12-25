//! The parts of the connections that depend on the operating system.

/// The longest path a socket can have, in bytes: the smallest limit of the systems we run
/// on (macOS allows 103, Linux 107).
pub const LONGEST_SOCKET_PATH: usize = 103;

pub use xm_process::ask::private_folder;
