use std::fs;
use std::os::unix::fs::symlink;

use gpui::{Entity, TestAppContext, VisualTestContext};
use xm_editor::Editor;
use xm_lsp::lsp_types::{Position, Range};

use super::*;
use crate::Problem;
use crate::agent_tools::OUTSIDE;
use crate::diagnostics::{Diagnostic, Published};
use crate::language_servers::{BETWEEN_WORKS, LONGEST_WORK};
use crate::tests::{TestFolder, expect_project_roots, open_cards, open_workspace, wait_until};

const NOBODY: &str = "No language server looks at it";
const OTHERS: &str = "Files that are not open";
const AT_WORK: &str = "is still at work";
const NOT_OPEN: &str = "may not have looked at this file";
const NOT_YET: &str = "has said nothing yet of the text";
const FOR_LONG: &str = "Do not wait for it";
const OUTDATED: &str = "can be mended already";
const NOT_CHECKED: &str = "has not run its check since";

fn ask(
    workspace: &Entity<Workspace>,
    folder: &Path,
    path: &str,
    cx: &mut VisualTestContext,
) -> Result<Value, String> {
    let files = workspace.read_with(cx, |it, _| it.files_with_problems());
    let looked = look(folder, folder, path, files)?;
    let text = workspace.update(cx, |it, cx| it.problems_in(&looked, cx));
    Ok(serde_json::from_str(&text).unwrap())
}

/// Which of these the notes are, in their order.
fn notes(told: &Value) -> Vec<&'static str> {
    let all = [
        NOBODY,
        OTHERS,
        AT_WORK,
        NOT_OPEN,
        NOT_YET,
        FOR_LONG,
        OUTDATED,
        NOT_CHECKED,
        "is starting",
        "stopped by the user",
        "does not run",
    ];
    let notes = told["notes"].as_array().unwrap().iter();
    let known = notes.map(|note| {
        let note = note.as_str().unwrap();
        *all.iter().find(|it| note.contains(**it)).expect(note)
    });
    known.collect()
}

fn problem(severity: Severity, message: &str, line: u32) -> Published {
    Diagnostic {
        range: Range::new(Position::new(line, 2), Position::new(line, 3)),
        problem: Problem {
            severity,
            ..Problem::error(message.to_owned(), "fake")
        },
    }
}

/// As if the server had published these of a file that it was not told of.
fn publish(
    workspace: &Entity<Workspace>,
    path: &Path,
    problems: Vec<Published>,
    cx: &mut VisualTestContext,
) {
    workspace.update(cx, |it, _| {
        let server = &mut it.language_servers[0];
        server.problems.insert(path.to_owned(), problems.into());
    });
}

fn wait_for_notes(
    workspace: &Entity<Workspace>,
    folder: &Path,
    path: &str,
    expected: &[&str],
    cx: &mut VisualTestContext,
) {
    let of = workspace.clone();
    wait_until(workspace, &format!("{expected:?}"), cx, &|cx| {
        notes(&ask(&of, folder, path, cx).unwrap()) == expected
    });
}

fn type_in(editor: &Entity<Editor>, text: &str, cx: &mut VisualTestContext) {
    editor.update(cx, |it, cx| {
        it.document().clone().update(cx, |it, cx| {
            it.replace(&[(0..0, text)], cx);
        })
    });
    cx.run_until_parked();
}

/// Until the server published what it finds in `a.card`.
fn wait_for_a(workspace: &Entity<Workspace>, folder: &Path, cx: &mut VisualTestContext) {
    let of = workspace.clone();
    wait_until(workspace, "the problems", cx, &|cx| {
        let told = ask(&of, folder, "a.card", cx).unwrap();
        told["problems"].as_array().unwrap().len() == 2
    });
}

#[gpui::test]
fn the_errors_and_warnings_of_the_folder_are_told_and_of_no_other(cx: &mut TestAppContext) {
    let (folder, workspace, _, cx) = open_cards("agent-problems", &["--diagnose"], cx);
    let root = folder.0.canonicalize().unwrap();
    let app = root.join("app");
    wait_for_a(&workspace, &app, cx);

    // Beside the folder, in it only by a link, and one whose name starts as the folder.
    fs::write(root.join("secret.card"), "").unwrap();
    fs::create_dir(root.join("app-two")).unwrap();
    fs::write(root.join("app-two/secret.card"), "").unwrap();
    symlink(root.join("secret.card"), app.join("secret-link.card")).unwrap();
    symlink(&root, app.join("up")).unwrap();
    // Its name goes before those of the open files.
    fs::create_dir(app.join("0-deck")).unwrap();
    fs::write(app.join("0-deck/c.card"), "").unwrap();
    symlink(app.join("0-deck"), app.join("in")).unwrap();
    let bad = || vec![problem(Severity::Error, "secret", 0)];
    for path in [
        "secret.card",
        "app-two/secret.card",
        "app/secret-link.card",
        "app/up/secret.card",
        "app/gone.card",
    ] {
        publish(&workspace, &root.join(path), bad(), cx);
    }
    let of_c = vec![
        problem(Severity::Hint, "a hint", 0),
        problem(Severity::Information, "a remark", 0),
        problem(Severity::Warning, "worse", 4),
        problem(Severity::Error, "worst", 7),
    ];
    publish(&workspace, &app.join("0-deck/c.card"), of_c, cx);

    let a = |line: u32, column: u32, severity: &str, message: &str| {
        json!({"path": app.join("a.card"), "line": line, "column": column, "severity": severity,
            "message": message, "source": "fake"})
    };
    let c = |line: u32, severity: &str, message: &str| {
        json!({"path": app.join("0-deck/c.card"), "line": line, "column": 3, "severity": severity,
            "message": message, "source": "fake"})
    };
    let none = json!({"errors": 0, "warnings": 0});
    let told = ask(&workspace, &app, "", cx).unwrap();
    let (first, second) = (
        a(1, 2, "error", "an error"),
        a(2, 1, "warning", "a warning"),
    );
    let expected = [
        first.clone(),
        c(8, "error", "worst"),
        second.clone(),
        c(5, "warning", "worse"),
    ];
    assert_eq!(told["problems"], json!(expected));
    assert_eq!((&told["left_out"], &told["unsaved"]), (&none, &json!([])));
    assert_eq!(notes(&told), [OTHERS]);
    assert!(!told.to_string().contains("secret"), "{told}");

    // One file, or a folder in it, by any path that leads there.
    let whole = app.join("a.card");
    for path in ["a.card", "./0-deck/../a.card", whole.to_str().unwrap()] {
        let told = ask(&workspace, &app, path, cx).unwrap();
        assert_eq!(told["problems"], json!([first, second]));
    }
    for (path, its) in [("0-deck/c.card", vec![NOT_OPEN]), ("in", vec![OTHERS])] {
        let told = ask(&workspace, &app, path, cx).unwrap();
        assert_eq!(told["problems"][0]["message"], "worst");
        assert_eq!(told["problems"].as_array().unwrap().len(), 2);
        assert_eq!(notes(&told), its);
    }
    // That something is elsewhere is not said.
    let secret = root.join("secret.card");
    for path in [
        "../secret.card",
        "secret-link.card",
        "up",
        "no",
        secret.to_str().unwrap(),
    ] {
        let why = ask(&workspace, &app, path, cx).unwrap_err();
        assert!(why.starts_with("There is no such file"), "{path}: {why}");
    }
    // The folder of a subagent.
    for (folder, is_there) in [("0-deck", true), ("in", true), ("..", false), ("up", false)] {
        let looked = look(&app, &app.join(folder), "", Vec::new());
        assert_eq!(looked.err().as_deref(), (!is_there).then_some(OUTSIDE));
    }
}

#[gpui::test]
fn what_is_not_saved_is_told_and_that_the_server_did_not_judge_it(cx: &mut TestAppContext) {
    let (folder, workspace, editor, cx) = open_cards("agent-unsaved", &["--diagnose"], cx);
    let app = folder.0.canonicalize().unwrap().join("app");
    wait_for_a(&workspace, &app, cx);
    type_in(&editor, "\u{1f600}", cx);
    let told = ask(&workspace, &app, "", cx).unwrap();
    assert_eq!(told["unsaved"], json!([app.join("a.card")]));
    // In characters, however the server counts them.
    assert_eq!(told["problems"][0]["column"], 3);
    assert_eq!(notes(&told), [NOT_YET, OTHERS]);
    let told = ask(&workspace, &app, "b.card", cx).unwrap();
    assert_eq!(
        (&told["unsaved"], &told["problems"]),
        (&json!([]), &json!([]))
    );
}

#[gpui::test]
fn a_great_many_problems_are_not_all_told(cx: &mut TestAppContext) {
    let (folder, workspace, _, cx) = open_cards("agent-problems-many", &[], cx);
    let app = folder.0.canonicalize().unwrap().join("app");
    let b = app.join("b.card");
    let mut all: Vec<_> = (0..3)
        .map(|at| problem(Severity::Warning, "w", at))
        .collect();
    let errors = MOST_LETTERS / 80;
    all.extend((0..errors as u32).map(|at| problem(Severity::Error, "e", at)));
    publish(&workspace, &b, all, cx);
    let told = ask(&workspace, &app, "", cx).unwrap();
    let problems = told["problems"].as_array().unwrap();
    assert!(problems.iter().all(|it| it["severity"] == "error"));
    assert!(problems.len() > 50 && problems.len() < errors);
    let left = json!({"errors": errors - problems.len(), "warnings": 3});
    assert_eq!(told["left_out"], left);

    // Long ones, of letters of several bytes. One that has no room is not passed over.
    let long = "\u{e9}".repeat(LONGEST_MESSAGE + 1);
    let mut all: Vec<_> = (0..60)
        .map(|at| problem(Severity::Error, &long, at))
        .collect();
    all[0].problem.source = Some(long.clone());
    all[0].problem.code = Some(long.clone());
    all.push(problem(Severity::Warning, "short", 0));
    all.push(problem(Severity::Error, &long[..2 * LONGEST_MESSAGE], 0));
    publish(&workspace, &b, all.clone(), cx);
    let told = ask(&workspace, &app, "b.card", cx).unwrap();
    let problems = told["problems"].as_array().unwrap();
    let length = |it: &Value| it.as_str().unwrap().chars().count();
    assert_eq!(length(&problems[0]["message"]), LONGEST_MESSAGE);
    assert_eq!(problems[0]["cut"], true);
    assert_eq!(length(&problems[0]["source"]), LONGEST_WORD);
    assert_eq!(length(&problems[0]["code"]), LONGEST_WORD);
    // The one that is as long as may be is whole.
    assert_eq!(problems[1].get("cut"), None);
    let letters: usize = problems
        .iter()
        .map(|it| it.to_string().chars().count())
        .sum();
    assert!(
        letters <= MOST_LETTERS && letters > MOST_LETTERS - 2000,
        "{letters}"
    );
    let left = json!({"errors": 61 - problems.len(), "warnings": 1});
    assert_eq!(told["left_out"], left);
    // With room for the short one, and not for the long one before it.
    if MOST_LETTERS - letters < 500 {
        all[1].problem.message.truncate(2 * (LONGEST_MESSAGE - 500));
    }
    publish(&workspace, &b, all, cx);
    assert_eq!(
        ask(&workspace, &app, "b.card", cx).unwrap()["left_out"],
        left
    );
}

#[gpui::test]
fn that_nobody_looked_is_said(cx: &mut TestAppContext) {
    let folder = TestFolder::new("agent-nobody", &["a.card"]);
    let root = folder.0.canonicalize().unwrap();
    {
        let (workspace, cx) = open_workspace(cx);
        for path in ["", "a.card"] {
            let told = ask(&workspace, &root, path, cx).unwrap();
            assert_eq!(notes(&told), [NOBODY]);
        }
    }
    let (folder, workspace, _, cx) = open_cards("agent-looks", &["--diagnose"], cx);
    let root = folder.0.canonicalize().unwrap();
    let app = root.join("app");
    wait_for_a(&workspace, &app, cx);
    // In no language of the server, and out of its project.
    fs::write(app.join("a.txt"), "").unwrap();
    cx.update(|_, cx| {
        let languages = cx.default_global::<crate::LanguageIdRegistry>();
        languages.register("test", "text", |it| it.ends_with(".txt").then_some(4));
    });
    fs::create_dir(root.join("lib")).unwrap();
    fs::write(app.join("a.none"), "").unwrap();
    for path in ["a.txt", "a.none"] {
        let told = ask(&workspace, &app, path, cx).unwrap();
        assert_eq!(notes(&told), [NOBODY], "{path}");
    }
    let told = ask(&workspace, &root.join("lib"), "", cx).unwrap();
    assert_eq!(notes(&told), [NOBODY]);
    let told = ask(&workspace, &app, "b.card", cx).unwrap();
    assert_eq!(notes(&told), [NOT_OPEN]);

    workspace.update(cx, |it, _| {
        it.language_servers[0].state = LanguageServerState::Starting;
    });
    let told = ask(&workspace, &app, "a.card", cx).unwrap();
    assert_eq!(notes(&told), ["is starting"]);
    let serial = workspace.update(cx, |it, _| {
        it.language_servers[0].state = LanguageServerState::Failed;
        it.language_servers[0].serial
    });
    let told = ask(&workspace, &root, "", cx).unwrap();
    assert_eq!(notes(&told), ["does not run", OTHERS]);
    workspace.update(cx, |it, cx| it.stop_language_server(serial, cx));
    let told = ask(&workspace, &app, "a.card", cx).unwrap();
    assert_eq!(notes(&told), ["stopped by the user"]);
    assert_eq!(told["problems"], json!([]));
}

#[gpui::test]
fn a_server_that_says_that_it_works_is_at_work_until_it_is_done(cx: &mut TestAppContext) {
    let args = ["--diagnose", "--work"];
    let (folder, workspace, editor, cx) = open_cards("agent-at-work", &args, cx);
    let app = folder.0.canonicalize().unwrap().join("app");
    wait_for_notes(&workspace, &app, "a.card", &[AT_WORK], cx);
    let told = ask(&workspace, &app, "", cx).unwrap();
    assert_eq!(notes(&told), [AT_WORK, OTHERS]);
    // It may never say that it is done.
    cx.executor().advance_clock(LONGEST_WORK);
    let told = ask(&workspace, &app, "a.card", cx).unwrap();
    assert_eq!(notes(&told), [FOR_LONG]);
    type_in(&editor, "!", cx);
    // Something else may begin when that is done.
    wait_for_notes(&workspace, &app, "a.card", &[AT_WORK], cx);
    cx.executor().advance_clock(BETWEEN_WORKS);
    wait_for_notes(&workspace, &app, "a.card", &[], cx);
    let told = ask(&workspace, &app, "a.card", cx).unwrap();
    assert_eq!(told["problems"], json!([]));
    // Files changed on disk, and it was not asked to check them yet.
    let now = cx.executor().now();
    workspace.update(cx, |it, _| it.language_servers[0].note_change(now));
    let told = ask(&workspace, &app, "a.card", cx).unwrap();
    assert_eq!(notes(&told), [NOT_CHECKED]);
    cx.executor().advance_clock(crate::checks_again::STILL * 2);
    wait_for_notes(&workspace, &app, "a.card", &[], cx);
}

#[gpui::test]
fn a_server_that_is_asked_is_at_work_until_it_answers(cx: &mut TestAppContext) {
    let args = ["--ask-diagnostics"];
    let (folder, workspace, editor, cx) = open_cards("agent-asked", &args, cx);
    let app = folder.0.canonicalize().unwrap().join("app");
    wait_for_notes(&workspace, &app, "a.card", &[], cx);
    type_in(&editor, "!", cx);
    // It is asked once the user stops typing.
    let told = ask(&workspace, &app, "a.card", cx).unwrap();
    assert_eq!(notes(&told), [AT_WORK]);
    cx.executor()
        .advance_clock(crate::asked_diagnostics::TYPING_PAUSE);
    wait_for_notes(&workspace, &app, "a.card", &[], cx);
    let told = ask(&workspace, &app, "a.card", cx).unwrap();
    assert_eq!(told["problems"], json!([]));
}

#[gpui::test]
fn what_was_found_before_a_change_is_told_as_such(cx: &mut TestAppContext) {
    // It publishes what it finds in a file that is opened, and answers of each text.
    let args = ["--diagnose", "--ask-diagnostics"];
    let (folder, workspace, editor, cx) = open_cards("agent-outdated", &args, cx);
    let app = folder.0.canonicalize().unwrap().join("app");
    wait_for_notes(&workspace, &app, "a.card", &[], cx);
    type_in(&editor, "x", cx);
    let ask_it = crate::asked_diagnostics::TYPING_PAUSE;
    cx.executor().advance_clock(ask_it);
    wait_for_notes(&workspace, &app, "a.card", &[OUTDATED], cx);
    // It publishes that nothing is wrong.
    type_in(&editor, "!", cx);
    cx.executor().advance_clock(ask_it);
    wait_for_notes(&workspace, &app, "a.card", &[], cx);
}

#[gpui::test]
fn a_file_is_of_the_nearer_of_two_projects(cx: &mut TestAppContext) {
    let (folder, workspace, _, cx) = open_cards("agent-nested", &["--diagnose"], cx);
    let app = folder.0.canonicalize().unwrap().join("app");
    fs::create_dir(app.join("deck")).unwrap();
    for name in ["cards.toml", "c.card"] {
        fs::write(app.join("deck").join(name), "one\ntwo\n").unwrap();
    }
    let roots = [("app", "cards/deck"), ("app/deck", "cards/deck")];
    expect_project_roots(&workspace, &roots, cx);
    let c = app.join("deck/c.card");
    workspace.update_in(cx, |it, window, cx| it.open_file(&c, window, cx));
    let of = workspace.clone();
    wait_until(&workspace, "the second server", cx, &|cx| {
        of.read_with(cx, |it, _| it.language_servers.len() == 2)
    });
    for path in ["deck/c.card", "a.card"] {
        wait_until(&workspace, path, cx, &|cx| {
            // They are to check the files written above, too, once that is a while ago.
            cx.executor().advance_clock(crate::checks_again::STILL);
            notes(&ask(&of, &app, path, cx).unwrap()).is_empty()
        });
    }
}
