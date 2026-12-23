//! Connecting to a server and logging in.

use std::fmt;
use std::io;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use rustls::ClientConfig;
use rustls::pki_types::CertificateDer;
use suppaftp::types::FileType;
use suppaftp::{FtpError, RustlsConnector, RustlsFtpStream, Status};

use crate::certificate::Checked;

/// How long the server may take to accept the connection, and to answer a command.
const ANSWER_WITHIN: Duration = Duration::from_secs(20);

/// Whether what is sent is encrypted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    /// FTP over TLS, asked for once connected (`AUTH TLS`): the password and the files
    /// are encrypted, and the server is known by its certificate.
    Ftps,
    /// Nothing is encrypted: the password and the files can be read on the way.
    PlainFtp,
}

/// A server and who logs in to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    /// Its name, which its certificate is for, or its address.
    pub host: String,
    /// 21, unless the server listens elsewhere.
    pub port: u16,
    pub user: String,
    pub security: Security,
}

/// Why there is no connection.
#[derive(Debug, PartialEq, Eq)]
pub enum ConnectError {
    /// The server was not reached, or did not answer as an FTP server; in the words of
    /// the system.
    NoServer(String),
    /// The certificate of the server is not valid: why, and its fingerprint, with which
    /// it can be accepted.
    Certificate { why: String, fingerprint: String },
    /// The connection could not be encrypted, for another reason.
    NotEncrypted(String),
    /// The server did not let the user in; in its own words.
    Refused(String),
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoServer(why) | Self::NotEncrypted(why) | Self::Refused(why) => {
                write!(f, "{why}")
            }
            Self::Certificate { why, fingerprint } => {
                write!(f, "{why} Its fingerprint (SHA-256) is {fingerprint}.")
            }
        }
    }
}

impl std::error::Error for ConnectError {}

/// A connection that is logged in, and the folder the user is in after that.
pub(crate) fn connect(
    server: &Server,
    password: &str,
    accepted: Option<&str>,
    more_roots: &[CertificateDer<'static>],
) -> Result<(RustlsFtpStream, PathBuf), ConnectError> {
    let no_server = |why: &dyn fmt::Display| {
        let Server { host, port, .. } = server;
        ConnectError::NoServer(format!("{host}, port {port}, was not reached: {why}."))
    };
    // Each address the name has, in turn: the server may listen on only one of them.
    let addresses = (server.host.as_str(), server.port).to_socket_addrs();
    let addresses = addresses.map_err(|error| no_server(&error))?;
    let mut stream = Err(no_server(&"it has no address"));
    for address in addresses {
        stream = TcpStream::connect_timeout(&address, ANSWER_WITHIN).map_err(|it| no_server(&it));
        if stream.is_ok() {
            break;
        }
    }
    let stream = stream?;
    // A server that stops answering ends a request with an error, not never.
    let _ = stream.set_read_timeout(Some(ANSWER_WITHIN));
    let _ = stream.set_write_timeout(Some(ANSWER_WITHIN));
    let mut ftp = RustlsFtpStream::connect_with_stream(stream).map_err(|error| {
        let why = said(&error);
        ConnectError::NoServer(format!(
            "{} did not answer as an FTP server: {why}",
            server.host
        ))
    })?;
    if server.security == Security::Ftps {
        ftp = encrypted(ftp, server, accepted, more_roots)?;
    }
    ftp.login(server.user.as_str(), password)
        .map_err(|error| ConnectError::Refused(said(&error)))?;
    // Files are sent as they are, not with their line breaks changed.
    let ready = ftp.transfer_type(FileType::Binary).and_then(|()| ftp.pwd());
    let home = ready.map_err(|error| ConnectError::Refused(said(&error)))?;
    Ok((ftp, PathBuf::from(home)))
}

/// The connection, encrypted from here on. Never the same connection as it was: a server
/// without FTPS is an error, not a reason to go on in the clear.
fn encrypted(
    ftp: RustlsFtpStream,
    server: &Server,
    accepted: Option<&str>,
    more_roots: &[CertificateDer<'static>],
) -> Result<RustlsFtpStream, ConnectError> {
    // ring is the one the rest of the IDE is built with. rustls would rather have
    // aws-lc-rs, for the key exchanges that hold against a quantum computer.
    #[allow(deprecated, reason = "one library of cryptography in the IDE: ring")]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let (check, refused) =
        Checked::new(provider.clone(), more_roots, accepted).map_err(ConnectError::NotEncrypted)?;
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|error| ConnectError::NotEncrypted(format!("{error}.")))?
        .dangerous()
        .with_custom_certificate_verifier(check)
        .with_no_client_auth();
    let connector = RustlsConnector::from(Arc::new(config));
    ftp.into_secure(connector, &server.host).map_err(|error| {
        let refused = refused
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        match (refused, &error) {
            (Some((why, fingerprint)), _) => ConnectError::Certificate { why, fingerprint },
            (None, FtpError::UnexpectedResponse(_)) => ConnectError::NotEncrypted(format!(
                "{} does not offer FTPS: {}",
                server.host,
                said(&error)
            )),
            (None, _) => ConnectError::NotEncrypted(format!(
                "The connection to {} could not be encrypted: {}",
                server.host,
                said(&error)
            )),
        }
    })
}

/// What went wrong, in the words of the server where it said something.
pub(crate) fn said(error: &FtpError) -> String {
    match error {
        FtpError::UnexpectedResponse(response) => {
            let text = String::from_utf8_lossy(&response.body);
            let text = text.trim();
            // Without the number the answer begins with.
            let words = text.trim_start_matches(|it: char| it.is_ascii_digit() || it == '-');
            match words.trim() {
                "" => format!("the server answered {}.", response.status as u32),
                words => words.to_owned(),
            }
        }
        FtpError::ConnectionError(error) => format!("{error}."),
        other => format!("{other}."),
    }
}

/// An error of FTP as one of files: what is not there is not found.
pub(crate) fn io_error(error: FtpError) -> io::Error {
    let kind = match &error {
        FtpError::UnexpectedResponse(response) => match response.status {
            Status::FileUnavailable => io::ErrorKind::NotFound,
            Status::NotLoggedIn => io::ErrorKind::PermissionDenied,
            _ => io::ErrorKind::Other,
        },
        FtpError::ConnectionError(error) => error.kind(),
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, said(&error))
}
