//! The example plugin (`examples/counter-plugin`) builds, loads and does what its guide says.

// Tests make the folders they work on, on this disk (see clippy.toml).
#![allow(clippy::disallowed_methods)]

mod common;

use std::sync::{Arc, Mutex};

use xm_plugin_host::{HostHandler, LogLevel, MessageLevel, PluginHost, view};

/// The messages the plugin showed and the texts it gave its count node.
#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<String>>>);

impl HostHandler for Recorder {
    fn log(&mut self, _: &str, _: LogLevel, _: &str) {}

    fn show_message(&mut self, _: &str, _: MessageLevel, message: &str) {
        self.0.lock().unwrap().push(format!("message: {message}"));
    }

    fn update_view(&mut self, _: &str, view_id: &str, patches: Vec<view::Patch>) {
        for patch in patches {
            match patch {
                view::Patch::SetNode(view::Node {
                    id: 2,
                    kind: view::NodeKind::Text(text),
                    ..
                }) => self.0.lock().unwrap().push(format!("{view_id}: {text}")),
                other => panic!("unexpected patch {other:?}"),
            }
        }
    }
}

#[test]
fn the_example_plugin_counts_clicks_and_resets() {
    let recorder = Recorder::default();
    let mut plugin = PluginHost::new()
        .load(&common::example_folder(), Box::new(recorder.clone()))
        .expect("the example plugin loads");
    let manifest = plugin.manifest();
    assert_eq!(manifest.id, "example.counter");
    assert_eq!((manifest.commands.len(), manifest.views.len()), (1, 1));
    assert_eq!(manifest.commands[0].id, "reset");
    assert!(manifest.capabilities.is_empty());
    plugin.activate().unwrap();

    let tree = plugin.render_view("counter").unwrap();
    assert_eq!(tree.nodes.len(), 3);
    assert!(matches!(
        &tree.nodes[1].kind,
        view::NodeKind::Text(text) if text == "Clicked 0 times"
    ));
    assert!(matches!(&tree.nodes[2].kind, view::NodeKind::Button(_)));

    let button = tree.nodes[2].id;
    for _ in 0..2 {
        plugin
            .handle_event("counter", &view::Event::Click(button))
            .unwrap();
    }
    plugin.run_command("reset").unwrap();
    assert_eq!(
        *recorder.0.lock().unwrap(),
        [
            "counter: Clicked 1 time",
            "counter: Clicked 2 times",
            "counter: Clicked 0 times",
            "message: The counter is back to 0.",
        ]
    );
}
