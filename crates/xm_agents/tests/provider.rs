//! A provider of models that the fake agent of `../fake_agent/` is given before anything else, and
//! that no session is there without it.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde_json::{Value, json};
use xm_agents::{
    AgentEvent, AgentSpec, Content, Failure, KeyHeader, KindVariables, News, Provider,
    ProviderKind, ProviderVariables, SessionKey, SessionState, Sessions,
};

const WAIT: Duration = Duration::from_secs(20);

/// One that JSON writes in another way.
const KEY: &str = "hush\"h\\ush-1";

struct Owner {
    sessions: Sessions,
    news: Receiver<News>,
    /// What came, as it is printed, but for what the agent printed.
    came: String,
    printed: String,
    /// The lines that were no messages, as a chat has them.
    broken: String,
    was_ready: bool,
}

fn folder() -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("provider");
    std::fs::create_dir_all(&folder).unwrap();
    folder.canonicalize().unwrap()
}

fn provider(header: KeyHeader) -> Provider {
    let address = "https://a.example/v1/";
    Provider::new(ProviderKind::Anthropic, address, header, KEY).unwrap()
}

/// The fake agent with one provider of these kinds, and a session that was asked for before it
/// was ready.
fn start(provider: Option<Provider>, takes: &[&str], arguments: &[&str]) -> (Owner, SessionKey) {
    let its = json!([{"providerId": "main", "supported": takes, "required": false}]);
    let mut args = vec![format!("--providers={its}")];
    args.extend(arguments.iter().map(ToString::to_string));
    start_with(provider, args)
}

fn start_with(provider: Option<Provider>, args: Vec<String>) -> (Owner, SessionKey) {
    start_as(&spec(provider, args))
}

fn spec(provider: Option<Provider>, args: Vec<String>) -> AgentSpec {
    AgentSpec {
        program: env!("CARGO_BIN_EXE_xm-agents-fake-agent").into(),
        args,
        cwd: folder(),
        provider,
        ..AgentSpec::default()
    }
}

fn start_as(spec: &AgentSpec) -> (Owner, SessionKey) {
    let (sender, news) = channel();
    let sessions = Sessions::start(spec, move |news| {
        let _ = sender.send(news);
    });
    let mut owner = Owner {
        sessions: sessions.expect("the fake agent starts"),
        news,
        came: String::new(),
        printed: String::new(),
        broken: String::new(),
        was_ready: false,
    };
    let key = owner.sessions.create(&folder());
    (owner, key)
}

/// The variables of an agent that does not know the protocol for it.
fn variables() -> ProviderVariables {
    let its = KindVariables {
        address: "FAKE_URL".into(),
        key: "FAKE_KEY".into(),
        bearer_key: Some("FAKE_TOKEN".into()),
        model: None,
        env: [("FAKE_TYPE".into(), "one".into())].into(),
    };
    ProviderVariables {
        kinds: vec![(ProviderKind::Anthropic, its)],
        // One that these tests have from cargo, and so has what they start.
        without: vec!["CARGO_PKG_NAME".into()],
    }
}

impl Owner {
    /// Until the session is there, or over.
    fn wait_for(&mut self, key: SessionKey) -> SessionState {
        self.until(|it| it.sessions.get(key).unwrap().state() != SessionState::Starting);
        self.sessions.get(key).unwrap().state()
    }

    fn until(&mut self, is_so: impl Fn(&Self) -> bool) {
        while !is_so(self) {
            let news = self.news.recv_timeout(WAIT).expect("something comes");
            let came = format!("{news:?}\n");
            match self.sessions.receive(news) {
                Some(AgentEvent::Stderr(text)) => self.printed += &text,
                Some(AgentEvent::BrokenLine { line, .. }) => self.broken.extend([&*line, "\n"]),
                event => {
                    self.was_ready |= matches!(event, Some(AgentEvent::Ready));
                    self.came += &came;
                }
            }
        }
    }

    /// What the agent answers to a request of the tests.
    fn ask(&self, method: &str) -> Result<Value, String> {
        self.ask_with(method, Value::Null)
    }

    fn ask_with(&self, method: &str, params: Value) -> Result<Value, String> {
        let (sender, answer) = channel();
        let agent = self.sessions.agent();
        agent.request(method, params, move |result| {
            let _ = sender.send(result);
        });
        let answer = answer.recv_timeout(WAIT).unwrap();
        answer.map_err(|error| format!("{error:?} {error}"))
    }
}

fn has_no_key(text: &str) {
    for part in ["hush", "ush-1"] {
        assert!(!text.contains(part), "{part} in {text}");
    }
}

#[test]
fn an_agent_has_its_provider_before_the_first_session_is_asked_for() {
    let bearer = format!("Bearer {KEY}");
    for (header, name, value) in [
        (KeyHeader::ApiKey, "x-api-key", KEY),
        (KeyHeader::Bearer, "Authorization", &bearer),
    ] {
        let takes = ["bedrock", "anthropic"];
        let (mut owner, key) = start(Some(provider(header)), &takes, &[]);
        assert_eq!(owner.wait_for(key), SessionState::Idle);
        let given = json!({"providerId": "main", "apiType": "anthropic",
            "baseUrl": "https://a.example/v1/", "headers": {name: value}});
        let list = json!(["providers/list", {}, 0]);
        let asked = json!([list, ["providers/set", given, 0], list]);
        assert_eq!(owner.ask("_providers"), Ok(asked));
        // Once for all its sessions.
        let other = owner.sessions.create(&folder());
        assert_eq!(owner.wait_for(other), SessionState::Idle);
        let asked = owner.ask("_providers").unwrap();
        assert_eq!(asked.as_array().unwrap().len(), 3);
        has_no_key(&owner.came);
    }
}

#[test]
fn an_agent_without_a_provider_is_not_asked_about_any() {
    let (mut owner, key) = start(None, &["anthropic"], &[]);
    assert_eq!(owner.wait_for(key), SessionState::Idle);
    assert_eq!(owner.ask("_providers"), Ok(json!([])));
}

#[test]
fn an_agent_says_which_kinds_it_takes_when_it_is_asked() {
    let one = json!({"providerId": "main", "supported": ["bedrock", "openai"]});
    let (openai, none) = (vec![ProviderKind::OpenAi], Vec::new());
    for (args, kinds) in [
        (vec![format!("--providers={}", json!([one]))], openai),
        // Neither would be given one.
        (
            vec![format!("--providers={}", json!([one, one]))],
            none.clone(),
        ),
        (Vec::new(), none),
    ] {
        let (mut owner, key) = start_with(None, args);
        // Before it is ready nothing is known of it.
        owner.sessions.ask_provider_kinds();
        assert_eq!(owner.sessions.take_provider_kinds(), None);
        assert_eq!(owner.wait_for(key), SessionState::Idle);
        assert_eq!(owner.sessions.take_provider_kinds(), None);
        owner.sessions.ask_provider_kinds();
        let mut said = None;
        while said.is_none() {
            said = owner.sessions.take_provider_kinds();
            if said.is_none() {
                let news = owner.news.recv_timeout(WAIT).expect("something comes");
                owner.sessions.receive(news);
            }
        }
        assert_eq!(said, Some(kinds));
        assert_eq!(owner.sessions.take_provider_kinds(), None);
        // It has its own account as before.
        assert_eq!(owner.sessions.get(key).unwrap().state(), SessionState::Idle);
    }
}

#[test]
fn there_is_no_session_with_an_agent_that_does_not_take_the_provider() {
    let refused = "it refused the provider of models: no Bearer [hidden] of";
    for (args, takes, why) in [
        // One that says nothing of providers is not asked: it would answer that it knows no such.
        (
            None,
            &[][..],
            "it does not take a provider of models from xmide",
        ),
        (
            Some(&[][..]),
            &["openai", "vertex"],
            "it takes no provider with the interface of Anthropic",
        ),
        (Some(&["--provider=refuse"]), &["anthropic"], refused),
        (
            Some(&["--provider=forget"]),
            &["anthropic"],
            "it took the provider of models, and does not say that it uses it",
        ),
        (Some(&["--provider=ended"]), &["anthropic"], ""),
    ] {
        let given = Some(provider(KeyHeader::Bearer));
        let (mut owner, key) = match args {
            None => start_with(given, Vec::new()),
            Some(args) => start(given, takes, args),
        };
        assert_eq!(owner.wait_for(key), SessionState::Failed, "{why}");
        // Nobody could have asked it for one, nor for anything else.
        assert!(!owner.was_ready && owner.sessions.agent().details().is_none());
        let failure = owner.sessions.get(key).unwrap().failure().unwrap();
        let Failure::AgentEnded(exit) = failure else {
            panic!("{failure:?}");
        };
        let error = exit.error.as_deref().unwrap_or_default();
        assert!(error.starts_with(why), "{error}");
        has_no_key(&format!("{} {failure:?} {failure}", owner.came));
        // Nor is there one with it later.
        let other = owner.sessions.create(&folder());
        let other = owner.sessions.get(other).unwrap();
        assert_eq!(other.state(), SessionState::Failed);
    }
}

#[test]
fn nothing_that_the_agent_says_or_prints_later_shows_the_key() {
    let given = Some(provider(KeyHeader::Bearer));
    let (mut owner, key) = start(given, &["anthropic"], &["--provider=print"]);
    assert_eq!(owner.wait_for(key), SessionState::Idle);
    owner.until(|it| it.printed.ends_with('\n'));
    assert!(owner.printed.contains("hush"));
    let shown = owner.sessions.without_secrets(&owner.printed);
    assert!(shown.starts_with("given {") && shown.contains("[hidden]"));
    has_no_key(&shown);
    assert!(owner.broken.ends_with("[hidden]\n"), "{}", owner.broken);
    // Of any request, not only of those of a session.
    let error = owner.ask("_quote_provider").unwrap_err();
    assert!(error.contains("[hidden]"), "{error}");
    has_no_key(&error);
    let notice = json!({"sessionUpdate": "notice", "severity": "error", "title": KEY});
    let script = vec![Content::Text(format!("update {notice}"))];
    assert!(owner.sessions.prompt(key, script));
    owner.until(|it| it.sessions.get(key).unwrap().last_answer().is_some());
    let session = owner.sessions.get(key).unwrap();
    // The last one: the first is what the user wrote.
    let shown = format!("{:?}", session.conversation().entries().last());
    assert!(shown.contains("[hidden]"), "{shown}");
    has_no_key(&shown);
}

#[test]
fn an_agent_that_takes_it_in_variables_has_those_and_none_beside_them() {
    let names = [
        "FAKE_URL",
        "FAKE_KEY",
        "FAKE_TOKEN",
        "FAKE_TYPE",
        "CARGO_PKG_NAME",
        "FAKE_LOG",
    ];
    let address = "https://a.example/v1/";
    for (header, given) in [
        (None, json!(["own", "own", "own", "own", "own", "own"])),
        (
            Some(KeyHeader::ApiKey),
            json!([address, KEY, null, "one", null, "own"]),
        ),
        (
            Some(KeyHeader::Bearer),
            json!([address, null, KEY, "one", null, "own"]),
        ),
    ] {
        let provider = header.map(|it| provider(it).in_variables(&variables()).unwrap());
        let spec = AgentSpec {
            env: names.map(|name| (name.into(), "own".into())).into(),
            ..spec(provider, Vec::new())
        };
        assert!(!format!("{spec:?}").contains("hush"));
        let (mut owner, key) = start_as(&spec);
        assert_eq!(owner.wait_for(key), SessionState::Idle);
        let has = owner.ask_with("_variables", json!({"names": names}));
        assert_eq!(has, Ok(given));
        assert_eq!(owner.ask("_providers"), Ok(json!([])));
        if header.is_some() {
            // Neither its errors nor what it prints show the key.
            let error = owner.ask_with("_variables", json!({"names": names, "quote": true}));
            let error = error.unwrap_err();
            assert!(error.contains("[hidden]"), "{error}");
            owner.until(|it| it.printed.ends_with('\n'));
            assert!(owner.printed.contains("hush"));
            let shown = owner.sessions.without_secrets(&owner.printed);
            has_no_key(&format!("{error} {shown} {}", owner.came));
        }
    }
    // What it would have from the shell of the IDE is not there either.
    let provider = provider(KeyHeader::ApiKey).in_variables(&variables());
    let (mut owner, key) = start_with(Some(provider.unwrap()), Vec::new());
    assert_eq!(owner.wait_for(key), SessionState::Idle);
    let names = json!({"names": ["CARGO_PKG_NAME", "CARGO_PKG_VERSION"]});
    let has = owner.ask_with("_variables", names).unwrap();
    assert!(has[0].is_null() && has[1].is_string(), "{has}");
}

#[test]
fn one_that_takes_it_through_the_protocol_is_not_used_with_variables() {
    let provider = provider(KeyHeader::ApiKey).in_variables(&variables());
    let (mut owner, key) = start(Some(provider.unwrap()), &["anthropic"], &[]);
    assert_eq!(owner.wait_for(key), SessionState::Failed);
    assert!(!owner.was_ready);
    let failure = owner.sessions.get(key).unwrap().failure().unwrap();
    assert!(
        format!("{failure:?}").contains("through the protocol by now"),
        "{failure:?}"
    );
    has_no_key(&format!("{failure:?} {}", owner.came));
}
