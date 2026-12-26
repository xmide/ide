//! Changing the text of a role: what is asked for, and nothing else.

use xm_agents::{RoleFile, RoleFormat, RoleValue, RoleWriteError};

const FILES: [(&str, RoleFormat); 5] = [
    (include_str!("roles/claude.md"), RoleFormat::Markdown),
    (include_str!("roles/opencode.md"), RoleFormat::Markdown),
    (include_str!("roles/opencode-v1.md"), RoleFormat::Markdown),
    (include_str!("roles/copilot.agent.md"), RoleFormat::Markdown),
    (include_str!("roles/codex.toml"), RoleFormat::Toml),
];

fn text(text: &str) -> RoleValue {
    RoleValue::Text(text.into())
}

fn list(names: &[&str]) -> RoleValue {
    RoleValue::List(names.iter().map(|it| text(it)).collect())
}

fn role(text: &str, format: RoleFormat) -> RoleFile {
    RoleFile::parse(text.into(), format).unwrap_or_else(|error| panic!("{error}: {text}"))
}

fn set(role: &RoleFile, key: &str, value: Option<RoleValue>) -> Result<RoleFile, RoleWriteError> {
    role.changed(&[(key.into(), value)])
}

/// A header with `key` as `value`, in a file with these lines.
fn header(lines: &str, key: &str, value: Option<RoleValue>) -> String {
    let file = role(
        &format!("---\n{lines}\n---\nDo it.\n"),
        RoleFormat::Markdown,
    );
    let now = set(&file, key, value).unwrap_or_else(|error| panic!("{error}: {lines}"));
    let now = now.text().strip_prefix("---\n").unwrap();
    now.strip_suffix("\n---\nDo it.\n").unwrap().to_owned()
}

fn toml(lines: &str, key: &str, value: Option<RoleValue>) -> String {
    let now = set(&role(lines, RoleFormat::Toml), key, value);
    now.unwrap_or_else(|error| panic!("{error}: {lines}"))
        .text()
        .to_owned()
}

fn by_hand(done: Result<RoleFile, RoleWriteError>) -> String {
    match done {
        Err(RoleWriteError::ByHand(why)) => why,
        other => panic!("{other:?}"),
    }
}

/// Texts that some reader of YAML or TOML takes for something else, or that end something.
const ODD: [&str; 62] = [
    "",
    " ",
    "a",
    " a",
    "a ",
    "\t",
    "yes",
    "No",
    "on",
    "OFF",
    "y",
    "true",
    "False",
    "null",
    "~",
    "1",
    "-1",
    "+1.5e3",
    "0x1F",
    "0o7",
    "1_000",
    "12:30:45",
    "2026-12-26",
    ".5",
    ".inf",
    "NaN",
    "-",
    "- a",
    "?",
    "? a",
    ":",
    "a:",
    "a: b",
    "a:b",
    "#",
    "a #b",
    "a#b",
    "---",
    "...",
    "a\n---\nb",
    "a\n---\n",
    "\n",
    "a\n\n  b\n",
    "&a",
    "*a",
    "!a",
    "%a",
    "@a",
    "`a`",
    "{a: b}",
    "[a, b]",
    "a, b",
    "|",
    ">-",
    "'",
    "it's",
    "\"a\" 'b'",
    "\\n \\u0041",
    "a\u{202e}b\u{200b}\u{feff}",
    "\u{85}\u{2028}\u{1}\u{7f}",
    "\"\"\"\n\"\"\"\"",
    "ñandú 🦤 '''\n'",
];

#[test]
fn a_value_is_written_in_its_place_with_the_quotes_it_needs() {
    let plain = "Reviews it, and says (well) what's wrong; 100% sure!";
    for (lines, value, expected) in [
        ("a: x # c", text("y z"), "a: y z # c"),
        ("a:   x # c", text(plain), &*format!("a:   {plain} # c")),
        ("a: \"x\"", text("y"), "a: \"y\""),
        ("a: 'x'", text("y: #z"), "a: 'y: #z'"),
        ("a: 'x'", text("it's: y"), "a: \"it's: y\""),
        (
            "a: x",
            text("Use it when: always"),
            "a: \"Use it when: always\"",
        ),
        // It was read as text, though it is no YAML.
        ("a: Use it: x", text("Use it: y"), "a: \"Use it: y\""),
        ("a: x", text("yes"), "a: \"yes\""),
        ("a: x", text("12"), "a: \"12\""),
        ("a: 1 # c", RoleValue::Other("2".into()), "a: 2 # c"),
        ("a: x", RoleValue::Flag(true), "a: true"),
        ("a: x", text(""), "a: \"\""),
        (
            "a: x",
            text("one\n---\ntwo\r\n"),
            "a: \"one\\n---\\ntwo\\n\"",
        ),
        ("a: x", text("a\u{202e}b"), "a: \"a\\u202Eb\""),
        ("a: >-\n  x\n  y\nb: 1", text("z"), "a: z\nb: 1"),
        ("a:\nb: 1", text("x"), "a: x\nb: 1"),
        ("a: # c\nb: 1", text("x"), "a: x # c\nb: 1"),
        ("a: x\nb: 1", RoleValue::Empty, "a: \nb: 1"),
        // The comment beside a text in quotes is not a part of it.
        ("a: \"x\" # c", text("y"), "a: \"y\" # c"),
        ("a: 'it''s' # c", text("y"), "a: 'y' # c"),
        ("a: \"x \\\" # d\n  y\"  # c", text("z"), "a: \"z\"  # c"),
    ] {
        assert_eq!(header(lines, "a", Some(value)), expected);
    }
    // One that is as it was is not written again, however it is written.
    for (lines, value) in [
        ("a: Use it: x", text("Use it: x")),
        ("a: |-\n  x\n  y", text("x\r\ny")),
        ("a: [ x,y ]", list(&["x", "y"])),
    ] {
        assert_eq!(header(lines, "a", Some(value)), lines);
    }

    let instructions = "Say \"it\".\n\\d \"\"\"\"\n---\n[a]\n";
    let block = "a = \"\"\"\nSay \"it\".\n\\\\d \\\"\\\"\\\"\"\n---\n[a]\n\"\"\"";
    for (lines, value, expected) in [
        ("a = \"x\" # c", text("y"), "a = \"y\" # c"),
        ("a = 'x'", text("\\d"), "a = '\\d'"),
        ("a = 'x'", text("it's"), "a = \"it's\""),
        ("a = 'x'", text(instructions), block),
        ("a = '''\nx\n'''", text("\\d\n"), "a = '''\n\\d\n'''"),
        (
            "a = 1",
            RoleValue::Other("2026-12-26".into()),
            "a = 2026-12-26",
        ),
        ("a = 1", list(&["x", "y\nz"]), "a = [\"x\", \"y\\nz\"]"),
    ] {
        assert_eq!(toml(lines, "a", Some(value)), expected);
    }
}

#[test]
fn a_list_stays_in_the_style_it_had() {
    for (lines, names, expected) in [
        ("a: [x, 'y']", &["x", "z", "y"][..], "a: [x, z, 'y']"),
        ("a: ['x', 'y']", &["y", "z, w"], "a: ['y', 'z, w']"),
        ("a: [x,y] # c", &["x"], "a: [x] # c"),
        (
            "a: [x]",
            &["x", "a, b", "true"],
            "a: [x, \"a, b\", \"true\"]",
        ),
        ("a: []", &["x"], "a: [x]"),
        ("a: [x]", &[], "a: []"),
        (
            "a:\n  - x\n  - \"y\"\nb: 1",
            &["\u{a0}", "y"],
            "a:\n  - \"\u{a0}\"\n  - \"y\"\nb: 1",
        ),
        ("a:\n- x\nb: 1", &["x", "z"], "a:\n- x\n- z\nb: 1"),
        ("a:\n- x\n- y\nb: 1", &["y"], "a:\n- y\nb: 1"),
        ("a:\n- x\nb: 1", &[], "a: []\nb: 1"),
        ("a:\n  - x\nb: 1", &["z"], "a:\n  - z\nb: 1"),
        // What is said beside a name that stays, stays there.
        (
            "a:\n  - x # c\n  - y\n  - z",
            &["x", "y", "w"],
            "a:\n  - x # c\n  - y\n  - w",
        ),
        (
            "a: [\n    x, # c\n    y\n  ]",
            &["x", "y", "z"],
            "a: [\n    x, # c\n    y,\n    z\n  ]",
        ),
        // Also beside the last one, when others come after it.
        (
            "a: # d\n  - x\n  - y # c\nb: 1",
            &["x", "y", "z", "w"],
            "a: # d\n  - x\n  - y # c\n  - z\n  - w\nb: 1",
        ),
        ("a:\n- 'x'  # c", &["x", "z"], "a:\n- 'x'  # c\n- 'z'"),
        ("a:\n  - x\n  - y # c", &["y", "x"], "a:\n  - y # c\n  - x"),
        (
            "a: [\n    x,\n    y # c\n  ] # d",
            &["x", "y", "z"],
            "a: [\n    x,\n    y, # c\n    z\n  ] # d",
        ),
        (
            "a: [x, y, # c\n  ]",
            &["x", "y", "z", "w"],
            "a: [x, y, # c\n  z, w\n  ]",
        ),
        // But not if there are none: that could be taken for no list.
        ("a: x, y # c", &[], "a: [] # c"),
        // What is said beside the key or the bracket is of the list.
        ("a: [ # c\n  x ]", &["x", "z"], "a: [ # c\n  x,\n  z ]"),
        ("a: # c\n  - x\n  - y", &["y"], "a: # c\n  - y"),
        ("a: [ # c\n  x, y ]", &["y"], "a: [ # c\n  y ]"),
        // One that is no YAML by itself is made one.
        ("a: [\n  x,\n  y\n]", &["x"], "a: [\n  x\n ]"),
        // Names in one text stay so, if they can.
        ("a: x, y # c", &["x", "z"], "a: x, z # c"),
        ("a: x, y", &["x", "Bash(a, b)"], "a: [x, \"Bash(a, b)\"]"),
    ] {
        assert_eq!(header(lines, "a", Some(list(names))), expected);
    }
    for (lines, names, expected) in [
        ("a = [\"x\", 'y']", &["y", "z"][..], "a = ['y', \"z\"]"),
        (
            "a = [\n  'x', # c\n  'y',\n]",
            &["x", "y", "z"],
            "a = [\n  'x', # c\n  'y',\n  'z',\n]",
        ),
        (
            "a = [\n  'x',\n  'y', # c\n]",
            &["x", "y", "z"],
            "a = [\n  'x',\n  'y', # c\n  'z'\n]",
        ),
        ("a = []", &["x"], "a = [\"x\"]"),
    ] {
        assert_eq!(toml(lines, "a", Some(list(names))), expected);
    }
    // What would be lost, or be said of another name, is left to the user.
    for (lines, names) in [
        ("a:\n  - x # c\n  - y", &["y"][..]),
        ("a:\n  - x\n  - y # c", &["x", "z"]),
        ("a: [\n  x\n  # c\n  ]", &["x", "y"]),
        ("a: [\n  x # c\n  # d\n  ]", &["x", "y"]),
        ("a:\n  - x\n  # c\n  - y", &["x"]),
        ("a: [\n  x # c\n  ]", &["y"]),
        ("a: [ # c\n  x ]", &[]),
        ("a: [ # c\n  ]", &["x"]),
        ("a:\n  - x\n  -", &["x"]),
        ("a:\n  - \"x\" # c\n  - y", &["y"]),
        ("a:\n  # c\n  - x\n  - y", &["y"]),
        ("a:\n  # c\n  - x", &["y", "x"]),
        ("a: [\n  # c\n  x, y ]", &["y"]),
        ("a:\n  - | # c\n    x\n  - y", &["y"]),
        ("a:\n  - [x, # c\n     z]\n  - y", &["y"]),
        ("a: | # c\n  x", &["y"]),
        ("a: >- # c\n  x", &["y"]),
    ] {
        let file = role(&format!("---\n{lines}\n---\n"), RoleFormat::Markdown);
        by_hand(set(&file, "a", Some(list(names))));
    }
    let file = role("a = [\n  1, # c\n  2,\n]", RoleFormat::Toml);
    by_hand(set(&file, "a", Some(list(&["x"]))));
}

#[test]
fn a_key_is_added_after_the_others_and_taken_out_with_its_line() {
    let some = || Some(text("x"));
    assert_eq!(header("b: 1 # c\n# d", "a", some()), "b: 1 # c\n# d\na: x");
    assert_eq!(
        header("b: |+\n  1\n\n", "a", some()),
        "b: |+\n  1\n\n\na: x"
    );
    assert_eq!(header("  b: 1", "a", some()), "  b: 1\n  a: x");
    assert_eq!(header("b: 1", "on", some()), "b: 1\n\"on\": x");
    assert_eq!(header("b: 1", "a", Some(RoleValue::Empty)), "b: 1\na:");
    assert_eq!(
        header("# d\na: >\n  1\n  2\nb: 1 # c", "a", None),
        "# d\nb: 1 # c"
    );
    assert_eq!(header("b: 1\na: 2 # c\nd:", "a", None), "b: 1\nd:");
    assert_eq!(header("b: 1", "a", None), "b: 1");

    for (lines, expected) in [
        ("", "a = \"x\"\n"),
        ("# d", "# d\na = \"x\"\n"),
        ("b = 1 # c", "b = 1 # c\na = \"x\"\n"),
        (
            "b = 1 # c\n\n# d\n[e]\nf = 1\n",
            "b = 1 # c\na = \"x\"\n\n# d\n[e]\nf = 1\n",
        ),
        ("b.c = [\n1]\n[[e]]\n", "b.c = [\n1]\na = \"x\"\n[[e]]\n"),
        ("# d\n[e.f]\n", "# d\na = \"x\"\n[e.f]\n"),
        ("\u{feff}[e]\r\n", "\u{feff}a = \"x\"\r\n[e]\r\n"),
    ] {
        assert_eq!(toml(lines, "a", some()), expected);
        let key = "it's \"b\"";
        let now = role(&toml(lines, key, some()), RoleFormat::Toml);
        assert_eq!(now.value(key), Some(&text("x")));
    }
    assert_eq!(
        toml("\u{feff}a = '''\n1\n''' # c\nb = 1\n", "a", None),
        "\u{feff}b = 1\n"
    );

    // A file without a header gets one, after the mark of the file.
    let file = role("\u{feff}Do it.\r\n", RoleFormat::Markdown);
    let now = set(&file, "a", some()).unwrap();
    assert_eq!(now.text(), "\u{feff}---\r\na: x\r\n---\r\nDo it.\r\n");
}

#[test]
fn what_has_no_place_is_left_to_the_user() {
    let file = role(FILES[0].0, RoleFormat::Markdown);
    for value in [None, Some(text("x"))] {
        by_hand(set(&file, "hooks", value));
    }
    let table = RoleValue::Table(vec![("a".into(), text("b"))]);
    for (file, format) in FILES {
        let file = role(file, format);
        by_hand(set(&file, "new", Some(table.clone())));
        by_hand(set(
            &file,
            "new",
            Some(RoleValue::List(vec![table.clone()])),
        ));
        // What is no value would add a key, or a comment.
        for other in ["1\nhooks: x", "1 # c", "1\nb = 2", "", "x"] {
            by_hand(set(&file, "new", Some(RoleValue::Other(other.into()))));
        }
        by_hand(set(&file, "new", Some(text(&"x".repeat(1024 * 1024)))));
    }
    by_hand(set(
        &role("a = 1", RoleFormat::Toml),
        "a",
        Some(RoleValue::Empty),
    ));
    for lines in ["{a: 1, b: 2}", "? a\n: 1"] {
        let file = role(&format!("---\n{lines}\n---\n"), RoleFormat::Markdown);
        by_hand(set(&file, "a", None));
    }
}

#[test]
fn the_instructions_are_changed_and_the_header_is_not() {
    for (before, body, expected) in [
        (
            "---\na: 1\n---\nx",
            "---\nb: 2\n---\n",
            "---\na: 1\n---\n---\nb: 2\n---\n",
        ),
        (
            "---\r\na: 1\r\n---\r\nx",
            "y\nz\r\n",
            "---\r\na: 1\r\n---\r\ny\r\nz\r\n",
        ),
        ("---\na: 1\n---", "x", "---\na: 1\n---\nx"),
        (
            "\u{feff}---\na: 1\n---\nx\n",
            "",
            "\u{feff}---\na: 1\n---\n",
        ),
        ("x", "y", "y"),
        ("x", "---\nname: y\n---\n", "---\n---\n---\nname: y\n---\n"),
        // The same but for the ends of its lines is not written.
        (
            "---\na: 1\n---\nx\r\ny\n",
            "x\ny\n",
            "---\na: 1\n---\nx\r\ny\n",
        ),
    ] {
        let now = role(before, RoleFormat::Markdown).with_body(body).unwrap();
        assert_eq!(now.text(), expected);
    }
    by_hand(role("a = 1", RoleFormat::Toml).with_body("x"));

    // In TOML they are a text, whose lines end as those of the file.
    let file = "a = \"\"\"\r\nx\r\ny\"\"\"\r\nb = 1\r\n";
    assert_eq!(toml(file, "a", Some(text("x\ny"))), file);
    let now = toml(file, "a", Some(text("z\ny\n")));
    assert_eq!(now, "a = \"\"\"\r\nz\r\ny\r\n\"\"\"\r\nb = 1\r\n");
}

/// The comments of the files of the four tools.
const SAID: [&str; 7] = [
    "# Kept by the team of the shop.",
    "   # no Edit: it only reads",
    "\n# Servers of its own.",
    "\n# Not a key of the tool.",
    "\n  # The last one that matches wins.",
    "# The one that looks for what is slow.",
    "        # it only reads",
];

/// Numbers that look like any, the same in every run.
struct Dice(u64);

impl Dice {
    fn next(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below as u64) as usize
    }

    fn text(&mut self) -> String {
        let count = self.next(4);
        let parts = (0..count).map(|_| ODD[self.next(ODD.len())]);
        parts.collect()
    }

    fn value(&mut self) -> RoleValue {
        match self.next(6) {
            0 => RoleValue::Flag(true),
            1 => RoleValue::Other("17".into()),
            2 => {
                let count = self.next(4);
                RoleValue::List((0..count).map(|_| text(&self.text())).collect())
            }
            _ => text(&self.text()),
        }
    }
}

/// Every file of the four tools and many small ones, with each value changed to many others, a
/// new key, and each key taken out: only that is another, byte for byte.
#[test]
fn whatever_is_changed_the_rest_stays_byte_for_byte() {
    let layouts = [
        "a:\n  - x # c1.\n  - y # c2.\n# c3.\nb: 1",
        "a:\n- x\n- y\nb: 1",
        "a: >+\n  x\n\n  # in\n\n# c4.\nb: 1",
        "a: |\nb: 1",
        "a: [x, ]\nb: 1",
        "a: [\n  x, # c5.\n  y ]\nb: 1",
        "a: x\n  y # c6.\nb: ''",
        "'a' : \"\"\nb: 1",
        "a: ''\nb: 'x''y'",
        "a: Use it: when\nb: @x\nc: y: z",
        "a: [\n  x\n]\nb: 1",
        "a: \nb:\n# c7.",
        "a: ñandú 🦤 # c8.\nb: 'ñ'",
        "{a: x, b: 1}",
        "a: # c9.\n  - x\nb: # c10.\n  x",
        "a: \"x\" # c20.\nb: 'y' # c21.\n'c': \"x # y\n  z\" # c22.",
        "a:\n  - 'x' # c23.\n  - \"y\" # c24.\nb: ['x', \"y\"] # c25.",
        "a: | # c26.\n  x\nb: >- # c27.\n  y",
    ];
    let small = layouts.iter().flat_map(|it| {
        let file = format!("---\n{it}\n---\n\n---\nDo it: \"so\".  \n");
        let no_end = format!("---\n{it}\n---");
        [
            file.replace('\n', "\r\n"),
            format!("\u{feff}{file}"),
            file,
            no_end,
        ]
    });
    let tables = [
        "a = 'x' # c1.\nb.c = 1\n\n# c2.\n[e]\nf = 1",
        "a = [ 'x', \"y\" ]\nb = '''\nx'''\n",
        "\"a\" = \"\"\"\nx \\\n  y\"\"\"\n[[b]]\n",
        "a = [\n  'x', # c3.\n]\nb = {c = 1}",
    ];
    let tables = tables
        .iter()
        .flat_map(|it| [it.to_string(), it.replace('\n', "\r\n")]);
    let small = small.map(|it| (it, RoleFormat::Markdown));
    let files = FILES.iter().map(|(it, format)| ((*it).to_owned(), *format));
    let windows = FILES
        .iter()
        .map(|(it, format)| (it.replace('\n', "\r\n"), *format));
    let tables = tables.map(|it| (it, RoleFormat::Toml));
    let mut dice = Dice(721);
    let (mut written, mut refused) = (0, 0);
    for (file, format) in files.chain(windows).chain(small).chain(tables) {
        let before = role(&file, format);
        let odd = ODD.iter().map(|it| text(it));
        let odd = odd.chain(ODD.iter().map(|it| list(&["x", it, "y"])));
        let values: Vec<_> = odd.chain((0..150).map(|_| dice.value())).collect();
        for value in &values {
            for field in before.fields() {
                let Ok(now) = set(&before, &field.key, Some(value.clone())) else {
                    refused += 1;
                    continue;
                };
                written += 1;
                let at = field.at.clone().unwrap();
                // But for the space before a value, which can come from the line below its key.
                let (start, end) = (file[..at.start].trim_end(), &file[at.end..]);
                // And for what is beside the last name of a list, if others come after it.
                let is_list = matches!(field.value, RoleValue::List(_));
                let below = end.find('\n').filter(|_| is_list && !end.starts_with(']'));
                let below = below.filter(|it| end[..*it].contains('#'));
                let is_same = now.text().ends_with(end)
                    || below.is_some_and(|it| now.text().ends_with(&end[it..]));
                assert!(now.text().starts_with(start) && is_same, "{now:?}");
                check(&before, &now, &field.key, Some(value));
                assert_eq!(marks(now.text()), marks(&file), "{now:?}");
                let is_there = |it: &&str| !file.contains(*it) || now.text().contains(*it);
                assert!(SAID.iter().all(is_there), "{now:?}");
            }
            match set(&before, "new", Some(value.clone())) {
                Err(_) => refused += 1,
                Ok(now) => {
                    written += 1;
                    check(&before, &now, "new", Some(value));
                    // Taken out again, it is the file it was.
                    let again = set(&now, "new", None).unwrap();
                    let is_ended = again.text().strip_prefix(&*file);
                    assert!(is_ended.is_some_and(|it| it.trim().is_empty()), "{again:?}");
                }
            }
            if let RoleValue::Text(body) = value
                && let Ok(now) = before.with_body(body)
            {
                assert_eq!(now.fields(), before.fields());
                let same = |it: &str| it.replace("\r\n", "\n");
                assert_eq!(same(now.body().unwrap()), same(body));
            }
        }
        for field in before.fields() {
            if let Ok(now) = set(&before, &field.key, None) {
                check(&before, &now, &field.key, None);
                assert!(file.len() > now.text().len());
            }
        }
    }
    // What cannot be done is told, and is not much: tables, comments, a header in braces.
    assert!(
        written > 40_000 && refused * 3 < written,
        "{written} {refused}"
    );
}

fn check(before: &RoleFile, now: &RoleFile, key: &str, value: Option<&RoleValue>) {
    let same = |it: &RoleValue| match it {
        RoleValue::Text(it) => it.replace("\r\n", "\n"),
        // Names in one text.
        RoleValue::List(names) if matches!(now.value(key), Some(RoleValue::Text(_))) => {
            let names = names.iter().map(|it| match it {
                RoleValue::Text(it) => &**it,
                other => panic!("{other:?}"),
            });
            names.collect::<Vec<_>>().join(", ")
        }
        other => format!("{other:?}"),
    };
    assert_eq!(now.value(key).map(same), value.map(same), "{now:?}");
    let others = |it: &RoleFile| -> Vec<_> {
        let fields = it.fields().iter().filter(|it| it.key != key);
        fields
            .map(|it| (it.key.clone(), it.value.clone()))
            .collect()
    };
    assert_eq!(others(before), others(now));
    assert_eq!(before.body(), now.body());
}

/// A header that is made up, with what it was made of, to not ask the reader where things are.
struct Made {
    dice: Dice,
    marks: usize,
    /// The names with what is said of each, as they are written.
    said: Vec<String>,
}

impl Made {
    /// A comment that is the only one of its kind, one time in `times`.
    fn mark(&mut self, times: usize) -> String {
        if self.dice.next(times) > 0 {
            return String::new();
        }
        self.marks += 1;
        format!("# c{}.", self.marks)
    }

    fn beside(&mut self) -> String {
        match self.mark(2) {
            mark if mark.is_empty() => mark,
            mark => format!("  {mark}"),
        }
    }

    fn above(&mut self, indent: &str) -> String {
        match self.mark(5) {
            mark if mark.is_empty() => mark,
            mark => format!("{indent}{mark}\n"),
        }
    }

    fn one(&mut self) -> &'static str {
        let all = [
            "x",
            "'y'",
            "\"z\"",
            "w v",
            "12",
            "true",
            "'it''s'",
            "\"q \\\" r\"",
            "'a # b'",
            "https://a.b/c#d",
            "\"\"",
            "''",
            "\"a\\\\\"",
            "é",
            "'k\n\n    l'",
            "\"m # n\n    o\"",
        ];
        all[self.dice.next(all.len())]
    }

    /// A value, from after the `:` of its key, and what is after it up to the next line.
    fn value(&mut self) -> (String, String) {
        let indent = ["", "  "][self.dice.next(2)];
        match self.dice.next(6) {
            0 | 1 => (format!(" {}", self.one()), self.beside()),
            2 => {
                let open = ["|", ">", "|-", ">+"][self.dice.next(4)];
                let beside = self.beside();
                (format!(" {open}{beside}\n  one\n  two # no"), String::new())
            }
            3 => {
                let names: Vec<_> = (0..self.dice.next(4)).map(|_| self.one()).collect();
                (format!(" [{}]", names.join(", ")), self.beside())
            }
            4 => {
                let mut all = format!(" [{}\n", self.beside());
                for _ in 0..1 + self.dice.next(3) {
                    let (above, name) = (self.above("    "), self.one());
                    self.name(&mut all, format!("{above}    {name},"));
                    all += "\n";
                }
                (format!("{all}{}  ]", self.above("    ")), self.beside())
            }
            _ => {
                let mut all = self.beside();
                let (mut last, mut said) = (String::new(), String::new());
                for _ in 0..1 + self.dice.next(3) {
                    let (above, name) = (self.above(indent), self.one());
                    all += &format!("{said}\n");
                    said = self.name(&mut last, format!("{above}{indent}- {name}"));
                    all += &std::mem::take(&mut last);
                    all.truncate(all.len() - said.len());
                }
                (all, said)
            }
        }
    }

    /// Adds a name to `all` with what is beside it, which is given back.
    fn name(&mut self, all: &mut String, name: String) -> String {
        let beside = self.beside();
        *all += &format!("{name}{beside}");
        if name.contains("# c") || !beside.is_empty() {
            self.said.push(format!("{name}{beside}"));
        }
        beside
    }
}

fn marks(text: &str) -> Vec<&str> {
    let all = text.match_indices("# c").map(|(at, _)| &text[at..]);
    all.filter_map(|it| Some(&it[..=it.find('.')?])).collect()
}

/// Whatever is changed in a header that is made up, no comment is lost or comes beside something
/// else, and what is around the value is as it was. It is told apart from where the reader says
/// that the value is.
#[test]
fn no_comment_is_lost_or_moved() {
    let mut made = Made {
        dice: Dice(99),
        marks: 0,
        said: Vec::new(),
    };
    let (mut written, mut refused, mut beside_quotes, mut followed) = (0, 0, 0, 0);
    for _ in 0..12_000 {
        (made.marks, made.said) = (0, Vec::new());
        let keys = &["a", "b", "'k'", "d"][..1 + made.dice.next(4)];
        let changed = made.dice.next(keys.len());
        let (mut before, mut after, mut old) = ("---\n".to_owned(), String::new(), String::new());
        for (nth, key) in keys.iter().enumerate() {
            let lead = format!("{}{key}:", made.above(""));
            let (value, rest) = made.value();
            match nth.cmp(&changed) {
                std::cmp::Ordering::Less => before += &format!("{lead}{value}{rest}\n"),
                std::cmp::Ordering::Equal => {
                    before += &lead;
                    after = format!("{rest}\n");
                    old = value;
                }
                std::cmp::Ordering::Greater => after += &format!("{lead}{value}{rest}\n"),
            }
        }
        after += &format!("{}---\nDo it.", made.above(""));
        let is_windows = made.dice.next(4) == 0;
        let ends = |text: &str| match is_windows {
            true => text.replace('\n', "\r\n"),
            false => text.to_owned(),
        };
        let file = ends(&format!("{before}{old}{after}"));
        let role = role(&file, RoleFormat::Markdown);
        let field = &role.fields()[changed];
        let value = match made.dice.next(5) {
            0 => text("new"),
            1 => text("n: e\nw"),
            2 => list(&[]),
            _ => {
                let mut names = match &field.value {
                    RoleValue::List(names) => names.clone(),
                    _ => Vec::new(),
                };
                if !names.is_empty() && made.dice.next(2) == 0 {
                    names.remove(made.dice.next(names.len()));
                }
                if made.dice.next(2) == 0 {
                    names.insert(made.dice.next(names.len() + 1), text("NEW"));
                }
                if names.len() > 1 && made.dice.next(4) == 0 {
                    names.swap(0, 1);
                }
                RoleValue::List(names)
            }
        };
        let now = match set(&role, &field.key, Some(value)) {
            Ok(now) => now,
            Err(_) => {
                refused += 1;
                continue;
            }
        };
        written += 1;
        let now = now.text();
        beside_quotes += usize::from(old.ends_with(['"', '\'']) && after.starts_with("  #"));
        assert_eq!(marks(now), marks(&file), "{file}\n{now}");
        // What is beside the last name of a list of lines is in the list when others follow it.
        let is_in_lines = matches!(field.value, RoleValue::List(_)) && !old.ends_with(']');
        let below = after.split_once('\n').filter(|_| is_in_lines);
        let is_followed = below.is_some_and(|(beside, _)| beside.contains("# c"))
            && !now.ends_with(&ends(&after));
        followed += usize::from(is_followed);
        let after = below.filter(|_| is_followed).map_or(&*after, |it| it.1);
        let is_around = now.starts_with(&ends(&before)) && now.ends_with(&ends(after));
        assert!(is_around, "{file}\n{now}");
        for said in &made.said {
            assert!(now.contains(&ends(said)), "{said}\n{file}\n{now}");
        }
        assert!(
            !is_windows || !now.replace("\r\n", "").contains('\n'),
            "{now:?}"
        );
    }
    assert!(
        written > 6_000 && beside_quotes > 500 && followed > 40,
        "{written} {refused} {beside_quotes} {followed}"
    );
}
