//! An FTP server for the tests, started on this machine with a folder, a user and a
//! certificate of its own (libunftp). Where it cannot start, a test says so and checks
//! nothing.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;

use async_trait::async_trait;
use libunftp::ServerBuilder;
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;
use tokio::runtime::Runtime;
use unftp_core::auth::{AuthenticationError, Authenticator, Credentials, Principal};
use unftp_sbe_fs::Filesystem;

use crate::{Security, Server};

pub(crate) const USER: &str = "tester";
pub(crate) const PASSWORD: &str = "open sesame";

/// A server on a port of this machine that lets one user in. Ended and deleted with the
/// value.
pub(crate) struct TestServer {
    /// What it serves: the root of the user.
    pub files: PathBuf,
    folder: PathBuf,
    pub port: u16,
    /// What signed its certificate, which no system trusts.
    pub root: Option<CertificateDer<'static>>,
    _runtime: Runtime,
}

#[derive(Debug)]
struct OneUser;

#[async_trait]
impl Authenticator for OneUser {
    async fn authenticate(
        &self,
        user: &str,
        credentials: &Credentials,
    ) -> Result<Principal, AuthenticationError> {
        if user != USER {
            return Err(AuthenticationError::BadUser);
        }
        if credentials.password.as_deref() != Some(PASSWORD) {
            return Err(AuthenticationError::BadPassword);
        }
        Ok(Principal {
            username: user.to_owned(),
        })
    }
}

impl TestServer {
    /// With FTPS if `encrypted`, and without it otherwise. `None`, after saying why,
    /// where the test cannot be made.
    pub(crate) fn start(name: &str, encrypted: bool) -> Option<Self> {
        let folder = std::env::temp_dir().join(format!("xm_ftp-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let files = folder.join("files");
        fs::create_dir_all(&files).unwrap();
        let folder = fs::canonicalize(folder).unwrap();
        let files = folder.join("files");
        let root = match encrypted {
            true => Some(certificate(name, &folder)?),
            false => None,
        };
        let runtime = Runtime::new().unwrap();
        let served = files.clone();
        let storage = Box::new(move || Filesystem::new(served.clone()).unwrap());
        let mut server = ServerBuilder::with_authenticator(storage, Arc::new(OneUser));
        if encrypted {
            server = server.ftps(folder.join("server.pem"), folder.join("server.key"));
        }
        let server = server.build().unwrap();
        let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0"));
        let listener = listener.unwrap();
        let port = listener.local_addr().unwrap().port();
        runtime.spawn(async move {
            let _ = server.listen_with_listener(listener).await;
        });
        Some(Self {
            files,
            folder,
            port,
            root,
            _runtime: runtime,
        })
    }

    /// The server as `localhost`, which its certificate is for.
    pub(crate) fn server(&self, security: Security) -> Server {
        Server {
            host: "localhost".into(),
            port: self.port,
            user: USER.into(),
            security,
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// Makes, with the openssl of this machine, an authority and a certificate for
/// `localhost` signed by it, in `folder`. The certificate of the authority.
fn certificate(name: &str, folder: &std::path::Path) -> Option<CertificateDer<'static>> {
    let at = |file: &str| folder.join(file).display().to_string();
    let openssl = |args: &[&str]| {
        let mut openssl = Command::new("openssl");
        openssl.args(args).stdin(Stdio::null());
        let made = openssl.stdout(Stdio::null()).stderr(Stdio::null()).status();
        made.is_ok_and(|status| status.success())
    };
    let extensions = "subjectAltName=DNS:localhost\nbasicConstraints=CA:FALSE\n";
    fs::write(at("extensions"), extensions).unwrap();
    let (root_key, root, key) = (at("root.key"), at("root.pem"), at("server.key"));
    let (request, signed) = (at("server.csr"), at("server.pem"));
    let new = ["-newkey", "rsa:2048", "-nodes"];
    let made = openssl(
        &[
            &["req", "-x509"],
            &new[..],
            &[
                "-keyout",
                &root_key,
                "-out",
                &root,
                "-subj",
                "/CN=xmide test authority",
                "-days",
                "2",
            ],
        ]
        .concat(),
    ) && openssl(
        &[
            &["req"],
            &new[..],
            &["-keyout", &key, "-out", &request, "-subj", "/CN=localhost"],
        ]
        .concat(),
    ) && openssl(&[
        "x509",
        "-req",
        "-in",
        &request,
        "-CA",
        &root,
        "-CAkey",
        &root_key,
        "-CAcreateserial",
        "-out",
        &signed,
        "-days",
        "2",
        "-extfile",
        &at("extensions"),
    ]);
    if !made {
        eprintln!("xm_ftp: test `{name}` skipped: openssl made no certificate on this machine");
        return None;
    }
    Some(CertificateDer::from_pem_file(root).unwrap())
}
