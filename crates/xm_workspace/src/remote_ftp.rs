//! Open FTP Folder...: a folder of a server that gives nothing but FTP (decision-54).
//!
//! The user types who logs in and where, `user@host` or `user@host:port`; the password
//! is asked for in the window, as what ssh asks is (`ssh_question.rs`); then the folders
//! of the server are shown to browse, as for a machine reached with ssh. The connection
//! is FTPS: a server without it, or with a certificate that is not valid, is not
//! connected to, and why is said.
//!
//! The window has files only: what would run on the server says that nothing can be run
//! there. The password stays in memory while the window has the folder, to connect again
//! when the server drops a connection that was idle, and is written nowhere.

use std::sync::Arc;

use gpui::{App, AppContext, Context, Global, Window};
use xm_ftp::{FtpFiles, Security, Server};
use xm_project::Files;
use xm_ssh::{Destination, Question, QuestionKind};

use crate::remote::{FtpAccess, Remote};
use crate::remote_open::Connected;
use crate::{CommandPalette, NotificationLevel, PaletteEvent, Workspace};

/// Certificates, in DER, that FTPS servers are also trusted by, besides the ones the
/// system trusts: the authority of the server of the tests.
pub struct FtpRoots(pub Vec<Vec<u8>>);

impl Global for FtpRoots {}

pub(crate) fn roots(cx: &App) -> Vec<Vec<u8>> {
    let roots = cx.try_global::<FtpRoots>();
    roots.map_or_else(Vec::new, |roots| roots.0.clone())
}

/// Who logs in and where, as it is typed: `user@host`, or `user@host:port`.
fn server(text: &str) -> Result<Server, String> {
    let format = "user@host, or user@host:port";
    let (user, at) = text.trim().split_once('@').ok_or(format)?;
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
        security: Security::Ftps,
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
        let opened = FtpFiles::open_trusting(&access.server, &access.password, None, &roots);
        let connected = opened.map_err(|error| error.to_string()).map(|files| {
            let home = files.home().to_path_buf();
            let files: Arc<dyn Files> = Arc::new(files);
            (Remote::Ftp(access), files, home)
        });
        let _ = tell_connected.send_blocking(connected);
    });
    connected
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
            Ok(Server { host, user, .. }) => Ok(format!("Connect to {host} as {user}").into()),
            Err(why) => Err(why.into()),
        };
        let placeholder = "An FTPS server: user@host, or user@host:port";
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
                    this.connect_ftp_server(server, window, cx);
                }
            },
        );
        self.command_palette = Some((asking, subscription));
        cx.notify();
    }

    /// Asks for the password in the window, connects away from this thread, and then
    /// shows the folder the user is in on the server. Until then the window says that
    /// it is connecting, and Enter or Escape gives up.
    pub(crate) fn connect_ftp_server(
        &mut self,
        server: Server,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = format!("{}@{}", server.user, server.host);
        let Ok(machine) = Destination::parse(&name) else {
            return;
        };
        let question = Question {
            text: format!("Password of {} on {} (FTPS)", server.user, server.host),
            machine,
            kind: QuestionKind::Secret,
        };
        let (mut answers, roots) = (self.ssh_answers(window, cx), roots(cx));
        let (tell_connected, connected) = async_channel::bounded::<Connected>(1);
        std::thread::spawn(move || {
            // Given up: nobody is told anything.
            let Some(password) = answers(&question) else {
                return;
            };
            let access = FtpAccess {
                server,
                password: password.into(),
            };
            if let Ok(connected) = connect_ftp(access, roots).recv_blocking() {
                let _ = tell_connected.send_blocking(connected);
            }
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
                        this.browse_remote(files, name, home, window, cx);
                    }
                    Ok(Err(why)) => {
                        let text = format!("{name} was not connected to: {why}");
                        crate::remote_open::tell(NotificationLevel::Error, text, cx);
                    }
                    // The password was not given.
                    Err(_) => {}
                }
            });
        })
        .detach();
    }
}
