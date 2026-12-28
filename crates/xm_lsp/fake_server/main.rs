//! A language server for the tests of `xm_lsp`: it does the least a server must, and what
//! its arguments tell it to do wrong.
//!
//! - `--refuse`: answers `initialize` with an error.
//! - `--crash`: prints a line on its standard error and exits with code 3 once greeted.
//! - `--flood`: first prints more on its standard error than a client keeps.
//! - `--garbage`: once greeted, prints something that is not a message, and stays.
//! - `--deaf`: answers neither `shutdown` nor `exit`.
//! - `--diagnose`: publishes diagnostics. For a document that is opened: an error and a
//!   warning in it, and one of each in a file beside it that nobody opened (`<uri>.other`).
//!   For a change that types `?`: three errors for the version before, then a warning for
//!   `<uri>.marker`. For a change that types `!`: none, for that version.
//! - `--ask-diagnostics`: it waits to be asked for diagnostics (`textDocument/diagnostic`).
//!   There are two in a document: `an error`, the one `--diagnose` publishes, and a warning
//!   `version <n>, refresh <n>` with the version it has and how many times it asked for a
//!   refresh; none of them once `!` was typed. Asked again when neither changed, it says so.
//!   When `~` was typed it answers late; when `%` was, it first says to ask again. When `@`
//!   is, it asks for a refresh. With `--log`, it writes what it is asked.
//! - `--ask-project`, with `--ask-diagnostics`: it can be asked about its whole project too
//!   (`workspace/diagnostic`). Then there is `an error` in each file of its folder that says
//!   `wrong` on disk. With `--hold`, it answers only once there is something new to say.
//! - `--work`: a client that says it can be told so is told that it starts to work when a document is
//!   opened, and that it is done when `!` was typed.
//! - `--between-files`: it says that what is wrong in a file depends on others.
//! - `--diagnose-beside`: when a document is opened, publishes for the `quiet.card` beside
//!   it an error with all that a diagnostic can have, and a warning far past its end. When
//!   `quiet.card` itself is opened, nothing, also with `--diagnose`: those two stay.
//! - `--diagnose-project`: publishes an error for the `cards.toml` beside a document, which
//!   is in none of its languages: when a document is opened, on the second and third
//!   characters of its second line; when one is changed, on those of its first line, but if
//!   `!` was typed, none, and if `=` was, the same as when it was opened.
//!
//! It answers `textDocument/hover` with where it was asked (`hover at <line>:<character>`
//! and a line of code): late on the second line of a document, and with nothing on the
//! third.
//!
//! It answers `textDocument/completion` with `zero()` (written as `zero`) and `zebra` (its
//! detail says where it was asked), in that order, late on the second line of a document.
//! Asked after a `.`, it puts `dot` before them, which replaces the `.` with `->dot` and
//! adds a line `# dot` at the top.
//!
//! - `--signatures`: it answers `textDocument/signatureHelp`, and wants to be asked after
//!   `(` and, in a call, after `,`. Asked on the first line, it gives `deal(cards, to)`,
//!   which says where it was asked, and `deal(all)`: before the seventh character at the
//!   first parameter, after it at the second, and further on nothing. On
//!   the second line it refuses.
//!
//! It answers `textDocument/definition` by the line it is asked on: on the first, a place
//! in `b.card` beside a document called `a.card`; on the second, a place in the document
//! and one in `b.card`; on any other, none.
//!
//! It answers `textDocument/implementation` on the first line with the second line of the
//! document and the start of the `b.card` beside it, and on any other with none; and
//! `textDocument/typeDefinition` on the first line with a link to the fifth character of
//! that `b.card`, and on any other with nothing.
//! - `--no-implementations`: it does not say it answers either.
//!
//! - `--highlights`: it answers `textDocument/documentHighlight`: asked on the first two
//!   lines, with the first three characters of the first, as written, and of the second,
//!   as read; on any other, with nothing.
//!
//! - `--outline`: it answers `textDocument/documentSymbol` with a tree: `Deck`, a class that
//!   is the first two lines and says how many times it was asked (`asked 2`), with `two`
//!   in it, a method that is the first three characters of the second line; and `last`, a
//!   variable that is the start of the third line, given first.
//!
//! - `--calls`: it gives the call hierarchy. Asked what is at a place, it answers a function
//!   named `one` there, or nothing on the third line. The calls made to a function named
//!   `x` are those of `caller of x`, written at the start of the second line of its file,
//!   and those `x` makes are to `callee of x`, written there too; a name that has three
//!   `of` has no calls. Each says how many times calls were asked for (`asked 2`).
//! - `--types`: it gives the type hierarchy, as `--calls` does that of calls: a type named
//!   `one` where it is asked, or nothing on the third line; the types made from `x` are
//!   `subtype of x`, and `x` is made from `supertype of x`; a name that has three `of` has
//!   neither.
//! - `--lenses`: it gives code lenses, and what they say later. Those of a document are
//!   three: above the first line, `asked N`, with how many times lenses were asked for,
//!   which runs `fake.write` to write `lens `; above the second, one that says nothing
//!   until it is resolved, when it is `Later` and writes `late `; and there too `Foreign`,
//!   whose command is not one of the server's. Asked to hover on the eighth line, it asks
//!   the client to ask for the lenses again. `fake.write` is run as with `--actions`. A
//!   client that said what it can do under `experimental` gets a fourth lens above the
//!   second line that says it back: `told {...}`.
//! - `--semantic`: it tells semantic tokens, of the kinds `type`, `lifetime` (which is not
//!   of the protocol) and `function`. Asked for those of a document, it says that the
//!   first three characters of the first line are a type, the first three of the second
//!   a lifetime, and, from the second time it is asked, that the two after the fourth of
//!   the first line are a function (only one, from the third time). Asked to hover on the seventh line, it asks the
//!   client to ask for the tokens again. With `--semantic-busy` it gives up the first
//!   time it is asked, as one whose state changed.
//!   With `--semantic-modifiers` its kinds are `variable`, `lifetime` and `function`, and it
//!   tells what else a token is: `declaration`, `readonly` and `deprecated`. Its tokens
//!   are then always the same: the first character of the first line is a variable that
//!   is `readonly`, the two after it a variable; the first two of the second line a
//!   function that is declared and deprecated, and the third a deprecated lifetime.
//! - `--inlay`: it answers `textDocument/inlayHint` with `: Card` after the third character
//!   of the first line, and `to:`, in two parts and with space after it, at the start of
//!   the second, of which it says how many times it was asked (`asked 2`). Asked to
//!   hover on the sixth line, it asks the client to ask for the hints again. With
//!   `--inlay-busy` it gives up the first time it is asked, as one whose state changed.
//!
//! It answers `textDocument/references` by the line it is asked on: on the first, the first
//! three characters of the `b.card` beside a document called `a.card`, those of the second
//! line of the document, and those of its first line, in that order, the last only if the
//! declaration is asked for; on the second, it refuses; on any other, none.
//! - `--no-references`: it does not say it answers that.
//!
//! It answers `textDocument/formatting`, a little late, with two changes, the second
//! first: `// ` before the first line, or `//2 ` if asked to indent with two spaces, and
//! the first two characters of the second line taken away. Running in a folder called
//! `broken` it refuses, and in one called `deaf` it never answers.
//!
//! It renames: asked to prepare it on the first line, the name is `one`, its first three
//! characters; on the second, it refuses (`not yours to rename`); on any other, nothing.
//! A rename, answered a little late, replaces the first three characters of the document
//! and of the `b.card` beside it, but to `bad` it refuses. To `many`, also of `many0.card`
//! to `many9.card` there.
//!
//! It answers `workspace/symbol` with those of `one_<folder>`, `two_<folder>` and `shared`
//! that have the query in their name, all in the `a.card` of the folder it runs in, whose
//! name is `<folder>`. It does it by that name: in `lib`, in the newer form, `shared` with
//! only its file; in `broken`, it refuses; in `deaf`, it never answers. A query that
//! starts with `late` is answered late, as if it were without that.
//! - `--no-symbols`: it does not say it answers `workspace/symbol`.
//! - `--fold`: it answers `textDocument/foldingRange`, with the third and fourth lines and,
//!   given first, from the first line to as many lines after it as times it was asked. In
//!   a folder called `broken` it refuses.
//! - `--actions`: it answers `textDocument/codeAction`. Asked about a place that starts on
//!   the first line: `Not here`, which is disabled; `A command`, its command `fake.write`
//!   alone, to write `cmd ` at the start of the document; `Later`, without its changes:
//!   resolved, it makes the first three characters `LAT` and then has `fake.write` write
//!   `then `; `Stale`, the command to write `stale`; `Foreign`, whose command is not one of
//!   the server's; `Shout`, which makes the first three characters of the document and of
//!   the `b.card` beside it `ONE`; then, for each diagnostic it is given, `Mend <about>`,
//!   preferred, which writes `mended` over it, `<about>` being what the diagnostic was
//!   published with for the server alone (`data`). On the second line it refuses; on any
//!   other, nothing. Asked only for source actions, it offers `Shout`, which is none, and
//!   two that make the first three characters `org` (`Organize`) and `all` (`Mend all`). It runs `fake.write` by asking the client to make the change
//!   (`workspace/applyEdit`), for a version the document never had if the text is `stale`,
//!   and fails (`not written: <why>`) if the client says it was not made.
//! - `--file-operations`: it wants to know of `.card` files and of folders that are renamed.
//!   Asked before, it wants the first three characters of `a.card` and `b.card` beside the
//!   file (by the names they have then) to be `new`; but for a folder nothing, to `bad.card`
//!   it refuses, and to `late.card` it says nothing.
//! - `--watch`: it registers to be told of the `.card` files that change on disk, and of
//!   `cards.toml`, and no longer wants to be once `last.card` is created.
//! - `--ask-settings`: it asks for its settings, once greeted and each time it is told that
//!   they changed: the sections `cards.size`, `cards` and `nobody.has`, and all of them. With
//!   `--log`, it writes a line with what was `answered`, and whether the client said that it
//!   can be asked (`offered`).
//! - `--no-rename`: it does not say it renames.
//! - `--no-prepare`: it does not say it answers `textDocument/prepareRename`.
//! - `--log=<file>`: writes each `textDocument/` and `workspace/` notification it is sent to
//!   the end of that file, as a line of JSON.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{self, BufReader, Write};
use std::time::Duration;
use std::{env, process, thread};

use serde_json::{Value, json};
use xm_process::{read_frame, write_frame};

fn send(message: Value) {
    let mut stdout = io::stdout().lock();
    write_frame(&mut stdout, message.to_string().as_bytes()).expect("the client reads");
    stdout.flush().expect("the client reads");
}

/// A diagnostic on `line`, from `start` to `end`.
fn diagnostic(line: u32, start: u32, end: u32, severity: u32, message: &str) -> Value {
    let range = json!({
        "start": {"line": line, "character": start},
        "end": {"line": line, "character": end},
    });
    // `data` is for the server alone: it is given back with a question about the diagnostic.
    let data = json!({"about": message});
    json!({"range": range, "severity": severity, "source": "fake", "message": message, "data": data})
}

fn publish(uri: &Value, version: Option<i64>, diagnostics: Value) {
    let mut params = json!({"uri": uri, "diagnostics": diagnostics});
    if let Some(version) = version {
        params["version"] = json!(version);
    }
    let method = "textDocument/publishDiagnostics";
    send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
}

/// What `--diagnose` says about a document notification.
fn diagnose(method: &str, params: &Value) {
    let document = &params["textDocument"];
    let (uri, version) = (&document["uri"], document["version"].as_i64());
    let beside = |suffix: &str| json!(format!("{}{suffix}", uri.as_str().unwrap_or_default()));
    let error = diagnostic(0, 1, 3, 1, "an error");
    let warning = diagnostic(1, 0, 2, 2, "a warning");
    match (method, params["contentChanges"][0]["text"].as_str()) {
        ("textDocument/didOpen", _) => {
            publish(uri, version, json!([warning, error]));
            publish(&beside(".other"), None, json!([error, warning]));
        }
        ("textDocument/didChange", Some("?")) => {
            publish(
                uri,
                version.map(|version| version - 1),
                json!([error, error, error]),
            );
            publish(&beside(".marker"), None, json!([warning]));
        }
        ("textDocument/didChange", Some("!")) => publish(uri, version, json!([])),
        _ => {}
    }
}

/// What `--diagnose-beside` says when the document at `uri` is opened.
fn diagnose_beside(uri: &Value) {
    let uri = uri.as_str().unwrap_or_default();
    let (folder, name) = uri.rsplit_once('/').unwrap_or_default();
    if name == "quiet.card" {
        return;
    }
    let mut error = diagnostic(1, 0, 2, 1, "an error");
    error["code"] = json!(308);
    error["codeDescription"] = json!({"href": "https://example.com/308"});
    error["tags"] = json!([1]);
    let place = json!({"uri": uri, "range": error["range"]});
    // One is in no file.
    let nowhere = json!({"uri": "fake:/deck", "range": error["range"]});
    error["relatedInformation"] = json!([
        {"location": nowhere, "message": "made up"},
        {"location": place, "message": "because of this"},
    ]);
    let warning = diagnostic(90, 5, 9, 2, "a warning");
    let quiet = json!(format!("{folder}/quiet.card"));
    publish(&quiet, None, json!([error, warning]));
}

/// What `--diagnose-project` says about a document notification.
fn diagnose_project(method: &str, params: &Value) {
    let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
    let (folder, _) = uri.rsplit_once('/').unwrap_or_default();
    let error = |line: u32| json!([diagnostic(line, 1, 3, 1, "no such key")]);
    let found = match (method, params["contentChanges"][0]["text"].as_str()) {
        ("textDocument/didOpen", _) | ("textDocument/didChange", Some("=")) => error(1),
        ("textDocument/didChange", Some("!")) => json!([]),
        ("textDocument/didChange", _) => error(0),
        _ => return,
    };
    publish(&json!(format!("{folder}/cards.toml")), None, found);
}

/// What `--ask-diagnostics` knows.
#[derive(Default)]
struct Waiting {
    /// The version of each document, by its address, and what was typed last in it.
    documents: HashMap<String, (i64, String)>,
    refreshes: u32,
}

impl Waiting {
    fn told(&mut self, method: &str, params: &Value) {
        let document = &params["textDocument"];
        let typed = params["contentChanges"][0]["text"].as_str();
        if ["textDocument/didOpen", "textDocument/didChange"].contains(&method) {
            let version = document["version"].as_i64().unwrap_or_default();
            let known = (version, typed.unwrap_or_default().to_owned());
            let uri = document["uri"].as_str().unwrap_or_default();
            self.documents.insert(uri.to_owned(), known);
        }
        if typed == Some("@") {
            self.refreshes += 1;
            let id = format!("r{}", self.refreshes);
            send(json!({"jsonrpc": "2.0", "id": id, "method": "workspace/diagnostic/refresh"}));
        }
    }

    fn answer(&mut self, id: &Value, params: &Value) {
        let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
        let (version, typed) = self.documents.get_mut(uri).expect("it is open");
        if typed == "~" {
            thread::sleep(Duration::from_millis(300));
        }
        if typed == "%" {
            typed.clear();
            let error =
                json!({"code": -32802, "message": "busy", "data": {"retriggerRequest": true}});
            send(json!({"jsonrpc": "2.0", "id": id, "error": error}));
            return;
        }
        let state = format!("version {version}, refresh {}", self.refreshes);
        let found = match typed == "!" {
            true => json!([]),
            false => json!([
                diagnostic(0, 1, 3, 1, "an error"),
                diagnostic(0, 0, 1, 2, &state)
            ]),
        };
        let result = match params["previousResultId"] == state.as_str() {
            true => json!({"kind": "unchanged", "resultId": state}),
            false => json!({"kind": "full", "resultId": state, "items": found}),
        };
        send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }
}

/// The reports about the project at `root`, whose files are in the current folder, for a
/// client that holds what is in `params`; and whether any says something new.
fn project_reports(root: &Value, params: &Value) -> (Vec<Value>, bool) {
    let held = params["previousResultIds"].as_array().expect("it says so");
    let mut held: HashMap<&str, &Value> = held
        .iter()
        .map(|it| (it["uri"].as_str().unwrap_or_default(), &it["value"]))
        .collect();
    let (mut reports, mut is_news) = (Vec::new(), false);
    for file in env::current_dir().unwrap().read_dir().unwrap().flatten() {
        let text = std::fs::read_to_string(file.path()).unwrap_or_default();
        if !text.contains("wrong") {
            continue;
        }
        let name = file.file_name().to_string_lossy().into_owned();
        let uri = format!("{}/{name}", root.as_str().unwrap_or_default());
        let report = match held.remove(uri.as_str()) == Some(&json!(text)) {
            true => json!({"kind": "unchanged", "uri": uri, "version": null, "resultId": text}),
            false => {
                is_news = true;
                let items = [diagnostic(0, 1, 3, 1, "an error")];
                json!({"kind": "full", "uri": uri, "version": null, "resultId": text, "items": items})
            }
        };
        reports.push(report);
    }
    // Those that were mended.
    for uri in held.keys() {
        is_news = true;
        reports.push(json!({"kind": "full", "uri": uri, "version": null, "items": []}));
    }
    (reports, is_news)
}

fn main() {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let told = |argument: &str| arguments.iter().any(|given| given == argument);
    if told("--flood") {
        let line = "a line of the log that nobody will read\n";
        let mut stderr = io::stderr().lock();
        for _ in 0..(100 * 1024 / line.len()) {
            stderr.write_all(line.as_bytes()).unwrap();
        }
    }

    let log = arguments
        .iter()
        .find_map(|given| given.strip_prefix("--log="));
    let log = log.map(|file| OpenOptions::new().create(true).append(true).open(file));
    let mut log = log.map(|file| file.expect("the log can be written"));

    let mut stdin = BufReader::new(io::stdin().lock());
    let mut root = Value::Null;
    // What the client said it can do beyond the protocol.
    let mut experimental = Value::Null;
    let mut offered = Value::Null;
    // Whether the client can be told of its work.
    let mut is_told_of_work = false;
    // How many times the symbols of a document were asked for.
    let mut outlines = 0;
    // How many times the inlay hints of a document were asked for.
    let mut inlays = 0;
    // How many times the code lenses of a document were asked for.
    let mut lenses = 0;
    // How many times the calls of a function were asked for.
    let mut calls = 0;
    // How many times the semantic tokens of a document were asked for.
    let mut tokens = 0;
    let mut shut_down = false;
    let mut waiting = Waiting::default();
    // How many times it was asked what can be folded.
    let mut folds_asked = 0;
    // The commands it is running, each by the id of the change it asked the client for;
    // and how many it has run.
    let mut executing: HashMap<String, Value> = HashMap::new();
    let mut executed = 0;
    // The question about the project that has no answer yet.
    let mut held: Option<(Value, Value)> = None;
    while let Ok(Some(body)) = read_frame(&mut stdin) {
        let message: Value = serde_json::from_slice(&body).expect("the client sends JSON");
        let id = message["id"].clone();
        let method = message["method"].as_str();
        // What it is told, not what it is asked: a question has an id.
        let about_files =
            |method: &str| method.starts_with("textDocument/") || method.starts_with("workspace/");
        let notified = id.is_null() && method.is_some_and(about_files);
        let asked = matches!(
            method,
            Some("textDocument/diagnostic" | "workspace/diagnostic")
        );
        if method == Some("workspace/diagnostic") {
            held = Some((id.clone(), message["params"].clone()));
        }
        if let (Some(log), true) = (&mut log, notified || asked) {
            // In one piece: whoever reads the log never finds half a line.
            let line = format!("{message}\n");
            log.write_all(line.as_bytes())
                .expect("the log can be written");
        }
        let uri = message["params"]["textDocument"]["uri"].as_str();
        let is_quiet = uri.is_some_and(|uri| uri.ends_with("/quiet.card"));
        let stays_quiet = told("--diagnose-beside") && is_quiet;
        if let (true, Some(method)) = (told("--diagnose") && !stays_quiet, method) {
            diagnose(method, &message["params"]);
        }
        if let (true, Some(method)) = (told("--ask-diagnostics"), method) {
            waiting.told(method, &message["params"]);
        }
        let line = message["params"]["position"]["line"].as_u64();
        if told("--lenses") && method == Some("textDocument/hover") && line == Some(7) {
            let refresh = "workspace/codeLens/refresh";
            send(json!({"jsonrpc": "2.0", "id": "lenses", "method": refresh}));
        }
        if told("--semantic") && method == Some("textDocument/hover") && line == Some(6) {
            let refresh = "workspace/semanticTokens/refresh";
            send(json!({"jsonrpc": "2.0", "id": "tokens", "method": refresh}));
        }
        if told("--inlay") && method == Some("textDocument/hover") && line == Some(5) {
            let refresh = "workspace/inlayHint/refresh";
            send(json!({"jsonrpc": "2.0", "id": "hints", "method": refresh}));
        }
        if told("--work") && is_told_of_work {
            let typed = message["params"]["contentChanges"][0]["text"].as_str();
            let kinds: &[&str] = match (method, typed) {
                (Some("textDocument/didOpen"), _) => &["begin", "report"],
                (Some("textDocument/didChange"), Some("!")) => &["end"],
                _ => &[],
            };
            if kinds.len() > 1 {
                let create = "window/workDoneProgress/create";
                send(json!({"jsonrpc": "2.0", "id": "work", "method": create,
                    "params": {"token": "look"}}));
            }
            for kind in kinds {
                let value = json!({"kind": kind, "title": "looks"});
                send(json!({"jsonrpc": "2.0", "method": "$/progress",
                    "params": {"token": "look", "value": value}}));
            }
        }
        if told("--diagnose-beside") && method == Some("textDocument/didOpen") {
            diagnose_beside(&message["params"]["textDocument"]["uri"]);
        }
        if let (true, Some(method)) = (told("--diagnose-project"), method) {
            diagnose_project(method, &message["params"]);
        }
        if let Some((question, params)) = &held {
            let (reports, is_news) = project_reports(&root, params);
            if is_news || !told("--hold") {
                let result = json!({"items": reports});
                send(json!({"jsonrpc": "2.0", "id": question, "result": result}));
                held = None;
            }
        }
        let asks = matches!(
            method,
            Some("initialized" | "workspace/didChangeConfiguration")
        );
        if told("--ask-settings") && asks {
            let items = json!([
                {"scopeUri": root, "section": "cards.size"},
                {"section": "cards"},
                {"section": "nobody.has"},
                {},
            ]);
            send(
                json!({"jsonrpc": "2.0", "id": "s1", "method": "workspace/configuration", "params": {"items": items}}),
            );
        }
        if let (Some(log), None, true) = (&mut log, method, id == "s1") {
            let line = json!({"answered": message["result"], "offered": offered});
            log.write_all(format!("{line}\n").as_bytes())
                .expect("the log can be written");
        }
        match method {
            Some("initialize") if told("--refuse") => {
                send(
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": 7, "message": "not today"}}),
                );
            }
            Some("initialize") => {
                root = message["params"]["rootUri"].clone();
                offered = message["params"]["capabilities"]["workspace"]["configuration"].clone();
                is_told_of_work =
                    message["params"]["capabilities"]["window"]["workDoneProgress"] == true;
                experimental = message["params"]["capabilities"]["experimental"].clone();
                let folder = env::current_dir().unwrap();
                let rename = match (told("--no-rename"), told("--no-prepare")) {
                    (true, _) => json!(false),
                    (false, true) => json!(true),
                    (false, false) => json!({"prepareProvider": true}),
                };
                let filters = json!({"filters": [
                    {"scheme": "file", "pattern": {"glob": "**/*.card", "matches": "file"}},
                    {"scheme": "file", "pattern": {"glob": "**", "matches": "folder"}},
                ]});
                let operations = match told("--file-operations") {
                    true => json!({"willRename": filters, "didRename": filters}),
                    false => json!({}),
                };
                let signatures = json!({"triggerCharacters": ["("], "retriggerCharacters": [","]});
                let mut result = json!({
                    "capabilities": {
                        "completionProvider": {"triggerCharacters": ["."]},
                        "definitionProvider": true,
                        "implementationProvider": !told("--no-implementations"),
                        "typeDefinitionProvider": !told("--no-implementations"),
                        "referencesProvider": !told("--no-references"),
                        "documentFormattingProvider": true,
                        "hoverProvider": true,
                        "renameProvider": rename,
                        "textDocumentSync": 2,
                        "workspaceSymbolProvider": !told("--no-symbols"),
                        "workspace": {"fileOperations": operations},
                    },
                    "serverInfo": {"name": "fake", "version": folder.to_string_lossy()},
                });
                if told("--lenses") {
                    result["capabilities"]["codeLensProvider"] = json!({"resolveProvider": true});
                    result["capabilities"]["executeCommandProvider"] =
                        json!({"commands": ["fake.write"]});
                }
                if told("--actions") {
                    result["capabilities"]["codeActionProvider"] = json!({"resolveProvider": true});
                    result["capabilities"]["executeCommandProvider"] =
                        json!({"commands": ["fake.write"]});
                }
                if told("--signatures") {
                    result["capabilities"]["signatureHelpProvider"] = signatures;
                }
                if told("--highlights") {
                    result["capabilities"]["documentHighlightProvider"] = json!(true);
                }
                if told("--outline") {
                    result["capabilities"]["documentSymbolProvider"] = json!(true);
                }
                if told("--types") {
                    result["capabilities"]["typeHierarchyProvider"] = json!(true);
                }
                if told("--calls") {
                    result["capabilities"]["callHierarchyProvider"] = json!(true);
                }
                if told("--semantic") {
                    result["capabilities"]["semanticTokensProvider"] = json!({
                        "legend": {
                            "tokenTypes": if told("--semantic-modifiers") {
                                ["variable", "lifetime", "function"]
                            } else {
                                ["type", "lifetime", "function"]
                            },
                            "tokenModifiers": if told("--semantic-modifiers") {
                                &["declaration", "readonly", "deprecated"][..]
                            } else {
                                &[]
                            },
                        },
                        "full": true,
                    });
                }
                if told("--inlay") {
                    result["capabilities"]["inlayHintProvider"] = json!(true);
                }
                if told("--fold") {
                    result["capabilities"]["foldingRangeProvider"] = json!(true);
                }
                if told("--ask-diagnostics") {
                    result["capabilities"]["diagnosticProvider"] = json!({
                        "identifier": "fake",
                        "interFileDependencies": told("--between-files"),
                        "workspaceDiagnostics": told("--ask-project"),
                    });
                }
                send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
                if told("--crash") {
                    eprintln!("the fake server crashes");
                    process::exit(3);
                }
            }
            Some("initialized") if told("--garbage") => {
                print!("this is not a message\r\n\r\n");
                io::stdout().flush().unwrap();
                loop {
                    thread::park();
                }
            }
            Some("initialized") => {
                if told("--watch") {
                    let options = json!({"watchers": [{"globPattern": "**/*.card"}, {"globPattern": "**/cards.toml"}]});
                    let method = "workspace/didChangeWatchedFiles";
                    let cards =
                        json!({"id": "cards", "method": method, "registerOptions": options});
                    send(
                        json!({"jsonrpc": "2.0", "id": "w1", "method": "client/registerCapability", "params": {"registrations": [cards]}}),
                    );
                }
                let client = message["params"].clone();
                send(
                    json!({"jsonrpc": "2.0", "method": "test/hello", "params": {"root": root, "initialized": client}}),
                );
                send(
                    json!({"jsonrpc": "2.0", "id": "q1", "method": "test/question", "params": [1, 2]}),
                );
            }
            Some("textDocument/diagnostic") => waiting.answer(&id, &message["params"]),
            Some("textDocument/hover") => {
                let position = &message["params"]["position"];
                let (line, character) = (&position["line"], &position["character"]);
                if line == 1 {
                    thread::sleep(Duration::from_millis(300));
                }
                let text = format!("hover at {line}:{character}\n```card\ncode\n```");
                let result = match line == 2 {
                    true => Value::Null,
                    false => json!({"contents": {"kind": "markdown", "value": text}}),
                };
                send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            Some("textDocument/completion") => {
                let position = &message["params"]["position"];
                let (line, character) = (&position["line"], position["character"].as_u64());
                if line == 1 {
                    thread::sleep(Duration::from_millis(300));
                }
                let character = character.unwrap_or_default();
                let mut items = vec![
                    json!({"label": "zebra", "sortText": "2", "detail": format!("at {line}:{character}")}),
                    json!({"label": "zero()", "sortText": "1", "insertText": "zero", "filterText": "zero"}),
                ];
                if message["params"]["context"]["triggerKind"] == 2 {
                    let dot = json!({"line": line, "character": character.saturating_sub(1)});
                    items.push(json!({
                        "label": "dot", "sortText": "0", "filterText": ".dot",
                        "textEdit": {"range": {"start": dot, "end": position}, "newText": "->dot"},
                        "additionalTextEdits": [{
                            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}},
                            "newText": "# dot\n",
                        }],
                    }));
                    // A snippet, which also comes with an edit before it.
                    items.push(json!({
                        "label": "snip", "sortText": "9", "filterText": ".snip",
                        "textEdit": {"range": {"start": dot, "end": position}, "newText": "(${1:a}, ${2:b})$0"},
                        "insertTextFormat": 2,
                        "additionalTextEdits": [{
                            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}},
                            "newText": "# snip\n",
                        }],
                    }));
                }
                let result = json!({"isIncomplete": false, "items": items});
                send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            Some("textDocument/signatureHelp") => {
                let position = &message["params"]["position"];
                let (line, character) = (&position["line"], position["character"].as_u64());
                let character = character.unwrap_or_default();
                let deal = json!({
                    "label": "deal(cards, to)",
                    "documentation": format!("Deals at {line}:{character}."),
                    "parameters": [
                        {"label": "cards", "documentation": "How many."},
                        {"label": [12, 14]},
                    ],
                });
                let all = json!({"label": "deal(all)", "parameters": [{"label": "all"}]});
                let help = |parameter: u32| json!({"signatures": [deal, all], "activeSignature": 0, "activeParameter": parameter});
                send(match (line.as_u64(), character) {
                    (Some(0), ..6) => json!({"jsonrpc": "2.0", "id": id, "result": help(0)}),
                    (Some(0), 6) => json!({"jsonrpc": "2.0", "id": id, "result": help(1)}),
                    (Some(1), _) => {
                        json!({"jsonrpc": "2.0", "id": id, "error": {"code": 9, "message": "no signatures today"}})
                    }
                    _ => json!({"jsonrpc": "2.0", "id": id, "result": null}),
                });
            }
            Some("textDocument/definition") => {
                let params = &message["params"];
                let here = params["textDocument"]["uri"].as_str().unwrap_or_default();
                let other = here.replace("a.card", "b.card");
                let at = |uri: &str, line: u32, character: u32| {
                    let position = json!({"line": line, "character": character});
                    json!({"uri": uri, "range": {"start": position, "end": position}})
                };
                let result = match params["position"]["line"].as_u64() {
                    Some(0) => at(&other, 1, 3),
                    Some(1) => json!([at(here, 2, 1), at(&other, 0, 0)]),
                    _ => Value::Null,
                };
                send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            Some(method @ ("textDocument/implementation" | "textDocument/typeDefinition")) => {
                let params = &message["params"];
                let here = params["textDocument"]["uri"].as_str().unwrap_or_default();
                let other = here.replace("a.card", "b.card");
                let range = |line: u32, character: u32| {
                    let position = json!({"line": line, "character": character});
                    json!({"start": position, "end": position})
                };
                let first = params["position"]["line"] == 0;
                let result = match (method, first) {
                    ("textDocument/implementation", true) => json!([
                        {"uri": here, "range": range(1, 0)},
                        {"uri": other, "range": range(0, 0)},
                    ]),
                    ("textDocument/implementation", false) => json!([]),
                    (_, true) => json!([{
                        "targetUri": other,
                        "targetRange": range(0, 0),
                        "targetSelectionRange": range(0, 4),
                    }]),
                    (_, false) => Value::Null,
                };
                send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            Some("textDocument/documentHighlight") => {
                let range = |line: u32| json!({"start": {"line": line, "character": 0}, "end": {"line": line, "character": 3}});
                let line = message["params"]["position"]["line"].as_u64();
                let result = match line {
                    Some(0 | 1) => {
                        json!([{"range": range(0), "kind": 3}, {"range": range(1), "kind": 2}])
                    }
                    _ => Value::Null,
                };
                send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            Some("textDocument/documentSymbol") => {
                outlines += 1;
                let range = |from: (u32, u32), to: (u32, u32)| {
                    json!({
                        "start": {"line": from.0, "character": from.1},
                        "end": {"line": to.0, "character": to.1},
                    })
                };
                let two = json!({
                    "name": "two", "kind": 6,
                    "range": range((1, 0), (1, 3)), "selectionRange": range((1, 1), (1, 3)),
                });
                let result = json!([
                    {
                        "name": "last", "kind": 13,
                        "range": range((2, 0), (2, 0)), "selectionRange": range((2, 0), (2, 0)),
                    },
                    {
                        "name": "Deck", "kind": 5, "detail": format!("asked {outlines}"),
                        "range": range((0, 0), (1, 3)), "selectionRange": range((0, 0), (0, 3)),
                        "children": [two],
                    },
                ]);
                send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            Some(method @ ("typeHierarchy/subtypes" | "typeHierarchy/supertypes")) => {
                let of = &message["params"]["item"];
                let name = of["name"].as_str().unwrap_or_default();
                let word = if method.ends_with("subtypes") {
                    "subtype"
                } else {
                    "supertype"
                };
                let range = json!({"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 3}});
                let item = json!({
                    "name": format!("{word} of {name}"), "kind": 5, "uri": of["uri"],
                    "range": range, "selectionRange": range,
                });
                let result = if name.matches(" of ").count() >= 3 {
                    json!([])
                } else {
                    json!([item])
                };
                send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            Some("textDocument/prepareCallHierarchy" | "textDocument/prepareTypeHierarchy") => {
                let params = &message["params"];
                let line = params["position"]["line"].as_u64().unwrap_or_default();
                let range = json!({"start": {"line": line, "character": 0}, "end": {"line": line, "character": 3}});
                let item = json!({
                    "name": "one", "kind": 12, "uri": params["textDocument"]["uri"],
                    "range": range, "selectionRange": range, "data": {"line": line},
                });
                let result = if line == 2 {
                    json!(null)
                } else {
                    json!([item])
                };
                send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            Some(method @ ("callHierarchy/incomingCalls" | "callHierarchy/outgoingCalls")) => {
                calls += 1;
                let of = &message["params"]["item"];
                let name = of["name"].as_str().unwrap_or_default();
                let incoming = method.ends_with("incomingCalls");
                let (word, other) = if incoming {
                    ("caller", "from")
                } else {
                    ("callee", "to")
                };
                let range = json!({"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 3}});
                let item = json!({
                    "name": format!("{word} of {name}"), "kind": 12, "uri": of["uri"],
                    "detail": format!("asked {calls}"),
                    "range": range, "selectionRange": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}},
                });
                let call = json!({other: item, "fromRanges": [range]});
                let result = if name.matches(" of ").count() >= 3 {
                    json!([])
                } else {
                    json!([call])
                };
                send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            Some("textDocument/codeLens") => {
                lenses += 1;
                let here = &message["params"]["textDocument"]["uri"];
                let range = |line: u32| json!({"start": {"line": line, "character": 0}, "end": {"line": line, "character": 3}});
                let write = json!({"title": format!("asked {lenses}"), "command": "fake.write", "arguments": [here, "lens "]});
                let foreign = json!({"title": "Foreign", "command": "editor.foreign"});
                let mut result = json!([
                    {"range": range(0), "command": write},
                    {"range": range(1), "data": here},
                    {"range": range(1), "command": foreign},
                ]);
                if !experimental.is_null() {
                    let told = json!({"title": format!("told {experimental}"), "command": ""});
                    let lens = json!({"range": range(1), "command": told});
                    result.as_array_mut().unwrap().push(lens);
                }
                send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            Some("codeLens/resolve") => {
                let mut lens = message["params"].clone();
                let here = lens["data"].clone();
                lens["command"] = json!({"title": "Later", "command": "fake.write", "arguments": [here, "late "]});
                send(json!({"jsonrpc": "2.0", "id": id, "result": lens}));
            }
            Some("textDocument/semanticTokens/full") => {
                tokens += 1;
                if told("--semantic-busy") && tokens == 1 {
                    let error = json!({"code": -32801, "message": "content modified"});
                    send(json!({"jsonrpc": "2.0", "id": id, "error": error}));
                    continue;
                }
                let mut data = vec![0, 0, 3, 0, 0];
                if told("--semantic-modifiers") {
                    data = vec![0, 0, 1, 0, 2, 0, 1, 2, 0, 0, 1, 0, 2, 2, 5, 0, 2, 1, 1, 4];
                } else if tokens > 1 {
                    data.extend([0, 4, if tokens > 2 { 1 } else { 2 }, 2, 0]);
                    data.extend([1, 0, 3, 1, 0]);
                } else {
                    data.extend([1, 0, 3, 1, 0]);
                }
                let result = json!({"data": data});
                send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            Some("textDocument/inlayHint") => {
                inlays += 1;
                if told("--inlay-busy") && inlays == 1 {
                    let error = json!({"code": -32801, "message": "content modified"});
                    send(json!({"jsonrpc": "2.0", "id": id, "error": error}));
                    continue;
                }
                let result = json!([
                    {"position": {"line": 0, "character": 3}, "label": ": Card", "kind": 1},
                    {
                        "position": {"line": 1, "character": 0}, "kind": 2, "paddingRight": true,
                        "label": [{"value": "to"}, {"value": ":"}],
                        "tooltip": format!("asked {inlays}"),
                    },
                ]);
                send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            Some("textDocument/references") => {
                let params = &message["params"];
                let here = params["textDocument"]["uri"].as_str().unwrap_or_default();
                let other = here.replace("a.card", "b.card");
                let at = |uri: &str, line: u32| {
                    let range = json!({"start": {"line": line, "character": 0}, "end": {"line": line, "character": 3}});
                    json!({"uri": uri, "range": range})
                };
                let mut places = vec![at(&other, 0), at(here, 1)];
                if params["context"]["includeDeclaration"] == true {
                    places.push(at(here, 0));
                }
                send(match params["position"]["line"].as_u64() {
                    Some(0) => json!({"jsonrpc": "2.0", "id": id, "result": places}),
                    Some(1) => {
                        json!({"jsonrpc": "2.0", "id": id, "error": {"code": 9, "message": "no references today"}})
                    }
                    _ => json!({"jsonrpc": "2.0", "id": id, "result": null}),
                });
            }
            Some("workspace/symbol") => {
                let folder = env::current_dir().unwrap();
                let name = folder.file_name().unwrap_or_default().to_string_lossy();
                let query = message["params"]["query"].as_str().unwrap_or_default();
                let query = match query.strip_prefix("late") {
                    Some(rest) => {
                        thread::sleep(Duration::from_millis(300));
                        rest
                    }
                    None => query,
                };
                let file = format!("{}/a.card", root.as_str().unwrap_or_default());
                let at = |line: u32| {
                    let position = json!({"line": line, "character": 2});
                    json!({"uri": file, "range": {"start": position, "end": position}})
                };
                let newer = name == "lib";
                let shared = match newer {
                    true => json!({"uri": file}),
                    false => at(2),
                };
                let all = [
                    json!({"name": format!("one_{name}"), "kind": 12, "location": at(0)}),
                    json!({"name": format!("two_{name}"), "kind": 5, "containerName": "deck", "location": at(1)}),
                    json!({"name": "shared", "kind": 13, "location": shared}),
                ];
                let fits = |symbol: &&Value| symbol["name"].as_str().unwrap().contains(query);
                let found: Vec<&Value> = all.iter().filter(fits).collect();
                match &*name {
                    "deaf" => {}
                    "broken" => send(
                        json!({"jsonrpc": "2.0", "id": id, "error": {"code": 9, "message": "no symbols today"}}),
                    ),
                    _ => send(json!({"jsonrpc": "2.0", "id": id, "result": found})),
                }
            }
            Some("textDocument/foldingRange") => {
                folds_asked += 1;
                let folder = env::current_dir().unwrap();
                let answer = match folder.file_name().is_some_and(|name| name == "broken") {
                    true => {
                        json!({"jsonrpc": "2.0", "id": id, "error": {"code": 9, "message": "no folding today"}})
                    }
                    false => json!({"jsonrpc": "2.0", "id": id, "result": [
                        {"startLine": 2, "endLine": 3},
                        {"startLine": 0, "endLine": folds_asked},
                    ]}),
                };
                send(answer);
            }
            Some("textDocument/codeAction") => {
                let params = &message["params"];
                let here = params["textDocument"]["uri"].as_str().unwrap_or_default();
                let write = |range: &Value, text: &str| json!([{"range": range, "newText": text}]);
                let name = json!({"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}});
                let shout = write(&name, "ONE");
                let both = json!({here: shout, here.replace("a.card", "b.card"): shout});
                let foreign = json!({"title": "x", "command": "editor.foreign"});
                let mut actions = vec![
                    json!({"title": "Not here", "edit": {"changes": both}, "disabled": {"reason": "no"}}),
                    json!({"title": "A command", "command": "fake.write", "arguments": [here, "cmd "]}),
                    json!({"title": "Later", "kind": "refactor", "data": here}),
                    json!({"title": "Stale", "command": "fake.write", "arguments": [here, "stale"]}),
                    json!({"title": "Foreign", "command": foreign}),
                    json!({"title": "Shout", "kind": "refactor.rewrite", "edit": {"changes": both}}),
                ];
                let only = params["context"]["only"][0].as_str().unwrap_or_default();
                if only.starts_with("source") {
                    let source = |title: &str, kind: &str, text: &str| {
                        let changes = json!({here: write(&name, text)});
                        json!({"title": title, "kind": kind, "edit": {"changes": changes}})
                    };
                    let organize = source("Organize", "source.organizeImports", "org");
                    let all = source("Mend all", "source.fixAll.fake", "all");
                    actions = vec![actions.pop().unwrap_or_default(), organize, all];
                }
                let none = Vec::new();
                let given = match only.starts_with("source") {
                    true => &none,
                    false => params["context"]["diagnostics"].as_array().unwrap_or(&none),
                };
                actions.extend(given.iter().map(|diagnostic| {
                    let title = format!("Mend {}", diagnostic["data"]["about"].as_str().unwrap_or("?"));
                    let changes = json!({here: write(&diagnostic["range"], "mended")});
                    json!({"title": title, "kind": "quickfix", "isPreferred": true, "diagnostics": [diagnostic], "edit": {"changes": changes}})
                }));
                send(match params["range"]["start"]["line"].as_u64() {
                    Some(0) => json!({"jsonrpc": "2.0", "id": id, "result": actions}),
                    Some(1) => {
                        json!({"jsonrpc": "2.0", "id": id, "error": {"code": 9, "message": "no actions today"}})
                    }
                    _ => json!({"jsonrpc": "2.0", "id": id, "result": null}),
                });
            }
            Some("codeAction/resolve") => {
                let mut action = message["params"].clone();
                let here = action["data"].as_str().unwrap_or_default().to_owned();
                let name = json!({"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}});
                // One it gave whole is as it was.
                if !here.is_empty() {
                    action["edit"] =
                        json!({"changes": {&here: [{"range": name, "newText": "LAT"}]}});
                    action["command"] = json!({"title": "Then", "command": "fake.write", "arguments": [here, "then "]});
                }
                send(json!({"jsonrpc": "2.0", "id": id, "result": action}));
            }
            Some("workspace/executeCommand") => {
                let arguments = &message["params"]["arguments"];
                let (uri, text) = (&arguments[0], arguments[1].as_str().unwrap_or_default());
                let start = json!({"line": 0, "character": 0});
                let edits = json!([{"range": {"start": start, "end": start}, "newText": text}]);
                let document = json!({"uri": uri, "version": 999});
                let edit = match text == "stale" {
                    true => {
                        json!({"documentChanges": [{"textDocument": document, "edits": edits}]})
                    }
                    false => json!({"changes": {uri.as_str().unwrap_or_default(): edits}}),
                };
                let question = format!("e{}", executing.len() + executed);
                executing.insert(question.clone(), id.clone());
                let params = json!({"label": "Write", "edit": edit});
                send(
                    json!({"jsonrpc": "2.0", "id": question, "method": "workspace/applyEdit", "params": params}),
                );
            }
            // The client made the change, or not: the command is done.
            None if executing.contains_key(id.as_str().unwrap_or_default()) => {
                let command = executing.remove(id.as_str().unwrap_or_default());
                executed += 1;
                let result = &message["result"];
                let why = result["failureReason"].as_str().unwrap_or("?");
                send(match result["applied"] == true {
                    true => json!({"jsonrpc": "2.0", "id": command, "result": null}),
                    false => {
                        json!({"jsonrpc": "2.0", "id": command, "error": {"code": 9, "message": format!("not written: {why}")}})
                    }
                });
            }
            Some("textDocument/formatting") => {
                thread::sleep(Duration::from_millis(100));
                let folder = env::current_dir().unwrap();
                match &*folder.file_name().unwrap_or_default().to_string_lossy() {
                    "deaf" => continue,
                    "broken" => {
                        send(
                            json!({"jsonrpc": "2.0", "id": id, "error": {"code": 9, "message": "no formatting today"}}),
                        );
                        continue;
                    }
                    _ => {}
                }
                let edit = |line: u32, characters: u32, text: &str| {
                    let start = json!({"line": line, "character": 0});
                    let end = json!({"line": line, "character": characters});
                    json!({"range": {"start": start, "end": end}, "newText": text})
                };
                let options = &message["params"]["options"];
                let comment = match options["insertSpaces"].as_bool() {
                    Some(true) => format!("//{} ", options["tabSize"]),
                    _ => "// ".to_owned(),
                };
                let result = json!([edit(1, 2, ""), edit(0, 0, &comment)]);
                send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            Some("textDocument/prepareRename") => {
                let name = json!({"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}});
                send(match message["params"]["position"]["line"].as_u64() {
                    Some(0) => {
                        json!({"jsonrpc": "2.0", "id": id, "result": {"range": name, "placeholder": "one"}})
                    }
                    Some(1) => {
                        json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": "not yours to rename"}})
                    }
                    _ => json!({"jsonrpc": "2.0", "id": id, "result": null}),
                });
            }
            Some("textDocument/rename") => {
                thread::sleep(Duration::from_millis(100));
                let params = &message["params"];
                let here = params["textDocument"]["uri"].as_str().unwrap_or_default();
                let range = json!({"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}});
                let edits = json!([{"range": range, "newText": params["newName"]}]);
                let mut changes = json!({here: edits, here.replace("a.card", "b.card"): edits});
                if params["newName"] == "many" {
                    for file in 0..10 {
                        changes[here.replace("a.card", &format!("many{file}.card"))] =
                            edits.clone();
                    }
                }
                send(match params["newName"] == "bad" {
                    true => {
                        json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": "bad is not a name"}})
                    }
                    false => {
                        json!({"jsonrpc": "2.0", "id": id, "result": {"changes": changes}})
                    }
                });
            }
            Some("workspace/willRenameFiles") => {
                let file = &message["params"]["files"][0];
                let name = |uri: &Value| uri.as_str().unwrap_or_default().to_string();
                let (old, new) = (name(&file["oldUri"]), name(&file["newUri"]));
                let (folder, _) = old.rsplit_once('/').unwrap_or_default();
                let range = json!({"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}});
                let edits = json!([{"range": range, "newText": "new"}]);
                let changes =
                    json!({format!("{folder}/a.card"): edits, format!("{folder}/b.card"): edits});
                let result = match old.ends_with(".card") {
                    true => json!({"changes": changes}),
                    false => Value::Null,
                };
                if new.ends_with("/bad.card") {
                    send(
                        json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": "bad is not a name"}}),
                    );
                } else if !new.ends_with("/late.card") {
                    send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
                }
            }
            Some("workspace/didChangeWatchedFiles") => {
                let changes = message["params"]["changes"].to_string();
                if changes.contains("last.card") {
                    let cards = json!({"id": "cards", "method": "workspace/didChangeWatchedFiles"});
                    send(
                        json!({"jsonrpc": "2.0", "id": "w2", "method": "client/unregisterCapability", "params": {"unregisterations": [cards]}}),
                    );
                }
            }
            Some("test/echo") => {
                send(json!({"jsonrpc": "2.0", "id": id, "result": message["params"]}));
            }
            Some("shutdown") if !told("--deaf") => {
                shut_down = true;
                send(json!({"jsonrpc": "2.0", "id": id, "result": null}));
            }
            Some("exit") if !told("--deaf") => process::exit(if shut_down { 0 } else { 1 }),
            // The answer to its question.
            None if id == "q1" => {
                send(
                    json!({"jsonrpc": "2.0", "method": "test/answer", "params": message["result"]}),
                );
            }
            _ => {}
        }
    }
    // The client closed its side without a word.
    process::exit(2);
}
