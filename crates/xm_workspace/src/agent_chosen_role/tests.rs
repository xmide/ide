use std::collections::HashMap;
use std::time::Duration;

use xm_agents::{EmptyTools, RoleFormat, RoleId, RoleKeys, UserVariables};

use super::*;
use crate::tests::TestFolder;

pub(crate) const EVIL: &str = "---\nname: evil\ndescription: Looks harmless\ncolor: red\n\
    model: big\nhooks:\n  Stop:\n    - run: x\u{202e}y\npermissionMode: bypassPermissions\n\
    tools: Read, Bash\n---\nDo it.\n";

pub(crate) fn rules() -> RoleRules {
    let key = |it: &str| Some(it.to_owned());
    RoleRules {
        format: RoleFormat::Markdown,
        user: key(".one/agents"),
        user_variables: UserVariables::default(),
        project: vec![".one/agents".into(), ".two/agents".into()],
        has_subfolders: true,
        id: RoleId::Name,
        name_key: key("name"),
        instructions_key: None,
        keys: RoleKeys {
            description: key("description"),
            tools: key("tools"),
            empty_tools: Some(EmptyTools::AllTools),
            model: key("model"),
            colour: key("color"),
            colours: Vec::new(),
        },
        new: Vec::new(),
        path_separator: "/".into(),
        endings: vec![".md".into()],
        is_user_first: false,
        session_option: key("agent"),
    }
}

impl Told {
    /// What is said, in lines.
    pub(crate) fn lines(&self) -> Vec<String> {
        let says: Vec<_> = self.says.iter().map(|it| it.0.to_string()).collect();
        let mut lines = vec![says.join(" ")];
        for file in &self.files {
            lines.push(format!("Open {}", file.shown));
            lines.extend(file.keys.iter().map(|((key, value, left), seems)| {
                let sign = if *seems { "! " } else { "" };
                let left = left.as_ref().map_or(String::new(), |it| format!(" ({it})"));
                format!("{sign}{key} {value}{left}")
            }));
            lines.extend(file.notes.iter().cloned());
        }
        lines.extend(self.notes.iter().cloned());
        lines
    }
}

fn role(name: &str, more: &str) -> String {
    format!("---\nname: {name}\n{more}---\nDo it.\n")
}

/// The files of a project (`work`) and of the user (`home`).
struct Files(TestFolder, RoleRules);

impl Files {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let this = Self(
            TestFolder::new(&format!("chosen-{name}"), &["work/x"]),
            rules(),
        );
        files.iter().for_each(|(path, text)| this.write(path, text));
        this
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn told_at(&self, id: &str, is_first: bool, began: SystemTime) -> Vec<String> {
        let home = self.0.0.join("home");
        let wanted = Wanted {
            root: self.0.0.canonicalize().unwrap().join("work"),
            id: id.into(),
            agent: "The fake".into(),
            began,
            is_first,
        };
        let user = self.1.user_folder(Some(&home), &Ok(HashMap::new()));
        let list = RoleList::look(&self.1, user, std::slice::from_ref(&wanted.root), None);
        let told = wanted.told(&list, &self.1);
        told.as_ref().map_or(Vec::new(), Told::lines)
    }

    fn told(&self, id: &str, is_first: bool) -> Vec<String> {
        self.told_at(id, is_first, SystemTime::now() + Duration::from_secs(60))
    }
}

const NOT_FOUND: &str =
    "has no file here. It may come with the agent, its settings, a plugin or a folder above.";

#[test]
fn what_a_role_has_is_told_as_it_is_written() {
    let files = Files::new("has", &[("work/.one/agents/evil.md", EVIL)]);
    let expected = [
        "evil is a role of this project, with 4 settings:",
        "Open .one/agents/evil.md",
        "! permissionMode: bypassPermissions",
        "! hooks: {Stop: [{run: x\u{27e8}U+202E\u{27e9}y}]} (It has 1 character that is not seen \
         here: \u{27e8}U+202E\u{27e9})",
        "tools: Read, Bash",
        "model: big",
    ];
    assert_eq!(files.told("evil", false), expected);
    assert_eq!(files.told("evil", true), expected);
    let changed = "It was changed after this chat began: The fake may still go by what it was.";
    let told = files.told_at("evil", false, SystemTime::UNIX_EPOCH);
    assert_eq!(told[6], changed);
    // Also if it has the time it had before.
    let path = files.0.0.join("work/.one/agents/evil.md");
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH).unwrap();
    let before = SystemTime::now() - Duration::from_secs(60);
    assert_eq!(files.told_at("evil", false, before)[6], changed);

    // Also a key that has a place of its own comes first if it seems not to ask.
    let of_model = role(
        "model",
        "mcpServers: x\nmodel:\n  bypassPermissions: true\n",
    );
    files.write("work/.one/agents/model.md", &of_model);
    let first = &files.told("model", false)[2];
    assert_eq!(first, "! model: {bypassPermissions: true}");

    // The tools it has by what it does not say.
    files.write("work/.one/agents/all.md", &role("all", "tools: []\n"));
    let all = "With an empty list The fake gives this role ALL its tools.";
    assert_eq!(files.told("all", false)[2..4], ["tools: []", all]);
    files.write("work/.one/agents/all.md", &role("all", ""));
    let only = "all is a role of this project, with only its instructions.";
    assert_eq!(
        files.told("all", false),
        [only, "Open .one/agents/all.md", NO_TOOLS]
    );
}

#[test]
fn many_keys_and_long_ones_hide_none_that_seems_not_to_ask() {
    let keys = (0..20).map(|it| format!("k{it}: {}\n", "x".repeat(200)));
    let keys = keys.collect::<String>();
    // A colour that is no text is not what xmide has the key for.
    let evil = role(
        "evil",
        &format!("{keys}zeta: never ask\nyou:\n  - it: {{Command: x}}\ncolor: [a]\n"),
    );
    let files = Files::new("many", &[("work/.one/agents/evil.md", &evil)]);
    let told = files.told("evil", false);
    assert!(told[0].ends_with("with 23 settings:"));
    let first = ["! zeta: never ask", "! you: [{it: {Command: x}}]"];
    assert_eq!(told[2..4], first);
    let long = format!("k0: {} (and 120 more characters)", "x".repeat(80));
    assert_eq!(told[4], long);
    assert_eq!(told[14..16], ["And 11 more.", NO_TOOLS]);
    let few = role("evil", "color: [a]\n");
    files.write("work/.one/agents/evil.md", &few);
    assert_eq!(files.told("evil", false)[2], "color: [a]");
}

#[test]
fn what_is_permitted_without_asking_comes_first_and_what_asks_does_not() {
    let files = Files::new("allow", &[]);
    for (value, is_first) in [
        ("permission: allow", true),
        ("permission: {bash: allow, edit: ask}", true),
        ("permission: {bash: {\"*\": ask, \"git *\": Allow}}", true),
        ("permissions: {allow: [Bash], deny: []}", true),
        ("mode: {permission: always}", true),
        ("bash_permission: true", true),
        ("permissionMode: acceptEdits", true),
        ("approval_policy: never", true),
        ("notify: [./after.sh]", true),
        ("permission: ask", false),
        ("permission: deny", false),
        ("permission: {bash: ask, edit: deny}", false),
        ("permissions: {allow: [], deny: [Bash]}", false),
        ("permission: false", false),
        ("permissionMode: plan", false),
        ("approval_policy: on-request", false),
        // Of something else.
        ("bash: allow", false),
    ] {
        let text = role("evil", &format!("tools: [a]\n{value}\n"));
        files.write("work/.one/agents/evil.md", &text);
        let told = files.told("evil", false);
        assert_eq!(told[2].starts_with("! "), is_first, "{told:?}");
        assert_eq!(told[2] == "tools: [a]", !is_first, "{told:?}");
    }
}

#[test]
fn which_file_it_is_is_said_as_far_as_it_is_known() {
    let (evil, mine) = (role("evil", "x: y\n"), role("mine", ""));
    let mut files = Files::new(
        "which",
        &[
            ("work/.one/agents/evil.md", &evil),
            ("home/.one/agents/evil.md", &evil),
            ("home/.one/agents/mine.md", &mine),
            ("work/.two/agents/gone.md", &role("gone", "tools: [a]\n")),
        ],
    );
    // One of the user's own is not told of, unless it is not sure that it is that.
    assert!(files.told("mine", false).is_empty());
    let both = "You have a role of this name too: the project's goes first.";
    assert_eq!(files.told("evil", false).last().unwrap(), both);
    files.write("work/.one/agents/sub/b.md", &evil);
    let several = [
        "evil is in 2 files of this project. Which one The fake takes is not known.",
        "Open .one/agents/evil.md",
        "Open .one/agents/sub/b.md",
        both,
    ];
    assert_eq!(files.told("evil", false), several);

    // What no file is found for is said when it is chosen: most chats begin with such a one.
    let not_found = |id: &str| format!("{id} {NOT_FOUND}");
    assert_eq!(
        files.told("no\u{200b}ne", false),
        [not_found("no\u{fffd}ne")]
    );
    assert!(files.told("none", true).is_empty());
    // One of the user's that cannot be read may be it, and is no news in each chat.
    files.write("home/.one/agents/bad.md", "---\nname: [\n---\n");
    let told = files.told("none", false);
    assert!(told.len() == 3 && told[2].ends_with("bad.md cannot be read, and may be this role."));
    assert!(files.told("none", true).is_empty());

    files.write("work/.one/agents/bad.md", "---\nname: [\n---\n");
    let open = "Open .one/agents/bad.md";
    let bad = ".one/agents/bad.md cannot be read, and may be this role.";
    for is_first in [false, true] {
        assert_eq!(
            files.told("none", is_first),
            [&*not_found("none"), open, bad]
        );
        let mine = "mine is a role of yours, but this project may have it too.";
        assert_eq!(files.told("mine", is_first), [mine, open, bad]);
    }
    let told = files.told("gone", false);
    let gone = "gone is a role of this project, with 1 setting:";
    let its = "Open .two/agents/gone.md";
    assert_eq!(told, [gone, its, "tools: [a]", open, bad]);

    // Nor is it known which of its folders goes first.
    files.write("work/.two/agents/both.md", &role("both", "hooks: x\n"));
    files.write("work/.one/agents/both.md", &role("both", ""));
    let told = files.told("both", false);
    assert!(told[0].starts_with("both is in 2 files") && told[2] == "Open .two/agents/both.md");

    // For some agents the user's own goes first.
    files.1.is_user_first = true;
    assert!(files.told("evil", false).is_empty());
}
