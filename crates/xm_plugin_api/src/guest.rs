//! The guest side: what a plugin crate uses to implement the `plugin` world of `wit/`.
//!
//! A plugin is a `cdylib` crate built for `wasm32-wasip2`. It implements [`Plugin`] on a type
//! and exports it once with [`export_plugin!`](crate::export_plugin):
//!
//! ```ignore
//! use xm_plugin_api::guest::{
//!     self, MessageLevel, Plugin, decorations, editor, process, tests, view,
//! };
//!
//! struct Hello;
//!
//! impl Plugin for Hello {
//!     fn activate() {}
//!
//!     fn run_command(id: String) -> Result<(), String> {
//!         guest::show_message(MessageLevel::Info, &format!("ran {id}"));
//!         Ok(())
//!     }
//!
//!     fn render_view(_view_id: String) -> view::Tree {
//!         let text = view::NodeKind::Text("Hello".into());
//!         view::Tree { root: 1, nodes: vec![view::Node { id: 1, kind: text, children: vec![] }] }
//!     }
//!
//!     fn handle_event(_view_id: String, _event: view::Event) {}
//!
//!     fn open_editor(_editor_id: String, _: editor::InstanceId, path: String) -> view::Tree {
//!         let text = view::NodeKind::Text(path);
//!         view::Tree { root: 1, nodes: vec![view::Node { id: 1, kind: text, children: vec![] }] }
//!     }
//!
//!     fn handle_editor_event(_: editor::InstanceId, _event: view::Event) {}
//!
//!     fn handle_editor_text(_: editor::InstanceId, _version: u64, _text: String) {}
//!
//!     fn handle_editor_request(_: editor::InstanceId, _: editor::Request) -> Result<(), String> {
//!         Ok(())
//!     }
//!
//!     fn handle_editor_moved(_: editor::InstanceId, _path: String) {}
//!
//!     fn restore_tab(_: editor::InstanceId, _state: String) -> Result<Tree, String> {
//!         Err("this plugin has no tabs to restore".into())
//!     }
//!
//!     fn close_editor(_: editor::InstanceId) {}
//!
//!     fn handle_document_opened(_: decorations::DocumentId, _path: String, _: Option<String>) {}
//!
//!     fn handle_document_text(_: decorations::DocumentId, _version: u64, _text: String) {}
//!
//!     fn handle_document_visible(_: decorations::DocumentId, _first: u32, _last: u32) {}
//!
//!     fn handle_document_action(_: decorations::DocumentId, _action: String) {}
//!
//!     fn handle_document_closed(_: decorations::DocumentId) {}
//!
//!     fn discover_tests(_root: String, _project: String) {}
//!
//!     fn run_tests(run: tests::RunId, _root: String, _tests: Vec<String>) {
//!         tests::finish(run);
//!     }
//!
//!     fn debug_test(run: tests::RunId, _root: String, _test: String) {
//!         tests::finish(run);
//!     }
//!
//!     fn cancel_test_run(_: tests::RunId) {}
//!
//!     fn discover_run_configurations(_root: String, _project: String) {}
//!
//!     fn handle_notification_closed(_: guest::NotificationId, _action: Option<u32>) {}
//!
//!     fn handle_process_output(_: process::ProcessId, _: process::OutputStream, _: Vec<u8>) {}
//!
//!     fn handle_process_exit(_: process::ProcessId, _exit_code: Option<i32>) {}
//! }
//!
//! xm_plugin_api::export_plugin!(Hello);
//! ```

// Generated code: not ours to lint, and its exports need `unsafe`.
#[doc(hidden)]
#[allow(unsafe_code, clippy::all)]
pub mod bindings {
    wit_bindgen::generate!({
        world: "plugin",
        path: "wit",
        pub_export_macro: true,
        export_macro_name: "export_plugin",
        default_bindings_module: "xm_plugin_api::guest::bindings",
    });
}

/// What a plugin implements: the exports of the `plugin` world.
pub use bindings::Guest as Plugin;
/// The functions the IDE gives to every plugin: the `host` interface.
pub use bindings::xmide::plugin::host::{
    LogLevel, MessageLevel, NotificationId, close_progress, log, set_view_badge, show_message,
    show_notification, show_progress, update_progress, update_view,
};

/// The types of a view's UI tree, its patches and its events: the `view` interface.
pub mod view {
    pub use super::bindings::xmide::plugin::view::{
        CanvasSize, Event, FilterRequest, Image, InputChange, LinkClick, Modifiers, Node, NodeId,
        NodeKind, Patch, PointerAction, PointerButton, PointerEvent, RowPage, RowRange,
        SortRequest, Table, TableColumn, TableSort, TextInput, Tree,
    };
}

/// Custom editors, the plugin's views that open files in tabs: the `editor` interface.
pub mod editor {
    pub use super::bindings::xmide::plugin::editor::{
        InstanceId, Request, TextEdit, edit_text, read_file, set_modified, update, write_file,
    };
}

/// View tabs, the tabs a plugin opens itself: the `tab` interface. A view tab is then one of
/// the plugin's open editors, without a file.
pub mod tab {
    pub use super::bindings::xmide::plugin::tab::{close, focus, open, set_state, set_title};
}

/// What a canvas node of a view shows: the `drawing` interface.
pub mod drawing {
    pub use super::bindings::xmide::plugin::drawing::{
        Canvas, Circle, Color, Command, CubicCurve, Line, Path, PathStep, Point, QuadraticCurve,
        Rectangle, Stroke, Text, TextAlign,
    };
}

/// Decorations on the text of the files the plugin decorates: the `decorations` interface.
pub mod decorations {
    pub use super::bindings::xmide::plugin::decorations::{
        Color, DecorationSet, DocumentId, GutterMarker, InlineText, LineText, MarkerIcon,
        RangeDecoration, RangeStyle, ThemeColor, clear, set,
    };
}

/// The tests of the projects the plugin finds tests in, and their runs: the `tests`
/// interface.
pub mod tests {
    pub use super::bindings::xmide::plugin::tests::{
        RunId, TestItem, TestResult, TestState, debug, finish, output, report, set_items,
    };
}

/// What can be run in the projects the plugin finds run configurations in: the `run`
/// interface.
pub mod run {
    pub use super::bindings::xmide::plugin::run::{
        BuildStep, DebugRequest, RunConfiguration, RunDebug, set_configurations,
    };
}

/// The files of the projects the IDE asked the plugin about, to list and read: the `files`
/// interface.
pub mod files {
    pub use super::bindings::xmide::plugin::files::{FileInfo, list_files, read_file};
}

/// Sidecars, the processes the IDE runs for a plugin: the `process` interface. Needs the
/// `process` capability.
pub mod process {
    pub use super::bindings::xmide::plugin::process::{
        OutputStream, ProcessId, SpawnOptions, close_stdin, kill, spawn, spawn_background,
        write_stdin,
    };
}
