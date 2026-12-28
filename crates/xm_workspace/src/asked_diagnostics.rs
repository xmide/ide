//! Asking the servers that wait for it what is wrong in the open files.
//!
//! Some servers publish their diagnostics when they like (`diagnostics.rs`), others say that
//! they are to be asked (`textDocument/diagnostic`), and some do both. A server that says so
//! is asked about a file when it opens, and again once the user stops typing for
//! [`TYPING_PAUSE`]: about the file that changed and, if the server says that files depend
//! on each other, about its other open ones. It can also ask to be asked again about all of
//! them (`workspace/diagnostic/refresh`).
//!
//! An answer about a text that has changed since, or to a question that was asked again, is
//! dropped. Until the next one arrives the problems stay on their text, as published ones do.
//! They are of open files only, and go with them; `asked_project.rs` asks about the others.

use std::time::Duration;

use gpui::Context;
use xm_lsp::{
    DiagnosticsAnswer, LanguageServer, asked_diagnostics, diagnostics_answer, diagnostics_params,
};

use crate::Workspace;
use crate::diagnostics::{Diagnostic, Published, encoding_of};
use crate::language_servers::Running;

/// How long after the last change a server is asked again.
pub(crate) const TYPING_PAUSE: Duration = Duration::from_millis(300);

/// What a server was asked, and answered, about one of its open documents.
#[derive(Default)]
pub(crate) struct Asked {
    /// What it answered last, where it is now.
    pub(crate) diagnostics: Vec<Diagnostic>,
    /// The id it gave that answer, while the text is the one it is about.
    known: Option<String>,
    /// It is to be asked, now or after the pause.
    wanted: bool,
    /// The number of the question whose answer is waited for.
    waiting: Option<u64>,
}

impl Asked {
    /// Of a document that was just opened.
    pub(crate) fn wanted() -> Self {
        Self {
            wanted: true,
            ..Self::default()
        }
    }

    /// The text changed: what was answered, or is about to be, is about another.
    pub(crate) fn text_changed(&mut self) {
        self.known = None;
        self.waiting = None;
        self.wanted = true;
    }
}

/// Whether `server` is to be asked, and if so, whether its files depend on each other.
fn is_asked(server: &LanguageServer) -> Option<bool> {
    let options = asked_diagnostics(server.capabilities()?)?;
    Some(options.inter_file_dependencies)
}

impl Running {
    /// Some of its documents changed: whether it has to be asked about any, which are then
    /// all those that may have other problems now.
    pub(crate) fn wants_asking_after_change(&mut self) -> bool {
        let depends = self.server.as_ref().and_then(is_asked);
        if depends == Some(true) {
            self.want_all();
        }
        depends.is_some()
    }

    /// Whether it is asked about its open documents, and has not answered about one as it is now.
    pub(crate) fn is_asked_about_open(&self) -> bool {
        let mut asked = self.documents.iter().map(|open| &open.asked);
        self.server.as_ref().and_then(is_asked).is_some()
            && asked.any(|it| it.wanted || it.waiting.is_some())
    }

    fn want_all(&mut self) {
        for open in &mut self.documents {
            open.asked.wanted = true;
        }
    }
}

impl Workspace {
    /// The server says that what it answered may no longer hold, for any file.
    pub(crate) fn refresh_asked_diagnostics(&mut self, serial: u64, cx: &mut Context<Self>) {
        let mut servers = self.language_servers.iter_mut();
        if let Some(running) = servers.find(|running| running.serial == serial) {
            running.want_all();
            // Several of these often come together.
            self.ask_diagnostics_later(serial, cx);
        }
    }

    /// Asks the server about the documents that want it, unless this is called again within
    /// the pause.
    pub(crate) fn ask_diagnostics_later(&mut self, serial: u64, cx: &mut Context<Self>) {
        let mut servers = self.language_servers.iter_mut();
        let Some(running) = servers.find(|running| running.serial == serial) else {
            return;
        };
        running.asking = Some(cx.spawn(async move |workspace, cx| {
            cx.background_executor().timer(TYPING_PAUSE).await;
            let _ = workspace.update(cx, |workspace, cx| workspace.ask_diagnostics(serial, cx));
        }));
    }

    /// Asks the server about the documents that want it.
    pub(crate) fn ask_diagnostics(&mut self, serial: u64, cx: &mut Context<Self>) {
        let mut servers = self.language_servers.iter_mut();
        let Some(running) = servers.find(|running| running.serial == serial) else {
            return;
        };
        let Some(server) = &running.server else {
            return;
        };
        let Some(options) = server.capabilities().and_then(asked_diagnostics) else {
            return;
        };
        for open in running.documents.iter_mut().filter(|it| it.asked.wanted) {
            running.questions += 1;
            let question = running.questions;
            open.asked.wanted = false;
            open.asked.waiting = Some(question);
            let params =
                diagnostics_params(open.synced.uri(), options, open.asked.known.as_deref());
            // The answer comes on a thread of the server's.
            let (sender, answer) = async_channel::bounded(1);
            server.request("textDocument/diagnostic", params, move |answer| {
                let _ = sender.send_blocking(diagnostics_answer(answer));
            });
            cx.spawn(async move |workspace, cx| {
                if let Ok(answer) = answer.recv().await {
                    let _ = workspace.update(cx, |workspace, cx| {
                        workspace.diagnostics_answered(serial, question, answer, cx);
                    });
                }
            })
            .detach();
        }
    }

    fn diagnostics_answered(
        &mut self,
        serial: u64,
        question: u64,
        answer: DiagnosticsAnswer,
        cx: &mut Context<Self>,
    ) {
        let mut servers = self.language_servers.iter_mut();
        let Some(running) = servers.find(|running| running.serial == serial) else {
            return;
        };
        let mut documents = running.documents.iter_mut();
        let asked = documents.find(|open| open.asked.waiting == Some(question));
        let (Some(server), Some(open)) = (&running.server, asked) else {
            return;
        };
        open.asked.waiting = None;
        match answer {
            DiagnosticsAnswer::Found(found, id) => {
                let (text, encoding) = (open.synced.text(), encoding_of(server));
                let found = found.into_iter().map(Published::new);
                open.asked.diagnostics = found.map(|it| it.in_text(text, encoding)).collect();
                open.asked.known = id;
                open.is_judged = true;
                self.underline_diagnostics(cx);
            }
            DiagnosticsAnswer::Unchanged(id) => {
                open.asked.known = Some(id);
                open.is_judged = true;
            }
            DiagnosticsAnswer::AskAgain => {
                open.asked.wanted = true;
                self.ask_diagnostics_later(serial, cx);
            }
            DiagnosticsAnswer::Nothing => {}
        }
    }
}
