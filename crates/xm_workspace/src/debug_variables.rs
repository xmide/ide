//! The variables of the stopped program, for the frame chosen in the call stack.
//!
//! They are part of the stop (see `debug_stop.rs`), so they are forgotten when the
//! program runs on or the session ends. The adapter is asked for the scopes of the frame
//! when it is chosen, and for what is in a scope or a variable only when it is opened;
//! the first scope is opened by itself, unless the adapter says it is costly to.

use std::collections::HashMap;

use gpui::Context;
use serde_json::{Value, json};
use xm_project::DebugSessionId;

use crate::Workspace;
use crate::debug_sessions::{DebugSession, SessionNews};

/// A group of variables of a frame, as its adapter names it: `Locals`, `Globals`...
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DebugScope {
    pub name: String,
    /// What the adapter is asked for its variables by.
    pub reference: i64,
    /// Whether the adapter says its variables are costly to get.
    pub expensive: bool,
}

/// A variable of the program being debugged, as its adapter shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DebugVariable {
    pub name: String,
    pub value: String,
    /// What the adapter is asked for what is in it by; 0 if nothing is.
    pub reference: i64,
}

/// What is known of the variables of a frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DebugVariables {
    /// The frame they are of, by the adapter's id of it.
    pub frame: Option<i64>,
    /// Empty until the adapter has answered.
    pub scopes: Vec<DebugScope>,
    /// What is in each scope and variable the user opened, by its reference. Empty until
    /// answered.
    pub children: HashMap<i64, Vec<DebugVariable>>,
}

/// The adapter answered a question about the variables of a frame.
pub(crate) struct VariablesAnswer {
    /// Which stop of the session it is about.
    stop: u64,
    frame: i64,
    /// What it says is in; the scopes of the frame if `None`.
    reference: Option<i64>,
    /// What it says. `None` if it refused, or is gone.
    body: Option<Value>,
}

impl Workspace {
    /// The frame chosen in the call stack changed: what was known of the variables is
    /// forgotten, and the adapter is asked for the scopes of that frame.
    pub(crate) fn ask_scopes(&mut self) {
        let mut sessions = self.debug_sessions.iter_mut();
        let Some(session) = sessions.find(|session| session.stop.is_some()) else {
            return;
        };
        let Some((serial, stop)) = session.stop.as_mut() else {
            return;
        };
        let chosen = stop
            .chosen
            .and_then(|(thread, index)| stop.stack(thread)?.get(index));
        let frame = chosen.map(|frame| frame.id);
        stop.variables = DebugVariables {
            frame,
            ..DebugVariables::default()
        };
        let serial = *serial;
        if let Some(frame) = frame {
            ask_variables(session, serial, frame, None);
        }
    }

    /// Opens the scope or variable the adapter knows by `reference`: what is in it is
    /// asked for, to be listed. Closes it if it was open.
    pub fn open_variables(&mut self, reference: i64, cx: &mut Context<Self>) {
        let mut sessions = self.debug_sessions.iter_mut();
        let Some(session) = sessions.find(|session| session.stop.is_some()) else {
            return;
        };
        let Some((serial, stop)) = session.stop.as_mut() else {
            return;
        };
        let Some(frame) = stop.variables.frame else {
            return;
        };
        let serial = *serial;
        if stop.variables.children.remove(&reference).is_none() {
            stop.variables.children.insert(reference, Vec::new());
            ask_variables(session, serial, frame, Some(reference));
        }
        cx.notify();
    }

    /// The adapter of the session `id` said what the scopes of a frame are, or what is in
    /// one of them or in a variable. Nothing, if another frame was chosen since, or what
    /// it is in was closed.
    pub(crate) fn variables_answered(
        &mut self,
        id: DebugSessionId,
        answer: &VariablesAnswer,
        cx: &mut Context<Self>,
    ) {
        let mut sessions = self.debug_sessions.iter_mut();
        let Some(session) = sessions.find(|session| session.id == id) else {
            return;
        };
        let Some((serial, stop)) = session.stop.as_mut() else {
            return;
        };
        let variables = &mut stop.variables;
        if *serial != answer.stop || variables.frame != Some(answer.frame) {
            return;
        }
        let listed = |name: &str| {
            let list = answer.body.as_ref().and_then(|body| body[name].as_array());
            list.into_iter().flatten()
        };
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let reference = |value: &Value| value["variablesReference"].as_i64().unwrap_or_default();
        cx.notify();
        let Some(of) = answer.reference else {
            let scope = |scope: &Value| DebugScope {
                name: text(&scope["name"]),
                reference: reference(scope),
                expensive: scope["expensive"] == true,
            };
            variables.scopes = listed("scopes").map(scope).collect();
            // The first scope is what the user most likely wants to see.
            let first = variables.scopes.first().filter(|scope| !scope.expensive);
            if let Some(first) = first.map(|scope| scope.reference) {
                variables.children.insert(first, Vec::new());
                ask_variables(session, answer.stop, answer.frame, Some(first));
            }
            return;
        };
        if let Some(children) = variables.children.get_mut(&of) {
            let variable = |variable: &Value| DebugVariable {
                name: text(&variable["name"]),
                value: text(&variable["value"]),
                reference: reference(variable),
            };
            *children = listed("variables").map(variable).collect();
        }
    }
}

/// Asks the adapter of `session`, about its stop `stop`, for what is in `reference`, or
/// without one for the scopes of `frame`. The answer comes on a thread of the adapter's.
fn ask_variables(session: &DebugSession, stop: u64, frame: i64, reference: Option<i64>) {
    let sender = session.news.clone();
    let (command, arguments) = match reference {
        Some(reference) => ("variables", json!({"variablesReference": reference})),
        None => ("scopes", json!({"frameId": frame})),
    };
    session.adapter.request(command, arguments, move |answer| {
        let body = answer.ok();
        let answer = VariablesAnswer {
            stop,
            frame,
            reference,
            body,
        };
        let _ = sender.send_blocking(SessionNews::Variables(answer));
    });
}
