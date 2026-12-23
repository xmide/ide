//! The files of a server reached by FTP or FTPS: for hosting that gives nothing else
//! (decision-54). Files only: nothing runs there.
//!
//! [`FtpFiles::open`] connects, logs in and gives the [`Files`](xm_project::Files) of the
//! server. FTPS is the protocol unless plain FTP is asked for by name
//! ([`Security::PlainFtp`]), and one is never tried in place of the other: plain FTP sends
//! the password and the files for anyone on the way to read.
//!
//! The certificate of an FTPS server is checked against what the system trusts. One that
//! is not valid ends the connection with why and its fingerprint
//! ([`ConnectError::Certificate`]); whoever connects asks the user, and connects again
//! with that fingerprint accepted.
//!
//! The password is given by whoever connects and is kept nowhere.

mod certificate;
mod connect;
mod files;
#[cfg(feature = "test-server")]
pub mod test_server;
#[cfg(test)]
mod tests;

pub use connect::{ConnectError, Security, Server};
pub use files::FtpFiles;
