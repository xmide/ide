use super::*;

/// A folder of the test, taken away at its end.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let name = format!("xm-connectors-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir(&folder).unwrap();
        Self(folder)
    }

    fn kept(&self) -> KeptConnectors {
        KeptConnectors::new(&self.0)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn program(name: &str) -> Connector {
    Connector {
        name: name.into(),
        folder: None,
        agents: BTreeSet::new(),
        server: Server::Program {
            command: "npx".into(),
            args: vec!["-y".into(), "a \"b\"\nc".into()],
            env: [("LOG".into(), "1".into())].into(),
            env_in_keychain: ["GITHUB_TOKEN".into(), "OTHER".into()].into(),
        },
    }
}

fn address(url: &str, headers: &[&str]) -> Connector {
    Connector {
        name: "web".into(),
        folder: Some("/work/site".into()),
        agents: [agent_in_file("acme.agents", "one")].into(),
        server: Server::Http(Address {
            url: url.into(),
            headers_in_keychain: headers.iter().map(|it| (*it).to_owned()).collect(),
        }),
    }
}

/// `connector` with these arguments.
fn with_args(args: &[&str]) -> Connector {
    let mut connector = program("one");
    if let Server::Program { args: its, .. } = &mut connector.server {
        *its = args.iter().map(|it| (*it).to_owned()).collect();
    }
    connector
}

fn with_variable(name: &str, value: &str) -> Connector {
    let mut connector = program("one");
    if let Server::Program { env, .. } = &mut connector.server {
        *env = [(name.into(), value.into())].into();
    }
    connector
}

#[test]
fn each_is_a_file_that_keeps_its_id_and_says_what_is_in_the_keychain() {
    let temp = Temp::new("kept");
    let kept = temp.kept();
    assert_eq!(kept.all(), []);

    let web = address("https://example.com/mcp?tools=all", &["Authorization"]);
    let first = kept.add(&program("github")).unwrap();
    let second = kept.add(&web).unwrap();
    let mut old = address("http://localhost:3000/sse", &[]);
    old.name = "old".into();
    let Server::Http(its) = old.server else {
        unreachable!()
    };
    old.server = Server::Sse(its);
    let third = kept.add(&old).unwrap();
    let all = |first_is: &Connector| {
        vec![
            (first.clone(), Ok(first_is.clone())),
            (second.clone(), Ok(web.clone())),
            (third.clone(), Ok(old.clone())),
        ]
    };
    assert_eq!(kept.all(), all(&program("github")));
    let text = fs::read_to_string(kept.0.file(&second)).unwrap();
    assert_eq!(
        text,
        "name = \"web\"\nfolder = \"/work/site\"\nagents = [\"acme.agents/one\"]\n\n\
         [server.http]\nurl = \"https://example.com/mcp?tools=all\"\n\
         headers_in_keychain = [\"Authorization\"]\n"
    );

    // One that is called something else, also only in another case, is the same.
    let mut renamed = program("GitHub");
    kept.write(&first, &program("github"), &renamed).unwrap();
    assert_eq!(kept.all(), all(&renamed));

    // An agent that is gone stays, and is no other.
    renamed.agents = [agent_in_file("gone", "one"), agent_in_file("acme", "two")].into();
    kept.write(&first, &program("GitHub"), &renamed).unwrap();
    let read = kept.all().remove(0).1.unwrap();
    assert!(read.agents.len() == 2 && read.is_for("gone", "one") && read.is_for("acme", "two"));
    assert!(!read.is_for("acme", "one"));

    kept.remove(&first).unwrap();
    kept.remove(&first).unwrap();
    assert_eq!(kept.all(), all(&renamed)[1..]);
}

#[test]
fn a_name_is_one_that_all_agents_take_and_no_other_has() {
    let temp = Temp::new("names");
    let kept = temp.kept();
    let long = "a".repeat(40);
    for name in ["a", "Git_Hub-2", &long, "xmide", "my-xmide-one"] {
        assert_eq!(program(name).check(), Ok(()), "{name}");
    }
    let longer = "a".repeat(41);
    for name in ["", "a b", "a.b", "caf\u{e9}", "\u{430}", &longer] {
        let told = program(name).check().unwrap_err();
        assert!(told.contains("at most 40"), "{told}");
    }
    for name in ["xmide-editor", "XMIDE-x", "xmide_x"] {
        let told = program(name).check().unwrap_err();
        assert!(told.contains("xmide's own"), "{told}");
    }

    let first = kept.add(&program("github")).unwrap();
    let second = kept.add(&program("other")).unwrap();
    let third = kept.add(&program("my-own")).unwrap();
    for (name, other) in [("GitHub", "github"), ("My_Own", "my-own")] {
        let told = kept.add(&program(name)).unwrap_err();
        assert!(told.contains(&format!("is called {other},")), "{told}");
        let told = kept.write(&second, &program("other"), &program(name));
        let told = told.unwrap_err();
        assert!(told.contains(&format!("is called {other},")), "{told}");
    }
    kept.remove(&third).unwrap();
    assert_eq!(kept.all().len(), 2);

    // Two xmides that wrote at once, or a file that was copied: the oldest has it.
    let copy = kept.0.file(&format!("{second}-copy"));
    fs::copy(kept.0.file(&first), &copy).unwrap();
    let all = kept.all();
    assert_eq!(all[0].1, Ok(program("github")));
    assert_eq!(all[1].1, Ok(program("other")));
    let told = all[2].1.as_ref().unwrap_err();
    assert!(told.contains("another one is called github,"), "{told}");
    assert!(told.starts_with(&copy.display().to_string()), "{told}");
}

#[test]
fn what_looks_like_a_secret_is_refused_without_saying_it() {
    let http = |url: &str| address(url, &[]);
    for (connector, why) in [
        (with_args(&["-y", "--api-key=hush"]), "argument 2"),
        (with_args(&["--token", "hush"]), "(--token)"),
        (with_args(&["--token /hush/file"]), "(--token)"),
        (with_args(&["-e", "MY_TOKEN=hush"]), "(MY_TOKEN)"),
        (
            with_args(&["Authorization: Bearer hush"]),
            "(Authorization)",
        ),
        (with_args(&["--header=X-Api-Key:hush"]), "(X-Api-Key)"),
        (
            with_args(&["postgres://me:hush@host/db"]),
            "user or password of an address",
        ),
        (
            with_args(&["--db=postgres://me:hush@one:1,two:2/db"]),
            "user or password of an address",
        ),
        (with_args(&["https://a.b/c?d=1&token=hush"]), "(token)"),
        (
            with_args(&["--url=https://hush@a.b/c"]),
            "user or password of an address",
        ),
        (
            with_args(&["{\"headers\": {\"X-Api-Key\": \"hush\"}}"]),
            "(X-Api-Key)",
        ),
        (with_variable("API_KEY", "hush"), "API_KEY looks like"),
        (
            with_variable("HEADERS", "{\"Authorization\": \"Bearer hush\"}"),
            "HEADERS looks like",
        ),
        (
            with_variable("HEADERS", "{\\\"token\\\":\\\"hush\\\"}"),
            "HEADERS looks like",
        ),
        (
            with_variable("HEADERS", "x=1,api-key=hush"),
            "HEADERS looks like",
        ),
        (
            with_variable("DB", "Server=one;User Id=me;Password=hush"),
            "DB looks like",
        ),
        (with_variable("AT", "https://a.b/token=hush"), "AT looks"),
        (with_variable("OPTIONS", "--token hush"), "OPTIONS looks"),
        (
            with_variable("ALL", "https://a.b/c,https://me:hush@d.e"),
            "ALL looks like",
        ),
        (
            with_variable("DATABASE_URL", "postgres://me:hush@host/db"),
            "DATABASE_URL looks like",
        ),
        (http("https://me:hush@a.b/mcp"), "a user or a password"),
        (http("https://hush@a.b/mcp"), "a user or a password"),
        (http("https://a.b/mcp?x=1&api_key=hush"), "api_key"),
        (http("https://a.b/mcp?api%5Fkey=hush"), "api_key"),
        (http("https://a.b/mcp#hush"), "#"),
    ] {
        let told = connector.check().unwrap_err();
        assert!(told.contains(why), "{told}");
        assert!(!told.contains("hush"), "{told}");
    }

    for connector in [
        with_args(&["--header", "Authorization:${AUTH}"]),
        with_args(&[
            "--header",
            "Authorization: Bearer ${AUTH}",
            "-e",
            "MY_TOKEN",
        ]),
        with_args(&["-v", "/me/.aws/credentials:/root/.aws/credentials"]),
        with_args(&[
            "me/api-token:latest",
            "http://token:80/a",
            "C:\\my\\key:/key",
        ]),
        with_args(&["https://a.b/c?d=1", "ssh://git@host/x", "/a:b", "C:\\x", ""]),
        with_variable("HOST", "https://a.b:80/@c"),
        with_variable("API_KEY_FILE", "/a/b"),
        // Not noticed, as is said at the top: one of these is not for good.
        with_args(&["-p", "hush", "--auth", "hush", "token", "hush"]),
        with_variable("CONFIG", "{\"token\": \"${TOKEN}\", \"key\": \"\"}"),
        http("https://a.b/s/hush/mcp?user=hush"),
    ] {
        assert_eq!(connector.check(), Ok(()), "{connector:?}");
    }
}

#[test]
fn a_secret_is_never_written() {
    let temp = Temp::new("secret");
    let kept = temp.kept();
    let secret = with_variable("API_KEY", "hush");
    assert!(kept.add(&secret).is_err());
    assert!(!temp.0.join("connectors").exists());
    let id = kept.add(&program("one")).unwrap();
    assert!(kept.write(&id, &program("one"), &secret).is_err());
    assert_eq!(kept.all(), [(id, Ok(program("one")))]);
}

#[test]
fn what_cannot_be_given_to_an_agent_is_refused() {
    let command = |command: &str| {
        let mut connector = program("one");
        if let Server::Program { command: its, .. } = &mut connector.server {
            *its = command.into();
        }
        connector
    };
    let mut in_part = program("one");
    in_part.folder = Some("work".into());
    let mut no_agent = program("one");
    no_agent.agents = ["claude".into()].into();
    for (connector, why) in [
        (in_part, "not a whole path"),
        (no_agent, "\u{201c}claude\u{201d} is not an agent"),
        (command("bin/npx"), "neither a whole path"),
        (command(""), "neither a whole path"),
        (with_args(&["a\0"]), "argument 1 cannot"),
        (with_variable("A", "\0"), "value of A cannot"),
        (with_variable("A B", ""), "the name of one of its variables"),
        (with_variable("A=B", ""), "the name of one of its variables"),
        (with_variable("", ""), "the name of one of its variables"),
        (with_variable("OTHER", ""), "OTHER is there twice"),
        (address("ftp://a.b/c", &[]), "starts with https://"),
        (address("a.b/c", &[]), "starts with https://"),
        (address("https://a.b/\nc", &[]), "starts with https://"),
        (address("https://a.b", &["A:"]), "one of its headers"),
        (
            address("https://a.b", &["Key", "key"]),
            "key is there twice",
        ),
    ] {
        let told = connector.check().unwrap_err();
        assert!(told.contains(why), "{told}");
    }
    for path in ["/bin/npx", "npx"] {
        assert_eq!(command(path).check(), Ok(()));
    }
}

#[test]
fn a_file_that_is_wrong_is_named_and_hides_no_other() {
    let temp = Temp::new("wrong");
    let kept = temp.kept();
    let first = kept.add(&program("github")).unwrap();
    let web = address("https://a.b", &["Authorization"]);
    let second = kept.add(&web).unwrap();
    let file = kept.0.file(&second);
    let text = fs::read_to_string(&file).unwrap();
    let header = "headers_in_keychain = [\"Authorization\"]";
    for (wrong, why) in [
        (
            text.replace("folder", "foldr"),
            "line 2: unknown field `foldr`",
        ),
        (text.replace("url", "adress"), "unknown field `adress`"),
        (text.replace("server.http", "server.stdio"), "is not right"),
        (text.replace("name = \"web\"\n", ""), "missing field `name`"),
        (
            format!("{text}\n[server.sse]\nurl = \"https://a.b\""),
            "not right",
        ),
        (text.replace("https://a.b", "a.b"), "starts with https://"),
        (
            text.replace(header, "headers_in_keychain = \"hush\""),
            "line 7 is not right",
        ),
        (
            text.replace(header, "headers = { Authorization = \"hush\" }"),
            "`headers`",
        ),
        (text.replace("a.b", "hush@a.b"), "a user or a password"),
        (format!("{text}#{}", " ".repeat(LARGEST)), "too large"),
        ("name = \"hush".into(), "line 1 is not right"),
        (String::new(), "missing field"),
    ] {
        fs::write(&file, wrong).unwrap();
        let all = kept.all();
        assert_eq!(all[0], (first.clone(), Ok(program("github"))));
        let told = all[1].1.as_ref().unwrap_err();
        assert!(told.contains(why), "{told}");
        assert!(told.starts_with(&file.display().to_string()), "{told}");
        assert!(!told.contains("hush"), "{told}");
        // It is not written over by who knew it before.
        assert!(kept.write(&second, &web, &web).is_err());
    }
    fs::write(&file, b"name = \"\xff\"").unwrap();
    assert!(kept.all()[1].1.is_err());

    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    let told = kept.all().remove(1).1.unwrap_err();
    assert!(told.contains("a link or a folder"), "{told}");
    fs::remove_dir(&file).unwrap();

    // The folder of all of them.
    let other = Temp::new("wrong-folder");
    fs::write(other.0.join("connectors"), "").unwrap();
    let all = other.kept().all();
    assert!(all.len() == 1 && all[0].0.is_empty());
    assert!(
        all[0]
            .1
            .as_ref()
            .unwrap_err()
            .contains("connectors cannot be read")
    );
}

#[cfg(unix)]
#[test]
fn a_file_is_for_the_user_only_and_a_link_is_none() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let temp = Temp::new("private");
    let kept = temp.kept();
    let id = kept.add(&program("github")).unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let file = kept.0.file(&id);
    assert_eq!(mode(&file), 0o600);
    assert_eq!(mode(file.parent().unwrap()), 0o700);
    kept.write(&id, &program("github"), &program("other"))
        .unwrap();
    assert_eq!(mode(&file), 0o600);

    let elsewhere = temp.0.join("elsewhere.toml");
    fs::rename(&file, &elsewhere).unwrap();
    symlink(&elsewhere, &file).unwrap();
    let told = kept.all().remove(0).1.unwrap_err();
    assert!(told.contains("a link or a folder"), "{told}");
    kept.remove(&id).unwrap();
    assert!(elsewhere.exists() && kept.all().is_empty());
}

#[test]
fn what_another_window_wrote_meanwhile_is_not_undone() {
    let temp = Temp::new("windows");
    let (one, other) = (temp.kept(), temp.kept());
    let was = program("github");
    let id = one.add(&was).unwrap();
    let mut more = was.clone();
    more.folder = Some("/work".into());
    other.write(&id, &was, &more).unwrap();
    let told = one.write(&id, &was, &program("mine")).unwrap_err();
    assert!(told.contains("meanwhile"), "{told}");
    assert_eq!(one.all(), [(id.clone(), Ok(more.clone()))]);
    // Nor does one that was removed come back.
    other.remove(&id).unwrap();
    assert!(one.write(&id, &more, &was).is_err());
    assert_eq!(one.all(), []);

    // All at once: each of another name is there, and one of those with the same.
    std::thread::scope(|scope| {
        for at in 0..8 {
            let kept = temp.kept();
            scope.spawn(move || {
                kept.add(&program(&format!("own-{at}"))).unwrap();
                let _ = kept.add(&program("same"));
            });
        }
    });
    let all = one.all();
    assert_eq!(all.len(), 9);
    assert!(all.iter().all(|it| it.1.is_ok()));

    // One that cannot be written leaves the one there was, and one too large is not written.
    let (id, its) = &all[0];
    let its = its.as_ref().unwrap();
    let args = "a".repeat(LARGEST);
    let mut large = with_args(&[&args]);
    large.name = "large".into();
    assert_eq!(one.write(id, its, &large).unwrap_err(), "it is too large");
    let part = temp.0.join("connectors");
    let part = part.join(format!("{}{}", crate::history::PART, std::process::id()));
    fs::create_dir(&part).unwrap();
    let told = one.write(id, its, &program("mine")).unwrap_err();
    assert!(told.contains("cannot be written"), "{told}");
    assert_eq!(one.all(), all);
}
