//! An example xmide plugin: a side panel that counts the clicks on its button, and a command
//! that sets the count back to zero.

use std::sync::atomic::{AtomicU32, Ordering};

use xm_plugin_api::guest::{
    self, LogLevel, MessageLevel, Plugin, decorations, editor, process, tests,
    view::{Event, Node, NodeId, NodeKind, Patch, Tree},
};

/// The view's id in the manifest.
const VIEW: &str = "counter";

// The nodes of the view. An id stays with its node for as long as the view lives.
const ROOT: NodeId = 1;
const COUNT: NodeId = 2;
const BUTTON: NodeId = 3;

/// The plugin's state lives in statics: the component stays loaded between calls.
static CLICKS: AtomicU32 = AtomicU32::new(0);

/// The text node that shows the count.
fn count_node() -> Node {
    let text = match CLICKS.load(Ordering::Relaxed) {
        1 => "Clicked 1 time".to_owned(),
        clicks => format!("Clicked {clicks} times"),
    };
    Node {
        id: COUNT,
        kind: NodeKind::Text(text),
        children: Vec::new(),
    }
}

/// Redraws the count. Nothing happens if the view is not on screen.
fn show_count() {
    guest::update_view(VIEW, &[Patch::SetNode(count_node())]);
}

struct Counter;

impl Plugin for Counter {
    fn activate() {
        guest::log(LogLevel::Info, "counter plugin activated");
    }

    fn run_command(id: String) -> Result<(), String> {
        match id.as_str() {
            "reset" => {
                CLICKS.store(0, Ordering::Relaxed);
                show_count();
                guest::show_message(MessageLevel::Info, "The counter is back to 0.");
                Ok(())
            }
            _ => Err(format!("unknown command: {id}")),
        }
    }

    fn render_view(_view_id: String) -> Tree {
        let button = Node {
            id: BUTTON,
            kind: NodeKind::Button("Click me".into()),
            children: Vec::new(),
        };
        let root = Node {
            id: ROOT,
            kind: NodeKind::Column,
            children: vec![COUNT, BUTTON],
        };
        Tree {
            root: ROOT,
            nodes: vec![root, count_node(), button],
        }
    }

    fn handle_event(_view_id: String, event: Event) {
        if let Event::Click(BUTTON) = event {
            CLICKS.fetch_add(1, Ordering::Relaxed);
            show_count();
        }
    }

    // This plugin has no custom editor: `open_editor` is never called.
    fn open_editor(_editor_id: String, _: editor::InstanceId, _path: String) -> Tree {
        Tree {
            root: COUNT,
            nodes: vec![count_node()],
        }
    }

    fn handle_editor_event(_: editor::InstanceId, _event: Event) {}

    fn handle_editor_text(_: editor::InstanceId, _version: u64, _text: String) {}

    fn handle_editor_request(_: editor::InstanceId, _: editor::Request) -> Result<(), String> {
        Ok(())
    }

    fn handle_editor_moved(_: editor::InstanceId, _path: String) {}

    // This plugin opens no view tabs.
    fn restore_tab(_: editor::InstanceId, _state: String) -> Result<Tree, String> {
        Err("the counter has no tabs to restore".into())
    }

    fn close_editor(_: editor::InstanceId) {}

    // This plugin decorates no files.
    fn handle_document_opened(_: decorations::DocumentId, _path: String, _: Option<String>) {}

    fn handle_document_text(_: decorations::DocumentId, _version: u64, _text: String) {}

    fn handle_document_visible(_: decorations::DocumentId, _first: u32, _last: u32) {}

    fn handle_document_action(_: decorations::DocumentId, _action: String) {}

    fn handle_document_closed(_: decorations::DocumentId) {}

    // This plugin finds no tests.
    fn discover_tests(_root: String, _project: String) {}

    fn run_tests(run: tests::RunId, _root: String, _tests: Vec<String>) {
        tests::finish(run);
    }

    fn debug_test(run: tests::RunId, _root: String, _test: String) {
        tests::finish(run);
    }

    fn cancel_test_run(_: tests::RunId) {}

    // This plugin finds nothing to run.
    fn discover_run_configurations(_root: String, _project: String) {}

    // This plugin shows no notification with buttons.
    fn handle_notification_closed(_: guest::NotificationId, _action: Option<u32>) {}

    // This plugin starts no process.
    fn handle_process_output(_: process::ProcessId, _: process::OutputStream, _: Vec<u8>) {}

    fn handle_process_exit(_: process::ProcessId, _exit_code: Option<i32>) {}
}

xm_plugin_api::export_plugin!(Counter);
