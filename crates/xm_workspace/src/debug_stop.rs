//! Where the program being debugged is stopped.
//!
//! When the adapter of a session says the program stopped (a `stopped` event), the
//! session asks it for the threads and for the stack of the thread that stopped, and
//! keeps what it answers until the adapter says the program runs again (`continued`) or
//! the session ends. The first frame of the stack that is in a file is where the program
//! is: the file is shown with the cursor on that line, which has a mark of its own in the
//! gutter until the program goes on.

use std::path::{Path, PathBuf};

use gpui::{Context, SharedString, Window};
use serde_json::{Value, json};
use xm_editor::{Editor, GutterMarker, MarkerIcon, MarkerLook, MarkerOwner};
use xm_project::DebugSessionId;
use xm_text::{Point, Selection};

use crate::Workspace;
use crate::debug_sessions::{DebugSessionState, SessionNews};

/// The gutter lane of the line the program is stopped on: after the breakpoints'.
pub const STOPPED_LINE_MARKERS: MarkerOwner = MarkerOwner {
    order: 1,
    name: SharedString::new_static("debug-stopped-line"),
};

/// A thread of the program being debugged, as its adapter names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DebugThread {
    pub id: i64,
    pub name: String,
}

/// A frame of a stopped thread's stack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DebugFrame {
    /// The adapter's id of it, while the program is stopped.
    pub id: i64,
    /// What the adapter calls it: usually the function.
    pub name: String,
    /// The file it is in, if it is in one.
    pub file: Option<PathBuf>,
    /// The line, counted from 0.
    pub line: usize,
}

/// A stop of the program being debugged, with what is known about it so far.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DebugStop {
    /// Why, in the adapter's word: `breakpoint`, `step`, `exception`, `pause`...
    pub reason: String,
    /// The thread that stopped, if the adapter says which.
    pub thread: Option<i64>,
    /// Every thread of the program. Empty until the adapter has answered.
    pub threads: Vec<DebugThread>,
    /// The stack of the thread that stopped, innermost first. Empty until answered.
    pub frames: Vec<DebugFrame>,
}

/// The adapter answered a question about a stop.
pub(crate) struct StopAnswer {
    /// Which stop of the session it is about.
    stop: u64,
    /// What it says. `None` if it refused, or is gone.
    body: Option<Value>,
}

impl Workspace {
    /// Where the program being debugged is stopped, if it is.
    pub fn debug_stop(&self) -> Option<&DebugStop> {
        let mut stops = self
            .debug_sessions
            .iter()
            .filter_map(|session| session.stop.as_ref());
        stops.next().map(|(_, stop)| stop)
    }

    /// The adapter of the session `id` says the program stopped (the body of a `stopped`
    /// event): it is asked for the threads, and for the stack of the one that stopped.
    pub(crate) fn program_stopped(
        &mut self,
        id: DebugSessionId,
        body: &Value,
        cx: &mut Context<Self>,
    ) {
        self.clear_stopped_line(cx);
        let mut sessions = self.debug_sessions.iter_mut();
        let Some(session) = sessions.find(|session| session.id == id) else {
            return;
        };
        session.stops += 1;
        let serial = session.stops;
        let stop = DebugStop {
            reason: body["reason"].as_str().unwrap_or_default().to_string(),
            thread: body["threadId"].as_i64(),
            ..DebugStop::default()
        };
        // The answers come on a thread of the adapter's.
        let ask = |command: &str, arguments: Value, news: fn(StopAnswer) -> SessionNews| {
            let sender = session.news.clone();
            session.adapter.request(command, arguments, move |answer| {
                let body = answer.ok();
                let _ = sender.send_blocking(news(StopAnswer { stop: serial, body }));
            });
        };
        ask("threads", Value::Null, SessionNews::Threads);
        if let Some(thread) = stop.thread {
            ask(
                "stackTrace",
                json!({"threadId": thread}),
                SessionNews::Stack,
            );
        }
        session.stop = Some((serial, stop));
        session.state = DebugSessionState::Stopped;
        cx.notify();
    }

    /// The adapter of the session `id` says the program runs again (the body of a
    /// `continued` event). Nothing, if it is about a thread other than the one that
    /// stopped and not about all.
    pub(crate) fn program_continued(
        &mut self,
        id: DebugSessionId,
        body: &Value,
        cx: &mut Context<Self>,
    ) {
        let mut sessions = self.debug_sessions.iter_mut();
        let Some(session) = sessions.find(|session| session.id == id) else {
            return;
        };
        let Some((_, stop)) = &session.stop else {
            return;
        };
        let all = body["allThreadsContinued"] == true;
        let thread = body["threadId"].as_i64();
        if !all && thread.is_some() && stop.thread.is_some() && thread != stop.thread {
            return;
        }
        session.stop = None;
        session.state = DebugSessionState::Running;
        self.clear_stopped_line(cx);
        cx.notify();
    }

    /// The adapter of the session `id` said which threads the program has.
    pub(crate) fn threads_answered(
        &mut self,
        id: DebugSessionId,
        answer: StopAnswer,
        cx: &mut Context<Self>,
    ) {
        let Some(stop) = self.stop_answered(id, &answer) else {
            return;
        };
        let threads = answer
            .body
            .as_ref()
            .and_then(|body| body["threads"].as_array());
        let thread = |thread: &Value| DebugThread {
            id: thread["id"].as_i64().unwrap_or_default(),
            name: thread["name"].as_str().unwrap_or_default().to_string(),
        };
        stop.threads = threads.into_iter().flatten().map(thread).collect();
        cx.notify();
    }

    /// The adapter of the session `id` said what the stack of the stopped thread is: the
    /// place of its first frame that is in a file is shown.
    pub(crate) fn stack_answered(
        &mut self,
        id: DebugSessionId,
        answer: StopAnswer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(stop) = self.stop_answered(id, &answer) else {
            return;
        };
        let frames = answer
            .body
            .as_ref()
            .and_then(|body| body["stackFrames"].as_array());
        let frame = |frame: &Value| {
            let line = frame["line"]
                .as_u64()
                .and_then(|line| usize::try_from(line).ok());
            DebugFrame {
                id: frame["id"].as_i64().unwrap_or_default(),
                name: frame["name"].as_str().unwrap_or_default().to_string(),
                file: frame["source"]["path"].as_str().map(PathBuf::from),
                // The adapter was greeted with lines that start at 1.
                line: line.unwrap_or(1).saturating_sub(1),
            }
        };
        stop.frames = frames.into_iter().flatten().map(frame).collect();
        let mut in_files = stop.frames.iter();
        let place = in_files.find_map(|frame| Some((frame.file.clone()?, frame.line)));
        if let Some((file, line)) = place {
            self.show_stopped_line(&file, line, window, cx);
        }
        cx.notify();
    }

    /// The stop of the session `id` that `answer` is about, if it is where the program
    /// still is.
    fn stop_answered(&mut self, id: DebugSessionId, answer: &StopAnswer) -> Option<&mut DebugStop> {
        let mut sessions = self.debug_sessions.iter_mut();
        let session = sessions.find(|session| session.id == id)?;
        let (serial, stop) = session.stop.as_mut()?;
        (*serial == answer.stop).then_some(stop)
    }

    /// Go to the frame `index` of the stopped thread's stack, counted from the innermost:
    /// its file is shown with the cursor on its line. Nothing, if it is in no file.
    pub fn go_to_frame(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let frame = self.debug_stop().and_then(|stop| stop.frames.get(index));
        let place = frame.and_then(|frame| Some((frame.file.clone()?, frame.line)));
        if let Some((file, line)) = place {
            self.show_line(&file, line, window, cx);
        }
    }

    /// Shows `file` with the cursor on `line`. Whether it could: a file that cannot be
    /// shown as text has no lines.
    fn show_line(
        &mut self,
        file: &Path,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.open_file(file, window, cx);
        let editor = self.pane.read(cx).active_view().cloned();
        let Some(editor) = editor.and_then(|view| view.downcast::<Editor>().ok()) else {
            return false;
        };
        editor.update(cx, |editor, cx| {
            let buffer = editor.buffer();
            let line = line.min(buffer.line_count() - 1);
            if let Ok(offset) = buffer.point_to_offset(Point::new(line, 0)) {
                editor.set_selections(Selection::cursor(offset).into(), cx);
            }
        });
        true
    }

    /// Shows `file` with the cursor on `line`, marked as where the program is stopped.
    fn show_stopped_line(
        &mut self,
        file: &Path,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_stopped_line(cx);
        if !self.show_line(file, line, window, cx) {
            return;
        }
        let Some(document) = self.document_of(file, cx) else {
            return;
        };
        let marker = GutterMarker {
            line,
            look: MarkerLook {
                icon: MarkerIcon::Glyph("▶".into()),
                color: xm_theme::colors(cx).debug_stopped_line,
                tooltip: Some("The program is stopped here".into()),
            },
        };
        document.update(cx, |document, cx| {
            document.set_gutter_markers(STOPPED_LINE_MARKERS, vec![marker], cx);
        });
        self.stopped_line = Some(file.to_path_buf());
    }

    /// Takes away the mark of the line the program was stopped on, if there is one.
    pub(crate) fn clear_stopped_line(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.stopped_line.take() else {
            return;
        };
        if let Some(document) = self.document_of(&file, cx) {
            document.update(cx, |document, cx| {
                document.set_gutter_markers(STOPPED_LINE_MARKERS, Vec::new(), cx);
            });
        }
    }
}
