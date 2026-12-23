//! What a window that works on another machine works through: a connection of ssh, a
//! container of this machine by way of the docker command, or a server reached by FTP,
//! which has files and nothing else (decision-54). Everything that needs the other side
//! asks here, and not ssh, docker or FTP itself.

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
    /// A server reached by FTP: files only. The connection itself is in the files of the
    /// window; this is how it is made again when the server drops it.
    Ftp(FtpAccess),
}

/// A server reached by FTP and what logs in to it. The password is here, in memory,
/// for as long as the window has the folder, and nowhere else.
#[derive(Clone, PartialEq)]
pub(crate) struct FtpAccess {
    pub server: xm_ftp::Server,
    pub password: Arc<str>,
    /// The fingerprint of its certificate, if the user accepted one that is not valid.
    pub accepted: Option<String>,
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
            Self::Ftp(access) => match access.server.security {
                xm_ftp::Security::Ftps => "FTPS",
                xm_ftp::Security::PlainFtp => "FTP (not encrypted)",
            },
        }
    }

    /// Whether it is there, as far as this machine knows. Takes a moment.
    pub(crate) fn is_open(&self) -> bool {
        match self {
            Self::Ssh(connection) => connection.is_open(),
            Self::Container { docker, id } => docker.is_running(id),
            // Known by asking its files: see `Workspace::keep_remote`.
            Self::Ftp(_) => true,
        }
    }

    /// Ends it, if it is this window's to end: a container goes on running.
    pub(crate) fn close(&self) {
        if let Self::Ssh(connection) = self {
            connection.close();
        }
    }

    /// Where programs are started there. `None` where nothing can be run.
    pub(crate) fn programs(&self) -> Option<Arc<dyn Programs>> {
        match self {
            Self::Ssh(connection) => Some(Arc::new(xm_ssh::SshPrograms::new(connection))),
            Self::Container { docker, id } => {
                Some(Arc::new(xm_container::ContainerPrograms::new(docker, id)))
            }
            Self::Ftp(_) => None,
        }
    }

    /// The command of this machine that is a terminal there, in `folder`.
    pub(crate) fn terminal_command(&self, folder: &Path) -> Option<(String, Vec<String>)> {
        match self {
            Self::Ssh(connection) => xm_ssh::terminal_command(connection, folder, None),
            Self::Container { docker, id } => {
                xm_container::terminal_command(docker, id, folder, None)
            }
            Self::Ftp(_) => None,
        }
    }
}

/// The programs of a machine where nothing can be run: starting one says so.
pub(crate) struct NoPrograms;

impl Programs for NoPrograms {
    fn start(
        &self,
        program: &str,
        _: &[String],
        _: &[(String, String)],
        _: &Path,
    ) -> Result<(xm_process::Program, xm_process::Pipes), xm_process::StartError> {
        Err(xm_process::StartError {
            program: program.to_owned(),
            reason: "nothing can be run on a server reached by FTP".into(),
        })
    }
}
