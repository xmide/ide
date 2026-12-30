use std::sync::Arc;

use gpui::TestAppContext;
use xm_project::LocalFiles;

use super::*;
use crate::tests::{TestFolder, open_workspace};

#[test]
fn the_end_of_an_output_has_whole_lines_if_it_can() {
    assert_eq!(end_of("one\ntwo\n", 20), ("one\ntwo\n", false));
    // A line end is written as two letters.
    assert_eq!(end_of("one\ntwo\n", 10), ("one\ntwo\n", false));
    assert_eq!(end_of("one\ntwo\nthree\nfour", 16), ("three\nfour", true));
    // One line that is longer than all has no start.
    assert_eq!(end_of(&"x".repeat(30), 10), (&*"x".repeat(10), true));
    // A character that is not seen is written with six.
    assert_eq!(end_of("ab\u{1b}\u{1b}é", 8), ("\u{1b}é", true));
    let rest = format!("{}\nend", "y".repeat(30));
    assert_eq!(end_of(&rest, 20).0, format!("{}\nend", "y".repeat(15)));
}

#[gpui::test]
fn nothing_is_offered_in_a_window_of_another_machine(cx: &mut TestAppContext) {
    let folder = TestFolder::new("agent-runs-there", &["a.txt"]);
    let folder = folder.0.canonicalize().unwrap();
    let (workspace, cx) = open_workspace(cx);
    let opened = workspace.update_in(cx, |it, window, cx| {
        it.open_remote_folder(Arc::new(LocalFiles), "ana@build", &folder, window, cx)
    });
    cx.run_until_parked();
    cx.executor().block_test(opened).unwrap().unwrap();
    let chat = (workspace.entity_id(), 1);
    let told = workspace.read_with(cx, |it, cx| it.list_runs(&folder, chat, cx));
    assert_eq!(told.unwrap_err(), ELSEWHERE);
}
#[gpui::test]
fn what_was_said_yes_to_is_started_whatever_the_file_says_and_once(cx: &mut TestAppContext) {
    let folder = TestFolder::new("agent-runs-yes", &["a.txt"]);
    let folder = folder.0.canonicalize().unwrap();
    std::fs::create_dir(folder.join(".xmide")).unwrap();
    let write = |seconds: u32| {
        let run = format!(
            "[[run]]\nname = \"Wait\"\nprogram = \"sleep\"\nargs = [\"{seconds}\"]\n\
             env = {{ MODE = \"{seconds}\" }}\n"
        );
        std::fs::write(folder.join(".xmide/run.toml"), run).unwrap();
    };
    write(600);
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |it, window, cx| {
        it.open_folder(&folder, window, cx).unwrap()
    });
    workspace.update(cx, |it, _| {
        it.real_folders.insert(folder.clone(), Some(folder.clone()))
    });
    let asked = ToolRequest {
        id: xm_agents::ToolRequestId::default(),
        session: xm_agents::SessionKey::default(),
        folder: folder.clone(),
        lent_to: xm_agents::SessionKey::default(),
        set: RUNS.into(),
        tool: START.into(),
        arguments: json!({"id": "User::Wait"}).as_object().unwrap().clone(),
    };
    let deed = |cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, Workspace::refresh_run_configurations);
        cx.run_until_parked();
        let steps = workspace.read_with(cx, |it, cx| it.plan_run(&asked, cx));
        Deed::new(&asked, steps.unwrap()).unwrap()
    };
    let (_goes, until) = async_channel::bounded(1);
    let agent = |number| ForAgent {
        name: "One".into(),
        chat: (workspace.entity_id(), number),
        until: until.clone(),
    };
    let shown = deed(cx);
    write(700);
    assert!(deed(cx) != shown);
    let start = |number, cx: &mut gpui::VisualTestContext| {
        workspace.update(cx, |it, cx| it.start_for(&shown, &agent(number), cx))
    };
    let started = start(1, cx);
    assert!(started.as_ref().unwrap().contains("running"));
    workspace.read_with(cx, |it, cx| {
        let run = it.run_of(USER_RUN_OWNER, &folder, "Wait").unwrap();
        assert_eq!(run.env(), [("MODE".to_owned(), "600".to_owned())]);
        let printed = cx.global::<OutputChannels>().text(run.channel()).unwrap();
        assert!(printed.contains("sleep 600"), "{printed}");
    });
    // Two calls for one thing have the same run, but not another chat.
    assert_eq!(start(1, cx), started);
    assert_eq!(start(2, cx).unwrap_err(), GOES);
}

#[gpui::test]
fn nothing_follows_for_a_chat_that_was_stopped_just_then(cx: &mut TestAppContext) {
    let folder = TestFolder::new("agent-runs-late", &["a.txt"]);
    let folder = folder.0.canonicalize().unwrap();
    let (workspace, cx) = open_workspace(cx);
    workspace.update_in(cx, |it, window, cx| {
        it.open_folder(&folder, window, cx).unwrap()
    });
    let step = |name: &str| Step {
        place: Place {
            owner: USER_RUN_OWNER.into(),
            root: folder.clone(),
            id: name.into(),
        },
        kind: "",
        name: name.into(),
        program: "sleep".into(),
        args: vec!["600".into()],
        folder: folder.clone(),
        variables: Vec::new(),
    };
    let (goes, until) = async_channel::bounded(1);
    let agent = ForAgent {
        name: "One".into(),
        chat: (workspace.entity_id(), 1),
        until,
    };
    let all = [step("Build"), step("Serve")];
    let then = ThenDo::RunFor(agent, all.iter().map(configuration).collect());
    let ids = |it: &Workspace| it.runs().map(|it| it.id.clone()).collect::<Vec<_>>();
    workspace.update(cx, |it, cx| {
        it.start_before(USER_RUN_OWNER, &folder, "Serve", then, cx);
        assert!(it.waits_to_run(USER_RUN_OWNER, &folder, "Serve"));
        // Stop, and the end of the first is told before what Stop does.
        drop(goes);
        it.run_event(1, xm_run::RunEvent::Exited(Some(0)), cx);
        assert_eq!(ids(it), ["Build"]);
        assert!(!it.waits_to_run(USER_RUN_OWNER, &folder, "Serve"));
    });
}

#[gpui::test]
fn one_that_prints_without_end_leaves_the_window_its_turn(cx: &mut TestAppContext) {
    let (workspace, cx) = open_workspace(cx);
    let root = std::env::temp_dir();
    let all = RunConfiguration {
        id: "Loud".into(),
        label: "Loud".into(),
        program: "yes".into(),
        args: vec!["it goes on".into()],
        cwd: None,
        env: Vec::new(),
        debug: None,
    };
    workspace.update(cx, |it, cx| {
        assert!(it.start_this("acme", &root, all, Whose::User, cx));
    });
    let stands = |it: &Workspace, _: &App| it.run_status("acme", &root, "Loud").cloned();
    // Not until nothing waits, which is never.
    for _ in 0..2_000 {
        cx.executor().tick();
    }
    assert_eq!(workspace.read_with(cx, stands), Some(RunStatus::Running));
    workspace.update(cx, |it, _| it.stop_run("acme", &root, "Loud"));
    let start = std::time::Instant::now();
    while workspace.read_with(cx, stands) != Some(RunStatus::Stopped) {
        assert!(start.elapsed() < std::time::Duration::from_secs(20));
        cx.executor().tick();
    }
}
