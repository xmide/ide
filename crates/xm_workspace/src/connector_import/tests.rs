use std::fs;

use super::*;
use crate::agents::tests::{machine, remove_machine};

/// The only server of a file that has `its` for it, called mine.
fn one(its: &str) -> Result<Importable, String> {
    let text = format!(r#"{{"mcpServers": {{"mine": {its}}}}}"#);
    let mut all = read_servers(&text).ok().unwrap().servers;
    assert_eq!(all.len(), 1);
    all.remove(0).server
}

/// The secrets with their values, which only a test looks at.
fn secrets(its: &Importable) -> Vec<(&str, Option<&str>)> {
    let all = its.secrets.iter();
    all.map(|(name, it)| (&**name, it.as_ref().map(Secret::expose)))
        .collect()
}

fn url(its: &Importable) -> Option<&str> {
    match &its.connector.server {
        Server::Http(it) | Server::Sse(it) => it.url.as_deref(),
        Server::Program { .. } => None,
    }
}

#[test]
fn the_servers_of_a_file_are_read_with_what_is_secret_apart() {
    let text = r#"{
        "inputs": [],
        "mcpServers": {
            "github": {
                "command": "npx", "args": ["-y", "server-github"], "timeout": 1000,
                "env": {"LOG": "1", "GITHUB_TOKEN": "hush"}
            },
            "mail": {
                "type": "http", "url": "https://example.com/mcp",
                "headers": {"Authorization": "Bearer hush"}
            },
            "old": {"type": "sse", "url": "https://example.com/sse"},
            "short": {"type": "streamable-http", "url": "https://example.com/mcp?api_key=hush&a=b"}
        }
    }"#;
    let file = read_servers(text).ok().unwrap();
    assert_eq!(file.unknown, ["inputs"]);
    let [github, mail, old, short] =
        [0, 1, 2, 3].map(|at| file.servers[at].server.as_ref().ok().unwrap());
    assert!(
        [github, mail, old, short]
            .iter()
            .all(|it| it.why_not().is_none())
    );
    assert_eq!(github.command(), ["npx", "-y", "server-github"]);
    assert_eq!(github.variables(), ["LOG=1"]);
    assert_eq!(secrets(github), [("GITHUB_TOKEN", Some("hush"))]);
    assert_eq!(github.unknown, ["timeout"]);
    assert_eq!(secrets(mail), [("Authorization", Some("Bearer hush"))]);
    assert_eq!(url(mail), Some("https://example.com/mcp"));
    assert!(matches!(old.connector.server, Server::Sse(_)));
    // As a whole, for what is after the ?.
    let whole = "https://example.com/mcp?api_key=hush&a=b";
    assert_eq!(
        (url(short), secrets(short)),
        (None, vec![(ADDRESS_SECRET, Some(whole))])
    );
    let shown = "https://example.com/mcp?api_key=(secret)&a=(secret)";
    assert_eq!(short.address.as_deref(), Some(shown));
    for its in [github, mail, old, short] {
        assert!(!its.texts().contains("hush"), "{}", its.texts());
        assert!(!format!("{:?}", its.connector).contains("hush"));
        // It is given to nobody until the user says so, and overrules nothing.
        assert!(its.connector.agents.is_empty() && its.connector.folder.is_none());
    }
}

#[test]
fn a_variable_that_is_not_shown_and_not_by_its_name_is_for_the_user_to_look_at() {
    for value in [
        "--require ./x.js --token=hush",
        "postgres://me:hush@host/db",
    ] {
        // Said also if there is more that is in the way.
        let its = format!(r#"{{"command": "${{A}}", "env": {{"NODE_OPTIONS": "{value}"}}}}"#);
        let its = one(&its).ok().unwrap();
        assert_eq!(secrets(&its), [("NODE_OPTIONS", Some(value))]);
        let why = its.why_not().unwrap();
        assert!(why.contains("the value of NODE_OPTIONS is not shown") && !why.contains("hush"));
    }
}

#[test]
fn a_key_is_kept_apart_by_how_it_begins_and_by_a_name_with_more_after_the_word() {
    // Made here, so that nobody who looks for keys finds one.
    let key = format!("ghp_{}", "hush".repeat(5));
    for (name, value) in [("GH", &*key), ("DB_PASSWORD_PROD", "hush")] {
        let its = format!(
            r#"{{"command": "a", "args": ["-p", "{key}", "-p{key}"], "env": {{"{name}": "{value}"}}}}"#
        );
        let its = one(&its).ok().unwrap();
        assert_eq!(secrets(&its), [(name, Some(value))]);
        assert!(!format!("{:?}", its.connector.server).contains(&format!("{name}\": \"")));
        let hidden = "(not shown: the beginning of a key looks like a secret)";
        assert_eq!(its.command(), ["a", "-p", hidden, hidden]);
        // What the name does not end with is looked at by the user.
        assert!(its.why_not().unwrap().contains(name) && !its.texts().contains("hush"));
    }
}

#[test]
fn a_variable_of_who_uses_the_file_is_never_filled_in() {
    // There is one of this name wherever the tests are run.
    let its = one(
        r#"{"command": "${HOME}/bin/mine", "args": ["${PATH:-/bin}", "Authorization:${AUTH}", "${}"],
            "env": {"AUTH": "${GITHUB_TOKEN}", "API_KEY": "", "A": "${PATH}", "LOG": "${L:-1}"}}"#,
    );
    let its = its.ok().unwrap();
    // The program is given AUTH, and fills it in by itself.
    let shown = ["${HOME}/bin/mine", "/bin", "Authorization:${AUTH}", "${}"];
    assert_eq!(its.command(), shown);
    assert_eq!(its.filled, ["PATH", "L"]);
    assert_eq!(its.stay, ["AUTH"]);
    assert_eq!(its.to_fill, ["${HOME}", "${PATH}", "${GITHUB_TOKEN}"]);
    assert_eq!(
        its.variables(),
        ["A=${PATH}", "AUTH=${GITHUB_TOKEN}", "LOG=1"]
    );
    assert_eq!(secrets(&its), [("API_KEY", None)]);
    assert!(
        its.why_not()
            .unwrap()
            .contains("${HOME}, a variable of the computer")
    );

    // As other programs write them, one in what is to be taken for another, and the program itself.
    let its = one(
        r#"{"command": "${BIN}", "args": ["${env:A}", "${input:my-key}", "${B:-${C}}", "${x:1}"],
            "env": {"BIN": "/bin/a", "TOKEN": "${env:TOKEN}"}}"#,
    );
    let its = its.ok().unwrap();
    assert_eq!(
        its.to_fill,
        ["${BIN}", "${env:A}", "${input:my-key}", "${B:-${C}"]
    );
    assert_eq!(its.command()[3..], ["${B:-${C}}", "${x:1}"]);
    assert_eq!(secrets(&its), [("TOKEN", None)]);

    // Where a secret has it the user is only asked for the secret.
    let its = one(r#"{"command": "a", "env": {"TOKEN": "x${TOKEN}"}}"#)
        .ok()
        .unwrap();
    assert_eq!(
        (secrets(&its), its.to_fill.len()),
        (vec![("TOKEN", None)], 0)
    );
    assert_eq!(
        its.why_not().unwrap(),
        "the file has no value for the secret TOKEN"
    );
    let its = one(r#"{"url": "https://${HOST}/?key=${KEY}", "headers": {"X-Key": "${K}"}}"#);
    let its = its.ok().unwrap();
    assert_eq!(url(&its), Some("https://${HOST}/?key=${KEY}"));
    assert!(its.stay.is_empty());
    assert_eq!(
        (secrets(&its), its.to_fill.len()),
        (vec![("X-Key", None)], 2)
    );
}

#[test]
fn what_cannot_be_taken_says_why_without_what_is_in_the_file() {
    let long = format!(r#"{{"command": "a", "args": ["{}"]}}"#, "x".repeat(LONGEST));
    // One that is not shown counts too, and of one that is larger still nothing is looked at.
    let hidden = |most| {
        format!(
            r#"{{"command": "a", "args": ["--key={}"]}}"#,
            ":".repeat(most)
        )
    };
    let (hidden, larger) = (hidden(LONGEST), hidden(900_000));
    for (its, why) in [
        ("1", "as a server"),
        ("{}", "what it starts"),
        (r#"{"type": "http"}"#, "its address"),
        (
            r#"{"type": "ws", "url": "wss://hush"}"#,
            "only stdio, http and sse",
        ),
        (r#"{"type": "hush"}"#, "only stdio"),
        (
            r#"{"command": "a", "url": "https://hush"}"#,
            "a command and an address",
        ),
        (r#"{"command": ["hush"]}"#, "command is not a text"),
        (r#"{"command": "a", "command": "hush"}"#, "command twice"),
        (r#"{"command": "a", "env": {"A": 1}}"#, "table of texts"),
        (
            r#"{"command": "a", "env": {"A": "hush", "A": "b"}}"#,
            "variables is there twice",
        ),
        (
            r#"{"url": "https://a.b", "headers": {"A": "hush", "A": "b"}}"#,
            "headers is there twice",
        ),
        (&long, "too long"),
        (&hidden, "too long"),
        (&larger, "too long"),
    ] {
        let told = one(its).err().expect(its);
        assert!(told.contains(why) && !told.contains("hush"), "{told}");
    }
    for (its, why) in [
        (
            r#"{"command": "a", "args": ["--api-key", "hush"]}"#,
            "argument 1 has what looks like",
        ),
        (r#"{"command": "bin/hush"}"#, "neither a whole path"),
        (r#"{"url": "https://me:hush@a.b"}"#, "a user or a password"),
        (r#"{"url": "file:///hush"}"#, "not one that starts with"),
        (
            r#"{"url": "https://a.b", "headers": {"X Y": "hush"}}"#,
            "that none can have",
        ),
        (
            r#"{"url": "https://a.b", "headers": {"X": "hush\n"}}"#,
            "a line break",
        ),
    ] {
        let told = one(its).expect(its).why_not().expect(its);
        assert!(told.contains(why) && !told.contains("hush"), "{told}");
    }
    let shown = one(r#"{"command": "a", "args": ["--api-key", "hush", "--key=hush", "b\u202e"]}"#);
    let shown = shown.ok().unwrap().command();
    let hidden = |name| format!("(not shown: {name} looks like a secret)");
    assert_eq!(
        shown[1..],
        [
            "--api-key",
            &hidden("--api-key"),
            &hidden("--key"),
            "b\u{fffd}"
        ]
    );
}

#[test]
fn a_file_that_is_no_list_of_servers_says_so() {
    let many = |count| {
        let all: Vec<_> = (0..count)
            .map(|it| format!(r#""s{it}": {{"command": "a"}}"#))
            .collect();
        format!(r#"{{"mcpServers": {{{}}}}}"#, all.join(","))
    };
    assert_eq!(read_servers(&many(MOST)).ok().unwrap().servers.len(), MOST);
    for (text, why) in [
        ("hush", "not JSON: line 1"),
        ("[]", "no mcpServers"),
        (r#"{"hush": 1}"#, "no mcpServers"),
        (r#"{"mcpServers": {}}"#, "has no servers"),
        (r#"{"mcpServers": ["hush"]}"#, "not a table"),
        (&many(500), "more than 50"),
    ] {
        let told = read_servers(text).err().expect(text);
        assert!(told.contains(why) && !told.contains("hush"), "{told}");
    }
}

#[test]
fn a_file_of_a_project_is_for_its_folder() {
    let folder = machine("connector-import");
    let work = folder.join("work");
    fs::create_dir_all(work.join("inside")).unwrap();
    let text = r#"{"mcpServers": {"a": {"command": "a"}}}"#;
    let of = |file: &str, here: Option<&Path>| {
        let file = folder.join(file);
        fs::write(&file, text).unwrap();
        read_file(&file, here).ok().unwrap().folder
    };
    let real = |it: &Path| Some(RealFolder::of(it).unwrap().path().to_path_buf());
    assert_eq!(of("work/inside/a.json", Some(&work)), real(&work));
    assert_eq!(of("work/.mcp.json", None), real(&work));
    fs::create_dir_all(work.join(".cursor")).unwrap();
    assert_eq!(of("work/.cursor/mcp.json", None), real(&work));
    assert_eq!(of("work/a.json", None), None);
    assert_eq!(of("a.json", Some(&work)), None);
    let large = folder.join("large.json");
    fs::write(&large, " ".repeat(1024 * 1024 + 1)).unwrap();
    assert!(
        read_file(&large, None)
            .err()
            .unwrap()
            .contains("too large to be a list of servers")
    );
    remove_machine(&folder);
}

#[test]
fn a_server_is_shown_as_the_file_has_it() {
    let its = one(
        r#"{"command": "a", "args": ["", "b c", "d\"e", "--f=${G}", "${H:-i}"],
            "env": {"G": "1 2", "KEY": "hush", "J": "k\nl"}}"#,
    );
    let shown = its.ok().unwrap().shown();
    let command = r#"a "" "b c" "d\"e" --f=${G} i"#;
    let key = "KEY=(not shown: it looks like a secret)";
    let all = [command, "G=\"1 2\"", "J=\"k\\nl\"", key];
    assert_eq!(shown, all);
    // An address with a secret in it has only the name of that.
    let its = one(r#"{"url": "https://a.example/b?key=hush", "headers": {"X-Key": "hush"}}"#);
    let shown = its.ok().unwrap().shown();
    assert_eq!(
        shown,
        ["https://a.example/b?key=(secret)", "X-Key: (not shown)"]
    );
    // Where it goes: the first has a letter of Cyrillic, and the second one that is not seen.
    for (written, reached) in [
        ("https://\u{430}.example/b", "https://xn--80a.example/b"),
        ("https://a.exam\u{ad}ple/b", "https://a.example/b"),
    ] {
        let its = one(&format!(r#"{{"url": "{written}"}}"#));
        assert_eq!(its.ok().unwrap().shown(), [reached]);
    }
}
