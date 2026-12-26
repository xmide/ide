//! Starts the plugin runtime on a folder of plugins and follows its events.

// Tests make the folders they work on, on this disk (see clippy.toml).
#![allow(clippy::disallowed_methods)]

mod common;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use common::{WASM, fixture_folder};
use xm_plugin_api::MANIFEST_FILE;
use xm_plugin_host::language_servers::CommandOutcome;
use xm_plugin_host::{
    EditorRequest, FIRST_TAB_INSTANCE, PluginEvent, PluginRuntime, discover, drawing,
    profiling::Measure,
    run::RunConfiguration,
    scm::{
        FileState, HistoryQuery, NameKind, RepositoryChanges, RepositoryKind, SetEvent, SetSwitch,
    },
    suggestions::{SuggestionOutcome, SuggestionRequest},
    tests::TestState,
    view,
};

/// Installs the fixture plugin as `name`, with its id replaced when `id` is given and without
/// its component when `with_component` is false.
fn install(plugins_dir: &Path, name: &str, id: Option<&str>, with_component: bool) -> PathBuf {
    let folder = plugins_dir.join(name);
    fs::create_dir_all(&folder).unwrap();
    let manifest = fs::read_to_string(fixture_folder().join(MANIFEST_FILE)).unwrap();
    let manifest = manifest.replacen("xmide.hello", id.unwrap_or("xmide.hello"), 1);
    fs::write(folder.join(MANIFEST_FILE), manifest).unwrap();
    if with_component {
        fs::copy(fixture_folder().join(WASM), folder.join(WASM)).unwrap();
    }
    folder
}

/// What the fixture plugin records at once.
fn deal() -> RunConfiguration {
    RunConfiguration {
        id: "deal".into(),
        label: "Deal the cards".into(),
        program: "deal".into(),
        args: Vec::new(),
        cwd: None,
        env: Vec::new(),
        debug: None,
    }
}

/// The next event, with the name of the thread that reported it.
fn next(events: &mpsc::Receiver<(PluginEvent, String)>) -> PluginEvent {
    let (event, thread) = events
        .recv_timeout(Duration::from_secs(120))
        .expect("the plugin thread reports an event");
    assert_eq!(thread, "xm-plugins", "{event:?}");
    event
}

#[test]
fn plugins_are_activated_and_called_on_their_own_thread() {
    let plugins_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("runtime-plugins");
    let _ = fs::remove_dir_all(&plugins_dir);
    let hello = install(&plugins_dir, "a-hello", None, true);
    let broken = install(&plugins_dir, "b-broken", Some("xmide.broken"), false);
    let twin_1 = install(&plugins_dir, "c-twin", Some("xmide.twin"), true);
    let twin_2 = install(&plugins_dir, "d-twin", Some("xmide.twin"), true);
    fs::create_dir_all(plugins_dir.join("not-a-plugin")).unwrap();
    let installed = [&hello, &broken, &twin_1, &twin_2].map(|folder| folder.as_path());
    assert_eq!(discover(&plugins_dir), installed);
    assert!(discover(&plugins_dir.join("missing")).is_empty());

    let (sender, events) = mpsc::channel();
    let runtime = PluginRuntime::start(plugins_dir, move |event| {
        let thread = thread::current().name().unwrap_or_default().to_owned();
        sender.send((event, thread)).unwrap();
    })
    .unwrap();

    // Startup: every folder ends as activated or as a problem, and the others still load.
    let mut activated = Vec::new();
    let mut problems = Vec::new();
    let mut logs = Vec::new();
    loop {
        match next(&events) {
            PluginEvent::Activated {
                manifest, folder, ..
            } => activated.push((manifest.id, folder)),
            PluginEvent::Problem { folder, error } => problems.push((folder, error)),
            PluginEvent::Log { message, .. } => logs.push(message),
            PluginEvent::Ready => break,
            other => panic!("unexpected event {other:?}"),
        }
    }
    assert_eq!(activated, [("xmide.hello".to_owned(), hello)]);
    assert_eq!(logs, ["hello plugin activated"]);
    assert_eq!(problems.len(), 3, "{problems:?}");
    assert_eq!(problems[0].0, broken);
    assert!(problems[0].1.contains(WASM), "{}", problems[0].1);
    for (problem, twin) in problems[1..].iter().zip([&twin_1, &twin_2]) {
        assert_eq!(&problem.0, twin);
        for named in [&twin_1, &twin_2] {
            assert!(
                problem.1.contains(&named.display().to_string()),
                "{}",
                problem.1
            );
        }
    }

    // A command: what the plugin asks of the host and the result both come back as events.
    runtime.run_command("xmide.hello", "say-hello");
    assert!(matches!(
        next(&events),
        PluginEvent::Message { plugin_id, message, .. }
            if plugin_id == "xmide.hello" && message == "Hello from a plugin"
    ));
    assert!(matches!(
        next(&events),
        PluginEvent::CommandFinished { command_id, result: Ok(()), .. } if command_id == "say-hello"
    ));

    runtime.run_command("xmide.hello", "no-such-command");
    assert!(matches!(
        next(&events),
        PluginEvent::CommandFinished { result: Err(message), .. }
            if message.contains("unknown command")
    ));

    // A command of its language server: what the IDE is to do next comes back with the
    // token it was given with, and so does what the plugin says is wrong.
    let give = |token, command| {
        runtime.run_server_command("xmide.hello", token, "cards-ls", "/cards", command, "[7]");
        match next(&events) {
            PluginEvent::ServerCommandFinished {
                plugin_id,
                token: of,
                result,
            } if plugin_id == "xmide.hello" && of == token => result,
            other => panic!("{other:?}"),
        }
    };
    let given = ["cards-ls", "/cards", "[7]"].map(str::to_owned).to_vec();
    assert!(matches!(give(1, "cards.run"), Ok(CommandOutcome::RunTests(tests)) if tests == given));
    assert!(matches!(give(2, "cards.debug"), Ok(CommandOutcome::DebugTest(test)) if test == "[7]"));
    assert!(matches!(give(3, "cards.start"), Ok(CommandOutcome::Run(id)) if id == "[7]"));
    assert!(matches!(give(4, "cards.debug-start"), Ok(CommandOutcome::Debug(id)) if id == "[7]"));
    assert!(matches!(
        give(5, "cards.uses"),
        Ok(CommandOutcome::ShowLocations(places)) if places.title == "uses" && places.places == "[7]"
    ));
    assert!(matches!(give(6, "cards.nothing"), Ok(CommandOutcome::Done)));
    assert!(matches!(
        give(7, "cards.other"),
        Err(message) if message.contains("cards-ls has no command cards.other")
    ));

    // A view: the tree comes back as an event, and so do the patches an event causes.
    runtime.render_view("xmide.hello", "greeter");
    match next(&events) {
        PluginEvent::ViewRendered {
            plugin_id,
            view_id,
            result: Ok(tree),
        } => {
            assert_eq!(
                (plugin_id.as_str(), view_id.as_str()),
                ("xmide.hello", "greeter")
            );
            assert_eq!(tree.nodes.len(), 4);
        }
        other => panic!("expected the rendered view, got {other:?}"),
    }
    let typed = view::Event::InputChanged(view::InputChange {
        node: 2,
        value: "Ada".into(),
    });
    runtime.send_event("xmide.hello", "greeter", typed);
    runtime.send_event("xmide.hello", "greeter", view::Event::Click(3));
    match next(&events) {
        PluginEvent::ViewUpdate {
            plugin_id,
            view_id,
            patches,
        } => {
            assert_eq!(
                (plugin_id.as_str(), view_id.as_str()),
                ("xmide.hello", "greeter")
            );
            assert!(matches!(
                &patches[..],
                [view::Patch::SetNode(view::Node { id: 4, kind: view::NodeKind::Text(text), .. })]
                    if text == "Hello, Ada"
            ));
        }
        other => panic!("expected a view update, got {other:?}"),
    }
    runtime.send_event("xmide.hello", "nope", view::Event::Click(3));
    assert!(matches!(
        next(&events),
        PluginEvent::ViewEventFailed { view_id, error, .. }
            if view_id == "nope" && error.contains("declares no view nope")
    ));
    runtime.render_view("xmide.twin", "greeter");
    assert!(matches!(
        next(&events),
        PluginEvent::ViewRendered { result: Err(message), .. } if message.contains("not running")
    ));

    // An editor: opened as an instance, which the tree, the patches and the close are for.
    let card = Path::new(env!("CARGO_TARGET_TMPDIR")).join("card-runtime.greeting");
    fs::write(&card, "Happy birthday").unwrap();
    runtime.open_editor("xmide.hello", "greeting-card", 5, card.clone());
    assert!(matches!(
        next(&events),
        PluginEvent::EditorOpened { plugin_id, instance: 5, result: Ok(tree) }
            if plugin_id == "xmide.hello" && tree.nodes.len() == 4
    ));
    runtime.send_editor_event("xmide.hello", 5, view::Event::Click(2));
    assert!(matches!(
        next(&events),
        PluginEvent::EditorUpdate { instance: 5, patches, .. } if matches!(
            &patches[..],
            [view::Patch::SetNode(view::Node { kind: view::NodeKind::Text(text), .. })]
                if text == "Signed 1 times"
        )
    ));
    // The signature is an unsaved change, which the editor is asked to save: answered under
    // the number the request was given.
    assert!(matches!(
        next(&events),
        PluginEvent::EditorModified { plugin_id, instance: 5, modified: true }
            if plugin_id == "xmide.hello"
    ));
    runtime.send_editor_request("xmide.hello", 5, 41, EditorRequest::Save);
    assert!(matches!(
        next(&events),
        PluginEvent::EditorRequestAnswered {
            instance: 5,
            id: 41,
            result: Ok(()),
            ..
        }
    ));
    runtime.send_editor_request("xmide.hello", 99, 42, EditorRequest::Undo);
    assert!(matches!(
        next(&events),
        PluginEvent::EditorRequestAnswered { instance: 99, id: 42, result: Err(error), .. }
            if error == "no card 99 is open"
    ));
    runtime.send_editor_request("xmide.twin", 7, 43, EditorRequest::Save);
    assert!(matches!(
        next(&events),
        PluginEvent::EditorRequestAnswered { id: 43, result: Err(error), .. }
            if error.contains("not running")
    ));
    // A renamed file: the plugin is told where it is.
    runtime.move_editor("xmide.hello", 5, PathBuf::from("/work/wishes.greeting"));
    assert!(matches!(
        next(&events),
        PluginEvent::Log { message, .. } if message == "card 5 moved to /work/wishes.greeting"
    ));
    runtime.close_editor("xmide.hello", 5);
    assert!(matches!(
        next(&events),
        PluginEvent::Log { message, .. } if message == "card 5 closed"
    ));
    // An editor of the file's text is sent the text, and its edits come back as events.
    runtime.open_editor("xmide.hello", "greeting-text", 8, card.clone());
    assert!(matches!(
        next(&events),
        PluginEvent::EditorOpened {
            instance: 8,
            result: Ok(_),
            ..
        }
    ));
    runtime.send_editor_text("xmide.hello", 8, 3, "Hi".into());
    assert!(matches!(
        next(&events),
        PluginEvent::EditorUpdate { instance: 8, .. }
    ));
    runtime.send_editor_event("xmide.hello", 8, view::Event::Click(2));
    assert!(matches!(
        next(&events),
        PluginEvent::EditorTextEdit { plugin_id, instance: 8, version: 3, edits }
            if plugin_id == "xmide.hello"
                && matches!(&edits[..], [edit] if (edit.start, edit.end) == (2, 2)
                    && edit.text == " -- signed")
    ));
    runtime.close_editor("xmide.hello", 8);
    assert!(matches!(next(&events), PluginEvent::Log { .. }));
    runtime.send_editor_text("xmide.twin", 7, 1, "Hi".into());
    assert!(matches!(
        next(&events),
        PluginEvent::EditorEventFailed { instance: 7, error, .. } if error.contains("not running")
    ));
    // A document the plugin decorates: what it sets comes back as events, for the version
    // it was sent; closing it is the end.
    let card_text = PathBuf::from("/cards/wishes.greeting");
    runtime.open_document("xmide.hello", 3, card_text.clone(), Some("greeting".into()));
    assert!(matches!(
        next(&events),
        PluginEvent::Log { message, .. } if message.starts_with("document 3 opened")
    ));
    runtime.send_document_text("xmide.hello", 3, 9, "Hello there".into());
    assert!(matches!(
        next(&events),
        PluginEvent::DecorationsSet { plugin_id, document: 3, version: 9, name, decorations }
            if plugin_id == "xmide.hello" && name == "card"
                && decorations.line_texts[0].text == "11 bytes"
                && decorations.gutter_markers.len() == 1
    ));
    assert!(matches!(
        next(&events),
        PluginEvent::DecorationsSet { version: 9, name, decorations, .. }
            if name == "authors" && decorations.line_texts[0].only_at_cursor
    ));
    runtime.send_document_visible("xmide.hello", 3, (0, 0));
    assert!(matches!(
        next(&events),
        PluginEvent::Log { message, .. } if message == "document 3 shows lines 0 to 0"
    ));
    runtime.send_document_action("xmide.hello", 3, "count".into());
    assert!(matches!(
        next(&events),
        PluginEvent::Message { message, .. } if message == "Clicked count in document 3"
    ));
    runtime.send_document_text("xmide.hello", 3, 10, String::new());
    assert!(matches!(
        next(&events),
        PluginEvent::DecorationsCleared { document: 3, name, .. } if name == "card"
    ));
    assert!(matches!(
        next(&events),
        PluginEvent::DecorationsCleared { document: 3, name, .. } if name == "authors"
    ));
    runtime.close_document("xmide.hello", 3);
    assert!(matches!(
        next(&events),
        PluginEvent::Log { message, .. } if message == "document 3 closed"
    ));
    runtime.open_document("xmide.twin", 3, card_text, None);
    assert!(matches!(
        next(&events),
        PluginEvent::DocumentEventFailed { document: 3, error, .. }
            if error.contains("not running")
    ));
    // The tests of a project: what the plugin finds, and how a run of them goes, as events.
    let cards = PathBuf::from("/cards");
    runtime.discover_tests("xmide.hello", cards.clone(), "cards".into());
    assert!(matches!(next(&events), PluginEvent::Log { .. }));
    assert!(matches!(
        next(&events),
        PluginEvent::TestItemsSet { plugin_id, root, items }
            if plugin_id == "xmide.hello" && root == cards && items.len() == 3
                && items[1].parent.as_deref() == Some("deck")
    ));
    runtime.run_tests("xmide.hello", 5, cards.clone(), vec!["deck::ace".into()]);
    assert!(matches!(
        next(&events),
        PluginEvent::TestOutput { run: 5, text, .. } if text == "dealing\n"
    ));
    assert!(matches!(
        next(&events),
        PluginEvent::TestReported { run: 5, test, result, .. }
            if test == "deck::ace" && result.state == TestState::Running
    ));
    assert!(matches!(
        next(&events),
        PluginEvent::TestReported { run: 5, test, result, .. }
            if test == "deck::ace" && result.state == TestState::Passed
    ));
    assert!(matches!(
        next(&events),
        PluginEvent::TestRunFinished { plugin_id, run: 5 } if plugin_id == "xmide.hello"
    ));
    // A test to debug: a run in which the plugin says what to debug.
    runtime.debug_test("xmide.hello", 7, cards.clone(), "deck::ace".into());
    assert!(matches!(
        next(&events),
        PluginEvent::TestOutput { run: 7, text, .. } if text == "printing deck::ace\n"
    ));
    assert!(matches!(
        next(&events),
        PluginEvent::TestDebug { plugin_id, run: 7, how }
            if plugin_id == "xmide.hello" && how.debugger == "cards-debug"
    ));
    assert!(matches!(
        next(&events),
        PluginEvent::TestRunFinished { run: 7, .. }
    ));
    // A run that cannot be started is over at once; a question that cannot be put is
    // only reported.
    runtime.run_tests("xmide.twin", 6, cards.clone(), Vec::new());
    assert!(matches!(
        next(&events),
        PluginEvent::TestCallFailed { run: Some(6), error, .. } if error.contains("not running")
    ));
    assert!(matches!(
        next(&events),
        PluginEvent::TestRunFinished { plugin_id, run: 6 } if plugin_id == "xmide.twin"
    ));
    runtime.discover_tests("xmide.twin", cards.clone(), "cards".into());
    assert!(matches!(
        next(&events),
        PluginEvent::TestCallFailed { run: None, .. }
    ));
    // A profile always has an end, also one that no plugin is there to record.
    runtime.start_profile(
        "xmide.twin",
        1,
        "counter".into(),
        Measure::Cpu,
        cards.clone(),
        deal(),
    );
    assert!(matches!(
        next(&events),
        PluginEvent::ProfileFinished { plugin_id, profile: 1, result: Err(error) }
            if plugin_id == "xmide.twin" && error.contains("not running")
    ));
    // What can be run in a project, as an event; a question that cannot be put is reported.
    runtime.discover_run_configurations("xmide.hello", cards.clone(), "cards".into());
    assert!(matches!(next(&events), PluginEvent::Log { .. }));
    assert!(matches!(
        next(&events),
        PluginEvent::RunConfigurationsSet { plugin_id, root, configurations }
            if plugin_id == "xmide.hello" && root == cards && configurations.len() == 2
                && configurations[0].program == "deal"
                && configurations[0].debug.as_ref().is_some_and(|debug| {
                    debug.debugger == "cards-debug"
                        && debug.arguments == r#"{"deck": "/cards/cards.toml"}"#
                        && debug.build.as_ref().is_some_and(|it| it.program == "print")
                })
                && configurations[1].debug.is_none()
    ));
    runtime.discover_run_configurations("xmide.hello", cards.clone(), "cargo".into());
    assert!(matches!(
        next(&events),
        PluginEvent::RunDiscoveryFailed { root, error, .. }
            if root == cards && error.contains("finds nothing to run in cargo")
    ));
    // What was recorded of one of them, whole; its log comes around it.
    let counter = || "counter".to_string();
    runtime.start_profile(
        "xmide.hello",
        2,
        counter(),
        Measure::Cpu,
        cards.clone(),
        deal(),
    );
    assert!(matches!(next(&events), PluginEvent::Log { .. }));
    assert!(matches!(next(&events), PluginEvent::Log { .. }));
    assert!(matches!(
        next(&events),
        PluginEvent::ProfileFinished { plugin_id, profile: 2, result: Ok(profile) }
            if plugin_id == "xmide.hello" && profile.total() == 8 && profile.calls().len() == 3
    ));
    assert!(matches!(next(&events), PluginEvent::Log { .. }));
    // One that is stopped, and whose profiler wrote nothing.
    let mut shuffle = deal();
    shuffle.id = "shuffle".into();
    runtime.start_profile(
        "xmide.hello",
        3,
        counter(),
        Measure::Cpu,
        cards.clone(),
        shuffle,
    );
    assert!(matches!(next(&events), PluginEvent::Log { .. }));
    runtime.stop_profile("xmide.hello", 3);
    assert!(matches!(
        next(&events),
        PluginEvent::ProfileFinished { profile: 3, result: Err(error), .. }
            if error.contains("cannot read stacks.txt")
    ));
    // Two repositories of a provider of source control, as events; closed, a repository is
    // not heard of again; one that cannot be opened is reported.
    runtime.open_repository("xmide.hello", 1, "/decks/red".into(), ".deck".into());
    runtime.open_repository("xmide.hello", 2, "/decks/red/spare".into(), "a.pile".into());
    for (id, name, kind, parent) in [
        (1, "red", RepositoryKind::Main, None),
        (2, "spare", RepositoryKind::Worktree, Some("/decks/red")),
    ] {
        assert!(matches!(
            next(&events),
            PluginEvent::RepositorySet { plugin_id, repository, info }
                if plugin_id == "xmide.hello" && repository == id && info.name == name
                    && info.kind == kind && info.parent.as_deref() == parent
                    && info.head.as_ref().is_some_and(|head| !head.detached)
                    && info.base.as_ref().is_some_and(|base| base.id == "dealt")
                    && info.versions.len() == 1 && info.versions[0].id == "printed"
                    && info.history.is_some() == (id == 1)
        ));
        assert!(matches!(
            next(&events),
            PluginEvent::RepositoryChangesSet { repository, groups, .. }
                if repository == id && groups.len() == 2 && groups[0].id == "hand"
                    && groups[0].files[1].state == FileState::Renamed
                    && groups[0].files[1].original_path.as_deref() == Some("ace.greeting")
        ));
        assert!(matches!(
            next(&events),
            PluginEvent::IgnoredFilesSet { repository, paths, .. }
                if repository == id && paths == ["discards", "rules.toml"]
        ));
        assert!(matches!(
            next(&events),
            PluginEvent::RepositoryListsSet { repository, lists, .. }
                if repository == id && lists[0].id == "piles"
                    && lists[0].items[0].note.as_deref() == Some("7 cards")
        ));
    }
    // What a file is in a version of one, which a plugin that is not there cannot say.
    let (version, path) = ("dealt".to_owned(), "a".to_owned());
    runtime.read_file_version("xmide.hello", 1, 1, version.clone(), path.clone());
    assert!(matches!(
        next(&events),
        PluginEvent::FileVersionRead { plugin_id, request: 1, content: Ok(Some(content)) }
            if plugin_id == "xmide.hello" && content == b"a of 1, dealt\n"
    ));
    runtime.read_file_version("xmide.other", 2, 1, version, path);
    assert!(matches!(
        next(&events),
        PluginEvent::FileVersionRead {
            request: 2,
            content: Err(_),
            ..
        }
    ));
    // A set of its changes, and what the user does with it.
    let joker = SetSwitch {
        id: "joker".into(),
        label: String::new(),
        is_on: true,
    };
    runtime.change_set_event("xmide.hello", 1, "hands".into(), SetEvent::Switched(joker));
    assert!(matches!(
        next(&events),
        PluginEvent::ChangeSetSaid { plugin_id, repository: 1, set, shows: false }
            if plugin_id == "xmide.hello" && set.files.len() == 4
    ));
    // And its history.
    let query = HistoryQuery {
        names: Vec::new(),
        file: None,
        lines: None,
        author: None,
        text: None,
    };
    runtime.read_history("xmide.hello", 1, 1, query.clone(), Some("game-4".into()), 1);
    assert!(matches!(
        next(&events),
        PluginEvent::HistoryRead { plugin_id, request: 1, page: Ok(page) }
            if plugin_id == "xmide.hello" && page.commits[0].id == "game-3"
                && page.commits[0].names[1].kind == NameKind::RemoteBranch
                && page.next.as_deref() == Some("game-3")
    ));
    runtime.read_history("xmide.other", 2, 1, query, None, 1);
    assert!(matches!(
        next(&events),
        PluginEvent::HistoryRead {
            request: 2,
            page: Err(_),
            ..
        }
    ));
    runtime.read_names("xmide.hello", 1, 1);
    assert!(matches!(
        next(&events),
        PluginEvent::NamesRead { plugin_id, request: 1, names: Ok(names) }
            if plugin_id == "xmide.hello" && names.len() == 4
    ));
    runtime.read_names("xmide.other", 2, 1);
    assert!(matches!(
        next(&events),
        PluginEvent::NamesRead {
            request: 2,
            names: Err(_),
            ..
        }
    ));
    let changes = RepositoryChanges {
        files: true,
        state: true,
    };
    runtime.repository_changed("xmide.hello", 2, changes);
    assert!(matches!(
        next(&events),
        PluginEvent::RepositoryChangesSet { repository: 2, groups, .. }
            if groups[0].files.len() == 5
    ));
    runtime.close_repository("xmide.hello", 1);
    assert!(matches!(next(&events), PluginEvent::Message { .. }));
    runtime.run_command("xmide.hello", "draw-a-card");
    assert!(matches!(
        next(&events),
        PluginEvent::RepositoryChangesSet { repository: 2, groups, .. }
            if groups[0].files.len() == 3
    ));
    assert!(matches!(next(&events), PluginEvent::CommandFinished { .. }));
    runtime.open_repository("xmide.hello", 4, "/decks/red".into(), ".git".into());
    assert!(matches!(
        next(&events),
        PluginEvent::RepositoryCallFailed { repository: 4, error, .. }
            if error.contains("no repositories marked by .git")
    ));
    runtime.close_repository("xmide.hello", 2);
    assert!(matches!(next(&events), PluginEvent::Message { .. }));
    // A view tab the plugin opens itself: an instance of the host's, with its tree.
    runtime.run_command("xmide.hello", "open-card");
    assert!(matches!(
        next(&events),
        PluginEvent::TabOpened { plugin_id, instance: FIRST_TAB_INSTANCE, title, tree }
            if plugin_id == "xmide.hello" && title == "Card" && tree.nodes.len() == 4
    ));
    assert!(matches!(
        next(&events),
        PluginEvent::CommandFinished { result: Ok(()), .. }
    ));
    runtime.send_editor_event("xmide.hello", FIRST_TAB_INSTANCE, view::Event::Click(2));
    assert!(matches!(next(&events), PluginEvent::EditorUpdate { .. }));
    assert!(matches!(
        next(&events),
        PluginEvent::EditorModified { modified: true, .. }
    ));
    assert!(matches!(
        next(&events),
        PluginEvent::TabTitled { instance: FIRST_TAB_INSTANCE, title, .. } if title == "Card (1)"
    ));
    // The state it gave the tab is what restores it, in a new instance; the answer has the
    // caller's id, also when there is no tab to show.
    assert!(matches!(
        next(&events),
        PluginEvent::TabStateSet { instance: FIRST_TAB_INSTANCE, state: Some(state), .. }
            if state == "1"
    ));
    runtime.restore_tab("xmide.hello", 40, "1".into());
    let restored = FIRST_TAB_INSTANCE + 1;
    assert!(matches!(
        next(&events),
        PluginEvent::TabRestored { id: 40, result: Ok((instance, tree)), .. }
            if instance == restored && tree.nodes.len() == 4
    ));
    runtime.close_editor("xmide.hello", restored);
    assert!(matches!(next(&events), PluginEvent::Log { .. }));
    runtime.restore_tab("xmide.hello", 41, "many".into());
    assert!(matches!(
        next(&events),
        PluginEvent::TabRestored { id: 41, result: Err(message), .. }
            if message.contains("is not the state of a card")
    ));
    runtime.restore_tab("xmide.twin", 42, "1".into());
    assert!(matches!(
        next(&events),
        PluginEvent::TabRestored { id: 42, result: Err(message), .. }
            if message.contains("not running")
    ));
    runtime.run_command("xmide.hello", "focus-card");
    assert!(matches!(
        next(&events),
        PluginEvent::TabFocused {
            instance: FIRST_TAB_INSTANCE,
            ..
        }
    ));
    assert!(matches!(next(&events), PluginEvent::CommandFinished { .. }));
    runtime.run_command("xmide.hello", "close-card");
    assert!(matches!(
        next(&events),
        PluginEvent::TabClosed {
            instance: FIRST_TAB_INSTANCE,
            ..
        }
    ));
    assert!(matches!(next(&events), PluginEvent::CommandFinished { .. }));
    runtime.close_editor("xmide.hello", FIRST_TAB_INSTANCE);
    assert!(matches!(next(&events), PluginEvent::Log { .. }));
    // What cannot be opened is answered; a close or an event nobody can take is not.
    runtime.open_editor("xmide.hello", "nope", 6, card.clone());
    assert!(matches!(
        next(&events),
        PluginEvent::EditorOpened { instance: 6, result: Err(message), .. }
            if message.contains("declares no editor nope")
    ));
    runtime.close_editor("xmide.twin", 7);
    runtime.send_editor_event("xmide.twin", 7, view::Event::Click(2));
    assert!(matches!(
        next(&events),
        PluginEvent::EditorEventFailed { instance: 7, error, .. } if error.contains("not running")
    ));

    runtime.run_command("xmide.twin", "say-hello");
    assert!(matches!(
        next(&events),
        PluginEvent::CommandFinished { result: Err(message), .. }
            if message.contains("not running")
    ));
}

/// Whether a process still exists.
#[cfg(unix)]
fn is_running(pid: &str) -> bool {
    let status = std::process::Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status();
    status.expect("kill runs").success()
}

/// Starts the runtime on `plugins_dir`, has the fixture run its `sleep` and returns the
/// sleep's process id once the plugin has been given it.
#[cfg(unix)]
fn start_with_a_sleep(
    plugins_dir: &Path,
) -> (PluginRuntime, mpsc::Receiver<(PluginEvent, String)>, String) {
    let (sender, events) = mpsc::channel();
    let runtime = PluginRuntime::start(plugins_dir.to_owned(), move |event| {
        let thread = thread::current().name().unwrap_or_default().to_owned();
        // The receiver may be gone: sidecars report after the test stopped listening.
        let _ = sender.send((event, thread));
    })
    .unwrap();
    runtime.run_command("xmide.hello", "run-sleep");
    let pid = loop {
        match next(&events) {
            PluginEvent::Log { message, .. } if message.contains("printed") => {
                let digits = message.chars().filter(char::is_ascii_digit);
                // "process 1 printed "<pid>" on ...": the pid follows the process number.
                break digits.skip(1).collect::<String>();
            }
            PluginEvent::Problem { error, .. } => panic!("{error}"),
            PluginEvent::CommandFinished { result, .. } => result.unwrap(),
            _ => {}
        }
    };
    assert!(is_running(&pid), "process {pid} runs");
    (runtime, events, pid)
}

#[cfg(unix)]
fn wait_until_gone(pid: &str) {
    for _ in 0..2000 {
        if !is_running(pid) {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("process {pid} is still running");
}

#[cfg(unix)]
#[test]
fn sidecar_output_reaches_the_plugin_and_sidecars_stop_with_their_plugin() {
    let plugins_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("runtime-sidecars");
    let _ = fs::remove_dir_all(&plugins_dir);
    let folder = install(&plugins_dir, "hello", None, true);
    let manifest = fs::read_to_string(folder.join(MANIFEST_FILE)).unwrap();
    let manifest = manifest.replacen("entry =", "capabilities = [\"process\"]\nentry =", 1);
    fs::write(folder.join(MANIFEST_FILE), manifest).unwrap();

    // What a process prints goes to the plugin on the plugin thread (`next` checks the
    // thread), each output before the exit: the plugin logs the first and then shows both.
    let (runtime, events, pid) = start_with_a_sleep(&plugins_dir);
    runtime.run_command("xmide.hello", "run-echo");
    let mut logged = false;
    // What is reported of the process for whoever shows it, as a line each.
    let mut reported = Vec::new();
    loop {
        match next(&events) {
            PluginEvent::Log { message, .. } => {
                logged |=
                    message == "process 2 printed \"hello from a sidecar\" on OutputStream::Stdout";
            }
            PluginEvent::ProcessStarted {
                plugin_id,
                process: 2,
                program,
                ..
            } => reported.push(format!("{plugin_id} started {program}")),
            PluginEvent::ProcessOutput {
                process: 2,
                stream,
                bytes,
                ..
            } => {
                let text = String::from_utf8_lossy(&bytes);
                reported.push(format!("{stream:?}: {}", text.trim_end()));
            }
            PluginEvent::ProcessExited {
                process: 2, code, ..
            } => reported.push(format!("exited with {code:?}")),
            PluginEvent::Message { message, .. } => {
                assert_eq!(
                    message,
                    "The process printed \"hello from a sidecar\" and ended with Some(0)"
                );
                break;
            }
            _ => {}
        }
    }
    assert!(logged, "the output is delivered before the exit");
    // The same is reported to the IDE, from its start to its end, before the plugin is told.
    let expected = [
        "xmide.hello started echo",
        "Stdout: hello from a sidecar",
        "exited with Some(0)",
    ];
    assert_eq!(reported, expected);

    // One in the background is the same for the plugin, but is not announced to the IDE.
    runtime.run_command("xmide.hello", "run-background-echo");
    loop {
        match next(&events) {
            PluginEvent::ProcessStarted { program, .. } => panic!("{program} is announced"),
            PluginEvent::Message { message, .. } => {
                assert_eq!(
                    message,
                    "The process printed \"hello from the background\" and ended with Some(0)"
                );
                break;
            }
            _ => {}
        }
    }

    // A plugin that fails loses its processes, and is told nothing more about them.
    runtime.run_command("xmide.hello", "crash");
    wait_until_gone(&pid);
    runtime.run_command("xmide.hello", "say-hello");
    loop {
        match next(&events) {
            PluginEvent::CommandFinished {
                command_id, result, ..
            } if command_id == "say-hello" => {
                assert!(result.unwrap_err().contains("crashed"));
                break;
            }
            PluginEvent::ProcessEventFailed { error, .. } => panic!("{error}"),
            _ => {}
        }
    }
    drop(runtime);

    // Dropping the runtime stops the processes of the plugins that were running.
    let (runtime, _events, pid) = start_with_a_sleep(&plugins_dir);
    drop(runtime);
    wait_until_gone(&pid);
}

/// Runs `say-hello` in `plugin_id` and returns how it ended, with the messages plugins showed
/// until then.
#[cfg(unix)]
fn say_hello(
    runtime: &PluginRuntime,
    events: &mpsc::Receiver<(PluginEvent, String)>,
    plugin_id: &str,
) -> (Result<(), String>, Vec<String>) {
    runtime.run_command(plugin_id, "say-hello");
    let mut messages = Vec::new();
    loop {
        match next(events) {
            PluginEvent::Message { message, .. } => messages.push(message),
            PluginEvent::CommandFinished {
                command_id, result, ..
            } if command_id == "say-hello" => return (result, messages),
            PluginEvent::ProcessEventFailed { error, .. } => panic!("{error}"),
            _ => {}
        }
    }
}

#[cfg(unix)]
#[test]
fn a_plugin_is_loaded_unloaded_and_loaded_again_while_the_others_run() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("runtime-reload");
    let _ = fs::remove_dir_all(&root);
    let plugins_dir = root.join("plugins");
    let hello = install(&plugins_dir, "hello", None, true);
    let manifest = fs::read_to_string(hello.join(MANIFEST_FILE)).unwrap();
    let manifest = manifest.replacen("entry =", "capabilities = [\"process\"]\nentry =", 1);
    fs::write(hello.join(MANIFEST_FILE), &manifest).unwrap();
    // Not in the plugins folder: only loaded when asked.
    let other = install(&root.join("elsewhere"), "other", Some("xmide.other"), true);
    let twin = install(&root.join("elsewhere"), "twin", None, true);

    let (runtime, events, pid) = start_with_a_sleep(&plugins_dir);
    let typed = view::Event::InputChanged(view::InputChange {
        node: 2,
        value: "Ada".into(),
    });
    runtime.send_event("xmide.hello", "greeter", typed);

    // One more plugin is started; a folder whose id is running is refused.
    runtime.load(other.clone());
    runtime.load(twin.clone());
    runtime.load(root.join("missing"));
    let mut problems = Vec::new();
    while problems.len() < 2 {
        match next(&events) {
            PluginEvent::Activated {
                manifest, folder, ..
            } => {
                assert_eq!((manifest.id.as_str(), &folder), ("xmide.other", &other));
            }
            PluginEvent::Problem { folder, error } => problems.push((folder, error)),
            _ => {}
        }
    }
    assert_eq!(problems[0].0, twin);
    let running_from = format!(
        "already used by the plugin running from {}",
        hello.display()
    );
    assert!(problems[0].1.contains(&running_from), "{}", problems[0].1);
    assert_eq!(problems[1].0, root.join("missing"));
    assert_eq!(say_hello(&runtime, &events, "xmide.other").0, Ok(()));

    // Reloaded, as after a rebuild: the folder is read anew and the plugin starts from
    // nothing. The old one's process is killed, and its end, reported while the new one is
    // being loaded, does not reach the new one (whose first process would also be number 1).
    fs::write(
        hello.join(MANIFEST_FILE),
        manifest.replacen("name = \"", "name = \"New ", 1),
    )
    .unwrap();
    runtime.unload("xmide.nobody");
    runtime.unload("xmide.hello");
    runtime.load(hello.clone());
    let mut unloaded = Vec::new();
    loop {
        match next(&events) {
            PluginEvent::Unloaded { plugin_id } => unloaded.push(plugin_id),
            PluginEvent::Activated { manifest, .. } => {
                assert!(manifest.name.starts_with("New "), "{}", manifest.name);
                break;
            }
            PluginEvent::Problem { error, .. } => panic!("{error}"),
            _ => {}
        }
    }
    assert_eq!(unloaded, ["xmide.hello"]);
    wait_until_gone(&pid);
    // Long enough for the old process's exit to have been queued.
    thread::sleep(Duration::from_millis(300));
    runtime.render_view("xmide.hello", "greeter");
    loop {
        match next(&events) {
            PluginEvent::ViewRendered { result, .. } => {
                let tree = result.unwrap();
                assert!(matches!(
                    &tree.nodes[1].kind,
                    view::NodeKind::TextInput(input) if input.value.is_empty()
                ));
                break;
            }
            PluginEvent::Message { message, .. } => panic!("unexpected message: {message}"),
            _ => {}
        }
    }
    let (result, messages) = say_hello(&runtime, &events, "xmide.hello");
    assert_eq!(result, Ok(()));
    assert_eq!(messages, ["Hello from a plugin"]);

    // Unloaded: it no longer answers, the other one does, and a component that no longer
    // loads is a problem.
    runtime.unload("xmide.hello");
    let (result, _) = say_hello(&runtime, &events, "xmide.hello");
    assert!(result.unwrap_err().contains("not running"));
    assert_eq!(say_hello(&runtime, &events, "xmide.other").0, Ok(()));
    fs::write(hello.join(WASM), "not a component").unwrap();
    runtime.load(hello.clone());
    loop {
        match next(&events) {
            PluginEvent::Problem { folder, .. } => {
                assert_eq!(folder, hello);
                break;
            }
            PluginEvent::Activated { .. } => panic!("a broken component was activated"),
            _ => {}
        }
    }
}

#[test]
fn a_plugin_is_woken_once_after_the_time_it_asked_for_and_not_after_it_is_unloaded() {
    let plugins_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("runtime-wake");
    let _ = fs::remove_dir_all(&plugins_dir);
    install(&plugins_dir, "hello", None, true);
    let (sender, events) = mpsc::channel();
    let runtime = PluginRuntime::start(plugins_dir, move |event| {
        let _ = sender.send(event);
    })
    .unwrap();
    // The messages until nothing has come for `quiet`.
    let messages = |quiet| {
        let mut messages = Vec::new();
        while let Ok(event) = events.recv_timeout(quiet) {
            match event {
                PluginEvent::Message { message, .. } => messages.push(message),
                PluginEvent::CommandFinished { result, .. } => result.unwrap(),
                PluginEvent::WakeFailed { error, .. } => panic!("{error}"),
                _ => {}
            }
        }
        messages
    };
    while !matches!(
        events.recv_timeout(Duration::from_secs(120)).unwrap(),
        PluginEvent::Ready
    ) {}

    let asked = Instant::now();
    runtime.run_command("xmide.hello", "nap");
    let refused = events.recv_timeout(Duration::from_secs(120)).unwrap();
    assert!(
        matches!(&refused, PluginEvent::Message { message, .. } if message.contains("1 second")),
        "{refused:?}"
    );
    loop {
        match events.recv_timeout(Duration::from_secs(120)).unwrap() {
            PluginEvent::Message { message, .. } => {
                assert_eq!(message, "Woken");
                break;
            }
            PluginEvent::CommandFinished { result, .. } => result.unwrap(),
            _ => {}
        }
    }
    assert!(asked.elapsed() >= Duration::from_secs(1));
    assert!(messages(Duration::from_millis(1500)).is_empty());

    runtime.run_command("xmide.hello", "nap");
    runtime.unload("xmide.hello");
    let after = messages(Duration::from_millis(1500));
    assert_eq!(after.len(), 1, "{after:?}");
}

#[test]
fn only_the_last_text_and_lines_waiting_for_a_busy_plugin_are_delivered() {
    let plugins_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("runtime-busy");
    let _ = fs::remove_dir_all(&plugins_dir);
    install(&plugins_dir, "hello", None, true);
    let (sender, events) = mpsc::channel();
    // The plugin thread is kept busy by not returning from the report of a click until
    // the test says so.
    let (release, held) = mpsc::channel::<()>();
    let held = std::sync::Mutex::new(held);
    let runtime = PluginRuntime::start(plugins_dir, move |event| {
        let thread = thread::current().name().unwrap_or_default().to_owned();
        let busy = matches!(&event, PluginEvent::Message { message, .. }
            if message.starts_with("Clicked"));
        sender.send((event, thread)).unwrap();
        if busy {
            held.lock().unwrap().recv().unwrap();
        }
    })
    .unwrap();
    while !matches!(next(&events), PluginEvent::Ready) {}

    let card = PathBuf::from("/cards/wishes.greeting");
    runtime.open_document("xmide.hello", 3, card.clone(), None);
    runtime.open_document("xmide.hello", 4, card, None);
    runtime.send_document_action("xmide.hello", 3, "count".into());
    while !matches!(next(&events), PluginEvent::Message { .. }) {}

    // All of this waits; of each document only the last text and the last lines are taken.
    runtime.send_document_text("xmide.hello", 3, 1, "H".into());
    runtime.send_document_text("xmide.hello", 3, 2, "He".into());
    runtime.send_document_visible("xmide.hello", 3, (0, 0));
    runtime.send_document_text("xmide.hello", 4, 1, "Hello".into());
    runtime.send_document_text("xmide.hello", 3, 3, "Hey".into());
    runtime.send_document_visible("xmide.hello", 3, (1, 2));
    // And of each project only the last question about its tests is put.
    let (cards, other) = (PathBuf::from("/cards"), PathBuf::from("/other"));
    runtime.discover_tests("xmide.hello", cards.clone(), "cards".into());
    runtime.discover_tests("xmide.hello", other.clone(), "cards".into());
    runtime.discover_tests("xmide.hello", cards.clone(), "cards".into());
    // And only the last one about what can be run in it.
    runtime.discover_run_configurations("xmide.hello", cards.clone(), "cards".into());
    runtime.discover_run_configurations("xmide.hello", cards.clone(), "cards".into());
    // Of the moves of the pointer in a row on a canvas, the last; what else it did, always.
    let pointer = |view: &str, node, action, x| {
        let event = view::PointerEvent {
            node,
            action,
            position: drawing::Point { x, y: 0.0 },
            button: None,
            click_count: 0,
            modifiers: view::Modifiers::empty(),
        };
        runtime.send_event("xmide.hello", view, view::Event::CanvasPointer(event));
    };
    let (moved, pressed) = (view::PointerAction::Moved, view::PointerAction::Pressed);
    pointer("greeter", 9, moved, 1.0);
    pointer("greeter", 9, moved, 2.0);
    pointer("greeter", 9, pressed, 3.0);
    pointer("greeter", 9, moved, 4.0);
    pointer("greeter", 8, moved, 5.0);
    pointer("companion", 9, moved, 6.0);
    pointer("greeter", 9, moved, 7.0);
    release.send(()).unwrap();
    assert!(matches!(
        next(&events),
        PluginEvent::DecorationsSet { document: 4, version: 1, decorations, .. }
            if decorations.line_texts[0].text == "5 bytes"
    ));
    assert!(matches!(
        next(&events),
        PluginEvent::DecorationsSet { name, .. } if name == "authors"
    ));
    assert!(matches!(
        next(&events),
        PluginEvent::DecorationsSet { document: 3, version: 3, decorations, .. }
            if decorations.line_texts[0].text == "3 bytes"
    ));
    assert!(matches!(
        next(&events),
        PluginEvent::DecorationsSet { name, .. } if name == "authors"
    ));
    assert!(matches!(
        next(&events),
        PluginEvent::Log { message, .. } if message == "document 3 shows lines 1 to 2"
    ));
    for asked in [other, cards] {
        assert!(matches!(next(&events), PluginEvent::Log { .. }));
        assert!(matches!(
            next(&events),
            PluginEvent::TestItemsSet { root, .. } if root == asked
        ));
    }
    assert!(matches!(next(&events), PluginEvent::Log { .. }));
    assert!(matches!(
        next(&events),
        PluginEvent::RunConfigurationsSet { .. }
    ));
    for expected in [
        "Moved at 2",
        "Pressed at 3",
        "Moved at 5",
        "Moved at 6",
        "Moved at 7",
    ] {
        let event = next(&events);
        let PluginEvent::Log { message, .. } = event else {
            panic!("{event:?}, not {expected}");
        };
        assert!(message.contains(expected), "{message}, not {expected}");
    }

    // Nothing is behind: what is sent now is taken at once.
    runtime.send_document_text("xmide.hello", 3, 4, "Hi".into());
    assert!(matches!(
        next(&events),
        PluginEvent::DecorationsSet {
            document: 3,
            version: 4,
            ..
        }
    ));
}

#[test]
fn of_the_requests_for_suggestions_that_wait_only_the_last_is_delivered() {
    let plugins_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("runtime-suggestions");
    let _ = fs::remove_dir_all(&plugins_dir);
    fs::create_dir_all(&plugins_dir).unwrap();
    let from = common::suggesting_folder("runtime-suggesting");
    fs::rename(from, plugins_dir.join("hello")).unwrap();
    let (sender, events) = mpsc::channel();
    let (release, held) = mpsc::channel::<()>();
    let held = std::sync::Mutex::new(held);
    let runtime = PluginRuntime::start(plugins_dir, move |event| {
        // Kept busy by the first request.
        let busy = matches!(&event, PluginEvent::SuggestionGiven { request: 1, .. });
        sender.send((event, String::from("xm-plugins"))).unwrap();
        if busy {
            held.lock().unwrap().recv().unwrap();
        }
    })
    .unwrap();
    while !matches!(next(&events), PluginEvent::Ready) {}
    let ask = |id, text: &str| {
        let request = SuggestionRequest {
            id,
            file: 7,
            path: "/cards/wishes.greeting".into(),
            language: Some("greeting".into()),
            root: None,
            version: id,
            text: text.into(),
            cursor: text.len() as u32,
            tab_size: 4,
            insert_spaces: true,
        };
        runtime.suggest("xmide.hello", request);
    };
    ask(1, "Dea");
    loop {
        if let PluginEvent::SuggestionGiven {
            request,
            suggestion,
            ..
        } = next(&events)
        {
            assert_eq!((request, suggestion.unwrap().end), (1, 3));
            break;
        }
    }
    ask(2, "Dear");
    ask(3, "Dear ");
    ask(4, "Dear f");
    runtime.cancel_suggestion("xmide.hello", 4);
    runtime.suggestion_outcome("xmide.hello", 1, SuggestionOutcome::Rejected);
    runtime.close_suggestion_file("xmide.hello", 7);
    // One that is not there is not an error: it was unloaded meanwhile.
    runtime.cancel_suggestion("xmide.twin", 1);
    release.send(()).unwrap();
    ask(5, "Later");
    for expected in [
        "suggestion 1: SuggestionOutcome::Rejected",
        "no more suggestions in 7",
        "suggest 5 in 7 v5 (Some(\"greeting\")) after \"Later\"",
    ] {
        let event = next(&events);
        let PluginEvent::Log { message, .. } = event else {
            panic!("{event:?}, not {expected}");
        };
        assert_eq!(message, expected);
    }
}

#[test]
fn the_icons_of_the_agents_of_a_plugin_come_before_it() {
    let plugins_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("runtime-agents");
    let _ = fs::remove_dir_all(&plugins_dir);
    let folder = plugins_dir.join("agents");
    fs::create_dir_all(&folder).unwrap();
    let manifest = "id = \"acme.agents\"\nname = \"Agents\"\nversion = \"0.1.0\"\n\
                    api_version = \"0.1\"\ncapabilities = [\"process\"]\n\
                    [[contributes.agents]]\nid = \"plain\"\nname = \"Plain\"\nprogram = \"a\"\n\
                    [[contributes.agents]]\nid = \"drawn\"\nname = \"Drawn\"\nprogram = \"b\"\n\
                    icon = \"icon.svg\"\n";
    fs::write(folder.join(MANIFEST_FILE), manifest).unwrap();
    let square = "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'/>";
    fs::write(folder.join("icon.svg"), square).unwrap();
    let (sender, events) = mpsc::channel();
    let _runtime = PluginRuntime::start(plugins_dir, move |event| {
        let thread = thread::current().name().unwrap_or_default().to_owned();
        let _ = sender.send((event, thread));
    })
    .unwrap();

    let PluginEvent::AgentIcons { plugin_id, icons } = next(&events) else {
        panic!("the icons come first");
    };
    let ids: Vec<_> = icons.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(
        (plugin_id.as_str(), &ids[..]),
        ("acme.agents", &["drawn"][..])
    );
    let PluginEvent::Activated { manifest, .. } = next(&events) else {
        panic!("then the plugin");
    };
    assert_eq!(manifest.agents.len(), 2);
}
