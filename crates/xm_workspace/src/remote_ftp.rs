//! Open FTP Folder...: a folder of a server that gives nothing but FTP (decision-54).
//!
//! The user types who logs in and where, `user@host` or `user@host:port`; the password
//! is asked for in the window, as what ssh asks is (`ssh_question.rs`); then the folders
//! of the server are shown to browse, as for a machine reached with ssh.
//!
//! The connection is FTPS. If the certificate of the server is not valid, the window
//! says why, with its fingerprint, and connects only if the user says so; that
//! certificate is then remembered for the server ([`FtpCertificates`]) and not asked
//! about again, unless the server shows another. A server without FTPS is not connected
//! to. Plain FTP is what `ftp://user@host` asks for, and before anything is sent the
//! window says that the password and the files travel for anyone to read, and asks.
//!
//! The window has files only: what would run on the server says that nothing can be run
//! there. The password stays in memory while the window has the folder, to connect again
//! when the server drops a connection that was idle, and is written nowhere.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, AppContext, Context, Global, Window};
use xm_ftp::{ConnectError, FtpFiles, Security, Server};
use xm_project::Files;
use xm_project::RecentFolder;
use xm_ssh::{Destination, Question, QuestionKind};

use crate::remote::{FtpAccess, Remote};
use crate::remote_open::Connected;
use crate::{CommandPalette, PaletteEvent, Workspace};

/// Certificates, in DER, that FTPS servers are also trusted by, besides the ones the
/// system trusts: the authority of the server of the tests.
pub struct FtpRoots(pub Vec<Vec<u8>>);

impl Global for FtpRoots {}

pub(crate) fn roots(cx: &App) -> Vec<Vec<u8>> {
    let roots = cx.try_global::<FtpRoots>();
    roots.map_or_else(Vec::new, |roots| roots.0.clone())
}

/// Where the certificates that the user accepted are remembered: a file of the IDE's
/// own, with a line for each server, `host:port` and the fingerprint. Without it they
/// are asked about at each connection.
pub struct FtpCertificates(pub PathBuf);

impl Global for FtpCertificates {}

impl FtpCertificates {
    /// The user's own: `xmide/ftp-certificates` in their data folder.
    pub fn of_user() -> Option<Self> {
        let folder = xm_project::user_data_dir()?.join("xmide");
        Some(Self(folder.join("ftp-certificates")))
    }
}

/// The fingerprint accepted for `server` in the file `known`, if one was.
#[allow(
    clippy::disallowed_methods,
    reason = "a file of the IDE's own, on this machine"
)]
fn accepted_in(known: &Path, server: &Server) -> Option<String> {
    let name = format!("{}:{}", server.host, server.port);
    let known = std::fs::read_to_string(known).ok()?;
    let mut lines = known.lines().filter_map(|line| line.split_once(' '));
    let (_, fingerprint) = lines.find(|(of, _)| *of == name)?;
    Some(fingerprint.to_owned())
}

/// Remembers `fingerprint` for `server`, in place of what was remembered for it.
#[allow(
    clippy::disallowed_methods,
    reason = "a file of the IDE's own, on this machine"
)]
fn accept_in(known: &Path, server: &Server, fingerprint: &str) {
    let name = format!("{}:{}", server.host, server.port);
    let before = std::fs::read_to_string(known).unwrap_or_default();
    let others = before.lines().filter(|line| {
        let of = line.split_once(' ').map(|(of, _)| of);
        of != Some(name.as_str())
    });
    let mut lines: Vec<String> = others.map(str::to_owned).collect();
    lines.push(format!("{name} {fingerprint}"));
    if let Some(folder) = known.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let _ = std::fs::write(known, lines.join("\n") + "\n");
}

/// What is asked when the certificate of `server` is not valid: why, its fingerprint in
/// two lines, and whether it is another than the one accepted before.
fn certificate_question(server: &Server, why: &str, fingerprint: &str, changed: bool) -> String {
    let (first, second) = fingerprint.split_at(fingerprint.len().div_ceil(2));
    let changed = match changed {
        true => "It is not the certificate that was accepted for this server before.\n",
        false => "",
    };
    format!(
        "{why}\n{changed}Its fingerprint (SHA-256):\n{first}\n{}\n\
         Whoever answers may not be {}. Trust this certificate and connect?",
        second.trim_start_matches(':'),
        server.host
    )
}

/// `server` as [`server`] reads it, whole: what is remembered of a folder opened there.
pub(crate) fn address(server: &Server) -> String {
    let kind = match server.security {
        Security::Ftps => "ftps",
        Security::PlainFtp => "ftp",
    };
    format!("{kind}://{}@{}:{}", server.user, server.host, server.port)
}

/// What the window calls a connection of this kind.
pub(crate) fn kind(security: Security) -> &'static str {
    match security {
        Security::Ftps => "FTPS",
        Security::PlainFtp => "FTP (not encrypted)",
    }
}

/// Who logs in and where, as it is typed: `user@host`, or `user@host:port`, for FTPS;
/// with `ftp://` before it, for plain FTP.
pub(crate) fn server(text: &str) -> Result<Server, String> {
    let format = "user@host, or user@host:port; ftp:// before it for plain FTP";
    let text = text.trim();
    let (security, text) = match text.strip_prefix("ftp://") {
        Some(plain) => (Security::PlainFtp, plain),
        None => (Security::Ftps, text.strip_prefix("ftps://").unwrap_or(text)),
    };
    let (user, at) = text.split_once('@').ok_or(format)?;
    let (host, port) = match at.rsplit_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().map_err(|_| format)?),
        None => (at, 21),
    };
    let odd = |part: &str| part.is_empty() || part.contains(char::is_whitespace);
    if odd(user) || odd(host) || host.contains(['/', '@']) {
        return Err(format.into());
    }
    Ok(Server {
        host: host.into(),
        port,
        user: user.into(),
        security,
    })
}

/// Connects on a thread of its own with the password it is given. What it came to is
/// sent when it is known.
pub(crate) fn connect_ftp(
    access: FtpAccess,
    roots: Vec<Vec<u8>>,
) -> async_channel::Receiver<Connected> {
    let (tell_connected, connected) = async_channel::bounded::<Connected>(1);
    std::thread::spawn(move || {
        let connected = open(access, &roots).map_err(|error| error.to_string());
        let _ = tell_connected.send_blocking(connected);
    });
    connected
}

/// Connects, on the thread that calls: the server, its files and the folder the user
/// is in there.
fn open(
    access: FtpAccess,
    roots: &[Vec<u8>],
) -> Result<(Remote, Arc<dyn Files>, PathBuf), ConnectError> {
    let accepted = access.accepted.as_deref();
    let files = FtpFiles::open_trusting(&access.server, &access.password, accepted, roots)?;
    let home = files.home().to_path_buf();
    Ok((Remote::Ftp(access), Arc::new(files), home))
}

impl Workspace {
    /// Open FTP Folder...: asks for the server. Only in a window with no folder and no
    /// file: a window has one machine.
    pub fn choose_ftp_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asks_in_new_window(|it, window, cx| it.choose_ftp_server(window, cx), cx) {
            return;
        }
        self.file_finder = None;
        self.search_everywhere = None;
        let check = |text: &str, _: &App| match server(text) {
            Ok(Server {
                host,
                user,
                security,
                ..
            }) => Ok(match security {
                Security::Ftps => format!("Connect to {host} as {user}").into(),
                Security::PlainFtp => {
                    format!("Connect to {host} as {user}, without encryption (plain FTP)").into()
                }
            }),
            Err(why) => Err(why.into()),
        };
        let placeholder = "An FTPS server: user@host or user@host:port (ftp:// for plain FTP)";
        let asking =
            cx.new(|cx| CommandPalette::pick_or_ask(Vec::new(), placeholder, check, window, cx));
        let subscription = cx.subscribe_in(
            &asking,
            window,
            |this, _, event: &PaletteEvent, window, cx| {
                this.close_command_palette(window, cx);
                if let PaletteEvent::Confirmed(typed) = event
                    && let Ok(server) = server(typed)
                {
                    this.connect_ftp_server(server, None, window, cx);
                }
            },
        );
        self.command_palette = Some((asking, subscription));
        cx.notify();
    }

    /// Connects to `server`: to one reached by plain FTP only once the user, told that
    /// nothing is encrypted, says so. Then the folders are shown to choose one, or the
    /// folder of `recent` is opened.
    pub(crate) fn connect_ftp_server(
        &mut self,
        server: Server,
        recent: Option<RecentFolder>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if server.security == Security::Ftps {
            return self.connect_ftp_asking(server, recent, window, cx);
        }
        let Ok(machine) = Destination::parse(&format!("{}@{}", server.user, server.host)) else {
            return;
        };
        let question = Question {
            text: "Plain FTP encrypts nothing: the password and the files can be read, and \
                   changed, by anyone between this machine and the server.\n\
                   Connect without encryption?"
                .into(),
            machine,
            kind: QuestionKind::YesOrNo,
        };
        let answered = self.ask_to_connect(question, "Connect Anyway", window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answered.recv().await.ok().flatten().as_deref() != Some("yes") {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.connect_ftp_asking(server, recent, window, cx);
            });
        })
        .detach();
    }

    /// Asks for the password in the window, connects away from this thread, and then
    /// shows the folder the user is in on the server. A certificate that is not valid is
    /// asked about, and remembered if it is accepted. Until then the window says that it
    /// is connecting, and Enter or Escape gives up.
    fn connect_ftp_asking(
        &mut self,
        server: Server,
        recent: Option<RecentFolder>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = format!("{}@{}", server.user, server.host);
        let Ok(machine) = Destination::parse(&name) else {
            return;
        };
        let how = match server.security {
            Security::Ftps => "FTPS",
            Security::PlainFtp => "plain FTP, not encrypted",
        };
        let ask = move |text: String, kind| Question {
            text,
            machine: machine.clone(),
            kind,
        };
        let password = format!("Password of {} on {} ({how})", server.user, server.host);
        let known = cx.try_global::<FtpCertificates>().map(|it| it.0.clone());
        let (mut answers, roots) = (self.ssh_answers(window, cx), roots(cx));
        let (tell_connected, connected) = async_channel::bounded::<Connected>(1);
        std::thread::spawn(move || {
            // Given up, here or below: nobody is told anything.
            let Some(password) = answers(&ask(password, QuestionKind::Secret)) else {
                return;
            };
            let mut access = FtpAccess {
                accepted: known
                    .as_deref()
                    .and_then(|known| accepted_in(known, &server)),
                server,
                password: password.into(),
            };
            let connected = loop {
                let refused = match open(access.clone(), &roots) {
                    Err(ConnectError::Certificate { why, fingerprint }) => (why, fingerprint),
                    other => break other.map_err(|error| error.to_string()),
                };
                let (why, fingerprint) = refused;
                let changed = access.accepted.is_some();
                let text = certificate_question(&access.server, &why, &fingerprint, changed);
                if answers(&ask(text, QuestionKind::YesOrNo)).as_deref() != Some("yes") {
                    return;
                }
                if let Some(known) = &known {
                    accept_in(known, &access.server, &fingerprint);
                }
                access.accepted = Some(fingerprint);
            };
            let _ = tell_connected.send_blocking(connected);
        });
        let waited = format!("Connecting to {name}");
        let shown = self.wait_remote(&waited, |_| {}, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let connected = connected.recv().await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Given up meanwhile: a connection that was made after all ends here.
                if !this.end_remote_wait(shown, window, cx) {
                    return;
                }
                match connected {
                    Ok(Ok((server, files, home))) => {
                        this.keep_remote(server, window, cx);
                        match recent {
                            Some(recent) => this.open_remote_at(files, name, recent, window, cx),
                            None => this.browse_remote(files, name, home, window, cx),
                        }
                    }
                    Ok(Err(why)) => {
                        let text = format!("{name} was not connected to: {why}");
                        this.tell_not_opened(text, recent, window, cx);
                    }
                    // The password was not given.
                    Err(_) => {}
                }
            });
        })
        .detach();
    }
}
