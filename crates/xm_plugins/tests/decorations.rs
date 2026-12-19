//! The example plugin that decorates text (`examples/marks-plugin`), end to end: the real
//! component on the plugin thread, and a file open in a workspace's editor.

use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use gpui::{Entity, TestAppContext, VisualTestContext};
use xm_actions::{ActionRegistry, Keymap};
use xm_editor::{DecorationOwner, Document, Editor};
use xm_plugin_api::{MANIFEST_FILE, Manifest};
use xm_plugins::Plugins;
use xm_workspace::Workspace;

#[path = "../../xm_plugin_host/tests/common/mod.rs"]
mod common;

/// Lets the plugin thread work until `done`. It is a real thread, so this waits for it.
fn wait_for(
    what: &str,
    cx: &mut TestAppContext,
    mut done: impl FnMut(&mut TestAppContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        // The workspace looks over its open files every moment.
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// What the plugin's set `name` draws on a document: its ranges with their hovers, and
/// its texts after lines.
type Drawn = (Vec<(usize, usize, String)>, Vec<(usize, String)>);

fn drawn(document: &Entity<Document>, name: &str, cx: &mut TestAppContext) -> Drawn {
    let owner = DecorationOwner {
        order: 100,
        name: format!("example.marks:{name}").into(),
    };
    document.read_with(cx, |document, _| {
        let ranges = document.range_decorations(&owner).iter().map(|range| {
            let hover = range.hover.clone().unwrap_or_default().to_string();
            (range.range.start, range.range.end, hover)
        });
        let texts = document.line_texts(&owner).iter();
        let texts = texts.map(|text| (text.line, text.text.to_string()));
        (ranges.collect(), texts.collect())
    })
}

#[gpui::test]
fn the_marks_example_colours_its_words_and_counts_the_words_of_each_line(cx: &mut TestAppContext) {
    // The example as its guide says to build it, installed in a plugins folder.
    let built = common::example_folder_of("marks-plugin");
    let plugins_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-marks");
    let _ = fs::remove_dir_all(&plugins_dir);
    let installed = plugins_dir.join("example.marks");
    let manifest = fs::read_to_string(built.join(MANIFEST_FILE)).unwrap();
    let entry = Manifest::parse(&manifest).unwrap().entry.unwrap();
    fs::create_dir_all(installed.join(&entry).parent().unwrap()).unwrap();
    fs::write(installed.join(MANIFEST_FILE), manifest).unwrap();
    fs::copy(built.join(&entry), installed.join(&entry)).unwrap();

    let project = Path::new(env!("CARGO_TARGET_TMPDIR")).join("xm-plugins-marks-project");
    let _ = fs::remove_dir_all(&project);
    fs::create_dir_all(&project).unwrap();
    let project = project.canonicalize().unwrap();
    fs::write(
        project.join("notes.txt"),
        "TODO write\n\nFIXME now, then TODO\n",
    )
    .unwrap();
    fs::write(project.join("code.rs"), "// TODO nothing here\n").unwrap();

    cx.update(|cx| {
        xm_theme::init(cx);
        let mut registry = ActionRegistry::new();
        xm_editor::register_actions(&mut registry).unwrap();
        xm_plugins::register_actions(&mut registry).unwrap();
        let keymap = xm_editor::bind_default_keys(Keymap::new());
        keymap.install(&registry, cx).unwrap();
        cx.set_global(registry);
        cx.set_global(keymap);
        xm_plugins::init_in(Some(plugins_dir.clone()), cx);
    });
    wait_for("the plugin", cx, |cx| {
        cx.update(|cx| cx.global::<Plugins>().active().len() == 1)
    });

    let (workspace, cx) = cx.add_window_view(Workspace::new);
    let open = |file: &str, cx: &mut VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(project.join(file), window, cx);
        });
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let view = workspace.pane().read(cx).active_view().cloned();
            let editor = view.and_then(|view| view.downcast::<Editor>().ok());
            editor
                .expect("the file is open as text")
                .read(cx)
                .document()
                .clone()
        })
    };
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_folder(&project, window, cx).unwrap();
    });
    let code = open("code.rs", cx);
    let notes = open("notes.txt", cx);

    // Both sets arrive, each under its name: the marks with what they say, and a count
    // after every line that has words.
    wait_for("the decorations", cx, |cx| {
        !drawn(&notes, "words", cx).1.is_empty() && !drawn(&notes, "marks", cx).0.is_empty()
    });
    let (to_do, fix) = ("Something left to do", "Something to fix");
    let mark = |start: usize, end: usize, hover: &str| (start, end, hover.to_owned());
    assert_eq!(
        drawn(&notes, "marks", cx).0,
        [mark(0, 4, to_do), mark(12, 17, fix), mark(28, 32, to_do)]
    );
    let count = |line: usize, text: &str| (line, text.to_owned());
    assert_eq!(
        drawn(&notes, "words", cx).1,
        [count(0, "2 words"), count(2, "4 words")]
    );
    assert_eq!(drawn(&notes, "marks", cx).1, []);

    // An edit: the plugin is given the new text and its answer replaces both sets.
    notes.update(cx, |document, cx| {
        document.replace(&[(0..4, "FIXME"), (10..10, " it all down")], cx)
    });
    wait_for("the new decorations", cx, |cx| {
        drawn(&notes, "words", cx).1.first() == Some(&count(0, "5 words"))
    });
    assert_eq!(
        drawn(&notes, "marks", cx).0,
        [mark(0, 5, fix), mark(25, 30, fix), mark(41, 45, to_do)]
    );

    // A file that is not one of the plugin's is left alone.
    assert_eq!(drawn(&code, "marks", cx), (vec![], vec![]));
    assert_eq!(drawn(&code, "words", cx), (vec![], vec![]));
}
