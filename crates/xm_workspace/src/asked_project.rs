//! Asking the servers that can say it what is wrong in the whole project, also in the files
//! that are not open (`workspace/diagnostic`).
//!
//! What they say of the open ones is left to `asked_diagnostics.rs`, which asks about the
//! text as it is now; it is only kept for when the file is closed.
//!
//! A server is asked when it is ready, and again [`PROJECT_PAUSE`] after something it may
//! judge otherwise: an edit, a file that is closed or changes on disk, or its own word
//! (`workspace/diagnostic/refresh`). One question waits at a time. A server may answer it
//! only once there is something new to say, so it can wait for long, and an answer with
//! something new is followed by the next question. One with nothing new is not: a server that
//! always answers at once would be asked for ever.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{Context, Task};
use xm_lsp::{
    LanguageServer, ProjectAnswer, asked_diagnostics, file_path, project_answer, project_params,
};

use crate::Workspace;
use crate::diagnostics::Published;
use crate::language_servers::Running;
use crate::untold_files::UntoldFile;

/// How long after the last change a server is asked again: it may look at every file.
pub(crate) const PROJECT_PAUSE: Duration = Duration::from_secs(1);

/// What a server was asked, and answered, about its whole project.
#[derive(Default)]
pub(crate) struct AskedProject {
    /// What is wrong in each file, for those with anything, open ones too.
    pub(crate) found: HashMap<PathBuf, UntoldFile>,
    /// The id it gave the report of each file, by the address it gave the file.
    held: HashMap<String, String>,
    /// Something changed since it was last asked.
    wanted: bool,
    /// The number of the question whose answer is waited for.
    waiting: Option<u64>,
    /// The wait before the next question.
    pause: Option<Task<()>>,
}

impl AskedProject {
    /// What is kept is no longer what the server said: it is to say it all again.
    pub(crate) fn forget_ids(&mut self) {
        self.held.clear();
    }
}

fn is_asked(server: &LanguageServer) -> bool {
    let options = server.capabilities().and_then(asked_diagnostics);
    options.is_some_and(|options| options.workspace_diagnostics)
}

impl Running {
    /// What it answered about the files it was not told are open.
    pub(crate) fn found_in_project(&self) -> impl Iterator<Item = (&PathBuf, &UntoldFile)> {
        let is_told = |path: &Path| self.documents.iter().any(|open| open.real_path == path);
        let found = self.project.found.iter();
        found.filter(move |(path, _)| !is_told(path))
    }
}

impl Workspace {
    /// Asks the server about its project after the pause, which starts again if this is
    /// called within it.
    pub(crate) fn ask_project_later(&mut self, serial: u64, cx: &mut Context<Self>) {
        let mut servers = self.language_servers.iter_mut();
        let Some(running) = servers.find(|running| running.serial == serial) else {
            return;
        };
        if !running.server.as_ref().is_some_and(is_asked) {
            return;
        }
        running.project.wanted = true;
        running.project.pause = Some(cx.spawn(async move |workspace, cx| {
            cx.background_executor().timer(PROJECT_PAUSE).await;
            let _ = workspace.update(cx, |workspace, cx| workspace.ask_project(serial, cx));
        }));
    }

    /// Asks the server about its project, unless it has not answered the last time yet: then
    /// it is asked when it has.
    pub(crate) fn ask_project(&mut self, serial: u64, cx: &mut Context<Self>) {
        let mut servers = self.language_servers.iter_mut();
        let Some(running) = servers.find(|running| running.serial == serial) else {
            return;
        };
        let Some(server) = running.server.as_ref().filter(|server| is_asked(server)) else {
            return;
        };
        let Some(options) = server.capabilities().and_then(asked_diagnostics) else {
            return;
        };
        if running.project.waiting.is_some() {
            return;
        }
        running.questions += 1;
        let question = running.questions;
        running.project.wanted = false;
        running.project.waiting = Some(question);
        let params = project_params(options, &running.project.held);
        // The answer comes on a thread of the server's.
        let (sender, answer) = async_channel::bounded(1);
        server.request("workspace/diagnostic", params, move |answer| {
            let _ = sender.send_blocking(project_answer(answer));
        });
        cx.spawn(async move |workspace, cx| {
            if let Ok(answer) = answer.recv().await {
                let _ = workspace.update(cx, |workspace, cx| {
                    workspace.project_answered(serial, question, answer, cx);
                });
            }
        })
        .detach();
    }

    fn project_answered(
        &mut self,
        serial: u64,
        question: u64,
        answer: ProjectAnswer,
        cx: &mut Context<Self>,
    ) {
        let mut servers = self.language_servers.iter_mut();
        let Some(running) = servers.find(|running| running.serial == serial) else {
            return;
        };
        let project = &mut running.project;
        // It was stopped, and maybe started again.
        if project.waiting != Some(question) {
            return;
        }
        project.waiting = None;
        let mut again = project.wanted;
        match answer {
            ProjectAnswer::Reports(reports) => {
                let mut is_news = false;
                for report in reports {
                    let address = report.uri.as_str().to_owned();
                    let before = match report.id.clone() {
                        Some(id) => project.held.insert(address, id),
                        None => project.held.remove(&address),
                    };
                    is_news |= before != report.id;
                    let (Some(found), Some(path)) = (report.found, file_path(&report.uri)) else {
                        continue;
                    };
                    let found: Vec<Published> = found.into_iter().map(Published::new).collect();
                    let known = project.found.get(&path).map(|known| &known.published);
                    if known.map_or(&[][..], Vec::as_slice) == found {
                        continue;
                    }
                    is_news = true;
                    match found.is_empty() {
                        true => project.found.remove(&path),
                        false => project.found.insert(path, found.into()),
                    };
                }
                if is_news {
                    again = true;
                    self.sync_untold_files(cx);
                    self.underline_diagnostics(cx);
                }
            }
            ProjectAnswer::AskAgain => again = true,
            ProjectAnswer::Nothing => {}
        }
        if again {
            self.ask_project_later(serial, cx);
        }
    }
}
