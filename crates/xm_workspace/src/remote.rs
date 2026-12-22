//! What a window that works on another machine works through: a connection of ssh, or
//! a container of this machine by way of the docker command (decision-54). Everything
//! that needs the other side asks here, and not ssh or docker itself.

use std::path::Path;
use std::sync::Arc;

use xm_container::Docker;
use xm_process::Programs;

/// The other side of a window.
#[derive(Clone, PartialEq)]
pub(crate) enum Remote {
    Ssh(xm_ssh::Connection),
    /// A container that was running when it was chosen, by the id docker gave it.
    Container {
        docker: Docker,
        id: String,
    },
}

impl From<xm_ssh::Connection> for Remote {
    fn from(connection: xm_ssh::Connection) -> Self {
        Self::Ssh(connection)
    }
}

impl Remote {
    /// What the status bar calls this kind of other side.
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Ssh(_) => "SSH",
            Self::Container { .. } => "Container",
        }
    }

    /// Whether it is there, as far as this machine knows. Takes a moment.
    pub(crate) fn is_open(&self) -> bool {
        match self {
            Self::Ssh(connection) => connection.is_open(),
            Self::Container { docker, id } => docker.is_running(id),
        }
    }

    /// Ends it, if it is this window's to end: a container goes on running.
    pub(crate) fn close(&self) {
        if let Self::Ssh(connection) = self {
            connection.close();
        }
    }

    /// Where programs are started there.
    pub(crate) fn programs(&self) -> Arc<dyn Programs> {
        match self {
            Self::Ssh(connection) => Arc::new(xm_ssh::SshPrograms::new(connection)),
            Self::Container { docker, id } => {
                Arc::new(xm_container::ContainerPrograms::new(docker, id))
            }
        }
    }

    /// The command of this machine that is a terminal there, in `folder`.
    pub(crate) fn terminal_command(&self, folder: &Path) -> Option<(String, Vec<String>)> {
        match self {
            Self::Ssh(connection) => xm_ssh::terminal_command(connection, folder, None),
            Self::Container { docker, id } => {
                xm_container::terminal_command(docker, id, folder, None)
            }
        }
    }
}
