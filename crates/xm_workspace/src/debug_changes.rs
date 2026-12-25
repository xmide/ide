//! Applying changed code to a program that is being debugged (decision-93).
//!
//! The Debug Adapter Protocol has no request for it: a debugger whose adapter has one of its
//! own names it when it is declared. Debug: Apply Code Changes sends it to the selected
//! session, and the setting `debug.apply_changes_on_save` has it sent when a file is saved to
//! every session that debugs that file. The adapter reads the files, so only what is saved
//! counts. What it answers is printed in the output of the session; the user is notified of
//! the answer to the command, and of any refusal.
//!
//! One request at a time: what is asked while one waits for its answer is sent once after it,
//! so saving many files at once does not make the adapter load the code as many times.

use std::path::Path;

use gpui::Context;
use xm_project::DebugSessionId;
use xm_settings::{Kind, RegisterError, Setting, Settings, SettingsRegistry, Value};

use crate::debug_sessions::{DebugSession, DebugSessionState, Printer, SessionNews};
use crate::{Notification, NotificationLevel, Workspace, language_id, notify};

const ON_SAVE_KEY: &str = "debug.apply_changes_on_save";

/// Registers the settings of debugging.
///
/// # Errors
/// If one of their keys is taken.
pub fn register_debug_settings(registry: &mut SettingsRegistry) -> Result<(), RegisterError> {
    registry.register(Setting {
        key: ON_SAVE_KEY.into(),
        kind: Kind::Bool,
        default: Value::Bool(false),
        description: "Whether saving a file applies its changes to the program that is being \
                      debugged, where the debugger can do it: as Debug: Apply Code Changes."
            .into(),
        per_language: false,
    })
}

/// Who asked for the changes to be applied. The user's word is the one that counts when both
/// did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum AskedBy {
    Save,
    User,
}

/// The changes that a session was asked to apply.
#[derive(Default)]
pub(crate) struct CodeChanges {
    /// The request whose answer is waited for.
    sent: Option<AskedBy>,
    /// What was asked meanwhile, to be sent after it.
    again: Option<AskedBy>,
}

impl DebugSession {
    /// The adapter's request that applies changed code, if it has one and there is a program
    /// to apply it to.
    fn changes_request(&self) -> Option<&str> {
        let request = self.declared().apply_changes.as_deref();
        request.filter(|_| self.state != DebugSessionState::Starting)
    }

    /// Sends the adapter that request, now or after the one it has not answered yet.
    fn apply_changes(&mut self, by: AskedBy) {
        let Some(request) = self.changes_request() else {
            return;
        };
        if self.changes.sent.is_some() {
            self.changes.again = self.changes.again.max(Some(by));
            return;
        }
        // The answer comes on a thread of the adapter's.
        let sender = self.news.clone();
        self.adapter
            .request(request, serde_json::Value::Null, move |answer| {
                let answer = answer.map_err(|error| error.to_string());
                let _ = sender.send_blocking(SessionNews::ChangesApplied(answer));
            });
        self.changes.sent = Some(by);
    }
}

impl Workspace {
    /// Whether the debugger of the selected session can apply changed code to its program.
    pub fn can_apply_code_changes(&self) -> bool {
        let session = self.selected_session();
        session.is_some_and(|session| session.changes_request().is_some())
    }

    /// Debug: Apply Code Changes, to the program of the selected session.
    pub fn apply_code_changes(&mut self) {
        if let Some(session) = self.selected_session_mut() {
            session.apply_changes(AskedBy::User);
        }
    }

    /// `file` was saved: where the settings say so, its changes are applied to what debugs it.
    pub(crate) fn apply_changes_after_save(&mut self, file: &Path, cx: &mut Context<Self>) {
        if self.debug_sessions.is_empty() {
            return;
        }
        let project = self.settings_project.as_deref();
        let settings = Settings::global(cx);
        let on = settings.and_then(|it| it.read(cx).get(ON_SAVE_KEY, project));
        let Some(language) = language_id(file, cx).filter(|_| on == Some(true)) else {
            return;
        };
        // Named as it was to the adapter when the session started.
        let (path, _) = self.debug_place(file);
        for session in &mut self.debug_sessions {
            if session.stops_in(&language, &path) {
                session.apply_changes(AskedBy::Save);
            }
        }
    }

    /// The adapter of the session `id` answered the request to apply changed code.
    pub(crate) fn changes_applied(
        &mut self,
        id: DebugSessionId,
        answer: Result<serde_json::Value, String>,
        cx: &mut Context<Self>,
    ) {
        let mut sessions = self.debug_sessions.iter_mut();
        let Some(session) = sessions.find(|session| session.id == id) else {
            return;
        };
        let by = session.changes.sent.take();
        let (level, text, details) = match answer {
            Ok(body) => {
                let empty = body.is_null() || body.as_object().is_some_and(|it| it.is_empty());
                let details = match empty {
                    true => String::new(),
                    false => format!(" {body}"),
                };
                let text = "The code changes were applied.".to_owned();
                (NotificationLevel::Info, text, details)
            }
            Err(why) => {
                let text = format!("The code changes were not applied: {why}");
                (NotificationLevel::Error, text, String::new())
            }
        };
        session.print(Printer::DebuggerWarning, &format!("{text}{details}\n"), cx);
        if by == Some(AskedBy::User) || level == NotificationLevel::Error {
            let owner = session.owner_name.clone();
            notify(Notification::new(level, owner, text), cx);
        }
        if let Some(by) = session.changes.again.take() {
            session.apply_changes(by);
        }
    }
}
