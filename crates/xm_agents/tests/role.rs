//! Reading the roles of agents. Those in `roles` were written for these tests after what each
//! tool documents (decision-128), with keys, comments and layouts of their own beside.

use std::fs;
use std::path::PathBuf;

use xm_agents::{RoleError, RoleFile, RoleFormat, RoleValue};

const CLAUDE: &str = include_str!("roles/claude.md");
const CODEX: &str = include_str!("roles/codex.toml");
const OPENCODE: &str = include_str!("roles/opencode.md");
const OPENCODE_V1: &str = include_str!("roles/opencode-v1.md");
const COPILOT: &str = include_str!("roles/copilot.agent.md");

fn read(text: &str, format: RoleFormat) -> RoleFile {
    let role = RoleFile::parse(text.into(), format).unwrap();
    assert_eq!(role.text(), text);
    role
}

fn markdown(text: &str) -> RoleFile {
    read(text, RoleFormat::Markdown)
}

fn refused(text: impl Into<String>, format: RoleFormat) -> String {
    RoleFile::parse(text.into(), format)
        .unwrap_err()
        .to_string()
}

fn keys(role: &RoleFile) -> Vec<&str> {
    role.fields().iter().map(|field| &*field.key).collect()
}

fn text(text: &str) -> RoleValue {
    RoleValue::Text(text.into())
}

fn other(text: &str) -> RoleValue {
    RoleValue::Other(text.into())
}

fn list<const N: usize>(items: [RoleValue; N]) -> RoleValue {
    RoleValue::List(items.into())
}

fn table<const N: usize>(entries: [(&str, RoleValue); N]) -> RoleValue {
    RoleValue::Table(entries.map(|(key, value)| (key.into(), value)).into())
}

/// What is written for the value of `key`.
fn written<'a>(role: &'a RoleFile, key: &str) -> Option<&'a str> {
    let field = role.fields().iter().find(|field| field.key == key).unwrap();
    field.at.clone().map(|at| &role.text()[at])
}

/// The file with `value` written for `key`, in the place of what is there.
fn with(role: &RoleFile, key: &str, value: &str) -> String {
    let field = role.fields().iter().find(|field| field.key == key).unwrap();
    let mut text = role.text().to_owned();
    text.replace_range(field.at.clone().unwrap(), value);
    text
}

#[test]
fn a_role_of_claude_is_read_with_all_that_is_in_it() {
    let role = markdown(CLAUDE);

    assert_eq!(
        keys(&role),
        [
            "name",
            "description",
            "tools",
            "disallowedTools",
            "model",
            "permissionMode",
            "maxTurns",
            "color",
            "omitClaudeMd",
            "mcpServers",
            "hooks",
            "experimental",
            "owner",
        ]
    );
    let value = |key| role.value(key).unwrap().clone();
    assert_eq!(value("name"), text("schema-reviewer"));
    let description =
        "Reviews changes to the tables of the shop. Use it after a migration was written.";
    assert_eq!(value("description"), text(description));
    assert_eq!(value("tools"), text("Read, Grep, Glob, Bash"));
    assert_eq!(
        value("disallowedTools"),
        list([text("Write"), text("Edit")])
    );
    assert_eq!(value("maxTurns"), other("12"));
    assert_eq!(value("omitClaudeMd"), RoleValue::Flag(true));
    let server = table([
        ("type", text("stdio")),
        ("command", text("sample-db-server")),
        ("args", list([text("--read-only"), text("--port=0")])),
    ]);
    let servers = list([text("tickets"), table([("sample-db", server)])]);
    assert_eq!(value("mcpServers"), servers);
    let hook = table([
        ("type", text("command")),
        ("command", text("./scripts/only-select.sh")),
    ]);
    let matched = table([("matcher", text("Bash")), ("hooks", list([hook]))]);
    let hooks = table([("PreToolUse", list([matched]))]);
    assert_eq!(value("hooks"), hooks);
    assert_eq!(value("owner"), text("the shop's team"));
    assert_eq!(role.value("nothing"), None);

    // The instructions as they are, with what looks like a header in them.
    let body = role.body().unwrap();
    assert!(
        body.starts_with("\nYou review migrations.\n\n---\n"),
        "{body}"
    );
    assert!(body.contains("what is lost.   \n"), "{body}");
    assert!(body.ends_with("name: not-a-field\n```\n"), "{body}");
}

#[test]
fn a_role_of_codex_is_read_with_all_that_is_in_it() {
    let role = read(CODEX, RoleFormat::Toml);

    assert_eq!(
        keys(&role),
        [
            "name",
            "description",
            "nickname_candidates",
            "model",
            "model_reasoning_effort",
            "developer_instructions",
            "reviewed",
            "budget",
            "features",
            "skills",
        ]
    );
    let value = |key| role.value(key).unwrap().clone();
    assert_eq!(value("name"), text("slow-finder"));
    assert_eq!(
        value("nickname_candidates"),
        list([text("Snail"), text("Tortoise")])
    );
    assert_eq!(
        value("developer_instructions"),
        text(
            "Measure before you say anything.\nGive the file and the line: \"src/a.rs:10\".\n\n\
             - No change to the code.\n"
        )
    );
    assert_eq!(value("reviewed"), other("2026-12-26"));
    assert_eq!(value("budget"), other("1_000"));
    let features = [
        ("shell_tool", RoleValue::Flag(true)),
        ("apps", RoleValue::Flag(false)),
    ];
    assert_eq!(value("features"), table(features));
    let skill = |path, is_enabled| {
        table([
            ("path", text(path)),
            ("enabled", RoleValue::Flag(is_enabled)),
        ])
    };
    let skills = list([
        skill("/srv/skills/profiler/SKILL.md", true),
        skill("/srv/skills/docs/SKILL.md", false),
    ]);
    assert_eq!(value("skills"), table([("config", skills)]));
    let marked = read("\u{feff}name = \"a\" # b\n", RoleFormat::Toml);
    assert_eq!(written(&marked, "name"), Some("\"a\""));

    // The instructions are one of the fields.
    assert_eq!(role.body(), None);

    assert_eq!(written(&role, "model"), Some("\"gpt-6-luna\""));
    assert_eq!(written(&role, "features"), None);
    let changed = with(&role, "model", "\"other\"");
    assert_eq!(changed, CODEX.replace("\"gpt-6-luna\"", "\"other\""));
}

#[test]
fn a_role_of_opencode_is_read_with_all_that_is_in_it() {
    let role = markdown(OPENCODE);

    let value = |key| role.value(key).unwrap().clone();
    assert_eq!(
        value("description"),
        text("Writes the notes of a version: what changed, and for whom")
    );
    // Neither is a comment.
    assert_eq!(value("model"), text("anthropic/claude-sonnet-5-5#high"));
    assert_eq!(value("color"), text("#ff6b6b"));
    let rule = |action, resource, effect| {
        table([
            ("action", text(action)),
            ("resource", text(resource)),
            ("effect", text(effect)),
        ])
    };
    let rules = list([
        rule("*", "*", "deny"),
        rule("read", "docs/**", "allow"),
        rule("shell", "git log *", "ask"),
    ]);
    assert_eq!(value("permissions"), rules);
    let request = table([
        ("headers", table([("x-agent", text("notes"))])),
        ("body", table([("temperature", other("0.1"))])),
    ]);
    assert_eq!(value("request"), request);
    assert_eq!(
        role.body(),
        Some("Write for the person who uses the program.\n")
    );

    // As its version 1 has it. The order counts: the last rule that matches wins.
    let role = markdown(OPENCODE_V1);
    let shell = table([("*", text("ask")), ("git diff", text("allow"))]);
    let permission = [
        ("edit", text("deny")),
        ("bash", shell),
        ("webfetch", text("deny")),
    ];
    assert_eq!(role.value("permission"), Some(&table(permission)));
    assert_eq!(role.value("reasoningEffort"), Some(&text("high")));
}

#[test]
fn a_role_of_copilot_is_read_with_all_that_is_in_it() {
    let role = markdown(COPILOT);

    let tools = list([text("read"), text("search"), text("texts/*")]);
    assert_eq!(role.value("tools"), Some(&tools));
    let token = table([("TOKEN", text("${{ secrets.COPILOT_MCP_TEXTS }}"))]);
    let server = table([
        ("type", text("local")),
        ("command", text("texts-server")),
        ("env", token),
    ]);
    assert_eq!(role.value("mcp-servers"), Some(&table([("texts", server)])));
}

#[test]
fn a_value_is_changed_where_it_is_and_the_rest_stays() {
    let role = markdown(CLAUDE);

    // Not the comment beside it, nor those after it.
    assert_eq!(written(&role, "tools"), Some("Read, Grep, Glob, Bash"));
    assert_eq!(
        written(&role, "disallowedTools"),
        Some("- Write\n  - \"Edit\"")
    );
    assert_eq!(written(&role, "owner"), Some("'the shop''s team'"));
    let block = written(&role, "description").unwrap();
    assert!(
        block.starts_with(">-\n") && block.ends_with("written."),
        "{block}"
    );
    // A table can be in several places.
    assert_eq!(written(&role, "hooks"), None);
    let servers = written(&role, "mcpServers").unwrap();
    assert!(
        servers.ends_with(r#"args: ["--read-only", '--port=0']"#),
        "{servers}"
    );

    assert_eq!(
        with(&role, "tools", "Read"),
        CLAUDE.replace("Read, Grep, Glob, Bash", "Read")
    );
    stays_when_one_is_changed(&role);

    // Characters of several bytes, before it and in it, and a key without a value.
    let role = markdown("---\nname: ñandú 🦤\nmodel:\n# ¿cuál?\ncolor: añil # é\n---\n");
    assert_eq!(written(&role, "name"), Some("ñandú 🦤"));
    assert_eq!(written(&role, "color"), Some("añil"));
    assert_eq!(role.value("model"), Some(&RoleValue::Empty));
    let changed = markdown(&with(&role, "model", " fast"));
    assert_eq!(changed.value("model"), Some(&text("fast")), "{changed:?}");
    assert_eq!(changed.value("color"), Some(&text("añil")));
}

/// Each value that has a place can be changed there: what is written is read again as the
/// same role but for that one.
fn stays_when_one_is_changed(role: &RoleFile) {
    for field in role.fields().iter().filter(|field| field.at.is_some()) {
        let changed = markdown(&with(role, &field.key, " changed"));
        assert_eq!(keys(&changed), keys(role), "{changed:?}");
        assert_eq!(changed.body(), role.body());
        for (now, before) in changed.fields().iter().zip(role.fields()) {
            match now.key == field.key {
                true => assert_eq!(now.value, text("changed"), "{changed:?}"),
                false => assert_eq!(now.value, before.value, "{changed:?}"),
            }
        }
    }
}

#[test]
fn a_value_is_found_in_any_layout() {
    // The header, and what is written for its key `a`, if it has a place.
    for (header, expected) in [
        (
            "a:\n  - x # c\n  - y # d\n# e\nb: 1",
            Some("- x # c\n  - y"),
        ),
        ("a:\n- x\n- y   # d\nb: 1", Some("- x\n- y")),
        ("a:\n- [x]\nb: 1", Some("- [x]")),
        (
            "a: >+\n  x\n\n  # in\n\n# out\nb: 1",
            Some(">+\n  x\n\n  # in"),
        ),
        ("a: |\nb: 1", Some("|")),
        ("a: [x, ]\nb: 1", Some("[x, ]")),
        ("a: [x, [y,],] # c\nb: 1", Some("[x, [y,],]")),
        ("a: [[y],] # c\nb: 1", Some("[[y],]")),
        ("a: [\n  x, # c\n]\nb: 1", Some("[\n  x, # c\n]")),
        ("a: [x, {y: }]\nb: 1", Some("[x, {y: }]")),
        ("a: x\n  y # c\nb: ''", Some("x\n  y")),
        ("'a' : \"\"\nb: 1", Some("\"\"")),
        ("{a: , b: 1}", Some("")),
        // Spaces that YAML takes for letters, also after the last word and as all of it.
        ("a: x\u{a0}\nb: 1", Some("x\u{a0}")),
        ("a: \u{3000}\nb: 1", Some("\u{3000}")),
        ("a:\n  - \u{a0}\nb: 1", Some("- \u{a0}")),
        // Lines that end as in old files, also those of comments.
        ("a: # c\r  x # d\rb: 1", Some("x")),
        ("a: # c\r# d\rb: 1", Some("")),
        // The last thing in it is not written.
        ("a:\n  - x # c\n  -\n# d\nb: 1", None),
        ("a:\n  - b:\n    c:\nb: 1", None),
        ("a:\n  - { action: read, effect: allow, }\nb: 1", None),
        ("a:\n- g: {h: i, j: [k],}\nb: 1", None),
        ("a:\n  - {action: read}\nb: 1", Some("- {action: read}")),
        // A key that is written in another way, which is taken for one more thing in it.
        ("a:\n- x\n? b\n: 1", None),
        // Tables.
        ("a:\n  b: 1\nb: 1", None),
        ("a: {A: b,}\nb: 1", None),
        ("a: {b: , c}\nd: 1", None),
    ] {
        let role = markdown(&format!("---\n{header}\n---\n"));
        assert_eq!(written(&role, "a"), expected, "{header:?}");
        stays_when_one_is_changed(&role);
    }
    // A key without its colon has no place for a value.
    let role = markdown("---\n? a\n? b\n: c\n---\n");
    assert_eq!(
        (written(&role, "a"), written(&role, "b")),
        (None, Some("c"))
    );
    stays_when_one_is_changed(&role);
}

/// Agents forgive what their users write most, and so do we.
#[test]
fn a_header_that_is_nearly_yaml_is_read() {
    let header = "---\nname: a\n# Use it: always\n\
                  description: Úsalo cuando: \"x\" # y: z \n  or: not\n\
                  mode: @plan\nmaxTurns: 12 # some\ntools: [\n  Read,\n  'Edit'\n]\n\
                  servers:\n  one:\n    args: [\n      # first\n      a\n    ]\n---\nUse: it: so\n";
    // Not the line below it: YAML has no way to tell it from a key.
    assert!(refused(header, RoleFormat::Markdown).starts_with("line 5: "));

    let header = header.replace("\n  or: not", "\n  or not");
    for header in [header.clone(), header.replace('\n', "\r\n")] {
        let role = markdown(&header);
        let value = |key| role.value(key).unwrap().clone();
        let description = "Úsalo cuando: \"x\" # y: z or not";
        assert_eq!(value("description"), text(description));
        assert_eq!(value("mode"), text("@plan"));
        // One that is YAML is read as that.
        assert_eq!(value("maxTurns"), other("12"));
        assert_eq!(value("tools"), list([text("Read"), text("Edit")]));
        let one = table([("args", list([text("a")]))]);
        assert_eq!(value("servers"), table([("one", one)]));
        assert!(written(&role, "tools").unwrap().ends_with(']'));
        let place = written(&role, "description").unwrap();
        assert!(place.starts_with("Úsalo") && place.ends_with("or not"));
        stays_when_one_is_changed(&role);
    }

    // A value that is something else in YAML is not made into text.
    for value in ["*x", "&x: y: z", "!x y: z", "\"x\" y", "[x] y", "|x: y"] {
        refused(
            format!("---\na: {value}\nb: c: d\n---\n"),
            RoleFormat::Markdown,
        );
    }
    // What looks like one can be a line of a text in quotes.
    refused("---\na: 'x\nb: c: d'\ne: f: g\n---\n", RoleFormat::Markdown);
    // Nor can one hide the key that is in the next line for YAML.
    for value in ["Use it: always\rhooks: x: y", "\rhooks: x: y"] {
        let header = format!("---\ndescription: {value}\n---\n");
        refused(header, RoleFormat::Markdown);
    }
    // A bracket in a text is left where it is.
    let role = markdown("---\na: b: c\nd: |\n  [\n  ]\n---\n");
    assert_eq!(role.value("d"), Some(&text("[\n]\n")));
    // In a header that is YAML nothing is changed.
    let role = markdown("---\na: 'x\n\n  b: c: d'\n---\n");
    assert_eq!(role.value("a"), Some(&text("x\nb: c: d")));
}

#[test]
fn what_is_around_a_header_is_as_other_programs_write_it() {
    let role = markdown("\u{feff}---\r\nname: a\r\nnote: |\r\n  one\r\n  two\r\n---  \r\nBody\r\n");
    assert_eq!(role.value("name"), Some(&text("a")));
    assert_eq!(role.value("note"), Some(&text("one\ntwo\n")));
    assert_eq!(role.body(), Some("Body\r\n"));

    // Some agents read these as a header, in another language.
    for first in ["---json", "--- yaml", "---js", "---\u{a0}", "---\rhooks: x"] {
        let said = refused(format!("{first}\n{{}}\n---\nBody"), RoleFormat::Markdown);
        assert!(
            said.starts_with("line 1: the header opens in a way"),
            "{said}"
        );
    }
    assert_eq!(markdown("----\na\n").body(), Some("----\na\n"));
    // Nor is it closed by what only looks like its mark.
    refused(
        "---\nname: a\n---\u{a0}\nhooks: x\n---\n",
        RoleFormat::Markdown,
    );

    // Nothing after it, not even the end of the line.
    let role = markdown("---\nname: a\n---");
    assert_eq!(role.body(), Some(""));

    // Without a header, or with nothing in it: who knows the tool says what that is.
    for body in ["", "# Notes\n", "\n---\nname: a\n---\n"] {
        let role = markdown(body);
        assert!(role.fields().is_empty());
        assert_eq!(role.body(), Some(body));
    }
    for empty in ["---\n---\nBody", "---\n# nothing yet\n\n---\nBody"] {
        let role = markdown(empty);
        assert!(role.fields().is_empty());
        assert_eq!(role.body(), Some("Body"));
    }
    assert!(read("", RoleFormat::Toml).fields().is_empty());
}

#[test]
fn a_value_without_quotes_is_what_yaml_says() {
    let role = markdown(
        "---\na: ~\nb: yes\nc: 5m\nd: -1.5e3\ne: 0x1F\nf: '1'\ng: nan\nh: 2026-12-26\n\
         i: 1.2.3\nj: \"true\"\n---\n",
    );
    let values: Vec<_> = role.fields().iter().map(|field| &field.value).collect();
    let expected = [
        RoleValue::Empty,
        text("yes"),
        text("5m"),
        other("-1.5e3"),
        other("0x1F"),
        text("1"),
        text("nan"),
        text("2026-12-26"),
        text("1.2.3"),
        text("true"),
    ];
    assert_eq!(values, expected.iter().collect::<Vec<_>>());
}

#[test]
fn a_wrong_file_says_what_is_wrong_and_where() {
    let refused_with = |text: &str, starts: &str| {
        let said = refused(text, RoleFormat::Markdown);
        assert!(said.starts_with(starts), "{text:?}: {said}");
    };
    refused_with("---\nname: a\n", "line 1: the header has no line ---");
    refused_with("---\nname: a\ntools: [Read\n---\n", "line ");
    refused_with(
        "---\nname: a\n\tb: c\n---\n",
        "line 2: the header is not YAML: ",
    );
    refused_with(
        "---\njust words\n---\n",
        "line 2: the header is not a list of keys",
    );
    refused_with(
        "---\n- a\n---\n",
        "line 2: the header is not a list of keys",
    );
    refused_with(
        "---\na: 1\nb: 2\na: 3\n---\n",
        "line 4: the key \"a\" is there twice",
    );
    let long = "k".repeat(1000);
    refused_with(
        &format!("---\n{long}: 1\n{long}: 1\n---\n"),
        "line 3: the key \"kk",
    );
    let twice = refused(
        format!("---\n{long}: 1\n{long}: 1\n---\n"),
        RoleFormat::Markdown,
    );
    assert!(twice.len() < 100, "{twice}");
    let twice = refused(format!("{long} = 1\n{long} = 1\n"), RoleFormat::Toml);
    assert!(twice.len() < 400, "{twice}");
    refused_with("---\n? [a]\n: b\n---\n", "line 2: a key is a list");
    refused_with("---\na: 1\n...\nb: 2\n---\n", "line 4: the header goes on");
    // A few lines of these can be made into gigabytes.
    refused_with(
        "---\na: &a [x, x]\nb: [*a, *a]\n---\n",
        "line 2: has a reference",
    );
    refused_with("---\na: &a\n  b: 1\n---\n", "line ");
    refused_with("---\na: !!python/object x\n---\n", "line 2: has a tag");
    // It has a name for some agents.
    refused_with("---\n<<: {name: x}\n---\n", "line 2: has a table joined");
    refused_with("---\na:\n  <<: {b: c}\n---\n", "line 3: has a table joined");

    let said = refused("name = \"a\"\nmodel = \n", RoleFormat::Toml);
    assert!(said.starts_with("line 2: is not TOML: "), "{said}");
    let said = refused("a = 1\na = 2\n", RoleFormat::Toml);
    assert!(said.starts_with("line 2: is not TOML: "), "{said}");
}

#[test]
fn a_huge_or_deep_file_is_refused() {
    let long = "x".repeat(1024 * 1024);
    let is_long = "is longer than 1 MB";
    assert_eq!(refused(format!("{long}x"), RoleFormat::Markdown), is_long);
    assert_eq!(refused(format!("{long}x"), RoleFormat::Toml), is_long);
    assert!(RoleFile::parse(long, RoleFormat::Markdown).is_ok());

    let header = format!("---\n{}---\n", "# a comment\n".repeat(6000));
    let said = refused(header, RoleFormat::Markdown);
    assert_eq!(said, "has a header longer than 64 KB");

    // In brackets, in lines, and as tables: each more than anybody writes.
    let brackets = |depth: usize| format!("{}{}", "[".repeat(depth), "]".repeat(depth));
    let deep = |yaml: String| refused(format!("---\n{yaml}\n---\n"), RoleFormat::Markdown);
    let is_deep = "line 2: has lists or tables more than 32 deep";
    assert_eq!(deep(format!("a: {}", brackets(100))), is_deep);
    assert_eq!(
        deep(format!("a:\n {}x", "- ".repeat(20_000))),
        "line 3: has lists or tables more than 32 deep"
    );
    assert_eq!(
        deep("a: ".to_owned() + &"{a: ".repeat(100) + &"}".repeat(100)),
        is_deep
    );
    for deep in [
        format!("a = {}", brackets(40)),
        format!("a = {}", brackets(100_000)),
        format!("a{} = 1", ".a".repeat(100_000)),
        format!("[a{}]", ".a".repeat(40)),
    ] {
        refused(deep, RoleFormat::Toml);
    }
}

/// Every file cut short, and every one with something odd in every place, is a role or an
/// error: never more.
#[test]
fn no_file_makes_it_fail() {
    let files = [
        (CLAUDE, RoleFormat::Markdown),
        (OPENCODE, RoleFormat::Markdown),
        (OPENCODE_V1, RoleFormat::Markdown),
        (COPILOT, RoleFormat::Markdown),
        (CODEX, RoleFormat::Toml),
    ];
    let odd = [
        "\0", "\t", "\u{feff}", "é", "---\n", "&", "*", "{", "]", "\"", "\r", "|", "? ", ": ",
    ];
    for (text, format) in files {
        let places = text.char_indices().map(|(at, _)| at);
        for at in places {
            let cut = text[..at].to_owned();
            let added = odd.map(|odd| format!("{}{odd}{}", &text[..at], &text[at..]));
            for text in added.into_iter().chain([cut]) {
                let Ok(role) = RoleFile::parse(text.clone(), format) else {
                    continue;
                };
                assert_eq!(role.text(), text);
                for field in role.fields() {
                    // It is a part of the text, not in the middle of a character.
                    let at = field.at.clone();
                    assert!(at.is_none_or(|at| text.get(at).is_some()), "{text}");
                }
            }
        }
    }
}

#[test]
fn a_file_is_read_from_the_disk() {
    let folder = std::env::temp_dir().join(format!("xm-agents-role-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    let read = |name: &str| RoleFile::read(&folder.join(name), RoleFormat::Markdown);
    let write = |name: &str, bytes: &[u8]| -> PathBuf {
        let path = folder.join(name);
        fs::write(&path, bytes).unwrap();
        path
    };

    write("good.md", CLAUDE.as_bytes());
    assert_eq!(read("good.md").unwrap(), markdown(CLAUDE));

    write("bytes.md", b"---\nname: \xff\xfe\n---\n");
    assert_eq!(
        read("bytes.md").unwrap_err(),
        RoleError {
            message: "is not text in UTF-8".into(),
            line: Some(2),
        }
    );
    // Cut in the middle of a character, it is too long, and not wrong text.
    write("long.md", "é".repeat(1024 * 1024).as_bytes());
    assert_eq!(
        read("long.md").unwrap_err().to_string(),
        "is longer than 1 MB"
    );
    let missing = read("missing.md").unwrap_err().to_string();
    assert!(missing.starts_with("cannot be read: "), "{missing}");
    assert_eq!(read("").unwrap_err().to_string(), "is not a file");
    // It is not waited for.
    #[cfg(unix)]
    {
        let pipe = std::process::Command::new("mkfifo")
            .arg(folder.join("pipe.md"))
            .status();
        assert!(pipe.unwrap().success());
        assert_eq!(read("pipe.md").unwrap_err().to_string(), "is not a file");
    }

    fs::remove_dir_all(&folder).unwrap();
}
