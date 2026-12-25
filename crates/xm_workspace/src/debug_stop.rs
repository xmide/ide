//! Where the program being debugged is stopped.
//!
//! When the adapter of a session says the program stopped (a `stopped` event), the
//! session asks it for the threads and for the stack of the thread that stopped, and
//! keeps what it answers until the adapter says the program runs again (`continued`) or
//! the session ends. The first frame of the stack that is in a file is where the program
//! is: the file is shown with the cursor on that line, which has a mark of its own in the
//! gutter until the program goes on.
//!
//! With several sessions, what is shown is the stop of the selected one (see
//! `debug_sessions.rs`), which a session becomes when its program stops.
//!
//! The user can look elsewhere in the stopped program: the stack of another thread is
//! asked for when the thread is opened, and going to a frame makes it the chosen one,
//! whose line has a mark too when it is not the line the program is stopped on.

use std::path::{Path, PathBuf};

use gpui::{Context, SharedString, Window};
use serde_json::{Value, json};
use xm_editor::{GutterMarker, MarkerIcon, MarkerLane, MarkerLook, MarkerOwner};
use xm_project::DebugSessionId;
use xm_text::{Point, Selection};
use xm_theme::Color;

use crate::debug_sessions::{DebugSession, DebugSessionState, SessionNews};
use crate::debug_variables::DebugVariables;
use crate::{DebugPanel, Workspace};

/// The mark of the line the program is stopped on: in the breakpoints' lane, over them.
pub const STOPPED_LINE_MARKERS: MarkerOwner = MarkerOwner {
    order: 1,
    lane: MarkerLane::First,
    name: SharedString::new_static("debug-stopped-line"),
};

/// The mark of the line of the frame the user chose to look at: in the same lane.
pub const CHOSEN_FRAME_MARKERS: MarkerOwner = MarkerOwner {
    order: 2,
    lane: MarkerLane::First,
    name: SharedString::new_static("debug-chosen-frame"),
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
    /// The stacks of the other threads the user opened, by thread. Empty until answered.
    pub stacks: Vec<(i64, Vec<DebugFrame>)>,
    /// The frame the user went to last: its thread, and which of its frames.
    pub chosen: Option<(i64, usize)>,
    /// The variables of that frame: see `debug_variables.rs`.
    pub variables: DebugVariables,
}

impl DebugStop {
    /// The stack of `thread`, if it is known.
    pub fn stack(&self, thread: i64) -> Option<&[DebugFrame]> {
        if self.thread == Some(thread) {
            return Some(&self.frames);
        }
        let mut stacks = self.stacks.iter();
        let stack = stacks.find(|(of, _)| *of == thread);
        stack.map(|(_, frames)| frames.as_slice())
    }
}

/// The adapter answered a question about a stop.
pub(crate) struct StopAnswer {
    /// Which stop of the session it is about.
    pub(crate) stop: u64,
    /// The thread it is about, if it is about one.
    pub(crate) thread: Option<i64>,
    /// What it says. `None` if it refused, or is gone.
    pub(crate) body: Option<Value>,
}

impl Workspace {
    /// Where the program of the selected debug session is stopped, if it is.
    pub fn debug_stop(&self) -> Option<&DebugStop> {
        let stop = self.selected_session()?.stop.as_ref();
        stop.map(|(_, stop)| stop)
    }

    /// The selected session is another, or over: the marks of the stop that was shown
    /// go, and where the program of the session selected now is stopped, if it is, is
    /// shown as when it stopped, on the frame that was chosen.
    pub(crate) fn show_selected_stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_stopped_line(cx);
        self.clear_chosen_frame_line(cx);
        let Some(stop) = self.debug_stop() else {
            return;
        };
        let mut in_files = stop.frames.iter();
        let top = in_files.find_map(|frame| Some((frame.file.clone()?, frame.line)));
        let chosen = stop.chosen;
        if let Some((file, line)) = top {
            self.show_stopped_line(&file, line, window, cx);
        }
        if let Some((thread, index)) = chosen {
            self.go_to_frame(thread, index, window, cx);
        }
    }

    /// The adapter of the session `id` says the program stopped (the body of a `stopped`
    /// event): it is asked for the threads, and for the stack of the one that stopped.
    /// It is the selected session from now on.
    pub(crate) fn program_stopped(
        &mut self,
        id: DebugSessionId,
        body: &Value,
        cx: &mut Context<Self>,
    ) {
        if !self.debug_sessions.iter().any(|session| session.id == id) {
            return;
        }
        self.selected_debug_session = Some(id);
        self.clear_stopped_line(cx);
        self.clear_chosen_frame_line(cx);
        let Some(session) = self.selected_session_mut() else {
            return;
        };
        session.stops += 1;
        let serial = session.stops;
        let stop = DebugStop {
            reason: body["reason"].as_str().unwrap_or_default().to_string(),
            thread: body["threadId"].as_i64(),
            ..DebugStop::default()
        };
        ask_about_stop(session, serial, None);
        if let Some(thread) = stop.thread {
            ask_about_stop(session, serial, Some(thread));
        }
        session.stop = Some((serial, stop));
        session.state = DebugSessionState::Stopped;
        // Not after each step: the user may have gone to another panel meanwhile.
        if body["reason"] != "step" {
            self.reveal_side_panel(&DebugPanel::ID.into(), cx);
        }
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
        // The marks are of the selected session's stop.
        if self.selected_debug_session == Some(id) {
            self.clear_stopped_line(cx);
            self.clear_chosen_frame_line(cx);
        }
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

    /// The adapter of the session `id` said what the stack of a thread is. If it is the
    /// one that stopped, the place of its first frame that is in a file is shown, unless
    /// another session was selected since: then it is shown when this one is selected.
    pub(crate) fn stack_answered(
        &mut self,
        id: DebugSessionId,
        answer: StopAnswer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected = self.selected_debug_session == Some(id);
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
        let frames: Vec<DebugFrame> = frames.into_iter().flatten().map(frame).collect();
        cx.notify();
        if answer.thread != stop.thread {
            // Of a thread the user opened, if it is still open.
            let mut stacks = stop.stacks.iter_mut();
            if let Some((_, stack)) = stacks.find(|(thread, _)| Some(*thread) == answer.thread) {
                *stack = frames;
            }
            return;
        }
        stop.frames = frames;
        let mut in_files = stop.frames.iter().enumerate();
        let place = in_files.find_map(|(index, frame)| Some((index, frame.file.clone()?)));
        if let Some((index, file)) = place {
            let line = stop.frames[index].line;
            stop.chosen = stop.thread.map(|thread| (thread, index));
            if selected {
                self.show_stopped_line(&file, line, window, cx);
                self.ask_scopes();
            }
        }
    }

    /// The stop of the session `id` that `answer` is about, if it is where the program
    /// still is.
    pub(crate) fn stop_answered(
        &mut self,
        id: DebugSessionId,
        answer: &StopAnswer,
    ) -> Option<&mut DebugStop> {
        let mut sessions = self.debug_sessions.iter_mut();
        let session = sessions.find(|session| session.id == id)?;
        let (serial, stop) = session.stop.as_mut()?;
        (*serial == answer.stop).then_some(stop)
    }

    /// Opens the thread `thread` of the stopped program: its stack is asked for, to be
    /// listed. Closes it if it was open. Nothing for the thread that stopped, whose stack
    /// is always known.
    pub fn open_thread(&mut self, thread: i64, cx: &mut Context<Self>) {
        let Some(session) = self.selected_session_mut() else {
            return;
        };
        let Some((serial, stop)) = session.stop.as_mut() else {
            return;
        };
        if stop.thread == Some(thread) {
            return;
        }
        let serial = *serial;
        let open = stop.stacks.iter().position(|(of, _)| *of == thread);
        match open {
            Some(open) => drop(stop.stacks.remove(open)),
            None => {
                stop.stacks.push((thread, Vec::new()));
                ask_about_stop(session, serial, Some(thread));
            }
        }
        cx.notify();
    }

    /// Go to the frame `index` of the stack of `thread`, counted from the innermost: its
    /// file is shown with the cursor on its line, which is marked unless it is the line
    /// the program is stopped on. Nothing, if the frame is in no file.
    pub fn go_to_frame(
        &mut self,
        thread: i64,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stack = self.debug_stop().and_then(|stop| stop.stack(thread));
        let frame = stack.and_then(|stack| stack.get(index));
        let place = frame.and_then(|frame| Some((frame.file.clone()?, frame.line)));
        let Some((file, line)) = place else {
            return;
        };
        self.clear_chosen_frame_line(cx);
        let selected = self.selected_session_mut();
        let stop = selected.and_then(|session| session.stop.as_mut());
        // The frame the stopped line's mark is for.
        let mut top = None;
        if let Some((_, stop)) = stop {
            stop.chosen = Some((thread, index));
            let in_file = stop.frames.iter().position(|frame| frame.file.is_some());
            top = in_file.filter(|_| stop.thread == Some(thread));
        }
        self.ask_scopes();
        self.hide_value(cx);
        cx.notify();
        if !self.show_line(&file, line, window, cx) || top == Some(index) {
            return;
        }
        let Some(document) = self.document_of(&file, cx) else {
            return;
        };
        let marker = GutterMarker {
            line,
            look: MarkerLook {
                icon: MarkerIcon::ArrowOutline,
                color: Color::DebugChosenFrameLine,
                tooltip: Some("The chosen frame of the call stack is here".into()),
                line_background: Some(Color::DebugChosenFrameLineBackground),
            },
        };
        document.update(cx, |document, cx| {
            document.set_gutter_markers(CHOSEN_FRAME_MARKERS, vec![marker], cx);
        });
        self.chosen_frame_line = Some(file);
    }

    /// Takes away the mark of the chosen frame's line, if there is one.
    pub(crate) fn clear_chosen_frame_line(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.chosen_frame_line.take() else {
            return;
        };
        if let Some(document) = self.document_of(&file, cx) {
            document.update(cx, |document, cx| {
                document.set_gutter_markers(CHOSEN_FRAME_MARKERS, Vec::new(), cx);
            });
        }
    }

    /// Shows `file` with the cursor on `line`. Whether it is shown now: a file that
    /// cannot be shown as text has no lines, and one that is being read gets the cursor
    /// there once it is shown.
    pub(crate) fn show_line(
        &mut self,
        file: &Path,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.open_file(file, window, cx);
        self.in_active_editor(cx, move |_, editor, cx| {
            editor.update(cx, |editor, cx| {
                let buffer = editor.buffer();
                let line = line.min(buffer.line_count() - 1);
                if let Ok(offset) = buffer.point_to_offset(Point::new(line, 0)) {
                    editor.jump_to(Selection::cursor(offset), cx);
                }
            });
        })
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
                icon: MarkerIcon::Arrow,
                color: Color::DebugStoppedLine,
                tooltip: Some("The program is stopped here".into()),
                line_background: Some(Color::DebugStoppedLineBackground),
            },
        };
        document.update(cx, |document, cx| {
            document.set_gutter_markers(STOPPED_LINE_MARKERS, vec![marker], cx);
        });
        self.stopped_line = Some(file.to_path_buf());
    }

    /// Takes away the mark of the line the program was stopped on, if there is one.
    pub(crate) fn clear_stopped_line(&mut self, cx: &mut Context<Self>) {
        self.hide_value(cx);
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

/// Asks the adapter of `session` about its stop `stop`: for the stack of `thread`, or
/// without one for the threads. The answer comes on a thread of the adapter's.
fn ask_about_stop(session: &DebugSession, stop: u64, thread: Option<i64>) {
    let sender = session.news.clone();
    let (command, arguments) = match thread {
        Some(thread) => ("stackTrace", json!({"threadId": thread})),
        None => ("threads", Value::Null),
    };
    session.adapter.request(command, arguments, move |answer| {
        let body = answer.ok();
        let answer = StopAnswer { stop, thread, body };
        let news = match thread {
            Some(_) => SessionNews::Stack(answer),
            None => SessionNews::Threads(answer),
        };
        let _ = sender.send_blocking(news);
    });
}
