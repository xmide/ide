//! Making the program being debugged go on: continue, pause, and the three steps; and back,
//! where an adapter has a recording of the run (`stepBack`, `reverseContinue`).
//!
//! Each is asked of the adapter of the selected session, for the thread of the frame chosen in the
//! call stack (see `debug_stop.rs`). The program is taken to run again once the adapter
//! accepts; where it stops next, the adapter says as for any stop. Their buttons are beside
//! the tabs of the editor while something is being debugged: see `run_controls.rs`.

use gpui::Context;
use serde_json::{Value, json};
use xm_icons::Icon;

use crate::debug_sessions::{DebugSessionState, SessionNews};
use crate::debug_stop::StopAnswer;
use crate::{Notification, NotificationCenter, NotificationLevel, Workspace};
use xm_dap::RequestError;
use xm_project::DebugSessionId;

/// A way to make the program being debugged go on, or stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugControl {
    Continue,
    Pause,
    StepOver,
    StepInto,
    StepOut,
    /// Only for an adapter that says it can, as [`Self::ReverseContinue`].
    StepBack,
    ReverseContinue,
}

impl DebugControl {
    pub const ALL: [Self; 7] = [
        Self::Continue,
        Self::Pause,
        Self::StepOver,
        Self::StepInto,
        Self::StepOut,
        Self::StepBack,
        Self::ReverseContinue,
    ];

    /// Its name for the user.
    pub fn label(self) -> &'static str {
        match self {
            Self::Continue => "Continue",
            Self::Pause => "Pause",
            Self::StepOver => "Step Over",
            Self::StepInto => "Step Into",
            Self::StepOut => "Step Out",
            Self::StepBack => "Step Back",
            Self::ReverseContinue => "Reverse Continue",
        }
    }

    /// The request of the protocol that asks for it.
    fn request(self) -> &'static str {
        match self {
            Self::Continue => "continue",
            Self::Pause => "pause",
            Self::StepOver => "next",
            Self::StepInto => "stepIn",
            Self::StepOut => "stepOut",
            Self::StepBack => "stepBack",
            Self::ReverseContinue => "reverseContinue",
        }
    }

    /// What its button is found by, and what it shows.
    pub(crate) fn button(self) -> (&'static str, Icon) {
        match self {
            Self::Continue => ("debug-continue", Icon::StepForward),
            Self::Pause => ("debug-pause", Icon::Pause),
            Self::StepOver => ("debug-step-over", Icon::RedoDot),
            Self::StepInto => ("debug-step-into", Icon::ArrowDownToDot),
            Self::StepOut => ("debug-step-out", Icon::ArrowUpFromDot),
            Self::StepBack => ("debug-step-back", Icon::UndoDot),
            Self::ReverseContinue => ("debug-reverse-continue", Icon::StepBack),
        }
    }
}

impl Workspace {
    /// Whether `control` can be asked for now: Pause while the program runs, the others
    /// while it is stopped, and of those the ones that go back if the adapter can.
    pub fn debug_control_applies(&self, control: DebugControl) -> bool {
        let state = self.selected_session().map(|session| session.state);
        match control {
            DebugControl::Pause => state == Some(DebugSessionState::Running),
            DebugControl::StepBack | DebugControl::ReverseContinue => {
                state == Some(DebugSessionState::Stopped) && self.debug_goes_back()
            }
            _ => state == Some(DebugSessionState::Stopped),
        }
    }

    /// Whether the adapter of the selected session says that its program can go back.
    pub(crate) fn debug_goes_back(&self) -> bool {
        let session = self.selected_session();
        session.is_some_and(|session| session.adapter.supports("supportsStepBack"))
    }

    /// Asks the adapter for `control`, if it applies. The steps, and to continue, are for the
    /// thread of the chosen frame, or the one that stopped. To pause, the adapter is first
    /// asked what threads there are.
    pub fn debug_control(&mut self, control: DebugControl) {
        if !self.debug_control_applies(control) {
            return;
        }
        let Some(session) = self.selected_session() else {
            return;
        };
        // The answers come on a thread of the adapter's.
        let sender = session.news.clone();
        if control == DebugControl::Pause {
            session
                .adapter
                .request("threads", Value::Null, move |answer| {
                    let _ = sender.send_blocking(SessionNews::ThreadsToPause(answer.ok()));
                });
            return;
        }
        let Some((stop, stopped)) = &session.stop else {
            return;
        };
        let stop = *stop;
        let thread = stopped.chosen.map(|(thread, _)| thread).or(stopped.thread);
        let arguments = json!({"threadId": thread});
        let request = control.request();
        session.adapter.request(request, arguments, move |answer| {
            let (body, refused) = match answer {
                Ok(body) => (Some(body), None),
                Err(RequestError::Response(why)) => (None, Some((control, why.to_string()))),
                // The adapter is gone, which is told by itself.
                Err(RequestError::Closed) => (None, None),
            };
            let answer = StopAnswer { stop, thread, body };
            let _ = sender.send_blocking(SessionNews::Resumed(answer, refused));
        });
    }

    /// The adapter of the session `id` said what threads the running program has, asked
    /// in order to pause it: the first is paused. Adapters stop the others with it, and
    /// say so when the program has stopped.
    pub(crate) fn threads_to_pause_answered(&mut self, id: DebugSessionId, body: Option<&Value>) {
        let mut sessions = self.debug_sessions.iter();
        let running = DebugSessionState::Running;
        let session = sessions.find(|session| session.id == id && session.state == running);
        let Some(session) = session else {
            return;
        };
        let threads = body.and_then(|body| body["threads"].as_array());
        let first = threads.and_then(|threads| threads.first());
        if let Some(thread) = first.and_then(|thread| thread["id"].as_i64()) {
            let arguments = json!({"threadId": thread});
            session.adapter.request("pause", arguments, |_| {});
        }
    }

    /// The adapter of the session `id` answered a request to continue or step: if it
    /// accepted, the program runs again. `refused`, it is still stopped, and the user is told
    /// why; but not of a request that came too late, as the program went on by another or the
    /// session is being stopped.
    pub(crate) fn resumed(
        &mut self,
        id: DebugSessionId,
        answer: &StopAnswer,
        refused: Option<(DebugControl, String)>,
        cx: &mut Context<Self>,
    ) {
        if self.stop_answered(id, answer).is_none() {
            return;
        }
        if answer.body.is_some() {
            let all = json!({"allThreadsContinued": true});
            self.program_continued(id, &all, cx);
        }
        let session = self.debug_sessions.iter().find(|session| session.id == id);
        let session = session.filter(|session| !session.adapter.is_stopping());
        if let (Some(session), Some((control, why))) = (session, refused) {
            let text = format!("{} was refused: {why}", control.label());
            let owner = session.owner_name.clone();
            let told = Notification::new(NotificationLevel::Error, owner, text);
            // Refused again and again, it is there once, and always as the newest.
            NotificationCenter::global(cx).update(cx, |center, cx| {
                let same = |shown: &Notification| {
                    (&shown.source, &shown.text) == (&told.source, &told.text)
                };
                let before = center
                    .shown()
                    .find(|(_, shown)| same(shown))
                    .map(|(id, _)| id);
                if let Some(before) = before {
                    center.dismiss(before, cx);
                }
                center.post(told, cx);
            });
        }
    }
}
